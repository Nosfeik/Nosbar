use super::super::tests::{AUR, REPOS};
use super::*;

fn sh(line: &str, within: u64) -> Result<Said, String> {
    said(util::command("sh").args(["-c", line]), Duration::from_millis(within))
}
fn answer(code: i32, out: &str, err: &str, none: i32) -> Result<usize, String> {
    Said { code: Some(code), out: out.into(), err: err.into() }.list(Origin::Repo, none).map(|l| l.len())
}

#[test]
fn nothing_new_is_not_an_error() {
    // checkupdates: 2 is nothing, 1 is an error. yay and `pacman -Qu`: 0 or 1.
    assert_eq!(answer(0, REPOS, "", 2), Ok(7));
    assert_eq!(answer(0, AUR, " -> something it says\n", 1), Ok(3));
    assert_eq!((answer(2, "", "", 2), answer(1, "", "", 1), answer(0, "", "", 1)), (Ok(0), Ok(0), Ok(0)));
    assert_eq!(answer(1, "", "==> ERROR: Cannot fetch updates\n", 2), Err("Cannot fetch updates".into()));
    assert_eq!(answer(1, "", "", 2), Err("exit 1".into()));
    // What yay says without a network, with its colors.
    let lost = "\u{1b}[1m\u{1b}[31m -> \u{1b}[0m\u{1b}[0mrequest failed: Get \"https://aur.archlinux.org/rpc?v=5\": dial tcp: lookup aur.archlinux.org: Temporary failure in name resolution\n";
    assert_eq!(answer(1, "", lost, 1), Err("Temporary failure in name resolution".into()));
}

#[test]
fn a_program_that_does_not_end_is_ended() {
    let s = sh("echo a; echo b >&2; exit 3", 5000).unwrap();
    assert_eq!((s.code, s.out.as_str(), s.err.as_str()), (Some(3), "a\n", "b\n"));
    assert!(said(&mut util::command("/nada/checkupdates"), Duration::from_secs(1)).is_err_and(|e| e.starts_with("checkupdates: ")));
    // With what it started, which has the same pipes.
    let start = Instant::now();
    assert!(sh("sleep 60 & sleep 60", 100).is_err_and(|e| e.starts_with("sh: ")));
    assert!(start.elapsed() < Duration::from_secs(20));
}

#[test]
fn the_packages_the_system_stands_on() {
    let arch = Arch { db: "/nada".into() };
    for (name, core) in [
        ("gnome-shell", Some(Core::Shell)),
        ("mutter", Some(Core::Shell)),
        ("linux", Some(Core::Kernel)),
        ("linux-zen-headers", Some(Core::Kernel)),
        ("linux-firmware", Some(Core::Kernel)),
        ("nvidia-open-dkms", Some(Core::Graphics)),
        ("lib32-nvidia-utils", Some(Core::Graphics)),
        ("mesa", Some(Core::Graphics)),
        ("lib32-mesa", Some(Core::Graphics)),
        ("systemd-libs", Some(Core::Base)),
        ("lib32-glibc", Some(Core::Base)),
        ("gnome-shell-extension-dash-to-dock", None),
        ("gnome-shell-extensions", None),
        ("linux-firmware-amdgpu", None),
        ("linux-api-headers", None),
        ("linuxqq", None),
        ("mesa-utils", None),
        ("git", None),
    ] {
        assert_eq!(arch.core(name), core, "{name}");
    }
    assert_eq!(arch.lock(), Some(PathBuf::from("/nada/db.lck")));
    assert_eq!(arch.settled(), arch.lock());
    assert_eq!(arch.installed(), None);
}

#[test]
fn updating_is_the_command_of_the_manager_and_nothing_else() {
    let words = Arch { db: "/nada".into() }.upgrade();
    assert_eq!(words.last().map(String::as_str), Some("-Syu"));
    assert!(words.len() <= 3 && !words.iter().any(|w| w.contains("noconfirm")), "{words:?}");
}
