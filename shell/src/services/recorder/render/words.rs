//! Text over the video with any installed font, kept as outlines so it is
//! sharp at every zoom, and the plates and shadows that let it be read.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use cosmic_text::{Align, Attrs, Buffer, Command, Family, FontSystem, Metrics, Shaping, SwashCache, SwashContent, Weight, Wrap};
use tiny_skia::{FillRule, FilterQuality, Mask, Paint, Path, PathBuilder, Pixmap, PixmapPaint, Transform};

use super::back::Rgba;
use crate::editor::pixels;

/// Everything is laid out at this many pixels and scaled when drawn.
const EM: f32 = 100.0;

/// A laid out text, its corner at 0, 0, in `EM`s of 100.
pub struct Words {
    pub w: f32,
    pub h: f32,
    path: Option<Path>,
    /// Emoji: pictures, with where they go.
    pics: Vec<(f32, f32, Pixmap)>,
    parts: Vec<Part>,
}

/// One of its words, as `split_whitespace` finds them.
#[derive(Default)]
pub struct Part {
    path: Option<Path>,
    /// Its place in `pics`.
    pics: Vec<usize>,
    /// The row it is on, and its left and right there; more than one when it
    /// had to be broken.
    pub on: Vec<(usize, f32, f32)>,
}

/// The height of a row, in the same measure.
pub const ROW: f32 = EM * 1.25;

type Key = (String, String, bool, bool, u32);

struct Fonts {
    system: FontSystem,
    swash: SwashCache,
    kept: HashMap<Key, Arc<Words>>,
}

static FONTS: Mutex<Option<Fonts>> = Mutex::new(None);

/// Read the installed fonts ahead of the first text: it takes a moment.
pub fn warm() {
    let _ = words(" ", Hand { font: "", bold: true, center: false, wrap: None });
}

/// How a text is written.
#[derive(Clone, Copy, Debug)]
pub struct Hand<'a> {
    /// A family; empty: the shell's own.
    pub font: &'a str,
    pub bold: bool,
    pub center: bool,
    /// Longest line, in ems.
    pub wrap: Option<f32>,
}

pub fn words(text: &str, hand: Hand) -> Arc<Words> {
    let mut g = FONTS.lock().unwrap_or_else(|e| e.into_inner());
    let fonts = g.get_or_insert_with(|| Fonts { system: FontSystem::new(), swash: SwashCache::new(), kept: HashMap::new() });
    let wrap = hand.wrap.filter(|w| w.is_finite()).map(|w| w.max(1.0) * EM);
    let key = (text.to_string(), hand.font.to_string(), hand.bold, hand.center, wrap.map_or(0, |w| w.to_bits()));
    if let Some(w) = fonts.kept.get(&key) {
        return w.clone();
    }
    let made = Arc::new(fonts.lay(text, hand, wrap));
    if fonts.kept.len() > 200 {
        fonts.kept.clear();
    }
    fonts.kept.insert(key, made.clone());
    made
}

impl Fonts {
    fn lay(&mut self, text: &str, hand: Hand, wrap: Option<f32>) -> Words {
        let family = match hand.font {
            "" => Family::Name("Ubuntu Nerd Font"),
            "sans" | "sans-serif" => Family::SansSerif,
            "serif" => Family::Serif,
            "mono" | "monospace" => Family::Monospace,
            name => Family::Name(name),
        };
        let mut attrs = Attrs::new().family(family);
        if hand.bold {
            attrs = attrs.weight(Weight::BOLD);
        }
        let mut b = Buffer::new_empty(Metrics::new(EM, EM * 1.25));
        b.set_wrap(if wrap.is_some() { Wrap::WordOrGlyph } else { Wrap::None });
        b.set_size(wrap, None);
        b.set_text(text, &attrs, Shaping::Advanced, None);
        b.shape_until_scroll(&mut self.system, false);
        let mut widest = b.layout_runs().map(|r| r.line_w).fold(0.0, f32::max);
        if hand.center && b.layout_runs().count() > 1 {
            // Centered in its own width, not in the room it had.
            b.set_size(Some(widest.ceil() + 1.0), None);
            for l in &mut b.lines {
                l.set_align(Some(Align::Center));
            }
            b.shape_until_scroll(&mut self.system, false);
            widest = widest.ceil() + 1.0;
        }
        let mut pb = PathBuilder::new();
        let mut pics = vec![];
        let mut h = 0.0f32;
        // Where each word begins and ends in its line, and which one it is.
        let mut n = 0;
        let own: Vec<Vec<(usize, usize, usize)>> = text
            .split('\n')
            .map(|line| {
                line.split_whitespace()
                    .map(|w| {
                        let from = w.as_ptr() as usize - line.as_ptr() as usize;
                        n += 1;
                        (from, from + w.len(), n - 1)
                    })
                    .collect()
            })
            .collect();
        let mut parts: Vec<(PathBuilder, Part)> = (0..n).map(|_| Default::default()).collect();
        for (row, run) in b.layout_runs().enumerate() {
            h = h.max(run.line_top + run.line_height);
            for g in run.glyphs {
                let word = own.get(run.line_i).and_then(|l| l.iter().find(|w| (w.0..w.1).contains(&g.start))).map(|w| w.2);
                let mut part = word.and_then(|n| parts.get_mut(n));
                if let Some((_, p)) = &mut part {
                    match p.on.last_mut() {
                        Some(on) if on.0 == row => (on.1, on.2) = (on.1.min(g.x), on.2.max(g.x + g.w)),
                        _ => p.on.push((row, g.x, g.x + g.w)),
                    }
                }
                let at = g.physical((0.0, 0.0), 1.0);
                let ox = g.x + g.font_size * g.x_offset;
                let oy = run.line_y + g.y - g.font_size * g.y_offset;
                if let Some(cmds) = self.swash.get_outline_commands(&mut self.system, at.cache_key) {
                    trace(&mut pb, cmds, ox, oy);
                    if let Some((pb, _)) = &mut part {
                        trace(pb, cmds, ox, oy);
                    }
                    if !cmds.is_empty() {
                        continue;
                    }
                }
                let Some(img) = self.swash.get_image(&mut self.system, at.cache_key) else { continue };
                if img.content != SwashContent::Color {
                    continue;
                }
                let place = img.placement;
                if let Some(pm) = crate::editor::frame::pixmap_from_rgba(place.width, place.height, img.data.clone()) {
                    if let Some((_, p)) = &mut part {
                        p.pics.push(pics.len());
                    }
                    pics.push((at.x as f32 + place.left as f32, run.line_y + at.y as f32 - place.top as f32, pm));
                }
            }
        }
        let parts = parts.into_iter().map(|(pb, p)| Part { path: pb.finish(), ..p }).collect();
        Words { w: widest, h, path: pb.finish(), pics, parts }
    }
}

/// The outline of a letter whose corner is at `x`, `y`.
fn trace(pb: &mut PathBuilder, cmds: &[Command], x: f32, y: f32) {
    for c in cmds {
        match *c {
            Command::MoveTo(p) => pb.move_to(x + p.x, y - p.y),
            Command::LineTo(p) => pb.line_to(x + p.x, y - p.y),
            Command::QuadTo(a, p) => pb.quad_to(x + a.x, y - a.y, x + p.x, y - p.y),
            Command::CurveTo(a, b, p) => pb.cubic_to(x + a.x, y - a.y, x + b.x, y - b.y, x + p.x, y - p.y),
            Command::Close => pb.close(),
        }
    }
}

impl Words {
    /// Its words, in order.
    pub fn parts(&self) -> &[Part] {
        &self.parts
    }

    /// Only word `n`, where it is in the whole and with `more` done to it
    /// there; inside of `mask`, if there is one.
    pub fn draw_part(&self, n: usize, pm: &mut Pixmap, (at, px): ((f32, f32), f32), more: Transform, color: Rgba, mask: Option<&Mask>) {
        let Some(part) = self.parts.get(n) else { return };
        let k = px / EM;
        let t = more.pre_concat(Transform::from_row(k, 0.0, 0.0, k, at.0, at.1));
        if let Some(path) = &part.path {
            let mut p = Paint { anti_alias: true, ..Default::default() };
            p.set_color_rgba8(color[0], color[1], color[2], color[3]);
            pm.fill_path(path, &p, FillRule::Winding, t, mask);
        }
        let look = PixmapPaint { opacity: color[3] as f32 / 255.0, quality: FilterQuality::Bilinear, ..Default::default() };
        for (x, y, pic) in part.pics.iter().filter_map(|i| self.pics.get(*i)) {
            pm.draw_pixmap(0, 0, pic.as_ref(), &look, t.pre_translate(*x, *y), mask);
        }
    }

    /// Drawn with its corner at `at` and letters `px` tall.
    pub fn draw(&self, pm: &mut Pixmap, at: (f32, f32), px: f32, color: Rgba) {
        let k = px / EM;
        let t = Transform::from_row(k, 0.0, 0.0, k, at.0, at.1);
        if let Some(path) = &self.path {
            let mut p = Paint { anti_alias: true, ..Default::default() };
            p.set_color_rgba8(color[0], color[1], color[2], color[3]);
            pm.fill_path(path, &p, FillRule::Winding, t, None);
        }
        let look = PixmapPaint { opacity: color[3] as f32 / 255.0, quality: FilterQuality::Bilinear, ..Default::default() };
        for (x, y, pic) in &self.pics {
            pm.draw_pixmap(0, 0, pic.as_ref(), &look, t.pre_translate(*x, *y), None);
        }
    }
}

/// Put a soft shadow under what `pm` has: `blur` pixels wide, `drop` lower.
pub fn shade(pm: &Pixmap, blur: f32, drop: f32, alpha: f32) -> Option<Pixmap> {
    // At a fraction of the size: nobody will tell, it is blurred.
    let d = (blur / 2.0).floor().max(1.0);
    let small = if d > 1.0 {
        pixels::resize(pm, (pm.width() as f32 / d).ceil() as u32, (pm.height() as f32 / d).ceil() as u32)
    } else {
        pm.clone()
    };
    let (w, h) = (small.width() as usize, small.height() as usize);
    let mut a: Vec<f32> = small.pixels().iter().map(|p| p.alpha() as f32 / 255.0 * alpha).collect();
    crate::services::screenshot::edit::gaussian_blur(&mut a, w, h, blur / d);
    let mut out = Pixmap::new(pm.width(), pm.height())?;
    pixels::darken(&mut out, &a, w, h, pm.width() as f32 / w as f32, (0.0, drop));
    out.draw_pixmap(0, 0, pm.as_ref(), &PixmapPaint::default(), Transform::identity(), None);
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    const PLAIN: Hand = Hand { font: "", bold: false, center: false, wrap: None };

    #[test]
    fn wraps_breaks_and_keeps_its_size() {
        let one = words("Una línea", PLAIN);
        let two = words("Una línea\ny otra", PLAIN);
        assert!(one.w > 0.0 && (two.h - one.h * 2.0).abs() < 1.0);
        let wrapped = words("palabras que no caben en una sola línea", Hand { wrap: Some(6.0), ..PLAIN });
        assert!(wrapped.w <= 600.0 && wrapped.h > one.h * 1.5);
        assert!(words("", PLAIN).path.is_none());
    }

    #[test]
    fn its_words_one_by_one_are_all_of_it() {
        let text = "Abre  los\najustes 🎉 ya";
        let w = words(text, Hand { center: true, ..PLAIN });
        let on: Vec<_> = w.parts().iter().map(|p| p.on.clone()).collect();
        assert_eq!(on.iter().map(|o| (o.len(), o[0].0)).collect::<Vec<_>>(), [(1, 0), (1, 0), (1, 1), (1, 1), (1, 1)]);
        assert!(on[0][0].2 <= on[1][0].1 && on[2][0].2 <= on[3][0].1 && on[1][0].2 <= w.w + 0.5);
        let mut whole = Pixmap::new(400, 120).unwrap();
        let mut pieces = whole.clone();
        w.draw(&mut whole, (10.0, 5.0), 40.0, [255; 4]);
        for n in 0..5 {
            w.draw_part(n, &mut pieces, ((10.0, 5.0), 40.0), Transform::identity(), [255; 4], None);
        }
        let far = whole.data().iter().zip(pieces.data()).map(|(a, b)| a.abs_diff(*b)).max();
        assert!(far <= Some(2), "{far:?}");
        // Broken by the room it has, it is still one word on two rows.
        let w = words("Electroencefalografista", Hand { wrap: Some(5.0), ..PLAIN });
        assert!(w.parts().len() == 1 && w.parts()[0].on.len() > 1);
    }

    #[test]
    fn draws_where_it_is_told_in_its_color() {
        let mut pm = Pixmap::new(400, 80).unwrap();
        let w = words("Hola", PLAIN);
        w.draw(&mut pm, (200.0, 10.0), 40.0, [255, 0, 0, 255]);
        let inked: Vec<(usize, u8)> = pm.pixels().iter().enumerate().filter(|(_, p)| p.alpha() > 128).map(|(i, p)| (i % 400, p.red())).collect();
        assert!(!inked.is_empty() && inked.iter().all(|(x, r)| *x >= 199 && *x <= 201 + (w.w * 0.4) as usize && *r > 120));
        let shaded = shade(&pm, 4.0, 1.0, 0.5).unwrap();
        assert!(shaded.pixels().iter().filter(|p| p.alpha() > 0).count() > inked.len() * 2);
    }
}
