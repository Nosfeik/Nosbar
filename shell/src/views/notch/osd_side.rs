//! The osd while the bar stands on a side: a narrow box out of the edge
//! across from it, with the level standing up, its number and its icon. With
//! the bar on top it comes out of the notch (`note`).

use super::super::pildora::osd::{glyph as osd_glyph, PROFILES};
use super::super::{osd, Msg, State};
use super::kit::{self as k, ic};
use super::pieces::{self, size, Level, Track};
use super::{data, dock, frame, note, pop_battery, OSD};
use crate::theme;
use crate::ui::{self, tween, Align, Element, FontWeight, Radius, Screen};

/// How long it stays after the last key.
const MS: u64 = 1500;
const TIMER: &str = "notch/osd/gone";
const LEVEL_KEY: &str = "notch_osd/level";
const PROFILE_KEY: &str = "notch_osd/profile";

/// The box of an icon, as wide as the level.
const TILE: f32 = size::MAIN;
const LONG: f32 = 240.0;
/// What the shell only says in words.
const WORDS: f32 = 200.0;

#[derive(Default)]
pub struct Model {
    on: bool,
    /// Caps Lock and not the topic `osd`.
    lock: bool,
}

pub fn shown(st: &State) -> bool {
    st.notch.osd.on && frame::across(st).is_some()
}

pub fn show(st: &mut State, lock: bool) -> Vec<Msg> {
    let m = &mut st.notch.osd;
    if !m.on || m.lock != lock {
        // Not from the level of something else.
        tween::forget(OSD);
    }
    *m = Model { on: true, lock };
    vec![Msg::Arm(TIMER, MS)]
}

pub fn hide(st: &mut State) -> Vec<Msg> {
    if std::mem::take(&mut st.notch.osd.on) { vec![Msg::Disarm(TIMER)] } else { Vec::new() }
}

pub fn timer(st: &mut State, _id: &'static str) -> Vec<Msg> {
    st.notch.osd.on = false;
    Vec::new()
}

/// What it says, and its size.
fn content(st: &State) -> (Element<Msg>, f32, f32) {
    let tile = |code: &str, on: bool| {
        ui::row(vec![k::glyph(code, size::TILE_ICON).expand(true)]).with(|s| {
            (s.width, s.height) = (Some(TILE), Some(TILE));
            s.radius = Radius::all(size::BOX_R);
            if theme::is_glass() {
                // As any switch of the menus: the accent, or the veil of one that is off.
                s.radius = Radius::all(TILE / 2.0);
                s.fill(if on { k::gel() } else { k::clear() });
                s.color = Some(if on { k::on_accent() } else { pieces::dim() });
                return;
            }
            s.background = Some(if on { pieces::on_soft().0 } else { k::common() });
            s.color = Some(if on { k::accent() } else { pieces::dim() });
        })
    };
    if st.notch.osd.lock {
        return (tile(CAPS, osd::caps(st)), TILE, TILE);
    }
    let now = osd::shown(st);
    if now.kind == "profile" {
        return profiles(data(st, "rog")["profile"].as_u64());
    }
    let code = match now.kind {
        // Without a level it is a keyboard, or its layout.
        "keyboard" if now.level.is_some() => ic::KEY_LIGHT,
        _ => osd_glyph(&now),
    };
    let Some(level) = now.level else {
        if now.label.is_empty() {
            return (tile(code, !now.muted), TILE, TILE);
        }
        let label = k::label(now.label, size::NAME, FontWeight::Bold).valign(Align::Center);
        let (own, label) = super::super::settings::natural_width(label);
        let w = TILE + size::AIR + own.ceil().min(WORDS);
        return (ui::row(vec![tile(code, !now.muted), label.expand(true)]).spacing(size::AIR), w, TILE);
    };
    let says = format!("{level:.0}");
    let level = Level { icon: Some(pieces::level_icon(code).arrives("off", now.muted)), ..note::osd_level(level, now.muted, Track::new(), LEVEL_KEY, &says) };
    (pieces::standing(level, LONG), TILE, LONG)
}
const CAPS: &str = "\u{e522}";

/// The three of them, each in its box, and the accent that slides to the one
/// in use.
fn profiles(now: Option<u64>) -> (Element<Msg>, f32, f32) {
    let (tile, gap) = (ui::whole(TILE), ui::whole(size::BETWEEN));
    let step = tile + gap;
    let long = step * PROFILES.len() as f32 - gap;
    let at = PROFILES.iter().position(|(id, _)| Some(*id) == now);
    // On glass its ends go apart as it moves, as the lens of the tabs.
    let ends = at.map(|i| {
        let to = i as f32 * step;
        if theme::is_glass() { k::leans(PROFILE_KEY, to, 0.25) } else { let y = tween::value(PROFILE_KEY, to, k::MS); (y, y) }
    });
    let boxed = |y: f32| {
        ui::row(vec![]).with(|s| {
            (s.width, s.height) = (Some(TILE), Some(TILE));
            s.margin.top = y;
            s.radius = Radius::all(size::CELL_R);
        })
    };
    let mut parts: Vec<Element<Msg>> = (0..PROFILES.len()).map(|i| boxed(i as f32 * step).with(|s| s.fill(if theme::is_glass() { ui::Color::TRANSPARENT.into() } else { k::well() }))).collect();
    parts.extend(ends.map(|(y, last)| boxed(y).with(|s| {
        s.height = Some(tile + (last - y));
        s.fill(k::picked());
    })));
    parts.extend(PROFILES.iter().enumerate().map(|(i, (id, _))| {
        let y = i as f32 * step;
        let under = ends.map_or(0.0, |(a, b)| ((b + tile).min(y + tile) - a.max(y)).clamp(0.0, tile) / tile);
        ui::row(vec![k::glyph(pop_battery::profile_icon(*id), size::TILE_ICON).expand(true)]).with(|s| {
            (s.width, s.height) = (Some(TILE), Some(TILE));
            s.margin.top = y;
            s.color = Some(k::on_row().mix(pieces::dim(), under));
        })
    }));
    let parts = parts.into_iter().map(|e| e.halign(Align::Start).valign(Align::Start)).collect();
    let all = ui::overlay(parts).with(|s| {
        if theme::is_glass() {
            // In one box, as any segments.
            s.fill(ui::Fill::drop(k::container(), 1.0));
            s.radius = Radius::all(tile / 2.0);
        }
    });
    (all, tile, long)
}

pub fn view(st: &State, screen: Screen) -> Element<Msg> {
    let Some(edge) = frame::across(st) else { return ui::spacer() };
    let (e, w, h) = content(st);
    // The power menu or the tools may be there too.
    let past = frame::taken(st, screen, edge);
    // Beside the dock, or what else is there, it floats: a line all around.
    let free = past > 0.0 || dock::room(st, edge) > 0.0;
    let air = pieces::around(Some(edge).filter(|_| !free));
    frame::from_edge(st, screen, edge, past, e, (w + air.left + air.right, h + air.top + air.bottom), OSD, air)
}

/// For the picture of the tests.
#[cfg(test)]
pub fn side_of(st: &State) -> Option<ui::Side> {
    frame::across(st).filter(|_| shown(st))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::{self as cfg, Settings, Val};
    use crate::views::{BarPos, ShellApp};
    use crate::ui::{App, Effect, Side};
    use serde_json::json;

    fn app(pos: &str) -> ShellApp {
        let mut s = Settings::builtin();
        s.set("notch.enabled", Val::Str("on".into())).unwrap();
        s.set("bar.position", Val::Str(pos.into())).unwrap();
        cfg::install(s);
        let mut app = ShellApp::new();
        app.st.pos = BarPos::parse(pos).unwrap();
        app.bar_open = true;
        app
    }

    #[test]
    fn its_window_opens_with_a_level_and_closes_with_its_timer() {
        let mut app = app("left");
        let windows = |app: &ShellApp| App::windows(app).iter().any(|w| w.name == OSD);
        let told = |fx: Vec<Effect>| fx.iter().any(|f| matches!(f, Effect::WindowsChanged));
        assert!(!windows(&app));
        app.on_topic("osd", &json!({"kind": "volume", "level": 40, "seq": 1}));
        let fx = app.take_effects();
        assert!(windows(&app), "no window");
        assert!(told(fx), "nobody was told");
        let fx = app.on_timer(TIMER);
        assert!(told(fx) && !windows(&app));
        cfg::install(Settings::builtin());
    }

    #[test]
    fn it_comes_out_across_from_a_bar_that_stands() {
        for (pos, side) in [("left", Some(Side::Right)), ("right", Some(Side::Left)), ("top", None)] {
            let mut app = app(pos);
            let st = &mut app.st;
            st.topics.insert("osd", json!({"kind": "volume", "level": 40}));
            super::super::note::topic(st, "osd");
            assert_eq!(side_of(st), side, "{pos}");
            assert_eq!(super::super::note::shown(st), side.is_none(), "{pos}");
            st.topics.insert("osd", json!({"kind": "none"}));
            super::super::note::topic(st, "osd");
            assert!(!shown(st));
        }
        cfg::install(Settings::builtin());
    }
}
