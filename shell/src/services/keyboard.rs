//! Keyboard layout and lock keys through the XKB extension (no setxkbmap,
//! no polling). The layouts are the ones configured in X
//! (`_XKB_RULES_NAMES`, e.g. "es,us"); switching locks the XKB group.
//! On GNOME they are its input sources, through the extension
//! (`modulos/entrada.js`): GNOME's own switcher and ours are the same.

use serde_json::json;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;
use std::thread;
use std::time::Duration;
use x11rb::connection::Connection;
use x11rb::protocol::xkb::{self, ConnectionExt as _};
use x11rb::protocol::xproto::{
    AtomEnum, ChangeWindowAttributesAux, ConnectionExt as _, EventMask, ModMask,
};
use x11rb::protocol::Event;

struct State {
    layouts: Vec<String>,
    group: usize,
    caps: bool,
    num: bool,
}

static LOCK_SEQ: AtomicU64 = AtomicU64::new(0);
static STATE: Mutex<Option<State>> = Mutex::new(None);

fn display_name(code: &str) -> String {
    let (es, en) = match code {
        "us" => ("Inglés (EE. UU.)", "English (US)"),
        "gb" => ("Inglés (Reino Unido)", "English (UK)"),
        "es" => ("Español", "Spanish"),
        "latam" => ("Latinoamérica", "Latin America"),
        "pt" => ("Portugués", "Portuguese"),
        "br" => ("Portugués (Brasil)", "Portuguese (Brazil)"),
        "fr" => ("Francés", "French"),
        "de" => ("Alemán", "German"),
        "it" => ("Italiano", "Italian"),
        "ru" => ("Ruso", "Russian"),
        "hu" => ("Húngaro", "Hungarian"),
        _ => return code.to_uppercase(),
    };
    crate::settings::tr(es, en).to_owned()
}

/// Two-letter label for the bar: "latam" → "LA", "us(intl)" → "US".
fn short_name(code: &str) -> String {
    let base = code.split(['(', ':']).next().unwrap_or(code);
    match base {
        "latam" => "LA".into(),
        _ => base.chars().take(2).collect::<String>().to_uppercase(),
    }
}

/// The names of the layouts are others.
pub(super) fn again() {
    publish();
}

fn publish() {
    let guard = STATE.lock().unwrap_or_else(|e| e.into_inner());
    let Some(st) = guard.as_ref() else { return };
    let layouts: Vec<_> = st
        .layouts
        .iter()
        .enumerate()
        .map(|(index, code)| {
            json!({ "index": index, "code": code, "name": display_name(code), "active": index == st.group })
        })
        .collect();
    let layout = st.layouts.get(st.group).cloned().unwrap_or_default();
    crate::bus::publish(
        "keyboard",
        &json!({ "layout": layout, "short": short_name(&layout), "layouts": layouts, "caps": st.caps, "num": st.num }),
    );
}

/// `_XKB_RULES_NAMES` = "rules\0model\0layouts\0variants\0options\0".
fn read_layouts(conn: &impl Connection, root: u32, atom: u32) -> Vec<String> {
    let reply = conn
        .get_property(false, root, atom, AtomEnum::STRING, 0, 1024)
        .ok()
        .and_then(|c| c.reply().ok());
    let Some(reply) = reply else {
        return Vec::new();
    };
    let fields: Vec<String> = reply
        .value
        .split(|b| *b == 0)
        .map(|f| String::from_utf8_lossy(f).into_owned())
        .collect();
    fields
        .get(2)
        .map(|l| {
            l.split(',')
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

fn mods(m: ModMask) -> (bool, bool) {
    let bits = u16::from(m);
    (
        bits & u16::from(ModMask::LOCK) != 0,
        bits & u16::from(ModMask::M2) != 0,
    )
}

fn core_kbd() -> xkb::DeviceSpec {
    xkb::ID::USE_CORE_KBD.into()
}

pub fn start() {
    if crate::session::is_gnome() {
        return super::gnome::subscribe("entrada.teclado", from_gnome);
    }
    thread::spawn(|| loop {
        if let Err(e) = run() {
            eprintln!("nosbar: keyboard: {e}");
        }
        thread::sleep(Duration::from_secs(5));
    });
}

fn run() -> Result<(), Box<dyn std::error::Error>> {
    let (conn, screen) = x11rb::connect(None)?;
    let root = conn.setup().roots[screen].root;
    conn.xkb_use_extension(1, 0)?.reply()?;
    let rules = conn.intern_atom(false, b"_XKB_RULES_NAMES")?.reply()?.atom;
    conn.xkb_select_events(
        core_kbd(),
        xkb::EventType::from(0u16),
        xkb::EventType::STATE_NOTIFY | xkb::EventType::NEW_KEYBOARD_NOTIFY,
        xkb::MapPart::from(0u16),
        xkb::MapPart::from(0u16),
        &xkb::SelectEventsAux::new(),
    )?;
    // setxkbmap rewrites _XKB_RULES_NAMES on the root window
    conn.change_window_attributes(
        root,
        &ChangeWindowAttributesAux::new().event_mask(EventMask::PROPERTY_CHANGE),
    )?;
    let state = conn.xkb_get_state(core_kbd())?.reply()?;
    let (caps, num) = mods(state.locked_mods);
    *STATE.lock().unwrap_or_else(|e| e.into_inner()) = Some(State {
        layouts: read_layouts(&conn, root, rules),
        group: usize::from(u8::from(state.group)),
        caps,
        num,
    });
    conn.flush()?;
    publish();

    loop {
        match conn.wait_for_event()? {
            Event::XkbStateNotify(e) => {
                let (caps, num) = mods(e.locked_mods);
                let caps_changed = {
                    let mut guard = STATE.lock().unwrap_or_else(|e| e.into_inner());
                    let Some(st) = guard.as_mut() else { continue };
                    let changed = st.caps != caps;
                    st.group = usize::from(u8::from(e.group));
                    st.caps = caps;
                    st.num = num;
                    changed
                };
                if caps_changed {
                    crate::bus::publish(
                        "lock_osd",
                        &json!({"caps": caps, "num": num, "seq": LOCK_SEQ.fetch_add(1, Ordering::Relaxed) + 1}),
                    );
                }
                publish();
            }
            Event::XkbNewKeyboardNotify(_) => {
                if let Some(st) = STATE.lock().unwrap_or_else(|e| e.into_inner()).as_mut() {
                    st.layouts = read_layouts(&conn, root, rules);
                }
                publish();
            }
            Event::PropertyNotify(e) if e.atom == rules => {
                if let Some(st) = STATE.lock().unwrap_or_else(|e| e.into_inner()).as_mut() {
                    st.layouts = read_layouts(&conn, root, rules);
                }
                publish();
            }
            _ => {}
        }
    }
}

/// The active layout's code.
pub(super) fn layout() -> Option<String> {
    let guard = STATE.lock().unwrap_or_else(|e| e.into_inner());
    guard.as_ref().and_then(|st| st.layouts.get(st.group).cloned())
}

/// GNOME's input sources, from the extension: the list, the active one and
/// the lock keys in one value.
fn from_gnome(v: &serde_json::Value) {
    let Some(new) = gnome_state(v) else { return };
    let (caps, num) = (new.caps, new.num);
    let before = STATE.lock().unwrap_or_else(|e| e.into_inner()).replace(new).map(|s| s.caps);
    if before.is_some_and(|b| b != caps) {
        crate::bus::publish(
            "lock_osd",
            &json!({"caps": caps, "num": num, "seq": LOCK_SEQ.fetch_add(1, Ordering::Relaxed) + 1}),
        );
    }
    publish();
}

fn gnome_state(v: &serde_json::Value) -> Option<State> {
    let list = v["layouts"].as_array()?;
    let group = list.iter().position(|l| l["i"] == v["actual"]).unwrap_or_default();
    Some(State {
        layouts: list.iter().filter_map(|l| l["code"].as_str().map(str::to_owned)).collect(),
        group,
        caps: v["caps"] == true,
        num: v["num"] == true,
    })
}

fn hypr_state(devices: &serde_json::Value) -> Option<State> {
    use xkbcommon::xkb;
    let all = devices["keyboards"].as_array()?;
    // A virtual keyboard (an input method, `wtype`) becomes the main one
    // while it types, with its own one-layout keymap: the real ones count.
    let real: Vec<&serde_json::Value> = all.iter().filter(|k| !is_virtual(k)).collect();
    let keyboards: Vec<&serde_json::Value> = if real.is_empty() { all.iter().collect() } else { real };
    let kb = keyboards.iter().find(|k| k["main"] == true).or_else(|| keyboards.first())?;
    let raw = kb["layout"].as_str()?.trim();
    if raw.contains('\0') {
        return None;
    }
    let layouts: Vec<String> = raw.split(',').map(|s| s.trim().to_owned()).collect();
    let active = kb["active_keymap"].as_str().unwrap_or_default();
    // Older releases only report the localized XKB name, not the group ID.
    let group = kb["active_layout_index"].as_u64().map(|n| n as usize)
        .or_else(|| layouts.iter().position(|s| s == active))
        .or_else(|| {
            let context = xkb::Context::new(xkb::CONTEXT_NO_FLAGS);
            let map = xkb::Keymap::new_from_names(&context, "", "", raw,
                kb["variant"].as_str().unwrap_or_default(), None, xkb::KEYMAP_COMPILE_NO_FLAGS)?;
            Some(map.layout_get_index(active) as usize)
        })
        .filter(|&i| i < layouts.len()).unwrap_or_default();
    Some(State { layouts, group, caps: kb["capsLock"] == true, num: kb["numLock"] == true })
}

/// What to say of a change: the caps lock, and the name of the new layout.
/// GNOME shows its own switcher; here nobody else would say which one it is.
/// (A list that changed is a setting's.)
fn news(before: Option<&State>, now: Option<&State>) -> (bool, Option<String>) {
    let (Some(before), Some(now)) = (before, now) else { return (false, None) };
    let switched = before.group != now.group && before.layouts == now.layouts;
    (before.caps != now.caps, now.layouts.get(now.group).filter(|_| switched).map(|code| display_name(code)))
}

/// Read them again: the layout or a lock key changed, or it is the start.
pub(super) fn refresh_hypr() -> Result<(), String> {
    let devices = super::hyprland::query("devices")?;
    let new = hypr_state(&devices);
    let (caps, layout, on, num) = {
        let mut guard = STATE.lock().unwrap_or_else(|e| e.into_inner());
        let (caps, layout) = news(guard.as_ref(), new.as_ref());
        *guard = new;
        (caps, layout, guard.as_ref().is_some_and(|s| s.caps), guard.as_ref().is_some_and(|s| s.num))
    };
    if caps {
        crate::bus::publish("lock_osd", &json!({"caps": on, "num": num, "seq": LOCK_SEQ.fetch_add(1, Ordering::Relaxed) + 1}));
    }
    if let Some(name) = layout {
        super::hypr::publish("osd", json!({"icono": "input-keyboard-symbolic", "texto": name}));
    }
    publish();
    Ok(())
}

/// Hyprland names the keyboards of the virtual-keyboard protocol
/// `hl-virtual-keyboard-<client>`; they list the configured layouts but
/// type with their own keymap.
fn is_virtual(k: &serde_json::Value) -> bool {
    k["name"].as_str().is_some_and(|n| n.starts_with("hl-virtual-keyboard"))
}

/// Hyprland keyboards to switch to layout `group`: the real ones that have
/// it. `switchxkblayout all` stops at the first keyboard that can't (a
/// virtual one has one layout), sometimes before the real ones.
fn hypr_targets(devices: &serde_json::Value, group: usize) -> Vec<String> {
    devices["keyboards"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default()
        .iter()
        .filter(|k| !is_virtual(k))
        .filter(|k| k["layout"].as_str().unwrap_or_default().split(',').count() > group)
        .filter_map(|k| k["name"].as_str().filter(|n| !n.is_empty() && !n.contains(char::is_whitespace)))
        .map(str::to_owned)
        .collect()
}

fn lock_group(group: usize) -> Result<(), String> {
    if crate::session::is_wayland() {
        let devices = super::hyprland::query("devices")?;
        let targets = hypr_targets(&devices, group);
        if targets.is_empty() {
            return super::hyprland::command(&format!("switchxkblayout all {group}"));
        }
        // Every keyboard that has it; the main one decides what is shown.
        let mut result = Ok(());
        for name in targets {
            if let Err(e) = super::hyprland::command(&format!("switchxkblayout {name} {group}")) {
                result = Err(e);
            }
        }
        return result;
    }
    let (conn, _) = x11rb::connect(None).map_err(|e| e.to_string())?;
    let err = |e: &dyn std::fmt::Display| e.to_string();
    conn.xkb_use_extension(1, 0)
        .map_err(|e| err(&e))?
        .reply()
        .map_err(|e| err(&e))?;
    let none = ModMask::from(0u16);
    let group = u8::try_from(group).map_err(|e| e.to_string())?;
    let result = conn
        .xkb_latch_lock_state(
            core_kbd(),
            none,
            none,
            true,
            xkb::Group::from(group),
            none,
            false,
            0,
        )
        .map_err(|e| err(&e))?
        .check()
        .map_err(|e| err(&e));
    result
}

pub fn command(args: &[&str]) -> Result<(), String> {
    if crate::session::is_gnome() {
        return gnome_command(args);
    }
    let (count, group) = {
        let guard = STATE.lock().unwrap_or_else(|e| e.into_inner());
        let st = guard.as_ref().ok_or("keyboard: X keyboard not available")?;
        (st.layouts.len(), st.group)
    };
    match args {
        ["next"] if count > 1 => lock_group((group + 1) % count),
        ["next"] => Ok(()),
        ["set", index] => {
            let i: usize = index
                .parse()
                .map_err(|_| "keyboard: set expects an index")?;
            if i >= count {
                return Err("keyboard: no such layout".into());
            }
            lock_group(i)
        }
        _ => Err("keyboard: expected next | set INDEX".into()),
    }
}

/// GNOME keeps its own order and its own idea of the current one.
fn gnome_command(args: &[&str]) -> Result<(), String> {
    let index = |i: &str| i.parse::<u32>().map_err(|_| "keyboard: expected an index".to_owned());
    let (method, arg) = match args {
        ["next"] => ("teclado.siguiente", json!({})),
        ["set", i] => ("teclado.activar", json!({"i": index(i)?})),
        ["add", code] if super::input::valid_layout(code) => ("teclado.lista", json!({"agregar": code})),
        ["remove", i] => ("teclado.lista", json!({"quitar": index(i)?})),
        ["raise", i] => ("teclado.lista", json!({"subir": index(i)?})),
        _ => return Err("keyboard: expected next | set INDEX | add LAYOUT | remove INDEX | raise INDEX".into()),
    };
    super::gnome::call(method, arg).map(|_| ())
}

#[cfg(test)]
mod tests {
    /// The extension's value: `actual` is GNOME's own index, which skips
    /// sources it could not load.
    #[test]
    fn gnome_sources_become_the_layouts() {
        let v = serde_json::json!({"layouts": [{"code": "us", "i": 0}, {"code": "us(intl)", "i": 2}],
            "actual": 2, "caps": true, "num": false});
        let state = super::gnome_state(&v).unwrap();
        assert_eq!(state.layouts, ["us", "us(intl)"]);
        assert_eq!((state.group, state.caps, state.num), (1, true, false));
        assert!(super::gnome_state(&serde_json::Value::Null).is_none());
    }

    /// A virtual keyboard with one layout (wtype, an input method) beside
    /// the real one: only the keyboards that have the layout are switched.
    #[test]
    fn hyprland_switches_the_keyboards_that_have_the_layout() {
        // As Hyprland lists them while wtype types: the virtual one is
        // main, shows the configured layouts and is on its first.
        let devices = serde_json::json!({"keyboards":[
            {"name":"at-translated-set-2-keyboard","layout":"us,latam","active_layout_index":1},
            {"name":"usb-kb","layout":"us,latam,de","active_layout_index":1},
            {"name":"hl-virtual-keyboard-wtype","layout":"us,latam,de","active_keymap":"error",
             "active_layout_index":0,"main":true}]});
        assert_eq!(super::hypr_targets(&devices, 0).len(), 2);
        assert_eq!(super::hypr_targets(&devices, 1), ["at-translated-set-2-keyboard", "usb-kb"]);
        assert_eq!(super::hypr_targets(&devices, 2), ["usb-kb"]);
        // What the bar shows: the real keyboard's group, not the virtual one's.
        let state = super::hypr_state(&devices).unwrap();
        assert_eq!((state.layouts.len(), state.group), (2, 1));
    }

    #[test]
    fn hyprland_main_keyboard_and_active_group() {
        let mut devices = serde_json::json!({"keyboards":[{"layout":"fr"},
            {"main":true,"layout":"es,us","active_keymap":"English (US)","numLock":true}]});
        let state = super::hypr_state(&devices).unwrap();
        assert_eq!(state.layouts, ["es", "us"]);
        assert_eq!(state.group, 1);
        assert!(state.num && !state.caps);
        devices["keyboards"][1]["active_layout_index"] = 0.into();
        assert_eq!(super::hypr_state(&devices).unwrap().group, 0);
    }

    #[test]
    fn hyprland_says_what_changed_of_the_keyboard() {
        let devices = |group: u64, caps: bool, layout: &str| {
            super::hypr_state(&serde_json::json!({"keyboards": [{"main": true, "layout": layout, "active_layout_index": group, "capsLock": caps}]}))
        };
        let says = |a: &Option<super::State>, b: &Option<super::State>| super::news(a.as_ref(), b.as_ref());
        let (us, latam) = (devices(0, false, "us,latam"), devices(1, false, "us,latam"));
        assert_eq!(says(&us, &latam), (false, Some(super::display_name("latam"))));
        assert_eq!(says(&us, &devices(0, true, "us,latam")), (true, None));
        // At the start, with nothing new and with another list.
        assert_eq!((says(&None, &us), says(&us, &us), says(&latam, &devices(0, false, "es"))), ((false, None), (false, None), (false, None)));
    }

    #[test]
    fn short_names_fit_the_bar() {
        assert_eq!(super::short_name("latam"), "LA");
        assert_eq!(super::short_name("us"), "US");
        assert_eq!(super::short_name("us(intl)"), "US");
        assert_eq!(super::short_name("es:nodeadkeys"), "ES");
    }
}
