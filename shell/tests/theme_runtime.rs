//! Isolated integration-test process: no X server, services or real user cache.
use nosbar::{
    theme::{self, Theme},
    ui::{App, Effect},
    views::{Msg, ShellApp},
};

/// A change of theme is shown: painted again, and since the fade of the whole
/// desktop, as one `Recolor`.
fn shown(fx: &[Effect]) -> bool {
    !fx.is_empty() && fx.iter().all(|e| matches!(e, Effect::Repaint | Effect::Recolor)) && fx.iter().any(|e| matches!(e, Effect::Recolor))
}

#[test]
fn commands_toggle_persist_restore_and_repaint() {
    let cache = std::env::temp_dir().join(format!("nosbar-theme-test-{}", std::process::id()));
    std::fs::create_dir_all(&cache).unwrap();
    std::env::set_var("XDG_CACHE_HOME", &cache);
    // The theme is also a setting: keep the real settings.toml out of this.
    std::env::set_var("XDG_CONFIG_HOME", cache.join("config"));
    // With no on-theme hook the bar writes GSettings color-scheme, which is
    // the user's real dconf whatever XDG dirs say, and the user's running bar
    // follows it: every `cargo test` used to leave the real bar in light.
    // Test mode only logs it; a `gsettings` first in PATH would catch any
    // call that still gets out, and no session bus is reachable anyway.
    let run = cache.join("run");
    let bin = cache.join("bin");
    std::fs::create_dir_all(&run).unwrap();
    std::fs::create_dir_all(&bin).unwrap();
    let called = cache.join("gsettings-called");
    let fake = bin.join("gsettings");
    std::fs::write(&fake, format!("#!/bin/sh\necho \"$*\" >> '{}'\n", called.display())).unwrap();
    std::fs::set_permissions(&fake, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    let path = std::env::var_os("PATH").unwrap_or_default();
    let mut dirs = vec![bin.clone()];
    dirs.extend(std::env::split_paths(&path));
    std::env::set_var("PATH", std::env::join_paths(dirs).unwrap());
    std::env::set_var("NOSBAR_HEADLESS_TEST", "1");
    std::env::set_var("XDG_RUNTIME_DIR", &run);
    std::env::set_var("DBUS_SESSION_BUS_ADDRESS", format!("unix:path={}", run.join("no-bus").display()));
    std::env::set_var("GSETTINGS_BACKEND", "memory");
    let saved = cache.join("bar-daemon/theme");
    theme::restore();
    assert_eq!(theme::current(), Theme::Dark);
    let mut app = ShellApp::new();
    for (command, expected) in [
        ("light", Theme::Light),
        ("dark", Theme::Dark),
        ("toggle", Theme::Light),
    ] {
        let (result, effects) = app.on_command(&["theme".into(), command.into()]);
        result.unwrap();
        assert!(shown(&effects));
        assert_eq!(theme::current(), expected);
        assert_eq!(
            std::fs::read_to_string(&saved).unwrap().trim(),
            expected.as_str()
        );
        theme::set(expected.toggled());
        theme::restore();
        assert_eq!(theme::current(), expected);
    }
    let fx = app.update(Msg::ThemeToggle);
    assert!(shown(&fx));
    assert_eq!(theme::current(), Theme::Dark);
    for args in [
        vec!["theme"],
        vec!["theme", "sepia"],
        vec!["theme", "light", "extra"],
    ] {
        let args: Vec<String> = args.iter().map(|s| (*s).into()).collect();
        let (result, effects) = app.on_command(&args);
        assert!(result.unwrap_err().contains("usage: theme"));
        assert!(effects.is_empty());
        assert_eq!(theme::current(), Theme::Dark);
    }
    std::fs::write(&saved, "corrupt\n").unwrap();
    theme::restore();
    assert_eq!(theme::current(), Theme::Dark);
    // The theme is a setting: a cache that can't be written is only logged,
    // the change still applies.
    let bad_cache = cache.join("file");
    std::fs::write(&bad_cache, "not a directory").unwrap();
    std::env::set_var("XDG_CACHE_HOME", bad_cache);
    let (result, effects) = app.on_command(&["theme".into(), "light".into()]);
    result.unwrap();
    assert!(shown(&effects));
    assert_eq!(theme::current(), Theme::Light);
    // Every change asked for color-scheme (no hook here) and none reached
    // gsettings.
    let effects = std::fs::read_to_string(run.join("nosbar-test-effects.log")).unwrap_or_default();
    let schemes: Vec<&str> = effects.lines().filter_map(|l| l.split_once("gsettings set color-scheme ").map(|(_, v)| v)).collect();
    assert_eq!(
        schemes,
        ["prefer-light", "prefer-dark", "prefer-light", "prefer-dark", "prefer-light"],
        "{effects}"
    );
    std::thread::sleep(std::time::Duration::from_millis(300));
    assert!(!called.exists(), "gsettings ran: {:?}", std::fs::read_to_string(&called));
    std::fs::remove_dir_all(cache).unwrap();
}
