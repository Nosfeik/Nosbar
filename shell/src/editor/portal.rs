//! The desktop's file dialogs, through `org.freedesktop.portal.FileChooser`
//! (the same ones every app shows, drawn by GNOME itself).

use std::collections::HashMap;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use zbus::blocking::{Connection, MessageIterator};
use zbus::zvariant::{OwnedValue, Value};
use zbus::{MatchRule, MessageType};

const DEST: &str = "org.freedesktop.portal.Desktop";
const PATH: &str = "/org/freedesktop/portal/desktop";
/// Pictures the editor opens.
pub const TYPES: [&str; 3] = ["image/png", "image/jpeg", "image/webp"];

pub enum Ask {
    /// A picture, starting in this folder.
    Open(PathBuf, &'static str),
    /// A file of these types, starting in this folder.
    File(PathBuf, &'static str, &'static [&'static str]),
    /// Where to save, starting with this path.
    Save(PathBuf),
    /// A folder, starting in this one.
    Folder(PathBuf),
}

fn folder(p: &Path) -> Value<'static> {
    let mut b = p.as_os_str().as_bytes().to_vec();
    b.push(0);
    Value::from(b)
}

/// Show the dialog over the window `parent` (`ui::window_handle`) and wait
/// for the answer; None when it was closed.
pub fn ask(what: Ask, title: &str, parent: &str) -> Result<Option<PathBuf>, String> {
    chosen(what, title, parent).map_err(|e| e.to_string())
}

fn chosen(what: Ask, title: &str, parent: &str) -> zbus::Result<Option<PathBuf>> {
    static N: AtomicU32 = AtomicU32::new(0);
    let conn = Connection::session()?;
    let me = conn.unique_name().map(|n| n.trim_start_matches(':').replace('.', "_")).unwrap_or_default();
    let token = format!("nosbar_{}_{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed));
    // Listen before asking: the answer comes as a signal of its own object.
    let rule = MatchRule::builder()
        .msg_type(MessageType::Signal)
        .interface("org.freedesktop.portal.Request")?
        .member("Response")?
        .path(format!("{PATH}/request/{me}/{token}"))?
        .build();
    let mut answers = MessageIterator::for_match_rule(rule, &conn, Some(4))?;
    let mut opts: HashMap<&str, Value> = HashMap::new();
    opts.insert("handle_token", Value::from(token));
    opts.insert("modal", Value::from(true));
    let method = match what {
        Ask::Open(..) | Ask::File(..) => {
            let (dir, kind, types) = match what {
                Ask::File(dir, kind, types) => (dir, kind, types),
                Ask::Open(dir, kind) => (dir, kind, &TYPES[..]),
                Ask::Save(path) | Ask::Folder(path) => (path, "", &[][..]),
            };
            let types: Vec<(u32, &str)> = types.iter().map(|t| (1, *t)).collect();
            opts.insert("filters", Value::from(vec![(kind, types)]));
            opts.insert("current_folder", folder(&dir));
            "OpenFile"
        }
        Ask::Folder(dir) => {
            opts.insert("directory", Value::from(true));
            opts.insert("current_folder", folder(&dir));
            "OpenFile"
        }
        Ask::Save(path) => {
            opts.insert("current_name", Value::from(path.file_name().unwrap_or_default().to_string_lossy().into_owned()));
            opts.insert("current_folder", folder(path.parent().unwrap_or(Path::new("/"))));
            "SaveFile"
        }
    };
    conn.call_method(Some(DEST), PATH, Some("org.freedesktop.portal.FileChooser"), method, &(parent, title, opts))?;
    let Some(msg) = answers.next().transpose()? else { return Ok(None) };
    let (code, mut found): (u32, HashMap<String, OwnedValue>) = msg.body().deserialize()?;
    if code != 0 {
        return Ok(None);
    }
    let uris: Vec<String> = found.remove("uris").and_then(|v| v.try_into().ok()).unwrap_or_default();
    Ok(uris.first().and_then(|u| path_of(u)))
}

/// The local path of a `file://` URI.
pub fn path_of(uri: &str) -> Option<PathBuf> {
    let rest = uri.trim().strip_prefix("file://")?;
    // A host goes first: only this one.
    let path = rest.strip_prefix("localhost").unwrap_or(rest).as_bytes();
    if path.first() != Some(&b'/') {
        return None;
    }
    let mut out = Vec::with_capacity(path.len());
    let mut i = 0;
    while i < path.len() {
        let hex = (path[i] == b'%').then(|| path.get(i + 1..i + 3)).flatten();
        match hex.and_then(|h| std::str::from_utf8(h).ok()).and_then(|h| u8::from_str_radix(h, 16).ok()) {
            Some(b) => {
                out.push(b);
                i += 3;
            }
            None => {
                out.push(path[i]);
                i += 1;
            }
        }
    }
    Some(PathBuf::from(std::ffi::OsString::from_vec(out)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uris_become_paths() {
        assert_eq!(path_of("file:///tmp/a%20b/%C3%B1.png\r"), Some("/tmp/a b/ñ.png".into()));
        assert_eq!(path_of("file://localhost/x.png"), Some("/x.png".into()));
        assert_eq!(path_of("file:///50%"), Some("/50%".into()));
        assert_eq!(path_of("https://a.b/c.png"), None);
        assert_eq!(path_of("file://other/x.png"), None);
    }
}
