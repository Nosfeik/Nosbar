//! The top bar with the notch: everything hangs from the edge of the
//! screen. In the middle, a notch that grows into the launcher, the
//! clipboard, the dashboard...; at each side, an island with the pieces of
//! the bar around its corner. The notch as a place for menus is Ambxst's
//! idea (Axenide, AGPL); the look and the code are ours, written against
//! `ui::element`.
//!
//! Windows (all of them listed in `windows`):
//!   * `notch_bar`: the islands and the closed notch, a dock of `ZONE` px.
//!   * `notch`: the open notch, a dialog with one `Page` at a time.
//!   * `notch_pop`: the popup under a pill, one `Pop` at a time.
//!   * `notch_note`: notifications coming out of the notch.
//!   * `notch_osd`: the osd on the edge across from the side bar.
//!   * `notch_live`: the closed notch beside the side bar, while something
//!     goes on.
//!   * `notch_carry`: the tray icon the pointer carries.
//!
//! Each page or popup is a file with the same functions (docs/GNOME.md).
//! Everything visible goes through `kit`.

use serde_json::Value;

use super::{Msg, State};
use crate::services::machine::{self, Thing};
use crate::settings as cfg;
use crate::ui::{self, Element, KeyPress, Screen};

pub mod kit;

pub mod bar;
pub mod bar_icon;
pub mod bar_live;
#[cfg(test)]
mod bar_glass;
#[cfg(test)]
mod bar_shots;
pub mod bar_tray;
pub mod bar_vpn;
pub mod bar_ws;
pub mod frame;
#[cfg(test)]
mod garbage;
#[cfg(test)]
mod icon_shots;
pub mod hold;
pub mod list;
pub mod live;
pub mod note;
pub mod outputs;
pub mod pieces;
pub mod pour;
#[cfg(test)]
mod pages_glass;
#[cfg(test)]
mod pieces_shots;
pub mod side;
#[cfg(test)]
pub(super) mod scales;
#[cfg(test)]
mod access_shots;
#[cfg(test)]
pub(super) mod still_tests;
#[cfg(test)]
mod recolor_tests;
#[cfg(test)]
mod side_shots;
#[cfg(test)]
mod side_tests;
#[cfg(test)]
mod seam_tests;
pub mod sky;
pub mod capture;
pub mod contour;
pub mod dock;
pub mod osd_side;
pub mod strip;
pub mod switcher;

pub mod clipboard;
pub mod emoji;
pub mod kanban;
pub mod keys;
pub mod launcher;
#[cfg(test)]
mod launcher_shots;
pub mod metrics;
pub mod mixer;
pub mod notes;
#[cfg(test)]
mod old_menus;
pub mod power;
pub mod cam;
pub mod rec;
pub mod rog;
pub mod tools;
pub mod union;
pub mod wallpapers;
pub mod widgets;
pub mod widgets_notes;

pub mod pop_battery;
pub mod pop_bluetooth;
pub mod pop_claude;
pub mod pop_clock;
pub mod pop_controls;
pub mod pop_presets;
pub mod pop_sound;
#[cfg(test)]
pub(crate) mod loose_shots;
#[cfg(test)]
mod motion_shots;
#[cfg(test)]
mod pop_shots;
pub mod pop_tray;
pub mod pop_updates;
pub mod pop_vpn;
pub mod pop_wifi;
#[cfg(test)]
mod radio_tests;
#[cfg(test)]
pub(super) mod sound_tests;
pub mod tray_drag;
pub mod tray_own;

pub const BAR: &str = "notch_bar";
pub const NOTCH: &str = "notch";
pub const POP: &str = "notch_pop";
pub const NOTE: &str = "notch_note";
pub const OSD: &str = "notch_osd";
pub const LIVE: &str = "notch_live";
pub const CARRY: &str = "notch_carry";
/// The controls of a recording. The extension knows it by this name.
pub const REC: &str = "notch_rec";
/// Oneself, while the camera is on. So does this one.
pub const CAM: &str = "notch_cam";

/// After the dashboard or one of its pages came in (`ahead`).
const AHEAD: &str = "notch/ahead";
const AHEAD_MS: u64 = 350;

/// Space the bar takes from the screen.
pub const ZONE: f32 = 44.0;
/// Its window goes on this much below, for the shadows (the pointer goes
/// through; only where the compositor is told to reserve `ZONE` alone).
pub fn below() -> f32 {
    match crate::session::full() {
        true if crate::theme::is_glass() => GLASS_SHADOW,
        true => 12.0,
        false => 0.0,
    }
}
/// How far the shadow of a pane goes (`ui::glass::pane::shadow_of`): cut, it would be a line.
pub const GLASS_SHADOW: f32 = 20.0;

/// Menus, notifications and the osd are the notch's, whichever the bar is:
/// always on a full desktop unless Ajustes turns it off.
pub fn on() -> bool {
    cfg::with(|s| s.notch())
}

/// The bar is the top one. Without it nothing stays on the top edge.
pub fn top() -> bool {
    cfg::with(|s| s.top_bar())
}

/// The bar stands on a side, with the notch's menus.
pub fn aside() -> bool {
    cfg::with(|s| s.notch() && !s.top_bar())
}

/// Space the top bar takes now (0 with the side bar).
pub fn zone() -> f32 {
    if top() { ZONE } else { 0.0 }
}

macro_rules! places {
    ($(#[$doc:meta])* $name:ident { $($variant:ident = $word:literal => $module:ident,)* }) => {
        $(#[$doc])*
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
        pub enum $name { $($variant,)* }
        impl $name {
            pub const ALL: &'static [$name] = &[$($name::$variant,)*];
            pub fn name(self) -> &'static str {
                match self { $(Self::$variant => $word,)* }
            }
            pub fn parse(word: &str) -> Option<Self> {
                match word { $($word => Some(Self::$variant),)* _ => None }
            }
            /// Content size (logical px, without the notch's own padding).
            pub fn size(self, st: &State, screen: Screen) -> (f32, f32) {
                match self { $(Self::$variant => $module::size(st, screen),)* }
            }
            pub fn view(self, st: &State, screen: Screen) -> Element<Msg> {
                match self { $(Self::$variant => $module::view(st, screen),)* }
            }
            fn opened(self, st: &mut State) -> Vec<Msg> {
                match self { $(Self::$variant => $module::opened(st),)* }
            }
            fn closed(self, st: &mut State) -> Vec<Msg> {
                match self { $(Self::$variant => $module::closed(st),)* }
            }
            fn key(self, st: &mut State, key: &KeyPress) -> Option<Vec<Msg>> {
                match self { $(Self::$variant => $module::key(st, key),)* }
            }
            /// Text typed in the search field named like the place, and Enter.
            fn typed(self, st: &mut State, text: String) -> Vec<Msg> {
                match self { $(Self::$variant => $module::typed(st, text),)* }
            }
            fn submit(self, st: &mut State) -> Vec<Msg> {
                match self { $(Self::$variant => $module::submit(st),)* }
            }
            /// A new value of a bus topic, open or not.
            fn topic(self, st: &mut State, name: &str) -> Vec<Msg> {
                match self { $(Self::$variant => $module::topic(st, name),)* }
            }
        }
    };
}

places! {
    /// What the open notch shows.
    Page {
        Launcher = "launcher" => launcher,
        Clipboard = "clipboard" => clipboard,
        Emoji = "emoji" => emoji,
        Notes = "notes" => notes,
        Widgets = "widgets" => widgets,
        Wallpapers = "wallpapers" => wallpapers,
        Metrics = "metrics" => metrics,
        Kanban = "kanban" => kanban,
        Rog = "rog" => rog,
        Power = "power" => power,
        Tools = "tools" => tools,
        Keys = "keys" => keys,
    }
}

places! {
    /// What hangs from a pill.
    Pop {
        Battery = "battery" => pop_battery,
        Controls = "controls" => pop_controls,
        Tray = "tray" => pop_tray,
        Clock = "clock" => pop_clock,
        Presets = "presets" => pop_presets,
        Wifi = "wifi" => pop_wifi,
        Bluetooth = "bluetooth" => pop_bluetooth,
        Sound = "sound" => pop_sound,
        Updates = "updates" => pop_updates,
        Vpn = "vpn" => pop_vpn,
        Claude = "claude" => pop_claude,
    }
}

impl Page {
    /// Pages of the dashboard: they share its panel and its tabs.
    pub const DASH: &'static [Page] = &[Page::Widgets, Page::Wallpapers, Page::Metrics, Page::Rog, Page::Kanban];
    pub fn dash(self) -> bool {
        Self::DASH.contains(&self)
    }
}

/// State of the bar and the notch, `State::notch`.
#[derive(Default)]
pub struct Model {
    /// The page the open notch shows, and the last one once it closes.
    pub page: Option<Page>,
    pub pop: Option<Pop>,
    /// The monitors they opened on. Empty: not known (X11).
    pub page_out: String,
    pub pop_out: String,

    pub bar: bar::Model,
    pub frame: frame::Model,
    pub note: note::Model,
    pub osd: osd_side::Model,
    pub live: live::Model,
    pub rec: rec::Model,
    pub cam: cam::Model,
    pub clipboard: clipboard::Model,
    pub emoji: emoji::Model,
    pub kanban: kanban::Model,
    pub keys: keys::Model,
    pub keys_row: keys::row::Model,
    pub launcher: launcher::Model,
    pub metrics: metrics::Model,
    pub mixer: mixer::Model,
    pub notes: notes::Model,
    pub power: power::Model,
    pub rog: rog::Model,
    pub tools: tools::Model,
    pub wallpapers: wallpapers::Model,
    pub widgets: widgets::Model,
    pub pop_battery: pop_battery::Model,
    pub pop_claude: pop_claude::Model,
    pub pop_clock: pop_clock::Model,
    pub pop_controls: pop_controls::Model,
    pub pop_presets: pop_presets::Model,
    pub pop_sound: pop_sound::Model,
    pub pop_tray: pop_tray::Model,
    pub pop_updates: pop_updates::Model,
    pub pop_vpn: pop_vpn::Model,
    pub tray_own: tray_own::Model,
    pub tray_drag: tray_drag::Model,
    pub switcher: switcher::Model,
    /// Our own dock (`views/dock`), not GNOME's (`dock.rs`).
    pub own_dock: super::dock::Model,
}

/// Everything the notch and its bar do (`Msg::Notch`).
#[derive(Clone, Debug)]
pub enum Act {
    /// Open the page, or change to it.
    Open(Page),
    /// Open it, or close the notch if it already shows it.
    Toggle(Page),
    /// The same from its icon in the bar: it hangs from there (`Spot::Icon`).
    Icon(Page),
    /// The dashboard, always at home.
    Dash,
    Close,
    Pop(Pop),
    ClosePop,
    /// A timer armed with `Msg::Arm("notch…", ms)`.
    Timer(&'static str),

    Bar(bar::Act),
    Frame(frame::Act),
    Note(note::Act),
    Clipboard(clipboard::Act),
    Emoji(emoji::Act),
    Kanban(kanban::Act),
    Keys(keys::Act),
    Launcher(launcher::Act),
    Metrics(metrics::Act),
    Mixer(mixer::Act),
    Notes(notes::Act),
    Power(power::Act),
    Rog(rog::Act),
    Tools(tools::Act),
    Wallpapers(wallpapers::Act),
    Widgets(widgets::Act),
    PopBattery(pop_battery::Act),
    PopClaude(pop_claude::Act),
    PopClock(pop_clock::Act),
    PopControls(pop_controls::Act),
    PopPresets(pop_presets::Act),
    PopTray(pop_tray::Act),
    PopUpdates(pop_updates::Act),
    Nets(widgets::nets::Act),
    TrayDrag(tray_drag::Act),
    Cam(cam::Act),
}

impl Act {
    /// A list of its page moves, or what is lit in it, and no other window shows
    /// that: they are not viewed again for it (`App::only`).
    pub fn stays(&self) -> bool {
        use crate::ui::PointerPhase as P;
        match self {
            Act::Emoji(emoji::Act::Wheel(_)) | Act::Notes(notes::Act::Wheel(_)) | Act::Keys(keys::Act::Wheel(_)) => true,
            Act::Launcher(launcher::Act::Wheel(_) | launcher::Act::Hover(_)) => true,
            Act::Kanban(kanban::Act::Scroll(..)) | Act::Wallpapers(wallpapers::Act::Scroll(_)) => true,
            Act::Clipboard(clipboard::Act::Point(p)) => matches!(p.phase, P::Move | P::Scroll(_) | P::Pan(..) | P::Leave),
            _ => false,
        }
    }
}

/// The page on screen now.
pub fn page(st: &State) -> Option<Page> {
    st.notch.page.filter(|_| st.open.contains(NOTCH))
}
/// The popup on screen now.
pub fn pop(st: &State) -> Option<Pop> {
    st.notch.pop.filter(|_| st.open.contains(POP))
}

/// `window` opened on this monitor.
pub fn opened_on(st: &mut State, window: &str, output: &str) {
    match window {
        NOTCH => output.clone_into(&mut st.notch.page_out),
        POP => output.clone_into(&mut st.notch.pop_out),
        switcher::WINDOW => switcher::opened_on(st, output),
        _ => {}
    }
}

pub fn update(st: &mut State, act: Act) -> Vec<Msg> {
    match act {
        // Not under the lock screen.
        Act::Open(_) | Act::Toggle(_) | Act::Icon(_) | Act::Dash | Act::Pop(_) if st.topic("locked") == true => Vec::new(),
        // A shortcut from another machine: what this one has is there.
        Act::Open(Page::Rog) | Act::Toggle(Page::Rog) if machine::lacks(Thing::Asus) => open(st, Page::Widgets),
        Act::Pop(Pop::Battery) if machine::lacks(Thing::Battery) => Vec::new(),
        Act::Pop(Pop::Updates) if machine::lacks(Thing::Packages) => Vec::new(),
        Act::Open(p) => open(st, p),
        Act::Toggle(p) | Act::Icon(p) if page(st) == Some(p) => vec![Msg::Close(NOTCH)],
        Act::Icon(p) => {
            let out = open(st, p);
            st.notch.frame.icon = true;
            out
        }
        Act::Toggle(p) => open(st, p),
        Act::Dash => match page(st) {
            Some(p) if p.dash() => vec![Msg::Close(NOTCH)],
            _ => open(st, Page::Widgets),
        },
        Act::Close => vec![Msg::Close(NOTCH)],
        Act::Pop(Pop::Tray) if pop_tray::on_icon(st) => pop_tray::arrow(st),
        Act::Pop(p) if pop(st) == Some(p) => vec![Msg::Close(POP)],
        // It would be an empty box.
        Act::Pop(Pop::Tray) if pop_tray::choices(st).is_empty() => Vec::new(),
        Act::Pop(p) => {
            let mut out = leave_pop(st);
            st.notch.pop = Some(p);
            out.push(Msg::Show(POP));
            out.extend(p.opened(st));
            out
        }
        Act::ClosePop => vec![Msg::Close(POP)],
        Act::Timer(id) => timer(st, id),
        Act::Bar(a) => bar::update(st, a),
        Act::Frame(a) => frame::update(st, a),
        Act::Note(a) => note::update(st, a),
        Act::Clipboard(a) => clipboard::update(st, a),
        Act::Emoji(a) => emoji::update(st, a),
        Act::Kanban(a) => kanban::update(st, a),
        Act::Keys(a) => keys::update(st, a),
        Act::Launcher(a) => launcher::update(st, a),
        Act::Metrics(a) => metrics::update(st, a),
        Act::Mixer(a) => mixer::update(st, a),
        Act::Notes(a) => notes::update(st, a),
        Act::Power(a) => power::update(st, a),
        Act::Rog(a) => rog::update(st, a),
        Act::Tools(a) => tools::update(st, a),
        Act::Wallpapers(a) => wallpapers::update(st, a),
        Act::Widgets(a) => widgets::update(st, a),
        Act::PopBattery(a) => pop_battery::update(st, a),
        Act::PopClaude(a) => pop_claude::update(st, a),
        Act::PopClock(a) => pop_clock::update(st, a),
        Act::PopControls(a) => pop_controls::update(st, a),
        Act::PopPresets(a) => pop_presets::update(st, a),
        Act::PopTray(a) => pop_tray::update(st, a),
        Act::PopUpdates(a) => pop_updates::update(st, a),
        Act::Nets(a) => widgets::nets::update(st, a),
        Act::TrayDrag(a) => tray_drag::update(st, a),
        Act::Cam(a) => cam::update(st, a),
    }
}

fn open(st: &mut State, p: Page) -> Vec<Msg> {
    if page(st) == Some(p) {
        return Vec::new();
    }
    let mut out = match page(st) {
        Some(old) => old.closed(st),
        None => Vec::new(),
    };
    st.notch.page = Some(p);
    st.notch.frame.icon = false;
    out.push(Msg::Show(NOTCH));
    out.extend(p.opened(st));
    out.extend(note::opened(st, p));
    if p.dash() {
        out.push(Msg::Arm(AHEAD, AHEAD_MS));
    }
    out
}

/// The dashboard is open and at rest: its other pages get what they would
/// wait for (and paint themselves again with) while they slide in.
fn ahead(st: &State) -> Vec<Msg> {
    match page(st) {
        Some(p) if p.dash() => {
            metrics::prepare(st);
            wallpapers::prepare(st)
        }
        _ => Vec::new(),
    }
}

fn leave_pop(st: &mut State) -> Vec<Msg> {
    match pop(st) {
        Some(old) => old.closed(st),
        None => Vec::new(),
    }
}

/// The bar is another one now (or the same one, again).
pub fn bar_changed(st: &mut State) -> Vec<Msg> {
    bar::let_go(st);
    tray_own::bar_changed(st);
    tray_drag::drop_it(st);
    live::follow(st)
}

/// `window` closed on its own (a click outside, Escape, another popup).
pub fn window_closed(st: &mut State, window: &str) -> Vec<Msg> {
    match window {
        NOTCH => {
            let mut out = st.notch.page.map(|p| p.closed(st)).unwrap_or_default();
            // The side of the bar it hung from goes on.
            if st.notch.frame.icon {
                out.extend(bar::pop_closed(st));
            }
            out
        }
        POP => {
            let mut out = st.notch.pop.map(|p| p.closed(st)).unwrap_or_default();
            out.extend(bar::pop_closed(st));
            out
        }
        _ => Vec::new(),
    }
}

/// Timers go to whoever armed them: "notch/<place>/<what>".
fn timer(st: &mut State, id: &'static str) -> Vec<Msg> {
    match id.split('/').nth(1).unwrap_or("") {
        "ahead" => ahead(st),
        "bar" => bar::timer(st, id),
        "frame" => frame::timer(st, id),
        "note" => note::timer(st, id),
        "osd" => osd_side::timer(st, id),
        "live" => live::timer(st, id),
        "rec" => rec::timer(st, id),
        "cam" => cam::timer(st, id),
        "clipboard" => clipboard::timer(st, id),
        "emoji" => emoji::timer(st, id),
        "launcher" => launcher::timer(st, id),
        "metrics" => metrics::timer(st, id),
        "mixer" => mixer::timer(st, id),
        "kanban" => kanban::timer(st, id),
        "keys" => keys::timer(st, id),
        "notes" => notes::timer(st, id),
        "power" => power::timer(st, id),
        "rog" => rog::timer(st, id),
        "tools" => tools::timer(st, id),
        "widgets" => widgets::timer(st, id),
        "pop_battery" => pop_battery::timer(st, id),
        "pop_claude" => pop_claude::timer(st, id),
        "pop_clock" => pop_clock::timer(st, id),
        "pop_controls" => pop_controls::timer(st, id),
        "pop_presets" => pop_presets::timer(st, id),
        "nets" => widgets::nets::timer(st, id),
        "tray_own" => tray_own::timer(st, id),
        "tray" => tray_drag::timer(st, id),
        _ => Vec::new(),
    }
}

/// A new value of a topic: every place sees it, open or not.
pub fn topic(st: &mut State, name: &str) -> Vec<Msg> {
    contour::again(st);
    let mut out = tray_own::topic(st, name);
    out.extend(bar::topic(st, name));
    out.extend(widgets::nets::topic(st, name));
    out.extend(outputs::topic(st, name));
    // Before the popups that show it.
    out.extend(mixer::topic(st, name));
    out.extend(note::topic(st, name));
    out.extend(live::topic(st, name));
    out.extend(rec::topic(st, name));
    out.extend(tray_drag::topic(st, name));
    out.extend(switcher::topic(st, name));
    for p in Page::ALL {
        out.extend(p.topic(st, name));
    }
    for p in Pop::ALL {
        out.extend(p.topic(st, name));
    }
    out
}

/// The keys of the page or the popup itself, before `focus` walks its
/// controls.
pub fn own_key(st: &mut State, window: &str, key: &KeyPress) -> Option<Vec<Msg>> {
    match window {
        NOTCH => page(st).and_then(|p| p.key(st, key)),
        POP => pop(st).and_then(|p| p.key(st, key)),
        _ => None,
    }
}

pub fn key(st: &mut State, window: &str, key: KeyPress) -> Vec<Msg> {
    match (own_key(st, window, &key), key) {
        (Some(out), _) => out,
        (None, KeyPress::Escape) if window == NOTCH => vec![Msg::Close(NOTCH)],
        (None, KeyPress::Escape) if window == POP => vec![Msg::Close(POP)],
        // What a page of the dashboard does not use walks its tabs.
        (None, key) if window == NOTCH => match page(st).and_then(|p| frame::rail_key(st, p, &key)) {
            Some(p) => open(st, p),
            None => Vec::new(),
        },
        _ => Vec::new(),
    }
}

/// A key before the focused field gets it (`ui::App::on_chord`).
pub fn chord(st: &mut State, window: &str, chord: ui::Chord) -> Option<Vec<Msg>> {
    if window == POP {
        return if pop(st)? == Pop::Presets { pop_presets::chord(st, chord) } else { None };
    }
    let now = page(st).filter(|_| window == NOTCH)?;
    if let Some(p) = frame::rail_chord(st, now, &chord) {
        return Some(open(st, p));
    }
    match now {
        Page::Clipboard => clipboard::chord(st, chord),
        Page::Kanban => kanban::chord(st, chord),
        Page::Keys => keys::chord(st, chord),
        Page::Launcher => launcher::chord(st, chord),
        Page::Emoji => emoji::chord(st, chord),
        Page::Notes => notes::chord(st, chord),
        _ => None,
    }
}

/// `Msg::Input("notch/<page>", text)`.
pub fn typed(st: &mut State, field: &'static str, text: String) -> Vec<Msg> {
    match field.strip_prefix("notch/") {
        Some(word) => match (Page::parse(word), Pop::parse(word)) {
            (Some(p), _) => p.typed(st, text),
            (_, Some(p)) => p.typed(st, text),
            _ => Vec::new(),
        },
        None => Vec::new(),
    }
}

/// `Msg::Submit("notch/<page>")`.
pub fn submit(st: &mut State, field: &'static str) -> Vec<Msg> {
    match field.strip_prefix("notch/").map(|w| (Page::parse(w), Pop::parse(w))) {
        Some((Some(p), _)) => p.submit(st),
        Some((_, Some(p))) => p.submit(st),
        _ => Vec::new(),
    }
}

/// `nosbar notch …`, and the old popups' names while the notch is on.
pub fn command(st: &mut State, words: &[&str]) -> Option<Result<Vec<Msg>, String>> {
    if !on() {
        // Aylur's menu asks nothing by itself.
        return matches!(words, ["notch", "ask", _]).then(|| Ok(vec![Msg::Toggle("powermenu")]));
    }
    let act = |st: &mut State, a: Act| Some(Ok(update(st, a)));
    match words {
        ["notch", "close"] => Some(Ok(vec![Msg::Close(NOTCH), Msg::Close(POP)])),
        ["notch", "dash"] => act(st, Act::Dash),
        ["notch", "preset", name] => Some(pop_presets::use_named(st, name)),
        ["notch", "keys"] | ["notch", "open", "keys"] if !keys::available(st) => Some(Err("notch: no shortcuts to show here".into())),
        ["notch", "ask", w] => Some(power::ask(st, w)),
        ["notch", "open", w] => Some(Place::parse(w).map(|p| p.open(st)).ok_or_else(usage)),
        ["notch", w] => Some(Place::parse(w).map(|p| p.toggle(st)).ok_or_else(usage)),
        ["notch", ..] => Some(Err(usage())),
        ["toggle", w] => Some(Ok(instead(w)?.toggle(st))),
        ["open", w] => Some(Ok(instead(w)?.open(st))),
        ["close", w] => Some(Ok(instead(w)?.close(st))),
        _ => None,
    }
}

fn usage() -> String {
    let pages = Page::ALL.iter().map(|p| p.name()).chain(Pop::ALL.iter().map(|p| p.name()));
    format!("usage: notch [open] {} | notch dash|close | notch ask logout|reboot|poweroff | notch preset NAME", pages.collect::<Vec<_>>().join("|"))
}

/// Where a menu lives.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    Page(Page),
    Pop(Pop),
    /// A page of the controls.
    Controls(pop_controls::Detail),
    /// The dashboard with one of its details open.
    Detail(widgets::Detail),
}
impl Place {
    fn parse(word: &str) -> Option<Self> {
        let page = Page::parse(word).map(Self::Page);
        page.or_else(|| Pop::parse(word).map(Self::Pop)).or_else(|| widgets::Detail::parse(word).map(Self::Detail))
    }
    fn shows(self, st: &State) -> bool {
        match self {
            Self::Page(p) => page(st) == Some(p),
            Self::Pop(p) => pop(st) == Some(p),
            Self::Controls(d) => pop_controls::detail(st) == Some(d),
            Self::Detail(d) => widgets::detail(st) == Some(d),
        }
    }
    pub fn open(self, st: &mut State) -> Vec<Msg> {
        match self {
            _ if self.shows(st) => Vec::new(),
            Self::Page(p) => update(st, Act::Open(p)),
            Self::Pop(p) => update(st, Act::Pop(p)),
            Self::Controls(d) => update(st, Act::PopControls(pop_controls::Act::Toggle(d))),
            Self::Detail(_) if st.topic("locked") == true => Vec::new(),
            Self::Detail(d) => {
                let mut out = open(st, Page::Widgets);
                out.extend(widgets::show(st, Some(d)));
                out
            }
        }
    }
    fn close(self, st: &State) -> Vec<Msg> {
        let window = if matches!(self, Self::Pop(_) | Self::Controls(_)) { POP } else { NOTCH };
        if self.shows(st) { vec![Msg::Close(window)] } else { Vec::new() }
    }
    fn toggle(self, st: &mut State) -> Vec<Msg> {
        if self.shows(st) { self.close(st) } else { self.open(st) }
    }
}

/// There is one menu for each thing and it is the notch's: what opens
/// instead of each of Aylur's popups, for either bar, a shortcut or the CLI
/// (`old_menus.rs` goes through all of them).
pub fn instead(window: &str) -> Option<Place> {
    Some(match window {
        "app_launcher" => Place::Page(Page::Launcher),
        "clipboard" => Place::Page(Page::Clipboard),
        "powermenu" => Place::Page(Page::Power),
        "wallpapers" => Place::Page(Page::Wallpapers),
        "quicksettings" | "media" => Place::Page(Page::Widgets),
        super::wifi_menu::NAME => Place::Pop(Pop::Wifi),
        "calendar" => Place::Pop(Pop::Clock),
        super::tray::POPUP | "tray_menu" => Place::Pop(Pop::Tray),
        "rog" => Place::Page(Page::Rog),
        "display" => Place::Controls(pop_controls::Detail::Display),
        "keyboard" => Place::Controls(pop_controls::Detail::Keyboard),
        _ => return None,
    })
}

pub fn view(st: &State, window: &str, screen: Screen) -> Option<Element<Msg>> {
    if window != BAR {
        contour::point_window(st, window, screen);
    }
    Some(match window {
        BAR => bar::view(st, screen),
        NOTCH => {
            wallpapers::ahead(st, screen);
            frame::view(st, screen)
        }
        POP => frame::popup(st, screen),
        NOTE => note::view(st, screen),
        OSD => osd_side::view(st, screen),
        LIVE => live::view(st, screen),
        REC => rec::view(st, screen),
        CAM => cam::view(st, screen),
        CARRY => tray_drag::view(st, screen),
        switcher::WINDOW => switcher::view(st, screen),
        super::snip::WINDOW if crate::services::gnome::offers("captura.abrir") => capture::view(st, screen),
        _ => return None,
    })
}

/// Data of a topic for the pages (`Value::Null` before the first one).
pub fn data<'a>(st: &'a State, topic: &str) -> &'a Value {
    st.topic(topic)
}
