//! Small versions of the pictures the editor offers (backgrounds, last
//! captures), made on other threads: nothing waits for them.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};

use tiny_skia::Pixmap;

use super::{frame, pixels};

const WORKERS: usize = 3;

#[derive(Default)]
struct Shelf {
    /// None: asked for, or it can't be read.
    made: HashMap<(PathBuf, u32, u32), Option<Arc<Pixmap>>>,
    wanted: Vec<(PathBuf, u32, u32)>,
    workers: usize,
}

static SHELF: Mutex<Option<Shelf>> = Mutex::new(None);

fn lock() -> MutexGuard<'static, Option<Shelf>> {
    SHELF.lock().unwrap_or_else(|e| e.into_inner())
}

fn make((path, w, h): &(PathBuf, u32, u32)) -> Option<Arc<Pixmap>> {
    let img = frame::load(path).ok()?;
    let (iw, ih) = (img.width() as f32, img.height() as f32);
    let s = (*w as f32 / iw).max(*h as f32 / ih);
    let mut pm = Pixmap::new(*w, *h)?;
    pixels::place(&mut pm, &img, (s, s), ((*w as f32 - iw * s) / 2.0, (*h as f32 - ih * s) / 2.0));
    Some(Arc::new(pm))
}

fn work() {
    loop {
        let key = {
            let mut g = lock();
            let shelf = g.get_or_insert_default();
            match shelf.wanted.pop() {
                Some(k) => k,
                None => {
                    shelf.workers -= 1;
                    return;
                }
            }
        };
        let pm = make(&key);
        lock().get_or_insert_default().made.insert(key, pm);
        super::wake();
    }
}

/// `path` filling `w`x`h` pixels, if it's ready; otherwise it will be, and
/// the editor hears about it.
pub fn get(path: &Path, w: u32, h: u32) -> Option<Arc<Pixmap>> {
    let mut g = lock();
    let shelf = g.get_or_insert_default();
    let key = (path.to_path_buf(), w.max(1), h.max(1));
    if let Some(pm) = shelf.made.get(&key) {
        return pm.clone();
    }
    shelf.made.insert(key.clone(), None);
    // First asked, first made.
    shelf.wanted.insert(0, key);
    if shelf.workers < WORKERS {
        shelf.workers += 1;
        std::thread::spawn(work);
    }
    None
}

/// How many of `path` are ready: changes when its picture arrives.
pub fn ready(path: &Path) -> usize {
    let g = lock();
    g.as_ref().map_or(0, |s| s.made.iter().filter(|(k, v)| k.0 == path && v.is_some()).count())
}
