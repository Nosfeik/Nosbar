//! The launcher's own icon (`notch.launcher_icon`) in the bar's accent.
//! The file is read and recolored off the UI thread; the view shows the
//! ghost until the `notch_icon` topic says it is ready.

use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use crate::services::{prefs, util};
use crate::ui::Color;

struct Icon {
    file: String,
    color: Color,
    ready: Option<PathBuf>,
}

/// The last ones asked for, newest at the end: a lit pill has its own, and
/// with two monitors both show at once.
static ICONS: Mutex<Vec<Icon>> = Mutex::new(Vec::new());
const KEPT: usize = 4;

/// The image to draw now, if there is one: in another color until the right
/// one is ready.
pub fn path(file: &str, color: Color) -> Option<PathBuf> {
    if file.trim().is_empty() {
        return None;
    }
    let mut icons = ICONS.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(i) = icons.iter().find(|i| i.file == file && i.color == color) {
        return i.ready.clone().or_else(|| any(&icons, file));
    }
    if icons.len() == KEPT {
        icons.remove(0);
    }
    icons.push(Icon { file: file.to_owned(), color, ready: None });
    let name = file.to_owned();
    std::thread::spawn(move || load(&name, color));
    any(&icons, file)
}

fn any(icons: &[Icon], file: &str) -> Option<PathBuf> {
    icons.iter().rev().filter(|i| i.file == file).find_map(|i| i.ready.clone())
}

fn load(file: &str, color: Color) {
    let ready = prefs::folder(file).and_then(|p| tinted(&p, color));
    let mut icons = ICONS.lock().unwrap_or_else(|e| e.into_inner());
    // (Many others may have been asked for meanwhile.)
    if let Some(icon) = icons.iter_mut().find(|i| i.file == file && i.color == color) {
        crate::bus::publish("notch_icon", &serde_json::json!({ "path": ready }));
        icon.ready = ready;
    }
}

/// `file` as it is, or its copy in `color` if it is an SVG of one color.
fn tinted(file: &Path, color: Color) -> Option<PathBuf> {
    if !file.is_file() {
        return None;
    }
    if file.extension().is_none_or(|e| !e.eq_ignore_ascii_case("svg")) {
        return Some(file.to_owned());
    }
    let Some(svg) = recolor(&std::fs::read_to_string(file).ok()?, color) else {
        return Some(file.to_owned());
    };
    let mut h = std::collections::hash_map::DefaultHasher::new();
    svg.hash(&mut h);
    let out = util::cache_dir().join("notch").join(format!("launcher-{:016x}.svg", h.finish()));
    if !out.is_file() {
        crate::settings::write_atomic(&out, svg).ok()?;
    }
    Some(out)
}

/// The SVG with its only hex color changed (None = it has several, or none).
fn recolor(svg: &str, color: Color) -> Option<String> {
    let mut found: Vec<&str> = Vec::new();
    for (i, _) in svg.match_indices('#') {
        let hex = svg[i + 1..].bytes().take_while(u8::is_ascii_hexdigit).count();
        // An id (`url(#a)`, `href="#a"`) is no color.
        let before = svg[..i].trim_end_matches(['"', '\'', ' ']);
        if matches!(hex, 3 | 6) && (before.ends_with('=') || before.ends_with(':')) && !before.ends_with("href=") {
            found.push(&svg[i..=i + hex]);
        }
    }
    let one = *found.first()?;
    found
        .iter()
        .all(|c| c.eq_ignore_ascii_case(one))
        .then(|| found.iter().fold(svg.to_owned(), |s, c| s.replace(c, &format!("#{:02x}{:02x}{:02x}", color.r, color.g, color.b))))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_svgs_of_one_color_take_the_accent() {
        let c = Color::hex(0x86dfa5);
        let one = r##"<svg><path fill="#60a5fa"/><path style="stroke: #60A5FA; fill: none"/></svg>"##;
        assert_eq!(recolor(one, c).unwrap(), r##"<svg><path fill="#86dfa5"/><path style="stroke: #86dfa5; fill: none"/></svg>"##);
        assert_eq!(recolor(r##"<svg><path fill="#fff"/><path fill="#000"/></svg>"##, c), None);
        assert_eq!(recolor(r##"<svg><use href="#abc"/><path fill="url(#abc)"/></svg>"##, c), None);
    }
}
