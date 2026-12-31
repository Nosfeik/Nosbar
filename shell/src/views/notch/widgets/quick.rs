//! The toggles, a tile each: all in a line beside a bar that stands, and in two
//! columns with their names under one on top. A click changes one, a right
//! click shows what is behind it (nets.rs, night.rs, or its page of Ajustes).
//! Both as the button goes down: holding one means nothing.

use serde_json::Value;

use super::super::kit as k;
use super::super::pieces::{self as p, size, Is};
use super::{act, run, section, Act, Detail, State};
use crate::services::tiling;
use crate::settings::{self as cfg, tr, Val};
use crate::theme;
use crate::ui::{self, Element};
use crate::views::Msg;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Toggle {
    /// The cable's, without a radio.
    Wifi,
    Bluetooth,
    Dark,
    Night,
    Caffeine,
    Game,
    Tiling,
    /// Do not disturb.
    Quiet,
}

const ALL: [Toggle; 8] =
    [Toggle::Wifi, Toggle::Bluetooth, Toggle::Dark, Toggle::Night, Toggle::Caffeine, Toggle::Game, Toggle::Tiling, Toggle::Quiet];

const HOPE: &str = "notch/widgets/hope";
/// A radio takes a while to turn on; after this the button says what is.
const HOPE_MS: u64 = 4000;

#[derive(Default)]
pub struct Model {
    /// Just clicked: shown as it will be until its service says so.
    hope: Option<(Toggle, bool)>,
}

/// The network goes by a cable.
pub fn wired(st: &State) -> bool {
    st.topic("sys")["network"]["type"] == "wired"
}
fn radio_less(st: &State) -> bool {
    st.topic("wifi")["available"] == false
}

/// On or off now; None = the machine has none.
fn state(st: &State, t: Toggle) -> Option<bool> {
    let radio = |v: &Value, on: &str| match v["available"].as_bool() {
        Some(false) => None,
        Some(true) => Some(v[on] == true),
        // Not read yet.
        None => Some(false),
    };
    match t {
        Toggle::Wifi if radio_less(st) => wired(st).then_some(true),
        Toggle::Wifi => radio(st.topic("wifi"), "enabled"),
        Toggle::Bluetooth => radio(st.topic("bluetooth"), "powered"),
        Toggle::Dark => Some(!theme::is_light()),
        Toggle::Night => radio(st.topic("nightlight"), "active"),
        Toggle::Caffeine => Some(st.topic("caffeine")["on"] == true),
        Toggle::Game => Some(st.topic("game")["on"] == true),
        Toggle::Tiling => tiling::available().then(tiling::on),
        // The switch: an hour or a full screen may silence them without it.
        Toggle::Quiet => Some(st.topic("notifications")["dnd"]["enabled"] == true),
    }
}

fn flip(t: Toggle, on: bool) -> Msg {
    let word = if on { "on" } else { "off" };
    match t {
        Toggle::Wifi => run(&["wifi", word]),
        Toggle::Bluetooth => run(&["bluetooth", word]),
        Toggle::Dark => Msg::ThemeToggle,
        Toggle::Night => Msg::Setting("display.night_light", Val::Str(word.into())),
        Toggle::Caffeine => run(&["caffeine", "toggle"]),
        Toggle::Game => run(&["game", "toggle"]),
        Toggle::Tiling => Msg::Setting("windows.tiling", Val::Bool(on)),
        Toggle::Quiet => run(&["notify", "dnd", word]),
    }
}

pub fn detail(t: Toggle) -> Vec<Msg> {
    match t {
        Toggle::Wifi => vec![act(Act::Detail(Some(Detail::Wifi)))],
        Toggle::Bluetooth => vec![act(Act::Detail(Some(Detail::Bluetooth)))],
        Toggle::Dark => section("bar"),
        Toggle::Night => vec![act(Act::Detail(Some(Detail::Night)))],
        Toggle::Caffeine => section("display"),
        Toggle::Game => section("animations"),
        Toggle::Tiling => section("windows"),
        Toggle::Quiet => section("notifications"),
    }
}

pub fn click(st: &mut State, t: Toggle) -> Vec<Msg> {
    // There is nothing to turn off in a cable.
    if t == Toggle::Wifi && radio_less(st) {
        return detail(t);
    }
    let Some(on) = shown(st, t) else { return Vec::new() };
    if matches!(t, Toggle::Dark | Toggle::Tiling) {
        // At once: the bar has it.
        return vec![flip(t, !on)];
    }
    st.notch.widgets.quick.hope = Some((t, !on));
    vec![flip(t, !on), Msg::Arm(HOPE, HOPE_MS)]
}

pub fn timer(st: &mut State, id: &str) -> Vec<Msg> {
    if id == HOPE {
        // Nothing happened: back to what is.
        st.notch.widgets.quick.hope = None;
    }
    Vec::new()
}

/// A topic came: a hope that is already true is let go.
pub fn confirm(st: &mut State) {
    if let Some((t, on)) = st.notch.widgets.quick.hope {
        if state(st, t) == Some(on) {
            st.notch.widgets.quick.hope = None;
        }
    }
}

fn shown(st: &State, t: Toggle) -> Option<bool> {
    let now = state(st, t)?;
    Some(st.notch.widgets.quick.hope.filter(|(h, _)| *h == t).map_or(now, |(_, on)| on))
}

fn icon(st: &State, t: Toggle, on: bool) -> &'static str {
    match t {
        Toggle::Wifi if radio_less(st) => k::g::ETHERNET,
        Toggle::Wifi if !on => k::g::WIFI_SLASH,
        Toggle::Wifi => {
            let nets = k::items(&st.topic("wifi")["networks"]);
            match nets.iter().find(|n| n["active"] == true) {
                // The lowest level is only a dot: here it would look empty.
                Some(n) => super::nets::level(n["signal"].as_i64().unwrap_or(100).max(15)),
                None => k::g::WIFI,
            }
        }
        Toggle::Bluetooth if !on => k::g::BLUETOOTH_SLASH,
        Toggle::Bluetooth => {
            let any = k::items(&st.topic("bluetooth")["devices"]).iter().any(|d| d["connected"] == true);
            if any { k::g::BLUETOOTH_CONNECTED } else { k::g::BLUETOOTH }
        }
        Toggle::Dark => k::ic::THEME,
        Toggle::Night => k::ic::NIGHT_LIGHT,
        Toggle::Caffeine => k::ic::CAFFEINE,
        Toggle::Game => k::ic::GAME_MODE,
        Toggle::Tiling => k::ic::TILING,
        Toggle::Quiet if on || silenced(st).is_some() => k::g::BELL_SLASH,
        Toggle::Quiet => k::g::BELL,
    }
}

/// What silences the notifications without the switch.
fn silenced(st: &State) -> Option<&str> {
    let dnd = &st.topic("notifications")["dnd"];
    Some(k::vstr(dnd, "reason")).filter(|r| k::vbool(dnd, "active") && *r != "manual")
}

fn name(st: &State, t: Toggle) -> String {
    match t {
        Toggle::Wifi if radio_less(st) => "Ethernet".into(),
        Toggle::Wifi => {
            let nets = k::items(&st.topic("wifi")["networks"]);
            nets.iter().find(|n| n["active"] == true).map_or("Wi-Fi", |n| k::vstr(n, "ssid")).to_owned()
        }
        Toggle::Bluetooth => {
            let on: Vec<&str> = k::items(&st.topic("bluetooth")["devices"])
                .iter()
                .filter(|d| d["connected"] == true)
                .map(|d| k::vstr(d, "name"))
                .collect();
            if on.is_empty() { "Bluetooth".into() } else { on.join(", ") }
        }
        Toggle::Dark => tr("Tema oscuro", "Dark theme").into(),
        Toggle::Night => tr("Luz nocturna", "Night light").into(),
        Toggle::Caffeine => tr("Cafeína", "Caffeine").into(),
        Toggle::Game => tr("Modo juego", "Game mode").into(),
        Toggle::Tiling => tr("Mosaico", "Tiling").into(),
        Toggle::Quiet => match silenced(st) {
            Some("schedule") => tr("No molestar por horario", "Do not disturb: schedule"),
            Some("fullscreen") => tr("No molestar por pantalla completa", "Do not disturb: full screen"),
            Some("sharing") => tr("No molestar al compartir pantalla", "Do not disturb: screen sharing"),
            _ => tr("No molestar", "Do not disturb"),
        }
        .into(),
    }
}

/// What a tile says: the network or the device it is on, if it has a line of
/// its own (`whole`); the names of those may be long, and half a line only has
/// room for its own.
fn short(st: &State, t: Toggle, whole: bool) -> String {
    match t {
        Toggle::Wifi | Toggle::Bluetooth if whole => name(st, t),
        Toggle::Wifi if radio_less(st) => "Ethernet".into(),
        Toggle::Wifi => "Wi-Fi".into(),
        Toggle::Bluetooth => "Bluetooth".into(),
        Toggle::Dark => tr("Oscuro", "Dark").into(),
        Toggle::Game => tr("Juego", "Game mode").into(),
        // Its own name is longer than half a line in English.
        Toggle::Quiet if !whole => tr("No molestar", "Silence").into(),
        _ => name(st, t),
    }
}

/// None: the machine has none. `named`: with its name, on a line of its own or
/// on half of one.
fn tile(st: &State, t: Toggle, named: Option<bool>) -> Option<Element<Msg>> {
    let on = shown(st, t)?;
    let is = Is::on(&format!("notch/quick/{t:?}"), on);
    let mark = icon(st, t, on);
    let said = named.map(|whole| short(st, t, whole));
    // How far the Wi-Fi gets goes over the whole fan.
    let far = t == Toggle::Wifi && on && !radio_less(st);
    let face = if far { super::nets::fan(mark, size::TILE_ICON) } else { k::glyph(mark, size::TILE_ICON) };
    let face = face.tells(format!("quick/{t:?}"), on);
    let mut e = p::tile_of(is, face, said.as_deref(), act(Act::Click(t)));
    if named.is_some() {
        // The name starts where the others do and may go on to here.
        e.style.padding.right = size::BETWEEN;
    }
    let e = e.on_right_click(Msg::Many(detail(t))).key(key(t));
    // Only what the tile does not say.
    let tip = name(st, t);
    Some(if said.as_deref() == Some(tip.as_str()) { e } else { e.tooltip(tip) })
}

/// The ones this machine has, in their order: what lacks one closes up.
fn here(st: &State) -> Vec<Toggle> {
    ALL.into_iter().filter(|t| state(st, *t).is_some()).collect()
}
#[cfg(test)]
pub fn many(st: &State) -> usize {
    here(st).len()
}
/// Tab stops on them once, and the arrows walk them.
fn walked(e: Element<Msg>, all: &[Toggle]) -> Element<Msg> {
    match all.first() {
        Some(t) => e.nav(ui::Nav::Grid(key(*t).into())),
        None => e,
    }
}

/// All of them in a line, of the same width.
pub fn line(st: &State) -> Element<Msg> {
    let all = here(st);
    let tiles = all.iter().filter_map(|t| tile(st, *t, None)).collect();
    walked(ui::row(tiles).spacing(size::BETWEEN).homogeneous(true), &all)
}

/// How many lines `grid` has: with all of them two in each.
const LINES: usize = 4;

/// In two columns with their names. What a machine lacks leaves no hole: the
/// first ones, which say the network and the device they are on, take a whole
/// line until there are `LINES`. They fill `tall`: on a low screen they are a
/// bit less, and more on a machine that has not both levels under them.
pub fn grid(st: &State, tall: f32) -> Element<Msg> {
    let each = ui::within((tall - (LINES - 1) as f32 * size::BETWEEN) / LINES as f32).max(size::LEAST);
    let all = here(st);
    let one = |t: &Toggle, whole: bool| tile(st, *t, Some(whole)).map(|e| e.with(|s| s.height = Some(each)));
    let (wide, rest) = all.split_at((2 * LINES).saturating_sub(all.len()).min(all.len()));
    let pairs = rest.chunks(2).map(|two| ui::row(two.iter().filter_map(|t| one(t, false)).collect()).spacing(size::BETWEEN).homogeneous(true));
    let lines = wide.iter().filter_map(|t| one(t, true)).chain(pairs).collect();
    walked(ui::column(lines).spacing(size::BETWEEN), &all)
}

fn key(t: Toggle) -> String {
    format!("widgets-{t:?}")
}

/// The night light's mode in Ajustes.
pub fn night_mode() -> String {
    cfg::with(|s| s.s("display.night_light"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_machine_without_a_radio_has_no_button() {
        let mut st = crate::views::ShellApp::new().st;
        // Nothing read yet: every button is there, off.
        assert_eq!(state(&st, Toggle::Bluetooth), Some(false));
        st.topics.insert("bluetooth", json!({"available": false, "powered": false}));
        st.topics.insert("wifi", json!({"available": true, "enabled": true}));
        assert_eq!(state(&st, Toggle::Bluetooth), None);
        assert_eq!(state(&st, Toggle::Wifi), Some(true));
    }

    /// Room for tiles of their own height.
    const FULL: f32 = LINES as f32 * (size::TILE + size::BETWEEN) - size::BETWEEN;

    /// In a line they share all of it; in two columns the first ones have lines
    /// of their own, so that they always fill the same. What a machine lacks
    /// leaves no hole, and do not disturb is the last one.
    #[test]
    fn they_fill_their_card_and_do_not_disturb_ends_it() {
        let mut st = crate::views::ShellApp::new().st;
        type Place = (f32, f32, f32, f32);
        let places = |e: Element<Msg>, wide: f32| -> Vec<(Toggle, Place)> {
            let e = ui::column(vec![e]).valign(ui::Align::Start).with(|s| s.width = Some(wide));
            ALL.into_iter().filter_map(|t| Some((t, ui::locate(&e, wide, 400.0, &key(t))?))).collect()
        };
        assert_eq!((ALL.len(), ALL[7]), (8, Toggle::Quiet));
        for without in ["", "bluetooth", "nightlight"] {
            if !without.is_empty() {
                st.topics.insert(without, json!({"available": false}));
            }
            let row = places(line(&st), 552.0);
            assert!(row.len() >= 5 && row.last().unwrap().0 == Toggle::Quiet, "{without}: {row:?}");
            let end = |r: &Place| r.0 + r.2;
            assert!(row[0].1 .0 == 0.0 && (end(&row.last().unwrap().1) - 552.0).abs() < 1.0);
            assert!(row.windows(2).all(|p| (p[1].1 .0 - end(&p[0].1) - size::BETWEEN).abs() < 1.0), "{row:?}");
            assert!(row.iter().all(|(_, r)| r.2 >= size::MAIN && r.3 == size::TILE && r.1 == 0.0), "{row:?}");
            let all = places(grid(&st, FULL), 272.0);
            assert_eq!(all.len(), row.len());
            let whole = 2 * LINES - all.len();
            for (i, (t, r)) in all.iter().enumerate() {
                let (wide, line) = if i < whole { (272.0, i) } else { (133.0, whole + (i - whole) / 2) };
                assert!((r.2 - wide).abs() < 1.0 && r.1 == line as f32 * (size::TILE + size::BETWEEN), "{t:?}: {r:?}");
            }
            let last = all.last().unwrap();
            assert!(last.0 == Toggle::Quiet && (end(&last.1) - 272.0).abs() < 1.0);
            assert_eq!(last.1 .1, (LINES - 1) as f32 * (size::TILE + size::BETWEEN), "{} of them fill as much", all.len());
        }
    }

    /// The names of the narrow tiles are whole in both languages.
    #[test]
    fn a_name_fits_its_tile() {
        // One of seven has a line, and nothing to say in it but its name.
        let st = crate::views::ShellApp::new().st;
        for lang in ["es", "en"] {
            let mut s = cfg::Settings::builtin();
            s.set("general.language", Val::Str(lang.into())).unwrap();
            cfg::install(s);
            for scale in [1.0, 1.25] {
                let scale = ui::scale::Scale::output(scale);
                ui::scale::viewing(scale, || {
                    // In pixels, as it is drawn.
                    let px = |mut e: Element<Msg>, w: f32| { scale.element(&mut e); ui::texts(&e, scale.px(w), scale.px(400.0)) };
                    let seen = px(ui::column(vec![grid(&st, FULL)]).with(|s| s.width = Some(272.0)), 272.0);
                    for t in ALL.into_iter().filter(|t| state(&st, *t).is_some()) {
                        let name = short(&st, t, false);
                        let own = px(ui::row(vec![k::label(name.clone(), size::NAME, ui::FontWeight::Bold)]).halign(ui::Align::Start), 600.0)[0].1 .2;
                        let r = seen.iter().find(|(s, _)| *s == name).unwrap().1;
                        assert!(r.2 >= own - 0.5, "{name}: {} of {own} at {}", r.2, scale.factor());
                    }
                });
            }
        }
        cfg::install(cfg::Settings::builtin());
    }

    /// The bell is the switch; an hour or a full screen crosses it without
    /// turning it on, and says why.
    #[test]
    fn the_bell_says_what_silences() {
        let mut st = crate::views::ShellApp::new().st;
        let dnd = |enabled: bool, reason: &str| json!({"dnd": {"enabled": enabled, "active": !reason.is_empty(), "reason": reason}});
        let see = |st: &State| {
            let on = shown(st, Toggle::Quiet).unwrap();
            (on, icon(st, Toggle::Quiet, on))
        };
        assert_eq!(see(&st), (false, k::g::BELL));
        st.topics.insert("notifications", dnd(false, "schedule"));
        assert_eq!(see(&st), (false, k::g::BELL_SLASH));
        assert_eq!(name(&st, Toggle::Quiet), tr("No molestar por horario", "Do not disturb: schedule"));
        st.topics.insert("notifications", dnd(false, ""));
        let out = click(&mut st, Toggle::Quiet);
        assert!(matches!(&out[0], Msg::Run(w) if w == &["notify", "dnd", "on"]), "{out:?}");
        assert_eq!(see(&st), (true, k::g::BELL_SLASH), "at once");
        st.topics.insert("notifications", dnd(true, "manual"));
        confirm(&mut st);
        assert!(st.notch.widgets.quick.hope.is_none() && see(&st) == (true, k::g::BELL_SLASH));
        assert!(matches!(&click(&mut st, Toggle::Quiet)[0], Msg::Run(w) if w == &["notify", "dnd", "off"]));
        assert_eq!(see(&st), (false, k::g::BELL), "before the service says so");
        assert!(matches!(detail(Toggle::Quiet)[..], [Msg::Show(_), Msg::SetUi(..)]));
    }

    #[test]
    fn without_a_radio_it_is_the_cable() {
        let mut st = crate::views::ShellApp::new().st;
        st.topics.insert("wifi", json!({"available": false}));
        assert_eq!(state(&st, Toggle::Wifi), None);
        st.topics.insert("sys", json!({"network": {"type": "wired"}}));
        assert_eq!((state(&st, Toggle::Wifi), icon(&st, Toggle::Wifi, true)), (Some(true), k::g::ETHERNET));
        assert!(matches!(click(&mut st, Toggle::Wifi)[..], [Msg::Notch(super::super::super::Act::Widgets(Act::Detail(_)))]));
    }

    /// Off at once, and on again if nothing happened. Two quick clicks are
    /// two.
    #[test]
    fn a_click_shows_what_it_will_be() {
        let mut st = crate::views::ShellApp::new().st;
        st.topics.insert("wifi", json!({"available": true, "enabled": true}));
        for (word, on) in [("off", false), ("on", true), ("off", false)] {
            assert!(matches!(&click(&mut st, Toggle::Wifi)[0], Msg::Run(w) if w == &["wifi", word]));
            assert_eq!(shown(&st, Toggle::Wifi), Some(on));
        }
        timer(&mut st, HOPE);
        assert_eq!(shown(&st, Toggle::Wifi), Some(true));
    }

    /// Nothing holds them back, and what is behind each one is a right click
    /// away.
    #[test]
    fn they_act_on_the_press_and_the_right_button_opens_the_page() {
        use ui::Acts::Press;
        let mut st = crate::views::ShellApp::new().st;
        st.topics.insert("wifi", json!({"available": true, "enabled": true}));
        for e in [line(&st), grid(&st, FULL)] {
            for t in ALL.into_iter().filter(|t| state(&st, *t).is_some()) {
                assert_eq!([1, 3].map(|b| ui::acts_on(&e, &key(t), b)), [Press; 2], "{t:?}");
            }
        }
        for t in ALL {
            let out = detail(t);
            let page = matches!(&out[..], [Msg::Notch(super::super::super::Act::Widgets(Act::Detail(Some(_))))] | [Msg::Show(_), Msg::SetUi(..)]);
            assert!(page, "{t:?}: {out:?}");
        }
    }
}
