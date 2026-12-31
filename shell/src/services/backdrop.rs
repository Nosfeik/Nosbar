//! How light the wallpaper is, place by place: what tells whether a black bar
//! (or a white one) is seen on it (`notch.outline`, views/notch/contour.rs).
//! It is a small copy of the picture, a cell for every 1/160 of it, read once
//! when the wallpaper changes and only while the setting is on "auto". Nothing
//! runs in between. A copy is kept on disk beside the thumbnails, to know it at
//! once at the next start.
//!
//! Two kinds of wallpaper can't be read: one that another program draws (a
//! video of mpvpaper, swww…) and one in a format that isn't decoded here (some
//! of GNOME's). `Seen::Unknown` says so, and the line stays: better one too
//! many than a bar nobody finds.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use image::DynamicImage;

/// Cells along the longer side of the picture.
const LONG: u32 = 160;
/// Between two places that are looked at on the screen, logical px.
const STEP: f32 = 8.0;

/// A part of a screen, logical px: x, y, width, height.
pub type Part = [f32; 4];

/// The light of a picture, in cells: relative luminance as sRGB writes it.
#[derive(Clone, Debug, PartialEq)]
pub struct Map {
    w: u32,
    h: u32,
    cells: Vec<u8>,
}

fn linear(v: f32) -> f32 {
    if v <= 0.040_45 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
}
fn coded(v: f32) -> f32 {
    if v <= 0.003_130_8 { v * 12.92 } else { 1.055 * v.powf(1.0 / 2.4) - 0.055 }
}
/// Relative luminance of a color, 0 to 1.
pub fn luminance(rgb: [u8; 3]) -> f32 {
    let [r, g, b] = rgb.map(|v| linear(f32::from(v) / 255.0));
    0.2126 * r + 0.7152 * g + 0.0722 * b
}

impl Map {
    pub fn of(img: &DynamicImage) -> Self {
        let (w, h) = (img.width().max(1), img.height().max(1));
        let less = (LONG as f32 / w.max(h) as f32).min(1.0);
        let small = |v: u32| ((v as f32 * less).round() as u32).max(1);
        let (w, h) = (small(w), small(h));
        let cells = img.thumbnail_exact(w, h).to_rgb8().pixels().map(|p| (coded(luminance(p.0)) * 255.0).round() as u8).collect();
        Self { w, h, cells }
    }

    /// The luminance behind that place of a screen that the picture covers, cut
    /// in the middle.
    fn at(&self, (sw, sh): (f32, f32), (x, y): (f32, f32)) -> f32 {
        let (w, h) = (self.w as f32, self.h as f32);
        let scale = (sw / w).max(sh / h);
        let cell = |at: f32, room: f32, of: f32| (((at - room / 2.0) / scale + of / 2.0).clamp(0.0, of - 1.0)) as u32;
        let (i, j) = (cell(x, sw, w), cell(y, sh, h));
        linear(f32::from(self.cells[(j * self.w + i) as usize]) / 255.0)
    }

    /// How much of those parts of a screen something of that luminance is lost
    /// on: 0 none of it, 1 all.
    pub fn lost(&self, screen: (f32, f32), parts: &[Part], own: f32) -> f32 {
        if screen.0 <= 0.0 || screen.1 <= 0.0 {
            return 0.0;
        }
        let (mut sum, mut n) = (0.0, 0.0);
        for &[x, y, w, h] in parts {
            let steps = |long: f32| (long / STEP).round().max(1.0);
            let (across, down) = (steps(w), steps(h));
            for j in 0..down as u32 {
                for i in 0..across as u32 {
                    let place = (x + w * (i as f32 + 0.5) / across, y + h * (j as f32 + 0.5) / down);
                    sum += hidden(own, self.at(screen, place));
                    n += 1.0;
                }
            }
        }
        if n > 0.0 { sum / n } else { 0.0 }
    }

    fn file(path: &Path) -> PathBuf {
        super::wallpaper::thumb_path_in(&super::util::cache_dir().join("backdrop"), path)
    }
    fn kept(path: &Path) -> Option<Self> {
        let file = Self::file(path);
        let img = file.exists().then(|| super::wallpaper::open(&file).ok()).flatten()?.into_luma8();
        let (w, h) = img.dimensions();
        (w > 0 && h > 0).then(|| Self { w, h, cells: img.into_raw() })
    }
    fn keep(&self, path: &Path) {
        let Some(img) = image::GrayImage::from_raw(self.w, self.h, self.cells.clone()) else { return };
        if let Err(e) = super::wallpaper::save_png(&DynamicImage::ImageLuma8(img), &Self::file(path)) {
            eprintln!("nosbar: backdrop: {e}");
        }
    }
}

/// How much something of a luminance is lost on another, by their contrast: a
/// shadow helps a white bar, so it takes less to be seen.
fn hidden(own: f32, behind: f32) -> f32 {
    let contrast = (own.max(behind) + 0.05) / (own.min(behind) + 0.05);
    let (lost, seen) = if own < 0.18 { (1.35, 2.0) } else { (1.12, 1.5) };
    let t = ((seen - contrast) / (seen - lost)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

// ---------------------------------------------------------------- the one there is

/// What is known of the wallpaper.
#[derive(Clone, Debug, Default)]
pub enum Seen {
    /// Nobody looked yet.
    #[default]
    Nothing,
    /// It can't be read.
    Unknown,
    Map(Arc<Map>),
}

/// It, a number that changes with it, and whose it is.
#[derive(Default)]
struct Now {
    seen: Seen,
    seq: u64,
    of: Option<PathBuf>,
}
static NOW: Mutex<Now> = Mutex::new(Now { seen: Seen::Nothing, seq: 0, of: None });

#[cfg(test)]
thread_local! {
    /// In a test, the one of its thread.
    pub static PRETEND: std::cell::RefCell<(u64, Seen)> = const { std::cell::RefCell::new((0, Seen::Nothing)) };
}

/// The wallpaper there is, and a number that changes with it.
pub fn now() -> (u64, Seen) {
    #[cfg(test)]
    return PRETEND.with_borrow(Clone::clone);
    #[cfg(not(test))]
    {
        let n = NOW.lock().unwrap_or_else(|e| e.into_inner());
        (n.seq, n.seen.clone())
    }
}

/// The wallpaper matters (`notch.outline` on "auto").
fn wanted() -> bool {
    super::prefs::get().outline
}

fn put(path: Option<&Path>, seen: Seen) {
    // Another one was put up while this was read, and it may be known already.
    if stale(path, super::wallpaper::current().as_deref()) {
        return;
    }
    let seq = {
        let mut n = NOW.lock().unwrap_or_else(|e| e.into_inner());
        n.seq += 1;
        (n.seen, n.of) = (seen, path.map(Path::to_owned));
        n.seq
    };
    // The bars and the dock are drawn again (views/mod.rs).
    crate::bus::publish("backdrop", &serde_json::json!({ "seq": seq }));
}

fn stale(read: Option<&Path>, now: Option<&Path>) -> bool {
    read.is_some() && now.is_some() && read != now
}

/// Another program draws it.
fn covered() -> bool {
    crate::session::is_wayland() && !crate::session::is_gnome() && super::wallpaper_wl::other_daemon().is_some()
}

/// `path` was put up and this is it (None: it doesn't decode). Service threads.
pub(super) fn changed(path: &Path, img: Option<&DynamicImage>) {
    if !wanted() {
        return;
    }
    let map = img.filter(|_| !covered()).map(Map::of);
    if let Some(m) = &map {
        m.keep(path);
    }
    put(Some(path), map.map_or(Seen::Unknown, |m| Seen::Map(Arc::new(m))));
}

/// Look at `path`, if nobody did: at start, and when the setting changes.
/// Service threads.
pub(super) fn look(path: Option<&Path>) {
    let known = || {
        let n = NOW.lock().unwrap_or_else(|e| e.into_inner());
        n.of.as_deref() == path && !matches!(n.seen, Seen::Nothing)
    };
    if !wanted() || known() {
        return;
    }
    let map = path.filter(|_| !covered()).and_then(|path| {
        Map::kept(path).or_else(|| {
            let map = Map::of(&super::wallpaper::open(path).ok()?);
            super::wallpaper::trim();
            map.keep(path);
            Some(map)
        })
    });
    put(path, map.map_or(Seen::Unknown, |m| Seen::Map(Arc::new(m))));
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{Rgb, RgbImage};

    const SCREEN: (f32, f32) = (1920.0, 1200.0);
    /// The strip of a bar on top.
    const TOP: Part = [0.0, 22.0, 1920.0, 46.0];

    fn map(w: u32, h: u32, f: impl Fn(u32, u32) -> [u8; 3]) -> Map {
        Map::of(&DynamicImage::ImageRgb8(RgbImage::from_fn(w, h, |x, y| Rgb(f(x, y)))))
    }
    fn plain(v: u8) -> Map {
        map(640, 400, |_, _| [v; 3])
    }

    #[test]
    fn black_is_lost_on_the_dark_and_white_on_the_light() {
        let of = |v: u8| [0.0, 1.0].map(|own| plain(v).lost(SCREEN, &[TOP], own));
        assert_eq!([of(0), of(255)], [[1.0, 0.0], [0.0, 1.0]]);
        // A mid grey tells both, and what is nearly black or nearly white doesn't.
        assert_eq!(of(128), [0.0, 0.0]);
        assert!(of(24)[0] > 0.95 && of(250)[1] > 0.95, "{:?} {:?}", of(24), of(250));
        // The lighter it is, the less a black bar is lost.
        let all: Vec<f32> = (0..=255).step_by(5).map(|v| of(v)[0]).collect();
        assert!(all.windows(2).all(|w| w[1] <= w[0]), "{all:?}");
    }

    /// The other end of the picture says nothing.
    #[test]
    fn only_what_is_under_it_counts() {
        let sky = map(1920, 1200, |_, y| if y < 200 { [5, 6, 10] } else { [240; 3] });
        let dock = [600.0, 1100.0, 700.0, 100.0];
        assert_eq!((sky.lost(SCREEN, &[TOP], 0.0), sky.lost(SCREEN, &[dock], 0.0)), (1.0, 0.0));
        let half = map(1920, 1200, |x, _| if x < 960 { [0; 3] } else { [200; 3] });
        assert!((half.lost(SCREEN, &[TOP], 0.0) - 0.5).abs() < 0.02);
        assert_eq!(half.lost(SCREEN, &[[0.0, 0.0, 100.0, 1200.0], [1800.0, 0.0, 100.0, 1200.0]], 0.0), 0.5);
        assert_eq!(half.lost((0.0, 0.0), &[TOP], 0.0) + half.lost(SCREEN, &[], 0.0), 0.0);
    }

    /// Cut in the middle as the wallpaper is: what falls out of a screen is not
    /// under anything, and each monitor sees its own.
    #[test]
    fn it_is_cut_as_each_screen_cuts_it() {
        // A black strip along the top fifth of a square.
        let square = map(1000, 1000, |_, y| if y < 200 { [0; 3] } else { [220; 3] });
        assert_eq!(square.lost((1600.0, 900.0), &[[0.0, 22.0, 1600.0, 46.0]], 0.0), 0.0);
        assert_eq!(square.lost((900.0, 1600.0), &[[0.0, 22.0, 900.0, 46.0]], 0.0), 1.0);
        // A tiny picture is one too.
        assert_eq!(map(1, 1, |_, _| [0; 3]).lost(SCREEN, &[TOP], 0.0), 1.0);
    }

    /// A big picture that took longer to read than the one after it.
    #[test]
    fn what_is_not_up_any_more_is_not_put() {
        let [a, b] = ["/w/a.png", "/w/b.png"].map(Path::new);
        assert!(stale(Some(a), Some(b)) && !stale(Some(b), Some(b)));
        assert!(!stale(None, Some(b)) && !stale(Some(a), None));
    }

    /// A city at night: its lamps are few, and the bar is lost all the same.
    #[test]
    fn a_few_lights_do_not_make_it_light() {
        let night = map(1920, 1200, |x, y| if (x / 24 + y / 24) % 9 == 0 { [255, 220, 150] } else { [8, 9, 16] });
        assert!(night.lost(SCREEN, &[TOP], 0.0) > 0.6);
        // Black and white squares smaller than a cell are a grey.
        let noise = map(1920, 1200, |x, y| [if (x + y) % 2 == 0 { 0 } else { 255 }; 3]);
        assert_eq!(noise.lost(SCREEN, &[TOP], 0.0), 0.0);
    }
}
