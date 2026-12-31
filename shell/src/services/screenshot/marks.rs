//! What the GNOME selection draws besides the veil: the size, the handles
//! and the color picker's lens. In the monitor's real pixels.

use tiny_skia::{Color, FillRule, Mask, Paint, PathBuilder, Pixmap, PixmapPaint, Stroke, Transform};

use super::edit::Rgb;
use super::geom::Rect;
use crate::ui::scale::Scale;
use crate::ui::{self, Align, Edges, Element, Font, FontWeight, Radius};
use crate::views::notch::kit as k;

/// Pixels across the lens, and the size it shows each one at.
const CELLS: i32 = 13;
const CELL: f32 = 11.0;

/// `1280 × 720` in a pill like the bar's.
pub fn label(text: &str, scale: f32) -> Option<Pixmap> {
    pill(vec![words(text)], scale)
}

fn words(text: &str) -> Element<()> {
    ui::text(text).valign(Align::Center).with(|s| {
        s.font = Some(Font::Condensed);
        s.font_size = Some(k::BODY);
        s.font_weight = Some(FontWeight::Bold);
    })
}

/// The pills and the lens would melt into something of their own color.
fn outline() -> ui::Color {
    k::text().alpha(0.24)
}

fn pill(children: Vec<Element<()>>, scale: f32) -> Option<Pixmap> {
    let el: Element<()> = ui::row(children).spacing(8.0).halign(Align::Start).valign(Align::Start).with(|s| {
        s.background = Some(k::bg());
        s.color = Some(k::text());
        s.radius = Radius::all(14.0);
        s.padding = Edges::vh(0.0, 12.0);
        s.height = Some(28.0);
        s.border_width = 1.0;
        s.border_color = Some(outline());
    });
    let pm = ui::render_pixmap_scaled(el, 240, 28, Scale::new(scale)).ok()?;
    // Only as wide as what was drawn.
    let used = (0..pm.width()).rev().find(|&x| (0..pm.height()).any(|y| pm.pixel(x, y).is_some_and(|p| p.alpha() > 0)))?;
    pm.clone_rect(tiny_skia::IntRect::from_xywh(0, 0, used + 1, pm.height())?)
}

/// Where the size goes while adjusting: over the selection, or inside when
/// there is no room.
pub fn above(sel: Rect, size: (i32, i32), gap: i32, monitor: Rect) -> (i32, i32) {
    let x = (sel.x + (sel.w - size.0) / 2).clamp(monitor.x, (monitor.right() - size.0).max(monitor.x));
    let over = sel.y - gap - size.1;
    let under = sel.bottom() + gap;
    let y = if over >= monitor.y {
        over
    } else if under + size.1 <= monitor.bottom() {
        under
    } else {
        sel.y + gap
    };
    (x, y)
}

fn circle(x: f32, y: f32, r: f32) -> Option<tiny_skia::Path> {
    let mut p = PathBuilder::new();
    p.push_circle(x, y, r);
    p.finish()
}

fn fill(c: Color) -> Paint<'static> {
    let mut p = Paint { anti_alias: true, ..Paint::default() };
    p.set_color(c);
    p
}

/// A handle: a white dot with a dark edge, visible on anything.
pub fn knob(scale: f32) -> Pixmap {
    let r = (5.0 * scale).max(4.0);
    let side = (r * 2.0 + 2.0 * scale).ceil() as u32 | 1;
    let mut pm = Pixmap::new(side, side).expect("a handle has a size");
    let c = side as f32 / 2.0;
    for (radius, color) in [(r + scale * 0.75, Color::from_rgba8(0, 0, 0, 140)), (r, Color::WHITE)] {
        if let Some(p) = circle(c, c, radius) {
            pm.fill_path(&p, &fill(color), FillRule::Winding, Transform::identity(), None);
        }
    }
    pm
}

pub fn hex([r, g, b]: [u8; 3]) -> String {
    format!("#{r:02X}{g:02X}{b:02X}")
}

fn pixel(img: &Rgb, x: i32, y: i32) -> Option<[u8; 3]> {
    if x < 0 || y < 0 || x >= img.w as i32 || y >= img.h as i32 {
        return None;
    }
    let i = (y as usize * img.w as usize + x as usize) * 3;
    img.data.get(i..i + 3)?.try_into().ok()
}

/// The pixels around `at` enlarged in a circle, the one in the middle
/// framed, and its color under it.
pub fn lens(img: &Rgb, at: (i32, i32), scale: f32) -> Option<Pixmap> {
    let center = pixel(img, at.0, at.1)?;
    let cell = (CELL * scale).round() as i32;
    let side = cell * CELLS;
    let ring = (2.0 * scale).round().max(2.0);
    // Around the ring, for when what is behind has its color.
    let edge = scale.round().max(1.0);
    let rim = ring + edge;
    let mut cells = Pixmap::new(side as u32, side as u32)?;
    let half = CELLS / 2;
    let stride = side as usize * 4;
    let data = cells.data_mut();
    for cy in 0..CELLS {
        for cx in 0..CELLS {
            let [r, g, b] = pixel(img, at.0 + cx - half, at.1 + cy - half).unwrap_or([24, 24, 24]);
            for y in cy * cell..(cy + 1) * cell {
                let i = y as usize * stride + (cx * cell) as usize * 4;
                data[i..i + cell as usize * 4].as_chunks_mut::<4>().0.fill([r, g, b, 255]);
            }
        }
    }
    let name = pill(vec![swatch(center), words(&hex(center))], scale)?;
    let gap = (8.0 * scale) as i32;
    let full = side + 2 * rim as i32;
    let (w, h) = (full.max(name.width() as i32) as u32, (full + gap + name.height() as i32) as u32);
    let mut out = Pixmap::new(w, h)?;
    let (cx, cy) = (w as f32 / 2.0, full as f32 / 2.0);
    let shape = circle(cx, cy, side as f32 / 2.0)?;
    let mut mask = Mask::new(w, h)?;
    mask.fill_path(&shape, FillRule::Winding, true, Transform::identity());
    let left = (w as i32 - side) / 2;
    out.draw_pixmap(left, rim as i32, cells.as_ref(), &PixmapPaint::default(), Transform::identity(), Some(&mask));
    let to = |c: ui::Color| Color::from_rgba8(c.r, c.g, c.b, c.a);
    let line = |pm: &mut Pixmap, path: &tiny_skia::Path, c: Color, width: f32| {
        pm.stroke_path(path, &fill(c), &Stroke { width, ..Stroke::default() }, Transform::identity(), None);
    };
    line(&mut out, &circle(cx, cy, side as f32 / 2.0 + ring / 2.0)?, to(k::bg()), ring);
    line(&mut out, &circle(cx, cy, side as f32 / 2.0 + ring + edge / 2.0)?, to(outline()), edge);
    // Light and dark, so it shows over any color.
    let x = (left + half * cell) as f32;
    let y = rim + (half * cell) as f32;
    for (grow, c) in [(1.5, Color::from_rgba8(0, 0, 0, 160)), (0.5, Color::WHITE)] {
        let g = grow * scale;
        let r = tiny_skia::Rect::from_xywh(x - g, y - g, cell as f32 + 2.0 * g, cell as f32 + 2.0 * g)?;
        line(&mut out, &PathBuilder::from_rect(r), c, scale);
    }
    let nx = (w as i32 - name.width() as i32) / 2;
    out.draw_pixmap(nx, full + gap, name.as_ref(), &PixmapPaint::default(), Transform::identity(), None);
    Some(out)
}

fn swatch([r, g, b]: [u8; 3]) -> Element<()> {
    ui::row(vec![]).valign(Align::Center).with(|s| {
        s.width = Some(14.0);
        s.height = Some(14.0);
        s.radius = Radius::all(7.0);
        s.background = Some(ui::Color { r, g, b, a: 255 });
        s.border_width = 1.0;
        s.border_color = Some(k::line());
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_size_finds_room() {
        let mon = Rect::new(0, 0, 1000, 800);
        assert_eq!(above(Rect::new(100, 100, 200, 100), (80, 30), 10, mon), (160, 60));
        // Against the top: under it. Whole monitor: inside.
        assert_eq!(above(Rect::new(100, 5, 200, 100), (80, 30), 10, mon), (160, 115));
        assert_eq!(above(mon, (80, 30), 10, mon), (460, 10));
        // Never out of the monitor.
        assert_eq!(above(Rect::new(0, 100, 20, 100), (80, 30), 10, mon).0, 0);
    }

    #[test]
    fn colors_read_as_hex() {
        assert_eq!(hex([255, 0, 10]), "#FF000A");
    }

    #[test]
    fn the_lens_shows_the_pixel_under_it_in_the_middle() {
        let mut img = Rgb { w: 20, h: 20, data: vec![10; 20 * 20 * 3] };
        let i = (5 * 20 + 7) * 3;
        img.data[i..i + 3].copy_from_slice(&[200, 100, 50]);
        let pm = lens(&img, (7, 5), 1.0).unwrap();
        let p = pm.pixel(pm.width() / 2, 2 + (CELLS * CELL as i32) as u32 / 2).unwrap();
        assert_eq!((p.red(), p.green(), p.blue()), (200, 100, 50));
        assert!(lens(&img, (40, 5), 1.0).is_none());
    }
}
