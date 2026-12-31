//! Browsers and most calls open the camera itself, and PipeWire hears nothing
//! of it. The kernel says when somebody opens or closes `/dev/video*`
//! (inotify, which opens nothing), and `/proc` who has it then.

use std::ffi::CString;
use std::fs::File;
use std::io::Read;
use std::os::fd::{AsRawFd, FromRawFd};
use std::path::{Path, PathBuf};
use std::thread;
use std::time::Duration;

/// They hold it for others, who are seen in the graph, or only look at what
/// it can do.
const SERVERS: [&str; 3] = ["pipewire", "wireplumber", "udevd"];

/// It lasts at least this: who asks for the list of cameras opens them all.
const LOOK: Duration = Duration::from_millis(400);

pub fn watch() {
    // SAFETY: a new descriptor or -1.
    let fd = unsafe { libc::inotify_init1(libc::IN_CLOEXEC) };
    if fd < 0 {
        return;
    }
    // SAFETY: just made, and only ours.
    let mut heard = unsafe { File::from_raw_fd(fd) };
    let add = |path: &Path, mask: u32| {
        let Ok(path) = CString::new(path.as_os_str().as_encoded_bytes()) else { return };
        // SAFETY: a valid descriptor and string.
        unsafe { libc::inotify_add_watch(fd, path.as_ptr(), mask) };
    };
    // One that is plugged in later.
    add(Path::new("/dev"), libc::IN_CREATE | libc::IN_ONLYDIR);
    let mut said = Vec::new();
    let mut buf = [0u8; 4096];
    loop {
        let mut cameras = cameras(Path::new("/dev"));
        cameras.retain(|c| is_video(c));
        for c in &cameras {
            add(c, libc::IN_OPEN | libc::IN_CLOSE_WRITE | libc::IN_CLOSE_NOWRITE);
        }
        let now = holders(&cameras);
        if now != said {
            super::tell(super::News::Cameras(now.clone()));
            said = now;
        }
        if heard.read(&mut buf).is_err() {
            return;
        }
        thread::sleep(LOOK);
        // What came meanwhile is the same news.
        while waiting(heard.as_raw_fd()) {
            if heard.read(&mut buf).is_err() {
                return;
            }
        }
    }
}

/// A device of the kernel's video, and not something else put in its place
/// (a sandbox covers them with `/dev/null`, that everybody opens).
fn is_video(path: &Path) -> bool {
    use std::os::unix::fs::{FileTypeExt, MetadataExt};
    const VIDEO4LINUX: u32 = 81;
    std::fs::metadata(path).is_ok_and(|m| m.file_type().is_char_device() && libc::major(m.rdev()) == VIDEO4LINUX)
}

fn waiting(fd: i32) -> bool {
    let mut p = libc::pollfd { fd, events: libc::POLLIN, revents: 0 };
    // SAFETY: one valid pollfd.
    unsafe { libc::poll(&mut p, 1, 0) > 0 }
}

fn cameras(dev: &Path) -> Vec<PathBuf> {
    let its = |n: &str| n.strip_prefix("video").is_some_and(|r| !r.is_empty() && r.bytes().all(|b| b.is_ascii_digit()));
    let list = std::fs::read_dir(dev).into_iter().flatten().flatten();
    let mut all: Vec<PathBuf> = list.filter(|e| e.file_name().to_str().is_some_and(its)).map(|e| e.path()).collect();
    all.sort();
    all
}

/// Who has one of them open (of this user: of the others nothing is read).
fn holders(cameras: &[PathBuf]) -> Vec<u32> {
    if cameras.is_empty() {
        return Vec::new();
    }
    let has = |pid: u32| {
        let fds = std::fs::read_dir(format!("/proc/{pid}/fd")).into_iter().flatten().flatten();
        fds.filter_map(|f| std::fs::read_link(f.path()).ok()).any(|to| cameras.contains(&to))
    };
    let server = |pid: u32| std::fs::read_to_string(format!("/proc/{pid}/comm")).is_ok_and(|c| SERVERS.iter().any(|s| c.trim().ends_with(s)));
    let pids = std::fs::read_dir("/proc").into_iter().flatten().flatten().filter_map(|e| e.file_name().to_str()?.parse().ok());
    let mut all: Vec<u32> = pids.filter(|p| has(*p) && !server(*p)).collect();
    all.sort_unstable();
    all
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn who_has_it_open_is_seen_without_opening_it() {
        let dir = std::env::temp_dir().join(format!("nosbar-camaras-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for f in ["video0", "video12", "videodev", "video", "null"] {
            std::fs::write(dir.join(f), "").unwrap();
        }
        let all = cameras(&dir);
        assert_eq!(all, [dir.join("video0"), dir.join("video12")]);
        assert!(holders(&all).is_empty() && holders(&[]).is_empty());
        assert!(!is_video(&all[0]) && !is_video(Path::new("/dev/null")));
        let open = File::open(&all[1]).unwrap();
        assert_eq!(holders(&all), [std::process::id()]);
        drop(open);
        assert!(holders(&all).is_empty());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
