//! GNOME Shell's OSD, drawn by us (gnome/…/modulos/osd.js): what it would
//! show, as the bus topic `osd`. On Hyprland the keys are ours and most say
//! it themselves (pulse.rs, brightness.rs); what comes by the topic is the
//! rest (the layout of the keyboard, the microphone).

use serde_json::{json, Value};
use std::sync::atomic::{AtomicU64, Ordering};

use super::gnome;

pub fn start() {
    if !gnome::bridged() {
        return;
    }
    static SEQ: AtomicU64 = AtomicU64::new(0);
    gnome::subscribe("osd", |v| {
        crate::bus::publish("osd", &event(v, SEQ.fetch_add(1, Ordering::Relaxed) + 1));
    });
    if gnome::serves("osd.listo") {
        gnome::send("osd.listo", Value::Null);
    }
}

fn percent(v: f64) -> i64 {
    (v * 100.0).round() as i64
}

/// `{icono, texto, nivel, max}` → `{kind, seq, icon, label?, level?, muted}`;
/// `{fuera: true}` → kind "none".
fn event(v: &Value, seq: u64) -> Value {
    if v["fuera"] == true {
        return json!({"kind": "none", "seq": seq});
    }
    let icon = v["icono"].as_str().unwrap_or("");
    let level = v["nivel"].as_f64().map(|n| percent(n.max(0.0)));
    let mut out = json!({
        "kind": kind(icon),
        "seq": seq,
        "icon": icon,
        "muted": icon.contains("-muted") || icon.contains("-disabled"),
    });
    if let Some(level) = level {
        out["level"] = json!(level);
    }
    if let Some(label) = v["texto"].as_str().filter(|t| !t.is_empty()) {
        out["label"] = json!(label);
    }
    out
}

/// What an icon of the OSD is about. The names are GNOME's own.
fn kind(icon: &str) -> &'static str {
    const KINDS: [(&str, &str); 9] = [
        ("audio-volume", "volume"),
        ("audio-headphones", "volume"),
        ("audio-headset", "volume"),
        ("audio-speakers", "volume"),
        ("microphone", "mic"),
        ("audio-input-microphone", "mic"),
        ("display-brightness", "brightness"),
        ("keyboard-brightness", "keyboard"),
        ("input-keyboard", "keyboard"),
    ];
    KINDS.iter().find(|(name, _)| icon.starts_with(name)).map_or("other", |(_, k)| k)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn events_say_what_moved_and_how_much() {
        let of = |v: Value| event(&v, 7);
        assert_eq!(
            of(json!({"icono": "audio-volume-high-symbolic", "texto": "", "nivel": 0.55, "max": 1})),
            json!({"kind": "volume", "seq": 7, "icon": "audio-volume-high-symbolic", "muted": false, "level": 55})
        );
        // Amplified above 100 %.
        assert_eq!(of(json!({"icono": "audio-volume-overamplified-symbolic", "nivel": 1.2, "max": 1.5}))["level"], 120);
        let muted = of(json!({"icono": "audio-volume-muted-symbolic", "nivel": 0.0}));
        assert_eq!((&muted["kind"], &muted["muted"]), (&json!("volume"), &json!(true)));
        assert_eq!(of(json!({"icono": "microphone-sensitivity-muted-symbolic"}))["kind"], "mic");
        assert_eq!(of(json!({"icono": "display-brightness-symbolic", "nivel": 0.3}))["kind"], "brightness");
        assert_eq!(of(json!({"icono": "keyboard-brightness-symbolic", "nivel": 0.3}))["kind"], "keyboard");
        let other = of(json!({"icono": "airplane-mode-symbolic", "texto": "Modo avión", "nivel": null}));
        assert_eq!((&other["kind"], &other["label"], other.get("level")), (&json!("other"), &json!("Modo avión"), None));
        assert_eq!(of(json!({"fuera": true})), json!({"kind": "none", "seq": 7}));
    }
}
