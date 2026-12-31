//! The cover of a song cropped to a square. Made once per cover on a thread of
//! its own and kept for the last few.

use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use image::{imageops, RgbaImage};

/// Side of the cover kept (it is drawn at 112 logical px at most).
const COVER: u32 = 224;
/// A cover's file: more than this is no cover.
const MAX_FILE: u64 = 24 * 1024 * 1024;
const MAX_SIDE: u32 = 8000;
const KEEP: usize = 3;

pub struct Art {
    pub key: String,
    pub cover: RgbaImage,
}

/// Newest last. None = being made, or it could not be read.
static CACHE: Mutex<Vec<(String, Option<Arc<Art>>)>> = Mutex::new(Vec::new());

fn cache() -> std::sync::MutexGuard<'static, Vec<(String, Option<Arc<Art>>)>> {
    CACHE.lock().unwrap_or_else(|e| e.into_inner())
}

/// The art of `key`, if it is ready.
pub fn get(key: &str) -> Option<Arc<Art>> {
    cache().iter().find(|(k, _)| k == key).and_then(|(_, a)| a.clone())
}

/// Start making the art of the cover at `path`; the `media_art` topic says
/// when it is there. Nothing if it is or it is on its way.
pub fn want(key: &str, path: &str) {
    let mut c = cache();
    if let Some(i) = c.iter().position(|(k, _)| k == key) {
        let hit = c.remove(i);
        c.push(hit);
        return;
    }
    if c.len() >= KEEP {
        c.remove(0);
    }
    c.push((key.to_owned(), None));
    drop(c);
    let (key, path) = (key.to_owned(), path.to_owned());
    std::thread::spawn(move || {
        let Some(art) = load(&path).map(|cover| make(key.clone(), cover)) else { return };
        if let Some(slot) = cache().iter_mut().find(|(k, _)| *k == key) {
            slot.1 = Some(Arc::new(art));
        }
        static SEQ: AtomicU64 = AtomicU64::new(0);
        let seq = SEQ.fetch_add(1, Ordering::Relaxed);
        crate::bus::publish("media_art", &serde_json::json!({"key": key, "seq": seq}));
    });
}

fn load(path: &str) -> Option<RgbaImage> {
    let path = Path::new(path);
    if !std::fs::metadata(path).is_ok_and(|m| m.is_file() && m.len() <= MAX_FILE) {
        return None;
    }
    let mut reader = image::ImageReader::open(path).ok()?.with_guessed_format().ok()?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(MAX_SIDE);
    limits.max_image_height = Some(MAX_SIDE);
    reader.limits(limits);
    Some(reader.decode().ok()?.into_rgba8())
}

/// The square in the middle of `img`.
pub fn make(key: String, img: RgbaImage) -> Art {
    let (w, h) = img.dimensions();
    let square = w.min(h);
    let crop = imageops::crop_imm(&img, (w - square) / 2, (h - square) / 2, square, square);
    let side = square.min(COVER);
    Art { key, cover: imageops::resize(&*crop, side, side, imageops::FilterType::Triangle) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgba;

    #[test]
    fn a_cover_is_cropped_square() {
        // Wide: red sides that the square leaves out, green in the middle.
        let img = RgbaImage::from_fn(900, 300, |x, _| {
            if (300..600).contains(&x) { Rgba([0, 200, 0, 255]) } else { Rgba([200, 0, 0, 255]) }
        });
        let art = make("k".into(), img);
        assert_eq!(art.cover.dimensions(), (COVER, COVER));
        assert_eq!(art.cover.get_pixel(3, 90).0, [0, 200, 0, 255]);
        // A big one is made smaller; a tiny one is not enlarged.
        assert_eq!(make("k".into(), RgbaImage::new(1000, 1000)).cover.width(), COVER);
        assert_eq!(make("k".into(), RgbaImage::new(1, 1)).cover.width(), 1);
    }

    #[test]
    fn a_broken_file_is_no_cover() {
        assert!(load("/dev/null").is_none());
        assert!(load("/nonexistent/cover.png").is_none());
    }
}
