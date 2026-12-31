//! The first time there are no files: what the user has on GNOME, so the
//! keyboard, the pointer, the monitor and their own shortcuts are the same
//! here from the first login. Read once, and kept in `nosbar.json`.

use std::collections::{BTreeMap, HashMap};

use serde_json::{json, Value};

use super::super::super::{input, terminal, util};
use super::Own;

/// `gsettings list-recursively SCHEMA`: its values as GVariant text. Empty
/// without GNOME's schemas.
fn values(schema: &str) -> HashMap<String, String> {
    let out = util::command("gsettings").args(["list-recursively", schema]).output();
    let text = out.ok().filter(|o| o.status.success()).map(|o| String::from_utf8_lossy(&o.stdout).into_owned()).unwrap_or_default();
    text.lines()
        .filter_map(|l| {
            let (_, rest) = l.split_once(' ')?;
            let (key, value) = rest.split_once(' ')?;
            Some((key.to_owned(), value.to_owned()))
        })
        .collect()
}

/// The strings of a GVariant's text: `['<Super>g', "it's"]`.
fn texts(v: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut chars = v.chars();
    while let Some(quote) = chars.by_ref().find(|c| matches!(c, '\'' | '"')) {
        let mut text = String::new();
        while let Some(c) = chars.next().filter(|c| *c != quote) {
            text.push(if c == '\\' { chars.next().unwrap_or(c) } else { c });
        }
        out.push(text);
    }
    out
}

fn number(v: Option<&String>) -> Option<f64> {
    v?.rsplit(' ').next()?.parse().ok()
}

const MEDIA: &str = "org.gnome.settings-daemon.plugins.media-keys";

/// The commands the user gave a key in GNOME's Settings.
pub fn own() -> Vec<Own> {
    let paths = values(MEDIA).get("custom-keybindings").map(|v| texts(v)).unwrap_or_default();
    paths
        .iter()
        .filter_map(|path| {
            let v = values(&format!("{MEDIA}.custom-keybinding:{path}"));
            let one = |key: &str| v.get(key).and_then(|v| texts(v).into_iter().next()).unwrap_or_default();
            let id = path.trim_end_matches('/').rsplit('/').next()?.to_owned();
            let own = Own { id, name: one("name"), keys: Some(one("binding")).filter(|k| !k.is_empty()).into_iter().collect(), command: one("command") };
            (!own.command.is_empty()).then_some(own)
        })
        .collect()
}

/// A session without a key for the terminal is a session with no way out.
pub fn with_terminal(mut own: Vec<Own>) -> Vec<Own> {
    let key = "<Super>Return";
    let taken = own.iter().any(|o| o.keys.iter().any(|k| k.eq_ignore_ascii_case(key)));
    let command = terminal::found();
    if !taken && !command.is_empty() {
        own.push(Own { id: "terminal".into(), name: "Terminal".into(), keys: vec![key.into()], command });
    }
    own
}

/// Of GNOME's file, the laptop's panel alone (it has two names, by which
/// card moves it). The others are placed when they are plugged in.
pub fn monitors() -> BTreeMap<String, Value> {
    std::fs::read_to_string(crate::settings::config_dir().join("monitors.xml")).map(|xml| panels(&xml)).unwrap_or_default()
}

fn panels(xml: &str) -> BTreeMap<String, Value> {
    let mut out = BTreeMap::new();
    for part in xml.split("<configuration>").skip(1) {
        let part = part.split("</configuration>").next().unwrap_or(part);
        if part.matches("<logicalmonitor>").count() != 1 {
            continue;
        }
        let tag = |name: &str| part.split_once(&format!("<{name}>"))?.1.split_once('<').map(|(v, _)| v.trim());
        let num = |name: &str| tag(name)?.parse::<f64>().ok();
        let Some(name) = tag("connector").filter(|n| super::outputs::is_internal(n)) else { continue };
        let (Some(w), Some(h), Some(rate), Some(scale)) = (num("width"), num("height"), num("rate"), num("scale")) else { continue };
        let scale = super::outputs::hypr_scale(w as u16, h as u16, scale);
        out.insert(
            name.to_owned(),
            json!({"output": name, "mode": format!("{w}x{h}@{rate:.3}"), "position": "0x0", "scale": (scale * 1e6).round() / 1e6}),
        );
    }
    out
}

/// The keyboard, the touchpad, the mouse and the cursor.
pub fn start() -> Value {
    let (sources, keys) = (values("org.gnome.desktop.input-sources"), values("org.gnome.desktop.peripherals.keyboard"));
    let (pad, mouse) = (values("org.gnome.desktop.peripherals.touchpad"), values("org.gnome.desktop.peripherals.mouse"));
    let desktop = values("org.gnome.desktop.interface");
    // [('xkb', 'us'), ('xkb', 'es+nodeadkeys')]; IBus's engines are not ours.
    let list = sources.get("sources").map(|v| texts(v)).unwrap_or_default();
    let mut layouts: Vec<String> = list
        .chunks_exact(2)
        .filter(|s| s[0] == "xkb")
        .map(|s| match s[1].split_once('+') {
            Some((layout, variant)) => format!("{layout}({variant})"),
            None => s[1].clone(),
        })
        .collect();
    let mut options = sources.get("xkb-options").map(|v| texts(v).join(",")).unwrap_or_default();
    if layouts.is_empty() {
        (layouts, options) = std::fs::read_to_string("/etc/X11/xorg.conf.d/00-keyboard.conf").map(|t| localed(&t)).unwrap_or_default();
    }
    if layouts.is_empty() {
        layouts.push("us".into());
    }
    let flag = |v: &HashMap<String, String>, key: &str, or: bool| v.get(key).map_or(or, |v| v == "true");
    json!({
        "layouts": input::join_layouts(&layouts),
        "options": options,
        "delay": number(keys.get("delay")).unwrap_or(400.0) as u64,
        "rate": (1000.0 / number(keys.get("repeat-interval")).unwrap_or(33.0).max(1.0)).round() as u64,
        "natural": flag(&pad, "natural-scroll", true),
        "tap": flag(&pad, "tap-to-click", true),
        "fingers": pad.get("click-method").is_none_or(|m| !m.contains("areas")),
        "touchpad_speed": number(pad.get("speed")).unwrap_or(0.0),
        "mouse_speed": number(mouse.get("speed")).unwrap_or(0.0),
        "cursor": desktop.get("cursor-theme").and_then(|v| texts(v).into_iter().next()),
        "cursor_size": number(desktop.get("cursor-size")).unwrap_or(24.0) as u64,
    })
}

/// What `localectl` keeps for X11.
fn localed(conf: &str) -> (Vec<String>, String) {
    let option = |name: &str| {
        let line = conf.lines().find(|l| l.contains(&format!("\"{name}\"")))?;
        line.split('"').nth(3).map(str::to_owned)
    };
    let list = input::from_layout_variant(&option("XkbLayout").unwrap_or_default(), &option("XkbVariant").unwrap_or_default());
    (list, option("XkbOptions").unwrap_or_default())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_gvariant_gives_its_texts() {
        assert_eq!(texts("[('xkb', 'us'), ('xkb', 'es+nodeadkeys')]"), ["xkb", "us", "xkb", "es+nodeadkeys"]);
        assert_eq!(texts(r#"["it's \"so\"", 'b']"#), [r#"it's "so""#, "b"]);
        assert!(texts("@as []").is_empty() && texts("'cut").len() == 1);
        assert_eq!((number(Some(&"uint32 500".into())), number(Some(&"-0.2".into())), number(Some(&"x".into()))), (Some(500.0), Some(-0.2), None));
    }

    #[test]
    fn there_is_always_a_key_for_the_terminal() {
        let own = with_terminal(Vec::new());
        assert_eq!(own.len(), usize::from(!terminal::found().is_empty()));
        assert!(own.iter().all(|o| o.keys == ["<Super>Return"]));
        // The user's own stays as it is, and is the only one.
        let kitty = Own { id: "custom3".into(), keys: vec!["<Super>return".into()], command: "kitty".into(), ..Own::default() };
        assert_eq!(with_terminal(vec![kitty.clone()]), [kitty]);
    }

    #[test]
    fn only_the_panel_comes_from_gnome() {
        let one = |name: &str, more: &str| {
            format!(
                "<configuration><logicalmonitor><x>0</x><scale>1.3333333730697632</scale><monitor><monitorspec><connector>{name}</connector></monitorspec>\
                 <mode><width>2560</width><height>1600</height><rate>240.000</rate></mode></monitor></logicalmonitor>{more}</configuration>"
            )
        };
        let xml = format!("<monitors>{}{}{}</monitors>", one("eDP-2", ""), one("HDMI-1", ""), one("eDP-1", "<logicalmonitor></logicalmonitor>"));
        let got = panels(&xml);
        assert_eq!(got.keys().collect::<Vec<_>>(), ["eDP-2"]);
        assert_eq!(got["eDP-2"], json!({"output": "eDP-2", "mode": "2560x1600@240.000", "position": "0x0", "scale": 1.333333}));
        assert!(panels("<monitors><configuration><logicalmonitor>").is_empty());
    }

    #[test]
    fn the_system_keyboard_is_read() {
        let conf = "Section \"InputClass\"\n  Option \"XkbLayout\" \"us,latam\"\n  Option \"XkbVariant\" \"intl,\"\n  Option \"XkbOptions\" \"terminate:ctrl_alt_bksp\"\nEndSection\n";
        assert_eq!(localed(conf), (vec!["us(intl)".to_owned(), "latam".into()], "terminate:ctrl_alt_bksp".into()));
        assert_eq!(localed(""), (Vec::new(), String::new()));
    }
}
