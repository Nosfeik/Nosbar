use super::*;

fn data() -> Data {
    let monitors = [("eDP-1", json!({"output": "eDP-1", "mode": "2560x1600@240.000", "scale": 1.333333})), ("desc:Acme \"TV\"", json!({"output": "desc:Acme \"TV\""}))];
    Data { monitors: monitors.into_iter().map(|(n, m)| (n.to_owned(), m)).collect(), ..Data::default() }
}

/// Hyprland itself says whether it takes them, where it is installed.
fn taken(name: &str, text: &str) -> Result<(), String> {
    let dir = std::env::temp_dir().join(format!("nosbar-hypr-{}-{name}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("nosbar.lua");
    std::fs::write(&file, text).unwrap();
    let r = check(&file);
    std::fs::remove_dir_all(&dir).unwrap();
    r
}

#[test]
fn hyprland_takes_what_is_written() {
    let mut s = Settings::builtin();
    let session = text(&s, &data(), "/home/it's me/nosbar");
    assert!(session.contains(r#"nosbar = { bin = "'/home/it'\\''s me/nosbar'" }"#), "{}", &session[..400]);
    assert!(session.contains(r#"["desc:Acme \"TV\""] = { output = "desc:Acme \"TV\"" }"#));
    assert!(session.contains(r#"nosbar.split("eDP-1", "desc:Acme \"TV\"")"#));
    assert!(session.ends_with("return \"nosbar\"\n") && !session.contains("@bin@") && !session.contains("@real@"));
    assert!(session.contains(r#"binary = "^/home/it\\'s\\ me/nosbar$""#));
    taken("session", &session).unwrap();
    taken("main", &main_text(Path::new("/nowhere/at all"), "/bin/nosbar")).unwrap();
    s.set_cli("workspaces.split", "off").unwrap();
    s.set_cli("windows.layout", "scrolling").unwrap();
    s.set_cli("animations.reduced", "on").unwrap();
    s.set_cli("keyboard.switch", "alt_shift").unwrap();
    s.set_cli(rules::KEY, "spotify.desktop|Odd (one) \"x\"=5 stay float large, calc=float").unwrap();
    let other = text(&s, &Data::default(), "nosbar");
    // The dialogs after the apps, or a file chooser would open as one of them.
    let (app, dialogs) = (other.find("workspace = \"5 silent\"").unwrap(), other.rfind("nosbar.dialogs()").unwrap());
    assert!(app < dialogs && other.contains(r#"class = "(?i)^(spotify|Odd\\ \\(one\\)\\ \\\"x\\\")$""#), "{}", &other[app - 200..dialogs]);
    assert!(!other.contains("nosbar.split(\"") && other.contains("layout = \"scrolling\"") && other.contains("kb_options = \"grp:alt_shift_toggle\""));
    taken("other", &other).unwrap();
}

/// The files as in a session, `user`'s with them, and then what the bar says
/// while it runs. `checks` sees what Hyprland was told last: `told["workspaces"]`,
/// `told["curve nosbar"]`, `device`, `gestures`, and its options.
fn after_the_bar(name: &str, user: &str, checks: &str) {
    let dir = std::env::temp_dir().join(format!("nosbar-hypr-{}-{name}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let mut s = Settings::builtin();
    let write = |file: &str, text: &str| std::fs::write(dir.join(file), text).unwrap();
    write("hyprland.lua", &main_text(&dir, "nosbar"));
    write("nosbar.lua", &text(&s, &data(), "nosbar"));
    write("user.lua", user);
    s.set_cli("windows.radius", "21").unwrap();
    s.set_cli("windows.gap", "3").unwrap();
    let says = [
        with_look(&s, &data()),
        "hl.config({ input = { touchpad = { tap_to_click = false } }, gestures = { workspace_swipe_distance = 150 } })".into(),
        input_hypr::device_lua("a-touchpad", 0.9),
        input_hypr::gesture_lua(true),
    ];
    let test = format!(
        r#"
local told, device, gestures = {{}}, {{}}, 0
local animation, curve, dev, gesture = hl.animation, hl.curve, hl.device, hl.gesture
hl.animation = function(a) told[a.leaf] = a; return animation(a) end
hl.curve = function(n, c) told["curve " .. n] = c; return curve(n, c) end
hl.device = function(d) for k, v in pairs(d) do device[k] = v end return dev(d) end
hl.gesture = function(g) gestures = gestures + 1; return gesture(g) end
dofile({})
assert(nosbar_from == "nosbar" and nosbar_user, "the files")
do local hl = nosbar_ours or hl; {} end
{checks}
"#,
        lua_string(&dir.join("hyprland.lua").to_string_lossy()),
        says.join("\n"),
    );
    write("test.lua", &test);
    let r = check(&dir.join("test.lua"));
    std::fs::remove_dir_all(&dir).unwrap();
    r.unwrap_or_else(|e| panic!("{name}: {e}"));
}

#[test]
fn what_user_lua_sets_the_bar_leaves() {
    after_the_bar(
        "yours",
        r#"
hl.curve("mine", { type = "bezier", points = { { 0.1, 1 }, { 0.2, 1 } } })
hl.curve("nosbar", { type = "bezier", points = { { 0.5, 0.5 }, { 0.5, 0.5 } } })
hl.animation({ leaf = "workspaces", enabled = true, speed = 1.7, bezier = "mine", style = "slide" })
hl.config({ general = { gaps_out = { top = 31, right = 31, bottom = 31, left = 31 }, ["col.active_border"] = "rgb(ff0000)" } })
hl.config({ ["gestures.workspace_swipe_distance"] = 777 })
hl.device({ name = "a-touchpad", sensitivity = 0.25, accel_profile = "flat" })
hl.gesture({ fingers = 3, direction = "horizontal", action = "unset" })
"#,
        r#"
assert(told.workspaces.speed == 1.7 and told.workspaces.bezier == "mine", "workspaces")
assert(told["curve nosbar"].points[1][1] == 0.5, "curve")
assert(hl.get_config("gestures.workspace_swipe_distance") == 777, "distance")
assert(device.sensitivity == 0.25 and gestures == 0, "touchpad")
-- And the rest is the bar's, next to it too.
assert(told.windows.speed == 3.4 and told.specialWorkspace.bezier == "nosbar-workspaces", "windows")
assert(hl.get_config("decoration.rounding") == 21 and hl.get_config("input.touchpad.tap_to_click") == false, "rounding")
local out, inner = hl.get_config("general.gaps_out"), hl.get_config("general.gaps_in")
assert((type(out) == "table" and out.top or out) == 31 and (type(inner) == "table" and inner.top or inner) == 1, "gaps")
-- What a handler of it says later is yours as well; for a while, the bar can.
hl.config({ decoration = { rounding = 5 } })
nosbar_ours.config({ decoration = { rounding = 9 } })
assert(hl.get_config("decoration.rounding") == 5, "later")
nosbar_ours.force({ decoration = { rounding = 9 } })
assert(hl.get_config("decoration.rounding") == 9, "force")
"#,
    );
}

#[test]
fn without_anything_of_yours_the_bar_says_it_all() {
    after_the_bar(
        "ours",
        "hl.config({ general = {} })\n",
        r#"
assert(told.workspaces.speed == 2.5 and told.workspaces.bezier == "nosbar-workspaces", "workspaces")
assert(hl.get_config("decoration.rounding") == 21 and hl.get_config("gestures.workspace_swipe_distance") == 150, "options")
assert(device.sensitivity == 0.9 and gestures == 1, "touchpad")
local out = hl.get_config("general.gaps_out")
assert((type(out) == "table" and out.top or out) == 3, "gaps")
"#,
    );
}

#[test]
fn a_mistake_in_user_lua_is_said_where_it_is() {
    if util::command("Hyprland").arg("--version").stdout(Stdio::null()).stderr(Stdio::null()).status().is_err() {
        return;
    }
    let dir = std::env::temp_dir().join(format!("nosbar-hypr-{}-mistake", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("hyprland.lua"), main_text(&dir, "nosbar")).unwrap();
    std::fs::write(dir.join("user.lua"), "\nhl.config({ general = { nothing_like_it = 1 } })\nhl.animation({ leaf = \"neither\", enabled = false })\n").unwrap();
    let said = check(&dir.join("hyprland.lua"));
    std::fs::remove_dir_all(&dir).unwrap();
    let said = said.unwrap_err();
    assert!(said.contains("user.lua:2: ") && said.contains("user.lua:3: ") && !said.contains("hyprland.lua"), "{said}");
}

#[test]
fn what_hyprland_does_not_take_is_not_put() {
    // Without it there is nobody to ask.
    if util::command("Hyprland").arg("--version").stdout(Stdio::null()).stderr(Stdio::null()).status().is_err() {
        return;
    }
    assert!(taken("syntax", "hl.config({").is_err());
    assert!(taken("option", "hl.config({ general = { nothing_like_it = 1 } })").unwrap_err().contains("nothing_like_it"));
    let dir = std::env::temp_dir().join(format!("nosbar-hypr-put-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("nosbar.lua");
    assert_eq!(put(&file, "return \"nosbar\"\n", &|| true), Ok(Put::Another));
    assert_eq!(put(&file, "return \"nosbar\"\n", &|| true), Ok(Put::Same));
    // A monitor moved while Hyprland was looking at it.
    assert_eq!(put(&file, "return \"old\"\n", &|| false), Ok(Put::Old));
    let e = put(&file, "hl.bind(\"SUPER + Nokey\", hl.dsp.exit())\n", &|| true).unwrap_err();
    assert!(e.contains("Nokey") && !e.contains("new-"), "{e}");
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "return \"nosbar\"\n");
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1, "nothing left beside");
    std::fs::remove_dir_all(&dir).unwrap();
}

/// What is written is how they are: a change after it was read is seen, and
/// one that only comes back to what is kept is not a change.
#[test]
fn it_knows_when_the_monitors_are_not_as_kept() {
    let one = |id: u32, name: &str, w: u32, scale: f64, disabled: bool| {
        json!({"id": id, "name": name, "description": "", "width": w, "height": 1080, "refreshRate": 60.0, "x": 0, "y": 0, "scale": scale,
            "transform": 0, "mirrorOf": "none", "disabled": disabled})
    };
    let at = |scale: f64| [one(0, "eDP-1", 1920, 1.0, false), one(1, "HDMI-A-1", 1920, scale, false)];
    let mut d = Data::default();
    d.keep(&[one(9, "FALLBACK", 1920, 1.0, false)], "a");
    assert_eq!(d, Data::default(), "the one there is without any");
    assert!(!d.has(&at(1.0), "a"), "nothing is kept yet");
    d.keep(&at(1.0), "a");
    assert!(d.has(&at(1.0), "a"));
    // Two changes, one after the other: with the first one kept, the file
    // would undo the second.
    d.keep(&at(1.25), "a");
    assert!(!d.has(&at(1.5), "a") && d.has(&at(1.25), "a"));
    // One that is not here today is still kept, and it is no change.
    assert!(d.has(&at(1.25)[..1], "a"));
    // Turned off: the file has to say so, in this Hyprland only.
    let off = [one(0, "eDP-1", 1920, 1.0, false), one(1, "HDMI-A-1", 1920, 1.25, true)];
    assert!(!d.has(&off, "a"));
    d.keep(&off, "a");
    assert!(d.has(&off, "a") && !d.has(&at(1.25), "a") && d.has(&at(1.25), "b"));
}

/// The main monitor of Ajustes has the first five workspaces.
#[test]
fn the_main_monitor_goes_in_the_file() {
    let mut s = Settings::builtin();
    s.set_cli("display.main", "HDMI-A-1").unwrap();
    let session = text(&s, &data(), "nosbar");
    assert!(session.contains(r#"nosbar.split("eDP-1", "desc:Acme \"TV\"", "HDMI-A-1")"#));
    taken("main-monitor", &session).unwrap();
}

#[test]
fn the_data_comes_back_as_it_was() {
    let mut d = data();
    d.keys.insert("wm/close".into(), Vec::new());
    d.own.push(Own { id: "own0".into(), name: "X".into(), keys: vec!["<Super>g".into()], command: "x".into() });
    d.colors = json!({"acento": "#112233"});
    assert_eq!(Data::read(&d.json()), d);
    let mut r = crate::garbage::Rng::new(7);
    for _ in 0..300 {
        let mut v = d.json();
        crate::garbage::mangle(&mut v, &mut r, 6);
        let read = Data::read(&v);
        text(&Settings::builtin(), &read, "nosbar");
    }
}

#[test]
fn the_keyboard_of_before_until_another_is_chosen() {
    let start = json!({"layouts": "us(intl),latam", "options": "terminate:ctrl_alt_bksp", "delay": 500, "rate": 33, "natural": true, "tap": false, "touchpad_speed": -0.20987, "mouse_speed": -0.234});
    let mut s = Settings::builtin();
    let text = input_lua(&s, &start);
    for part in ["kb_layout = \"us,latam\", kb_variant = \"intl,\"", "repeat_delay = 500, repeat_rate = 33", "sensitivity = -0.23", "natural_scroll = true, tap_to_click = false", "nosbar.touchpads(-0.21)"] {
        assert!(text.contains(part), "{part}: {text}");
    }
    s.set_cli("keyboard.layouts", "es").unwrap();
    s.set_cli("keyboard.repeat", "fast").unwrap();
    s.set_cli("keyboard.switch", "caps").unwrap();
    let text = input_lua(&s, &start);
    assert!(text.contains("kb_layout = \"es\"") && text.contains("repeat_delay = 300, repeat_rate = 40") && text.contains("terminate:ctrl_alt_bksp,grp:caps_toggle"), "{text}");
}

#[test]
fn a_monitor_is_kept_by_who_made_it() {
    let now = json!([
        {"name": "eDP-1", "description": "Acme P16-0", "width": 2560, "height": 1600, "refreshRate": 240.0, "x": 0, "y": 0, "scale": 1.33, "transform": 0},
        {"name": "HDMI-A-1", "description": "LG TV 0x0101 (HDMI-A-1)", "width": 3840, "height": 2160, "refreshRate": 59.99, "x": 1920, "y": 0, "scale": 2.0, "transform": 0},
        {"name": "HEADLESS-2", "description": "", "width": 1920, "height": 1080, "refreshRate": 60.0, "x": 0, "y": 0, "scale": 1.0, "transform": 1},
        {"name": "DP-9", "disabled": true},
    ]);
    let got = rules(now.as_array().unwrap());
    let names: Vec<&str> = got.iter().map(|(n, _)| n.as_str()).collect();
    assert_eq!(names, ["eDP-1", "desc:LG TV 0x0101", "HEADLESS-2"]);
    assert_eq!(got[0].1["scale"], 1.333333);
    assert_eq!(got[1].1["output"], "desc:LG TV 0x0101");
    assert_eq!((got[2].1["output"].as_str(), got[2].1["transform"].as_u64()), (Some("HEADLESS-2"), Some(1)));
}

#[test]
fn a_monitor_that_mirrors_or_is_off_keeps_how_it_was() {
    let one = |id: u32, name: &str, of: &str, off: bool| {
        json!({"id": id, "name": name, "description": if name == "eDP-1" { "" } else { "LG TV" }, "width": 1920, "height": 1080, "refreshRate": 60.0,
            "x": id * 1920, "y": 0, "scale": 1.5, "transform": 0, "mirrorOf": of, "disabled": off})
    };
    let mut d = Data::default();
    d.keep(&[one(0, "eDP-1", "none", false), one(1, "HDMI-A-1", "none", false)], "a");
    let before = d.monitors["desc:LG TV"].clone();
    assert!(d.off.names.is_empty() && before["position"] == "1920x0");
    d.keep(&[one(0, "eDP-1", "none", false), one(1, "HDMI-A-1", "0", false)], "a");
    assert_eq!((&d.monitors["desc:LG TV"]["mirror"], &d.monitors["desc:LG TV"]["position"]), (&json!("eDP-1"), &json!("1920x0")));
    d.keep(&[one(0, "eDP-1", "none", true), one(1, "HDMI-A-1", "none", false)], "a");
    assert_eq!(d.monitors["desc:LG TV"], before);
    assert_eq!(d.off, Off { session: "a".into(), names: vec!["eDP-1".into()] });
    assert_eq!(Data::read(&d.json()), d);
    assert!(text(&Settings::builtin(), &d, "/x/nosbar").contains("nosbar.off(\"a\", { \"eDP-1\" })"));
}

#[test]
fn names_of_inotify() {
    let mut buf = Vec::new();
    for name in ["nosbar.lua", "x"] {
        let padded = format!("{name:\0<16}");
        buf.extend([1u32, 8, 0, 16].iter().flat_map(|n| n.to_ne_bytes()));
        buf.extend(padded.as_bytes());
    }
    assert_eq!(changed_names(&buf), [b"nosbar.lua".to_vec(), b"x".to_vec()]);
    assert_eq!(changed_names(&buf[..20]).len(), 0);
}
