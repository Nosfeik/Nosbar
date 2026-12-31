//! Region selection on a frozen screen. The screen is captured first and
//! shown in a fullscreen override-redirect window, so the selection looks the
//! same with or without a compositor: everything outside the selection under
//! a black veil (45%), the selection with the real pixels and a thin crisp
//! white outline (outer pixel 90% white, inner 45%), like a slop shader.
//! A small `W × H` pill follows the pointer
//! while dragging.
//!
//! Releasing the button takes the capture. Escape, a right click, or a click
//! without dragging (< 4 px) cancels. Hovering never selects windows.
//! Only changed pixels are composed and uploaded (MIT-SHM when available).

use tiny_skia::{Mask, Pixmap};
use x11rb::connection::{Connection, RequestConnection};
use x11rb::protocol::shm::{self, ConnectionExt as _};
use x11rb::protocol::xproto::{
    AtomEnum, ConfigureWindowAux, ConnectionExt as _, CreateGCAux, CreateWindowAux, EventMask,
    Gcontext, GrabMode, GrabStatus, ImageFormat, PropMode, Screen, StackMode, Window, WindowClass,
};
use x11rb::protocol::Event;
use x11rb::rust_connection::RustConnection;
use x11rb::wrapper::ConnectionExt as _;
use x11rb::{CURRENT_TIME, NONE};

use super::capture::Frame;
use super::geom::{edge_distance, label_position, selection_damage, Rect};
use super::lasso;
use crate::theme;
use crate::ui::scale::Scale;
use crate::ui::{self, Align, Color, Edges, Element, Radius, Shadow, Style};

pub const CLASS: &[u8] = b"nosbar-screenshot\0nosbar-screenshot\0";
/// Black veil over what is not selected: visible opacity 0.45.
const DIM: f32 = 0.45;
/// White of the outline's outer and inner pixel.
const OUTLINE: f32 = 0.9;
const OUTLINE2: f32 = 0.45;
const OUTLINE_W: i32 = 2;
/// Opacity (of 255) of the white freeform trace.
const STROKE_ALPHA: u32 = 240;
/// Logical width of the freeform trace.
const STROKE_W: f32 = 2.5;
const XK_ESCAPE: u32 = 0xff1b;

fn e<E: std::fmt::Display>(err: E) -> String {
    err.to_string()
}

/// Per-channel lookup tables for the three looks of a pixel.
struct Looks {
    dim: [u8; 256],
    outer: [u8; 256],
    inner: [u8; 256],
}

impl Looks {
    fn new() -> Self {
        let table = |f: &dyn Fn(f32) -> f32| {
            let mut t = [0u8; 256];
            for (i, v) in t.iter_mut().enumerate() {
                *v = f(i as f32).round().clamp(0.0, 255.0) as u8;
            }
            t
        };
        Self {
            dim: table(&|c| c * (1.0 - DIM)),
            outer: table(&|c| 255.0 * OUTLINE + c * (1.0 - OUTLINE)),
            inner: table(&|c| 255.0 * OUTLINE2 + c * (1.0 - OUTLINE2)),
        }
    }
}

/// Compose the overlay's pixels of `r` into `dst` (BGRX, same stride as the
/// frame): the frozen screen dimmed outside `sel`, outlined on its border,
/// the freeform trace (`stroke`, a mask the size of the frame) in white and
/// the label pixmap (premultiplied RGBA) on top.
fn compose(
    dst: &mut [u8],
    frame: &Frame,
    looks: &Looks,
    sel: Option<Rect>,
    stroke: Option<&Mask>,
    label: Option<&(Rect, Pixmap)>,
    r: Rect,
) {
    let stride = frame.w as usize * 4;
    for y in r.y..r.bottom() {
        let row = y as usize * stride;
        let in_rows = sel.is_some_and(|s| y >= s.y && y < s.bottom());
        for x in r.x..r.right() {
            let i = row + x as usize * 4;
            let src = &frame.data[i..i + 4];
            let table = match sel {
                Some(s) if in_rows && x >= s.x && x < s.right() => match edge_distance(&s, x, y) {
                    0 => Some(&looks.outer),
                    1 => Some(&looks.inner),
                    _ => None,
                },
                _ => Some(&looks.dim),
            };
            let d = &mut dst[i..i + 4];
            match table {
                Some(t) => {
                    d[0] = t[src[0] as usize];
                    d[1] = t[src[1] as usize];
                    d[2] = t[src[2] as usize];
                }
                None => d[..3].copy_from_slice(&src[..3]),
            }
            d[3] = 0xff;
        }
    }
    if let Some(m) = stroke {
        let mw = m.width() as usize;
        let data = m.data();
        for y in r.y..r.bottom() {
            for x in r.x..r.right() {
                let a = data[y as usize * mw + x as usize] as u32 * STROKE_ALPHA / 255;
                if a == 0 {
                    continue;
                }
                let i = y as usize * stride + x as usize * 4;
                for c in &mut dst[i..i + 3] {
                    *c = ((255 * a + *c as u32 * (255 - a) + 127) / 255) as u8;
                }
            }
        }
    }
    if let Some((lr, pm)) = label {
        let area = lr.intersect(r);
        for y in area.y..area.bottom() {
            for x in area.x..area.right() {
                let p = pm.pixel((x - lr.x) as u32, (y - lr.y) as u32);
                let Some(p) = p else { continue };
                let a = p.alpha() as u32;
                if a == 0 {
                    continue;
                }
                let i = y as usize * stride + x as usize * 4;
                let d = &mut dst[i..i + 4];
                let inv = 255 - a;
                d[0] = (p.blue() as u32 + (d[0] as u32 * inv + 127) / 255).min(255) as u8;
                d[1] = (p.green() as u32 + (d[1] as u32 * inv + 127) / 255).min(255) as u8;
                d[2] = (p.red() as u32 + (d[2] as u32 * inv + 127) / 255).min(255) as u8;
            }
        }
    }
}

/// The size pill, styled like the bar's floating widgets.
fn label_pixmap(text: &str, scale: Scale) -> Option<Pixmap> {
    let style = Style {
        background: Some(theme::bg()),
        color: Some(theme::fg()),
        radius: Radius::all(10.0),
        padding: Edges::vh(4.0, 10.0),
        margin: Edges::all(6.0),
        font_size: Some(13.0),
        shadows: vec![
            Shadow {
                x: 0.0,
                y: 0.0,
                blur: 5.0,
                spread: 0.0,
                color: Color::rgba(0, 0, 0, 153),
                inset: false,
            },
            theme::inset_border_pub(theme::fg().transparentize(0.88)),
        ],
        ..Style::new()
    };
    let el: Element<()> = ui::row(vec![ui::text(text)])
        .style(style)
        .halign(Align::Start)
        .valign(Align::Start);
    let pm = ui::render_pixmap_scaled(el, 240, 64, scale).ok()?;
    // Crop to the painted pixels (shadow included).
    let (w, h) = (pm.width(), pm.height());
    let (mut x0, mut y0, mut x1, mut y1) = (w, h, 0, 0);
    for y in 0..h {
        for x in 0..w {
            if pm.pixel(x, y).is_some_and(|p| p.alpha() > 0) {
                x0 = x0.min(x);
                y0 = y0.min(y);
                x1 = x1.max(x + 1);
                y1 = y1.max(y + 1);
            }
        }
    }
    if x1 <= x0 || y1 <= y0 {
        return None;
    }
    let rect = tiny_skia::IntRect::from_xywh(x0 as i32, y0 as i32, x1 - x0, y1 - y0)?;
    pm.clone_rect(rect)
}

struct ShmSeg {
    seg: shm::Seg,
    ptr: *mut u8,
    len: usize,
}

enum Staging {
    Shm(ShmSeg),
    Plain(Vec<u8>),
}

impl Staging {
    fn bytes(&mut self) -> &mut [u8] {
        match self {
            // SAFETY: ptr/len come from a live shmat mapping owned by this value.
            Staging::Shm(s) => unsafe { std::slice::from_raw_parts_mut(s.ptr, s.len) },
            Staging::Plain(v) => v,
        }
    }
}

fn alloc_shm(conn: &RustConnection, len: usize) -> Option<ShmSeg> {
    if std::env::var_os("NOSBAR_NO_SHM").is_some() {
        return None;
    }
    conn.extension_information(shm::X11_EXTENSION_NAME).ok()??;
    conn.shm_query_version().ok()?.reply().ok()?;
    // SAFETY: plain SysV shm calls; the mapping is owned by the returned value.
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
        let seg = conn.generate_id().ok();
        let ok = seg.is_some_and(|seg| {
            conn.shm_attach(seg, id as u32, false)
                .ok()
                .is_some_and(|c| c.check().is_ok())
        });
        libc::shmctl(id, libc::IPC_RMID, std::ptr::null_mut());
        if !ok {
            libc::shmdt(ptr);
            return None;
        }
        Some(ShmSeg {
            seg: seg?,
            ptr: ptr as *mut u8,
            len,
        })
    }
}

/// The fullscreen window with the frozen screen.
pub struct Overlay<'a> {
    conn: &'a RustConnection,
    pub win: Window,
    gc: Gcontext,
    depth: u8,
    frame: &'a Frame,
    looks: Looks,
    staging: Staging,
    scale: Scale,
    cursor: u32,
    sel: Option<Rect>,
    /// The `W × H` pill next to the pointer while there is a selection.
    show_label: bool,
    label: Option<(Rect, Pixmap)>,
    label_text: String,
    /// Freeform trace (frame size) and the pixels it has painted.
    stroke: Option<Mask>,
    stroke_area: Rect,
}

impl Drop for Overlay<'_> {
    fn drop(&mut self) {
        let c = self.conn;
        if self.cursor != NONE {
            let _ = c.free_cursor(self.cursor);
        }
        let _ = c.ungrab_pointer(CURRENT_TIME);
        let _ = c.ungrab_keyboard(CURRENT_TIME);
        let _ = c.destroy_window(self.win);
        let _ = c.free_gc(self.gc);
        if let Staging::Shm(s) = &self.staging {
            let _ = c.shm_detach(s.seg);
        }
        let _ = c.flush();
        // The server must be done with the segment before it is unmapped.
        let _ = c.get_input_focus().map(|c| c.reply());
        if let Staging::Shm(s) = &self.staging {
            // SAFETY: ptr came from shmat and is not used after this.
            unsafe { libc::shmdt(s.ptr as *const libc::c_void) };
        }
    }
}

impl Overlay<'_> {
    fn draw(&mut self, rects: &[Rect]) -> Result<(), String> {
        let bounds = self.frame.bounds();
        let mut rects: Vec<Rect> = rects
            .iter()
            .map(|r| r.intersect(bounds))
            .filter(|r| !r.is_empty())
            .collect();
        if rects.len() > 12 {
            let all = rects.iter().fold(Rect::default(), |a, r| a.union(*r));
            rects = vec![all];
        }
        let (frame, looks, sel, label) = (self.frame, &self.looks, self.sel, self.label.as_ref());
        let stroke = self.stroke.as_ref();
        let buf = self.staging.bytes();
        for r in &rects {
            compose(buf, frame, looks, sel, stroke, label, *r);
        }
        let c = self.conn;
        let (fw, fh) = (frame.w as u16, frame.h as u16);
        for r in &rects {
            match &self.staging {
                Staging::Shm(s) => {
                    c.shm_put_image(
                        self.win,
                        self.gc,
                        fw,
                        fh,
                        r.x as u16,
                        r.y as u16,
                        r.w as u16,
                        r.h as u16,
                        r.x as i16,
                        r.y as i16,
                        self.depth,
                        ImageFormat::Z_PIXMAP.into(),
                        false,
                        s.seg,
                        0,
                    )
                    .map_err(e)?;
                }
                Staging::Plain(v) => {
                    let stride = frame.w as usize * 4;
                    let max = c.maximum_request_bytes().saturating_sub(64);
                    let rows_per = (max / (r.w as usize * 4)).max(1);
                    let mut y = r.y;
                    let mut chunk = Vec::new();
                    while y < r.bottom() {
                        let n = rows_per.min((r.bottom() - y) as usize);
                        chunk.clear();
                        for yy in y..y + n as i32 {
                            let i = yy as usize * stride + r.x as usize * 4;
                            chunk.extend_from_slice(&v[i..i + r.w as usize * 4]);
                        }
                        c.put_image(
                            ImageFormat::Z_PIXMAP,
                            self.win,
                            self.gc,
                            r.w as u16,
                            n as u16,
                            r.x as i16,
                            y as i16,
                            0,
                            self.depth,
                            &chunk,
                        )
                        .map_err(e)?;
                        y += n as i32;
                    }
                }
            }
        }
        // Round trip: the server has read the segment before it is reused.
        c.get_input_focus().map_err(e)?.reply().map_err(e)?;
        Ok(())
    }

    /// New selection and pointer: repaint what changed.
    pub fn update(&mut self, sel: Option<Rect>, pointer: (i32, i32)) -> Result<(), String> {
        let mut damage = selection_damage(self.sel, sel, OUTLINE_W);
        let old_label = self.label.as_ref().map(|(r, _)| *r);
        let new_label = match sel.filter(|_| self.show_label) {
            Some(s) => {
                let text = format!("{} × {}", s.w, s.h);
                let pm = if text == self.label_text {
                    self.label.take().map(|(_, pm)| pm)
                } else {
                    None
                };
                let pm = pm.or_else(|| label_pixmap(&text, self.scale));
                self.label_text = text;
                pm.map(|pm| {
                    let size = (pm.width() as i32, pm.height() as i32);
                    let gap = self.scale.px(14.0) as i32;
                    let (x, y) = label_position(pointer, size, gap, self.frame.bounds());
                    (Rect::new(x, y, size.0, size.1), pm)
                })
            }
            None => None,
        };
        let new_rect = new_label.as_ref().map(|(r, _)| *r);
        if old_label != new_rect {
            damage.extend(old_label);
            damage.extend(new_rect);
        } else if let Some(r) = new_rect {
            // Same place, maybe new text or new pixels under it.
            damage.push(r);
        }
        self.sel = sel;
        self.label = new_label;
        if !damage.is_empty() {
            self.draw(&damage)?;
        }
        Ok(())
    }
}

fn crosshair(conn: &RustConnection, screen: usize) -> u32 {
    let themed = x11rb::resource_manager::new_from_default(conn).ok().and_then(|db| {
        let handle = x11rb::cursor::Handle::new(conn, screen, &db).ok()?.reply().ok()?;
        handle.load_cursor(conn, "crosshair").ok().filter(|c| *c != NONE)
    });
    if let Some(c) = themed {
        return c;
    }
    // Core cursor font: XC_crosshair = 34.
    let font = match conn.generate_id() {
        Ok(id) => id,
        Err(_) => return NONE,
    };
    if conn.open_font(font, b"cursor").is_err() {
        return NONE;
    }
    let cursor = conn.generate_id().unwrap_or(NONE);
    let _ = conn.create_glyph_cursor(cursor, font, font, 34, 35, 0, 0, 0, 0xffff, 0xffff, 0xffff);
    let _ = conn.close_font(font);
    cursor
}

pub fn escape_keycodes(conn: &RustConnection) -> Vec<u8> {
    keycodes(conn, XK_ESCAPE, 9)
}

/// The keycodes that type `keysym` (`fallback` if the map can't be read).
pub fn keycodes(conn: &RustConnection, keysym: u32, fallback: u8) -> Vec<u8> {
    let setup = conn.setup();
    let (min, max) = (setup.min_keycode, setup.max_keycode);
    let Some(map) = conn
        .get_keyboard_mapping(min, max - min + 1)
        .ok()
        .and_then(|c| c.reply().ok())
    else {
        return vec![fallback];
    };
    let per = map.keysyms_per_keycode.max(1) as usize;
    map.keysyms
        .chunks(per)
        .enumerate()
        .filter(|(_, syms)| syms.contains(&keysym))
        .map(|(i, _)| min + i as u8)
        .collect()
}

/// Grab with a few retries: the key that started us may still be held.
/// Without `pointer` only the keyboard is taken, so windows stacked above
/// the overlay (the capture bar) still get their clicks. Ok(keyboard grabbed).
fn grab(conn: &RustConnection, win: Window, cursor: u32, pointer: bool) -> Result<bool, String> {
    let mut have_pointer = !pointer;
    let mut keyboard = false;
    for _ in 0..50 {
        if !have_pointer {
            have_pointer = conn
                .grab_pointer(
                    false,
                    win,
                    EventMask::BUTTON_PRESS | EventMask::BUTTON_RELEASE | EventMask::POINTER_MOTION,
                    GrabMode::ASYNC,
                    GrabMode::ASYNC,
                    NONE,
                    cursor,
                    CURRENT_TIME,
                )
                .map_err(e)?
                .reply()
                .map_err(e)?
                .status
                == GrabStatus::SUCCESS;
        }
        if !keyboard {
            keyboard = conn
                .grab_keyboard(false, win, CURRENT_TIME, GrabMode::ASYNC, GrabMode::ASYNC)
                .map_err(e)?
                .reply()
                .map_err(e)?
                .status
                == GrabStatus::SUCCESS;
        }
        if have_pointer && keyboard {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    if !have_pointer {
        return Err("could not grab the pointer".into());
    }
    Ok(keyboard)
}

impl<'a> Overlay<'a> {
    /// Map the frozen `frame` over the whole root, above everything.
    pub fn open(
        conn: &'a RustConnection,
        screen_num: usize,
        frame: &'a Frame,
        scale: Scale,
    ) -> Result<Self, String> {
        let screen: &Screen = &conn.setup().roots[screen_num];
        let (root, depth, visual) = (screen.root, screen.root_depth, screen.root_visual);
        let win = conn.generate_id().map_err(e)?;
        let cursor = crosshair(conn, screen_num);
        let aux = CreateWindowAux::new()
            .override_redirect(1)
            .background_pixmap(NONE)
            .cursor(cursor)
            .event_mask(
                EventMask::EXPOSURE
                    | EventMask::KEY_PRESS
                    | EventMask::BUTTON_PRESS
                    | EventMask::BUTTON_RELEASE
                    | EventMask::POINTER_MOTION,
            );
        conn.create_window(
            depth,
            win,
            root,
            0,
            0,
            frame.w as u16,
            frame.h as u16,
            0,
            WindowClass::INPUT_OUTPUT,
            visual,
            &aux,
        )
        .map_err(e)?;
        conn.change_property8(PropMode::REPLACE, win, AtomEnum::WM_CLASS, AtomEnum::STRING, CLASS)
            .map_err(e)?;
        conn.change_property8(PropMode::REPLACE, win, AtomEnum::WM_NAME, AtomEnum::STRING, b"screenshot")
            .map_err(e)?;
        let gc = conn.generate_id().map_err(e)?;
        conn.create_gc(gc, win, &CreateGCAux::new().graphics_exposures(0))
            .map_err(e)?;
        let len = frame.data.len();
        let staging = match alloc_shm(conn, len) {
            Some(s) => Staging::Shm(s),
            None => Staging::Plain(vec![0; len]),
        };
        let ov = Overlay {
            conn,
            win,
            gc,
            depth,
            frame,
            looks: Looks::new(),
            staging,
            scale,
            cursor,
            sel: None,
            show_label: true,
            label: None,
            label_text: String::new(),
            stroke: None,
            stroke_area: Rect::default(),
        };
        conn.map_window(win).map_err(e)?;
        conn.configure_window(win, &ConfigureWindowAux::new().stack_mode(StackMode::ABOVE))
            .map_err(e)?;
        conn.flush().map_err(e)?;
        Ok(ov)
    }

    /// Take the keyboard (Escape) and, with `pointer`, the pointer too.
    pub fn grab(&mut self, pointer: bool) -> Result<(), String> {
        if !grab(self.conn, self.win, self.cursor, pointer)? {
            eprintln!("nosbar: screenshot: no keyboard grab, Escape will not cancel");
        }
        if self.cursor != NONE {
            let _ = self.conn.free_cursor(self.cursor);
            self.cursor = NONE;
        }
        Ok(())
    }

    /// Repaint the areas the X server exposed.
    pub fn expose(&mut self, rects: &[Rect]) -> Result<(), String> {
        if rects.is_empty() {
            return Ok(());
        }
        self.draw(rects)
    }

    pub fn set_label(&mut self, on: bool) {
        self.show_label = on;
    }

    /// Add a segment to the freeform trace.
    pub fn stroke(&mut self, from: (i32, i32), to: (i32, i32)) -> Result<(), String> {
        if self.stroke.is_none() {
            self.stroke = Mask::new(self.frame.w, self.frame.h);
        }
        let width = self.scale.px(STROKE_W);
        let Some(m) = self.stroke.as_mut() else {
            return Ok(());
        };
        let dmg = lasso::stroke(m, from, to, width);
        self.stroke_area = self.stroke_area.union(dmg);
        self.draw(&[dmg])
    }

    /// Erase the freeform trace.
    pub fn clear_stroke(&mut self) -> Result<(), String> {
        if self.stroke.take().is_none() {
            return Ok(());
        }
        let area = std::mem::take(&mut self.stroke_area);
        self.draw(&[area])
    }
}

/// Let the user drag a region over the frozen `frame`. None = cancelled.
pub fn select(
    conn: &RustConnection,
    screen_num: usize,
    frame: &Frame,
    scale: Scale,
) -> Result<Option<Rect>, String> {
    let mut ov = Overlay::open(conn, screen_num, frame, scale)?;
    let win = ov.win;
    let escape = escape_keycodes(conn);
    ov.grab(true)?;

    let mut start: Option<(i32, i32)> = None;
    let mut pointer = (0, 0);
    loop {
        let first = conn.wait_for_event().map_err(e)?;
        let mut events = vec![first];
        while let Some(ev) = conn.poll_for_event().map_err(e)? {
            events.push(ev);
        }
        let mut exposed = Vec::new();
        for ev in events {
            match ev {
                Event::Expose(x) if x.window == win => exposed.push(Rect::new(
                    x.x as i32,
                    x.y as i32,
                    x.width as i32,
                    x.height as i32,
                )),
                Event::KeyPress(k) if escape.contains(&k.detail) => return Ok(None),
                Event::ButtonPress(b) => match b.detail {
                    1 => {
                        pointer = (b.root_x as i32, b.root_y as i32);
                        start = Some(pointer);
                    }
                    3 => return Ok(None),
                    _ => {}
                },
                Event::MotionNotify(m) => pointer = (m.root_x as i32, m.root_y as i32),
                Event::ButtonRelease(b) if b.detail == 1 => {
                    if let Some(s) = start {
                        let end = (b.root_x as i32, b.root_y as i32);
                        let r = Rect::from_drag(s, end, frame.bounds());
                        return Ok(r.is_capture().then_some(r));
                    }
                }
                _ => {}
            }
        }
        let sel = start.map(|s| Rect::from_drag(s, pointer, frame.bounds()));
        ov.expose(&exposed)?;
        ov.update(sel, pointer)?;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn looks_match_the_shader() {
        let l = Looks::new();
        assert_eq!(l.dim[200], 110);
        assert_eq!(l.dim[0], 0);
        assert_eq!(l.outer[0], 230);
        assert_eq!(l.outer[255], 255);
        assert_eq!(l.inner[0], 115);
    }

    #[test]
    fn compose_dims_outside_and_outlines_the_selection() {
        let frame = Frame {
            w: 12,
            h: 10,
            data: vec![200; 12 * 10 * 4],
        };
        let looks = Looks::new();
        let mut dst = vec![0u8; frame.data.len()];
        let sel = Rect::new(2, 2, 8, 6);
        compose(&mut dst, &frame, &looks, Some(sel), None, None, frame.bounds());
        let px = |x: usize, y: usize| dst[(y * 12 + x) * 4];
        assert_eq!(px(0, 0), 110); // veil
        assert_eq!(px(2, 2), looks.outer[200]); // border
        assert_eq!(px(3, 3), looks.inner[200]); // inner outline
        assert_eq!(px(5, 4), 200); // real pixels
        assert_eq!(px(9, 7), looks.outer[200]);
        assert_eq!(px(10, 7), 110);
        // Before dragging the whole screen is dimmed.
        compose(&mut dst, &frame, &looks, None, None, None, frame.bounds());
        assert!(dst.chunks(4).all(|p| p[0] == 110 && p[3] == 0xff));
    }
}
