//! The edited image at full resolution, and saving or copying it.

use std::io::BufRead;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use tiny_skia::{Pixmap, Transform};

use super::annot::{self, Annot, Shape};
use super::censor::Under;
use super::frame::{self, Balance, FrameCfg, Geom, Pill, R};
use super::{pixels, render};
use crate::services::screenshot::edit;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Format {
    #[default]
    Png,
    Jpeg,
    /// Lossless.
    Webp,
}

impl Format {
    pub const ALL: [Format; 3] = [Format::Png, Format::Jpeg, Format::Webp];

    pub fn label(self) -> &'static str {
        match self {
            Format::Png => "PNG",
            Format::Jpeg => "JPEG",
            Format::Webp => "WebP",
        }
    }

    pub fn ext(self) -> &'static str {
        match self {
            Format::Png => "png",
            Format::Jpeg => "jpg",
            Format::Webp => "webp",
        }
    }

    pub fn of(path: &Path) -> Option<Format> {
        match path.extension()?.to_str()?.to_ascii_lowercase().as_str() {
            "png" => Some(Format::Png),
            "jpg" | "jpeg" => Some(Format::Jpeg),
            "webp" => Some(Format::Webp),
            _ => None,
        }
    }
}

/// What the result depends on (a snapshot of the editor).
#[derive(Clone)]
pub struct Export {
    pub src: Arc<Pixmap>,
    pub frame: FrameCfg,
    pub bal: Option<Balance>,
    pub pill: Option<Arc<Pill>>,
    pub geom: Geom,
    pub annots: Arc<Vec<Annot>>,
    /// Fractions of the frame.
    pub crop: Option<R>,
}

/// The crop in pixels of a `w`x`h` frame (at least 1x1, inside it). The size is
/// what gets rounded, not both edges: a 1:1 crop has to come out square.
pub fn crop_px(c: R, w: f32, h: f32) -> (u32, u32, u32, u32) {
    let span = |at: f32, len: f32, full: f32| {
        let (from, to) = (at.clamp(0.0, 1.0) * full, (at + len).clamp(0.0, 1.0) * full);
        let size = (to - from).round().min(full).max(1.0);
        (from.round().min(full - size).max(0.0) as u32, size as u32)
    };
    let ((x, w), (y, h)) = (span(c.x, c.w, w), span(c.y, c.h, h));
    (x, y, w, h)
}

pub fn crop(pm: &Pixmap, c: R) -> Option<Pixmap> {
    let (x, y, w, h) = crop_px(c, pm.width() as f32, pm.height() as f32);
    let mut out = Pixmap::new(w, h)?;
    pixels::copy_rounded(&mut out, pm, -(x as i32), -(y as i32), 0.0);
    Some(out)
}

pub fn render(e: &Export) -> Option<Pixmap> {
    let mut pm = frame::render(&e.src, &e.geom, 1.0, &e.frame, e.bal.as_ref(), e.pill.as_deref())?;
    let t = Transform::from_translate(e.geom.content.cx(), e.geom.content.cy());
    let unit = frame::unit(e.geom.content.w, e.geom.content.h);
    if !e.annots.is_empty() {
        let base = e.annots.iter().any(|a| matches!(a.shape, Shape::Censor(..) | Shape::Highlight(_))).then(|| pm.clone());
        let under = base.as_ref().map(|pm| Under { pm, t, id: render::new_id() });
        annot::draw_all(&mut pm, &e.annots, t, unit, under.as_ref(), None);
    }
    match e.crop {
        Some(c) => crop(&pm, c),
        None => Some(pm),
    }
}

/// The straight bytes of `pm`: RGB when nothing shows through.
fn straight(pm: &Pixmap) -> (Vec<u8>, bool) {
    let px = pm.data().as_chunks::<4>().0;
    if px.iter().all(|p| p[3] == 255) {
        return (px.iter().flat_map(|p| [p[0], p[1], p[2]]).collect(), true);
    }
    let up = |c: u8, a: u8| if a == 0 { 0 } else { ((c as u32 * 255 + a as u32 / 2) / a as u32).min(255) as u8 };
    (px.iter().flat_map(|p| [up(p[0], p[3]), up(p[1], p[3]), up(p[2], p[3]), p[3]]).collect(), false)
}

/// `pm` for what has no transparency (a JPEG, the text reader).
pub fn on_white(pm: &Pixmap) -> edit::Rgb {
    let data = pm.data().as_chunks::<4>().0.iter().flat_map(|p| [0, 1, 2].map(|c| p[c] + (255 - p[3]))).collect();
    edit::Rgb { w: pm.width(), h: pm.height(), data }
}

/// `pm` as a file. `quick` gives up some size to be ready sooner (the
/// clipboard).
pub fn encode(pm: &Pixmap, format: Format, quick: bool) -> Result<Vec<u8>, String> {
    use image::ExtendedColorType::{Rgb8, Rgba8};
    let (w, h) = (pm.width(), pm.height());
    let mut out = Vec::new();
    match format {
        Format::Png => {
            let (data, opaque) = straight(pm);
            let mut enc = png::Encoder::new(&mut out, w, h);
            enc.set_color(if opaque { png::ColorType::Rgb } else { png::ColorType::Rgba });
            enc.set_depth(png::BitDepth::Eight);
            enc.set_compression(if quick { png::Compression::Fast } else { png::Compression::Balanced });
            let mut writer = enc.write_header().map_err(|e| e.to_string())?;
            writer.write_image_data(&data).map_err(|e| e.to_string())?;
            writer.finish().map_err(|e| e.to_string())?;
        }
        Format::Jpeg => {
            image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 92).encode(&on_white(pm).data, w, h, Rgb8).map_err(|e| e.to_string())?;
        }
        Format::Webp => {
            let (data, opaque) = straight(pm);
            let color = if opaque { Rgb8 } else { Rgba8 };
            image::codecs::webp::WebPEncoder::new_lossless(&mut out).encode(&data, w, h, color).map_err(|e| e.to_string())?;
        }
    }
    Ok(out)
}

fn same_dir(a: &Path, b: &Path) -> bool {
    let canon = |p: &Path| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    canon(a) == canon(b)
}

/// Is it a place for files that go away, or one that can't be written?
fn passing(dir: &Path) -> bool {
    use std::os::unix::ffi::OsStrExt;
    let env = |v: &str| std::env::var_os(v).map(PathBuf::from).filter(|p| p.is_absolute());
    let cache = env("XDG_CACHE_HOME").unwrap_or_else(|| crate::services::util::home().join(".cache"));
    let places = [Some(std::env::temp_dir()), Some("/tmp".into()), Some("/var/tmp".into()), Some("/dev/shm".into()), Some(cache), env("XDG_RUNTIME_DIR")];
    if places.iter().flatten().any(|p| dir.starts_with(p)) {
        return true;
    }
    let Ok(path) = std::ffi::CString::new(dir.as_os_str().as_bytes()) else { return true };
    // SAFETY: a valid C string.
    unsafe { libc::access(path.as_ptr(), libc::W_OK | libc::X_OK) != 0 }
}

/// Is `input` one of our captures: the raw one in `originals/`, or the one
/// made from it? GNOME saves its own in the same folder, with no original
/// to go back to.
fn captured(input: &Path, captures: &Path) -> bool {
    let raw = captures.join("originals");
    let kept = || {
        let stem = input.file_stem();
        std::fs::read_dir(&raw).is_ok_and(|d| d.flatten().any(|f| Path::new(&f.file_name()).file_stem() == stem))
    };
    input.parent().is_some_and(|d| same_dir(d, &raw) || same_dir(d, captures) && kept())
}

/// The folder where the edits of `input` go: beside it, or with the
/// captures.
pub fn folder(input: &Path, captures: &Path) -> PathBuf {
    match input.parent().filter(|d| d.is_dir()) {
        Some(d) if !captured(input, captures) && !passing(d) => d.to_path_buf(),
        _ => captures.to_path_buf(),
    }
}

/// Where Save writes the edit of `input`: a capture becomes the edited
/// one, any other picture gets a new `NAME-edit` in `folder`.
pub fn target(input: &Path, captures: &Path, format: Format) -> PathBuf {
    let stem = input.file_stem().and_then(|s| s.to_str()).unwrap_or("edit").to_string();
    let dir = folder(input, captures);
    let named = |name: String| dir.join(format!("{name}.{}", format.ext()));
    if captured(input, captures) {
        return named(stem);
    }
    let first = named(format!("{stem}-edit"));
    if !first.exists() {
        return first;
    }
    (2..1000).map(|n| named(format!("{stem}-edit_{n}"))).find(|p| !p.exists()).unwrap_or(first)
}

pub fn save(path: &Path, bytes: &[u8]) -> Result<(), String> {
    if !crate::services::guard::may_write(path) {
        return Ok(());
    }
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    edit::write_atomic(path, bytes)
}

/// Copy as image/png on X11: a `screenshot --serve-clipboard` child owns the
/// clipboard (also after the editor closes) until something else is copied.
pub fn copy(png: &[u8]) -> Result<(), String> {
    use std::os::unix::process::CommandExt;
    static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let dir = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
    let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let tmp = dir.join(format!("nosbar-editor-{}-{n}.png", std::process::id()));
    edit::write_atomic(&tmp, png)?;
    let result = (|| {
        let exe = crate::services::screenshot::own_exe()?;
        let mut child = crate::services::util::command(exe)
            .arg("screenshot")
            .arg("--serve-clipboard")
            .arg(&tmp)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::null())
            .process_group(0)
            .spawn()
            .map_err(|e| e.to_string())?;
        let mut line = String::new();
        if let Some(out) = child.stdout.take() {
            let _ = std::io::BufReader::new(out).read_line(&mut line);
        }
        if line.trim() == "ok" {
            Ok(())
        } else {
            let _ = child.kill();
            let _ = child.wait();
            Err("clipboard: the copy did not start".to_string())
        }
    })();
    let _ = std::fs::remove_file(&tmp);
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crop_is_inside_and_never_empty() {
        assert_eq!(crop_px(R::new(0.1, 0.2, 0.5, 0.5), 100.0, 50.0), (10, 10, 50, 25));
        assert_eq!(crop_px(R::new(-0.5, 0.0, 3.0, 1.0), 100.0, 50.0), (0, 0, 100, 50));
        assert_eq!(crop_px(R::new(0.999, 0.999, 0.0, 0.0), 100.0, 50.0), (99, 49, 1, 1));
        let square = crop_px(R::new(0.2384, 0.1, 0.8 * 2655.0 / 4056.0, 0.8), 4056.0, 2655.0);
        assert_eq!((square.2, square.3), (2124, 2124));
        let mut pm = Pixmap::new(4, 2).unwrap();
        pm.pixels_mut()[3] = tiny_skia::PremultipliedColorU8::from_rgba(9, 9, 9, 255).unwrap();
        let c = crop(&pm, R::new(0.5, 0.0, 0.5, 0.5)).unwrap();
        assert_eq!((c.width(), c.height()), (2, 1));
        assert_eq!(c.pixels()[1].red(), 9);
    }

    #[test]
    fn save_target_replaces_captures_and_keeps_other_pictures() {
        let tmp = std::env::temp_dir().join(format!("nosbar-editor-target-{}", std::process::id()));
        let dir = tmp.join("Shots");
        std::fs::create_dir_all(dir.join("originals")).unwrap();
        let png = |p: &Path| target(p, &dir, Format::Png);
        // Its raw picture is gone, or never was.
        assert_eq!(png(&dir.join("a.png")), dir.join("a-edit.png"));
        std::fs::write(dir.join("originals/a.png"), b"x").unwrap();
        assert_eq!(png(&dir.join("a.png")), dir.join("a.png"));
        assert_eq!(png(&dir.join("originals/b.png")), dir.join("b.png"));
        let other = tmp.join("pic.jpg");
        assert_eq!(png(&other), dir.join("pic-edit.png"));
        std::fs::write(dir.join("pic-edit.png"), b"x").unwrap();
        assert_eq!(png(&other), dir.join("pic-edit_2.png"));
        assert_eq!(target(&other, &dir, Format::Webp), dir.join("pic-edit.webp"));
        assert_eq!(target(&dir.join("a.png"), &dir, Format::Jpeg), dir.join("a.jpg"));
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn every_format_can_be_read_back() {
        let mut pm = Pixmap::new(40, 30).unwrap();
        pm.fill(frame::sk_color([200, 40, 90, 255]));
        for f in Format::ALL {
            for quick in [true, false] {
                let back = frame::decode(&encode(&pm, f, quick).unwrap()).unwrap();
                assert_eq!((back.width(), back.height()), (40, 30));
                let p = back.pixels()[615];
                assert!(p.red().abs_diff(200) <= 3 && p.green().abs_diff(40) <= 3 && p.blue().abs_diff(90) <= 3, "{f:?} {p:?}");
            }
            assert_eq!(Format::of(Path::new(&format!("x.{}", f.ext()))), Some(f));
        }
        // See-through pixels: kept, or on white in a JPEG.
        pm.fill(frame::sk_color([200, 40, 90, 100]));
        let png = frame::decode(&encode(&pm, Format::Png, true).unwrap()).unwrap();
        assert_eq!(png.data(), pm.data());
        assert_eq!(frame::decode(&encode(&pm, Format::Webp, true).unwrap()).unwrap().data(), pm.data());
        let jpg = frame::decode(&encode(&pm, Format::Jpeg, true).unwrap()).unwrap();
        assert!(jpg.pixels()[0].alpha() == 255 && jpg.pixels()[0].green() > 160);
    }
}
