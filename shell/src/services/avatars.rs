//! Avatar picker for Settings: images under ~/Pictures (two levels, without
//! Screenshots) as square thumbnails, decoded off the UI thread and cached
//! like the wallpaper thumbnails. The chosen image is copied, cropped and
//! scaled, to ~/.config/nosbar/avatar.png, which the bar draws.
//!
//! Topic `avatars`: `{"dir": "...", "items": [{"path", "thumb"}], "seq": N}`;
//! `thumb` is empty until its thumbnail exists. `seq` changes whenever the
//! avatar file is rewritten.

use super::{util, wallpaper};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Mutex;

const THUMB: u32 = 128;
const AVATAR: u32 = 256;
const MAX_IMAGES: usize = 60;

static BUSY: AtomicBool = AtomicBool::new(false);
static SEQ: AtomicU64 = AtomicU64::new(0);
static TURN: AtomicU64 = AtomicU64::new(0);
static ITEMS: Mutex<Vec<Value>> = Mutex::new(Vec::new());

pub fn pictures_dir() -> PathBuf {
    util::home().join("Pictures")
}

fn thumbs_dir() -> PathBuf {
    util::cache_dir().join("avatars")
}

/// The image the bar shows when an avatar is set.
pub fn avatar_file() -> PathBuf {
    crate::settings::config_dir().join("nosbar/avatar.png")
}

/// Images in `dir` and its direct subfolders, sorted, hidden files and
/// `Screenshots` skipped, at most `MAX_IMAGES`.
pub fn scan(dir: &Path) -> Vec<PathBuf> {
    let list_dir = |d: &Path| -> Vec<PathBuf> {
        let mut v: Vec<PathBuf> = std::fs::read_dir(d)
            .map(|rd| rd.flatten().map(|e| e.path()).collect())
            .unwrap_or_default();
        v.retain(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| !n.starts_with('.') && n != "Screenshots")
        });
        v.sort();
        v
    };
    let mut out = Vec::new();
    for p in list_dir(dir) {
        if p.is_dir() {
            out.extend(list_dir(&p).into_iter().filter(|f| f.is_file() && wallpaper::is_image(f)));
        } else if p.is_file() && wallpaper::is_image(&p) {
            out.push(p);
        }
        if out.len() >= MAX_IMAGES {
            break;
        }
    }
    out.truncate(MAX_IMAGES);
    out
}

fn publish(items: &[Value]) {
    *ITEMS.lock().unwrap_or_else(|e| e.into_inner()) = items.to_vec();
    crate::bus::publish(
        "avatars",
        &json!({
            "dir": pictures_dir().to_string_lossy(),
            "items": items,
            "seq": SEQ.load(Ordering::Relaxed),
        }),
    );
}

fn item(p: &Path, ready: bool) -> Value {
    let thumb = wallpaper::thumb_path_in(&thumbs_dir(), p);
    json!({
        "path": p.to_string_lossy(),
        "thumb": if ready || thumb.exists() { thumb.to_string_lossy().into_owned() } else { String::new() },
    })
}

/// Rescan and fill in missing thumbnails, in a thread. Calls while one runs are dropped.
pub fn refresh() {
    if !crate::settings::live() {
        return;
    }
    if BUSY.swap(true, Ordering::AcqRel) {
        return;
    }
    std::thread::spawn(|| {
        // Cleared even if a decoder panics, so the picker can refresh again.
        struct Done;
        impl Drop for Done {
            fn drop(&mut self) {
                BUSY.store(false, Ordering::Release);
            }
        }
        let _done = Done;
        let list = scan(&pictures_dir());
        let mut items: Vec<Value> = list.iter().map(|p| item(p, false)).collect();
        publish(&items);
        let mut decoded = false;
        for (i, p) in list.iter().enumerate() {
            let thumb = wallpaper::thumb_path_in(&thumbs_dir(), p);
            if thumb.exists() {
                continue;
            }
            match wallpaper::open(p) {
                Ok(img) => {
                    let t = img.resize_to_fill(THUMB, THUMB, image::imageops::FilterType::Triangle);
                    drop(img);
                    match wallpaper::save_png(&t, &thumb) {
                        Ok(()) => items[i] = item(p, true),
                        Err(e) => eprintln!("nosbar: avatars: {e}"),
                    }
                    decoded = true;
                }
                Err(e) => eprintln!("nosbar: avatars: {e}"),
            }
            // Show thumbnails as they arrive, a few at a time.
            if i % 6 == 5 {
                publish(&items);
            }
        }
        if decoded {
            wallpaper::trim();
        }
        publish(&items);
    });
}

/// Crop `src` to a square and write it as the bar's avatar, in a thread.
/// An empty `src` removes the avatar file (the bar goes back to the default).
pub fn apply(src: String) {
    if !crate::settings::live() {
        return;
    }
    let turn = TURN.fetch_add(1, Ordering::Relaxed) + 1;
    std::thread::spawn(move || {
        // One at a time, and only the last one picked: a big photo decodes
        // for longer than the small one picked after it.
        static ONE: Mutex<()> = Mutex::new(());
        let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
        if TURN.load(Ordering::Relaxed) != turn {
            return;
        }
        let dest = avatar_file();
        let result = if src.is_empty() {
            match std::fs::remove_file(&dest) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.to_string()),
                _ => Ok(()),
            }
        } else {
            wallpaper::open(Path::new(&src)).and_then(|img| {
                let sq = img.resize_to_fill(AVATAR, AVATAR, image::imageops::FilterType::Lanczos3);
                drop(img);
                wallpaper::save_png(&sq, &dest)
            })
        };
        if let Err(e) = result {
            eprintln!("nosbar: avatar: {e}");
        }
        wallpaper::trim();
        SEQ.fetch_add(1, Ordering::Relaxed);
        let items = ITEMS.lock().unwrap_or_else(|e| e.into_inner()).clone();
        publish(&items);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scan_two_levels_skips_screenshots_and_hidden() {
        let dir = std::env::temp_dir().join(format!("nosbar-avatars-{}", std::process::id()));
        for d in ["Screenshots", "Fotos", ".hidden", "Fotos/deep"] {
            std::fs::create_dir_all(dir.join(d)).unwrap();
        }
        for f in ["a.png", "b.txt", "Screenshots/s.png", "Fotos/c.JPG", ".hidden/h.png", "Fotos/deep/d.png"] {
            std::fs::write(dir.join(f), b"x").unwrap();
        }
        let names: Vec<String> = scan(&dir)
            .iter()
            .map(|p| p.strip_prefix(&dir).unwrap().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, ["Fotos/c.JPG", "a.png"]);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
