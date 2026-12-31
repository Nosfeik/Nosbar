//! The pointer that is drawn over a recording: the one of the desktop's
//! theme (its Xcursor files, or their drawings when the theme has them), or
//! one of our own. Kept at twice the size it is shown at, so it stays sharp
//! wherever it lands, tilted or shrunk by a click.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use tiny_skia::{FillRule, LineCap, LineJoin, Paint, Path as SkPath, PathBuilder, Pixmap, PixmapPaint, Stroke, Transform};

use crate::editor::pixels;
use crate::services::util;

/// The built-in pointers, besides "system".
pub const STYLES: [&str; 5] = ["dark", "light", "round", "dot", "ring"];

/// The size a theme's pointer is drawn for, and the grid of ours.
pub const NOMINAL: f32 = 24.0;
/// Pixels kept per pixel shown.
const FINE: f32 = 2.0;

/// A pointer ready to be placed: `FINE` pixels per pixel.
pub struct Cast {
    pub pix: Pixmap,
    /// The point that points, in its pixels.
    pub hot: (f32, f32),
}

type Key = (String, u32, u32);

pub struct Pointers {
    style: String,
    dirs: Vec<PathBuf>,
    made: Mutex<HashMap<Key, Option<Arc<Cast>>>>,
}

/// Names a shape goes by in the themes, best first.
fn names(shape: &str) -> &'static [&'static str] {
    match shape {
        "text" => &["text", "xterm", "ibeam"],
        "vertical-text" => &["vertical-text", "text", "xterm"],
        "pointer" => &["pointer", "hand2", "hand1", "pointing_hand"],
        "grab" => &["grab", "openhand", "hand1", "fleur"],
        "grabbing" => &["grabbing", "closedhand", "dnd-move", "fleur"],
        "move" | "all-scroll" => &["move", "all-scroll", "fleur", "size_all"],
        "crosshair" | "cell" => &["crosshair", "cross", "tcross"],
        "wait" => &["wait", "watch"],
        "progress" => &["progress", "left_ptr_watch", "half-busy"],
        "help" => &["help", "question_arrow", "whats_this"],
        "not-allowed" | "no-drop" => &["not-allowed", "no-drop", "crossed_circle", "forbidden"],
        "context-menu" => &["context-menu"],
        "copy" => &["copy", "dnd-copy"],
        "alias" => &["alias", "dnd-link", "link"],
        "ew-resize" => &["ew-resize", "size_hor", "sb_h_double_arrow"],
        "ns-resize" => &["ns-resize", "size_ver", "sb_v_double_arrow"],
        "nwse-resize" => &["nwse-resize", "size_fdiag", "bd_double_arrow"],
        "nesw-resize" => &["nesw-resize", "size_bdiag", "fd_double_arrow"],
        "col-resize" => &["col-resize", "split_h", "sb_h_double_arrow", "ew-resize"],
        "row-resize" => &["row-resize", "split_v", "sb_v_double_arrow", "ns-resize"],
        "e-resize" => &["e-resize", "right_side", "ew-resize", "size_hor"],
        "w-resize" => &["w-resize", "left_side", "ew-resize", "size_hor"],
        "n-resize" => &["n-resize", "top_side", "ns-resize", "size_ver"],
        "s-resize" => &["s-resize", "bottom_side", "ns-resize", "size_ver"],
        "nw-resize" => &["nw-resize", "top_left_corner", "nwse-resize", "size_fdiag"],
        "se-resize" => &["se-resize", "bottom_right_corner", "nwse-resize", "size_fdiag"],
        "ne-resize" => &["ne-resize", "top_right_corner", "nesw-resize", "size_bdiag"],
        "sw-resize" => &["sw-resize", "bottom_left_corner", "nesw-resize", "size_bdiag"],
        "zoom-in" => &["zoom-in"],
        "zoom-out" => &["zoom-out"],
        _ => &["default", "left_ptr", "arrow"],
    }
}

/// `gsettings get org.gnome.desktop.interface KEY`, bare.
fn desktop(key: &str) -> Option<String> {
    let out = super::child::command("gsettings").args(["get", "org.gnome.desktop.interface", key]).output().ok()?;
    let s = String::from_utf8(out.stdout).ok()?.trim().trim_matches('\'').to_string();
    (!s.is_empty()).then_some(s)
}

/// How big the desktop's pointer is, in logical pixels.
pub fn desktop_size() -> f32 {
    let size = desktop("cursor-size").or_else(|| std::env::var("XCURSOR_SIZE").ok());
    size.and_then(|s| s.parse().ok()).filter(|s: &f32| (8.0..=256.0).contains(s)).unwrap_or(NOMINAL)
}

fn icon_roots() -> Vec<PathBuf> {
    let home = util::home();
    let data = std::env::var("XDG_DATA_HOME").map_or(home.join(".local/share"), PathBuf::from);
    [data.join("icons"), home.join(".icons"), "/usr/local/share/icons".into(), "/usr/share/icons".into()].into()
}

/// The folders of theme `name` and of the ones it takes after, in order.
fn theme_dirs(name: &str, roots: &[PathBuf]) -> Vec<PathBuf> {
    let mut out = vec![];
    let mut todo = vec![name.to_string()];
    let mut seen: Vec<String> = vec![];
    while let Some(name) = todo.pop() {
        // A name, not a way out of the folder.
        if seen.len() > 16 || seen.contains(&name) || name.is_empty() || name.contains(['/', '\0']) || name == ".." {
            continue;
        }
        for dir in roots.iter().map(|r| r.join(&name)).filter(|d| d.is_dir()) {
            let index = std::fs::read_to_string(dir.join("index.theme")).unwrap_or_default();
            let after = index.lines().find_map(|l| l.trim().strip_prefix("Inherits").map(|r| r.trim_start().trim_start_matches('=').to_string()));
            for a in after.iter().flat_map(|a| a.split([',', ';'])).rev() {
                todo.push(a.trim().to_string());
            }
            out.push(dir);
        }
        seen.push(name);
    }
    out
}

impl Pointers {
    pub fn new(style: &str) -> Pointers {
        let own = STYLES.contains(&style);
        let dirs = if own {
            vec![]
        } else {
            let name = desktop("cursor-theme").or_else(|| std::env::var("XCURSOR_THEME").ok()).unwrap_or_else(|| "default".into());
            let roots = icon_roots();
            let mut dirs = theme_dirs(&name, &roots);
            dirs.extend(theme_dirs("Adwaita", &roots));
            dirs
        };
        Pointers { style: if own { style.into() } else { String::new() }, dirs, made: Mutex::default() }
    }

    /// `shape` for a pointer of `size` pixels (its nominal size), `since` ms
    /// after it took that shape (some move).
    pub fn get(&self, shape: &str, size: f32, since: f64) -> Option<Arc<Cast>> {
        // A zoom goes through every size: one drawing for the close ones.
        let step = (size.clamp(4.0, 1024.0).ln() / 1.06f32.ln()).round() as u32;
        let shown = 1.06f32.powi(step as i32);
        let beat = (since.max(0.0) / 50.0) as u32 % 1200;
        let still = (shape.to_string(), step, u32::MAX);
        let mut made = self.made.lock().unwrap_or_else(|e| e.into_inner());
        for key in [&still, &(shape.to_string(), step, beat)] {
            if let Some(c) = made.get(key) {
                return c.clone();
            }
        }
        if made.len() > 160 {
            made.clear();
        }
        let (cast, moves) = if self.style.is_empty() {
            match themed(&self.dirs, shape, shown * FINE, beat as f64 * 50.0) {
                Some((c, moves)) => (Some(c), moves),
                None => (own("dark", shape, shown * FINE), false),
            }
        } else {
            (own(&self.style, shape, shown * FINE), false)
        };
        let cast = cast.map(Arc::new);
        made.insert(if moves { (still.0, step, beat) } else { still }, cast.clone());
        cast
    }

    /// The scale that shows `get(_, size, _)` at exactly `size`.
    pub fn fit(size: f32) -> f32 {
        let step = (size.clamp(4.0, 1024.0).ln() / 1.06f32.ln()).round() as i32;
        size / 1.06f32.powi(step) / FINE
    }
}

// ------------------------------------------------------------- the theme's

/// One picture of an Xcursor file.
struct Pic {
    size: u32,
    w: u32,
    h: u32,
    hot: (u32, u32),
    delay: u32,
    at: usize,
}

fn u32_at(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(at..at.checked_add(4)?)?.try_into().ok()?))
}

/// The pictures in an Xcursor file.
fn xcursor(b: &[u8]) -> Option<Vec<Pic>> {
    const IMAGE: u32 = 0xfffd_0002;
    if b.get(..4)? != b"Xcur" {
        return None;
    }
    let (header, n) = (u32_at(b, 4)? as usize, u32_at(b, 12)?.min(4096) as usize);
    let mut out = vec![];
    for i in 0..n {
        let toc = header.checked_add(i * 12)?;
        if u32_at(b, toc)? != IMAGE {
            continue;
        }
        let at = u32_at(b, toc + 8)? as usize;
        let field = |i: usize| u32_at(b, at.checked_add(i * 4)?);
        let (w, h) = (field(4)?, field(5)?);
        let px = at.checked_add(36)?;
        if w == 0 || h == 0 || w > 2048 || h > 2048 || b.len() < px.checked_add(w as usize * h as usize * 4)? {
            continue;
        }
        out.push(Pic { size: field(2)?, w, h, hot: (field(6)?.min(w), field(7)?.min(h)), delay: field(8)?, at: px });
    }
    (!out.is_empty()).then_some(out)
}

/// The theme's `shape` at `size` pixels, and whether it moves.
fn themed(dirs: &[PathBuf], shape: &str, size: f32, since: f64) -> Option<(Cast, bool)> {
    for names in [names(shape), names("default")] {
        for dir in dirs {
            for name in names {
                if let Some(c) = drawing(&dir.join("cursors_scalable").join(name), size) {
                    return Some((c, false));
                }
                if let Some(c) = std::fs::read(dir.join("cursors").join(name)).ok().and_then(|b| bitmap(&b, size, since)) {
                    return Some(c);
                }
            }
        }
    }
    None
}

fn bitmap(b: &[u8], size: f32, since: f64) -> Option<(Cast, bool)> {
    let pics = xcursor(b)?;
    // The smallest one that is big enough, or the biggest there is.
    let best = pics.iter().map(|p| p.size).filter(|s| *s as f32 >= size).min().or(pics.iter().map(|p| p.size).max())?;
    let mine: Vec<&Pic> = pics.iter().filter(|p| p.size == best).collect();
    let round: u32 = mine.iter().map(|p| p.delay.max(1)).sum();
    let mut left = (since as u64 % round.max(1) as u64) as u32;
    let mut pick = mine[0];
    for p in &mine {
        pick = p;
        if left < p.delay.max(1) {
            break;
        }
        left -= p.delay.max(1);
    }
    let mut data = Vec::with_capacity((pick.w * pick.h * 4) as usize);
    for px in b[pick.at..pick.at + (pick.w * pick.h * 4) as usize].as_chunks::<4>().0 {
        // ARGB in a little-endian word, premultiplied (or said to be).
        let [b, g, r, a] = *px;
        data.extend([r.min(a), g.min(a), b.min(a), a]);
    }
    let pix = Pixmap::from_vec(data, tiny_skia::IntSize::from_wh(pick.w, pick.h)?)?;
    let k = size / best as f32;
    let (w, h) = ((pick.w as f32 * k).round().max(1.0), (pick.h as f32 * k).round().max(1.0));
    let hot = ((pick.hot.0 as f32 + 0.5) * w / pick.w as f32, (pick.hot.1 as f32 + 0.5) * h / pick.h as f32);
    Some((Cast { pix: pixels::resize(&pix, w as u32, h as u32), hot }, mine.len() > 1))
}

/// A shape some themes also have as a drawing: a folder with an SVG and
/// where its hot point is.
fn drawing(dir: &Path, size: f32) -> Option<Cast> {
    use resvg::usvg;
    let meta: serde_json::Value = serde_json::from_slice(&std::fs::read(dir.join("metadata.json")).ok()?).ok()?;
    let one = meta.get(0)?;
    let file = one["filename"].as_str().filter(|f| !f.contains('/'))?;
    let nominal = one["nominal_size"].as_f64().unwrap_or(24.0) as f32;
    let hot = (one["hotspot_x"].as_f64()? as f32, one["hotspot_y"].as_f64()? as f32);
    let tree = usvg::Tree::from_data(&std::fs::read(dir.join(file)).ok()?, &usvg::Options::default()).ok()?;
    let k = size / nominal.max(1.0);
    let (w, h) = ((tree.size().width() * k).ceil(), (tree.size().height() * k).ceil());
    let mut pix = Pixmap::new(w.clamp(1.0, 4096.0) as u32, h.clamp(1.0, 4096.0) as u32)?;
    resvg::render(&tree, Transform::from_scale(k, k), &mut pix.as_mut());
    Some(Cast { pix, hot: (hot.0 * k, hot.1 * k) })
}

// ------------------------------------------------------------- our own

/// A stroke of a drawing on a 24 by 24 grid.
struct Part {
    path: SkPath,
    /// 0: filled.
    line: f32,
}

fn poly(points: &[(f32, f32)], close: bool) -> Option<SkPath> {
    let mut pb = PathBuilder::new();
    pb.move_to(points[0].0, points[0].1);
    for p in &points[1..] {
        pb.line_to(p.0, p.1);
    }
    if close {
        pb.close();
    }
    pb.finish()
}

fn line(points: &[(f32, f32)], width: f32) -> Option<Part> {
    Some(Part { path: poly(points, false)?, line: width })
}

fn circle(x: f32, y: f32, r: f32) -> Option<SkPath> {
    PathBuilder::from_circle(x, y, r)
}

/// The parts of `shape` and its hot point.
fn parts(shape: &str) -> Option<(Vec<Part>, (f32, f32))> {
    // Two heads joined by a bar, across.
    let arrows = |turn: f32| -> Option<(Vec<Part>, (f32, f32))> {
        let t = Transform::from_rotate_at(turn, 12.0, 12.0);
        let all = [
            line(&[(5.0, 12.0), (19.0, 12.0)], 2.2)?,
            Part { path: poly(&[(1.8, 12.0), (6.6, 7.8), (6.6, 16.2)], true)?, line: 0.0 },
            Part { path: poly(&[(22.2, 12.0), (17.4, 7.8), (17.4, 16.2)], true)?, line: 0.0 },
        ];
        let turned = all.into_iter().map(|p| Some(Part { path: p.path.transform(t)?, line: p.line })).collect::<Option<Vec<_>>>()?;
        Some((turned, (12.0, 12.0)))
    };
    Some(match shape {
        "text" | "vertical-text" => {
            let mut v = vec![line(&[(12.0, 5.0), (12.0, 19.0)], 1.7)?];
            v.push(line(&[(8.8, 3.6), (10.6, 3.8), (12.0, 5.2), (13.4, 3.8), (15.2, 3.6)], 1.7)?);
            v.push(line(&[(8.8, 20.4), (10.6, 20.2), (12.0, 18.8), (13.4, 20.2), (15.2, 20.4)], 1.7)?);
            (v, (12.0, 12.0))
        }
        "crosshair" | "cell" => (vec![line(&[(12.0, 3.0), (12.0, 21.0)], 1.6)?, line(&[(3.0, 12.0), (21.0, 12.0)], 1.6)?], (12.0, 12.0)),
        // A finger up, three folded ones, the thumb and the palm.
        "pointer" => (
            vec![
                line(&[(9.4, 3.6), (9.4, 13.0)], 3.4)?,
                line(&[(12.6, 9.6), (12.6, 13.0)], 3.4)?,
                line(&[(15.6, 10.4), (15.6, 14.0)], 3.2)?,
                line(&[(18.3, 11.8), (18.3, 15.0)], 2.8)?,
                line(&[(5.2, 12.4), (8.6, 16.6)], 3.0)?,
                Part { path: poly(&[(7.7, 11.5), (19.7, 13.5), (19.6, 17.0), (17.4, 21.6), (10.4, 21.6), (7.0, 16.6)], true)?, line: 0.0 },
            ],
            (9.4, 2.4),
        ),
        "grab" | "grabbing" => {
            let up = if shape == "grab" { 0.0 } else { 4.2 };
            (
                vec![
                    line(&[(7.6, 6.0 + up), (7.9, 13.0)], 3.1)?,
                    line(&[(10.9, 4.4 + up), (11.0, 13.0)], 3.1)?,
                    line(&[(14.2, 4.9 + up), (14.1, 13.0)], 3.1)?,
                    line(&[(17.3, 7.0 + up * 0.8), (17.0, 13.0)], 2.8)?,
                    line(&[(4.2 + up * 0.3, 12.8), (8.0, 16.4)], 3.0)?,
                    Part { path: poly(&[(6.4, 11.4), (18.4, 11.4), (18.2, 16.6), (15.8, 21.2), (9.6, 21.2), (6.4, 16.6)], true)?, line: 0.0 },
                ],
                (12.0, 12.0),
            )
        }
        "move" | "all-scroll" => {
            let (mut v, hot) = arrows(0.0)?;
            v.extend(arrows(90.0)?.0);
            (v, hot)
        }
        "ew-resize" | "col-resize" | "e-resize" | "w-resize" => arrows(0.0)?,
        "ns-resize" | "row-resize" | "n-resize" | "s-resize" => arrows(90.0)?,
        "nwse-resize" | "nw-resize" | "se-resize" => arrows(45.0)?,
        "nesw-resize" | "ne-resize" | "sw-resize" => arrows(-45.0)?,
        "not-allowed" | "no-drop" => (vec![Part { path: circle(12.0, 12.0, 7.6)?, line: 2.4 }, line(&[(6.8, 6.8), (17.2, 17.2)], 2.4)?], (12.0, 12.0)),
        "wait" => (vec![Part { path: circle(12.0, 12.0, 7.4)?, line: 2.6 }, line(&[(12.0, 7.4), (12.0, 12.0), (15.0, 13.8)], 1.8)?], (12.0, 12.0)),
        _ => (vec![Part { path: poly(&[(5.0, 2.8), (5.0, 19.0), (9.1, 15.4), (11.8, 21.4), (14.8, 20.1), (12.1, 14.2), (17.6, 13.8)], true)?, line: 0.0 }], (4.6, 2.3)),
    })
}

/// The arrow of "round": one soft triangle with its back pushed in.
fn round_arrow() -> Option<SkPath> {
    let mut pb = PathBuilder::new();
    pb.move_to(5.2, 4.6);
    pb.line_to(19.4, 10.2);
    pb.quad_to(20.6, 11.0, 19.2, 11.8);
    pb.line_to(13.2, 13.6);
    pb.line_to(11.2, 19.6);
    pb.quad_to(10.3, 21.0, 9.6, 19.6);
    pb.close();
    pb.finish()
}

type Rgb = [u8; 3];

/// Every part in one color: first its rim, all of it, then the inside, so
/// that what overlaps reads as one piece.
fn ink(pix: &mut Pixmap, parts: &[Part], t: Transform, inside: Rgb, rim: Rgb, rim_width: f32, join: f32) {
    let color = |c: Rgb| {
        let mut p = Paint::default();
        p.set_color_rgba8(c[0], c[1], c[2], 255);
        p.anti_alias = true;
        p
    };
    let pen = |w: f32| Stroke { width: w, line_cap: LineCap::Round, line_join: LineJoin::Round, ..Default::default() };
    for (c, more) in [(rim, rim_width * 2.0), (inside, 0.0)] {
        let paint = color(c);
        for p in parts {
            if p.line > 0.0 {
                pix.stroke_path(&p.path, &paint, &pen(p.line + more), t, None);
            } else {
                pix.fill_path(&p.path, &paint, FillRule::Winding, t, None);
                pix.stroke_path(&p.path, &paint, &pen(join + more), t, None);
            }
        }
    }
}

/// A soft shadow under what `pix` has, a little below it.
fn grounded(pix: &Pixmap, k: f32) -> Option<Pixmap> {
    let (w, h) = (pix.width() as usize, pix.height() as usize);
    let mut a: Vec<f32> = pix.pixels().iter().map(|p| p.alpha() as f32 / 255.0 * 0.38).collect();
    crate::services::screenshot::edit::gaussian_blur(&mut a, w, h, 0.9 * k);
    let mut out = Pixmap::new(pix.width(), pix.height())?;
    pixels::darken(&mut out, &a, w, h, 1.0, (0.0, (0.7 * k).round()));
    out.draw_pixmap(0, 0, pix.as_ref(), &PixmapPaint::default(), Transform::identity(), None);
    Some(out)
}

/// One of our own at `size` pixels.
fn own(style: &str, shape: &str, size: f32) -> Option<Cast> {
    let k = size / NOMINAL;
    // Room for the rim and the shadow.
    let pad = 4.0;
    let side = ((24.0 + 2.0 * pad) * k).ceil() as u32;
    let mut pix = Pixmap::new(side, side)?;
    let t = Transform::from_row(k, 0.0, 0.0, k, pad * k, pad * k);
    let (black, white) = ([22, 22, 26], [255, 255, 255]);
    let hot = match style {
        "dot" | "ring" => {
            let mut p = Paint { anti_alias: true, ..Default::default() };
            if style == "dot" {
                p.set_color_rgba8(255, 255, 255, 235);
                pix.fill_path(&circle(12.0, 12.0, 7.0)?, &p, FillRule::Winding, t, None);
                p.set_color_rgba8(22, 22, 26, 60);
                pix.stroke_path(&circle(12.0, 12.0, 7.3)?, &p, &Stroke { width: 0.7, ..Default::default() }, t, None);
            } else {
                p.set_color_rgba8(22, 22, 26, 110);
                pix.stroke_path(&circle(12.0, 12.0, 8.0)?, &p, &Stroke { width: 3.4, ..Default::default() }, t, None);
                p.set_color_rgba8(255, 255, 255, 255);
                pix.stroke_path(&circle(12.0, 12.0, 8.0)?, &p, &Stroke { width: 2.0, ..Default::default() }, t, None);
                pix.fill_path(&circle(12.0, 12.0, 1.7)?, &p, FillRule::Winding, t, None);
            }
            (12.0, 12.0)
        }
        "round" if parts(shape)?.0.len() == 1 => {
            ink(&mut pix, &[Part { path: round_arrow()?, line: 0.0 }], t, [58, 116, 255], white, 1.5, 2.6);
            (4.2, 3.6)
        }
        _ => {
            let (parts, hot) = parts(shape)?;
            let (inside, rim) = match style {
                "light" => (white, black),
                "round" => ([58, 116, 255], white),
                _ => (black, white),
            };
            ink(&mut pix, &parts, t, inside, rim, if style == "light" { 1.0 } else { 1.25 }, 0.6);
            hot
        }
    };
    Some(Cast { pix: grounded(&pix, k)?, hot: ((hot.0 + pad) * k, (hot.1 + pad) * k) })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An Xcursor file with a picture of each size, all of one color.
    fn file(pics: &[(u32, u32, [u8; 4])]) -> Vec<u8> {
        let word = |v: u32| v.to_le_bytes();
        let mut b = b"Xcur".to_vec();
        b.extend([word(16), word(0x10000), word(pics.len() as u32)].concat());
        let mut at = 16 + 12 * pics.len();
        for (size, ..) in pics {
            b.extend([word(0xfffd_0002), word(*size), word(at as u32)].concat());
            at += 36 + (size * size * 4) as usize;
        }
        for (size, delay, c) in pics {
            b.extend([word(36), word(0xfffd_0002), word(*size), word(1), word(*size), word(*size), word(size / 4), word(size / 2), word(*delay)].concat());
            for _ in 0..size * size {
                b.extend(c);
            }
        }
        b
    }

    #[test]
    fn a_theme_file_gives_the_closest_size_and_its_hot_point() {
        let b = file(&[(24, 0, [255, 0, 0, 255]), (48, 0, [0, 255, 0, 255])]);
        let (c, moves) = bitmap(&b, 30.0, 0.0).unwrap();
        assert_eq!((c.pix.width(), moves), (30, false));
        // The 48 one, green, made smaller: never a small one blown up.
        assert_eq!(c.pix.pixels()[15 * 30 + 15].green(), 255);
        assert!((c.hot.0 - 7.8).abs() < 0.1 && (c.hot.1 - 15.3).abs() < 0.1);
        assert_eq!(bitmap(&b, 96.0, 0.0).unwrap().0.pix.width(), 96);
    }

    #[test]
    fn a_moving_one_moves_and_a_broken_one_does_nothing() {
        let b = file(&[(24, 100, [255, 0, 0, 255]), (24, 50, [0, 255, 0, 255])]);
        let blue = |ms: f64| bitmap(&b, 24.0, ms).unwrap().0.pix.pixels()[0].blue();
        assert_eq!((blue(0.0), blue(99.0), blue(100.0), blue(151.0)), (255, 255, 0, 255));
        assert!(bitmap(&b, 24.0, 0.0).unwrap().1);
        for cut in [0, 3, 15, 20, 60, 100] {
            assert!(bitmap(&b[..cut], 24.0, 0.0).is_none());
        }
        let mut mad = b.clone();
        mad[12..16].fill(0xff);
        assert!(bitmap(&mad, 24.0, 0.0).is_none());
    }

    #[test]
    fn every_built_in_one_has_every_shape_in_its_place() {
        for style in STYLES {
            for shape in ["default", "text", "pointer", "grab", "grabbing", "move", "ew-resize", "nesw-resize", "crosshair", "not-allowed", "wait", "whatever"] {
                let c = own(style, shape, 48.0).unwrap_or_else(|| panic!("{style} {shape}"));
                let inked = c.pix.pixels().iter().filter(|p| p.alpha() > 200).count();
                assert!(inked > 60, "{style} {shape} is empty");
                assert!(c.hot.0 > 0.0 && c.hot.0 < c.pix.width() as f32);
                // Nothing cut at the edges.
                let (w, h) = (c.pix.width() as usize, c.pix.height() as usize);
                let px = c.pix.pixels();
                assert!((0..w).all(|x| px[x].alpha() < 8 && px[(h - 1) * w + x].alpha() < 8), "{style} {shape} is cut");
                assert!((0..h).all(|y| px[y * w].alpha() < 8 && px[y * w + w - 1].alpha() < 8), "{style} {shape} is cut");
            }
        }
        let p = Pointers::new("dark");
        assert!(Arc::ptr_eq(&p.get("text", 40.0, 0.0).unwrap(), &p.get("text", 40.4, 900.0).unwrap()));
        assert!((Pointers::fit(40.0) * FINE - 1.0).abs() < 0.04);
    }

    #[test]
    fn themes_take_after_others() {
        let root = std::env::temp_dir().join(format!("nosbar-cursors-{}", std::process::id()));
        for (name, after) in [("a", "b,c"), ("b", "a"), ("c", "../../etc")] {
            std::fs::create_dir_all(root.join(name)).unwrap();
            std::fs::write(root.join(name).join("index.theme"), format!("[Icon Theme]\nInherits={after}\n")).unwrap();
        }
        let dirs = theme_dirs("a", std::slice::from_ref(&root));
        assert_eq!(dirs, ["a", "b", "c"].map(|n| root.join(n)));
        let _ = std::fs::remove_dir_all(&root);
    }
}
