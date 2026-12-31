//! Fingerprint of what a window would paint, to skip identical frames.

use std::hash::{Hash, Hasher};

use super::element::{Element, Kind, Style};
use super::layout::child_at;
use super::state::ViewState;

/// Fx-style word hash for transient frame fingerprints (not untrusted keys).
#[derive(Default)]
pub struct FrameHasher(u64);
/// For what is looked up on every frame.
pub type FastMap<K, V> = std::collections::HashMap<K, V, std::hash::BuildHasherDefault<FrameHasher>>;
impl FrameHasher {
    fn add(&mut self, word: u64) {
        self.0 = (self.0.rotate_left(5) ^ word).wrapping_mul(0x517cc1b727220a95);
    }
}
impl Hasher for FrameHasher {
    fn finish(&self) -> u64 {
        // The table picks its bucket with the low bits, the weakest here.
        self.0.rotate_left(26)
    }
    fn write(&mut self, bytes: &[u8]) {
        // Distinguish a short tail from the same bytes followed by NULs.
        self.add(bytes.len() as u64);
        let (words, rest) = bytes.as_chunks::<8>();
        for word in words {
            self.add(u64::from_le_bytes(*word));
        }
        if !rest.is_empty() {
            let mut tail = [0; 8];
            tail[..rest.len()].copy_from_slice(rest);
            self.add(u64::from_le_bytes(tail));
        }
    }
    fn write_u8(&mut self, v: u8) {
        self.add(v as u64);
    }
    fn write_u16(&mut self, v: u16) {
        self.add(v as u64);
    }
    fn write_u32(&mut self, v: u32) {
        self.add(v as u64);
    }
    fn write_u64(&mut self, v: u64) {
        self.add(v);
    }
    fn write_usize(&mut self, v: usize) {
        self.add(v as u64);
    }
}

fn f(h: &mut impl Hasher, v: f32) {
    v.to_bits().hash(h);
}

fn styled(h: &mut impl Hasher, s: &Style, margin: super::element::Edges) {
    fn edges(h: &mut impl Hasher, e: super::element::Edges) {
        for v in [e.top, e.right, e.bottom, e.left] {
            f(h, v);
        }
    }
    fn shadow(h: &mut impl Hasher, s: &super::element::Shadow) {
        for v in [s.x, s.y, s.blur, s.spread] {
            f(h, v);
        }
        (s.color, s.inset).hash(h);
    }
    (
        (s.background, s.made),
        s.border_color,
        (s.color, s.raw_color),
        s.font.map(|f| f as u8),
        s.font_weight.map(|f| f as u8),
        s.hug.map(|f| f as u8),
    )
        .hash(h);
    for v in [
        s.border_width,
        s.radius.tl,
        s.radius.tr,
        s.radius.br,
        s.radius.bl,
        s.joint,
        s.opacity,
    ] {
        f(h, v);
    }
    edges(h, s.padding);
    edges(h, margin);
    s.border_sides.is_some().hash(h);
    if let Some(e) = s.border_sides {
        edges(h, e);
    }
    for v in [
        s.min_width,
        s.min_height,
        s.width,
        s.height,
        s.max_width,
        s.max_height,
        s.font_size,
    ] {
        v.map(f32::to_bits).hash(h);
    }
    s.shadows.len().hash(h);
    for sh in &s.shadows {
        shadow(h, sh);
    }
    s.text_shadow.is_some().hash(h);
    if let Some(sh) = s.text_shadow {
        shadow(h, &sh);
    }
    s.image_position
        .map(|(x, y)| (x.to_bits(), y.to_bits()))
        .hash(h);
    s.meter.map(|(v, c)| (v.to_bits(), c)).hash(h);
    f(h, s.rim);
    s.on_page.hash(h);
    s.lit.map(|g| (g.more.to_bits(), g.color)).hash(h);
    f(h, s.past.0);
    f(h, s.past.1);
}

fn own<M>(el: &Element<M>, vs: &ViewState, path: &[u32], h: &mut impl Hasher, structure: bool) {
    own_at(el, vs, path, h, structure, true);
}

/// `at`: also where it is, that is its margin and how far a list is.
fn own_at<M>(el: &Element<M>, vs: &ViewState, path: &[u32], h: &mut impl Hasher, structure: bool, at: bool) {
    el.visible.hash(h);
    if !el.visible {
        return;
    }
    let style = |h: &mut _, s: &Style| styled(h, s, if at { s.margin } else { super::element::Edges::ZERO });
    style(h, &el.style);
    if el.style.made == super::element::Made::Glass {
        vs.glass.hash(h);
    }
    (el.halign as u8, el.valign as u8, el.expand, el.clips, el.shows as u8).hash(h);
    if let Some(s) = &el.hover {
        if vs.is_hovered(path) {
            style(h, s);
        }
    }
    if let Some(s) = &el.pressed {
        if vs.is_pressed(path) {
            style(h, s);
        }
    }
    if let Some(t) = vs.icons.drops.at(path) {
        t.bits().hash(h);
    }
    if let Some(l) = &super::glass::lens::has(el, path) {
        l.told(h);
        // (Where it is now is of `damage`, which paints only that.)
        if structure {
            super::glass::lens::now_of(l).bits().hash(h);
        }
    }
    if el.lifted.is_some() {
        super::style::lit(el, vs, path).hash(h);
    }
    std::mem::discriminant(&el.kind).hash(h);
    match &el.kind {
        Kind::Box {
            dir,
            spacing,
            homogeneous,
            children,
        } => {
            (*dir as u8, *homogeneous).hash(h);
            if structure {
                children.len().hash(h);
            }
            f(h, *spacing);
        }
        Kind::CenterBox {
            dir,
            start,
            center,
            end,
            halfway,
        } => {
            (*dir as u8, start.is_some(), center.is_some(), end.is_some(), halfway.map(f32::to_bits)).hash(h);
        }
        Kind::Overlay { children } => {
            if structure {
                children.len().hash(h);
            }
        }
        Kind::Text {
            text,
            ellipsize,
            wrap,
            angle,
            limit_chars,
        } => {
            (text, *ellipsize as u8, wrap, limit_chars).hash(h);
            f(h, *angle);
            for v in vs.icons.at(path, text).iter().flat_map(|(_, at)| *at) {
                f(h, *v);
            }
        }
        Kind::Image { path, cover } => (path, cover).hash(h),
        Kind::Icon { name, size } => {
            name.hash(h);
            f(h, *size);
        }
        Kind::Slider {
            value,
            dir,
            track,
            fill,
            knob,
            grip,
            thickness,
            ..
        } => {
            (*dir as u8, track, fill, knob, grip).hash(h);
            f(h, *value);
            f(h, *thickness);
        }
        Kind::Ring {
            value,
            thickness,
            track,
            fill,
            child,
        } => {
            (track, fill, child.is_some()).hash(h);
            f(h, *value);
            f(h, *thickness);
        }
        Kind::Progress {
            value,
            dir,
            track,
            fill,
            thickness,
        } => {
            (*dir as u8, track, fill).hash(h);
            f(h, *value);
            f(h, *thickness);
        }
        Kind::Input {
            key,
            value,
            placeholder,
            masked,
            ..
        } => {
            (key, value, placeholder, masked, vs.cursor.get(key), vs.anchor.get(key)).hash(h);
            let focused = vs.has_focus(key);
            (focused, focused && vs.blink_on).hash(h);
        }
        Kind::TextArea { key, area, colors, .. } => {
            let focused = vs.has_focus(key);
            (area, colors, focused, focused && vs.blink_on).hash(h);
        }
        Kind::Scroll { key, bar, .. } => {
            f(h, if at { vs.scroll_offset(key) } else { 0.0 });
            bar.hash(h);
        }
        Kind::Spacer => {}
        Kind::Canvas { gen, .. } => gen.hash(h),
    }
}

pub fn local_hash<M>(el: &Element<M>, vs: &ViewState, path: &[u32]) -> u64 {
    let mut h = FrameHasher::default();
    own(el, vs, path, &mut h, false);
    h.finish()
}

/// The same wherever it is: a list that scrolled, and what is in it.
pub fn placeless_hash<M>(el: &Element<M>, vs: &ViewState, path: &[u32]) -> u64 {
    let mut h = FrameHasher::default();
    own_at(el, vs, path, &mut h, false, false);
    h.finish()
}

fn rec<M>(el: &Element<M>, vs: &ViewState, path: &mut Vec<u32>, h: &mut impl Hasher) {
    own(el, vs, path, h, true);
    if !el.visible {
        return;
    }
    let n = super::layout::child_count(el);
    for i in 0..n {
        if let Some(c) = child_at(el, i) {
            path.push(i as u32);
            rec(c, vs, path, h);
            path.pop();
        }
    }
}

/// Hash of everything that affects the pixels of `root` at `w`x`h`.
#[cfg(test)]
pub fn frame_hash<M>(root: &Element<M>, vs: &ViewState, w: u32, h: u32) -> u64 {
    frame_hash_with_path(root, vs, w, h, &mut Vec::new())
}

/// Hash of everything the layout of `root` depends on (`Layouter`). A color
/// that fades leaves it as it was. None: it can't be told from the tree.
pub fn layout_hash<M>(root: &Element<M>, vs: &ViewState, w: u32, h: u32, scale: f32, path: &mut Vec<u32>) -> Option<u64> {
    let mut hs = FrameHasher::default();
    (w, h, scale.to_bits()).hash(&mut hs);
    path.clear();
    layout_rec(root, vs, path, &mut hs).then(|| hs.finish())
}

fn layout_rec<M>(el: &Element<M>, vs: &ViewState, path: &mut Vec<u32>, h: &mut FrameHasher) -> bool {
    el.visible.hash(h);
    if !el.visible {
        return true;
    }
    let s = super::style::effective(el, el.hover.is_some() && vs.is_hovered(path), el.pressed.is_some() && vs.is_pressed(path));
    let Style {
        padding, margin, border_width, border_sides, min_width, min_height, width, height, max_width, max_height, font, font_size, font_weight, text_shadow,
        // Paint only.
        background: _, made: _, rim: _, on_page: _, lit: _, past: _, border_color: _, color: _, raw_color: _, radius: _, joint: _, hug: _, shadows: _, opacity: _, image_position: _, meter: _,
    } = &*s;
    for e in [padding, margin, &border_sides.unwrap_or_default()] {
        for v in [e.top, e.right, e.bottom, e.left] {
            f(h, v);
        }
    }
    f(h, *border_width);
    // `LNode::bounds`.
    f(h, super::paint::reach(el));
    for v in [min_width, min_height, width, height, max_width, max_height, font_size] {
        v.map(f32::to_bits).hash(h);
    }
    (border_sides.is_some(), font.map(|f| f as u8), font_weight.map(|f| f as u8)).hash(h);
    text_shadow.map(|s| [s.x, s.y, s.blur].map(f32::to_bits)).hash(h);
    (el.halign as u8, el.valign as u8, el.expand, el.clips, el.untouched).hash(h);
    std::mem::discriminant(&el.kind).hash(h);
    match &el.kind {
        Kind::Box { dir, spacing, homogeneous, children } => (*dir as u8, spacing.to_bits(), homogeneous, children.len()).hash(h),
        Kind::CenterBox { dir, start, center, end, halfway } => {
            (*dir as u8, start.is_some(), center.is_some(), end.is_some(), halfway.map(f32::to_bits)).hash(h)
        }
        Kind::Overlay { children } => children.len().hash(h),
        Kind::Text { text, ellipsize, wrap, angle, limit_chars } => (text, *ellipsize as u8, wrap, angle.to_bits(), limit_chars).hash(h),
        Kind::Icon { size, .. } => f(h, *size),
        Kind::Slider { dir, knob, grip, thickness, .. } => (*dir as u8, knob.is_some(), grip, thickness.to_bits()).hash(h),
        Kind::Ring { thickness, child, .. } => (thickness.to_bits(), child.is_some()).hash(h),
        Kind::Progress { dir, thickness, .. } => (*dir as u8, thickness.to_bits()).hash(h),
        Kind::Input { value, placeholder, masked, .. } => (value, placeholder, masked).hash(h),
        Kind::Scroll { key, .. } => f(h, vs.scroll_offset(key)),
        Kind::Spacer | Kind::Canvas { .. } => {}
        Kind::Image { .. } if width.is_some() && height.is_some() => {}
        // Its size is the picture's, known once it is read.
        Kind::Image { .. } | Kind::TextArea { .. } => return false,
    }
    (0..super::layout::child_count(el)).all(|i| {
        let Some(c) = child_at(el, i) else { return true };
        path.push(i as u32);
        let ok = layout_rec(c, vs, path, h);
        path.pop();
        ok
    })
}

pub fn frame_hash_with_path<M>(
    root: &Element<M>,
    vs: &ViewState,
    w: u32,
    h: u32,
    path: &mut Vec<u32>,
) -> u64 {
    let mut hs = FrameHasher::default();
    (w, h).hash(&mut hs);
    path.clear();
    rec(root, vs, path, &mut hs);
    hs.finish()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::{column, text};
    use std::{collections::hash_map::DefaultHasher, hint::black_box, time::Instant};
    #[test]
    fn fingerprint_tracks_size_and_content() {
        let vs = ViewState::default();
        let a = text::<()>("A");
        let b = text::<()>("B");
        let nul = text::<()>("A\0");
        assert_ne!(frame_hash(&a, &vs, 10, 20), frame_hash(&nul, &vs, 10, 20));
        assert_eq!(frame_hash(&a, &vs, 10, 20), frame_hash(&a, &vs, 10, 20));
        assert_ne!(frame_hash(&a, &vs, 10, 20), frame_hash(&b, &vs, 10, 20));
        assert_ne!(frame_hash(&a, &vs, 10, 20), frame_hash(&a, &vs, 11, 20));
    }
    #[test]
    fn a_color_does_not_move_anything() {
        use crate::ui::Color;
        let vs = ViewState::default();
        let tree = |c: Color, t: &str, pad: f32| {
            column::<()>(vec![text(t).with(|s| s.color = Some(c)), crate::ui::row(vec![]).with(|s| s.padding = crate::ui::element::Edges::all(pad))])
                .with(|s| s.background = Some(c))
        };
        let of = |e: &Element<()>| layout_hash(e, &vs, 100, 100, 1.25, &mut Vec::new());
        let (a, b) = (Color::rgba(1, 2, 3, 255), Color::rgba(9, 2, 3, 40));
        assert!(of(&tree(a, "x", 1.0)).is_some());
        assert_eq!(of(&tree(a, "x", 1.0)), of(&tree(b, "x", 1.0)));
        assert_ne!(of(&tree(a, "x", 1.0)), of(&tree(a, "y", 1.0)));
        assert_ne!(of(&tree(a, "x", 1.0)), of(&tree(a, "x", 2.0)));
        // How far its shadow goes is kept with the layout (`LNode::bounds`).
        let lit = |blur: f32| tree(a, "x", 1.0).with(|s| s.shadows = vec![crate::ui::Shadow { x: 0.0, y: 0.0, blur, spread: 0.0, color: b, inset: false }]);
        assert_ne!(of(&lit(4.0)), of(&lit(9.0)));
        // Nor does an outline that goes between two pixels, and it is another picture.
        let past = |v: f32| tree(a, "x", 1.0).with(|s| s.past = (0.0, v));
        assert_eq!(of(&past(0.0)), of(&past(0.3)));
        assert_ne!(frame_hash(&past(0.0), &vs, 100, 100), frame_hash(&past(0.3), &vs, 100, 100));
        // A picture has the size of its file, unless it is given one.
        let image = |size: Option<f32>| column::<()>(vec![crate::ui::image("a.png", true).with(|s| (s.width, s.height) = (size, size))]);
        assert_eq!(of(&image(None)), None);
        assert!(of(&image(Some(20.0))).is_some());
    }
    #[test]
    #[ignore = "microbenchmark: run in release with --ignored --nocapture"]
    fn bench_frame_hash() {
        let tree = column::<()>(
            (0..50)
                .map(|i| text(format!("Application {i}: a launcher search result")))
                .collect(),
        );
        let vs = ViewState::default();
        let mut path = Vec::new();
        let t = Instant::now();
        for _ in 0..500 {
            let mut h = DefaultHasher::new();
            (1000u32, 1000u32).hash(&mut h);
            rec(black_box(&tree), &vs, &mut path, &mut h);
            black_box(h.finish());
        }
        let old = t.elapsed();
        let t = Instant::now();
        for _ in 0..500 {
            black_box(frame_hash(black_box(&tree), &vs, 1000, 1000));
        }
        let new = t.elapsed();
        println!(
            "frame hash 50 nodes: SipHash={old:?}, Fx={new:?}, speedup={:.2}x",
            old.as_secs_f64() / new.as_secs_f64()
        );
    }
}
