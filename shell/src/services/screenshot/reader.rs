//! What a capture says instead of how it looks: the color of a pixel and the
//! text of a region (tesseract). The result goes to the clipboard.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Stdio;

use super::edit::{self, Rgb};
use super::{freeze, marks};
use crate::services::{notifications, util};
use crate::settings::tr;

pub const OCR: &str = "tesseract";

pub use crate::services::machine::installed;

/// What the tools page can offer: `{text}`. Looks at the disk: call it off
/// the UI thread.
pub fn publish_tools() {
    crate::bus::publish("tools", &serde_json::json!({"text": installed(OCR)}));
}

type Taker = fn(Option<[u8; 3]>);
static TAKER: std::sync::Mutex<Option<Taker>> = std::sync::Mutex::new(None);

/// The next color that is picked is for `f`: neither the clipboard nor a notification
/// hear of it. None: they gave up.
pub fn next_color(f: Taker) {
    *TAKER.lock().unwrap_or_else(|e| e.into_inner()) = Some(f);
}
fn taker() -> Option<Taker> {
    TAKER.lock().unwrap_or_else(|e| e.into_inner()).take()
}
/// The picker is gone: whoever waits for a color hears that there is none.
pub(super) fn gave_up() {
    if let Some(f) = taker() {
        f(None);
    }
}

pub fn color(rgb: [u8; 3]) -> Result<(), String> {
    if let Some(f) = taker() {
        f(Some(rgb));
        return Ok(());
    }
    let hex = marks::hex(rgb);
    freeze::copy_text(&hex)?;
    // The color itself is the notification's picture.
    let dir = util::cache_dir();
    let path = dir.join("color.png");
    let side = 96;
    let img = Rgb { w: side, h: side, data: rgb.repeat((side * side) as usize) };
    let saved = std::fs::create_dir_all(&dir).map_err(|e| e.to_string()).and_then(|()| edit::write_atomic(&path, &edit::encode_png(&img)?));
    let picture = saved.is_ok().then(|| path.to_string_lossy().into_owned());
    super::said(notifications::post_local(tr("Color", "Color"), &hex, tr("Copiado", "Copied"), picture.as_deref(), &[]));
    Ok(())
}

/// The languages to read with: Spanish and English of those installed.
fn languages(list: &str) -> String {
    let have: Vec<&str> = list.lines().map(str::trim).collect();
    let mut want: Vec<&str> = ["spa", "eng"].into_iter().filter(|l| have.contains(l)).collect();
    if want.is_empty() {
        want.extend(have.iter().skip(1).find(|l| **l != "osd" && !l.is_empty()));
    }
    want.join("+")
}

/// Trailing blanks, runs of empty lines and the form feed tesseract ends
/// a page with.
fn tidy(text: &str) -> String {
    let mut out = String::new();
    let mut empty = 0;
    for line in text.replace('\u{c}', "").lines().map(str::trim_end) {
        empty = if line.is_empty() { empty + 1 } else { 0 };
        if empty < 2 {
            out.push_str(line);
            out.push('\n');
        }
    }
    out.trim().to_owned()
}

pub fn read_text(img: &Rgb) -> Result<String, String> {
    let list = util::command(OCR).arg("--list-langs").output().map_err(|e| format!("{OCR}: {e}"))?;
    let languages = languages(&String::from_utf8_lossy(&list.stdout));
    // It expects print at 300 dpi; text on a screen is a third of that. More
    // than twice only helps a lone line.
    let grow = if img.h < 80 { 3 } else { 2 };
    let gray = image::RgbImage::from_raw(img.w, img.h, img.data.clone())
        .map(|i| image::imageops::grayscale(&i))
        .map(|i| image::imageops::resize(&i, img.w * grow, img.h * grow, image::imageops::FilterType::Triangle))
        .ok_or("empty selection")?;
    let png = edit::encode(gray.width(), gray.height(), png::ColorType::Grayscale, gray.as_raw())?;
    // 3: find the blocks. 6: one block, for a lone line it takes for noise.
    for layout in ["3", "6"] {
        let mut cmd = util::command(OCR);
        cmd.args(["stdin", "stdout", "--dpi", "300", "--psm", layout]);
        if !languages.is_empty() {
            cmd.args(["-l", &languages]);
        }
        let mut child = cmd
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("{OCR}: {e}"))?;
        let input = child.stdin.take().map(|mut i| i.write_all(&png));
        let out = child.wait_with_output().map_err(|e| format!("{OCR}: {e}"))?;
        if let Some(Err(e)) = input.filter(|_| !out.status.success()) {
            return Err(format!("{OCR}: {e}"));
        }
        let text = tidy(&String::from_utf8_lossy(&out.stdout));
        if !text.is_empty() {
            return Ok(text);
        }
    }
    Ok(String::new())
}

/// How it starts, on one line that fits a notification.
fn glimpse(text: &str) -> String {
    let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    match line.char_indices().nth(80) {
        Some((end, _)) => format!("{}…", line[..end].trim_end()),
        None => line,
    }
}

pub fn text(img: &Rgb) -> Result<(), String> {
    let app = tr("Texto", "Text");
    let text = read_text(img)?;
    if text.is_empty() {
        super::said(notifications::post_local(app, tr("No encontré texto", "No text found"), "", None, &[]));
        return Ok(());
    }
    freeze::copy_text(&text)?;
    super::said(notifications::post_local(app, tr("Texto copiado", "Text copied"), &glimpse(&text), None, &[]));
    Ok(())
}

/// Delete a capture: to the trash, so a slip can be undone. Where there is
/// none (a tmpfs, some mounts) it is gone for good, but only out of our own
/// `folders`.
pub fn discard(path: &Path, folders: &[PathBuf]) -> Result<(), String> {
    let out = util::command("gio").arg("trash").arg(path).output().map_err(|e| format!("gio: {e}"))?;
    if out.status.success() {
        return Ok(());
    }
    if !path.is_file() || !ours(path, folders) {
        return Err(String::from_utf8_lossy(&out.stderr).trim().to_owned());
    }
    std::fs::remove_file(path).map_err(|e| format!("{}: {e}", path.display()))
}

fn ours(path: &Path, folders: &[PathBuf]) -> bool {
    let real = |p: &Path| p.canonicalize().ok();
    path.parent().and_then(real).is_some_and(|dir| folders.iter().any(|f| real(f).as_ref() == Some(&dir)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_with_the_languages_there_are() {
        let list = "List of available languages in \"/usr/share/tessdata/\" (3):\neng\nosd\nspa\n";
        assert_eq!(languages(list), "spa+eng");
        assert_eq!(languages("List:\nosd\nfra\n"), "fra");
        assert_eq!(languages(""), "");
    }

    #[test]
    fn text_comes_out_clean() {
        assert_eq!(tidy("uno  \n\n\n\ndos\n\u{c}"), "uno\n\ndos");
        assert_eq!(glimpse("hola\n\n  mundo"), "hola mundo");
        assert_eq!(glimpse(&"ñ".repeat(90)), "ñ".repeat(80) + "…");
    }

    #[test]
    fn only_deletes_for_good_in_its_own_folders() {
        let dir = std::env::temp_dir().join(format!("nosbar-ours-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("shots/more")).unwrap();
        let own = [dir.join("shots"), dir.join("missing")];
        assert!(ours(&dir.join("shots/a.png"), &own));
        assert!(ours(&dir.join("shots/more/../a.png"), &own));
        assert!(!ours(&dir.join("shots/more/a.png"), &own));
        assert!(!ours(&dir.join("shots/../a.png"), &own));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
