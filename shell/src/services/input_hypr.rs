//! Ajustes → Teclado y touchpad, and the workspace swipe, on Hyprland.
//!
//! Same rules as on X11 (`input.rs`): at start and after a Hyprland config
//! reload only the values the user chose are applied; a value that changes
//! in Ajustes is applied at once. Everything goes through
//! `hyprctl eval 'hl.config({ input = { ... } })'` (Hyprland 0.57's Lua
//! config) and lives until the next reload: the Hyprland config files are
//! never written, and what our session's `user.lua` sets stays as it is there
//! (`hyprland::apply`). Older Hyprland releases are left alone (logged once).
//!
//! - Layouts: `kb_layout` / `kb_variant`, empty list = keep Hyprland's.
//! - Switch shortcut: the XKB `grp:` toggle in `kb_options`, only when the
//!   user chose one. Super+Space is the session's bind
//!   (`nosbar keyboard next`) or the user's own `grp:win_space_toggle`,
//!   which is kept; it is never added (with the bind it would switch twice).
//! - Repeat: `repeat_delay` / `repeat_rate`.
//! - Touchpad: `touchpad.tap_to_click` and `touchpad.natural_scroll` (every
//!   touchpad), pointer speed with `hl.device` per touchpad (Hyprland's
//!   global `sensitivity` would move mice too).
//! - Swipes (Ajustes → Workspaces): Hyprland's 3-finger horizontal
//!   `workspace` gesture is added or unset, and the sensitivity becomes
//!   `gestures.workspace_swipe_distance` (300 / sensitivity, 300 being
//!   Hyprland's default). A gesture already in the user's config is used as
//!   it is: the same one is not said, and one that covers it makes the add
//!   fail as "overshadowed". It follows the
//!   fingers and goes to the next workspace of the monitor that exists, so the
//!   empty ones are skipped (unless a rule makes them `persistent`), and past
//!   the last one there is a new one; Ajustes → Saltar workspaces vacíos off
//!   counts them (`workspace_swipe_use_r`).

use super::hyprland::{self, Syntax};
use super::input::{self, Cmd, Config, Plan};
use serde_json::{json, Value};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Receiver;
use std::thread;
use std::time::Duration;

const SUPER_SPACE: &str = "grp:win_space_toggle";

/// Hyprland's default `gestures:workspace_swipe_distance`.
pub const SWIPE_DISTANCE: f64 = 300.0;

/// `kb_options` with the switch of Ajustes: every `grp:` toggle out, the
/// chosen one in; Super+Space keeps the user's own toggle if it is there.
pub fn merge_options(current: &str, switch: &str) -> String {
    let keep = switch == "super_space" && current.split(',').any(|o| o.trim() == SUPER_SPACE);
    let mut out = input::merge_options(current, switch);
    if keep {
        if !out.is_empty() {
            out.push(',');
        }
        out.push_str(SUPER_SPACE);
    }
    out
}

/// What the `input` table gets.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Input {
    /// (kb_layout, kb_variant).
    pub layouts: Option<(String, String)>,
    pub options: Option<String>,
    /// (delay ms, rate per s).
    pub repeat: Option<(u32, u32)>,
    pub tap: Option<bool>,
    pub natural: Option<bool>,
    /// The switch moved but the live `kb_options` couldn't be read: they're
    /// left alone (never rewritten from an empty list) and retried.
    pub options_unread: bool,
}

impl Input {
    /// What to set going from `old` to `c` (`old` None: start or reload,
    /// only what the user chose). `options` gives the live `kb_options`
    /// (None if they can't be read), read only when the switch is applied.
    pub fn new(old: Option<&Config>, c: &Config, options: impl FnOnce() -> Option<String>) -> Self {
        let plan = Plan::diff(old, c);
        let (layouts, switch) = match old {
            None => (c.layouts.user, c.switch.user),
            Some(o) => (o.layouts.value != c.layouts.value, o.switch.value != c.switch.value),
        };
        let list = input::split_layouts(&c.layouts.value);
        let live = if switch { options() } else { None };
        Self {
            layouts: (layouts && !list.is_empty()).then(|| input::layout_variant(&list)),
            options: live.as_deref().map(|o| merge_options(o, &c.switch.value)),
            options_unread: switch && live.is_none(),
            repeat: if plan.repeat { input::repeat_preset(&c.repeat.value) } else { None },
            tap: plan.tap.then_some(c.tap.value),
            natural: plan.natural.then_some(c.natural.value),
        }
    }

    /// `hl.config({ input = { ... } })`, None when there is nothing to set.
    pub fn lua(&self) -> Option<String> {
        let mut fields = Vec::new();
        if let Some((layout, variant)) = &self.layouts {
            fields.push(format!("kb_layout = {}", hyprland::lua_string(layout)));
            fields.push(format!("kb_variant = {}", hyprland::lua_string(variant)));
        }
        if let Some(options) = &self.options {
            fields.push(format!("kb_options = {}", hyprland::lua_string(options)));
        }
        if let Some((delay, rate)) = self.repeat {
            fields.push(format!("repeat_delay = {delay}"));
            fields.push(format!("repeat_rate = {rate}"));
        }
        let mut touchpad = Vec::new();
        if let Some(on) = self.tap {
            touchpad.push(format!("tap_to_click = {on}"));
        }
        if let Some(on) = self.natural {
            touchpad.push(format!("natural_scroll = {on}"));
        }
        if !touchpad.is_empty() {
            fields.push(format!("touchpad = {{ {} }}", touchpad.join(", ")));
        }
        (!fields.is_empty()).then(|| format!("hl.config({{ input = {{ {} }} }})", fields.join(", ")))
    }
}

/// Pointer speed of one touchpad, -1..1.
pub fn device_lua(name: &str, speed: f64) -> String {
    let speed = if speed.is_finite() { speed.clamp(-1.0, 1.0) } else { 0.0 };
    format!("hl.device({{ name = {}, sensitivity = {speed} }})", hyprland::lua_string(name))
}

pub fn gesture_lua(on: bool) -> String {
    let action = if on { "workspace" } else { "unset" };
    format!(
        r#"hl.gesture({{ fingers = {}, direction = "horizontal", action = "{action}" }})"#,
        super::gestures::FINGERS
    )
}

/// Swipe distance for a sensitivity (2.0 needs half of Hyprland's default).
pub fn swipe_distance(sensitivity: f64) -> u32 {
    let s = if sensitivity.is_finite() { sensitivity.clamp(0.25, 4.0) } else { 1.0 };
    (SWIPE_DISTANCE / s).round() as u32
}

pub fn distance_lua(sensitivity: f64) -> String {
    format!("hl.config({{ gestures = {{ workspace_swipe_distance = {} }} }})", swipe_distance(sensitivity))
}

fn empty_lua(skip: bool) -> String {
    format!("hl.config({{ gestures = {{ workspace_swipe_use_r = {} }} }})", !skip)
}

/// Ajustes → Workspaces → Saltar workspaces vacíos, and whether the worker
/// already told Hyprland about the swipes.
static SKIP: AtomicBool = AtomicBool::new(true);
static TOLD: AtomicBool = AtomicBool::new(false);

pub fn set_skip_empty(on: bool) {
    if SKIP.swap(on, Ordering::AcqRel) != on && TOLD.load(Ordering::Acquire) {
        thread::spawn(|| log(eval(&empty_lua(SKIP.load(Ordering::Acquire)))));
    }
}

/// Touchpads among Hyprland's pointer devices (`j/devices` → `mice`).
pub fn touchpads(devices: &Value) -> Vec<String> {
    devices["mice"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or(&[])
        .iter()
        .filter_map(|m| m["name"].as_str())
        .filter(|n| n.to_ascii_lowercase().contains("touchpad"))
        .map(str::to_owned)
        .collect()
}

fn eval(lua: &str) -> Result<(), String> {
    hyprland::apply(lua)
}

fn option(name: &str) -> Option<Value> {
    hyprland::query::<Value>(&format!("getoption {name}")).ok()
}

/// A string option of `getoption`; Hyprland shows an empty one as "[[EMPTY]]".
pub fn option_str(v: &Value) -> Option<String> {
    let s = v["str"].as_str()?;
    Some(if s == "[[EMPTY]]" { String::new() } else { s.to_owned() })
}

fn option_bool(name: &str) -> Option<bool> {
    let v = option(name)?;
    v["bool"].as_bool().or_else(|| v["int"].as_i64().map(|i| i != 0))
}

fn option_int(name: &str) -> Option<i64> {
    option(name)?["int"].as_i64()
}

/// The `input` topic as on X11: live repeat and the first touchpad.
fn state(speed: Option<f64>) -> Value {
    let devices: Value = hyprland::query("devices").unwrap_or_default();
    let touchpad = touchpads(&devices).into_iter().next().map(|name| {
        json!({
            "name": name,
            "tap": option_bool("input:touchpad:tap-to-click"),
            "natural": option_bool("input:touchpad:natural_scroll"),
            // Hyprland doesn't report a device's sensitivity: the last one set.
            "speed": speed,
        })
    });
    let repeat = option_int("input:repeat_delay").zip(option_int("input:repeat_rate")).map(|(d, r)| {
        let (d, r) = (d.max(0) as u32, r.max(0) as u32);
        json!({"delay": d, "rate": r, "preset": input::nearest_repeat(d, r)})
    });
    json!({"touchpad": touchpad, "repeat": repeat})
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Swipes {
    on: bool,
    sensitivity: f64,
}

#[derive(Default)]
struct Worker {
    current: Option<Config>,
    swipes: Option<Swipes>,
    /// Speed last set on the touchpads, for the topic.
    speed: Option<f64>,
    /// Tries left to merge the switch into `kb_options` that couldn't be read.
    options_retries: u8,
}

/// Tries left for the layout switch after applying `input`: a fresh wait
/// when its `kb_options` couldn't be read or the write failed (`wrote`),
/// none once they're written, and otherwise the pending ones stay (a
/// touchpad change doesn't drop a switch still waiting to be merged).
fn retries_after(input: &Input, pending: u8, wrote: bool) -> u8 {
    if input.options_unread || (input.options.is_some() && !wrote) {
        5
    } else if input.options.is_some() {
        0
    } else {
        pending
    }
}

fn live_options() -> Option<String> {
    option("input:kb_options").as_ref().and_then(option_str)
}

impl Worker {
    /// `old` None: start or reload (only what the user chose).
    fn apply(&mut self, old: Option<&Config>, c: &Config) {
        let input = Input::new(old, c, live_options);
        let mut wrote = true;
        if let Some(lua) = input.lua() {
            let r = eval(&lua);
            wrote = r.is_ok();
            log(r);
        }
        if input.options_unread {
            eprintln!("nosbar: input: Hyprland: kb_options unreadable, the layout switch waits");
        }
        self.options_retries = retries_after(&input, self.options_retries, wrote);
        if Plan::diff(old, c).speed {
            let devices: Value = hyprland::query("devices").unwrap_or_default();
            for name in touchpads(&devices) {
                log(eval(&device_lua(&name, c.speed.value)));
            }
            self.speed = Some(c.speed.value);
        }
    }

    /// `old` None: start or reload. The gesture follows the setting (on by
    /// default, as the X11 swipes); the distance only once it moved off 1.0.
    fn swipes(&mut self, old: Option<Swipes>, new: Swipes) {
        if old.map(|o| o.on) != Some(new.on) {
            match eval(&gesture_lua(new.on)) {
                // Already in the user's config (on) or not there at all (off).
                Err(e) if e.contains("overshadowed") || e.contains("non-existent") => {}
                r => log(r),
            }
        }
        if old.is_none() {
            TOLD.store(true, Ordering::Release);
            log(eval(&empty_lua(SKIP.load(Ordering::Acquire))));
        }
        let moved = match old {
            None => new.sensitivity != 1.0,
            Some(o) => o.sensitivity != new.sensitivity,
        };
        if moved {
            log(eval(&distance_lua(new.sensitivity)));
        }
    }

    /// The switch again, now that `kb_options` may be readable.
    fn retry_options(&mut self) {
        let Some(c) = &self.current else {
            self.options_retries = 0;
            return;
        };
        self.options_retries = self.options_retries.saturating_sub(1);
        if let Some(live) = live_options() {
            let lua = format!(
                "hl.config({{ input = {{ kb_options = {} }} }})",
                hyprland::lua_string(&merge_options(&live, &c.switch.value))
            );
            match eval(&lua) {
                Ok(()) => self.options_retries = 0,
                // Still pending: the next try reads and merges again.
                Err(e) => log(Err(e)),
            }
        } else if self.options_retries == 0 {
            eprintln!("nosbar: input: Hyprland: kb_options still unreadable, layout switch not set");
        }
    }

    fn handle(&mut self, cmd: Cmd) {
        match cmd {
            Cmd::Configure(c) => {
                self.apply(self.current.clone().as_ref(), &c);
                self.current = Some(c);
            }
            Cmd::Gestures(on, sensitivity) => {
                let new = Swipes { on, sensitivity };
                self.swipes(self.swipes, new);
                self.swipes = Some(new);
            }
            Cmd::Reapply(_) => {
                // A reload went back to the config files: the user's choices again.
                if let Some(c) = self.current.clone() {
                    self.apply(None, &c);
                }
                if let Some(s) = self.swipes {
                    self.swipes(None, s);
                }
            }
        }
    }
}

fn log(r: Result<(), String>) {
    if let Err(e) = r {
        eprintln!("nosbar: input: Hyprland: {e}");
    }
}

pub(super) fn publish(speed: Option<f64>) {
    crate::bus::publish("input", &state(speed));
}

pub(super) fn worker(rx: Receiver<Cmd>) {
    // The compositor may still be starting when the bar is.
    let mut syntax = hyprland::syntax();
    for _ in 0..20 {
        if syntax.is_ok() {
            break;
        }
        thread::sleep(Duration::from_millis(500));
        syntax = hyprland::syntax();
    }
    match syntax {
        Ok(Syntax::Lua) => {}
        Ok(Syntax::Classic) => {
            return eprintln!("nosbar: input: keyboard and touchpad settings need Hyprland 0.57 or newer");
        }
        Err(e) => return eprintln!("nosbar: input: Hyprland: {e}"),
    }
    let mut w = Worker::default();
    publish(None);
    loop {
        let cmd = if w.options_retries > 0 {
            match rx.recv_timeout(Duration::from_secs(2)) {
                Ok(cmd) => cmd,
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                    w.retry_options();
                    continue;
                }
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => return,
            }
        } else {
            match rx.recv() {
                Ok(cmd) => cmd,
                Err(_) => return,
            }
        };
        let reload = matches!(cmd, Cmd::Reapply(_));
        if reload {
            // Let the reload settle and fold bursts.
            thread::sleep(Duration::from_millis(300));
            while let Ok(next) = rx.try_recv() {
                if !matches!(next, Cmd::Reapply(_)) {
                    w.handle(next);
                }
            }
        }
        w.handle(cmd);
        publish(w.speed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::input::Item;

    fn cfg() -> Config {
        Config {
            layouts: Item::new(String::new(), false),
            switch: Item::new("super_space".into(), false),
            repeat: Item::new("normal".into(), false),
            tap: Item::new(true, false),
            natural: Item::new(false, false),
            speed: Item::new(0.0, false),
        }
    }

    #[test]
    fn skipping_the_empty_ones_is_an_option_of_the_swipe() {
        assert_eq!(empty_lua(true), "hl.config({ gestures = { workspace_swipe_use_r = false } })");
        assert_eq!(empty_lua(false), "hl.config({ gestures = { workspace_swipe_use_r = true } })");
    }

    #[test]
    fn defaults_touch_nothing() {
        let c = cfg();
        assert_eq!(Input::new(None, &c, || unreachable!()).lua(), None);
    }

    #[test]
    fn user_values_become_one_input_table() {
        let mut c = cfg();
        c.layouts = Item::new("us(intl), latam".into(), true);
        c.repeat = Item::new("fast".into(), true);
        c.natural = Item::new(true, true);
        let lua = Input::new(None, &c, || unreachable!()).lua().unwrap();
        assert_eq!(
            lua,
            r#"hl.config({ input = { kb_layout = "us,latam", kb_variant = "intl,", repeat_delay = 300, repeat_rate = 40, touchpad = { natural_scroll = true } } })"#
        );
    }

    #[test]
    fn a_change_sets_only_what_moved() {
        let old = cfg();
        let mut new = cfg();
        new.tap = Item::new(false, true);
        let lua = Input::new(Some(&old), &new, || unreachable!()).lua().unwrap();
        assert_eq!(lua, "hl.config({ input = { touchpad = { tap_to_click = false } } })");
        // Switch only: kb_options, the chosen layouts stay as they are.
        let mut old = cfg();
        old.layouts = Item::new("us,latam".into(), true);
        let mut sw = old.clone();
        sw.switch = Item::new("alt_shift".into(), true);
        let lua = Input::new(Some(&old), &sw, || Some("caps:escape,grp:win_space_toggle".into())).lua().unwrap();
        assert_eq!(lua, r#"hl.config({ input = { kb_options = "caps:escape,grp:alt_shift_toggle" } })"#);
        // At start a chosen switch is applied too.
        let lua = Input::new(None, &sw, || Some(String::new())).lua().unwrap();
        assert!(lua.contains(r#"kb_layout = "us,latam""#) && lua.contains(r#"kb_options = "grp:alt_shift_toggle""#));
        // kb_options that can't be read are never rewritten from nothing.
        let unread = Input::new(Some(&old), &sw, || None);
        assert!(unread.options_unread && unread.options.is_none());
        assert_eq!(unread.lua(), None);
        let unread = Input::new(None, &sw, || None);
        assert!(unread.options_unread);
        assert!(!unread.lua().unwrap().contains("kb_options"));
    }

    #[test]
    fn a_touchpad_change_keeps_the_switch_waiting() {
        let old = cfg();
        let mut sw = cfg();
        sw.switch = Item::new("alt_shift".into(), true);
        // The switch moved but kb_options can't be read: it waits.
        let pending = retries_after(&Input::new(Some(&old), &sw, || None), 0, true);
        assert_eq!(pending, 5);
        // Then only the touchpad changes: the switch still waits.
        let mut tap = sw.clone();
        tap.tap = Item::new(false, true);
        assert_eq!(retries_after(&Input::new(Some(&sw), &tap, || unreachable!()), pending - 1, true), 4);
        // Another switch, written: nothing left to retry.
        let mut other = tap.clone();
        other.switch = Item::new("caps".into(), true);
        assert_eq!(retries_after(&Input::new(Some(&tap), &other, || Some(String::new())), 4, true), 0);
        // Read but the write failed: it's tried again.
        assert_eq!(retries_after(&Input::new(Some(&tap), &other, || Some(String::new())), 0, false), 5);
    }

    #[test]
    fn super_space_keeps_the_users_toggle_and_never_adds_it() {
        assert_eq!(merge_options("grp:win_space_toggle", "super_space"), "grp:win_space_toggle");
        assert_eq!(merge_options("caps:escape,grp:alt_shift_toggle", "super_space"), "caps:escape");
        assert_eq!(merge_options("", "super_space"), "");
        assert_eq!(merge_options("grp:win_space_toggle", "caps"), "grp:caps_toggle");
    }

    #[test]
    fn layout_names_are_lua_data() {
        let mut c = cfg();
        c.switch = Item::new("caps".into(), true);
        let lua = Input::new(None, &c, || Some("x\"); os.exit(".into())).lua().unwrap();
        assert!(lua.contains(r#"kb_options = "x\"); os.exit(,grp:caps_toggle""#), "{lua}");
        assert_eq!(
            device_lua("acme0001:00-0000:0001-touchpad", 2.0),
            r#"hl.device({ name = "acme0001:00-0000:0001-touchpad", sensitivity = 1 })"#
        );
    }

    #[test]
    fn swipe_gesture_and_distance() {
        assert_eq!(gesture_lua(true), r#"hl.gesture({ fingers = 3, direction = "horizontal", action = "workspace" })"#);
        assert_eq!(gesture_lua(false), r#"hl.gesture({ fingers = 3, direction = "horizontal", action = "unset" })"#);
        assert_eq!(swipe_distance(1.0), 300);
        assert_eq!(swipe_distance(2.0), 150);
        assert_eq!(swipe_distance(0.5), 600);
        assert_eq!(distance_lua(1.5), "hl.config({ gestures = { workspace_swipe_distance = 200 } })");
    }

    #[test]
    fn empty_options_read_as_empty() {
        assert_eq!(option_str(&json!({"option": "input:kb_options", "str": "[[EMPTY]]", "set": false})).unwrap(), "");
        assert_eq!(option_str(&json!({"str": "grp:win_space_toggle"})).unwrap(), "grp:win_space_toggle");
        assert_eq!(option_str(&json!({"int": 3})), None);
    }

    #[test]
    fn touchpads_by_name() {
        let devices = json!({"mice": [
            {"name": "acme0001:00-0000:0001-touchpad"},
            {"name": "logitech-usb-receiver"},
            {"name": "ELAN Touchpad"}
        ]});
        assert_eq!(touchpads(&devices), ["acme0001:00-0000:0001-touchpad", "ELAN Touchpad"]);
        assert!(touchpads(&json!({})).is_empty());
    }
}
