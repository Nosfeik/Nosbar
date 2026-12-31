//! The desktop's dock (Ajustes → Dock): on GNOME it is Dash to Dock, and
//! `dock.*` are its own settings by what they mean, so another desktop can
//! give them to another dock.
//!
//! What GNOME has is what counts, as with the night light: `dock.*` mirror it
//! (the topic `dock_settings`), nothing is written at start and settings.toml
//! keeps its own for the other sessions. Its button that pins it and its own
//! preferences move the same ones, so they are followed too. Only
//! `dock.position` is ours: the extension puts it there (views/notch/dock.rs).
//!
//! Nothing is read, watched or shown until the extension says there is a dock.
//! On Hyprland the dock is ours (`own`) and none of this happens.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Mutex, MutexGuard};

use serde_json::{json, Map, Value};
use zbus::blocking::{Connection, MessageIterator};

use super::{gnome, guard, util};
use crate::settings::{Settings, Val};

pub const TOPIC: &str = "dock_settings";
const SCHEMA: &str = "org.gnome.shell.extensions.dash-to-dock";
const PATH: &str = "/org/gnome/shell/extensions/dash-to-dock/";
const UUID: &str = "dash-to-dock@micxgx.gmail.com";

/// Its settings have been read: there is a dock to talk about.
static KNOWN: AtomicBool = AtomicBool::new(false);
/// The extension running now knows how to draw it along its whole edge. The
/// one from before the last update is there until the next login, with this
/// binary: with that one the dock would come out of the screen.
static LONG: AtomicBool = AtomicBool::new(false);
/// What is left to write, and whether someone is at it.
static WRITES: Mutex<(Vec<Write>, bool)> = Mutex::new((Vec::new(), false));
/// One key of Dash to Dock and its value, as `gsettings` takes it.
pub type Write = (&'static str, String);

#[cfg(test)]
thread_local! {
    /// The tests with a dock.
    pub static PRETEND: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// And the extension from before.
    pub static OLD: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

pub fn known() -> bool {
    #[cfg(test)]
    if PRETEND.get() {
        return true;
    }
    own() || KNOWN.load(Relaxed)
}

/// The dock is ours (views/dock, services/hypr/dock.rs): `dock.*` are what it
/// does, in settings.toml, and there is nobody else to tell.
pub fn own() -> bool {
    crate::session::is_hyprland() && super::hypr::has("dock")
}

fn knows_long(said: &Value) -> bool {
    said["largo"] == true
}

/// `key` can be changed with the extension that is running.
pub fn takes(key: &str) -> bool {
    #[cfg(test)]
    if PRETEND.get() {
        return key != "dock.length" || !OLD.get();
    }
    own() || key != "dock.length" || LONG.load(Relaxed)
}

pub fn start() {
    if !crate::session::is_gnome() {
        return;
    }
    static SEEN: AtomicBool = AtomicBool::new(false);
    gnome::subscribe("dock", |v| {
        LONG.store(knows_long(v), Relaxed);
        if !SEEN.swap(true, Relaxed) {
            let _ = std::thread::Builder::new().name("dock".into()).spawn(follow);
        }
    });
}

/// Reads them, and again with each change. The bus only wakes it for its own.
fn follow() {
    let heard = || -> zbus::Result<MessageIterator> {
        let conn = Connection::session()?;
        let rule = format!("type='signal',interface='ca.desrt.dconf.Writer',member='Notify',arg0path='{PATH}'");
        let bus = "org.freedesktop.DBus";
        conn.call_method(Some(bus), "/org/freedesktop/DBus", Some(bus), "AddMatch", &rule)?;
        Ok(MessageIterator::from(conn))
    };
    let heard = heard();
    refresh();
    let heard = match heard {
        Ok(heard) if known() => heard,
        Ok(_) => return,
        Err(e) => return eprintln!("nosbar: dock: {e}"),
    };
    for msg in heard.flatten() {
        // Whoever is writing reads at the end.
        if msg.header().member().is_some_and(|m| m.as_str() == "Notify") && !busy() {
            refresh();
        }
    }
}

/// One at a time, so the last published is the last read.
fn refresh() {
    static TURN: Mutex<()> = Mutex::new(());
    let _turn = TURN.lock().unwrap_or_else(|e| e.into_inner());
    let Some(list) = read() else { return };
    KNOWN.store(true, Relaxed);
    crate::bus::publish(TOPIC, &Value::Object(ours(&parse(&list))));
}

fn read() -> Option<String> {
    let out = gsettings().args(["list-recursively", SCHEMA]).stdin(std::process::Stdio::null()).output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

/// Installed by hand it brings its schema with it.
fn gsettings() -> std::process::Command {
    let data = std::env::var_os("XDG_DATA_HOME").filter(|d| !d.is_empty()).map_or_else(|| util::home().join(".local/share"), PathBuf::from);
    let schemas = data.join("gnome-shell/extensions").join(UUID).join("schemas");
    let mut c = util::command("gsettings");
    if schemas.join("gschemas.compiled").is_file() {
        c.arg("--schemadir").arg(schemas);
    }
    c
}

/// `schema key value` lines.
fn parse(list: &str) -> BTreeMap<&str, &str> {
    list.lines().filter_map(|l| l.strip_prefix(SCHEMA)?.trim_start().split_once(' ')).map(|(k, v)| (k, v.trim().trim_matches('\''))).collect()
}

/// What `dock.*` are with Dash to Dock as it is. What it hasn't stays out.
fn ours(theirs: &BTreeMap<&str, &str>) -> Map<String, Value> {
    let is = |key: &str| theirs.get(key).map(|v| *v == "true");
    let one = |key: &str, words: &[(&'static str, &[&str])]| {
        let now = theirs.get(key)?;
        Some(words.iter().find(|(_, all)| all.contains(now)).map_or("other", |(w, _)| w))
    };
    let hide = || {
        Some(match (is("dock-fixed")?, is("intellihide")?) {
            (true, _) => "never",
            (_, true) => "covered",
            _ => "always",
        })
    };
    let all: [(&str, Option<Value>); 13] = [
        ("dock.enabled", is("manualhide").map(|off| json!(!off))),
        ("dock.hide", hide().map(Value::from)),
        ("dock.push", is("require-pressure-to-show").map(Value::from)),
        ("dock.icon_size", theirs.get("dash-max-icon-size").and_then(|v| v.parse::<f64>().ok()).map(Value::from)),
        ("dock.length", is("extend-height").map(|all| if all { "edge" } else { "icons" }.into())),
        ("dock.running", is("show-running").map(Value::from)),
        ("dock.launcher", is("show-show-apps-button").map(Value::from)),
        ("dock.trash", is("show-trash").map(Value::from)),
        ("dock.drives", is("show-mounts").map(Value::from)),
        ("dock.outputs", is("multi-monitor").map(Value::from)),
        // Its default is one dot, whatever the windows.
        ("dock.indicator", one("running-indicator-style", INDICATORS).map(Value::from)),
        ("dock.click", one("click-action", CLICKS).map(Value::from)),
        ("dock.wheel", one("scroll-action", WHEELS).map(Value::from)),
    ];
    all.into_iter().filter_map(|(k, v)| Some((k.to_owned(), v?))).collect()
}

/// Ours and theirs, the first one the one written. One of theirs without a
/// word of ours is "other": nothing is chosen, and it stays as it is.
type Words = &'static [(&'static str, &'static [&'static str])];
const INDICATORS: Words = &[("dashes", &["DASHES"]), ("dots", &["DOTS", "DEFAULT", "DOT"]), ("line", &["SOLID", "SEGMENTED"])];
const CLICKS: Words = &[
    ("cycle", &["cycle-windows"]),
    ("minimize", &["minimize"]),
    ("previews", &["focus-or-previews", "previews", "focus-or-appspread"]),
];
const WHEELS: Words = &[("none", &["do-nothing"]), ("windows", &["cycle-windows"]), ("workspaces", &["switch-workspace"])];

/// What to write there for `key` as `s` has it.
pub fn theirs(key: &str, s: &Settings) -> Vec<Write> {
    let is = |v: bool| v.to_string();
    let word = |to: &'static str, words: Words| {
        let now = s.s(key);
        words.iter().find(|(w, _)| *w == now).map(|(_, all)| (to, format!("'{}'", all[0]))).into_iter().collect()
    };
    match key {
        "dock.enabled" => vec![("manualhide", is(!s.b(key)))],
        // Pinned, how it hid before stays for when its button lets it go.
        // `dock-fixed` goes last: it doesn't blink on the way.
        "dock.hide" => match s.s(key).as_str() {
            "never" => vec![("dock-fixed", is(true))],
            "covered" => vec![
                ("autohide", is(true)),
                ("intellihide-mode", "'ALL_WINDOWS'".into()),
                ("intellihide", is(true)),
                ("dock-fixed", is(false)),
            ],
            _ => vec![("autohide", is(true)), ("intellihide", is(false)), ("dock-fixed", is(false))],
        },
        "dock.push" => vec![("require-pressure-to-show", is(s.b(key)))],
        // `icon-size-fixed` leaves out of sight the icons that don't fit, and
        // keeps the wheel to reach them: without it they shrink a little.
        "dock.icon_size" => vec![
            ("icon-size-fixed", is(false)),
            ("dash-max-icon-size", format!("{:.0}", s.get(key).as_float().unwrap_or(40.0))),
        ],
        // The icons in the middle: its button and the launcher's take the ends.
        "dock.length" if s.s(key) == "edge" => vec![("always-center-icons", is(true)), ("extend-height", is(true))],
        "dock.length" => vec![("extend-height", is(false))],
        "dock.running" => vec![("show-running", is(s.b(key)))],
        "dock.launcher" => vec![("show-show-apps-button", is(s.b(key)))],
        "dock.trash" => vec![("show-trash", is(s.b(key)))],
        "dock.drives" => vec![("show-mounts", is(s.b(key)))],
        "dock.outputs" => vec![("multi-monitor", is(s.b(key)))],
        "dock.indicator" => word("running-indicator-style", INDICATORS),
        "dock.click" => word("click-action", CLICKS),
        "dock.wheel" => {
            let mut all: Vec<Write> = word("scroll-action", WHEELS);
            if s.s(key) == "workspaces" {
                all.push(("icon-size-fixed", is(false)));
            }
            all
        }
        _ => Vec::new(),
    }
}

/// The settings of the topic.
pub fn values(topic: &Value) -> Vec<(&'static str, Val)> {
    topic.as_object().into_iter().flatten().filter_map(|(k, v)| crate::settings::val(k, v)).collect()
}

fn writes() -> MutexGuard<'static, (Vec<Write>, bool)> {
    WRITES.lock().unwrap_or_else(|e| e.into_inner())
}

/// Something asked for here is still on its way: what is read meanwhile is
/// from before.
pub fn busy() -> bool {
    writes().1
}

/// Write them without waiting. A slider asks faster than Dash to Dock moves:
/// only the last value of each one goes.
pub fn set(new: Vec<Write>) {
    if new.is_empty() || !known() || own() || !guard::session_bus_allowed(&format!("gsettings set {SCHEMA} {new:?}")) {
        return;
    }
    let mut w = writes();
    queue(&mut w.0, new);
    if !std::mem::replace(&mut w.1, true) && std::thread::Builder::new().name("dock-set".into()).spawn(write).is_err() {
        w.1 = false;
    }
}

fn queue(all: &mut Vec<Write>, new: Vec<Write>) {
    for (key, v) in new {
        all.retain(|(k, _)| *k != key);
        all.push((key, v));
    }
}

fn write() {
    loop {
        let now = {
            let mut w = writes();
            if w.0.is_empty() {
                w.1 = false;
                break;
            }
            std::mem::take(&mut w.0)
        };
        for (key, v) in now {
            let ok = gsettings().args(["set", SCHEMA, key, &v]).stdin(std::process::Stdio::null()).status();
            if !ok.is_ok_and(|s| s.success()) {
                eprintln!("nosbar: dock: {key} {v}");
            }
        }
    }
    // What it is in the end, whatever the messages meanwhile said.
    refresh();
}

#[cfg(test)]
mod tests {
    use super::*;

    /// As `gsettings list-recursively` tells them.
    const LIST: &str = "\
org.gnome.shell.extensions.dash-to-dock app-hotkey-1 @as []
org.gnome.shell.extensions.dash-to-dock autohide true
org.gnome.shell.extensions.dash-to-dock click-action 'cycle-windows'
org.gnome.shell.extensions.dash-to-dock dash-max-icon-size 40
org.gnome.shell.extensions.dash-to-dock dock-fixed false
org.gnome.shell.extensions.dash-to-dock extend-height false
org.gnome.shell.extensions.dash-to-dock intellihide false
org.gnome.shell.extensions.dash-to-dock manualhide false
org.gnome.shell.extensions.dash-to-dock multi-monitor false
org.gnome.shell.extensions.dash-to-dock require-pressure-to-show true
org.gnome.shell.extensions.dash-to-dock running-indicator-style 'DASHES'
org.gnome.shell.extensions.dash-to-dock scroll-action 'do-nothing'
org.gnome.shell.extensions.dash-to-dock show-mounts false
org.gnome.shell.extensions.dash-to-dock show-running true
org.gnome.shell.extensions.dash-to-dock show-show-apps-button true
org.gnome.shell.extensions.dash-to-dock show-trash false
";

    fn mirrored(list: &str) -> Settings {
        let mut s = Settings::builtin();
        for (k, v) in values(&Value::Object(ours(&parse(list)))) {
            s.mirror(k, v);
        }
        s
    }

    #[test]
    fn it_starts_as_the_dock_already_is() {
        // The defaults are the dock as nosbar's installer leaves it.
        assert_eq!(mirrored(LIST), {
            let mut s = Settings::builtin();
            ours(&parse(LIST)).keys().filter_map(|k| crate::settings::def(k)).for_each(|d| s.mirror(d.key, d.default_val()));
            // But for this one: ours is on every monitor from the start.
            s.mirror("dock.outputs", Val::Bool(false));
            s
        });
        let other = LIST
            .replace("size 40", "size 64")
            .replace("dock-fixed false", "dock-fixed true")
            .replace("'cycle-windows'", "'launch'")
            .replace("trash false", "trash true")
            .replace("'DASHES'", "'DEFAULT'");
        let s = mirrored(&other);
        assert_eq!((s.get("dock.icon_size"), s.s("dock.hide"), s.b("dock.trash")), (Val::Float(64.0), "never".into(), true));
        assert_eq!((s.s("dock.click"), s.s("dock.indicator")), ("other".into(), "dots".into()));
        // The file does not learn them: they are GNOME's.
        assert!(!s.to_toml().contains("[dock]"), "{}", s.to_toml());
        // An older one without a key says nothing about it.
        assert!(!ours(&parse("org.gnome.shell.extensions.dash-to-dock autohide true\n")).contains_key("dock.trash"));
    }

    #[test]
    fn each_one_reads_back_as_it_was_written() {
        for d in crate::settings::DEFS.iter().filter(|d| d.section() == "dock" && !["dock.position", "dock.pinned"].contains(&d.key)) {
            let all: Vec<Val> = match d.kind {
                crate::settings::Kind::Bool => vec![Val::Bool(true), Val::Bool(false)],
                crate::settings::Kind::Choice(all) => all.iter().filter(|v| **v != "other").map(|v| Val::Str((*v).into())).collect(),
                _ => vec![Val::Float(24.0), Val::Float(80.0)],
            };
            for v in all {
                let mut s = Settings::builtin();
                s.set(d.key, v.clone()).unwrap();
                let new = theirs(d.key, &s);
                assert!(!new.is_empty(), "{} {v:?}", d.key);
                let mut now = parse(LIST);
                for (k, v) in &new {
                    assert!(["intellihide-mode", "icon-size-fixed", "always-center-icons"].contains(k) || now.contains_key(k), "{k}");
                    now.insert(k, v.trim_matches('\''));
                }
                assert_eq!(crate::settings::val(d.key, &ours(&now)[d.key]), Some((d.key, v)), "{new:?}");
            }
        }
        // Theirs without a word here is left alone.
        let mut s = Settings::builtin();
        s.set("dock.click", Val::Str("other".into())).unwrap();
        assert!(theirs("dock.click", &s).is_empty());
        assert!(theirs("dock.position", &s).is_empty(), "the extension's");
    }

    #[test]
    fn only_an_extension_that_says_so_makes_it_long() {
        assert!(knows_long(&json!({"lado": "right", "ocupa": {}, "largo": true})));
        assert!(!knows_long(&json!({"lado": "right", "ocupa": {}})), "the one before the update");
    }

    #[test]
    fn hiding_is_three_of_their_switches() {
        let mut s = Settings::builtin();
        let mut keys = |v: &str| {
            s.set("dock.hide", Val::Str(v.into())).unwrap();
            theirs("dock.hide", &s).into_iter().map(|(k, v)| format!("{k} {v}")).collect::<Vec<_>>()
        };
        assert_eq!(keys("never"), ["dock-fixed true"]);
        assert_eq!(keys("covered"), ["autohide true", "intellihide-mode 'ALL_WINDOWS'", "intellihide true", "dock-fixed false"]);
        assert_eq!(keys("always"), ["autohide true", "intellihide false", "dock-fixed false"]);
    }

    #[test]
    fn a_slider_leaves_only_its_last_value() {
        let mut all = Vec::new();
        queue(&mut all, vec![("dash-max-icon-size", "44".into())]);
        queue(&mut all, vec![("show-trash", "true".into()), ("dash-max-icon-size", "48".into())]);
        assert_eq!(all, [("show-trash", "true".to_owned()), ("dash-max-icon-size", "48".to_owned())]);
    }
}
