//! Accent color from the wallpaper (Ajustes → Wallpaper → Acento del
//! wallpaper).
//!
//! Every colored pixel of a small copy of the image votes for the nearest
//! of the bar's 8 accent hues (`settings::ACCENTS`), weighted by saturation
//! × value so big muted areas don't beat the colors you actually see. The
//! winner is the accent; a nearly grey wallpaper gives "mono" (the bar's
//! own greys). Snapping to the palette instead of using the raw color keeps
//! the accent readable in both themes and the text-on-accent rules intact.

/// Hues (degrees) of the dark-theme accents, in `settings::ACCENTS` order
/// after "mono".
const HUES: &[(&str, u32)] = &[
    ("blue", 0x51a4e7),
    ("teal", 0x51e6e6),
    ("green", 0x43c383),
    ("yellow", 0xd8e77b),
    ("orange", 0xe79e64),
    ("red", 0xe67090),
    ("magenta", 0xdc8add),
    ("purple", 0x9077e7),
];

/// Below this saturation or value a pixel counts as grey/black.
const MIN_SAT: f32 = 0.22;
const MIN_VAL: f32 = 0.18;
/// Colored weight per pixel needed for a color accent; less = "mono".
const MIN_SHARE: f32 = 0.04;

/// (hue in degrees, saturation, value), all from 0..=1 channels.
pub fn hsv([r, g, b]: [u8; 3]) -> (f32, f32, f32) {
    let (r, g, b) = (r as f32 / 255.0, g as f32 / 255.0, b as f32 / 255.0);
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let d = max - min;
    let s = if max > 0.0 { d / max } else { 0.0 };
    let h = if d == 0.0 {
        0.0
    } else if max == r {
        60.0 * ((g - b) / d).rem_euclid(6.0)
    } else if max == g {
        60.0 * ((b - r) / d + 2.0)
    } else {
        60.0 * ((r - g) / d + 4.0)
    };
    (h, s, max)
}

fn hue_of(rgb: u32) -> f32 {
    hsv([(rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8]).0
}

fn hue_distance(a: f32, b: f32) -> f32 {
    let d = (a - b).abs() % 360.0;
    d.min(360.0 - d)
}

/// The accent nearest to a hue.
pub fn nearest(hue: f32) -> usize {
    let mut best = 0;
    let mut best_d = f32::MAX;
    for (i, (_, rgb)) in HUES.iter().enumerate() {
        let d = hue_distance(hue, hue_of(*rgb));
        if d < best_d {
            best_d = d;
            best = i;
        }
    }
    best
}

#[derive(Debug, Clone, PartialEq)]
pub struct Dominant {
    /// A `settings::ACCENTS` name ("mono" for grey images).
    pub accent: &'static str,
    /// Average color of the winning pixels (or of all for "mono").
    pub rgb: [u8; 3],
}

pub fn dominant(pixels: impl Iterator<Item = [u8; 3]>) -> Dominant {
    let mut weight = [0f32; 8];
    let mut sums = [[0f64; 3]; 8];
    let mut all = [0f64; 3];
    let mut count = 0usize;
    for px in pixels {
        count += 1;
        for c in 0..3 {
            all[c] += px[c] as f64;
        }
        let (h, s, v) = hsv(px);
        if s < MIN_SAT || v < MIN_VAL {
            continue;
        }
        let i = nearest(h);
        let w = s * v;
        weight[i] += w;
        for c in 0..3 {
            sums[i][c] += px[c] as f64 * w as f64;
        }
    }
    let avg = |sum: [f64; 3], n: f64| -> [u8; 3] {
        if n <= 0.0 {
            return [0, 0, 0];
        }
        [0, 1, 2].map(|c| (sum[c] / n).round().clamp(0.0, 255.0) as u8)
    };
    let (best, w) = weight
        .iter()
        .copied()
        .enumerate()
        .fold((0, 0f32), |acc, (i, w)| if w > acc.1 { (i, w) } else { acc });
    if count == 0 || w / (count as f32) < MIN_SHARE {
        return Dominant { accent: "mono", rgb: avg(all, count as f64) };
    }
    Dominant { accent: HUES[best].0, rgb: avg(sums[best], w as f64) }
}

/// `dominant` of an image, read from a copy at most 64 px on a side.
pub fn of_image(img: &image::DynamicImage) -> Dominant {
    let small = img.thumbnail(64, 64).to_rgb8();
    dominant(small.pixels().map(|p| p.0))
}

pub fn hex([r, g, b]: [u8; 3]) -> String {
    format!("#{r:02x}{g:02x}{b:02x}")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn flat(rgb: [u8; 3], n: usize) -> impl Iterator<Item = [u8; 3]> {
        std::iter::repeat_n(rgb, n)
    }

    #[test]
    fn hsv_basics() {
        assert_eq!(hsv([255, 0, 0]), (0.0, 1.0, 1.0));
        assert_eq!(hsv([0, 255, 0]).0, 120.0);
        assert_eq!(hsv([0, 0, 255]).0, 240.0);
        assert_eq!(hsv([128, 128, 128]).1, 0.0);
        assert!((hsv([255, 0, 128]).0 - 329.9).abs() < 0.2);
    }

    #[test]
    fn every_accent_snaps_to_itself() {
        for (i, (name, rgb)) in HUES.iter().enumerate() {
            assert_eq!(nearest(hue_of(*rgb)), i, "{name}");
            let px = [(rgb >> 16) as u8, (rgb >> 8) as u8, *rgb as u8];
            assert_eq!(dominant(flat(px, 10)).accent, *name);
        }
        for name in HUES.iter().map(|h| h.0) {
            assert!(crate::settings::ACCENTS.contains(&name), "{name}");
        }
    }

    #[test]
    fn pure_colors() {
        assert_eq!(dominant(flat([220, 20, 20], 4)).accent, "red");
        assert_eq!(dominant(flat([20, 40, 200], 4)).accent, "purple");
        assert_eq!(dominant(flat([30, 120, 220], 4)).accent, "blue");
        assert_eq!(dominant(flat([30, 160, 60], 4)).accent, "green");
        assert_eq!(dominant(flat([200, 110, 30], 4)).accent, "orange");
    }

    #[test]
    fn grey_and_dark_images_are_mono() {
        let d = dominant(flat([40, 40, 44], 100));
        assert_eq!(d.accent, "mono");
        assert_eq!(d.rgb, [40, 40, 44]);
        assert_eq!(dominant(flat([5, 0, 10], 100)).accent, "mono");
        assert_eq!(dominant(std::iter::empty()).accent, "mono");
        // A small colored detail on grey is not enough.
        let px = flat([60, 60, 60], 990).chain(flat([255, 0, 0], 10));
        assert_eq!(dominant(px).accent, "mono");
    }

    #[test]
    fn the_most_vivid_area_wins() {
        // Lots of dull teal, a vivid orange third: orange weighs more.
        let px = flat([90, 120, 120], 600).chain(flat([240, 140, 40], 300));
        assert_eq!(dominant(px).accent, "orange");
        let px = flat([30, 200, 200], 600).chain(flat([240, 140, 40], 300));
        let d = dominant(px);
        assert_eq!(d.accent, "teal");
        assert_eq!(d.rgb, [30, 200, 200]);
        assert_eq!(hex(d.rgb), "#1ec8c8");
    }

    #[test]
    fn reads_images() {
        let img = image::DynamicImage::ImageRgb8(image::RgbImage::from_pixel(300, 200, image::Rgb([200, 60, 220])));
        assert_eq!(of_image(&img).accent, "magenta");
    }
}
