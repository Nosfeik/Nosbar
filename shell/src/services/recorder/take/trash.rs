//! A take that was thrown away goes to the desktop's trash, as it was when
//! it stopped, and can come back from there as a project.

use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};
use std::process::Stdio;

use crate::services::util;

pub fn put(dir: &Path) -> Result<(), String> {
    let out = util::command("gio").arg("trash").arg(dir).stdin(Stdio::null()).output().map_err(|e| format!("gio: {e}"))?;
    if out.status.success() { Ok(()) } else { Err(String::from_utf8_lossy(&out.stderr).trim().to_owned()) }
}

/// The trashes there can be for `dir`: the one of the home, and those of the
/// disk it is in, whose paths start from that disk.
fn trashes(dir: &Path, home: PathBuf, uid: u32) -> Vec<(PathBuf, PathBuf)> {
    let of = |top: &Path| [(top.join(format!(".Trash-{uid}")), top.to_owned()), (top.join(format!(".Trash/{uid}")), top.to_owned())];
    std::iter::once((home, PathBuf::from("/"))).chain(dir.ancestors().skip(1).flat_map(of)).collect()
}

/// `Path=` of a `.trashinfo`.
fn was_in(info: &str) -> Option<PathBuf> {
    let text = info.lines().find_map(|l| l.strip_prefix("Path="))?.as_bytes();
    let hex = |b: &[u8]| std::str::from_utf8(b).ok().and_then(|h| u8::from_str_radix(h, 16).ok());
    let (mut out, mut i) = (Vec::new(), 0);
    while i < text.len() {
        match text.get(i + 1..i + 3).filter(|_| text[i] == b'%').and_then(hex) {
            Some(b) => (out.push(b), i += 3).1,
            None => (out.push(text[i]), i += 1).1,
        }
    }
    Some(PathBuf::from(std::ffi::OsString::from_vec(out)))
}

/// Where it is now, and the note about it: the last one that was in `dir`.
fn find(dir: &Path, trashes: &[(PathBuf, PathBuf)]) -> Option<(PathBuf, PathBuf)> {
    let mut found: Vec<(std::time::SystemTime, PathBuf, PathBuf)> = Vec::new();
    for (trash, top) in trashes {
        for note in std::fs::read_dir(trash.join("info")).into_iter().flatten().flatten().map(|e| e.path()) {
            let Some(name) = note.file_name().and_then(|n| n.as_bytes().strip_suffix(b".trashinfo")) else { continue };
            let there = trash.join("files").join(std::ffi::OsStr::from_bytes(name));
            let ours = std::fs::read_to_string(&note).ok().and_then(|t| was_in(&t)).is_some_and(|p| top.join(p) == dir);
            if let (true, true, Ok(when)) = (ours, there.is_dir(), std::fs::metadata(&note).and_then(|m| m.modified())) {
                found.push((when, there, note));
            }
        }
    }
    found.into_iter().max_by_key(|f| f.0).map(|(_, there, note)| (there, note))
}

/// Back where it was.
pub fn take_back(dir: &Path) -> Result<(), String> {
    if dir.exists() {
        return Err(format!("{}: it is there", dir.display()));
    }
    let data = std::env::var_os("XDG_DATA_HOME").map(PathBuf::from).filter(|p| p.is_absolute()).unwrap_or_else(|| util::home().join(".local/share"));
    // SAFETY: getuid never fails.
    let uid = unsafe { libc::getuid() };
    let (there, note) = find(dir, &trashes(dir, data.join("Trash"), uid)).ok_or_else(|| format!("{}: not in the trash", dir.display()))?;
    std::fs::rename(&there, dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let _ = std::fs::remove_file(note);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_last_one_thrown_from_there() {
        assert_eq!(was_in("[Trash Info]\nPath=/v/a%20b%C3%B1.nosrec\nDeletionDate=x\n"), Some("/v/a bñ.nosrec".into()));
        assert_eq!((was_in("Path=100%"), was_in("[Trash Info]\n")), (Some("100%".into()), None));
        let root = std::env::temp_dir().join(format!("nosbar-trash-{}", std::process::id()));
        let (home, disk) = (root.join("home"), root.join("disk"));
        let put = |trash: &Path, name: &str, path: &str| {
            std::fs::create_dir_all(trash.join("files").join(name)).unwrap();
            std::fs::create_dir_all(trash.join("info")).unwrap();
            std::fs::write(trash.join("info").join(format!("{name}.trashinfo")), format!("[Trash Info]\nPath={path}\n")).unwrap();
        };
        let dir = disk.join("v/R.nosrec");
        let all = trashes(&dir, home.clone(), 7);
        assert_eq!(find(&dir, &all), None);
        put(&home, "other.nosrec", "/else/R.nosrec");
        put(&home, "R.nosrec", &dir.to_string_lossy());
        assert_eq!(find(&dir, &all).unwrap().0, home.join("files/R.nosrec"));
        std::thread::sleep(std::time::Duration::from_millis(20));
        // The trash of a disk says it from the disk.
        put(&disk.join(".Trash-7"), "R.2.nosrec", "v/R.nosrec");
        assert_eq!(find(&dir, &all).unwrap().0, disk.join(".Trash-7/files/R.2.nosrec"));
        std::fs::remove_dir_all(&root).unwrap();
    }
}
