//! Workspaces and windows: what `modulos/espacios.js`,
//! `reparto.js` and `ventanas.js` answer. The `wm` topic itself is
//! `services/hyprland.rs`'s.
//!
//! Methods: `monitor`, `ventana {id}`, `espacios`, `espacio {n, modo}`,
//! `espacios.repartir {si}`. Topics: `primario` (nobody needs it: Hyprland
//! has no primary monitor).
//!
//! And the keyboard of the switcher (`views/notch/switcher.rs`): a submap
//! with nothing in it, so Super+Tab, the arrows and the numbers get to its
//! window instead of doing what they do, and an event when Super goes up,
//! which it may do before the window has the keyboard.

use serde_json::{json, Value};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use super::super::wm::Wm;
use super::super::workspace::{Mode, Request, Target};
use super::super::{gnome, hyprland, screens};

pub fn init() {
    super::serve("monitor", |_| hyprland::pointer_monitor().map(Value::from).ok_or_else(|| "Hyprland: no monitor".into()));
    super::serve("ventana", |a| {
        let id = a["id"].as_u64().ok_or("window: id")?;
        hyprland::focus_window(id).map(|()| Value::Null)
    });
    super::serve("espacios", |_| hyprland::spaces());
    super::serve("espacio", |a| {
        let (n, mode) = wanted(a)?;
        hyprland::Hyprland.switch(Request { target: Target::Number(n), mode, dry_run: false }).map(|_| Value::Null)
    });
    super::serve("espacios.repartir", |a| {
        screens::set_split(a["si"] == true);
        Ok(Value::Null)
    });
    gnome::subscribe("atajos", |v| {
        let now = holding(v);
        let mut held = HELD.lock().unwrap_or_else(|e| e.into_inner());
        if *held != now {
            *held = now;
            drop(held);
            std::thread::spawn(prepare_keys);
        }
    });
}

fn wanted(a: &Value) -> Result<(i64, Mode), String> {
    let n = a["n"].as_i64().filter(|n| *n > 0).ok_or("espacio: n")?;
    let mode = match a["modo"].as_str() {
        None | Some("switch") => Mode::Switch,
        Some("move") => Mode::Move,
        Some("send") => Mode::Send,
        Some(other) => return Err(format!("espacio: {other}?")),
    };
    Ok((n, mode))
}

// ---------------------------------------------------------------- its keys

const SUBMAP: &str = "nosbar-switcher";
/// Its window (`ui/wayland/wl.rs`, `namespace`). When it goes, whatever
/// happened to the bar, Hyprland itself takes the shortcuts back.
const LAYER: &str = "nosbar-switcher";
const RELEASED: &str = "nosbar-switcher-released";
const SHORTCUT: &str = "nuestros/espacios";
/// Escape, while a popup that left the keyboard to the app is open.
const ESCAPE: &str = "nosbar-escape";

/// The keys that hold the switcher open, by their names in a bind.
static HELD: Mutex<&[&str]> = Mutex::new(&["Super_L", "Super_R"]);
/// A shortcut opened it then, and its modifier is still to go up.
static ARMED: Mutex<Option<Instant>> = Mutex::new(None);
/// Let go of sooner than this, it stays: the arrows or the pointer choose.
const TAP: Duration = Duration::from_millis(250);
/// The switcher has the keyboard.
static UP: AtomicBool = AtomicBool::new(false);

/// What has to go up, from the topic `atajos` (GNOME's names of the keys).
fn holding(shortcuts: &Value) -> &'static [&'static str] {
    let keys = shortcuts["bindings"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|b| b["id"] == SHORTCUT)
        .and_then(|b| b["teclas"][0].as_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    if keys.is_empty() || keys.contains("<super>") {
        &["Super_L", "Super_R"]
    } else if keys.contains("<alt>") {
        &["Alt_L", "Alt_R"]
    } else if keys.contains("<control>") || keys.contains("<ctrl>") || keys.contains("<primary>") {
        &["Control_L", "Control_R"]
    } else {
        &[]
    }
}

fn keys_lua(held: &[&str]) -> String {
    let mut lua = format!(
        "for _, b in ipairs(nosbar_switcher or {{}}) do pcall(b.remove, b) end nosbar_switcher = {{}} \
         if hl.get_current_submap() == \"{SUBMAP}\" then hl.dispatch(hl.dsp.submap(\"reset\")) end \
         if not nosbar_switcher_map then nosbar_switcher_map = true \
         hl.on(\"layer.closed\", function(l) if l and l.namespace == \"{LAYER}\" and hl.get_current_submap() == \"{SUBMAP}\" \
         then hl.dispatch(hl.dsp.submap(\"reset\")) end end) \
         hl.define_submap(\"{SUBMAP}\", function() hl.bind(\"Escape\", hl.dsp.submap(\"reset\"), {{ non_consuming = true, ignore_mods = true }}) end) end"
    );
    for key in held {
        let modifier = key.split('_').next().unwrap_or_default().to_uppercase();
        let modifier = if modifier == "CONTROL" { "CTRL" } else { &modifier };
        lua.push_str(&format!(
            " table.insert(nosbar_switcher, hl.bind(\"{modifier} + {key}\", hl.dsp.event(\"{RELEASED}\"), \
             {{ release = true, transparent = true, non_consuming = true, submap_universal = true }}))"
        ));
    }
    lua
}

/// At start and after Hyprland reads its files again, which forgets them.
/// If the last bar left the keyboard to a switcher that is gone, it comes back.
pub(in super::super) fn prepare_keys() {
    if !matches!(hyprland::syntax(), Ok(hyprland::Syntax::Lua)) {
        return;
    }
    let held = *HELD.lock().unwrap_or_else(|e| e.into_inner());
    if let Err(e) = hyprland::command(&format!("eval {}", keys_lua(held))) {
        eprintln!("nosbar: Hyprland: the switcher's keys: {e}");
    }
    if UP.load(Ordering::Acquire) {
        submap();
    }
}

/// An event of ours on the socket. True: only for this.
pub(in super::super) fn event(data: &str) -> bool {
    if data.strip_prefix("nosbar switcher ").is_some_and(|verb| matches!(verb.trim(), "next" | "prev")) {
        armed().get_or_insert_with(Instant::now);
    }
    if data == ESCAPE {
        // As the extension of GNOME tells it, to whoever is on top.
        super::publish("ventana", json!({"que": "tecla", "sym": 0xff1b, "txt": "", "mods": 0}));
        return true;
    }
    if data != RELEASED {
        return false;
    }
    // Every time Super goes up: only news for a switcher it opened. Timed
    // here, where nothing is drawn: a bar that was slow is not a long press.
    if let Some(since) = armed().take() {
        let how = if since.elapsed() > TAP { "held" } else { "tap" };
        gnome::run(vec!["switcher".into(), "release".into(), how.into()]);
    }
    true
}

fn armed() -> std::sync::MutexGuard<'static, Option<Instant>> {
    ARMED.lock().unwrap_or_else(|e| e.into_inner())
}

/// Something of ours is open and the keyboard is still the app's: Escape
/// closes it all the same, and only then is it not the app's. If the bar goes
/// away with it open, Hyprland takes the key back by itself.
fn escape_lua(on: bool) -> String {
    let mut lua = String::from("if nosbar_escape then pcall(nosbar_escape.remove, nosbar_escape) nosbar_escape = nil end");
    if on {
        lua.push_str(&format!(
            " nosbar_escape = hl.bind(\"Escape\", hl.dsp.event(\"{ESCAPE}\")) \
             if not nosbar_escape_watch then nosbar_escape_watch = true hl.on(\"layer.closed\", function(gone) \
             if not nosbar_escape then return end \
             for _, l in ipairs(hl.get_layers()) do if l.namespace:sub(1, 7) == \"nosbar-\" and l.address ~= gone.address then return end end \
             pcall(nosbar_escape.remove, nosbar_escape) nosbar_escape = nil end) end"
        ));
    }
    lua
}

/// UI thread, at every turn: what is open left the keyboard where it was.
pub fn quiet(on: bool) {
    static ON: AtomicBool = AtomicBool::new(false);
    if ON.swap(on, Ordering::AcqRel) == on {
        return;
    }
    hyprland::popup_quiet(on);
    std::thread::spawn(|| {
        static ONE: Mutex<()> = Mutex::new(());
        let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
        // As it is now, whichever thread comes last.
        if let Err(e) = hyprland::command(&format!("eval {}", escape_lua(ON.load(Ordering::Acquire)))) {
            eprintln!("nosbar: Hyprland: Escape: {e}");
        }
    });
}

/// Go to a workspace once the window that asked is gone.
pub fn leave_to(n: i64) {
    std::thread::spawn(move || {
        hyprland::wait_free();
        if let Err(e) = hyprland::Hyprland.switch(Request { target: Target::Number(n), mode: Mode::Switch, dry_run: false }) {
            eprintln!("nosbar: workspace {n}: {e}");
        }
    });
}

/// The switcher is up, or not: the shortcuts are its keys meanwhile.
pub fn keyboard(up: bool) {
    if UP.swap(up, Ordering::AcqRel) != up {
        std::thread::spawn(submap);
    }
}

/// As `UP` says, whichever thread comes last.
fn submap() {
    static ONE: Mutex<()> = Mutex::new(());
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    let lua = if UP.load(Ordering::Acquire) {
        format!("hl.dispatch(hl.dsp.submap(\"{SUBMAP}\"))")
    } else {
        // One of the user's own stays.
        format!("if hl.get_current_submap() == \"{SUBMAP}\" then hl.dispatch(hl.dsp.submap(\"reset\")) end")
    };
    if let Err(e) = hyprland::command(&format!("eval {lua}")) {
        eprintln!("nosbar: Hyprland: the switcher's keys: {e}");
    }
}

/// `espacios` as the extension tells it (docs/GNOME.md), for whoever asks.
pub(in super::super) fn as_told(wm: &Value, focused: Option<&str>) -> Value {
    let list = |v: &Value| v.as_array().cloned().unwrap_or_default();
    let spaces: Vec<Value> = list(&wm["workspaces"])
        .iter()
        .map(|w| {
            let urgent = &w["urgent"];
            let windows: Vec<Value> = list(&w["apps"])
                .iter()
                .map(|a| json!({"id": a["window"], "app": a["class"], "clase": a["instance"], "instancia": a["instance"], "titulo": a["title"], "atencion": urgent}))
                .collect();
            json!({"n": w["id"], "ventanas": windows, "ultima": w["top"].as_i64().unwrap_or(-1)})
        })
        .collect();
    let monitors: Vec<Value> = wm["monitors"]
        .as_object()
        .into_iter()
        .flatten()
        .map(|(name, m)| json!({"salida": name, "activo": m["active"], "de": m["from"], "a": m["to"]}))
        .collect();
    json!({"activo": wm["active"], "llenos": wm["fullscreen_on"], "foco": focused, "vista": false, "monitores": monitors, "espacios": spaces})
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_switcher_that_a_shortcut_opened_waits_for_its_modifier() {
        assert!(!event("nosbar notch dash") && !event("nosbar switcher close") && armed().is_none());
        // It is also a command: this doesn't keep it.
        assert!(!event("nosbar switcher next"));
        let first = armed().expect("armed");
        // One more Tab is not another start.
        assert!(!event("nosbar switcher next") && armed().take() == Some(first));
        assert!(event(RELEASED), "nobody else's");
        // The seam runs words after `nosbar `: this isn't one of those.
        assert!(!RELEASED.starts_with("nosbar "));
    }

    #[test]
    fn the_modifier_is_the_one_of_the_shortcut() {
        let with = |keys: &str| holding(&json!({"bindings": [{"id": "nuestros/notas", "teclas": ["<Alt>n"]}, {"id": SHORTCUT, "teclas": [keys]}]}));
        assert_eq!((with("<Super>Tab"), with("<Alt>Tab"), with("<Control>F1")), (&["Super_L", "Super_R"][..], &["Alt_L", "Alt_R"][..], &["Control_L", "Control_R"][..]));
        assert!(with("F9").is_empty(), "it stays open");
        assert_eq!(holding(&Value::Null), ["Super_L", "Super_R"]);
        let lua = keys_lua(&["Control_L"]);
        assert!(lua.contains(r#"hl.bind("CTRL + Control_L", hl.dsp.event("nosbar-switcher-released")"#), "{lua}");
    }

    #[test]
    fn a_number_and_a_way_to_go() {
        assert!(matches!(wanted(&json!({"n": 3})), Ok((3, Mode::Switch))));
        assert!(matches!(wanted(&json!({"n": 12, "modo": "send"})), Ok((12, Mode::Send))));
        assert!(wanted(&json!({"n": 0})).is_err() && wanted(&json!({"n": 2, "modo": "x"})).is_err() && wanted(&Value::Null).is_err());
    }

    #[test]
    fn it_answers_as_the_extension() {
        let wm = json!({"active": 2, "fullscreen_on": ["eDP-1"], "monitors": {"eDP-1": {"active": 2, "from": 1, "to": 5}},
            "workspaces": [{"id": 1, "windows": 1, "top": 0, "urgent": true, "apps": [{"class": "kitty", "instance": "kitty", "title": "~", "window": 7}]}, {"id": 2, "windows": 0, "top": null, "urgent": false, "apps": []}]});
        let v = as_told(&wm, Some("eDP-1"));
        assert_eq!((&v["activo"], &v["foco"], &v["llenos"]), (&json!(2), &json!("eDP-1"), &json!(["eDP-1"])));
        assert_eq!(v["monitores"], json!([{"salida": "eDP-1", "activo": 2, "de": 1, "a": 5}]));
        assert_eq!(v["espacios"][0]["ventanas"][0], json!({"id": 7, "app": "kitty", "clase": "kitty", "instancia": "kitty", "titulo": "~", "atencion": true}));
        assert_eq!((&v["espacios"][0]["ultima"], &v["espacios"][1]["ultima"]), (&json!(0), &json!(-1)));
    }
}
