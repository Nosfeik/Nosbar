//! What the editor remembers between images (like Gradia's settings):
//! `editor.json` next to settings.toml.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use super::export::Format;
use super::frame::{FrameCfg, Gradient};
use super::tools::ToolOpts;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Saved {
    pub frame: FrameCfg,
    pub hide_sidebar: bool,
    pub tools: ToolOpts,
    /// Gradients the user kept.
    pub gradients: Vec<Gradient>,
    pub format: Format,
}

pub fn path() -> PathBuf {
    let s = crate::settings::path();
    s.parent().map(|d| d.join("editor.json")).unwrap_or_else(|| PathBuf::from("editor.json"))
}

pub fn load() -> Saved {
    if cfg!(test) {
        return Saved::default();
    }
    std::fs::read_to_string(path()).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
}

pub fn save(s: &Saved) {
    if cfg!(test) {
        return;
    }
    let p = path();
    if let (Some(dir), Ok(text)) = (p.parent(), serde_json::to_string_pretty(s)) {
        let _ = std::fs::create_dir_all(dir);
        let _ = crate::services::screenshot::edit::write_atomic(&p, text.as_bytes());
    }
}
