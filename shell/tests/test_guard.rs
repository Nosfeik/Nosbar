//! The test guard end to end (services/guard.rs): the real binary started
//! through a guarded program's link logs writes without running them and
//! execs reads; in test mode it puts the links first in PATH.

use std::os::unix::fs::{symlink, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::Command;

const BIN: &str = env!("CARGO_BIN_EXE_nosbar");

struct Dir(PathBuf);

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn setup(name: &str) -> (Dir, PathBuf, PathBuf, PathBuf) {
    let base = std::env::temp_dir().join(format!("nosbar-guard-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let (rt, fake, links) = (base.join("rt"), base.join("fake"), base.join("links"));
    for d in [&rt, &fake, &links] {
        std::fs::create_dir_all(d).unwrap();
    }
    std::fs::set_permissions(&rt, std::fs::Permissions::from_mode(0o700)).unwrap();
    // Stand-ins for the real programs: they only note that they ran.
    for p in ["systemctl", "brightnessctl"] {
        let f = fake.join(p);
        std::fs::write(&f, format!("#!/bin/sh\necho \"{p} $*\" >> '{}'\n", base.join("ran").display())).unwrap();
        std::fs::set_permissions(&f, std::fs::Permissions::from_mode(0o755)).unwrap();
        symlink(BIN, links.join(p)).unwrap();
    }
    (Dir(base), rt, fake, links)
}

fn run(program: &Path, args: &[&str], rt: &Path, path: &str) -> bool {
    Command::new(program)
        .args(args)
        .env_clear()
        .env("PATH", path)
        .env("HOME", rt)
        .env("XDG_RUNTIME_DIR", rt)
        .env("NOSBAR_HEADLESS_TEST", "1")
        .status()
        .unwrap()
        .success()
}

fn read(p: &Path) -> String {
    std::fs::read_to_string(p).unwrap_or_default()
}

#[test]
fn writes_are_logged_and_reads_run_the_real_program() {
    let (dir, rt, fake, links) = setup("tramp");
    let path = format!("{}:{}:/usr/bin:/bin", links.display(), fake.display());
    let log = rt.join("nosbar-test-effects.log");
    let ran = dir.0.join("ran");

    assert!(run(&links.join("systemctl"), &["suspend"], &rt, &path));
    assert!(run(&links.join("brightnessctl"), &["-d", "x", "-q", "set", "5%+"], &rt, &path));
    assert_eq!(read(&ran), "", "nothing real ran");
    let text = read(&log);
    assert!(text.contains("exec systemctl suspend [power or services]"), "{text}");
    assert!(text.contains("exec brightnessctl -d x -q set 5%+ [brightness]"), "{text}");

    assert!(run(&links.join("systemctl"), &["--user", "is-active", "foo"], &rt, &path));
    assert!(run(&links.join("brightnessctl"), &["-d", "x", "-m"], &rt, &path));
    assert_eq!(read(&ran), "systemctl --user is-active foo\nbrightnessctl -d x -m\n");
    assert_eq!(read(&log).lines().count(), 2, "reads aren't logged");

    // Through PATH from a shell line, like the power menu runs it.
    assert!(run(Path::new("/bin/sh"), &["-c", "systemctl poweroff"], &rt, &path));
    assert!(read(&log).contains("exec systemctl poweroff"));
    assert_eq!(read(&ran).lines().count(), 2);
}

#[test]
fn outside_test_mode_the_link_is_plain_nosbar() {
    let (_dir, rt, fake, links) = setup("plain");
    let path = format!("{}:{}:/usr/bin:/bin", links.display(), fake.display());
    let out = Command::new(links.join("systemctl"))
        .arg("--help")
        .env_clear()
        .env("PATH", &path)
        .env("XDG_RUNTIME_DIR", &rt)
        .output()
        .unwrap();
    assert!(String::from_utf8_lossy(&out.stdout).contains("usage: nosbar"));
    assert!(!rt.join("nosbar-test-effects.log").exists());
}

#[test]
fn test_mode_puts_the_links_first_in_path() {
    let (_dir, rt, fake, _links) = setup("install");
    let path = format!("{}:/usr/bin:/bin", fake.display());
    let out = Command::new(BIN)
        .arg("--help")
        .env_clear()
        .env("PATH", &path)
        .env("XDG_RUNTIME_DIR", &rt)
        .env("NOSBAR_HEADLESS_TEST", "1")
        .output()
        .unwrap();
    assert!(out.status.success());
    let shims: Vec<PathBuf> = std::fs::read_dir(rt.join("nosbar-test-guard"))
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .collect();
    assert_eq!(shims.len(), 1);
    let names: Vec<String> = std::fs::read_dir(&shims[0])
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    // Only programs that exist get a link: the two stand-ins are found.
    assert!(names.contains(&"systemctl".to_string()) && names.contains(&"brightnessctl".to_string()), "{names:?}");
    assert!(!names.contains(&"supergfxctl".to_string()) || Path::new("/usr/bin/supergfxctl").exists());
    for n in &names {
        assert_eq!(std::fs::read_link(shims[0].join(n)).unwrap(), Path::new(BIN).canonicalize().unwrap_or(BIN.into()));
    }
}
