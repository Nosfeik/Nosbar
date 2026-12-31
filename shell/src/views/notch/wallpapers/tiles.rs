//! Pictures of the tiles on screen: thumbnails decoded, scaled and rounded
//! on a thread of their own, that starts when a tile without its picture is
//! painted and ends with the last one. Only what the grid shows is kept, and
//! at the size it shows it.

use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, LazyLock, Mutex, MutexGuard};
use std::time::{Duration, Instant};
use tiny_skia::Pixmap;

use super::super::kit as k;
use crate::ui::Color;

/// Thumbnail file and the size of its tile, in device pixels.
type Key = (PathBuf, u32, u32);

/// Where the picture of a tile is read from.
#[derive(Clone, Debug)]
pub struct Source {
    pub thumb: PathBuf,
    /// The wallpaper itself.
    pub whole: PathBuf,
}
impl Source {
    /// The thumbnail is 384 wide: a tile much bigger than that, as there are
    /// when the folder has two or three, would be seen blurred.
    fn file(&self, w: u32) -> &Path {
        const SHARP: u32 = 556;
        if w > SHARP { &self.whole } else { &self.thumb }
    }
}

#[derive(Default)]
struct Tiles {
    ready: HashMap<Key, Arc<Pixmap>>,
    /// Asked for and not there yet, the last one first.
    want: Vec<(Key, Source)>,
    /// Times each thumbnail's picture came or went. What was painted without
    /// it is remembered: a tile that comes back has to be painted anew, or
    /// nobody asks for its picture again.
    turns: HashMap<PathBuf, u64>,
    working: bool,
}

impl Tiles {
    fn keep(&mut self, shown: &[&Path]) {
        let turns = &mut self.turns;
        let mut stays = |k: &Key| {
            let stays = shown.contains(&k.0.as_path());
            if !stays {
                *turns.entry(k.0.clone()).or_default() += 1;
            }
            stays
        };
        self.ready.retain(|k, _| stays(k));
        self.want.retain(|(k, _)| stays(k));
    }

    fn came(&mut self, key: Key, pm: Pixmap) {
        *self.turns.entry(key.0.clone()).or_default() += 1;
        // The size of before was only for the meantime.
        self.ready.retain(|k, _| k.0 != key.0);
        self.ready.insert(key, Arc::new(pm));
    }

    /// How many sizes of `thumb` are there.
    fn sizes(&self, thumb: &Path) -> usize {
        self.ready.keys().filter(|k| k.0 == thumb).count()
    }
}

static TILES: LazyLock<Mutex<Tiles>> = LazyLock::new(Mutex::default);
static SEQ: AtomicU64 = AtomicU64::new(0);

fn tiles() -> MutexGuard<'static, Tiles> {
    TILES.lock().unwrap_or_else(|e| e.into_inner())
}

/// The picture is there (at any size): the tile can show it.
pub fn ready(thumb: &Path) -> bool {
    tiles().sizes(thumb) > 0
}

/// The canvas of a tile: its picture, or a request for it and meanwhile the one
/// of another size, if there is one.
pub fn draw(from: &Source, w: u32, h: u32, radius: f32) -> Option<Pixmap> {
    let (there, other) = {
        let t = tiles();
        let there = t.ready.get(&(from.thumb.clone(), w, h)).cloned();
        let other = || t.ready.iter().find(|(k, _)| k.0 == from.thumb).map(|(_, pm)| pm.clone());
        (there.clone(), if there.is_none() { other() } else { None })
    };
    if there.is_none() {
        ask(from, w, h, radius);
    }
    match there {
        Some(pm) => Some(Pixmap::clone(&pm)),
        None => stretched(other?.as_ref(), w, h, radius * w as f32),
    }
}

/// `pm` over all of `w`x`h`, its middle in the middle, with corners of `r`.
fn stretched(pm: &Pixmap, w: u32, h: u32, r: f32) -> Option<Pixmap> {
    let mut to = Pixmap::new(w, h)?;
    let (pw, ph) = (pm.width() as f32, pm.height() as f32);
    let by = (w as f32 / pw).max(h as f32 / ph);
    let at = tiny_skia::Transform::from_row(by, 0.0, 0.0, by, (w as f32 - pw * by) / 2.0, (h as f32 - ph * by) / 2.0);
    let paint = tiny_skia::PixmapPaint { quality: tiny_skia::FilterQuality::Bilinear, ..Default::default() };
    to.draw_pixmap(0, 0, pm.as_ref(), &paint, at, None);
    for (i, px) in to.pixels_mut().iter_mut().enumerate() {
        let cover = cover(i, (w, h), r);
        if cover < 1.0 {
            let m = |v: u8| (f32::from(v) * cover) as u8;
            *px = tiny_skia::PremultipliedColorU8::from_rgba(m(px.red()), m(px.green()), m(px.blue()), m(px.alpha()))?;
        }
    }
    Some(to)
}

/// An edge `line` wide over a picture with corners of `r`, as the border of a
/// box is painted.
pub fn ring(pm: &mut Pixmap, line: f32, r: f32, c: Color) {
    let (w, h) = (pm.width() as f32, pm.height() as f32);
    let paths = [k::round_rect(0.0, 0.0, w, h, r), k::round_rect(line, line, w - 2.0 * line, h - 2.0 * line, (r - line).max(0.0))];
    let mut both = tiny_skia::PathBuilder::new();
    paths.iter().flatten().for_each(|p| both.push_path(p));
    let mut ink = tiny_skia::Paint { anti_alias: true, ..Default::default() };
    ink.set_color_rgba8(c.r, c.g, c.b, c.a);
    if let Some(p) = both.finish() {
        pm.fill_path(&p, &ink, tiny_skia::FillRule::EvenOdd, tiny_skia::Transform::identity(), None);
    }
}

/// Have the picture made, if it isn't there.
pub fn ask(from: &Source, w: u32, h: u32, radius: f32) {
    let key = (from.thumb.clone(), w, h);
    let mut t = tiles();
    if t.ready.contains_key(&key) {
        return;
    }
    if !t.want.iter().any(|(k, _)| *k == key) {
        t.want.push((key, from.clone()));
    }
    if !std::mem::replace(&mut t.working, true) {
        let work = move || work(radius);
        if std::thread::Builder::new().name("tiles".into()).spawn(work).is_err() {
            t.working = false;
        }
    }
}

/// Drop every picture but these thumbnails'.
pub fn keep(shown: &[&Path]) {
    tiles().keep(shown);
}

/// Changes when the picture of `thumb` comes or goes (`Kind::Canvas`' gen).
pub fn gen(thumb: &Path) -> u64 {
    let mut h = DefaultHasher::new();
    (thumb, tiles().turns.get(thumb)).hash(&mut h);
    h.finish()
}

fn work(radius: f32) {
    let mut told = Instant::now();
    loop {
        let (key, from) = {
            let mut t = tiles();
            let Some(next) = t.want.last().cloned() else {
                t.working = false;
                break;
            };
            next
        };
        let pm = load(&from, (key.1, key.2), radius);
        let mut t = tiles();
        // Scrolled away meanwhile: `keep` took it out of the list.
        if let Some(i) = t.want.iter().position(|(k, _)| *k == key) {
            t.want.remove(i);
            if let Some(pm) = pm {
                t.came(key, pm);
            }
        }
        drop(t);
        if told.elapsed() > Duration::from_millis(40) {
            tell();
            told = Instant::now();
        }
    }
    tell();
    crate::services::wallpaper::trim();
}

/// The grid paints itself again.
fn tell() {
    crate::bus::publish("wall_tiles", &serde_json::json!({"seq": SEQ.fetch_add(1, Ordering::Relaxed)}));
}

fn load(from: &Source, (w, h): (u32, u32), radius: f32) -> Option<Pixmap> {
    let open = crate::services::wallpaper::open;
    let img = open(from.file(w)).or_else(|_| open(&from.thumb)).ok()?;
    let img = img.resize_to_fill(w, h, image::imageops::FilterType::Triangle).to_rgb8();
    rounded(img.as_raw(), w, h, radius * w as f32)
}

/// How much of the pixel `i` of `w`x`h` is inside of corners of radius `r`.
fn cover(i: usize, (w, h): (u32, u32), r: f32) -> f32 {
    let (x, y) = ((i as u32 % w) as f32 + 0.5, (i as u32 / w) as f32 + 0.5);
    // How far into the corner's square it is.
    let (dx, dy) = ((r - x.min(w as f32 - x)).max(0.0), (r - y.min(h as f32 - y)).max(0.0));
    if dx > 0.0 && dy > 0.0 { (r - dx.hypot(dy) + 0.5).clamp(0.0, 1.0) } else { 1.0 }
}

/// RGB pixels as a pixmap with corners of radius `r`.
fn rounded(rgb: &[u8], w: u32, h: u32, r: f32) -> Option<Pixmap> {
    let mut pm = Pixmap::new(w, h)?;
    for (i, (px, c)) in pm.pixels_mut().iter_mut().zip(rgb.as_chunks::<3>().0).enumerate() {
        let cover = cover(i, (w, h), r);
        let m = |v: u8| (f32::from(v) * cover).round() as u8;
        *px = tiny_skia::PremultipliedColorU8::from_rgba(m(c[0]), m(c[1]), m(c[2]), (255.0 * cover).round() as u8)?;
    }
    Some(pm)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn corners_are_round_and_the_rest_is_opaque() {
        let pm = rounded(&[200; 40 * 20 * 3], 40, 20, 8.0).unwrap();
        let a = |x, y| pm.pixel(x, y).unwrap().alpha();
        for (x, y) in [(0, 0), (39, 0), (0, 19), (39, 19)] {
            assert_eq!(a(x, y), 0, "{x},{y}");
        }
        assert_eq!((a(20, 0), a(0, 10), a(8, 8)), (255, 255, 255));
        assert_eq!(pm.pixel(20, 10).unwrap().red(), 200);
    }

    #[test]
    fn only_the_shown_ones_stay() {
        let (a, b) = (PathBuf::from("/t/a.png"), PathBuf::from("/t/b.png"));
        let pm = || Arc::new(Pixmap::new(1, 1).unwrap());
        // Not the shared ones: the tests of the page empty them.
        let mut t = Tiles::default();
        t.ready.extend([((a.clone(), 1, 1), pm()), ((a.clone(), 2, 2), pm()), ((b.clone(), 1, 1), pm())]);
        t.want.push(((b.clone(), 2, 2), Source { thumb: b.clone(), whole: b.clone() }));
        t.keep(&[a.as_path()]);
        assert_eq!((t.sizes(&a), t.sizes(&b), t.want.len()), (2, 0, 0));
        let before = t.turns.get(&a).copied();
        t.keep(&[]);
        assert_eq!(t.sizes(&a), 0);
        // Gone, and one that was only asked for: both are painted again.
        assert!(t.turns.get(&a).copied() > before && t.turns.contains_key(&b));
        // One size of each: the last one that came.
        t.came((a.clone(), 1, 1), Pixmap::new(1, 1).unwrap());
        t.came((a.clone(), 3, 3), Pixmap::new(3, 3).unwrap());
        assert_eq!((t.sizes(&a), t.ready.contains_key(&(a.clone(), 3, 3))), (1, true));
    }

    #[test]
    fn a_picture_of_another_size_stands_in_all_of_the_tile() {
        let mut pm = Pixmap::new(40, 20).unwrap();
        pm.fill(tiny_skia::Color::WHITE);
        for (w, h) in [(80, 20), (40, 60), (10, 5)] {
            let to = stretched(&pm, w, h, 0.0).unwrap();
            assert_eq!((to.width(), to.height()), (w, h));
            assert!(to.pixels().iter().all(|p| p.alpha() > 200), "{w}x{h}");
            // With the corners of the tile.
            let round = stretched(&pm, w, h, 2.0).unwrap();
            assert!(round.pixel(0, 0).unwrap().alpha() < 200 && round.pixel(w / 2, h / 2) == to.pixel(w / 2, h / 2));
        }
    }

    #[test]
    fn only_a_big_tile_is_read_from_the_wallpaper() {
        let from = Source { thumb: "/t/a.png".into(), whole: "/w/a.jpg".into() };
        assert_eq!([240, 440, 700].map(|w| from.file(w).starts_with("/w")), [false, false, true]);
    }
}
