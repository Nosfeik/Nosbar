//! Colors as lightness, chroma and hue (OKLCH, Björn Ottosson's OKLab): what is
//! asked of a color in a theme is always said that way, "the same, lighter".

/// Lightness 0..=1, chroma (0 is a grey, 0.3 as strong as a screen gets) and hue
/// in radians.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Lch {
    pub l: f32,
    pub c: f32,
    pub h: f32,
}

pub fn bytes(rgb: u32) -> [u8; 3] {
    [(rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8]
}

fn linear(v: u8) -> f32 {
    let v = f32::from(v) / 255.0;
    if v <= 0.040_45 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
}

/// OKLab: lightness and the two axes of the color.
pub fn lab(rgb: u32) -> [f32; 3] {
    let [r, g, b] = bytes(rgb).map(linear);
    let l = (0.412_221_46 * r + 0.536_332_55 * g + 0.051_445_995 * b).cbrt();
    let m = (0.211_903_5 * r + 0.680_699_5 * g + 0.107_396_96 * b).cbrt();
    let s = (0.088_302_46 * r + 0.281_718_85 * g + 0.629_978_7 * b).cbrt();
    [
        0.210_454_26 * l + 0.793_617_8 * m - 0.004_072_047 * s,
        1.977_998_5 * l - 2.428_592_2 * m + 0.450_593_7 * s,
        0.025_904_037 * l + 0.782_771_77 * m - 0.808_675_77 * s,
    ]
}

/// How different two colors look: their distance in OKLab.
pub fn apart(a: u32, b: u32) -> f32 {
    lab(a).iter().zip(lab(b)).map(|(a, b)| (a - b) * (a - b)).sum::<f32>().sqrt()
}

impl Lch {
    pub fn of(rgb: u32) -> Self {
        let [l, a, b] = lab(rgb);
        // The grey ones have what is left of rounding: no hue.
        let c = a.hypot(b);
        if c < 0.002 { Self { l, c: 0.0, h: 0.0 } } else { Self { l, c, h: b.atan2(a) } }
    }

    /// In the screen's channels, each 0..=1 if the screen can show it.
    fn raw(self) -> [f32; 3] {
        let (a, b) = (self.c * self.h.cos(), self.c * self.h.sin());
        let l = (self.l + 0.396_337_78 * a + 0.215_803_76 * b).powi(3);
        let m = (self.l - 0.105_561_346 * a - 0.063_854_17 * b).powi(3);
        let s = (self.l - 0.089_484_18 * a - 1.291_485_5 * b).powi(3);
        [
            4.076_741_7 * l - 3.307_711_6 * m + 0.230_969_94 * s,
            -1.268_438 * l + 2.609_757_4 * m - 0.341_319_38 * s,
            -0.004_196_086_3 * l - 0.703_418_6 * m + 1.707_614_7 * s,
        ]
    }

    /// The nearest a screen has: as light and of the same hue, with as much of
    /// its chroma as there is there.
    pub fn rgb(self) -> u32 {
        let fits = |c: f32| Self { c, ..self }.raw().iter().all(|v| (-0.0005..=1.0005).contains(v));
        let mut c = self.c;
        if !fits(c) {
            let (mut low, mut high) = (0.0, c);
            for _ in 0..12 {
                let mid = (low + high) * 0.5;
                if fits(mid) { low = mid } else { high = mid }
            }
            c = low;
        }
        let to = |v: f32| {
            let v = v.clamp(0.0, 1.0);
            let v = if v <= 0.003_130_8 { v * 12.92 } else { 1.055 * v.powf(1.0 / 2.4) - 0.055 };
            (v * 255.0).round() as u32
        };
        let [r, g, b] = Self { c, ..self }.raw().map(to);
        r << 16 | g << 8 | b
    }

    pub fn at(self, l: f32) -> Self {
        Self { l, ..self }
    }
    /// How far two hues are, 0..=π.
    pub fn turn(self, other: Self) -> f32 {
        let d = (self.h - other.h).abs() % std::f32::consts::TAU;
        d.min(std::f32::consts::TAU - d)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn there_and_back() {
        for rgb in [0x000000, 0xffffff, 0x808080, 0x10141a, 0x7cc4a1, 0xff0000, 0x00ff00, 0x0000ff, 0xfde293] {
            let back = Lch::of(rgb).rgb();
            assert!(bytes(rgb).iter().zip(bytes(back)).all(|(a, b)| a.abs_diff(b) <= 1), "{rgb:06x} {back:06x}");
        }
        assert_eq!(Lch::of(0x808080).c, 0.0);
    }

    /// Lighter or darker it is of the same hue, also where the screen has less of it.
    #[test]
    fn it_keeps_its_hue() {
        for rgb in [0xff5470u32, 0x51a4e7, 0x156b36, 0x6c3ec7] {
            for l in [0.25, 0.5, 0.7, 0.9] {
                let (was, now) = (Lch::of(rgb), Lch::of(Lch::of(rgb).at(l).rgb()));
                assert!((now.l - l).abs() < 0.01 && was.turn(now) < 0.12, "{rgb:06x} {l}: {was:?} {now:?}");
            }
        }
    }
}
