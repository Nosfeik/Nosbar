//! Reading the screen: the whole root window at once (the frozen image the
//! overlay shows and the region is cut from) and the monitor under the
//! pointer for `full`.

use x11rb::connection::Connection;
use x11rb::protocol::randr::ConnectionExt as _;
use x11rb::protocol::xproto::{ConnectionExt as _, ImageFormat, ImageOrder, Window};

use super::edit::Rgb;
use super::geom::Rect;

/// The root window's pixels, 32-bit little-endian BGRX rows.
pub struct Frame {
    pub w: u32,
    pub h: u32,
    pub data: Vec<u8>,
}

impl Frame {
    /// The pixels of `r` (inside the frame) as RGB.
    pub fn crop_rgb(&self, r: Rect) -> Rgb {
        let (w, h) = (r.w.max(0) as u32, r.h.max(0) as u32);
        let mut data = Vec::with_capacity(w as usize * h as usize * 3);
        for y in r.y..r.y + r.h {
            let row = (y as usize * self.w as usize + r.x as usize) * 4;
            for px in self.data[row..row + w as usize * 4].as_chunks::<4>().0 {
                data.extend_from_slice(&[px[2], px[1], px[0]]);
            }
        }
        Rgb { w, h, data }
    }

    pub fn bounds(&self) -> Rect {
        Rect::new(0, 0, self.w as i32, self.h as i32)
    }
}

/// Grab the whole root window (no cursor, like `maim -u`).
pub fn grab_root(conn: &impl Connection, root: Window, w: u16, h: u16) -> Result<Frame, String> {
    let setup = conn.setup();
    let reply = conn
        .get_image(ImageFormat::Z_PIXMAP, root, 0, 0, w, h, !0)
        .map_err(|e| e.to_string())?
        .reply()
        .map_err(|e| format!("GetImage: {e}"))?;
    let bpp = setup
        .pixmap_formats
        .iter()
        .find(|f| f.depth == reply.depth)
        .map(|f| f.bits_per_pixel)
        .unwrap_or(0);
    if bpp != 32 || setup.image_byte_order != ImageOrder::LSB_FIRST {
        return Err(format!(
            "unsupported screen format (depth {}, {bpp} bpp)",
            reply.depth
        ));
    }
    let need = w as usize * h as usize * 4;
    if reply.data.len() < need {
        return Err("short GetImage reply".into());
    }
    let mut data = reply.data;
    data.truncate(need);
    Ok(Frame {
        w: w as u32,
        h: h as u32,
        data,
    })
}

/// Pointer position on the root window.
pub fn pointer(conn: &impl Connection, root: Window) -> Option<(i32, i32)> {
    let p = conn.query_pointer(root).ok()?.reply().ok()?;
    Some((p.root_x as i32, p.root_y as i32))
}

/// RandR 1.5 monitors, clipped to `screen`; the screen if there are none.
pub fn monitors(conn: &impl Connection, root: Window, screen: Rect) -> Vec<Rect> {
    let list: Vec<Rect> = conn
        .randr_get_monitors(root, true)
        .ok()
        .and_then(|c| c.reply().ok())
        .map(|r| {
            r.monitors
                .iter()
                .map(|m| Rect::new(m.x as i32, m.y as i32, m.width as i32, m.height as i32))
                .map(|m| m.intersect(screen))
                .filter(|m| !m.is_empty())
                .collect()
        })
        .unwrap_or_default();
    if list.is_empty() {
        vec![screen]
    } else {
        list
    }
}

/// The monitor under the pointer (RandR 1.5 monitors), else the screen.
pub fn monitor_under_pointer(conn: &impl Connection, root: Window, screen: Rect) -> Rect {
    pick_monitor(&monitors(conn, root, screen), pointer(conn, root), screen)
}

/// The monitor containing `pointer`, clipped to the screen; the first
/// monitor if none does; the screen if there are none.
pub fn pick_monitor(monitors: &[Rect], pointer: Option<(i32, i32)>, screen: Rect) -> Rect {
    let clipped: Vec<Rect> = monitors
        .iter()
        .map(|m| m.intersect(screen))
        .filter(|m| !m.is_empty())
        .collect();
    pointer
        .and_then(|(x, y)| clipped.iter().find(|m| m.contains(x, y)).copied())
        .or_else(|| clipped.first().copied())
        .unwrap_or(screen)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn monitor_under_pointer_is_picked() {
        let screen = Rect::new(0, 0, 4480, 1600);
        let mons = [Rect::new(0, 0, 2560, 1600), Rect::new(2560, 0, 1920, 1080)];
        assert_eq!(pick_monitor(&mons, Some((3000, 10)), screen), mons[1]);
        assert_eq!(pick_monitor(&mons, Some((10, 1500)), screen), mons[0]);
        // Pointer in a dead zone (below the smaller monitor): first one.
        assert_eq!(pick_monitor(&mons, Some((3000, 1500)), screen), mons[0]);
        assert_eq!(pick_monitor(&[], Some((1, 1)), screen), screen);
    }

    #[test]
    fn crop_converts_bgrx_to_rgb() {
        let frame = Frame {
            w: 3,
            h: 2,
            data: (0..24).map(|i| i as u8).collect(),
        };
        let rgb = frame.crop_rgb(Rect::new(1, 1, 2, 1));
        assert_eq!((rgb.w, rgb.h), (2, 1));
        // Pixel (1,1) is bytes 16..20 = B16 G17 R18 X19.
        assert_eq!(rgb.data, vec![18, 17, 16, 22, 21, 20]);
    }
}
