//! The crop with a shape of its own, and to the pixel: what its handles do
//! while it has one, and the card with the numbers. The box itself is
//! `Studio::crop`, as fractions of the recording.

use super::app::{Msg, Studio};
use super::cut;
use super::side::{field_to, INSIDE_HALF};
use crate::editor::view::{choice, choice_text, dim, glyph, label};
use crate::editor::view_side::{card, INSIDE};
use crate::settings::tr;
use crate::ui::{self, Align, Element};
use crate::views::notch::kit::ic;

/// The first one is any.
pub const SHAPES: [(&str, f32); 6] = [("", 0.0), ("16:9", 16.0 / 9.0), ("9:16", 9.0 / 16.0), ("1:1", 1.0), ("4:5", 4.0 / 5.0), ("4:3", 4.0 / 3.0)];

/// The smallest a side is dragged to, and written, of the recording.
const LEAST: f32 = 0.05;
const TINY: f32 = 0.02;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Cropping {
    /// Of `SHAPES`.
    pub shape: usize,
    /// As it was last left by hand: each shape is taken from it, and not
    /// from what the one before left.
    hand: Option<[f32; 4]>,
    /// The number that is being written, as it is written.
    typed: Option<(usize, String)>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Set {
    Shape(usize),
    /// x, y, width or height, in pixels.
    Side(usize, String),
    /// Enough of writing.
    Done,
}

// ---------------------------------------------------------------- arithmetic

/// About as big as `c` and where it is, `r` times as much of the width as of
/// the height.
fn shaped([x, y, w, h]: [f32; 4], r: f32) -> [f32; 4] {
    let wide = (w * h * r).sqrt().min(1.0).min(r);
    let high = wide / r;
    let at = |a: f32, was: f32, is: f32| (a + (was - is) / 2.0).clamp(0.0, (1.0 - is).max(0.0));
    [at(x, w, wide), at(y, h, high), wide, high]
}

/// A side or a corner (`i`, `j`) taken `dx`, `dy` away, with the shape kept:
/// what is opposite stays.
pub fn pulled([x, y, w, h]: [f32; 4], (i, j): (i8, i8), dx: f32, dy: f32, r: f32) -> [f32; 4] {
    let (wide, high) = (w + dx * f32::from(i), h + dy * f32::from(j));
    let want = match (i, j) {
        (0, _) => high * r,
        (_, 0) => wide,
        _ => wide.max(high * r),
    };
    let room = |a: f32, l: f32, i: i8| match i {
        1 => 1.0 - a,
        -1 => a + l,
        _ => 1.0,
    };
    let most = room(x, w, i).min(room(y, h, j) * r);
    let wide = want.max(LEAST.max(LEAST * r)).min(most);
    let high = wide / r;
    let at = |a: f32, l: f32, i: i8, n: f32| match i {
        1 => a,
        -1 => a + l - n,
        _ => (a + (l - n) / 2.0).clamp(0.0, (1.0 - n).max(0.0)),
    };
    [at(x, w, i, wide), at(y, h, j, high), wide, high]
}

/// The box in pixels of a recording of `size`.
fn pixels(c: [f32; 4], size: (u32, u32)) -> [u32; 4] {
    let of = |v: f32, side: u32| (v * side as f32).round() as u32;
    [of(c[0], size.0), of(c[1], size.1), of(c[2], size.0), of(c[3], size.1)]
}

/// With its number `n` (x, y, width, height) at `v` pixels, as far as it goes.
/// None: that is less than there can be.
fn written(mut c: [f32; 4], n: usize, v: u32, size: (u32, u32), r: Option<f32>) -> Option<[f32; 4]> {
    let v = v as f32 / if n.is_multiple_of(2) { size.0 } else { size.1 }.max(1) as f32;
    if n < 2 {
        c[n] = v.min(1.0 - c[n + 2]);
        return Some(c);
    }
    if v < TINY {
        return None;
    }
    c[n] = v.min(1.0);
    if let Some(r) = r {
        if n == 2 { c[3] = c[2] / r } else { c[2] = c[3] * r }
        let over = c[2].max(c[3]).max(1.0);
        (c[2], c[3]) = (c[2] / over, c[3] / over);
    }
    (c[0], c[1]) = (c[0].min(1.0 - c[2]), c[1].min(1.0 - c[3]));
    Some(c)
}

// ---------------------------------------------------------------- the tool

impl Studio {
    /// The recording that is seen, in its pixels.
    fn recording(&self) -> (u32, u32) {
        let now = cut::at(&self.p, self.at).map(|x| self.p.timeline[x.0].clip);
        let clip = self.p.clips.iter().find(|c| Some(c.id) == now).or(self.p.clips.first());
        clip.filter(|c| c.width > 0 && c.height > 0).map_or((1920, 1080), |c| (c.width, c.height))
    }

    /// The width for each height the crop has to have, both as fractions.
    pub(super) fn crop_ratio(&self) -> Option<f32> {
        let (w, h) = self.recording();
        SHAPES.get(self.cropping.shape).filter(|s| s.1 > 0.0).map(|s| s.1 * h as f32 / w as f32)
    }

    /// It is this now, by hand.
    pub(super) fn crop_to(&mut self, c: [f32; 4]) {
        self.crop = Some(c);
        (self.cropping.hand, self.cropping.typed) = (Some(c), None);
    }

    /// All of the recording, or as much as its shape lets.
    pub(super) fn crop_all(&mut self) {
        let all = [0.0, 0.0, 1.0, 1.0];
        self.crop_to(self.crop_ratio().map_or(all, |r| shaped(all, r)));
    }

    pub(super) fn set_crop(&mut self, set: Set) {
        let Some(c) = self.crop else { return };
        match set {
            Set::Shape(n) => {
                (self.cropping.shape, self.cropping.typed) = (n, None);
                if let Some(r) = self.crop_ratio() {
                    self.crop = Some(shaped(self.cropping.hand.unwrap_or(c), r));
                }
            }
            Set::Side(n, s) => {
                let s: String = s.chars().filter(char::is_ascii_digit).take(5).collect();
                if let Some(c) = s.parse().ok().and_then(|v| written(c, n, v, self.recording(), self.crop_ratio())) {
                    self.crop_to(c);
                }
                self.cropping.typed = Some((n, s));
            }
            Set::Done => self.cropping.typed = None,
        }
    }
}

pub fn page(st: &Studio) -> Element<Msg> {
    let now = pixels(st.crop.unwrap_or_default(), st.recording());
    let cells = SHAPES.iter().enumerate().map(|(i, s)| (choice_text(if s.0.is_empty() { tr("Libre", "Free") } else { s.0 }), "", Msg::Cropping(Set::Shape(i)))).collect();
    let number = |n: usize, sign: Element<Msg>, key: &'static str| {
        let shown = match &st.cropping.typed {
            Some((i, s)) if *i == n => s.clone(),
            _ => now[n].to_string(),
        };
        let sign = dim(sign).valign(Align::Center).with(|s| s.width = Some(20.0));
        let field = field_to(key, &shown, &now[n].to_string(), move |s| Msg::Cropping(Set::Side(n, s)), Msg::Cropping(Set::Done)).expand(true);
        ui::row(vec![sign, field]).spacing(4.0).with(|s| s.width = Some(INSIDE_HALF))
    };
    let two = |a, b| ui::row(vec![a, b]).spacing(8.0).halign(Align::Fill);
    let letter = |s: &str| label(s, 13.0).halign(Align::Center);
    card(
        tr("Recortar", "Crop"),
        None,
        vec![
            choice("st_crop_shape", INSIDE, 34.0, cells, Some(st.cropping.shape)),
            two(number(0, letter("X"), "st_crop_x"), number(1, letter("Y"), "st_crop_y")),
            two(number(2, glyph(ic::CROP_WIDTH, 16.0), "st_crop_w"), number(3, glyph(ic::CROP_HEIGHT, 16.0), "st_crop_h")),
        ],
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::studio::cut::tests::project;
    use crate::ui::App;

    const SCREEN: (u32, u32) = (2560, 1600);

    fn ratio(n: usize) -> f32 {
        SHAPES[n].1 * SCREEN.1 as f32 / SCREEN.0 as f32
    }

    /// The shape it is in pixels.
    fn of(c: [f32; 4]) -> f32 {
        c[2] * SCREEN.0 as f32 / (c[3] * SCREEN.1 as f32)
    }

    fn inside(c: [f32; 4]) -> bool {
        c[0] >= 0.0 && c[1] >= 0.0 && c[0] + c[2] <= 1.0 + 1e-5 && c[1] + c[3] <= 1.0 + 1e-5
    }

    #[test]
    fn a_shape_is_as_big_as_it_can_be_and_stays_while_it_is_pulled() {
        let all = [0.0, 0.0, 1.0, 1.0];
        assert_eq!(pixels(shaped(all, ratio(1)), SCREEN), [0, 80, 2560, 1440]);
        assert_eq!(pixels(shaped(all, ratio(2)), SCREEN), [830, 0, 900, 1600]);
        assert_eq!(pixels(shaped(all, ratio(3)), SCREEN), [480, 0, 1600, 1600]);
        for (n, (_, want)) in SHAPES.iter().enumerate().skip(1) {
            let r = ratio(n);
            let c = shaped([0.1, 0.2, 0.5, 0.4], r);
            assert!((of(c) - want).abs() < 1e-3 && inside(c), "{c:?}");
            for i in -1..=1 {
                for j in -1..=1 {
                    for (dx, dy) in [(0.1, 0.05), (-0.1, -0.2), (3.0, 3.0), (-3.0, -3.0), (0.3, -0.3)] {
                        if (i, j) == (0, 0) {
                            continue;
                        }
                        let d = pulled(c, (i, j), dx, dy, r);
                        assert!((of(d) - want).abs() < 1e-3 && inside(d) && d[2] > 0.02 && d[3] > 0.02, "{i} {j} {dx} {dy}: {d:?}");
                        // What is opposite does not move.
                        if i == 1 { assert!((d[0] - c[0]).abs() < 1e-5) }
                        if i == -1 { assert!((d[0] + d[2] - c[0] - c[2]).abs() < 1e-5) }
                        if j == 1 { assert!((d[1] - c[1]).abs() < 1e-5) }
                        if j == -1 { assert!((d[1] + d[3] - c[1] - c[3]).abs() < 1e-5) }
                    }
                }
            }
        }
    }

    #[test]
    fn the_numbers_are_pixels_of_the_recording() {
        let c = [0.0, 0.0, 1.0, 1.0];
        let c = written(c, 2, 1921, SCREEN, None).unwrap();
        let c = written(c, 3, 1081, SCREEN, None).unwrap();
        let c = written(c, 0, 333, SCREEN, None).unwrap();
        let c = written(c, 1, 77, SCREEN, None).unwrap();
        assert_eq!(pixels(c, SCREEN), [333, 77, 1921, 1081]);
        // It does not go out: it moves back, or stops.
        assert_eq!(pixels(written(c, 0, 9_999, SCREEN, None).unwrap(), SCREEN), [639, 77, 1921, 1081]);
        assert_eq!(pixels(written(c, 2, 2_500, SCREEN, None).unwrap(), SCREEN), [60, 77, 2500, 1081]);
        assert_eq!(written(c, 2, 1, SCREEN, None), None);
        // With a shape the other side goes along.
        assert_eq!(pixels(written([0.0, 0.0, 1.0, 0.9], 2, 1920, SCREEN, Some(ratio(1))).unwrap(), SCREEN), [0, 0, 1920, 1080]);
        assert_eq!(pixels(written([0.0, 0.0, 1.0, 0.9], 2, 2_560, SCREEN, Some(ratio(3))).unwrap(), SCREEN), [0, 0, 1600, 1600]);
    }

    #[test]
    fn each_shape_is_taken_from_what_was_left_by_hand() {
        let mut st = Studio::new(false);
        st.open("/tmp/none.nosrec".into(), project()).unwrap();
        let _ = st.update(Msg::Crop(true));
        let mut set = |s| {
            st.set_crop(s);
            pixels(st.crop.unwrap(), (1920, 1080))
        };
        assert_eq!(set(Set::Shape(3)), [420, 0, 1080, 1080]);
        assert_eq!(set(Set::Shape(1)), [0, 0, 1920, 1080]);
        // Written a digit at a time, what is too little yet does nothing.
        for (s, w) in [("1", 1920), ("12", 1920), ("128", 128), ("1280", 1280)] {
            assert_eq!(set(Set::Side(2, s.into()))[2], w);
        }
        assert_eq!(set(Set::Done), [0, 0, 1280, 720]);
        assert_eq!(set(Set::Shape(0)), [0, 0, 1280, 720]);
        let _ = st.update(Msg::CropDone(true));
        assert_eq!(st.p.frame.crop, [0.0, 0.0, 1280.0 / 1920.0, 720.0 / 1080.0]);
    }
}
