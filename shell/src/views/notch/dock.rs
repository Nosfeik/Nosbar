//! GNOME's dock (Dash to Dock) lives on the edge across from the bar, or the
//! one `dock.position` says while the bar leaves it. The
//! extension moves it there and says how much of that edge it takes
//! (docs/GNOME.md): what else comes out of it keeps clear of the dock. Ours
//! (`views/dock`) goes to the same place and knows its own room.

use std::sync::Mutex;

use serde_json::{json, Value};

use super::super::{BarPos, State};
use super::{bar, frame, page};
use crate::services::gnome;
use crate::settings as cfg;
use crate::ui::Side;

/// `{side, room: {output: px}}`, what the extension says (`gnome_wm`).
pub const TOPIC: &str = "dock";

/// Where it goes with the bar at `pos`: the edge `wanted` (`dock.position`),
/// or across from the bar if it is the bar's own.
pub fn side(pos: BarPos, wanted: &str) -> Side {
    let edge = match wanted {
        "left" => Side::Left,
        "right" => Side::Right,
        "bottom" => Side::Bottom,
        _ => across(pos),
    };
    if word(edge) == pos.as_str() { across(pos) } else { edge }
}

pub fn across(pos: BarPos) -> Side {
    match pos {
        BarPos::Left => Side::Right,
        BarPos::Right => Side::Left,
        BarPos::Top => Side::Bottom,
        BarPos::Bottom => Side::Top,
    }
}

fn word(side: Side) -> &'static str {
    match side {
        Side::Left => "left",
        Side::Right => "right",
        Side::Top => "top",
        Side::Bottom => "bottom",
    }
}

/// Tell the extension where it goes, and to keep it in while something else
/// comes out of its edge. Only when it changes, and once the bar is `up`:
/// before, nobody has said yet which side is its own.
pub fn sync(st: &State, up: bool) {
    super::contour::sync(st, up);
    if !gnome::serves("dock") {
        return;
    }
    static TOLD: Mutex<Value> = Mutex::new(Value::Null);
    let mut told = TOLD.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(now) = news(st, up, &mut told) {
        gnome::send("dock", now);
    }
}
/// Something of the bar comes out of its edge: it stays in meanwhile.
pub fn quiet(st: &State) -> bool {
    let side = side(st.pos, &cfg::with(|s| s.s("dock.position")));
    page(st).is_some_and(|p| frame::spot(st, p) == frame::Spot::Across(side))
}
/// What there is to tell after what it was `told`.
fn news(st: &State, up: bool, told: &mut Value) -> Option<Value> {
    let side = side(st.pos, &cfg::with(|s| s.s("dock.position")));
    let now = json!({"lado": word(side), "quieto": quiet(st)});
    (up && *told != now).then(|| {
        told.clone_from(&now);
        now
    })
}

/// What it takes now from `side` of the monitor being drawn (px).
pub fn room(st: &State, at: Side) -> f32 {
    if crate::services::dock::own() {
        return super::super::dock::room(st, at, &bar::output());
    }
    let dock = st.topic(TOPIC);
    if dock["side"] != word(at) {
        return 0.0;
    }
    let out = bar::output();
    let room = &dock["room"];
    // Without a name (the tests): the widest.
    let most = || room.as_object().into_iter().flatten().filter_map(|(_, v)| v.as_f64()).fold(0.0, f64::max);
    (if out.is_empty() { most() } else { room[out.as_str()].as_f64().unwrap_or(0.0) }) as f32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_only_takes_its_own_edge_and_monitor() {
        let mut st = super::super::super::ShellApp::new().st;
        assert_eq!(room(&st, Side::Right), 0.0);
        st.topics.insert(TOPIC, json!({"side": "right", "room": {"eDP-1": 76, "DP-1": 0}}));
        assert_eq!((room(&st, Side::Right), room(&st, Side::Left)), (76.0, 0.0));
        assert_eq!(bar::on_output("DP-1", || room(&st, Side::Right)), 0.0);
        assert_eq!(bar::on_output("eDP-1", || room(&st, Side::Right)), 76.0);
    }

    /// The bar doesn't start where the state does, but at the side of the
    /// settings: the dock is built for that one alone.
    #[test]
    fn it_is_told_once_where_it_goes() {
        use crate::settings::{self as cfg, Settings, Val};
        for (pos, lado) in [("top", "bottom"), ("left", "right"), ("right", "left")] {
            let mut s = Settings::builtin();
            s.set("notch.enabled", Val::Str("on".into())).unwrap();
            s.set("bar.position", Val::Str(pos.into())).unwrap();
            cfg::install(s);
            let mut app = super::super::super::ShellApp::new();
            let mut told = Value::Null;
            assert_eq!(news(&app.st, app.bar_open, &mut told), None, "{pos}: there is no bar yet");
            app.bar_command(&["default", "left"]).unwrap();
            assert_eq!(news(&app.st, app.bar_open, &mut told), Some(json!({"lado": lado, "quieto": false})));
            assert_eq!(news(&app.st, app.bar_open, &mut told), None, "{pos}: it knows already");
        }
        cfg::install(Settings::builtin());
    }

    #[test]
    fn it_goes_across_from_the_bar() {
        assert_eq!([BarPos::Left, BarPos::Right, BarPos::Top].map(|p| word(side(p, "auto"))), ["right", "left", "bottom"]);
    }

    /// Never both on one edge: the dock gives way, and comes back when the
    /// bar leaves.
    #[test]
    fn it_goes_where_it_is_told_unless_the_bar_is_there() {
        for (wanted, places) in [("bottom", ["bottom", "bottom", "bottom"]), ("left", ["right", "left", "left"]), ("right", ["right", "left", "right"])] {
            assert_eq!([BarPos::Left, BarPos::Right, BarPos::Top].map(|p| word(side(p, wanted))), places, "{wanted}");
        }
    }
}
