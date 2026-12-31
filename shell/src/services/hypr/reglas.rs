//! Where the windows of each app open (Ajustes → Ventanas, `services/rules.rs`)
//! as window rules of Hyprland, in `nosbar.lua`: after them go the dialogs
//! (`nosbar.dialogs`, session.lua), which float whatever their app does, and
//! after all of it `user.lua`. That order is what says who wins, so they are
//! never said with `eval`, which would go last: a change is in the file, and
//! read, half a second later.
//!
//! Method: `reglas.poner {reglas}` (once it is here, Ajustes shows them), only
//! in the session that is ours: another one has no file for them.

use serde_json::Value;

use super::super::{hyprland, rules};
use super::config;
use hyprland::lua_string;

pub fn init() {
    if !config::ours() {
        return;
    }
    super::serve("reglas.poner", |a| {
        // The settings are in their file already, or about to be.
        config::later();
        let all: Vec<Value> = hyprland::query("clients")?;
        for rule in a["reglas"].as_array().into_iter().flatten() {
            for order in now(rule, &all, &hyprland::query::<Vec<Value>>("monitors")?) {
                hyprland::command(&format!("dispatch {order}"))?;
            }
        }
        Ok(Value::Null)
    });
}

/// The rules of `nosbar.lua`. The last one that was added goes last too: of
/// two for the same window it is the one that counts.
pub fn lua(rules: &[rules::Rule]) -> String {
    let mut out = String::new();
    for rule in rules.iter().rev() {
        let mut does = Vec::new();
        if rule.space > 0 {
            does.push(format!("workspace = \"{}{}\"", rule.space, if rule.stay { " silent" } else { "" }));
        }
        if let Some(size) = rule.float {
            does.push("float = true, center = true".into());
            if let Some((w, h)) = size.part() {
                does.push(format!("size = {{ \"monitor_w * {w:.2}\", \"monitor_h * {h:.2}\" }}"));
            }
        }
        if !does.is_empty() {
            // Its dialogs open where it is, as they are.
            out += &format!("hl.window_rule({{ match = {{ class = {}, modal = false }}, {} }})\n", lua_string(&class(rule)), does.join(", "));
        }
    }
    out
}

fn class(rule: &rules::Rule) -> String {
    let names: Vec<String> = rule.classes().into_iter().map(config::exactly).collect();
    format!("(?i)^({})$", names.join("|"))
}

/// What a rule that was just changed does to the window its app has: if there
/// are several they stay where the user has them.
fn now(rule: &Value, clients: &[Value], monitors: &[Value]) -> Vec<String> {
    let (moves, floats) = (rule["mueve"] == true, rule["flota_ya"] == true);
    let is = |c: &Value, key: &str| {
        let class = c[key].as_str().unwrap_or_default();
        rule["clases"].as_array().into_iter().flatten().any(|n| n.as_str().is_some_and(|n| n.eq_ignore_ascii_case(class)))
    };
    let mut own = clients.iter().filter(|c| c["mapped"] != false && (is(c, "class") || is(c, "initialClass")));
    let (Some(c), None, true) = (own.next(), own.next(), moves || floats) else { return Vec::new() };
    let Some(address) = c["address"].as_str() else { return Vec::new() };
    let window = lua_string(&format!("address:{address}"));
    let mut out = Vec::new();
    if moves && c["workspace"]["id"] != rule["espacio"] {
        out.push(format!("hl.dsp.window.move({{ window = {window}, workspace = \"{}\", follow = false }})", rule["espacio"]));
    }
    if floats {
        let on = rule["flota"] == true;
        if c["floating"] != on {
            out.push(format!("hl.dsp.window.float({{ window = {window}, action = \"{}\" }})", if on { "on" } else { "off" }));
        }
        if let Some((w, h)) = on.then(|| size(rule, c, monitors)).flatten() {
            out.push(format!("hl.dsp.window.resize({{ window = {window}, x = {w}, y = {h} }})"));
            out.push(format!("hl.dsp.window.center({{ window = {window} }})"));
        }
    }
    out
}

/// In the pixels of the desktop, on the monitor the window is on.
fn size(rule: &Value, client: &Value, monitors: &[Value]) -> Option<(i64, i64)> {
    let (w, h) = (rule["ancho"].as_f64()?, rule["alto"].as_f64()?);
    let m = monitors.iter().find(|m| m["id"] == client["monitor"])?;
    let (mut wide, mut tall, scale) = (m["width"].as_f64()?, m["height"].as_f64()?, m["scale"].as_f64().filter(|s| *s > 0.0)?);
    if m["transform"].as_u64().is_some_and(|t| t % 2 == 1) {
        std::mem::swap(&mut wide, &mut tall);
    }
    Some(((wide / scale * w).round() as i64, (tall / scale * h).round() as i64))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_rule_is_one_of_hyprland() {
        let all = rules::parse("spotify.desktop|Spotify|spotifast=5 stay, org.gnome.Nautilus.desktop|nautilus=float medium, calc=3 float, added.desktop=");
        let text = lua(&all);
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(
            lines,
            [
                r#"hl.window_rule({ match = { class = "(?i)^(calc)$", modal = false }, workspace = "3", float = true, center = true })"#,
                r#"hl.window_rule({ match = { class = "(?i)^(org\\.gnome\\.Nautilus|nautilus)$", modal = false }, float = true, center = true, size = { "monitor_w * 0.68", "monitor_h * 0.72" } })"#,
                r#"hl.window_rule({ match = { class = "(?i)^(spotify|spotifast)$", modal = false }, workspace = "5 silent" })"#,
            ]
        );
        assert_eq!(lua(&[]), "");
    }

    #[test]
    fn the_one_window_of_an_app_goes_at_once() {
        let monitors = [json!({"id": 1, "width": 2560, "height": 1600, "scale": 1.3333333, "transform": 0}), json!({"id": 2, "width": 1920, "height": 1080, "scale": 1.0, "transform": 1})];
        let client = |address: &str, class: &str, space: i64, floating: bool, monitor: i64| json!({"address": address, "class": class, "initialClass": class, "workspace": {"id": space}, "floating": floating, "monitor": monitor});
        let rule = |mueve: bool, flota: bool, ya: bool| json!({"clases": ["Spotify"], "espacio": 5, "flota": flota, "ancho": 0.5, "alto": 0.6, "mueve": mueve, "flota_ya": ya});
        let one = [client("0x1", "spotify", 2, false, 1), client("0x2", "kitty", 1, false, 1)];
        assert_eq!(now(&rule(true, false, false), &one, &monitors), [r#"hl.dsp.window.move({ window = "address:0x1", workspace = "5", follow = false })"#]);
        let floats = now(&rule(false, true, true), &one, &monitors);
        assert_eq!(
            floats,
            [
                r#"hl.dsp.window.float({ window = "address:0x1", action = "on" })"#,
                r#"hl.dsp.window.resize({ window = "address:0x1", x = 960, y = 720 })"#,
                r#"hl.dsp.window.center({ window = "address:0x1" })"#,
            ]
        );
        // On a monitor that stands, by its sides as they are seen.
        assert!(now(&rule(false, true, true), &[client("0x1", "spotify", 5, true, 2)], &monitors)[0].contains("x = 540, y = 1152"));
        // Nothing new, or several of them: they stay where they are.
        assert!(now(&rule(false, true, false), &one, &monitors).is_empty());
        let two = [one[0].clone(), client("0x3", "Spotify", 3, false, 1)];
        assert!(now(&rule(true, true, true), &two, &monitors).is_empty());
        assert!(now(&rule(true, false, false), &[client("0x1", "spotify", 5, false, 1)], &monitors).is_empty(), "it is there");
        assert_eq!(now(&rule(false, false, true), &[client("0x1", "spotify", 5, true, 1)], &monitors), [r#"hl.dsp.window.float({ window = "address:0x1", action = "off" })"#]);
    }
}
