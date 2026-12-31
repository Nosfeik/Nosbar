//! Text of the text and number tools as vector paths (cosmic-text glyph
//! outlines), so it scales with the zoom and the export and can have an
//! outline like Gradia's.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use cosmic_text::{Attrs, Buffer, Command, Family, FontSystem, Metrics, Shaping, SwashCache, Weight};
use tiny_skia::{Path, PathBuilder, Transform};

use super::tools::FontKind;

/// One laid-out line: its glyphs as a path with the origin at the line's
/// top-left corner.
#[derive(Debug)]
pub struct Line {
    pub w: f32,
    pub h: f32,
    pub path: Option<Path>,
}

#[derive(Debug)]
pub struct Layout {
    pub lines: Vec<Line>,
    pub w: f32,
    pub h: f32,
}

struct Fonts {
    system: FontSystem,
    swash: SwashCache,
    cache: HashMap<(String, FontKind, bool, u32), Arc<Layout>>,
}

static FONTS: Mutex<Option<Fonts>> = Mutex::new(None);

fn with_fonts<T>(f: impl FnOnce(&mut Fonts) -> T) -> T {
    let mut g = FONTS.lock().unwrap_or_else(|e| e.into_inner());
    let fonts = g.get_or_insert_with(|| Fonts { system: FontSystem::new(), swash: SwashCache::new(), cache: HashMap::new() });
    f(fonts)
}

/// Load the system fonts ahead of the first text (it takes a moment).
pub fn warm() {
    with_fonts(|_| ());
}

fn family(kind: FontKind) -> Family<'static> {
    match kind {
        FontKind::Sans => Family::SansSerif,
        FontKind::Serif => Family::Serif,
        FontKind::Mono => Family::Monospace,
        FontKind::Bar => Family::Name("Ubuntu Nerd Font"),
    }
}

fn line(fonts: &mut Fonts, text: &str, kind: FontKind, bold: bool, px: f32) -> Line {
    let mut buffer = Buffer::new_empty(Metrics::new(px, px * 1.25));
    buffer.set_size(None, None);
    let mut attrs = Attrs::new().family(family(kind));
    if bold {
        attrs = attrs.weight(Weight::BOLD);
    }
    // An empty line still has a height (the caret's).
    let shown = if text.is_empty() { " " } else { text };
    buffer.set_text(shown, &attrs, Shaping::Advanced, None);
    buffer.shape_until_scroll(&mut fonts.system, false);
    let mut pb = PathBuilder::new();
    let (mut w, mut h) = (0.0f32, px * 1.25);
    if let Some(run) = buffer.layout_runs().next() {
        w = w.max(run.line_w);
        h = run.line_height;
        for g in run.glyphs {
            let phys = g.physical((0.0, 0.0), 1.0);
            let ox = g.x + g.font_size * g.x_offset;
            let oy = run.line_y + g.y - g.font_size * g.y_offset;
            let Some(cmds) = fonts.swash.get_outline_commands(&mut fonts.system, phys.cache_key) else {
                continue;
            };
            for c in cmds {
                match *c {
                    Command::MoveTo(p) => pb.move_to(ox + p.x, oy - p.y),
                    Command::LineTo(p) => pb.line_to(ox + p.x, oy - p.y),
                    Command::QuadTo(a, p) => pb.quad_to(ox + a.x, oy - a.y, ox + p.x, oy - p.y),
                    Command::CurveTo(a, b, p) => pb.cubic_to(ox + a.x, oy - a.y, ox + b.x, oy - b.y, ox + p.x, oy - p.y),
                    Command::Close => pb.close(),
                }
            }
        }
    }
    if text.is_empty() {
        w = 0.0;
    }
    Line { w, h, path: pb.finish() }
}

/// `text` (lines split on '\n') in `kind` at `px` pixels, cached.
pub fn layout(text: &str, kind: FontKind, bold: bool, px: f32) -> Arc<Layout> {
    with_fonts(|fonts| {
        let key = (text.to_string(), kind, bold, px.to_bits());
        if let Some(l) = fonts.cache.get(&key) {
            return l.clone();
        }
        let lines: Vec<Line> = text.split('\n').map(|l| line(fonts, l, kind, bold, px)).collect();
        let w = lines.iter().map(|l| l.w).fold(0.0, f32::max);
        let h = lines.iter().map(|l| l.h).sum();
        let l = Arc::new(Layout { lines, w, h });
        if fonts.cache.len() > 96 {
            fonts.cache.clear();
        }
        fonts.cache.insert(key, l.clone());
        l
    })
}

/// Gradia's text placement: lines centered on `x`, the block ending at `y`.
/// Each line's top-left corner and size, in the same units as `l`.
pub fn line_boxes(l: &Layout, x: f32, y: f32) -> Vec<(f32, f32, f32, f32)> {
    let mut top = y - l.h;
    l.lines
        .iter()
        .map(|ln| {
            let b = (x - ln.w / 2.0, top, ln.w, ln.h);
            top += ln.h;
            b
        })
        .collect()
}

/// The glyphs of every line placed like `line_boxes`, as one path.
pub fn placed_path(l: &Layout, x: f32, y: f32) -> Option<Path> {
    let mut pb = PathBuilder::new();
    for (ln, (lx, ly, _, _)) in l.lines.iter().zip(line_boxes(l, x, y)) {
        if let Some(p) = ln.path.as_ref().and_then(|p| p.clone().transform(Transform::from_translate(lx, ly))) {
            pb.push_path(&p);
        }
    }
    pb.finish()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_stack_and_center() {
        let l = layout("Hola\nmundo largo", FontKind::Sans, false, 40.0);
        assert_eq!(l.lines.len(), 2);
        assert!(l.lines[1].w > l.lines[0].w && l.lines[0].w > 0.0);
        assert!((l.h - (l.lines[0].h + l.lines[1].h)).abs() < 1e-3);
        let boxes = line_boxes(&l, 100.0, 200.0);
        assert!((boxes[0].0 + boxes[0].2 / 2.0 - 100.0).abs() < 1e-3);
        assert!((boxes[1].1 + boxes[1].3 - 200.0).abs() < 1e-3);
        let p = placed_path(&l, 100.0, 200.0).expect("glyphs");
        let b = p.bounds();
        assert!(b.bottom() <= 200.0 + 1.0 && b.top() >= 200.0 - l.h - 1.0);
        // Empty text: no width, a caret's height.
        let e = layout("", FontKind::Sans, false, 40.0);
        assert_eq!(e.w, 0.0);
        assert!(e.h > 0.0);
    }
}
