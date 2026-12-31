use super::*;

fn plain() -> Data {
    Data { own: vec![Own { id: "custom0".into(), name: "Browser".into(), keys: vec!["<Super>g".into()], command: "open \"it\" 'now'".into() }], ..Data::default() }
}

#[test]
fn only_our_events_are_commands() {
    assert_eq!(words("nosbar notch dash"), Some(vec!["notch".into(), "dash".into()]));
    // The marker of the rounding, somebody else's, and nothing to do.
    assert!(words("nosbar-rounding-0-4").is_none() && words("otro notch dash").is_none() && words("nosbar ").is_none());
}

#[test]
fn keys_are_written_as_hyprland_does() {
    for (accel, want) in [
        ("<Shift><Super>s", Some("SUPER + SHIFT + s")),
        ("<Primary><Alt>Page_Up", Some("CTRL + ALT + Page_Up")),
        ("<Super>Above_Tab", Some("SUPER + code:49")),
        ("Print", Some("Print")),
        ("<Super>", None),
        ("<Super>a\", x()", None),
        ("", None),
    ] {
        assert_eq!(combo(accel).as_deref(), want, "{accel}");
    }
    assert!(same("<Shift><Super>S", "<super><shift>s") && !same("<Super>s", "<Shift><Super>s") && !same("", ""));
}

/// Two binds on a key both run.
#[test]
fn no_two_shortcuts_share_a_key() {
    let mut seen = std::collections::HashMap::new();
    for r in rows() {
        assert!(r.first_keys().iter().all(|k| combo(k).is_some()), "{}", r.id);
        for key in r.first_keys() {
            let key = combo(&key).unwrap().to_lowercase();
            if let Some(other) = seen.insert(key.clone(), r.id.clone()) {
                panic!("{key}: {other} and {}", r.id);
            }
        }
    }
}

/// What GNOME's extension registers (its schema), but what Hyprland does by
/// itself or has no use for.
#[test]
fn every_shortcut_of_the_extension_is_here_with_its_keys() {
    let file = concat!(env!("CARGO_MANIFEST_DIR"), "/../gnome/nosbar@nosfeik/schemas/org.gnome.shell.extensions.nosbar.gschema.xml");
    let xml = std::fs::read_to_string(file).unwrap();
    let mut n = 0;
    for part in xml.split("<key name=\"").skip(1) {
        let (name, rest) = part.split_once('"').unwrap();
        if !rest.starts_with(" type=\"as\"") || ["tmux", "mosaico"].contains(&name) {
            continue;
        }
        let default = rest.split_once("<default>").unwrap().1.split_once("</default>").unwrap().0.replace("&lt;", "<").replace("&gt;", ">");
        let keys: Vec<String> = default.split('\'').skip(1).step_by(2).map(str::to_owned).collect();
        let row = rows().find(|r| r.id == format!("nuestros/{name}")).unwrap_or_else(|| panic!("no {name}"));
        assert_eq!(row.first_keys(), keys, "{name}");
        n += 1;
    }
    assert!(n > 25, "{n}");
}

#[test]
fn binds_of_a_new_install() {
    let text = lua(&plain());
    for line in [
        r#"nosbar.bind("SUPER + d", nosbar.bar("toggle app_launcher"), "Launcher")"#,
        r#"nosbar.bind("SUPER + SHIFT + Tab", nosbar.bar("switcher prev"), "Workspaces")"#,
        r#"nosbar.bind("SUPER + 0", hl.dsp.focus({ workspace = 10 }), "Go to workspace 10")"#,
        r#"nosbar.bind("SUPER + Home", hl.dsp.focus({ workspace = 1 }), "Go to workspace 1")"#,
        r#"nosbar.bind("XF86AudioRaiseVolume", nosbar.bar("volume up"), "Volume up", { locked = true, repeating = true })"#,
        r#"nosbar.bind("SUPER + g", hl.dsp.exec_cmd("open \"it\" 'now'"), "Browser")"#,
    ] {
        assert!(text.contains(line), "{line}\n{text}");
    }
    // Those are the apps' while nothing is recorded.
    assert!(!text.contains("rec pause") && !text.contains("rec mark"));
    let quick = Recording { project: false, camera: false };
    let keys = |r| binds(&plain(), Some(r)).into_iter().filter(|(_, l)| l.contains("\"rec ")).map(|(k, _)| k).collect::<Vec<_>>();
    assert_eq!(keys(quick), ["CTRL + ALT + p"]);
    assert_eq!(keys(Recording { project: true, camera: true }).len(), 4);
}

#[test]
fn a_new_key_leaves_nothing_on_the_old_one() {
    let mut d = plain();
    let old = binds(&d, None);
    assign(&mut d, "nuestros/lanzador", "<Super>r");
    assert_eq!(d.keys["nuestros/lanzador"], ["<Super>r"]);
    let change = change_lua(&old, &binds(&d, None));
    assert_eq!(change, r#"hl.unbind("SUPER + d"); nosbar.bind("SUPER + r", nosbar.bar("toggle app_launcher"), "Launcher")"#);
    // Back to its own: nothing left to keep.
    assign(&mut d, "nuestros/lanzador", "<Super>d");
    assert!(d.keys.is_empty() && change_lua(&old, &binds(&d, None)).is_empty());
}

#[test]
fn a_taken_key_goes_to_the_new_one_only_when_told() {
    let mut d = plain();
    let old = binds(&d, None);
    let who = |d: &Data| clashes(d, "nuestros/lanzador", "<Super>G").into_iter().map(|c| c.0).collect::<Vec<_>>();
    assert_eq!(who(&d), ["personal/custom0"]);
    let left = keys_of(&d, "personal/custom0").into_iter().filter(|k| !same(k, "<Super>g")).collect();
    set_keys(&mut d, "personal/custom0", left);
    assign(&mut d, "nuestros/lanzador", "<Super>g");
    let change = change_lua(&old, &binds(&d, None));
    assert_eq!(change.matches("hl.unbind(\"SUPER + g\")").count(), 1);
    assert_eq!(change.matches("nosbar.bind(\"SUPER + g\"").count(), 1, "{change}");
    // The second key stays when the first one changes.
    assign(&mut d, "wm/close", "<Super>w");
    assert_eq!(keys_of(&d, "wm/close"), ["<Super>w", "<Alt>F4"]);
    assign(&mut d, "wm/close", "");
    assert!(keys_of(&d, "wm/close").is_empty() && d.keys["wm/close"].is_empty());
}

#[test]
fn a_key_of_the_users_file_is_found() {
    let live = json!([
        {"modmask": 64, "submap": "", "key": "D", "description": "Launcher"},
        {"modmask": 65, "submap": "", "key": "F9", "description": ""},
        {"modmask": 64, "submap": "nosbar-mute", "key": "Escape", "description": ""},
    ]);
    assert_eq!(foreign(&live, "<Shift><Super>f9").as_deref(), Some("user.lua"));
    assert_eq!(foreign(&live, "<Super>d").as_deref(), Some("Launcher"));
    assert_eq!(foreign(&live, "<Super>Escape"), None);
}

#[test]
fn who_binds_its_own_asks_for_the_key() {
    assert_eq!(keys("marca").as_deref(), Some("CTRL + ALT + z"));
    assert_eq!(keys("nuestros/lanzador").as_deref(), Some("SUPER + d"));
    assert_eq!(keys("nada"), None);
}
