//! Ajustes → Teclado y touchpad on GNOME: its own settings
//! (`org.gnome.desktop.input-sources` and `…peripherals.*`), read and
//! written by the extension (`modulos/entrada.js`, `modulos/teclas.js`).
//!
//! GNOME's value is the one that counts, so nothing is applied at start and
//! the controls of Ajustes send commands (`input tap on`) instead of saving
//! a copy in settings.toml. A `settings set keyboard.…` still reaches GNOME:
//! what differs from the last config is sent.
//!
//! Topic `shortcuts`: GNOME's keybindings, the user's own and ours, read
//! when Ajustes asks (`input shortcuts`):
//! `{bindings: [{id, keys, command, es, mode}], capture: id, clash: {id, keys, with: [names]}}`.
//! `command` is in the session's language and `es` in Spanish, when it differs.
//! For the page of the shortcuts, `fixed` has the ones nobody changes (the
//! keyboard's volume keys) and `mouse` GNOME's settings about it.

use super::gnome;
use super::input::{self, Config, Plan};
use serde_json::{json, Value};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc::channel;
use std::sync::Mutex;
use xkbcommon::xkb;

/// Ajustes let go of the keyboard for a capture and wants it back.
static CAPTURING: AtomicBool = AtomicBool::new(false);

pub fn start() {
    gnome::subscribe("entrada.ajustes", |v| crate::bus::publish("input", &settings(v)));
    shortcuts_of_the_table();
}

/// The topic `shortcuts`, from whoever has them: the extension, or on
/// Hyprland our own table (`hypr/atajos.rs`).
pub(super) fn shortcuts_of_the_table() {
    gnome::subscribe("atajos", |v| {
        if v["captura"].is_null() && CAPTURING.swap(false, Ordering::Relaxed) {
            crate::bus::command(vec!["regrab-keyboard".into()], channel().0);
        }
        crate::bus::publish("shortcuts", &shortcuts(v));
    });
    let times = AtomicU32::new(0);
    gnome::subscribe("atajos.super", move |_| {
        crate::bus::publish("super_alone", &json!(times.fetch_add(1, Ordering::Relaxed)));
    });
}

/// The extension's values as the `input` topic.
fn settings(v: &Value) -> Value {
    let delay = v["delay"].as_u64().unwrap_or(500) as u32;
    let rate = 1000 / v["intervalo"].as_u64().unwrap_or(30).clamp(1, 1000) as u32;
    json!({
        "touchpad": v["touchpad"],
        "repeat": {"delay": delay, "rate": rate, "preset": input::nearest_repeat(delay, rate)},
        "switch": switch_of(&options(v)),
    })
}

fn options(v: &Value) -> Vec<String> {
    v["opciones"].as_array().into_iter().flatten().filter_map(|o| o.as_str().map(str::to_owned)).collect()
}

/// The switch shortcut the XKB options have, besides GNOME's Super+Space.
fn switch_of(options: &[String]) -> &'static str {
    input::SWITCHES
        .iter()
        .find(|s| s.1.is_some_and(|o| options.iter().any(|x| x == o)))
        .map_or("super_space", |s| s.0)
}

pub(crate) fn shortcuts(v: &Value) -> Value {
    let catalogs: Vec<Vec<u8>> = CATALOGS.iter().filter_map(|c| std::fs::read(format!("/usr/share/locale/es/LC_MESSAGES/{c}.mo")).ok()).collect();
    let named = |b: &Value| {
        let summary = b["nombre"].as_str().unwrap_or("");
        let es = b["es"].as_str().map(str::to_owned).or_else(|| catalogs.iter().find_map(|c| translated(c, summary)).map(name));
        json!({"id": b["id"], "command": name(summary), "es": es})
    };
    let rows = |list: &Value| -> Vec<Value> {
        list.as_array()
            .into_iter()
            .flatten()
            .map(|b| {
                let keys: Vec<String> = b["teclas"].as_array().into_iter().flatten().filter_map(|k| k.as_str().map(pretty)).collect();
                let mut row = named(b);
                row["keys"] = json!(keys.join(", "));
                row["mode"] = json!("default");
                // Hyprland's table says which ones are not as they came.
                if b["cambiado"] == true {
                    row["changed"] = json!(true);
                }
                row
            })
            .collect()
    };
    let clash = &v["choque"];
    let clash = clash["id"].as_str().map(|id| {
        let with: Vec<Value> = clash["con"].as_array().into_iter().flatten().map(named).collect();
        json!({"id": id, "keys": pretty(clash["tecla"].as_str().unwrap_or("")), "with": with})
    });
    json!({"bindings": rows(&v["bindings"]), "fixed": rows(&v["fijos"]), "mouse": v["raton"], "capture": v["captura"], "clash": clash})
}

/// Whose schemas have the shortcuts.
const CATALOGS: [&str; 4] = ["gnome-shell", "mutter", "gsettings-desktop-schemas", "gnome-settings-daemon"];

/// `text` in a gettext catalog (a little endian .mo: count, then the sorted
/// table of texts and the one of translations, as length and offset).
fn translated<'a>(mo: &'a [u8], text: &str) -> Option<&'a str> {
    let int = |at: usize| Some(u32::from_le_bytes(mo.get(at..at + 4)?.try_into().ok()?) as usize);
    let entry = |table: usize, i: usize| {
        let (len, at) = (int(table + 8 * i)?, int(table + 8 * i + 4)?);
        mo.get(at..at + len)
    };
    if int(0)? != 0x9504_12de || text.is_empty() {
        return None;
    }
    let (texts, translations) = (int(12)?, int(16)?);
    let (mut from, mut to) = (0, int(8)?);
    while from < to {
        let mid = (from + to) / 2;
        match entry(texts, mid)?.cmp(text.as_bytes()) {
            std::cmp::Ordering::Equal => return std::str::from_utf8(entry(translations, mid)?).ok(),
            std::cmp::Ordering::Less => from = mid + 1,
            std::cmp::Ordering::Greater => to = mid,
        }
    }
    None
}

/// GNOME's schemas describe half of them as "Keybinding to …".
fn name(summary: &str) -> String {
    let s = ["Keybinding to ", "Binding to ", "Asociación de teclas para "].iter().find_map(|p| summary.strip_prefix(p)).unwrap_or(summary);
    let s = s.trim_end_matches('.');
    let mut c = s.chars();
    c.next().map(|f| f.to_uppercase().chain(c).collect()).unwrap_or_default()
}

/// `<Shift><Super>s` → "Super+Shift+S".
pub(crate) fn pretty(accel: &str) -> String {
    let (mut mods, mut rest) = ([false; 4], accel);
    while let Some((m, r)) = rest.strip_prefix('<').and_then(|r| r.split_once('>')) {
        match m.to_ascii_lowercase().as_str() {
            "super" | "mod4" => mods[0] = true,
            "control" | "ctrl" | "ctl" | "primary" => mods[1] = true,
            "alt" | "mod1" => mods[2] = true,
            "shift" => mods[3] = true,
            _ => {}
        }
        rest = r;
    }
    let key = match rest {
        "Return" => "Enter".to_owned(),
        "Escape" => "Esc".to_owned(),
        "space" => "Space".to_owned(),
        "Above_Tab" => "`".to_owned(),
        k => match k.strip_prefix("XF86") {
            Some(k) => spaced(k),
            None => {
                let c = xkb::keysym_to_utf32(xkb::keysym_from_name(&k.replace('\0', ""), xkb::KEYSYM_NO_FLAGS));
                match char::from_u32(c).filter(|c| c.is_alphanumeric() || c.is_ascii_punctuation()) {
                    Some(c) if !k.starts_with("KP_") => c.to_uppercase().collect(),
                    _ => k.replace('_', " "),
                }
            }
        },
    };
    ["Super", "Ctrl", "Alt", "Shift"]
        .into_iter()
        .zip(mods)
        .filter(|(_, on)| *on)
        .map(|(m, _)| m.to_owned())
        .chain((!key.is_empty()).then_some(key))
        .collect::<Vec<_>>()
        .join("+")
}

/// "AudioRaiseVolume" → "Audio Raise Volume".
fn spaced(s: &str) -> String {
    let mut out = String::new();
    let mut lower = false;
    for c in s.chars() {
        if c.is_uppercase() && lower {
            out.push(' ');
        }
        lower = c.is_lowercase();
        out.push(c);
    }
    out
}

/// Settings changed (UI thread): what the user set and differs goes to GNOME.
/// The first one is the start, and GNOME already has its own values; a reset
/// leaves them too.
pub fn configure(new: Config) {
    static LAST: Mutex<Option<Config>> = Mutex::new(None);
    let old = LAST.lock().unwrap_or_else(|e| e.into_inner()).replace(new.clone());
    let Some(old) = old else { return };
    let plan = Plan::diff(Some(&old), &new);
    if old.layouts.value != new.layouts.value {
        let list = input::split_layouts(&new.layouts.value);
        if !list.is_empty() {
            gnome::send("teclado.lista", json!({"poner": list}));
        }
    }
    let mut args = json!({});
    if old.switch.value != new.switch.value && new.switch.user {
        args["opciones"] = with_switch(&new.switch.value);
    }
    if plan.repeat && new.repeat.user {
        repeat(&mut args, &new.repeat.value);
    }
    if plan.tap && new.tap.user {
        args["tap"] = json!(new.tap.value);
    }
    if plan.natural && new.natural.user {
        args["natural"] = json!(new.natural.value);
    }
    if plan.speed && new.speed.user {
        args["speed"] = json!(new.speed.value);
    }
    if args != json!({}) {
        gnome::send("entrada.poner", args);
    }
}

fn repeat(args: &mut Value, preset: &str) {
    if let Some((delay, rate)) = input::repeat_preset(preset) {
        args["delay"] = json!(delay);
        args["intervalo"] = json!(1000 / rate);
    }
}

fn with_switch(switch: &str) -> Value {
    let now = gnome::last("entrada.ajustes").map(|v| options(&v)).unwrap_or_default().join(",");
    let new = input::merge_options(&now, switch);
    json!(new.split(',').filter(|o| !o.is_empty()).collect::<Vec<_>>())
}

/// What every key types without Shift, by its code: Shift+Super+1 is GNOME's
/// `<Shift><Super>1`, but its event says "exclam".
fn base_keys(layout: &str) -> Value {
    let (name, variant) = input::layout_variant(&[layout.to_owned()]);
    let context = xkb::Context::new(xkb::CONTEXT_NO_FLAGS);
    let Some(map) = xkb::Keymap::new_from_names(&context, "", "", &name, &variant, None, xkb::KEYMAP_COMPILE_NO_FLAGS) else {
        return json!({});
    };
    let mut keys = serde_json::Map::new();
    map.key_for_each(|map, code| {
        if let [sym] = map.key_get_syms_by_level(code, 0, 0) {
            if xkb::keysym_to_utf32(*sym) > 0x20 {
                keys.insert(code.raw().to_string(), json!(sym.raw()));
            }
        }
    });
    Value::Object(keys)
}

const USAGE: &str = "input: expected tap|natural on|off, speed -1..1, repeat PRESET, switch NAME, shortcuts or \
                     shortcut capture|clear|reset ID, shortcut set ID KEYS, shortcut replace|cancel";

pub fn command(args: &[&str]) -> Result<(), String> {
    let on = |v: &str| match v {
        "on" => Ok(true),
        "off" => Ok(false),
        _ => Err(USAGE.to_owned()),
    };
    let mut values = json!({});
    match args {
        ["tap", v] => values["tap"] = json!(on(v)?),
        ["natural", v] => values["natural"] = json!(on(v)?),
        ["speed", v] => {
            let v: f64 = v.parse().map_err(|_| USAGE)?;
            values["speed"] = json!(v.clamp(-1.0, 1.0));
        }
        ["repeat", v] if input::repeat_preset(v).is_some() => repeat(&mut values, v),
        ["switch", v] if input::SWITCHES.iter().any(|s| s.0 == *v) => values["opciones"] = with_switch(v),
        ["shortcuts"] => return gnome::call("atajos.lista", Value::Null).map(|_| ()),
        ["shortcut", "capture", id] => {
            let base = base_keys(&super::keyboard::layout().unwrap_or_default());
            // GNOME takes the keyboard to read the keys: Ajustes would close
            // on losing it.
            super::screenshot::keyboard("hold-keyboard");
            CAPTURING.store(true, Ordering::Relaxed);
            let r = gnome::call("atajos.capturar", json!({"id": id, "base": base}));
            if r.is_err() && CAPTURING.swap(false, Ordering::Relaxed) {
                super::screenshot::keyboard("regrab-keyboard");
            }
            return r.map(|_| ());
        }
        ["shortcut", "set", id, keys] => return gnome::call("atajos.poner", json!({"id": id, "tecla": keys})).map(|_| ()),
        ["shortcut", "clear", id] => return gnome::call("atajos.poner", json!({"id": id, "tecla": ""})).map(|_| ()),
        ["shortcut", "reset", id] => return gnome::call("atajos.restablecer", json!({"id": id})).map(|_| ()),
        ["shortcut", "replace"] => return gnome::call("atajos.reemplazar", Value::Null).map(|_| ()),
        ["shortcut", "cancel"] => return gnome::call("atajos.cancelar", Value::Null).map(|_| ()),
        // GNOME has its own page for these.
        ["shortcut", "add", name, keys, words @ ..] if crate::session::is_hyprland() => return super::hypr::atajos::add_own(name, keys, &words.join(" ")).map(drop),
        // A command from the page: its key is the next one.
        ["shortcut", "new", words @ ..] if crate::session::is_hyprland() => {
            let id = super::hypr::atajos::add_own("", "", &words.join(" "))?;
            return command(&["shortcut", "capture", &id]);
        }
        ["shortcut", "remove", id] if crate::session::is_hyprland() => return super::hypr::atajos::remove_own(id),
        _ => return Err(USAGE.into()),
    }
    gnome::call("entrada.poner", values).map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gnome_values_become_the_input_topic() {
        let v = json!({"opciones": ["terminate:ctrl_alt_bksp", "grp:alt_shift_toggle"], "delay": 300, "intervalo": 25, "touchpad": null});
        let t = settings(&v);
        assert_eq!(t["repeat"], json!({"delay": 300, "rate": 40, "preset": "fast"}));
        assert_eq!(t["switch"], "alt_shift");
        assert!(t["touchpad"].is_null());
        assert_eq!(settings(&json!({}))["switch"], "super_space");
    }

    #[test]
    fn accelerators_read_as_keys() {
        for (accel, want) in [
            ("<Shift><Super>s", "Super+Shift+S"),
            ("<Primary><Alt>Page_Up", "Ctrl+Alt+Page Up"),
            ("<Super>comma", "Super+,"),
            ("<Super>Above_Tab", "Super+`"),
            ("<Super>KP_Prior", "Super+KP Prior"),
            ("XF86AudioRaiseVolume", "Audio Raise Volume"),
            ("<Super>Return", "Super+Enter"),
            ("<Super>1", "Super+1"),
            ("<Alt>F4", "Alt+F4"),
            ("Print", "Print"),
            ("", ""),
        ] {
            assert_eq!(pretty(accel), want, "{accel}");
        }
    }

    /// Evdev's code of "1" is 2, and XKB adds 8.
    #[test]
    fn base_keys_ignore_shift() {
        for (layout, code, c) in [("us", 10, '1'), ("us", 59, ','), ("latam", 59, ','), ("us(intl)", 38, 'a'), ("de", 29, 'z')] {
            assert_eq!(base_keys(layout)[code.to_string()], u32::from(c), "{layout} {code}");
        }
        assert_eq!(base_keys("us")["50"], Value::Null, "Shift itself");
    }

    #[test]
    fn shortcuts_carry_the_pending_clash() {
        let v = json!({"bindings": [{"id": "shell/a", "nombre": "Keybinding to open the view", "teclas": ["<Super>a", "<Super>b"]}],
            "captura": null, "choque": {"id": "nuestros/tablero", "tecla": "<Super>a", "con": [{"id": "shell/a", "nombre": "Binding to x."}]}});
        let t = shortcuts(&v);
        assert_eq!(t["bindings"][0], json!({"id": "shell/a", "keys": "Super+A, Super+B", "command": "Open the view", "es": null, "mode": "default"}));
        assert_eq!(t["clash"], json!({"id": "nuestros/tablero", "keys": "Super+A", "with": [{"id": "shell/a", "command": "X", "es": null}]}));
        assert!(shortcuts(&json!({}))["clash"].is_null());
    }

    #[test]
    fn any_answer_of_the_shell_is_read() {
        let mut r = crate::garbage::Rng::new(4);
        let sample = json!({"opciones": ["grp:alt_shift_toggle"], "delay": 300, "intervalo": 25, "touchpad": {"natural": true, "velocidad": 0.2},
            "atajos": [{"id": "shell/a", "teclas": ["<Super>a", "<Shift><Super>é"], "resumen": "Open", "grupo": "x"}]});
        for _ in 0..500 {
            let mut v = sample.clone();
            crate::garbage::mangle(&mut v, &mut r, 5);
            settings(&v);
            shortcuts(&v);
            shortcuts(&v["atajos"]);
        }
        for text in crate::garbage::texts_like("<Super><Shift>Page_Up", 300) {
            pretty(&text);
            spaced(&text);
            name(&text);
        }
    }

    #[test]
    fn names_are_looked_up_in_a_catalog() {
        let pairs = [("", "header"), ("Close window", "Cerrar la ventana"), ("Move window", "Mover la ventana"), ("Reboot", "Reiniciar")];
        let (texts, translations, mut at) = (28, 28 + 8 * pairs.len(), 28 + 16 * pairs.len());
        let (mut tables, mut strings) = (Vec::new(), Vec::new());
        for text in pairs.iter().map(|p| p.0).chain(pairs.iter().map(|p| p.1)) {
            tables.extend([text.len(), at]);
            strings.extend(text.bytes().chain([0]));
            at += text.len() + 1;
        }
        let head = [0x9504_12de, 0, pairs.len(), texts, translations, 0, 0];
        let mo: Vec<u8> = head.into_iter().chain(tables).flat_map(|n: usize| (n as u32).to_le_bytes()).chain(strings).collect();
        for (text, es) in &pairs[1..] {
            assert_eq!(translated(&mo, text), Some(*es));
        }
        assert_eq!(translated(&mo, "Minimize window"), None);
        assert_eq!(translated(&mo[..60], "Reboot"), None, "cut short");
        assert_eq!(translated(b"", "Reboot"), None);
    }
}
