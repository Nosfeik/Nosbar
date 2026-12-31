//! Keyboard and touchpad (Ajustes → Teclado y touchpad).
//!
//! - Layouts and the switch shortcut: `setxkbmap` live (the `keyboard`
//!   service follows `_XKB_RULES_NAMES` by itself). A change made in Ajustes
//!   is also saved with `localectl --no-ask-password --no-convert set-x11-keymap` so the
//!   X server starts with it; without polkit permission that step is skipped
//!   and logged. Super+Space (i3 → `nosbar keyboard next`) always works;
//!   the other shortcuts are XKB `grp:` options on top of it.
//! - Key repeat: `xset r rate DELAY RATE` presets.
//! - Touchpad: libinput properties through XInput 2 on our own connection
//!   (tap, natural scroll, pointer speed). Swipe gestures stay in
//!   `gestures.rs` (the Workspaces settings).
//!
//! Nothing is touched while a setting keeps its default: at start, after an
//! i3 reload (the profile's `exec_always xset/xinput` run again) and when a
//! keyboard or touchpad is plugged in, only the values the user chose are
//! applied again. A value that changes in Ajustes (including a reset) is
//! applied at once.
//!
//! Topics: `input` (live touchpad and repeat values) and `shortcuts` (the
//! i3 `bindsym` list, read from the running i3 at start and after reloads).

use serde_json::{json, Value};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Mutex, OnceLock};
use std::thread;
use std::time::Duration;
use x11rb::connection::Connection;
use x11rb::protocol::xinput::{self, ConnectionExt as _};
use x11rb::protocol::xkb::{self, ConnectionExt as _};
use x11rb::protocol::xproto::{ConnectionExt as _, PropMode};
use x11rb::protocol::Event;
use x11rb::rust_connection::RustConnection;

// ---------------------------------------------------------------- layouts

/// XKB keeps at most four groups.
pub const MAX_LAYOUTS: usize = 4;

/// Offered in "Agregar": (code, Spanish name, English name).
pub const LAYOUT_CHOICES: &[(&str, &str, &str)] = &[
    ("us", "Inglés (EE. UU.)", "English (US)"),
    ("latam", "Español (Latinoamérica)", "Spanish (Latin American)"),
    ("es", "Español (España)", "Spanish (Spain)"),
    ("us(intl)", "Inglés internacional", "English (intl., dead keys)"),
    ("gb", "Inglés (Reino Unido)", "English (UK)"),
    ("de", "Alemán", "German"),
    ("fr", "Francés", "French"),
    ("it", "Italiano", "Italian"),
    ("pt", "Portugués", "Portuguese"),
    ("br", "Portugués (Brasil)", "Portuguese (Brazil)"),
    ("ru", "Ruso", "Russian"),
];

/// The layout's name in the language of now.
pub fn layout_name(code: &str) -> String {
    LAYOUT_CHOICES
        .iter()
        .find(|c| c.0 == code)
        .map_or_else(|| code.to_uppercase(), |c| crate::settings::tr(c.1, c.2).to_owned())
}

fn ident(s: &str, max: usize) -> bool {
    !s.is_empty() && s.len() <= max && s.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-'))
}

/// "us", "latam" or "us(intl)".
pub fn valid_layout(code: &str) -> bool {
    match code.split_once('(') {
        None => ident(code, 16),
        Some((base, rest)) => ident(base, 16) && rest.strip_suffix(')').is_some_and(|v| ident(v, 32)),
    }
}

/// `keyboard.layouts` ("us, latam") as a clean list: valid codes, no
/// duplicates, at most MAX_LAYOUTS.
pub fn split_layouts(s: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for code in s.split(',').map(str::trim) {
        if valid_layout(code) && !out.iter().any(|c| c == code) && out.len() < MAX_LAYOUTS {
            out.push(code.to_owned());
        }
    }
    out
}

pub fn join_layouts(list: &[String]) -> String {
    list.join(",")
}

/// setxkbmap's -layout and -variant: "us(intl),latam" → ("us,latam", "intl,").
pub fn layout_variant(list: &[String]) -> (String, String) {
    let (l, v): (Vec<&str>, Vec<&str>) = list
        .iter()
        .map(|c| match c.split_once('(') {
            Some((base, var)) => (base, var.trim_end_matches(')')),
            None => (c.as_str(), ""),
        })
        .unzip();
    // (xkbcommon panics on a NUL.)
    (l.join(",").replace('\0', ""), v.join(",").replace('\0', ""))
}

/// The other way: `_XKB_RULES_NAMES` layouts and variants as list entries.
pub fn from_layout_variant(layouts: &str, variants: &str) -> Vec<String> {
    let vars: Vec<&str> = variants.split(',').map(str::trim).collect();
    layouts
        .split(',')
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .enumerate()
        .map(|(i, l)| match vars.get(i).filter(|v| !v.is_empty()) {
            Some(v) => format!("{l}({v})"),
            None => l.to_owned(),
        })
        .collect()
}

pub fn layouts_remove(list: &[String], i: usize) -> Vec<String> {
    let mut out = list.to_vec();
    if out.len() > 1 && i < out.len() {
        out.remove(i);
    }
    out
}

/// Move entry `i` one place to the front (the first layout is the default).
pub fn layouts_raise(list: &[String], i: usize) -> Vec<String> {
    let mut out = list.to_vec();
    if i > 0 && i < out.len() {
        out.swap(i - 1, i);
    }
    out
}

pub fn layouts_add(list: &[String], code: &str) -> Vec<String> {
    let mut out = list.to_vec();
    if valid_layout(code) && !out.iter().any(|c| c == code) && out.len() < MAX_LAYOUTS {
        out.push(code.to_owned());
    }
    out
}

/// Switch shortcuts: (setting value, XKB option, Spanish, English).
/// Super+Space is i3's own bind and needs no option.
pub const SWITCHES: &[(&str, Option<&str>, &str, &str)] = &[
    ("super_space", None, "Super+Espacio", "Super+Space"),
    ("alt_shift", Some("grp:alt_shift_toggle"), "Alt+Shift", "Alt+Shift"),
    ("ctrl_shift", Some("grp:ctrl_shift_toggle"), "Ctrl+Shift", "Ctrl+Shift"),
    ("caps", Some("grp:caps_toggle"), "Bloq Mayús", "Caps Lock"),
];

/// Current XKB options with our switch: drop every `grp:` toggle, add one.
pub fn merge_options(current: &str, switch: &str) -> String {
    let mut opts: Vec<&str> = current
        .split(',')
        .map(str::trim)
        .filter(|o| !o.is_empty() && !o.starts_with("grp:"))
        .collect();
    if let Some(opt) = SWITCHES.iter().find(|s| s.0 == switch).and_then(|s| s.1) {
        opts.push(opt);
    }
    opts.join(",")
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct XkbQuery {
    pub model: String,
    pub layout: String,
    pub variant: String,
    pub options: String,
}

/// `setxkbmap -query` output.
pub fn parse_query(text: &str) -> XkbQuery {
    let mut q = XkbQuery::default();
    for line in text.lines() {
        let Some((k, v)) = line.split_once(':') else { continue };
        let v = v.trim().to_owned();
        match k.trim() {
            "model" => q.model = v,
            "layout" => q.layout = v,
            "variant" => q.variant = v,
            "options" => q.options = v,
            _ => {}
        }
    }
    q
}

// ---------------------------------------------------------------- repeat

/// Key repeat presets: (setting value, delay ms, rate per s, Spanish, English).
/// "normal" is what the laptop profile and Hyprland use.
pub const REPEATS: &[(&str, u32, u32, &str, &str)] = &[
    ("slow", 600, 20, "Lenta", "Slow"),
    ("normal", 400, 30, "Normal", "Normal"),
    ("fast", 300, 40, "Rápida", "Fast"),
    ("very_fast", 220, 50, "Muy rápida", "Very fast"),
];

pub fn repeat_preset(name: &str) -> Option<(u32, u32)> {
    REPEATS.iter().find(|r| r.0 == name).map(|r| (r.1, r.2))
}

/// The preset closest to a live delay/rate (for the UI before any choice).
pub fn nearest_repeat(delay: u32, rate: u32) -> &'static str {
    REPEATS
        .iter()
        .min_by_key(|r| r.1.abs_diff(delay).saturating_add(r.2.abs_diff(rate).saturating_mul(10)))
        .map_or("normal", |r| r.0)
}

// ---------------------------------------------------------------- config

/// A setting's value and whether the user chose it (vs. a default).
#[derive(Clone, Debug, PartialEq)]
pub struct Item<T> {
    pub value: T,
    pub user: bool,
}

impl<T> Item<T> {
    pub fn new(value: T, user: bool) -> Self {
        Self { value, user }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Config {
    /// Empty = keep whatever X has.
    pub layouts: Item<String>,
    pub switch: Item<String>,
    pub repeat: Item<String>,
    pub tap: Item<bool>,
    pub natural: Item<bool>,
    /// libinput Accel Speed, -1..1.
    pub speed: Item<f64>,
}

/// What to (re)apply.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Plan {
    pub xkb: bool,
    pub repeat: bool,
    pub tap: bool,
    pub natural: bool,
    pub speed: bool,
}

impl Plan {
    /// Start, i3 reload, hotplug: only what the user chose.
    pub fn user(c: &Config) -> Self {
        Self {
            xkb: (c.layouts.user && !c.layouts.value.trim().is_empty()) || c.switch.user,
            repeat: c.repeat.user,
            tap: c.tap.user,
            natural: c.natural.user,
            speed: c.speed.user,
        }
    }

    /// A settings change: what differs (first time = `user`).
    pub fn diff(old: Option<&Config>, new: &Config) -> Self {
        let Some(old) = old else { return Self::user(new) };
        Self {
            xkb: old.layouts.value != new.layouts.value || old.switch.value != new.switch.value,
            repeat: old.repeat.value != new.repeat.value,
            tap: old.tap.value != new.tap.value,
            natural: old.natural.value != new.natural.value,
            speed: old.speed.value != new.speed.value,
        }
    }

    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    fn touchpad(&self) -> bool {
        self.tap || self.natural || self.speed
    }
}

// ---------------------------------------------------------------- shortcuts

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Binding {
    pub keys: String,
    pub command: String,
    /// i3 mode ("default" outside `mode` blocks).
    pub mode: String,
    /// The i3 command as written (variables replaced), to run it through IPC.
    pub raw: String,
    /// `--release`: i3 runs it when the key goes up.
    pub release: bool,
    /// Modifiers and key, for `shortcut_for`. None if a word is unknown.
    pub combo: Option<Combo>,
}

/// Core X modifier bits (Shift 0x01, Control 0x04, Mod1-5 0x08-0x80), Lock
/// and Mod2 (NumLock) left out as i3 does, plus the key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Combo {
    pub mods: u16,
    pub key: ComboKey,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ComboKey {
    /// `bindsym`: the keysym, lower case for letters (level 1 of the key).
    Sym(u32),
    /// `bindcode`.
    Code(u8),
}

/// Modifier bits i3 ignores: Lock and Mod2 (NumLock).
const IGNORED_MODS: u16 = 0x02 | 0x10;

fn combo(keys: &str, code: bool) -> Option<Combo> {
    let mut mods = 0u16;
    let mut words: Vec<&str> = keys.split('+').filter(|w| !w.is_empty()).collect();
    let last = words.pop()?;
    for w in words {
        mods |= match w.to_ascii_lowercase().as_str() {
            "shift" => 0x01,
            "lock" => 0,
            "control" | "ctrl" => 0x04,
            "mod1" => 0x08,
            "mod2" => 0,
            "mod3" => 0x20,
            "mod4" => 0x40,
            "mod5" => 0x80,
            _ => return None,
        };
    }
    let key = if code {
        ComboKey::Code(last.parse().ok()?)
    } else {
        let sym = xkbcommon::xkb::keysym_from_name(&last.replace('\0', ""), xkbcommon::xkb::KEYSYM_CASE_INSENSITIVE);
        if sym.raw() == 0 {
            return None;
        }
        ComboKey::Sym(sym.raw())
    };
    Some(Combo { mods, key })
}

/// A key going down or up in a bar popup that holds the keyboard.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct KeyEvent {
    /// Level-1 keysym of the key (what `bindsym` names).
    pub sym: u32,
    pub code: u8,
    /// Core modifier state of the event.
    pub mods: u16,
    pub release: bool,
    /// A text field of the popup has the focus.
    pub typing: bool,
}

/// A combo that would type in a text field: a printable key with no
/// modifier other than Shift (AltGr's Mod5 counts as a real modifier).
fn types_text(c: Combo) -> bool {
    let printable = match c.key {
        ComboKey::Sym(sym) => {
            let ch = xkbcommon::xkb::keysym_to_utf32(xkbcommon::xkb::Keysym::new(sym));
            ch != 0 && !char::from_u32(ch).is_some_and(char::is_control)
        }
        // Unknown without the keymap: treat it as a character key.
        ComboKey::Code(_) => true,
    };
    printable && c.mods & !0x01 == 0
}

/// The i3 command bound to `ev` in the default mode, as i3 would run it.
pub fn shortcut_for<'a>(bindings: &'a [Binding], ev: &KeyEvent) -> Option<&'a str> {
    let mods = ev.mods & 0xff & !IGNORED_MODS;
    bindings
        .iter()
        .filter(|b| b.mode == "default" && b.release == ev.release)
        .filter(|b| !ev.typing || b.combo.is_some_and(|c| !types_text(c)))
        .find(|b| {
            b.combo.is_some_and(|c| {
                c.mods == mods
                    && match c.key {
                        ComboKey::Sym(sym) => sym == ev.sym,
                        ComboKey::Code(code) => code == ev.code,
                    }
            })
        })
        .map(|b| b.raw.as_str())
}

/// `$mod+Shift+q` → "Super+Shift+Q".
pub fn pretty_keys(keys: &str) -> String {
    keys.split('+')
        .filter(|k| !k.is_empty())
        .map(|k| match k {
            "Mod4" | "Super_L" | "Super" => "Super".to_owned(),
            "Mod1" | "Alt" => "Alt".to_owned(),
            "Control" | "Ctrl" | "control" | "ctrl" => "Ctrl".to_owned(),
            "Shift" | "shift" => "Shift".to_owned(),
            "Return" => "Enter".to_owned(),
            "space" => "Space".to_owned(),
            "Escape" => "Esc".to_owned(),
            "Print" => "Impr Pant".to_owned(),
            k if k.chars().count() == 1 => k.to_uppercase(),
            k => k.to_owned(),
        })
        .collect::<Vec<_>>()
        .join("+")
}

/// `exec --no-startup-id "foo; bar"` → `foo; bar`.
pub fn pretty_command(cmd: &str) -> String {
    let mut c = cmd.trim();
    if let Some(rest) = c.strip_prefix("exec ") {
        c = rest.trim_start();
        if let Some(rest) = c.strip_prefix("--no-startup-id") {
            c = rest.trim_start();
        }
        if c.len() >= 2 && ((c.starts_with('"') && c.ends_with('"')) || (c.starts_with('\'') && c.ends_with('\''))) {
            c = &c[1..c.len() - 1];
        }
    }
    c.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// `set $var value` lines of every file, longest names first for replacing.
fn variables(texts: &[&str]) -> Vec<(String, String)> {
    let mut vars: Vec<(String, String)> = Vec::new();
    for line in texts.iter().flat_map(|t| t.lines()) {
        let line = line.trim();
        let Some(rest) = line.strip_prefix("set ") else { continue };
        let rest = rest.trim_start();
        if !rest.starts_with('$') {
            continue;
        }
        let (name, value) = rest.split_once(char::is_whitespace).unwrap_or((rest, ""));
        vars.retain(|(n, _)| n != name);
        vars.push((name.to_owned(), value.trim().to_owned()));
    }
    vars.sort_by_key(|(n, _)| std::cmp::Reverse(n.len()));
    vars
}

fn substitute(s: &str, vars: &[(String, String)]) -> String {
    let mut out = s.to_owned();
    if out.contains('$') {
        for (name, value) in vars {
            out = out.replace(name.as_str(), value);
        }
    }
    out
}

/// Every `bindsym` / `bindcode` of i3 config files, with `set $var`
/// replaced and `mode` blocks tracked. Line continuations (`\`) are joined.
pub fn parse_bindings(texts: &[&str]) -> Vec<Binding> {
    let vars = variables(texts);
    let mut out = Vec::new();
    for text in texts {
        let mut mode = String::from("default");
        let mut pending = String::new();
        for raw in text.lines() {
            let raw = raw.trim_end();
            if let Some(cont) = raw.strip_suffix('\\') {
                pending.push_str(cont);
                pending.push(' ');
                continue;
            }
            pending.push_str(raw);
            let line = std::mem::take(&mut pending);
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            if line == "}" {
                mode = "default".into();
                continue;
            }
            if let Some(rest) = line.strip_prefix("mode ") {
                if let Some(name) = rest.trim_end().strip_suffix('{') {
                    let name = name
                        .split_whitespace()
                        .filter(|w| !w.starts_with("--"))
                        .collect::<Vec<_>>()
                        .join(" ");
                    mode = substitute(name.trim_matches('"'), &vars);
                    continue;
                }
            }
            let (kind, rest) = match line.split_once(char::is_whitespace) {
                Some((k @ ("bindsym" | "bindcode"), r)) => (k, r),
                _ => continue,
            };
            let mut words = rest.split_whitespace().peekable();
            let mut release = false;
            while let Some(flag) = words.next_if(|w| w.starts_with("--")) {
                release |= flag == "--release";
            }
            let Some(keys) = words.next() else { continue };
            let command = words.collect::<Vec<_>>().join(" ");
            if command.is_empty() {
                continue;
            }
            let keys = substitute(keys, &vars);
            let combo = combo(&keys, kind == "bindcode");
            let keys = if kind == "bindcode" { format!("code {}", pretty_keys(&keys)) } else { pretty_keys(&keys) };
            let raw = substitute(&command, &vars);
            out.push(Binding {
                keys,
                command: pretty_command(&raw),
                mode: mode.clone(),
                raw,
                release,
                combo,
            });
        }
    }
    out
}

/// i3's GET_CONFIG reply: the main file plus `included_configs` (i3 ≥ 4.20).
pub fn bindings_from_reply(reply: &Value) -> Vec<Binding> {
    let main = reply["config"].as_str().unwrap_or("");
    let mut texts: Vec<&str> = vec![main];
    if let Some(inc) = reply["included_configs"].as_array() {
        // i3 lists the main file among the included ones too: skip it.
        texts.extend(inc.iter().filter_map(|c| c["raw_contents"].as_str()).filter(|t| *t != main));
    }
    parse_bindings(&texts)
}

/// Case and accent-insensitive search over keys, command and mode.
pub fn matches(b: &Value, query: &str) -> bool {
    let fold = |s: &str| {
        s.to_lowercase()
            .replace(['á', 'à'], "a")
            .replace('é', "e")
            .replace('í', "i")
            .replace('ó', "o")
            .replace('ú', "u")
    };
    let hay = fold(&format!(
        "{} {} {}",
        b["keys"].as_str().unwrap_or(""),
        b["command"].as_str().unwrap_or(""),
        b["mode"].as_str().unwrap_or("")
    ));
    fold(query).split_whitespace().all(|w| hay.contains(w))
}

/// What a key does as a shortcut (`Shortcuts::key`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Step {
    /// Not a shortcut: the popup uses it.
    Ignore,
    /// The press of a `--release` shortcut: keep it from the popup and wait.
    Pending,
    /// Run this i3 command.
    Run(String),
}

/// Key events of a popup as i3 would take them. A `--release` binding is
/// armed by its press (modifiers checked then) and runs when that key goes
/// up, even if the modifier went up first, as i3 does.
#[derive(Default)]
pub struct Shortcuts {
    armed: Option<(u8, String)>,
}

impl Shortcuts {
    pub fn key(&mut self, bindings: &[Binding], ev: &KeyEvent) -> Step {
        if ev.release {
            return match self.armed.take() {
                Some((code, cmd)) if code == ev.code => Step::Run(cmd),
                other => {
                    self.armed = other;
                    Step::Ignore
                }
            };
        }
        if let Some(cmd) = shortcut_for(bindings, ev) {
            return Step::Run(cmd.to_owned());
        }
        let on_release = KeyEvent { release: true, ..*ev };
        match shortcut_for(bindings, &on_release) {
            Some(cmd) => {
                self.armed = Some((ev.code, cmd.to_owned()));
                Step::Pending
            }
            None => Step::Ignore,
        }
    }

    /// `key` over the i3 config last read.
    pub fn key_live(&mut self, ev: &KeyEvent) -> Step {
        let list = SHORTCUTS.lock().unwrap_or_else(|e| e.into_inner());
        self.key(&list, ev)
    }
}

/// The i3 bindings last read, for `Shortcuts::key_live`.
static SHORTCUTS: std::sync::Mutex<Vec<Binding>> = std::sync::Mutex::new(Vec::new());

fn publish_shortcuts() {
    match super::i3::get_config() {
        Ok(reply) => {
            let bindings = bindings_from_reply(&reply);
            *SHORTCUTS.lock().unwrap_or_else(|e| e.into_inner()) = bindings.clone();
            let list: Vec<Value> = bindings
                .into_iter()
                .map(|b| json!({"keys": b.keys, "command": b.command, "mode": b.mode}))
                .collect();
            crate::bus::publish("shortcuts", &json!({"bindings": list}));
        }
        Err(e) => eprintln!("nosbar: input: i3 config: {e}"),
    }
}

// ---------------------------------------------------------------- X: touchpad and repeat

const ALL_DEVICES: u16 = 0; // XIAllDevices
const TAP: &[u8] = b"libinput Tapping Enabled";
const NATURAL: &[u8] = b"libinput Natural Scrolling Enabled";
const SPEED: &[u8] = b"libinput Accel Speed";

struct X {
    conn: RustConnection,
    tap: u32,
    natural: u32,
    speed: u32,
    float: u32,
    integer: u32,
}

impl X {
    fn connect() -> Result<Self, Box<dyn std::error::Error>> {
        let (conn, _) = x11rb::connect(None)?;
        conn.xinput_xi_query_version(2, 2)?.reply()?;
        conn.xkb_use_extension(1, 0)?.reply()?;
        let atom = |name: &[u8]| -> Result<u32, Box<dyn std::error::Error>> {
            Ok(conn.intern_atom(false, name)?.reply()?.atom)
        };
        let (tap, natural, speed, float) = (atom(TAP)?, atom(NATURAL)?, atom(SPEED)?, atom(b"FLOAT")?);
        Ok(Self { tap, natural, speed, float, integer: u32::from(x11rb::protocol::xproto::AtomEnum::INTEGER), conn })
    }

    /// Enabled slave pointers with libinput tapping: touchpads.
    fn touchpads(&self) -> Vec<(u16, String)> {
        let Ok(Ok(reply)) = self.conn.xinput_xi_query_device(ALL_DEVICES).map(|c| c.reply()) else {
            return Vec::new();
        };
        reply
            .infos
            .iter()
            .filter(|d| d.type_ == xinput::DeviceType::SLAVE_POINTER && d.enabled)
            .filter(|d| {
                self.conn
                    .xinput_xi_list_properties(d.deviceid)
                    .ok()
                    .and_then(|c| c.reply().ok())
                    .is_some_and(|p| p.properties.contains(&self.tap))
            })
            .map(|d| (d.deviceid, String::from_utf8_lossy(&d.name).into_owned()))
            .collect()
    }

    fn get(&self, dev: u16, prop: u32, ty: u32) -> Option<xinput::XIGetPropertyItems> {
        let r = self.conn.xinput_xi_get_property(dev, false, prop, ty, 0, 1).ok()?.reply().ok()?;
        (r.num_items > 0).then_some(r.items)
    }

    fn get_bool(&self, dev: u16, prop: u32) -> Option<bool> {
        match self.get(dev, prop, self.integer)? {
            xinput::XIGetPropertyItems::Data8(v) => v.first().map(|b| *b != 0),
            _ => None,
        }
    }

    fn get_float(&self, dev: u16, prop: u32) -> Option<f64> {
        match self.get(dev, prop, self.float)? {
            xinput::XIGetPropertyItems::Data32(v) => v.first().map(|b| f64::from(f32::from_bits(*b))),
            _ => None,
        }
    }

    fn set_bool(&self, dev: u16, prop: u32, on: bool) -> Result<(), String> {
        self.conn
            .xinput_xi_change_property(dev, PropMode::REPLACE, prop, self.integer, 1, &xinput::XIChangePropertyAux::Data8(vec![u8::from(on)]))
            .map_err(|e| e.to_string())?
            .check()
            .map_err(|e| e.to_string())
    }

    fn set_float(&self, dev: u16, prop: u32, v: f64) -> Result<(), String> {
        let bits = (v.clamp(-1.0, 1.0) as f32).to_bits();
        self.conn
            .xinput_xi_change_property(dev, PropMode::REPLACE, prop, self.float, 1, &xinput::XIChangePropertyAux::Data32(vec![bits]))
            .map_err(|e| e.to_string())?
            .check()
            .map_err(|e| e.to_string())
    }

    fn apply_touchpad(&self, plan: Plan, c: &Config) {
        for (dev, name) in self.touchpads() {
            let mut errs = Vec::new();
            if plan.tap {
                errs.extend(self.set_bool(dev, self.tap, c.tap.value).err());
            }
            if plan.natural {
                errs.extend(self.set_bool(dev, self.natural, c.natural.value).err());
            }
            if plan.speed {
                errs.extend(self.set_float(dev, self.speed, c.speed.value).err());
            }
            for e in errs {
                eprintln!("nosbar: input: {name}: {e}");
            }
        }
    }

    fn state(&self) -> Value {
        let touchpad = self.touchpads().into_iter().next().map(|(dev, name)| {
            json!({
                "name": name,
                "tap": self.get_bool(dev, self.tap),
                "natural": self.get_bool(dev, self.natural),
                "speed": self.get_float(dev, self.speed).map(|s| (s * 100.0).round() / 100.0),
            })
        });
        let repeat = self
            .conn
            .xkb_get_controls(xkb::ID::USE_CORE_KBD.into())
            .ok()
            .and_then(|c| c.reply().ok())
            .map(|r| {
                let rate = if r.repeat_interval > 0 { (1000 / u32::from(r.repeat_interval)).max(1) } else { 0 };
                json!({"delay": r.repeat_delay, "rate": rate, "preset": nearest_repeat(u32::from(r.repeat_delay), rate)})
            });
        json!({"touchpad": touchpad, "repeat": repeat})
    }
}

// ---------------------------------------------------------------- applying

fn output(program: &str, args: &[&str]) -> Result<String, String> {
    let out = crate::services::util::command(program)
        .args(args)
        .stdin(std::process::Stdio::null())
        .output()
        .map_err(|e| format!("{program}: {e}"))?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    } else {
        Err(format!("{program}: {}", String::from_utf8_lossy(&out.stderr).trim()))
    }
}

/// The setxkbmap and localectl argument lists for a config.
pub fn xkb_args(c: &Config, q: &XkbQuery) -> (Vec<String>, Vec<String>) {
    let mut list = split_layouts(&c.layouts.value);
    if list.is_empty() {
        list = from_layout_variant(&q.layout, &q.variant);
    }
    let (layout, variant) = layout_variant(&list);
    let options = merge_options(&q.options, &c.switch.value);
    let mut set = vec!["-layout".into(), layout.clone(), "-variant".into(), variant.clone(), "-option".into(), String::new()];
    if !options.is_empty() {
        set.extend(["-option".into(), options.clone()]);
    }
    let model = if q.model.is_empty() { "pc105".to_owned() } else { q.model.clone() };
    // --no-convert: only the X keymap, never the console's (/etc/vconsole.conf).
    let persist = vec!["--no-ask-password".into(), "--no-convert".into(), "set-x11-keymap".into(), layout, model, variant, options];
    (set, persist)
}

fn apply_xkb(c: &Config, persist: bool) {
    let q = match output("setxkbmap", &["-query"]) {
        Ok(text) => parse_query(&text),
        Err(e) => return eprintln!("nosbar: input: {e}"),
    };
    let (set, keep) = xkb_args(c, &q);
    let set: Vec<&str> = set.iter().map(String::as_str).collect();
    if let Err(e) = output("setxkbmap", &set) {
        return eprintln!("nosbar: input: {e}");
    }
    // localectl writes the machine's keymap (/etc/X11/xorg.conf.d): never
    // from a test bar of the headless runners (scripts/dev/*-run).
    if persist && super::guard::active() {
        eprintln!("nosbar: input: headless test, keymap not saved with localectl");
    } else if persist {
        let keep: Vec<&str> = keep.iter().map(String::as_str).collect();
        // No password prompt: without polkit permission this is skipped.
        if let Err(e) = output("localectl", &keep) {
            eprintln!("nosbar: input: not saved for the next session ({e})");
        }
    }
}

fn apply(x: Option<&X>, plan: Plan, c: &Config, persist: bool) {
    if plan.xkb {
        apply_xkb(c, persist);
    }
    if plan.repeat {
        if let Some((delay, rate)) = repeat_preset(&c.repeat.value) {
            let (d, r) = (delay.to_string(), rate.to_string());
            if let Err(e) = output("xset", &["r", "rate", &d, &r]) {
                eprintln!("nosbar: input: {e}");
            }
        }
    }
    if plan.touchpad() {
        if let Some(x) = x {
            x.apply_touchpad(plan, c);
        }
    }
}

pub(super) enum Cmd {
    Configure(Config),
    /// After an i3 or Hyprland reload (true) or a device hotplug (false).
    Reapply(bool),
    /// Workspace swipes on/off and sensitivity (Hyprland only; the X11
    /// swipes are `gestures.rs`).
    Gestures(bool, f64),
}

static TX: OnceLock<Mutex<Sender<Cmd>>> = OnceLock::new();

fn send(cmd: Cmd) {
    if let Some(tx) = TX.get() {
        let _ = tx.lock().unwrap_or_else(|e| e.into_inner()).send(cmd);
    }
}

/// Settings changed (UI thread): queued, applied on the input thread.
pub fn configure(c: Config) {
    if crate::session::is_gnome() {
        return super::input_gnome::configure(c);
    }
    send(Cmd::Configure(c));
}

/// i3 reloaded its config (i3 service thread).
pub fn after_i3_reload() {
    send(Cmd::Reapply(true));
}

/// Hyprland reloaded its config files (Hyprland service thread).
pub fn after_hypr_reload() {
    send(Cmd::Reapply(true));
    super::hypr::atajos::reloaded();
}

/// Workspace swipe settings (UI thread), for Hyprland's own gesture.
pub fn gestures(enabled: bool, sensitivity: f64) {
    if crate::session::is_wayland() {
        send(Cmd::Gestures(enabled, sensitivity));
    }
}

/// X11: setxkbmap, xset and XInput. Wayland: Hyprland (`input_hypr.rs`) and
/// GNOME (`input_gnome.rs`); other compositors keep their own settings.
pub fn start() {
    if crate::session::is_gnome() {
        return super::input_gnome::start();
    }
    let hyprland = std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE").is_some();
    if crate::session::is_wayland() && !hyprland {
        eprintln!("nosbar: input: keyboard, touchpad and swipe settings need Hyprland on Wayland");
        return;
    }
    let (tx, rx) = channel();
    if TX.set(Mutex::new(tx)).is_err() {
        return;
    }
    if crate::session::is_wayland() {
        super::input_gnome::shortcuts_of_the_table();
        let _ = thread::Builder::new().name("input".into()).spawn(move || super::input_hypr::worker(rx));
        return;
    }
    let _ = thread::Builder::new().name("input".into()).spawn(move || worker(rx));
    let _ = thread::Builder::new().name("input-hotplug".into()).spawn(|| loop {
        if let Err(e) = hotplug() {
            eprintln!("nosbar: input: hotplug: {e}");
        }
        thread::sleep(Duration::from_secs(10));
    });
}

fn worker(rx: Receiver<Cmd>) {
    let mut x = X::connect().map_err(|e| eprintln!("nosbar: input: {e}")).ok();
    let publish = |x: Option<&X>| {
        if let Some(x) = x {
            crate::bus::publish("input", &x.state());
        }
    };
    publish(x.as_ref());
    publish_shortcuts();
    let mut current: Option<Config> = None;
    let mut queued: Option<Cmd> = None;
    loop {
        let cmd = match queued.take() {
            Some(c) => c,
            None => match rx.recv() {
                Ok(c) => c,
                Err(_) => return,
            },
        };
        if x.is_none() {
            // X wasn't reachable at start: try again before touching the touchpad.
            x = X::connect().ok();
        }
        match cmd {
            Cmd::Configure(new) => {
                let plan = Plan::diff(current.as_ref(), &new);
                // Only a change made in Ajustes is saved with localectl.
                let persist = current.is_some() && plan.xkb;
                if !plan.is_empty() {
                    apply(x.as_ref(), plan, &new, persist);
                }
                current = Some(new);
            }
            Cmd::Reapply(reload) => {
                // Let the profile's exec_always (or the new device) settle,
                // and fold bursts (a USB receiver adds several devices).
                thread::sleep(Duration::from_millis(if reload { 1500 } else { 600 }));
                let mut reload = reload;
                while let Ok(next) = rx.try_recv() {
                    match next {
                        Cmd::Reapply(r) => reload |= r,
                        c => {
                            queued = Some(c);
                            break;
                        }
                    }
                }
                if let Some(c) = &current {
                    apply(x.as_ref(), Plan::user(c), c, false);
                }
                if reload {
                    publish_shortcuts();
                }
            }
            Cmd::Gestures(..) => {}
        }
        publish(x.as_ref());
    }
}

/// XI2 hierarchy events: a keyboard or pointer was added or enabled.
fn hotplug() -> Result<(), Box<dyn std::error::Error>> {
    let (conn, screen) = x11rb::connect(None)?;
    conn.xinput_xi_query_version(2, 2)?.reply()?;
    let root = conn.setup().roots[screen].root;
    conn.xinput_xi_select_events(
        root,
        &[xinput::EventMask { deviceid: ALL_DEVICES, mask: vec![xinput::XIEventMask::HIERARCHY] }],
    )?
    .check()?;
    loop {
        if let Event::XinputHierarchy(e) = conn.wait_for_event()? {
            let added = u32::from(xinput::HierarchyMask::SLAVE_ADDED) | u32::from(xinput::HierarchyMask::DEVICE_ENABLED);
            if u32::from(e.flags) & added != 0 {
                send(Cmd::Reapply(false));
            }
        }
    }
}

/// `nosbar input shortcuts|state`: publish again.
pub fn command(args: &[&str]) -> Result<(), String> {
    if crate::session::is_gnome() {
        return super::input_gnome::command(args);
    }
    if crate::session::is_wayland() {
        return match args {
            // Ours, as on GNOME (services/hypr/atajos.rs).
            ["shortcuts"] | ["shortcut", ..] if super::gnome::serves("atajos.lista") => super::input_gnome::command(args),
            ["state"] if std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE").is_some() => {
                super::input_hypr::publish(None);
                Ok(())
            }
            _ => Err("input: requires X11 (state: Hyprland)".into()),
        };
    }
    match args {
        ["shortcuts"] => {
            publish_shortcuts();
            Ok(())
        }
        ["state"] => {
            let x = X::connect().map_err(|e| e.to_string())?;
            crate::bus::publish("input", &x.state());
            Ok(())
        }
        _ => Err("input: expected shortcuts | state".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
    fn layout_lists() {
        assert!(valid_layout("us") && valid_layout("us(intl)") && valid_layout("latam"));
        for bad in ["", "us;rm", "us(", "us()", "us(intl", "a b", "../x"] {
            assert!(!valid_layout(bad), "{bad}");
        }
        assert_eq!(split_layouts(" us, latam ,us,bad;,es,de,fr"), ["us", "latam", "es", "de"]);
        let l = split_layouts("us(intl),latam");
        assert_eq!(layout_variant(&l), ("us,latam".into(), "intl,".into()));
        assert_eq!(from_layout_variant("us,latam", "intl,"), l);
        assert_eq!(from_layout_variant("us,latam", ""), ["us", "latam"]);
        assert_eq!(layouts_raise(&l, 1), ["latam", "us(intl)"]);
        assert_eq!(layouts_raise(&l, 0), l);
        assert_eq!(layouts_remove(&l, 0), ["latam"]);
        assert_eq!(layouts_remove(&layouts_remove(&l, 0), 0), ["latam"]);
        assert_eq!(layouts_add(&l, "es"), ["us(intl)", "latam", "es"]);
        assert_eq!(layouts_add(&l, "latam"), l);
        assert_eq!(join_layouts(&l), "us(intl),latam");
    }

    #[test]
    fn switch_options_and_query() {
        assert_eq!(merge_options("terminate:ctrl_alt_bksp,grp:win_space_toggle", "alt_shift"), "terminate:ctrl_alt_bksp,grp:alt_shift_toggle");
        assert_eq!(merge_options("terminate:ctrl_alt_bksp", "super_space"), "terminate:ctrl_alt_bksp");
        assert_eq!(merge_options("", "caps"), "grp:caps_toggle");
        let q = parse_query("rules:      evdev\nmodel:      pc105+inet\nlayout:     us,latam\noptions:    terminate:ctrl_alt_bksp\n");
        assert_eq!(q, XkbQuery { model: "pc105+inet".into(), layout: "us,latam".into(), variant: String::new(), options: "terminate:ctrl_alt_bksp".into() });
        let mut c = cfg();
        c.switch.value = "ctrl_shift".into();
        let (set, keep) = xkb_args(&c, &q);
        assert_eq!(set, ["-layout", "us,latam", "-variant", ",", "-option", "", "-option", "terminate:ctrl_alt_bksp,grp:ctrl_shift_toggle"]);
        assert_eq!(keep, ["--no-ask-password", "--no-convert", "set-x11-keymap", "us,latam", "pc105+inet", ",", "terminate:ctrl_alt_bksp,grp:ctrl_shift_toggle"]);
        c.layouts.value = "latam".into();
        c.switch.value = "super_space".into();
        let (set, _) = xkb_args(&c, &XkbQuery::default());
        assert_eq!(set, ["-layout", "latam", "-variant", "", "-option", ""]);
    }

    #[test]
    fn repeat_presets() {
        assert_eq!(repeat_preset("normal"), Some((400, 30)));
        assert_eq!(repeat_preset("nope"), None);
        assert_eq!(nearest_repeat(400, 30), "normal");
        assert_eq!(nearest_repeat(660, 25), "slow");
        assert_eq!(nearest_repeat(200, 60), "very_fast");
    }

    #[test]
    fn plans_touch_only_user_choices_and_changes() {
        let c = cfg();
        assert!(Plan::user(&c).is_empty());
        assert!(Plan::diff(None, &c).is_empty());
        let mut d = c.clone();
        d.tap = Item::new(false, true);
        d.repeat = Item::new("fast".into(), true);
        assert_eq!(Plan::diff(Some(&c), &d), Plan { tap: true, repeat: true, ..Plan::default() });
        assert_eq!(Plan::user(&d), Plan { tap: true, repeat: true, ..Plan::default() });
        // A reset goes back to the default value: applied as a change.
        assert_eq!(Plan::diff(Some(&d), &c), Plan { tap: true, repeat: true, ..Plan::default() });
        // Same values, only the user flag changed: nothing to do.
        let mut e = c.clone();
        e.natural.user = true;
        assert!(Plan::diff(Some(&c), &e).is_empty());
        // Layouts left empty don't count as a choice; the switch does.
        e.layouts = Item::new(String::new(), true);
        assert!(!Plan::user(&e).xkb);
        e.switch.user = true;
        assert!(Plan::user(&e).xkb);
    }

    #[test]
    fn i3_bindings() {
        let main = "set $mod Mod4\nset $mode_system System (l) lock\n# comment\nbindsym $mod+Return exec --no-startup-id kitty\n\
                    bindsym --release $mod+Shift+q kill\nbindsym $mod+space exec --no-startup-id nosbar keyboard next\n\
                    mode \"$mode_system\" {\n    bindsym l exec i3lock\n    bindsym Escape mode \"default\"\n}\n\
                    bindsym Mod1+Control+Left \\\n   workspace prev\nbindcode 201 exec kitty\nbindsym $mod+x\n";
        let profile = "set $bin ~/.config/i3-local/bin\nbindsym XF86TouchpadToggle exec --no-startup-id \"$bin/touchpad-toggle; notify-send x\"\n";
        let b = parse_bindings(&[main, profile]);
        let keys: Vec<&str> = b.iter().map(|b| b.keys.as_str()).collect();
        assert_eq!(keys, ["Super+Enter", "Super+Shift+Q", "Super+Space", "L", "Esc", "Alt+Ctrl+Left", "code 201", "XF86TouchpadToggle"]);
        assert_eq!(b[0].command, "kitty");
        assert_eq!(b[1].command, "kill");
        assert_eq!(b[3].mode, "System (l) lock");
        assert_eq!(b[4].command, "mode \"default\"");
        assert_eq!(b[5].mode, "default");
        assert_eq!(b[5].command, "workspace prev");
        assert_eq!(b[7].command, "~/.config/i3-local/bin/touchpad-toggle; notify-send x");
        let reply = json!({"config": main, "included_configs": [{"raw_contents": profile}]});
        assert_eq!(bindings_from_reply(&reply), b);
        // i3 ≥ 4.20 lists the main file among the included ones as well.
        let reply = json!({"config": main, "included_configs": [{"raw_contents": main}, {"raw_contents": profile}]});
        assert_eq!(bindings_from_reply(&reply), b);
        let v = json!({"keys": "Super+Enter", "command": "kitty", "mode": "default"});
        assert!(matches(&v, "super KITTY"));
        assert!(matches(&v, ""));
        assert!(!matches(&v, "firefox"));
    }

    const PRINT: u32 = 0xff61;

    fn key(sym: u32, mods: u16, release: bool) -> KeyEvent {
        KeyEvent { sym, code: 0, mods, release, typing: false }
    }

    #[test]
    fn modifiers_must_match_and_other_modes_are_skipped() {
        let cfg = "set $mod Mod4\n\
                   bindsym --release $mod+s exec --no-startup-id nosbar screenshot region\n\
                   bindsym --release $mod+Shift+s exec --no-startup-id nosbar screenshot full\n\
                   mode \"resize\" {\n    bindsym a resize shrink width 10 px\n}\n";
        let b = parse_bindings(&[cfg]);
        const S: u32 = 0x73;
        const SUPER: u16 = 0x40;
        const NUMLOCK: u16 = 0x10;
        let full = Some("exec --no-startup-id nosbar screenshot full");
        assert_eq!(shortcut_for(&b, &key(S, SUPER | 0x01, true)), full);
        assert_eq!(shortcut_for(&b, &key(S, SUPER | 0x01 | NUMLOCK, true)), full);
        assert_eq!(
            shortcut_for(&b, &key(S, SUPER, true)),
            Some("exec --no-startup-id nosbar screenshot region")
        );
        assert_eq!(shortcut_for(&b, &key(S, 0, true)), None);
        assert_eq!(shortcut_for(&b, &key(0x61, 0, false)), None, "resize mode");
    }

    #[test]
    fn typing_keeps_plain_characters_for_the_text_field() {
        let cfg = "bindsym l exec lock\nbindsym Shift+a exec upper\nbindsym Mod4+d exec launcher\n\
                   bindsym XF86AudioRaiseVolume exec up\nbindsym --release Print exec shot\n";
        let b = parse_bindings(&[cfg]);
        let typing = |sym, mods, release| KeyEvent { sym, code: 0, mods, release, typing: true };
        assert_eq!(shortcut_for(&b, &typing(0x6c, 0, false)), None);
        assert_eq!(shortcut_for(&b, &typing(0x61, 0x01, false)), None);
        assert_eq!(shortcut_for(&b, &typing(0x64, 0x40, false)), Some("exec launcher"));
        assert_eq!(shortcut_for(&b, &typing(0x1008ff13, 0, false)), Some("exec up"));
        assert_eq!(shortcut_for(&b, &typing(PRINT, 0, true)), Some("exec shot"));
        // Without a text field the plain key is a shortcut like any other.
        assert_eq!(shortcut_for(&b, &key(0x6c, 0, false)), Some("exec lock"));
    }

    #[test]
    fn release_binding_fires_when_its_key_goes_up_after_the_modifier() {
        let b = parse_bindings(&["bindsym --release Mod4+s exec shot\nbindsym Mod4+a exec panel\n"]);
        let ev = |sym, code, mods, release| KeyEvent { sym, code, mods, release, typing: false };
        let mut keys = Shortcuts::default();
        // Super down, S down: armed, the key is kept from the popup.
        assert_eq!(keys.key(&b, &ev(0xffeb, 133, 0, false)), Step::Ignore);
        assert_eq!(keys.key(&b, &ev(0x73, 39, 0x40, false)), Step::Pending);
        // Super goes up first, then S without the modifier: i3 still runs it.
        assert_eq!(keys.key(&b, &ev(0xffeb, 133, 0x40, true)), Step::Ignore);
        assert_eq!(keys.key(&b, &ev(0x73, 39, 0, true)), Step::Run("exec shot".into()));
        // Once.
        assert_eq!(keys.key(&b, &ev(0x73, 39, 0, true)), Step::Ignore);
        // A press binding runs on the press.
        assert_eq!(keys.key(&b, &ev(0x61, 38, 0x40, false)), Step::Run("exec panel".into()));
    }

    #[test]
    fn release_binding_runs_on_release_only() {
        let b = parse_bindings(&["bindsym --release Print exec --no-startup-id nosbar screenshot region\n"]);
        assert_eq!(shortcut_for(&b, &key(PRINT, 0, false)), None);
        assert_eq!(
            shortcut_for(&b, &key(PRINT, 0, true)),
            Some("exec --no-startup-id nosbar screenshot region")
        );
    }
}
