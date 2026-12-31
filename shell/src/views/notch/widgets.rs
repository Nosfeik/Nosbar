//! The start of the dashboard, in three cards: the notifications, the player
//! with the volume, and the toggles with the brightness and the microphone. One
//! under the other beside a bar that stands; under one on top the first is a
//! column of its own and the others go beside it, under the tabs. Each piece is
//! a file of widgets/; this one lays them out and hands them what happens.

use super::super::{Msg, State};
use super::kit as k;
use super::pieces::{self as p, size, Is, Over};
use super::{frame, NOTCH};
use crate::settings::tr;
use crate::ui::{self, Align, Color, Element, FontWeight, KeyPress, Pointer, Screen, ScrollDir, Side, Transition};
use crate::views::settings;

mod art;
pub(super) mod calendar;
pub(super) mod draw;
mod levels;
pub mod nets;
mod night;
mod player;
mod quick;
#[cfg(test)]
pub(in crate::views) mod shots;

/// Under a bar on top: what is beside the notifications, and in it the card of
/// the toggles. The player has the rest.
const TILES: f32 = 298.0;
/// What says there is more of a list goes after them, in the air of the card.
const BAR: f32 = 8.0;
/// The cards.
const NOTES: &str = "home-notes";
const PLAYER: &str = "home-player";
const CONTROLS: &str = "home-controls";
/// Name of the box the notifications and the details share.
const PAGE: &str = "widgets-page";

/// What is shown in the place of the notifications.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Detail {
    Wifi,
    Bluetooth,
    Night,
    /// Where the player sounds.
    Output,
    Players,
}

impl Detail {
    /// `nosbar notch <word>` (the networks and the devices have their menu).
    pub fn parse(word: &str) -> Option<Self> {
        match word {
            "night" => Some(Self::Night),
            _ => None,
        }
    }
    /// The one that is a list of nets.rs, the same as its menu.
    fn list(self) -> Option<nets::List> {
        match self {
            Self::Wifi => Some(nets::List::Wifi),
            Self::Bluetooth => Some(nets::List::Bluetooth),
            Self::Night | Self::Output | Self::Players => None,
        }
    }
}

#[derive(Default)]
pub struct Model {
    pub detail: Option<Detail>,
    player: player::Model,
    quick: quick::Model,
    nets: nets::Model,
    levels: levels::Model,
    /// The level of the night light is under the pointer.
    warming: bool,
}

#[derive(Clone, Debug)]
pub enum Act {
    /// Something that shows the hand but does its work in `on_pointer`.
    Nothing,
    Detail(Option<Detail>),
    Click(quick::Toggle),
    Mute(levels::Level),
    Slide(levels::Level, Pointer),
    Warm(Pointer),
    /// The pointer over the line of the song, and over its cover or not.
    Seek(Pointer),
    Cover(bool),
    Pick(String),
    /// Where it is to sound.
    Output(String),
    Roll(ScrollDir),
}

#[cfg(test)]
impl Model {
    pub fn sought(&self) -> Option<f32> {
        self.player.sought()
    }
}

fn act(a: Act) -> Msg {
    Msg::Notch(super::Act::Widgets(a))
}

fn run(words: &[&str]) -> Msg {
    Msg::Run(words.iter().map(|w| (*w).to_owned()).collect())
}

/// Ajustes on one of its pages.
pub fn section(id: &str) -> Vec<Msg> {
    let at = settings::SECTIONS.iter().position(|s| s.id == id).unwrap_or(0);
    vec![Msg::Show(settings::WINDOW), Msg::SetUi(settings::SECTION_KEY, at as i64)]
}

/// The player the dashboard shows; the closed notch has the same one.
pub fn player_now(st: &State) -> Option<&serde_json::Value> {
    player::now(st)
}

/// The detail on screen.
pub fn detail(st: &State) -> Option<Detail> {
    st.notch.widgets.detail.filter(|_| open(st))
}

fn open(st: &State) -> bool {
    super::page(st) == Some(super::Page::Widgets)
}

// ---------------------------------------------------------------- pieces

/// What the card of the notifications has: its heading, and the rest.
pub(super) fn leaf(head: Element<Msg>, body: Element<Msg>) -> Element<Msg> {
    ui::column(vec![head, body.expand(true)]).spacing(size::BETWEEN)
}
/// The heading of what opens in their place: an arrow back before its title.
pub(super) fn back(title: &str, buttons: Vec<Element<Msg>>) -> Element<Msg> {
    let arrow = p::button(Over::Card, Is::Plain, k::g::ARROW_LEFT, act(Act::Detail(None))).tooltip(tr("Volver", "Back")).key("back");
    let name = k::label(title, size::TITLE, FontWeight::Bold).valign(Align::Center).expand(true).with(|s| s.margin.left = size::SIDES - size::BETWEEN);
    ui::row([arrow, name].into_iter().chain(buttons).collect()).spacing(size::BETWEEN).with(|s| s.height = Some(size::MAIN))
}

/// `rows` that may not fit, and what says so out of them.
pub(super) fn rolls(key: &'static str, rows: Element<Msg>) -> Element<Msg> {
    ui::scroll_bar(key, rows, Color::TRANSPARENT, p::dots()).with(|s| (s.padding.right, s.margin.right) = (BAR, -BAR))
}
/// A box that moves, with room for that.
pub(super) fn moves(child: Element<Msg>, name: &'static str) -> Element<Msg> {
    ui::column(vec![child.expand(true)]).transition(name).with(|s| (s.padding.right, s.margin.right) = (BAR, -BAR))
}

/// It has nothing.
pub(super) fn nothing(text: &str) -> Element<Msg> {
    let e = k::label(text, size::NOTE, FontWeight::Medium).halign(Align::Center).valign(Align::Center);
    ui::row(vec![e.expand(true).with(|s| s.color = Some(p::dim()))])
}

// ---------------------------------------------------------------- page

pub fn size(st: &State, screen: Screen) -> (f32, f32) {
    frame::room_of(st, screen).size
}

/// The card of the notifications in `room`: what the rest leaves.
fn notes_room(room: frame::Room, st: &State) -> (f32, f32) {
    let (w, h) = room.size;
    if room.upright {
        (w, (h - player::height(st) - tall_controls(st) - 2.0 * size::GAP).max(0.0))
    } else {
        (w - room.corner.0 - size::GAP, h)
    }
}

/// The card of the toggles beside a bar that stands.
fn tall_controls(st: &State) -> f32 {
    2.0 * size::CARD_ROOMY + size::TILE + if levels::many(st) > 0 { size::BETWEEN + size::MAIN } else { 0.0 }
}

pub fn view(st: &State, _screen: Screen) -> Element<Msg> {
    let room = frame::room();
    let (w, _) = room.size;
    let page = page(st, notes_room(room, st));
    if room.upright {
        let levels = (levels::many(st) > 0).then(|| levels::both(st));
        let controls = p::card(size::CARD_ROOMY, size::BETWEEN, std::iter::once(quick::line(st)).chain(levels).collect()).key(CONTROLS);
        return ui::column(vec![page, player::row(st, w).key(PLAYER), controls]).spacing(size::GAP);
    }
    let beside = room.corner.0;
    // What is left over is between the toggles and the levels.
    let taken = levels::many(st) as f32 * (size::MAIN + size::BETWEEN);
    let tiles = quick::grid(st, room.size.1 - room.corner.1 - 2.0 * size::CARD_ROOMY - taken);
    let levels = ui::column(levels::each(st)).spacing(size::BETWEEN).valign(Align::End).expand(true);
    let controls = p::card(size::CARD_ROOMY, size::BETWEEN, vec![tiles, levels]).with(|s| s.width = Some(TILES));
    let player = player::card(st, beside - TILES - size::GAP).expand(true);
    let low = ui::row(vec![controls.key(CONTROLS), player.key(PLAYER)]).spacing(size::GAP).expand(true);
    let tabs = ui::spacer().expand(false).with(|s| s.height = Some(room.corner.1));
    ui::row(vec![page, ui::column(vec![tabs, low]).with(|s| s.width = Some(beside))]).spacing(size::GAP)
}

/// The room of the notifications, and of what comes in their place.
fn page_size(st: &State) -> (f32, f32) {
    let (w, h) = notes_room(frame::room(), st);
    let air = 2.0 * ui::whole(size::CARD_AIR);
    (w - air, h - air)
}

/// The card of the notifications, `w`x`h`, or of what is in their place.
fn page(st: &State, (w, h): (f32, f32)) -> Element<Msg> {
    let page = match st.notch.widgets.detail {
        None => super::widgets_notes::view(st, page_size(st)),
        Some(Detail::Wifi) => nets::detail(st, nets::List::Wifi),
        Some(Detail::Bluetooth) => nets::detail(st, nets::List::Bluetooth),
        Some(Detail::Night) => night::view(st),
        Some(Detail::Output) => player::output(st),
        Some(Detail::Players) => player::players(st),
    };
    p::card(size::CARD_AIR, 0.0, vec![moves(page, PAGE).expand(true)]).key(NOTES).with(|s| (s.width, s.height) = (Some(w), Some(h)))
}

pub fn opened(st: &mut State) -> Vec<Msg> {
    // What the row of toggles says may be old: the services sleep.
    let mut out = vec![run(&["wifi", "refresh"]), run(&["bluetooth", "refresh"])];
    out.extend(player::opened(st));
    out
}

pub fn closed(st: &mut State) -> Vec<Msg> {
    let mut out = leave(st);
    out.extend(player::closed(st));
    out.extend(levels::closed(st));
    out
}

/// The detail goes, and its list with it.
fn leave(st: &mut State) -> Vec<Msg> {
    (st.notch.widgets.detail, st.notch.widgets.warming) = (None, false);
    nets::leave(st, NOTCH)
}

/// The detail takes the place of the notifications, or they come back.
pub fn show(st: &mut State, d: Option<Detail>) -> Vec<Msg> {
    let was = st.notch.widgets.detail;
    let mut out = leave(st);
    st.notch.widgets.detail = d;
    if let Some(list) = d.and_then(Detail::list) {
        out.extend(nets::enter(st, list, NOTCH));
    }
    if d == Some(Detail::Output) {
        out.extend(player::enter(st));
    }
    // With the notch still closed all of it comes together.
    if was != d && open(st) {
        let from = if d.is_some() { Side::Right } else { Side::Left };
        out.push(Msg::Motion(NOTCH, Transition::slide(from).on(PAGE)));
    }
    out
}

pub fn update(st: &mut State, act: Act) -> Vec<Msg> {
    match act {
        Act::Nothing => Vec::new(),
        // The same button closes it.
        Act::Detail(d) if d == st.notch.widgets.detail => show(st, None),
        Act::Detail(d) => show(st, d),
        Act::Click(t) => quick::click(st, t),
        Act::Mute(l) => levels::mute(l),
        Act::Slide(l, p) => levels::pointer(st, l, p),
        Act::Warm(p) => night::pointer(st, p),
        Act::Seek(p) => player::pointer(st, p),
        Act::Cover(on) => {
            st.notch.widgets.player.hover = on;
            Vec::new()
        }
        Act::Pick(bus) => {
            let mut out = player::pick(st, bus);
            out.extend(show(st, None));
            out
        }
        Act::Output(to) => player::send(st, &to),
        Act::Roll(dir) => {
            player::roll(st, dir);
            Vec::new()
        }
    }
}

/// None = not handled (Escape then closes).
pub fn key(st: &mut State, key: &KeyPress) -> Option<Vec<Msg>> {
    if let Some(out) = nets::key(st, key) {
        return Some(out);
    }
    let m = &st.notch.widgets;
    match key {
        KeyPress::Escape if m.detail.is_some() => Some(show(st, None)),
        KeyPress::Char(c) if c == " " => player::play_pause(st).map(|m| vec![m]),
        _ => None,
    }
}

pub fn typed(_st: &mut State, _text: String) -> Vec<Msg> {
    Vec::new()
}

pub fn submit(_st: &mut State) -> Vec<Msg> {
    Vec::new()
}

pub fn topic(st: &mut State, name: &str) -> Vec<Msg> {
    let open = open(st);
    let out = match name {
        "media" => {
            let mut out = player::changed(st, open);
            if st.notch.widgets.detail == Some(Detail::Players) && player::count(st) < 2 {
                out.extend(show(st, None));
            }
            out
        }
        "media_art" => player::art_ready(st, open),
        "audio_devices" | "bluetooth" if open => player::devices(st),
        "media_positions" if open => {
            player::moved(st);
            Vec::new()
        }
        _ => Vec::new(),
    };
    if open {
        match name {
            "volume" | "brightness" | "media" => levels::confirm(st),
            "wifi" | "bluetooth" | "nightlight" | "caffeine" | "game" | "notifications" => quick::confirm(st),
            _ => {}
        }
    }
    out
}

pub fn timer(st: &mut State, id: &'static str) -> Vec<Msg> {
    let mut out = player::timer(st, id);
    out.extend(quick::timer(st, id));
    out.extend(levels::timer(st, id));
    out
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use crate::settings::{self as cfg, Settings};

    const SCREEN: Screen = Screen { width: 1600, height: 1000 };
    const DETAILS: [Detail; 5] = [Detail::Wifi, Detail::Bluetooth, Detail::Night, Detail::Output, Detail::Players];

    fn keys(st: &State) -> Vec<String> {
        crate::views::settings_p2::tests::keys(&view(st, SCREEN))
    }
    fn moves(msgs: &[Msg], way: &str) -> bool {
        msgs.iter().any(|m| matches!(m, Msg::Motion(NOTCH, t) if t.label().starts_with(way)))
    }

    /// Each detail comes over the notifications, and its button, its arrow
    /// and Escape take it away.
    #[test]
    fn a_detail_opens_and_closes() {
        cfg::install(Settings::builtin());
        for d in DETAILS {
            let mut app = shots::full(None);
            let st = &mut app.st;
            assert!(keys(st).iter().any(|k| k == "notes-clear") && !keys(st).iter().any(|k| k == "back"));
            for close in ["button", "arrow", "escape"] {
                assert!(moves(&update(st, Act::Detail(Some(d))), "slide-from-right"), "{d:?}");
                assert_eq!(detail(st), Some(d));
                assert!(keys(st).iter().any(|k| k == "back") && !keys(st).iter().any(|k| k == "notes-clear"), "{d:?}");
                let out = match close {
                    "button" => update(st, Act::Detail(Some(d))),
                    "arrow" => update(st, Act::Detail(None)),
                    _ => key(st, &KeyPress::Escape).unwrap(),
                };
                assert!(moves(&out, "slide-from-left") && detail(st).is_none(), "{d:?} {close}");
            }
            // One takes the place of another, and the page opens without any.
            update(st, Act::Detail(Some(d)));
            closed(st);
            assert!(st.notch.widgets.detail.is_none() && nets::shown(st).is_none());
        }
    }

    /// The list of players goes when there is nothing to choose.
    #[test]
    fn a_single_player_needs_no_list() {
        let mut app = shots::full(Some(Detail::Players));
        app.st.topics.get_mut("media").unwrap()["players"].as_array_mut().unwrap().truncate(1);
        topic(&mut app.st, "media");
        assert_eq!(app.st.notch.widgets.detail, None);
        assert!(!keys(&app.st).iter().any(|k| k == "widgets-players"));
    }

    /// `see` with the room the panel gives the page on `screen`, under a bar on
    /// top or beside one that stands.
    fn in_room(st: &mut State, (pos, lang): (&str, &str), (width, height): (u32, u32), see: impl FnOnce(&State, (f32, f32))) {
        use crate::settings::Val;
        let screen = Screen { width, height };
        let place = |st: &mut State, pos: &str| {
            let mut s = Settings::builtin();
            for (key, v) in [("notch.enabled", "on"), ("bar.position", pos), ("general.language", lang)] {
                s.set(key, Val::Str(v.into())).unwrap();
            }
            cfg::install(s);
            st.pos = crate::views::BarPos::parse(pos).unwrap();
            let _ = frame::view(st, screen);
        };
        place(st, pos);
        assert_eq!(frame::upright(), pos != "top");
        see(st, frame::room().size);
        place(st, "top");
        cfg::install(Settings::builtin());
    }
    /// `see` beside a bar that stands.
    pub fn beside(st: &mut State, see: impl FnOnce(&mut State)) {
        st.open.insert(NOTCH);
        st.notch.page = Some(super::super::Page::Widgets);
        let mut s = Settings::builtin();
        for (key, v) in [("notch.enabled", "on"), ("bar.position", "left")] {
            s.set(key, crate::settings::Val::Str(v.into())).unwrap();
        }
        cfg::install(s);
        st.pos = crate::views::BarPos::Left;
        let _ = frame::view(st, SCREEN);
        see(st);
        in_room(st, ("top", "es"), (2048, 1280), |_, _| {});
    }
    /// `see` with the room of the page beside a bar or under one, in the settings
    /// there are but for that.
    pub fn designed(st: &mut State, upright: bool, see: impl FnOnce(&State)) {
        use crate::settings::Val;
        let old = cfg::with(|s| s.clone());
        let place = |st: &mut State, pos: &str| {
            let mut s = old.clone();
            for (key, v) in [("notch.enabled", "on"), ("bar.position", pos)] {
                s.set(key, Val::Str(v.into())).unwrap();
            }
            cfg::install(s);
            st.pos = crate::views::BarPos::parse(pos).unwrap();
            let _ = frame::view(st, SCREEN);
        };
        place(st, if upright { "left" } else { "top" });
        see(st);
        place(st, "top");
        cfg::install(old);
    }
    const SCREENS: [(u32, u32); 6] = [(2560, 1600), (2048, 1280), (1920, 1080), (1536, 864), (1366, 768), (1280, 720)];

    type Rect = (f32, f32, f32, f32);
    fn placed(st: &State, (w, h): (f32, f32)) -> (Element<Msg>, impl Fn(&str) -> Rect) {
        let e = view(st, SCREEN).with(|s| (s.width, s.height) = (Some(w), Some(h)));
        let on = view(st, SCREEN).with(|s| (s.width, s.height) = (Some(w), Some(h)));
        (e, move |key: &str| ui::locate(&on, w, h, key).unwrap_or_else(|| panic!("{key}")))
    }
    fn end(r: Rect) -> f32 {
        r.0 + r.2
    }
    fn bottom(r: Rect) -> f32 {
        r.1 + r.3
    }

    /// The three cards of the page.
    fn cards(e: &Element<Msg>, (w, h): (f32, f32)) -> [Rect; 3] {
        let all = if frame::upright() { [NOTES, PLAYER, CONTROLS] } else { [NOTES, CONTROLS, PLAYER] };
        all.map(|key| ui::locate(e, w, h, key).unwrap_or_else(|| panic!("{key}")))
    }

    /// Everything the page can have is in its card, on every monitor and with
    /// the bar on top or beside it.
    #[test]
    fn all_of_it_fits_in_its_cards() {
        for lang in ["es", "en"] {
            for (pos, (width, height)) in ["top", "left"].into_iter().flat_map(|p| SCREENS.map(|s| (p, s))) {
                for detail in std::iter::once(None).chain(DETAILS.map(Some)) {
                    for app in ["", "Ada", "Mensajes"] {
                        let mut a = shots::full(detail);
                        a.st.notch.note.list.unfold(app);
                        in_room(&mut a.st, (pos, lang), (width, height), |st, (w, h)| {
                            let what = format!("{lang} {pos} {width}x{height} {detail:?} {app}");
                            let (own, high) = ui::measure(view(st, SCREEN), w);
                            assert!(own <= w + 0.5 && high <= h + 0.5, "{what}: {own}x{high} in {w}x{h}");
                            let (e, _) = placed(st, (w, h));
                            let cards = cards(&e, (w, h));
                            for (text, r) in ui::texts(&e, w, h) {
                                let inside = |c: &&Rect| r.0 >= c.0 + 5.0 && end(r) <= end(**c) - 5.0 && r.1 >= c.1 && r.1 < bottom(**c);
                                assert!(cards.iter().any(|c| inside(&c)), "{what}: {text} at {r:?} in {cards:?}");
                            }
                        });
                    }
                }
            }
        }
    }

    /// The measures of the design (drawn at 1.25),
    /// within the pixel its rounding leaves.
    #[test]
    fn it_measures_what_was_drawn() {
        let mut a = shots::full(None);
        a.st.topics.get_mut("media").unwrap()["players"].as_array_mut().unwrap().truncate(1);
        let near = |what: &str, r: Rect, (w, h): (f32, f32)| {
            assert!((r.2 - w / 1.25).abs() <= 2.0 && (r.3 - h / 1.25).abs() <= 1.0, "{what}: {r:?}, drawn {w}x{h}");
        };
        in_room(&mut a.st, ("left", "es"), (2048, 1280), |st, room| {
            assert_eq!(room, (578.0, 637.0));
            let (e, at) = placed(st, room);
            let cards = cards(&e, room);
            for (i, tall) in [448.0, 164.0, 164.0].into_iter().enumerate() {
                near(&format!("card {i}"), cards[i], (723.0, tall));
            }
            near("clear", at("notes-clear"), (125.4, 60.0));
            for (key, size) in [("note-close-1", (60.0, 60.0)), ("note-more-Ada", (68.0, 60.0)), ("widgets-prev", (60.0, 60.0)), ("widgets-play", (88.0, 60.0)), ("widgets-next", (60.0, 60.0)),
                ("widgets-output", (60.0, 60.0)), ("widgets-seek", (315.0, 60.0)), ("widgets-Volume", (691.0, 60.0)), ("widgets-Light", (341.5, 60.0)), ("widgets-Mic", (341.5, 60.0)), ("widgets-cover", (60.0, 60.0))] {
                near(key, at(key), size);
            }
            // Eight here: the design has seven, without the tiling of GNOME.
            let n = quick::many(st) as f32;
            near("tile", at("widgets-Wifi"), ((691.0 - 8.0 * (n - 1.0)) / n, 64.0));
        });
        in_room(&mut a.st, ("top", "es"), (2048, 1280), |st, room| {
            assert_eq!((room, frame::room().corner), ((1104.0, 414.0), (574.0, 56.0)));
            let (e, at) = placed(st, room);
            let cards = cards(&e, room);
            for (i, size) in [(652.0, 518.0), (372.0, 448.0), (336.0, 448.0)].into_iter().enumerate() {
                near(&format!("card {i}"), cards[i], size);
            }
            assert!((cards[1].1 - 56.0).abs() < 1.0, "under the tabs: {cards:?}");
            for (key, size) in [("note-1", (628.0, 76.0)), ("note-close-1", (60.0, 60.0)), ("widgets-prev", (63.6, 60.0)), ("widgets-play", (89.1, 60.0)), ("widgets-output", (63.6, 60.0)), ("widgets-seek", (304.0, 56.0)),
                ("widgets-Volume", (304.0, 60.0)), ("widgets-Light", (340.0, 60.0)), ("widgets-Mic", (340.0, 60.0)), ("widgets-Night", (166.0, 64.0)), ("widgets-cover", (122.0, 122.0))] {
                near(key, at(key), size);
            }
        });
    }

    /// Under a bar on top the notifications are a column of their own, and the
    /// toggles and the player are under the tabs.
    #[test]
    fn on_top_two_cards_are_beside_the_notifications() {
        let mut a = shots::full(None);
        for screen in SCREENS {
            in_room(&mut a.st, ("top", "es"), screen, |st, room| {
                let (_, at) = placed(st, room);
                let note = at("note-1");
                assert!(end(note) < at("widgets-Wifi").0 && end(at("widgets-Night")) < at("widgets-cover").0);
                // The cover has 4 px around it for the mark of the keyboard.
                for (key, edge) in [("widgets-Wifi", 0.0), ("widgets-cover", 4.0)] {
                    assert!((at(key).1 + edge - 56.0 - size::CARD_ROOMY).abs() < 1.0, "{key} under the tabs");
                }
                // The three last ones end at the same height.
                let last = ["widgets-Mic", "widgets-Volume"].map(|key| bottom(at(key)));
                assert!(last.iter().all(|b| (b - room.1 + size::CARD_ROOMY).abs() < 1.6), "{last:?} of {room:?}");
                assert!(at("widgets-Light").1 > at("widgets-Quiet").1);
            });
        }
    }

    /// Beside a bar: the notifications, the player and the controls one under
    /// the other. What a small screen has no room for, the notifications give.
    #[test]
    fn beside_the_bar_they_go_one_under_the_other() {
        let mut a = shots::full(None);
        for screen in SCREENS {
            in_room(&mut a.st, ("left", "es"), screen, |st, room| {
                let (e, at) = placed(st, room);
                let cards = cards(&e, room);
                assert!(cards.windows(2).all(|c| (c[1].1 - bottom(c[0]) - size::GAP).abs() < 1.0), "{cards:?}");
                assert!(cards[0].1 == 0.0 && (bottom(cards[2]) - room.1).abs() < 1.0);
                assert!(bottom(at("widgets-seek")) < at("widgets-Volume").1 && at("widgets-Volume").1 < at("widgets-Wifi").1);
                assert!(at("widgets-Light").1 == at("widgets-Mic").1 && end(at("widgets-Light")) < at("widgets-Mic").0);
                assert!((end(at("widgets-Mic")) - room.0 + size::CARD_ROOMY).abs() < 1.0);
                // The cover starts where the faces of the notices do.
                assert!((at("widgets-cover").0 + 5.0 - at("note-1").0 - 10.0).abs() < 1.0, "{:?} {:?}", at("widgets-cover"), at("note-1"));
            });
        }
    }

    /// Five notifications, whole, in both places, and the next one waits. A
    /// screen of 720 has less for them beside the bar.
    #[test]
    fn five_notifications_fill_their_card() {
        let mut a = shots::full(None);
        let list: Vec<_> = (0..15).map(|i| serde_json::json!({"id": i, "app_name": format!("App {i}"), "summary": "One"})).collect();
        a.st.topics.insert("notifications", serde_json::json!({"notifications": list}));
        for (pos, screen) in ["top", "left"].into_iter().flat_map(|p| SCREENS.map(|s| (p, s))) {
            in_room(&mut a.st, (pos, "en"), screen, |st, room| {
                let (e, at) = placed(st, room);
                let (card, tall) = (cards(&e, room)[0], if pos == "top" { 61.0 } else { size::NOTICE });
                let most = match (pos, screen.1) {
                    ("left", 720) => 3,
                    ("left", 768) => 4,
                    _ => 5,
                };
                let rows: Vec<Rect> = (0..most).map(|i| at(&format!("note-{}", 14 - i))).collect();
                assert!(rows.iter().all(|r| r.3 >= tall - 0.5 && r.3 <= tall + 10.5), "{pos} {screen:?}: {rows:?}");
                let last = bottom(rows[most - 1]);
                assert!((0.0..14.0).contains(&(bottom(card) - size::CARD_AIR - last)), "{pos} {screen:?}: {last} in {card:?}");
                let next = at(&format!("note-{}", 14 - most));
                assert!(next.1 >= last + size::ROWS - 0.5, "{pos} {screen:?}: {next:?}");
            });
        }
    }

    /// Everything that can be pressed is as big as the design says: 48, and 45
    /// only the line of the song under a bar on top.
    #[test]
    fn nothing_is_too_small_to_press() {
        for (pos, app) in [("top", "Ada"), ("left", "Ada"), ("top", "Mensajes"), ("left", "Mensajes")] {
            let mut a = shots::full(None);
            a.st.notch.note.list.unfold(app);
            in_room(&mut a.st, (pos, "es"), (1366, 768), |st, room| {
                let (_, at) = placed(st, room);
                let mut seen = 0;
                for key in keys(st) {
                    if !["widgets-", "note"].iter().any(|k| key.starts_with(k)) || key.starts_with("notes-") && key != "notes-clear" || key == "notch-notes" {
                        continue;
                    }
                    let least = if key == "widgets-seek" { size::LEAST } else { size::MAIN };
                    let r = at(&key);
                    assert!(r.2 >= least - 0.5 && r.3 >= least - 0.5, "{pos}: {key} {r:?}");
                    seen += 1;
                }
                assert!(seen > 20, "{seen}");
            });
        }
    }
}
