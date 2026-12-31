use super::*;

/// Some lines as `checkupdates` prints them.
pub const REPOS: &str = "archive-tools 12.0.4-2 -> 12.0.4-3\n\
    editor 1:23.4-1 -> 1:23.5-1\n\
    fetcher 4.31.2-1 -> 4.57.0-1\n\
    glibc 1.44-1 -> 1.44-2\n\
    gnome-shell 1:40.1-1 -> 1:40.2-1\n\
    haskell-example 1.4.2.1-4 -> 1.4.2.1-9\n\
    linux 1.3.9.arch1-1 -> 1.3.10.arch1-1\n";
/// And `yay -Qua`.
pub const AUR: &str = "chat-desktop 18.7702.1-1 -> 19.2046.1-1 [17m]\n\
    gnome-shell-extension-example-panel-git 41.r12.g0123abcd-1 -> latest-commit [32d1h]\n\
    web-browser-bin 2.14.1b-1 -> 2.15b-1 [1d]\n";

pub fn list(text: &str, from: Origin) -> Vec<Update> {
    text.lines().filter_map(|l| parse_line(l, from)).collect()
}
fn core(name: &str) -> Option<Core> {
    match name {
        "gnome-shell" => Some(Core::Shell),
        "linux" => Some(Core::Kernel),
        "glibc" => Some(Core::Base),
        _ => None,
    }
}
fn update(name: &str, from: Origin) -> Update {
    Update { name: name.into(), old: "1-1".into(), new: "2-1".into(), from }
}

#[test]
fn the_lines_of_pacman_and_of_the_helpers() {
    let repos = list(REPOS, Origin::Repo);
    assert_eq!(repos.len(), 7);
    assert_eq!(repos[1], Update { name: "editor".into(), old: "1:23.4-1".into(), new: "1:23.5-1".into(), from: Origin::Repo });
    let aur = list(AUR, Origin::Aur);
    assert_eq!(aur.iter().map(|u| u.new.as_str()).collect::<Vec<_>>(), ["19.2046.1-1", "latest-commit", "2.15b-1"]);
    let one = |l: &str| parse_line(l, Origin::Aur);
    assert_eq!(one("\u{1b}[1mfoo\u{1b}[0m \u{1b}[1;32m1-1\u{1b}[0m -> \u{1b}[1;32m1-2\u{1b}[0m").unwrap().new, "1-2");
    for not in ["", "foo 1-1", "foo 1-1 -> 1-2 [ignored]", " -> request failed: x", "==> ERROR: Cannot fetch updates", ":: a b c d"] {
        assert_eq!(one(not), None, "{not}");
    }
}

#[test]
fn what_changes_of_a_version() {
    let part = |old: &str, new: &str| {
        let (at, rebuild) = changed(old, new);
        (new[at].to_owned(), rebuild)
    };
    for (old, new, says, rebuild) in [
        ("4.31.2-1", "4.57.0-1", "57.0", false),
        ("12.0.4-2", "12.0.4-3", "3", true),
        ("1:23.4-1", "1:23.5-1", "5", false),
        ("23.4-1", "1:23.4-1", "1:23.4", false),
        // Whole numbers: 1.3.9 to 1.3.10, and 1.19 to 1.20.
        ("1.3.9.arch1-1", "1.3.10.arch1-1", "10.arch1", false),
        ("1.19.0-3", "1.20.0-1", "20.0", false),
        ("2.14.1b-1", "2.15b-1", "15b", false),
        ("1.2-1", "1.2.1-1", ".1", false),
        ("41.r12.g0123abcd-1", "latest-commit", "latest-commit", false),
        ("1", "2", "2", false),
        ("1.2.1-1", "1.2-1", "2", false),
    ] {
        assert_eq!(part(old, new), (says.to_owned(), rebuild), "{old} -> {new}");
    }
    // Whatever comes, inside the text.
    let mut r = crate::garbage::Rng::new(7);
    for _ in 0..500 {
        let (a, b) = (crate::garbage::text(&mut r), crate::garbage::text(&mut r));
        part(&a, &b);
        part(&a, &format!("{a}{b}"));
        parse_line(&format!("{a} {b} -> {a}"), Origin::Repo);
    }
}

#[test]
fn the_system_goes_first_and_what_was_only_built_again_last() {
    let mut found = Found::default();
    found.take(vec![(Origin::Repo, Ok(list(REPOS, Origin::Repo))), (Origin::Aur, Ok(list(AUR, Origin::Aur)))], 100);
    let t = found.topic(false, core);
    let names: Vec<_> = t["list"].as_array().unwrap().iter().map(|u| u["name"].as_str().unwrap()).collect();
    assert_eq!(
        names,
        [
            "gnome-shell", "linux", "glibc", "editor", "fetcher", "archive-tools", "haskell-example", "chat-desktop",
            "gnome-shell-extension-example-panel-git", "web-browser-bin"
        ]
    );
    assert_eq!((&t["count"], &t["checking"]), (&json!(10), &json!(false)));
    assert_eq!(t["list"][1], json!({"name": "linux", "old": "1.3.9.arch1-1", "new": "1.3.10.arch1-1", "from": "repo", "core": "kernel", "at": 4, "end": 12, "rebuild": false}));
    assert_eq!(t["list"][3]["core"], Value::Null);
}

#[test]
fn an_origin_that_fails_keeps_what_it_had() {
    let mut found = Found::default();
    found.take(vec![(Origin::Repo, Ok(vec![update("a", Origin::Repo)])), (Origin::Aur, Ok(vec![update("b", Origin::Aur)]))], 100);
    // `a` is up to date and the AUR does not answer.
    found.take(vec![(Origin::Repo, Ok(vec![update("c", Origin::Repo)])), (Origin::Aur, Err("down".into()))], 200);
    let names = |f: &Found| f.list.iter().map(|u| u.name.clone()).collect::<Vec<_>>();
    assert_eq!((names(&found), found.at), (vec!["b".into(), "c".into()], 100));
    assert_eq!(found.topic(false, core)["failed"], json!([{"from": "aur", "why": "down"}]));
    found.take(vec![(Origin::Repo, Ok(vec![])), (Origin::Aur, Ok(vec![update("b", Origin::Aur)]))], 300);
    assert_eq!((names(&found), found.at, found.failed.len()), (vec!["b".into()], 300, 0));
    // The helper is gone.
    found.take(vec![(Origin::Repo, Ok(vec![]))], 400);
    assert!(found.list.is_empty());
}

#[test]
fn what_was_updated_leaves_the_list() {
    let mut found = Found { list: list(REPOS, Origin::Repo), ..Found::default() };
    let mut installed: HashSet<String> = found.list.iter().map(|u| format!("{}-{}", u.name, u.old)).collect();
    assert!(!found.prune(&installed));
    installed.remove("fetcher-4.31.2-1");
    installed.insert("fetcher-4.57.0-1".into());
    assert!(found.prune(&installed));
    assert!(found.list.len() == 6 && found.list.iter().all(|u| u.name != "fetcher"));
}

#[test]
fn when_it_looks_again() {
    const H: i64 = 3600;
    let new = Plan { every: Some(3 * H), from: 1060, ..Plan::default() };
    assert_eq!(new.due(), Some(1060));
    // Known from before: when that one is old, and never right at the start.
    assert_eq!(Plan { good: Some(1000 - H), ..new.clone() }.due(), Some(1000 + 2 * H));
    assert_eq!(Plan { good: Some(1000 - 9 * H), ..new.clone() }.due(), Some(1060));
    // Off: only when asked, and the popup asks for what is old.
    let mut off = Plan { every: None, good: Some(1000), ..new.clone() };
    assert_eq!(off.due(), None);
    off.opened(1000 + FRESH - 1);
    assert_eq!(off.due(), None);
    off.opened(1000 + FRESH);
    assert_eq!(off.due(), Some(1000 + FRESH));

    // Nor because somebody updated in a terminal, unless it was from here.
    let mut off = Plan { every: None, good: Some(1000), ..new.clone() };
    off.rested(2000, true, false);
    assert_eq!(off.due(), None);
    off.rested(2000, true, true);
    assert_eq!(off.due(), Some(2000 + SETTLE));
    let mut on = Plan { good: Some(1000), ..new.clone() };
    on.rested(2000, false, false);
    assert_eq!(on.due(), Some(1000 + 3 * H));
    on.rested(2000, true, false);
    assert_eq!(on.due(), Some(2000 + SETTLE));

    let mut p = new;
    p.done(2000, true);
    assert_eq!(p.due(), Some(2000 + 3 * H));
    // It fails: soon, then less and less often, never less than usual.
    p.done(3000, false);
    assert_eq!(p.due(), Some(3120));
    p.opened(3010);
    assert_eq!(p.soon, None);
    p.opened(3000 + FRESH_FAILED);
    assert_eq!(p.due(), Some(3000 + FRESH_FAILED));
    p.soon = None;
    for _ in 0..40 {
        p.done(4000, false);
    }
    assert_eq!(p.due(), Some(4000 + H));
    p.every = Some(H / 2);
    assert_eq!(p.due(), Some(4000 + H / 2));
    // Packages just changed: once they rest, late as it was.
    p.wait(9000);
    assert_eq!(p.due(), Some(9000));
    assert_eq!((retry(0), retry(1), retry(3), retry(99)), (120, 120, 480, H));
}

#[test]
fn a_forgotten_lock_is_not_somebody_updating() {
    let lock = std::env::temp_dir().join(format!("nosbar-updates-lock-{}", std::process::id()));
    let now = SystemTime::now();
    assert!(!busy(&lock, now));
    std::fs::write(&lock, "").unwrap();
    assert!(busy(&lock, now) && !busy(&lock, now + STALE_LOCK + Duration::from_secs(5)));
    std::fs::remove_file(lock).unwrap();
}

#[test]
fn the_line_of_the_terminal_only_updates() {
    let words = |w: &[&str]| w.iter().map(|w| (*w).to_owned()).collect::<Vec<_>>();
    assert_eq!(line(&words(&["/usr/bin/yay", "-Syu"])), "/usr/bin/yay -Syu");
    assert_eq!(line(&words(&["/a b/it's", "-Syu"])), r"'/a b/it'\''s' -Syu");
}
