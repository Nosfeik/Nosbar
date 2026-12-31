//! The room a take has left. When it ends its video is copied once, cut
//! where it was stopped, so it has to stop while a whole copy still fits.

use std::os::unix::ffi::OsStrExt;
use std::path::Path;

/// Always left: for the rest of the machine, and for what the recorder still
/// had to write.
pub const SPARE: u64 = 400 << 20;
/// It is said with less than this left, in seconds.
pub const SOON: u64 = 180;
/// The least a second is counted as: a still screen may move at any time.
const SECOND: u64 = 500 << 10;

/// Bytes a user can still write where `dir` is.
pub fn free(dir: &Path) -> Option<u64> {
    let path = std::ffi::CString::new(dir.as_os_str().as_bytes()).ok()?;
    // SAFETY: statvfs fills a local struct, from a valid C string.
    unsafe {
        let mut st: libc::statvfs = std::mem::zeroed();
        (libc::statvfs(path.as_ptr(), &mut st) == 0).then(|| st.f_bavail as u64 * st.f_frsize as u64)
    }
}

/// Seconds it can still record: `used` bytes were `secs` of it, and each one
/// is written twice.
pub fn left(free: u64, used: u64, secs: u64) -> u64 {
    let second = (used / secs.max(5)).max(SECOND);
    free.saturating_sub(SPARE + used) / (2 * second)
}

/// The size of these files, the ones there are.
pub fn size(files: &[&Path]) -> u64 {
    files.iter().filter_map(|f| std::fs::metadata(f).ok()).map(|m| m.len()).sum()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_whole_copy_has_to_fit() {
        const MB: u64 = 1 << 20;
        // 10 minutes at 2 MB/s.
        let used = 1200 * MB;
        assert_eq!(left(SPARE + used, used, 600), 0);
        assert_eq!(left(SPARE + used + 400 * MB, used, 600), 100);
        assert!(left(100_000 * MB, used, 600) > SOON);
        // At the start nothing is known of it yet.
        assert_eq!(left(SPARE - 1, 0, 0), 0);
        assert!(left(SPARE + 1000 * MB, 0, 0) > SOON);
    }

    #[test]
    fn what_there_is() {
        assert!(free(&std::env::temp_dir()).is_some_and(|b| b > 0));
        assert_eq!(free(Path::new("/nowhere/at/all")), None);
        assert_eq!(size(&[Path::new("/nowhere/at/all")]), 0);
    }
}
