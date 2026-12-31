//! Adapt Hyprland's logical monitor geometry to the common settings model.
use super::{Mode, OutCfg, Output};
use crate::services::hypr::config;
use crate::services::hyprland::{self, lua_string, Syntax};
use serde_json::Value;

fn mode(s: &str, id: u32) -> Option<Mode> {
    let (name, hz) = s.split_once('@')?;
    let (w, h) = super::parse_res(name)?;
    let rate = hz.trim_end_matches("Hz").parse::<f64>().ok()?;
    (rate.is_finite() && rate > 0.).then(|| Mode {
        id,
        name: name.into(),
        w,
        h,
        rate,
    })
}

/// `all`: to know by its name the one it mirrors.
fn output(m: &Value, primary: bool, all: &[Value]) -> Option<Output> {
    let name = m["name"].as_str()?.to_owned();
    let mut modes: Vec<_> = m["availableModes"]
        .as_array()
        .into_iter()
        .flatten()
        .enumerate()
        .filter_map(|(i, s)| mode(s.as_str()?, i as u32))
        .collect();
    let preferred = modes.first().map(|m| m.id);
    if m["disabled"] == true {
        return Some(Output {
            name,
            modes,
            preferred,
            transform: 1.,
            ..Output::default()
        });
    }
    let w = u16::try_from(m["width"].as_u64()?).ok()?;
    let h = u16::try_from(m["height"].as_u64()?).ok()?;
    let rate = m["refreshRate"].as_f64()?;
    let scale = m["scale"].as_f64().filter(|s| *s > 0.)?;
    let id = modes
        .iter()
        .find(|a| (a.w, a.h) == (w, h) && (a.rate - rate).abs() < 0.01)
        .map(|a| a.id)
        .unwrap_or_else(|| {
            modes.push(Mode {
                id: u32::MAX,
                name: format!("{w}x{h}"),
                w,
                h,
                rate,
            });
            u32::MAX
        });
    let rotation = m["transform"].as_u64().unwrap_or(0) as u32;
    let turned = rotation % 2 == 1;
    let (w, h) = if turned { (h, w) } else { (w, h) };
    // By its number, as text; "none" is no one's.
    let mirror = m["mirrorOf"].as_str().and_then(|of| all.iter().find(|a| a["id"].as_i64().is_some_and(|id| id.to_string() == of)));
    Some(Output {
        name,
        modes,
        preferred,
        enabled: true,
        primary,
        x: i32::try_from(m["x"].as_i64()?).ok()?,
        y: i32::try_from(m["y"].as_i64()?).ok()?,
        w: (f64::from(w) / scale).round() as u32,
        h: (f64::from(h) / scale).round() as u32,
        transform: 1. / scale,
        mode: Some(id),
        turned,
        rotation,
        mirror: mirror.and_then(|a| a["name"].as_str()).unwrap_or_default().to_owned(),
        ..Output::default()
    })
}

/// The monitors, and the name of the focused one (it follows the pointer).
pub(super) fn read() -> Result<(Vec<Output>, Option<String>), String> {
    let monitors: Vec<Value> = hyprland::query("monitors all")?;
    let on = monitors.iter().filter(|m| m["disabled"] != true).filter_map(|m| m["name"].as_str());
    let main = crate::services::places::main_of(on);
    let primary = main.and_then(|main| monitors.iter().position(|m| m["name"] == main));
    let focused = monitors
        .iter()
        .find(|m| m["focused"] == true && m["disabled"] != true)
        .and_then(|m| m["name"].as_str())
        .map(str::to_owned);
    let outs = monitors
        .iter()
        .enumerate()
        .map(|(i, m)| {
            output(m, Some(i) == primary, &monitors).ok_or_else(|| "invalid Hyprland monitor".to_string())
        })
        .collect::<Result<_, _>>()?;
    Ok((outs, focused))
}

fn rule(syntax: Syntax, c: &OutCfg) -> String {
    let transform = c.rotation;
    let mode = format!("{}x{}@{:.2}", c.w, c.h, c.rate);
    let position = format!("{}x{}", c.x, c.y);
    match syntax {
        Syntax::Lua => {
            let output = lua_string(&c.name);
            let scale = c.scale;
            format!(
                r#"eval hl.monitor({{ output = {output}, mode = "{mode}", position = "{position}", scale = {scale}, transform = {transform}, mirror = "", disabled = false }})"#
            )
        }
        Syntax::Classic => {
            let mut line = format!("keyword monitor {},{mode},{position},{}", c.name, c.scale);
            if transform != 0 {
                line.push_str(&format!(",transform,{transform}"));
            }
            line
        }
    }
}

fn disable_rule(syntax: Syntax, name: &str) -> String {
    match syntax {
        Syntax::Lua => format!(
            "eval hl.monitor({{ output = {}, disabled = true }})",
            lua_string(name)
        ),
        Syntax::Classic => format!("keyword monitor {name},disable"),
    }
}

pub(super) fn disable(name: &str) -> Result<(), String> {
    let _turn = config::turn();
    hyprland::command(&disable_rule(hyprland::syntax()?, name))
}

/// Turn it on, or stop mirroring: as it was the last time it was on by itself.
fn enable_rule(syntax: Syntax, name: &str, kept: Option<Value>) -> String {
    let kept = kept.unwrap_or(Value::Null);
    let text = |key: &str, or: &str| kept[key].as_str().unwrap_or(or).to_owned();
    let (mode, position) = (text("mode", "preferred"), text("position", "auto"));
    let scale = kept["scale"].as_f64().map_or("auto".to_owned(), |s| s.to_string());
    match syntax {
        Syntax::Lua => {
            let scale = if scale == "auto" { "\"auto\"".to_owned() } else { scale };
            let (transform, output) = (kept["transform"].as_u64().unwrap_or(0), lua_string(name));
            format!(
                r#"eval hl.monitor({{ output = {output}, mode = {}, position = {}, scale = {scale}, transform = {transform}, mirror = "", disabled = false }})"#,
                lua_string(&mode),
                lua_string(&position)
            )
        }
        Syntax::Classic => format!("keyword monitor {name},{mode},{position},{scale}"),
    }
}

pub(super) fn enable(name: &str) -> Result<(), String> {
    let _turn = config::turn();
    let monitors: Vec<Value> = hyprland::query("monitors all")?;
    let kept = monitors.iter().find(|m| m["name"] == name).and_then(config::kept);
    hyprland::command(&enable_rule(hyprland::syntax()?, name, kept))
}

/// The others show what `of` does.
pub(super) fn mirror(name: &str, of: &str) -> Result<(), String> {
    let _turn = config::turn();
    hyprland::command(&match hyprland::syntax()? {
        Syntax::Lua => format!(
            r#"eval hl.monitor({{ output = {}, mode = "preferred", position = "auto", scale = 1, mirror = {}, disabled = false }})"#,
            lua_string(name),
            lua_string(of)
        ),
        Syntax::Classic => format!("keyword monitor {name},preferred,auto,1,mirror,{of}"),
    })
}

pub(super) fn apply(cfgs: &[OutCfg]) -> Result<(), String> {
    let _turn = config::turn();
    let syntax = hyprland::syntax()?;
    cfgs.iter().try_for_each(|c| hyprland::command(&rule(syntax, c)))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn disable_monitor() {
        assert_eq!(
            disable_rule(Syntax::Lua, "WAYLAND-1"),
            r#"eval hl.monitor({ output = "WAYLAND-1", disabled = true })"#
        );
        assert_eq!(
            disable_rule(Syntax::Classic, "DP-1"),
            "keyword monitor DP-1,disable"
        );
    }

    #[test]
    fn logical_geometry_and_rules() {
        let m = serde_json::json!({"name":"DP-1","width":2560,"height":1440,"refreshRate":59.951,
            "x":-2048,"y":0,"scale":1.25,"availableModes":["2560x1440@59.95Hz","bad","1920x1080@60.00Hz"]});
        let o = output(&m, true, &[]).unwrap();
        assert_eq!((o.w, o.h), (2048, 1152));
        assert_eq!(o.modes.len(), 2);
        assert_eq!(o.mode, o.preferred);
        let mut cfg = o.config(1.).unwrap();
        assert_eq!(
            rule(Syntax::Lua, &cfg),
            r#"eval hl.monitor({ output = "DP-1", mode = "2560x1440@59.95", position = "-2048x0", scale = 1.25, transform = 0, mirror = "", disabled = false })"#
        );
        assert_eq!(
            rule(Syntax::Classic, &cfg),
            "keyword monitor DP-1,2560x1440@59.95,-2048x0,1.25"
        );
        cfg.rotation = 1;
        assert!(rule(Syntax::Lua, &cfg).contains("transform = 1"));
        assert!(rule(Syntax::Classic, &cfg).ends_with(",transform,1"));
        let disabled = output(&serde_json::json!({"name":"DP-1","disabled":true}), false, &[]).unwrap();
        assert!(!disabled.enabled);
    }

    #[test]
    fn a_mirror_knows_whose_it_is_and_the_way_back() {
        let one = |id: u32, name: &str, of: &str| {
            serde_json::json!({"id": id, "name": name, "width": 1920, "height": 1080, "refreshRate": 60.0, "x": 0, "y": 0, "scale": 1.0,
                "transform": 1, "mirrorOf": of, "disabled": false})
        };
        let all = [one(1, "eDP-1", "none"), one(2, "HDMI-A-1", "1")];
        let read: Vec<Output> = all.iter().map(|m| output(m, false, &all).unwrap()).collect();
        assert_eq!((read[0].mirror.as_str(), read[1].mirror.as_str()), ("", "eDP-1"));
        assert_eq!((read[0].rotation, read[0].turned, read[0].w, read[0].h), (1, true, 1080, 1920));
        let kept = serde_json::json!({"mode": "1920x1080@60.000", "position": "1920x0", "scale": 1.5, "transform": 2, "mirror": "eDP-1"});
        assert_eq!(
            enable_rule(Syntax::Lua, "HDMI-A-1", Some(kept)),
            r#"eval hl.monitor({ output = "HDMI-A-1", mode = "1920x1080@60.000", position = "1920x0", scale = 1.5, transform = 2, mirror = "", disabled = false })"#
        );
        assert!(enable_rule(Syntax::Lua, "DP-1", None).contains(r#"mode = "preferred", position = "auto", scale = "auto""#));
    }
}
