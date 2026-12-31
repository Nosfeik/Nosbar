//! The text in a picture, read by Tesseract when it is installed.

use std::sync::OnceLock;

use tiny_skia::Pixmap;

use crate::services::screenshot::reader;

pub fn available() -> bool {
    static FOUND: OnceLock<bool> = OnceLock::new();
    *FOUND.get_or_init(|| reader::installed(reader::OCR))
}

pub fn read(pm: &Pixmap) -> Result<String, String> {
    reader::read_text(&super::export::on_white(pm))
}
