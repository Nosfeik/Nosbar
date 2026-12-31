//! "More colors" (Gradia's color dialog): hue, saturation and brightness,
//! opacity and a hex code.

use tiny_skia::{Pixmap, PremultipliedColorU8};

use super::app::Slot;
use super::frame::Rgba;
use crate::ui::{Pointer, PointerPhase};

/// What the picked color is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    Tool(Slot),
    Solid,
    /// A stop of the gradient.
    Stop(usize),
}

/// Part of the picker under the pointer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Area {
    /// Saturation (x) and brightness (y).
    Square,
    Hue,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Picker<T = Target> {
    pub target: T,
    pub h: f32,
    pub s: f32,
    pub v: f32,
    pub a: f32,
    /// The hex code as typed.
    pub hex: String,
    /// Can it be see-through (fills, highlighter)?
    pub alpha: bool,
    /// The pointer is held on `Area`.
    pub drag: Option<Area>,
}

pub fn to_hsv(c: Rgba) -> (f32, f32, f32) {
    let (r, g, b) = (c[0] as f32 / 255.0, c[1] as f32 / 255.0, c[2] as f32 / 255.0);
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let d = max - min;
    let h = if d == 0.0 {
        0.0
    } else if max == r {
        60.0 * (((g - b) / d).rem_euclid(6.0))
    } else if max == g {
        60.0 * ((b - r) / d + 2.0)
    } else {
        60.0 * ((r - g) / d + 4.0)
    };
    let s = if max == 0.0 { 0.0 } else { d / max };
    (h, s, max)
}

pub fn from_hsv(h: f32, s: f32, v: f32) -> [u8; 3] {
    let h = h.rem_euclid(360.0);
    let c = v * s;
    let x = c * (1.0 - ((h / 60.0) % 2.0 - 1.0).abs());
    let m = v - c;
    let (r, g, b) = match (h / 60.0) as u32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let to = |f: f32| ((f + m) * 255.0).round().clamp(0.0, 255.0) as u8;
    [to(r), to(g), to(b)]
}

pub fn hex(c: Rgba) -> String {
    if c[3] == 255 {
        format!("#{:02x}{:02x}{:02x}", c[0], c[1], c[2])
    } else {
        format!("#{:02x}{:02x}{:02x}{:02x}", c[0], c[1], c[2], c[3])
    }
}

/// `#rgb`, `#rrggbb` or `#rrggbbaa` (the `#` is optional).
pub fn parse_hex(s: &str) -> Option<Rgba> {
    let t = s.trim().trim_start_matches('#');
    if !t.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    let byte = |i: usize| u8::from_str_radix(&t[i..i + 2], 16).ok();
    match t.len() {
        3 => {
            let d = |i: usize| u8::from_str_radix(&t[i..i + 1], 16).ok().map(|v| v * 17);
            Some([d(0)?, d(1)?, d(2)?, 255])
        }
        6 => Some([byte(0)?, byte(2)?, byte(4)?, 255]),
        8 => Some([byte(0)?, byte(2)?, byte(4)?, byte(6)?]),
        _ => None,
    }
}

impl<T> Picker<T> {
    pub fn new(target: T, c: Rgba, alpha: bool) -> Self {
        let (h, s, v) = to_hsv(c);
        // A see-through pick starts opaque so the sliders mean something.
        let a = if alpha { if c[3] == 0 { 1.0 } else { c[3] as f32 / 255.0 } } else { 1.0 };
        let mut p = Picker { target, h, s, v, a, hex: String::new(), alpha, drag: None };
        p.hex = hex(p.color());
        p
    }

    pub fn color(&self) -> Rgba {
        let [r, g, b] = from_hsv(self.h, self.s, self.v);
        [r, g, b, if self.alpha { (self.a * 255.0).round() as u8 } else { 255 }]
    }

    fn sync_hex(&mut self) {
        self.hex = hex(self.color());
    }

    /// The pointer on `area`, whose handle stays `edge` pixels inside. True:
    /// the color is another one.
    pub fn pointer(&mut self, area: Area, p: &Pointer, edge: f32) -> bool {
        match p.phase {
            PointerPhase::Down if p.button == 1 => self.drag = Some(area),
            PointerPhase::Move if self.drag == Some(area) => {}
            PointerPhase::Up => {
                self.drag = None;
                return false;
            }
            _ => return false,
        }
        let along = |v: f32, len: f32| (v - edge) / (len - 2.0 * edge).max(1.0);
        let (x, y) = (along(p.x, p.w), along(p.y, p.h));
        match area {
            Area::Square => self.set_square(x, y),
            Area::Hue => self.set_hue(x),
        }
        true
    }

    pub fn set_square(&mut self, x: f32, y: f32) {
        self.s = x.clamp(0.0, 1.0);
        self.v = (1.0 - y).clamp(0.0, 1.0);
        self.sync_hex();
    }

    pub fn set_hue(&mut self, x: f32) {
        self.h = (x.clamp(0.0, 1.0) * 360.0).min(359.9);
        self.sync_hex();
    }

    pub fn set_alpha(&mut self, a: f32) {
        self.a = a.clamp(0.0, 1.0);
        self.sync_hex();
    }

    /// Typing a code: the color follows once it's valid.
    pub fn set_hex(&mut self, text: String) -> bool {
        let ok = parse_hex(&text);
        self.hex = text;
        match ok {
            Some(c) => {
                let (h, s, v) = to_hsv(c);
                // Greys have no hue: keep the one picked.
                if s > 0.0 {
                    self.h = h;
                }
                self.s = s;
                self.v = v;
                if self.alpha {
                    self.a = c[3] as f32 / 255.0;
                }
                true
            }
            None => false,
        }
    }
}

fn put(pm: &mut Pixmap, x: u32, y: u32, c: [u8; 3]) {
    let w = pm.width();
    if let Some(px) = PremultipliedColorU8::from_rgba(c[0], c[1], c[2], 255) {
        pm.pixels_mut()[(y * w + x) as usize] = px;
    }
}

/// Saturation left to right, brightness bottom to top, for hue `h`.
pub fn square(h: f32, w: u32, ht: u32) -> Option<Pixmap> {
    let mut pm = Pixmap::new(w.max(1), ht.max(1))?;
    let (fw, fh) = ((w.max(2) - 1) as f32, (ht.max(2) - 1) as f32);
    for y in 0..ht {
        for x in 0..w {
            put(&mut pm, x, y, from_hsv(h, x as f32 / fw, 1.0 - y as f32 / fh));
        }
    }
    Some(pm)
}

/// All the hues left to right.
pub fn hues(w: u32, ht: u32) -> Option<Pixmap> {
    let mut pm = Pixmap::new(w.max(1), ht.max(1))?;
    let fw = (w.max(2) - 1) as f32;
    for x in 0..w {
        let c = from_hsv(x as f32 / fw * 359.9, 1.0, 1.0);
        for y in 0..ht {
            put(&mut pm, x, y, c);
        }
    }
    Some(pm)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hsv_round_trips() {
        for c in [[255, 0, 0, 255], [12, 200, 99, 255], [0, 0, 0, 255], [255, 255, 255, 255], [0x35, 0x84, 0xe4, 255]] {
            let (h, s, v) = to_hsv(c);
            let [r, g, b] = from_hsv(h, s, v);
            assert_eq!([r, g, b, 255], c);
        }
    }

    #[test]
    fn hex_codes() {
        assert_eq!(parse_hex("#3584e4"), Some([0x35, 0x84, 0xe4, 255]));
        assert_eq!(parse_hex("fff"), Some([255, 255, 255, 255]));
        assert_eq!(parse_hex("#00000080"), Some([0, 0, 0, 128]));
        assert_eq!(parse_hex("#12345"), None);
        assert_eq!(parse_hex("#zzzzzz"), None);
        assert_eq!(hex([0x35, 0x84, 0xe4, 255]), "#3584e4");
        assert_eq!(hex([0, 0, 0, 128]), "#00000080");
    }

    #[test]
    fn picking_changes_the_color() {
        let mut p = Picker::new(Target::Solid, [255, 0, 0, 255], false);
        p.set_hue(1.0 / 3.0);
        assert_eq!(p.color(), [0, 255, 0, 255]);
        p.set_square(0.0, 0.0);
        assert_eq!(p.color(), [255, 255, 255, 255]);
        assert_eq!(p.hex, "#ffffff");
        assert!(p.set_hex("#000".into()));
        assert_eq!(p.color(), [0, 0, 0, 255]);
        assert!(!p.set_hex("#00".into()));
        let mut f = Picker::new(Target::Tool(Slot::Fill), [0, 0, 0, 0], true);
        assert_eq!(f.color()[3], 255);
        f.set_alpha(0.5);
        assert_eq!(f.color()[3], 128);
    }
}
