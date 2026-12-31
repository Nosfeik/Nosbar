//! The shell: window bookkeeping (what eww.rs + eww did) and the shared
//! state every view reads. Views are plain functions `fn(&State) -> Element<Msg>`
//! split by area:
//!
//! * `bar`      vertical (left) and horizontal (top) bar
//! * `popups`   calendar, media, quicksettings (notification center), powermenu
//! * `tools`    app_launcher, wallpapers, clipboard, display, keyboard
//! * `osd`      volume osd, caps lock osd, notification popups
//!
//! Views never block: anything that talks to a service goes through
//! `Msg::Run` (backend command, executed off the UI thread).

mod app_glyphs;
pub mod bar;
mod bar_motion;
#[cfg(test)]
mod bar_fit;
mod battery;
pub mod dock;
mod entrance;
pub(crate) mod focus;
mod latest;
mod mic;
mod notification;
pub mod notch;
mod popup_motion;
mod qsnoti;
pub mod osd;
mod osd_motion;
pub mod pildora;
pub mod popups;
pub mod rog;
pub mod settings;
mod settings_access;
#[cfg(test)]
mod settings_bench;
#[cfg(test)]
mod settings_glass;
mod settings_dock;
mod settings_look;
mod settings_monitors;
pub mod settings_notch;
pub mod settings_other;
mod settings_rules;
mod settings_ws;
pub mod settings_p2;
pub mod settings_p3;
mod settings_rec;
mod settings_subs;
mod settings_themes;
mod sys_pills;
pub mod snip;
#[cfg(test)]
mod icon_tests;
#[cfg(test)]
mod motion_shots;
#[cfg(test)]
mod regress_shots;
#[cfg(test)]
mod lateral_shots;
#[cfg(test)]
mod stability;
#[cfg(test)]
mod visual_shots;
pub mod steady;
pub mod tools;
mod tools_motion;
pub mod tray;
pub mod weather;
mod welcome;
mod wifi_menu;

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::OnceLock;

use serde_json::Value;

use crate::services::{apps, avatars, clipboard, display, i3, wallpaper};
use crate::settings::{self as cfg, Settings, Val};
use crate::ui::{self, App, Edge, Effect, Element, KeyPress, Rect, Screen, WindowKind, WindowSpec};

/// Space i3 keeps free for the bar (gaps), same as bar-daemon.
pub const LEFT_RESERVED: u32 = 53;
pub const TOP_RESERVED: u32 = 35;
/// Width of the `bar_left` window: the reserved space plus 8 px that fall on
/// i3's 16 px gap, so the panel's shadow (Aylur's `0 0 5px rgba(0,0,0,.3)`)
/// is not cut on the right side. Windows still start at LEFT_RESERVED + gap.
pub const LEFT_DOCK: u32 = LEFT_RESERVED + 8;

/// The bar's size setting (Compacta/Normal/Grande) scales the whole bar
/// window; these are the sizes above times that factor, in logical px.
pub fn bar_factor() -> f32 {
    cfg::with(|s| s.bar_size().factor())
}
fn scaled(v: u32) -> f32 {
    (v as f32 * bar_factor()).round()
}
/// The pildora style floats a 56 px capsule 12 px from the edge, on any
/// side: its sizes replace the ones above (`pildora::tokens`).
fn pildora_scaled(v: f32) -> f32 {
    (v * bar_factor()).round()
}
/// Under the top bar with the notch everything keeps the distance its pills
/// keep between them: the bar from the pills, the screen's edges and the
/// windows, and the popups from the bar (px, whatever the bar's size).
pub const EDGE: f32 = notch::bar::GAP;
/// The panel of the vertical bar (`LEFT_RESERVED` has 8 px on its left).
const LEFT_PANEL: f32 = LEFT_RESERVED as f32 - 8.0;
/// Room for its shadow in the dock window, on the windows' side.
pub const DOCK_SHADOW: f32 = 8.0;

/// First pixel row for the vertical bar and the popups: the pills' bottom.
pub fn under_top() -> f32 {
    (notch::zone() - EDGE).max(0.0)
}
/// The bar's panel and its distance to the screen's edge, beside the notch:
/// (room, panel), the bar's size applied.
fn beside_notch() -> Option<(f32, f32)> {
    notch::on().then(|| {
        if crate::theme::nosbar() {
            (EDGE, notch::bar::PILL)
        } else if crate::theme::pildora() {
            (cfg::with(Settings::bar_gap), pildora::tokens::BAR * bar_factor())
        } else {
            // Compact: exactly a pill wide, one column with the launcher's.
            let compact = cfg::with(Settings::bar_size) == cfg::BarSize::Compact;
            (EDGE, if compact { notch::bar::PILL } else { LEFT_PANEL * bar_factor() })
        }
    })
}

pub fn left_reserved() -> f32 {
    if let Some((edge, panel)) = beside_notch() {
        return (edge + panel + EDGE).round();
    }
    if crate::theme::pildora() {
        return pildora_scaled(pildora::tokens::reserved());
    }
    scaled(LEFT_RESERVED)
}
pub fn left_dock() -> f32 {
    if let Some((edge, panel)) = beside_notch() {
        // The shadow of glass goes as far as it does (`notch::below`).
        let past = if crate::theme::is_glass() { EDGE + notch::GLASS_SHADOW } else { DOCK_SHADOW };
        return (edge + panel + past).round();
    }
    if crate::theme::pildora() {
        return pildora_scaled(pildora::tokens::dock());
    }
    scaled(LEFT_DOCK)
}
pub fn top_reserved() -> f32 {
    if let (true, Some((edge, panel))) = (crate::theme::pildora(), beside_notch()) {
        return (edge + panel + EDGE).round();
    }
    if crate::theme::pildora() {
        return pildora_scaled(pildora::tokens::reserved());
    }
    scaled(TOP_RESERVED)
}
/// Thickness of the horizontal bar's window.
pub fn top_dock() -> f32 {
    if let (true, Some((edge, panel))) = (crate::theme::pildora(), beside_notch()) {
        return (edge + panel + DOCK_SHADOW).round();
    }
    if crate::theme::pildora() {
        return pildora_scaled(pildora::tokens::dock());
    }
    top_reserved()
}
/// Space the popups leave for the bar (eww's popup spacer: 69 / 35).
pub fn popup_spacer_left() -> f32 {
    if notch::on() {
        return left_reserved() + if crate::theme::pildora() { EDGE } else { 0.0 };
    }
    if crate::theme::pildora() {
        return left_dock();
    }
    left_reserved() + 16.0
}
pub fn popup_spacer_top() -> f32 {
    // `App::view` already left the top bar out of their screen.
    if notch::top() {
        return EDGE;
    }
    if notch::on() {
        return top_reserved() + if crate::theme::pildora() { EDGE } else { 0.0 };
    }
    if crate::theme::pildora() {
        return top_dock();
    }
    top_reserved()
}

/// Ajustes → Barra → Opacidad, held at 1 when translucent pixels cannot
/// reach the screen (X11 without a compositor shapes them away and the bar
/// would lose its background).
pub fn bar_opacity() -> f32 {
    if ui::translucent() {
        crate::settings::with(crate::settings::Settings::bar_opacity)
    } else {
        1.0
    }
}

/// Ajustes → Notificaciones → Posición: where the toasts go (halign,
/// valign), None = the style's own place.
pub fn note_align() -> Option<(ui::Align, ui::Align)> {
    use ui::Align::{Center, End, Start};
    match cfg::with(Settings::note_position) {
        "top-left" => Some((Start, Start)),
        "top" => Some((Center, Start)),
        "top-right" => Some((End, Start)),
        "bottom-left" => Some((Start, End)),
        "bottom-right" => Some((End, End)),
        _ => None,
    }
}

/// The side the toasts slide from: the bar's with the style's own place,
/// else the nearest side of the chosen corner.
pub fn note_motion_pos(pos: BarPos) -> BarPos {
    match cfg::with(Settings::note_position) {
        "top-left" | "bottom-left" => BarPos::Left,
        "top-right" | "bottom-right" => BarPos::Right,
        "top" => BarPos::Top,
        _ => pos,
    }
}

/// Ajustes → Notificaciones → Posición del OSD: (halign, valign) of the
/// volume and brightness pill, None = the style's (right edge).
pub fn osd_align() -> Option<(ui::Align, ui::Align)> {
    use ui::Align::{Center, End, Start};
    match cfg::with(Settings::osd_position) {
        "left" => Some((Start, Center)),
        "bottom" => Some((Center, End)),
        _ => None,
    }
}

/// `gap` on every side, plus the bar's room on its own side: for windows
/// placed in a corner or on an edge of the screen.
pub fn edge_room(pos: BarPos, gap: f32) -> ui::Edges {
    let mut e = ui::Edges::all(gap);
    let (side, top) = if crate::theme::pildora() || notch::on() {
        (popup_spacer_left(), popup_spacer_top())
    } else {
        (left_dock(), top_reserved())
    };
    match pos {
        BarPos::Left => e.left += side,
        BarPos::Right => e.right += side,
        BarPos::Top => e.top += top,
        BarPos::Bottom => e.bottom += top,
    }
    e
}

/// Popups toggled from the bar / i3 binds.
pub const POPUPS: &[&str] = &[
    tray::POPUP,
    "rog",
    "tray_menu",
    "calendar",
    "media",
    "quicksettings",
    "powermenu",
    "app_launcher",
    "wallpapers",
    "clipboard",
    "display",
    "keyboard",
    settings::WINDOW,
    notch::NOTCH,
    notch::POP,
    welcome::WINDOW,
];

/// Popups that need keyboard focus and an explicit keyboard grab.
const DIALOGS: &[&str] = &[
    "rog",
    settings::WINDOW,
    "powermenu",
    "app_launcher",
    "clipboard",
    "wallpapers",
    "tray_menu",
    notch::NOTCH,
    welcome::WINDOW,
];

const OSD_MS: u64 = 2000;
const LOCK_OSD_MS: u64 = 1200;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum BarPos {
    Left,
    Top,
    /// Right and bottom: only the pildora style draws them, or any style
    /// beside the notch (`shown`).
    Right,
    Bottom,
}

impl BarPos {
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "left" => Some(Self::Left),
            "top" => Some(Self::Top),
            "right" => Some(Self::Right),
            "bottom" => Some(Self::Bottom),
            _ => None,
        }
    }
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Left => "left",
            Self::Top => "top",
            Self::Right => "right",
            Self::Bottom => "bottom",
        }
    }
    /// The bar runs along the top or the bottom edge.
    pub fn horizontal(self) -> bool {
        matches!(self, Self::Top | Self::Bottom)
    }
    /// Where the bar goes with the current style: right and bottom fall
    /// back to left and top outside pildora. With the notch top is its own
    /// bar. On a full desktop the dock lives at the bottom and covers its middle.
    pub fn shown(self) -> Self {
        self.shown_for(notch::on())
    }
    pub fn shown_for(self, notch: bool) -> Self {
        self.shown_on(crate::session::full(), notch)
    }
    fn shown_on(self, dock: bool, notch: bool) -> Self {
        match self {
            Self::Bottom if dock => Self::Top,
            Self::Right if !notch && !crate::theme::pildora() => Self::Left,
            Self::Bottom if !notch && !crate::theme::pildora() => Self::Top,
            p => p,
        }
    }
    /// Where `bar toggle` takes it: to the top, or to the side it had last.
    pub fn other(self) -> Self {
        if !self.horizontal() {
            return Self::Top;
        }
        cfg::with(|s| Self::parse(&s.s("bar.side"))).unwrap_or(Self::Left)
    }
    /// (toward the bar, away from it): the sides popups come from and go to.
    pub fn sides(self) -> (ui::Side, ui::Side) {
        use ui::Side;
        match self {
            Self::Left => (Side::Left, Side::Right),
            Self::Right => (Side::Right, Side::Left),
            Self::Top => (Side::Top, Side::Bottom),
            Self::Bottom => (Side::Bottom, Side::Top),
        }
    }
    /// Name of the bar's window.
    pub fn window(self) -> &'static str {
        match self {
            Self::Left => "bar_left",
            Self::Top => "bar_top",
            Self::Right => "bar_right",
            Self::Bottom => "bar_bottom",
        }
    }
}

#[derive(Clone, Debug)]
pub enum Msg {
    /// Backend command, same words as the CLI: `["volume","set","40"]`,
    /// `["player","spotify","next"]`, `["apps","launch","firefox.desktop"]`...
    Run(Vec<String>),
    /// The same for a value being moved (its last word): one after the other,
    /// and of those of a kind that are waiting only the newest.
    Latest(Vec<String>),
    Tray(String, crate::services::tray::Action),
    /// Shell command line, detached (powermenu actions, launching tools).
    Spawn(String),
    Toggle(&'static str),
    Close(&'static str),
    BarToggle,
    ThemeToggle,
    /// Text typed in an Input: field is "launcher" or "clipboard".
    Input(&'static str, String),
    /// Enter in an Input.
    Submit(&'static str),
    /// Small view-local values (calendar month offset, selected player,
    /// selected row...), stored in `State::ui`. Keys must start with the
    /// window name ("calendar_month", "media_player"): they are reset when
    /// that window opens.
    SetUi(&'static str, i64),
    /// Mouse wheel over a navigable list (window name, rows to scroll).
    ScrollList(&'static str, i64),
    /// Wheel over a list whose offset the view keeps in `State::ui`:
    /// (offset key, list key, list id, step, max). The step is added when
    /// the message is handled, so every step of a burst counts; another
    /// list (a new id) starts from its top.
    ScrollUi(&'static str, &'static str, i64, i64, i64),
    /// Several messages from one click (launch an app and close the launcher).
    Many(Vec<Msg>),
    /// Drag over an `on_drag` element (source, phase and position).
    Drag(&'static str, ui::Drag),
    /// Settings: change one key (saved and applied at once).
    Setting(&'static str, Val),
    /// Several keys, saved and applied in one go (a preset).
    Settings(Vec<(&'static str, Val)>),
    /// Settings: back to the defaults of a section ("bar", "workspaces"...).
    SettingsReset(&'static str),
    /// Quick settings: show the Wi-Fi list in the panel (opening it if it
    /// is closed), or go back to the quick controls.
    WifiMenu(bool),
    /// The bar's network icon: quick settings on the Wi-Fi list, or closed
    /// if it already shows it.
    WifiList,
    /// The capture bar (Super+Shift+S).
    Snip(snip::Act),
    /// A model that takes the noise away: get it, stop that, delete it.
    NoiseModel(&'static str, crate::services::recorder::noise::Act),
    /// A model that writes the captions: get it, stop that, delete it.
    CaptionModel(&'static str, crate::services::recorder::voice::shop::Act),
    /// The model that finds who is in front of the webcam.
    PersonModel(crate::services::recorder::matte::Act),
    /// Where the windows of each app open.
    Rules(settings_rules::Act),
    /// The themes, and the one that is being made.
    Themes(settings_themes::Act),
    /// The top bar and its notch.
    Notch(notch::Act),
    /// Our own dock.
    Dock(dock::Act),
    /// The first setup.
    Welcome(welcome::Act),
    /// The workspaces on Super+Tab.
    Switcher(notch::switcher::Act),
    /// Open a window of `POPUPS` (nothing if it already is).
    Show(&'static str),
    /// Call back after some ms with `notch::Act::Timer(id)`; arming an id
    /// again replaces it. Ids start with "notch/".
    Arm(&'static str, u64),
    Disarm(&'static str),
    /// The next change of this window animates like this.
    Motion(&'static str, ui::Transition),
    /// Give the focus to this text field of the notch, with its text
    /// selected or the caret at the end (a text area keeps its own).
    Focus(&'static str, bool),
    /// The same in this window.
    FocusIn(&'static str, &'static str, bool),
    /// Scroll to this control of the window, which just came up.
    IntoView(&'static str, String),
    /// Do this with that control staying where it is on the screen.
    Hold(&'static str, String, Box<Msg>),
}

/// What quick settings shows, to pick the transition of each change.
#[derive(Clone, Debug, Default, PartialEq)]
struct QsShape {
    open: bool,
    list: bool,
    /// On the list: the network asking for its password, the radio and the
    /// networks in order.
    asking: Option<String>,
    enabled: Option<bool>,
    nets: Vec<String>,
    /// On the quick controls: tiles and notifications (`popup_motion`).
    controls: popup_motion::QsControls,
}

impl QsShape {
    fn of(st: &State) -> Self {
        let open = st.open.contains("quicksettings");
        let list = wifi_menu::is_open(st);
        if !list {
            let controls = if open { popup_motion::qs_controls(st) } else { Default::default() };
            return Self { open, controls, ..Self::default() };
        }
        let w = st.topic("wifi");
        Self {
            open,
            list,
            asking: w["need_password"].as_str().map(str::to_owned),
            enabled: w["enabled"].as_bool(),
            nets: w["networks"]
                .as_array()
                .map(|n| n.iter().take(40).filter_map(|n| n["ssid"].as_str().map(str::to_owned)).collect())
                .unwrap_or_default(),
            controls: Default::default(),
        }
    }

    /// The transition from `self` to `new`, if it is a visible change.
    fn transition(&self, new: &Self, bar: BarPos) -> Option<ui::Transition> {
        use ui::{Side, Transition};
        // From the bar's side, a short way, fading (with a compositor).
        let (toward, away) = bar.sides();
        match (self.open, new.open) {
            (false, true) => Some(Transition::nudge(toward, 24.0).stagger(25)),
            (true, false) => Some(Transition::nudge(away, 24.0).ms(160)),
            (false, false) => None,
            (true, true) if self.list != new.list => Some(if new.list {
                Transition::slide(Side::Right).on("qs-page").stagger(25)
            } else {
                Transition::slide(Side::Left).on("qs-page")
            }),
            // Only the notification list: its own (`osd_motion`).
            (true, true) if self != new => Some(
                self.controls
                    .notes_change(&new.controls)
                    .and_then(|(a, b, regrouped)| osd_motion::bell_list(a, b, regrouped))
                    .unwrap_or_else(|| if new.list { Transition::fade().stagger(20) } else { popup_motion::qs_tiles() }),
            ),
            (true, true) => None,
        }
    }
}

/// A dialog list driven from the keyboard (launcher apps, clipboard history).
/// The view shows rows from `top` on, so the engine scroll offset stays 0 and
/// moving the selection can keep it visible without asking the engine.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NavList {
    pub window: &'static str,
    /// `State::ui` keys: selected row and first row shown.
    pub sel: &'static str,
    pub top: &'static str,
    /// Rows that fit in the viewport (rows have a fixed height).
    pub visible: usize,
}

pub const LAUNCHER_LIST: NavList = NavList {
    window: "app_launcher",
    sel: "app_launcher_sel",
    top: "app_launcher_top",
    visible: tools::LAUNCHER_VISIBLE,
};
pub const CLIPBOARD_LIST: NavList = NavList {
    window: "clipboard",
    sel: "clipboard_sel",
    top: "clipboard_top",
    visible: tools::CLIPBOARD_VISIBLE,
};
/// Wallpaper picker: the grid rows scroll like a list, the column is kept
/// apart in `WALLPAPER_COL`.
pub const WALLPAPER_GRID: NavList = NavList {
    window: "wallpapers",
    sel: "wallpapers_row",
    top: "wallpapers_top",
    visible: tools::WALLPAPER_VISIBLE,
};
pub const WALLPAPER_COL: &str = "wallpapers_col";

/// Keyboard layouts popup: the row the arrow keys are on (`State::ui`;
/// cleared when the popup opens, like every `keyboard*` key).
pub const KEYBOARD_SEL: &str = "keyboard_sel";

/// The highlighted layout row: the one the arrow keys moved to, or the
/// active layout until they move.
pub fn keyboard_cursor(st: &State) -> Option<usize> {
    let layouts = st.topic("keyboard")["layouts"].as_array()?;
    if layouts.is_empty() {
        return None;
    }
    match st.ui.get(KEYBOARD_SEL) {
        Some(&i) => Some((i.max(0) as usize).min(layouts.len() - 1)),
        None => layouts.iter().position(|l| l["active"].as_bool() == Some(true)),
    }
}

/// Selected cell of the wallpaper grid: (row, column, first row shown).
/// Until an arrow key moves it, it is the active wallpaper (the topic is
/// refreshed after the picker opens, so this is computed, not stored).
pub fn wallpaper_cursor(st: &State) -> (usize, usize, usize) {
    let g = WALLPAPER_GRID;
    let rows = g.rows(st);
    let cells = |r: usize| rows.get(r).and_then(Value::as_array).map_or(0, Vec::len);
    if st.ui.contains_key(g.sel) {
        let (r, top) = g.window_of(st);
        let c = (st.ui(WALLPAPER_COL).max(0) as usize).min(cells(r).saturating_sub(1));
        return (r, c, top);
    }
    let (r, c) = rows
        .iter()
        .enumerate()
        .find_map(|(r, row)| {
            let c = row
                .as_array()?
                .iter()
                .position(|w| w["active"].as_bool() == Some(true))?;
            Some((r, c))
        })
        .unwrap_or((0, 0));
    let top = match st.ui.get(g.top) {
        Some(_) => g.window_of(st).1,
        None => (r + 1).saturating_sub(g.visible).min(g.max_top(rows.len())),
    };
    (r, c, top)
}

/// Store the computed cursor so moves and the wheel start from it.
fn wallpaper_seed(st: &mut State) {
    if !st.ui.contains_key(WALLPAPER_GRID.sel) {
        let (r, c, top) = wallpaper_cursor(st);
        st.ui.insert(WALLPAPER_GRID.sel, r as i64);
        st.ui.insert(WALLPAPER_COL, c as i64);
        st.ui.insert(WALLPAPER_GRID.top, top as i64);
    }
}

/// Arrow keys over the grid: Left/Right within the row, Up/Down between
/// rows (the column is clamped to a shorter last row); scrolls to show it.
pub fn wallpaper_move(st: &mut State, d_row: i64, d_col: i64) {
    if WALLPAPER_GRID.rows(st).is_empty() {
        return;
    }
    wallpaper_seed(st);
    let (_, c, _) = wallpaper_cursor(st);
    WALLPAPER_GRID.step(st, d_row);
    st.ui.insert(WALLPAPER_COL, (c as i64 + d_col).max(0));
    let (_, c, _) = wallpaper_cursor(st);
    st.ui.insert(WALLPAPER_COL, c as i64);
}

pub fn wallpaper_selected(st: &State) -> Option<&Value> {
    let (r, c, _) = wallpaper_cursor(st);
    WALLPAPER_GRID.rows(st).get(r)?.as_array()?.get(c)
}

impl NavList {
    pub fn of(window: &str) -> Option<Self> {
        [LAUNCHER_LIST, CLIPBOARD_LIST, WALLPAPER_GRID]
            .into_iter()
            .find(|l| l.window == window)
    }
    pub fn rows(self, st: &State) -> &[Value] {
        let v = match self.window {
            "clipboard" => &st.topic("clipboard")["items"],
            "wallpapers" => &st.topic("wallpapers")["rows"],
            _ => st.topic("apps"),
        };
        v.as_array().map(Vec::as_slice).unwrap_or(&[])
    }
    fn max_top(self, n: usize) -> usize {
        n.saturating_sub(self.visible)
    }
    /// (selected row, first row shown), clamped to the current rows: the
    /// topic can shrink while the dialog is open.
    pub fn window_of(self, st: &State) -> (usize, usize) {
        let n = self.rows(st).len();
        let sel = (st.ui(self.sel).max(0) as usize).min(n.saturating_sub(1));
        let top = (st.ui(self.top).max(0) as usize).min(self.max_top(n));
        (sel, top)
    }
    pub fn selected(self, st: &State) -> Option<&Value> {
        self.rows(st).get(self.window_of(st).0)
    }
    /// Move the selection by `delta` (clamped) and scroll just enough to show it.
    pub fn step(self, st: &mut State, delta: i64) {
        let n = self.rows(st).len();
        if n == 0 {
            return;
        }
        let (sel, mut top) = self.window_of(st);
        let sel = (sel as i64 + delta).clamp(0, n as i64 - 1) as usize;
        if sel < top {
            top = sel;
        } else if sel >= top + self.visible {
            top = sel + 1 - self.visible;
        }
        st.ui.insert(self.sel, sel as i64);
        st.ui.insert(self.top, top as i64);
    }
    /// Wheel: scroll the rows, the selection stays where it is.
    pub fn scroll(self, st: &mut State, delta: i64) {
        let n = self.rows(st).len();
        let top = (self.window_of(st).1 as i64 + delta).clamp(0, self.max_top(n) as i64);
        st.ui.insert(self.top, top);
    }
    pub fn reset(self, st: &mut State) {
        st.ui.remove(self.sel);
        st.ui.remove(self.top);
    }
}

/// Everything views can read.
pub struct State {
    pub pos: BarPos,
    pub screen: Screen,
    /// Latest JSON of each bus topic (shapes in services/README.md).
    pub topics: HashMap<&'static str, Value>,
    pub open: HashSet<&'static str>,
    pub launcher_query: String,
    pub clipboard_query: String,
    pub ui: HashMap<&'static str, i64>,
    /// The top bar and its notch.
    pub notch: notch::Model,
}

impl State {
    /// The list at the side of Ajustes is not longer than the window on any monitor. (`screen` is only
    /// told on X: on Wayland it is 0, and all of Ajustes was laid out once more each time it opened,
    /// 6 to 13 ms of the turn that opens it.)
    fn pages_fit(&self) -> bool {
        /// What its pages take, one under the other, with the search over them.
        const TALL: f32 = 880.0;
        let outputs = self.topic("outputs")["outputs"].as_array().into_iter().flatten().filter(|o| o["enabled"] == true);
        let least = outputs.filter_map(|o| o["h"].as_u64()).chain([u64::from(self.screen.height)]).filter(|h| *h > 0).min();
        least.is_none_or(|h| h as f32 * 100.0 / ui::scale::text_size().max(100) as f32 >= TALL)
    }

    /// Topic value or `Value::Null` before the first publish.
    pub fn topic(&self, name: &str) -> &Value {
        static NULL: Value = Value::Null;
        self.topics.get(name).unwrap_or(&NULL)
    }
    pub fn ui(&self, key: &str) -> i64 {
        self.ui.get(key).copied().unwrap_or(0)
    }
}

pub struct ShellApp {
    st: State,
    /// The control the keyboard is on, in Ajustes and the popups.
    focus: focus::Model,
    bar_open: bool,
    /// A fullscreen window on the bar's monitor: the bar window is closed meanwhile.
    bar_hidden: bool,
    osd_visible: bool,
    lock_osd_visible: bool,
    /// The windows `notch_note`, `notch_osd`, `notch_live`, `notch_carry`,
    /// `notch_rec` and `notch_cam` are up.
    notch_shown: [bool; 6],
    /// Battery under 20 % and discharging (reduces animations).
    low_battery: bool,
    /// What the automatic theme wanted at its last check: it only switches
    /// when that changes, so a theme picked by hand holds until then.
    theme_auto_last: Option<crate::theme::Theme>,
    pending: Vec<Effect>,
    /// i3 shortcuts pressed while a popup holds the keyboard.
    shortcuts: crate::services::input::Shortcuts,
    /// Quick settings as of the last change, for its transitions.
    qs_shape: QsShape,
    /// The other popups, for theirs.
    popups: popup_motion::Popups,
    /// The bar, the tray popup and Ajustes, for theirs (`bar_motion`).
    shapes: bar_motion::Shapes,
    /// The osds and the toasts, for theirs.
    osd_motion: osd_motion::OsdMotion,
    /// The same for the tool windows (launcher, clipboard, capture bar...).
    tools_motion: tools_motion::ToolsMotion,
    /// The theme or the accent changed: the windows crossfade into it.
    palette_fade: bool,
    /// The first setup.
    welcome: welcome::Model,
}

impl Default for ShellApp {
    fn default() -> Self {
        Self::new()
    }
}

impl ShellApp {
    /// What the views read (examples that wrap the app).
    pub fn state(&self) -> &State {
        &self.st
    }

    pub fn new() -> Self {
        Self {
            st: State {
                pos: BarPos::Left,
                screen: Screen::default(),
                topics: HashMap::new(),
                open: HashSet::new(),
                launcher_query: String::new(),
                clipboard_query: String::new(),
                ui: HashMap::new(),
                notch: Default::default(),
            },
            focus: Default::default(),
            bar_open: false,
            bar_hidden: false,
            osd_visible: false,
            lock_osd_visible: false,
            notch_shown: [false; 6],
            low_battery: false,
            theme_auto_last: None,
            pending: Vec::new(),
            shortcuts: Default::default(),
            qs_shape: QsShape::default(),
            popups: Default::default(),
            shapes: Default::default(),
            osd_motion: Default::default(),
            tools_motion: Default::default(),
            palette_fade: false,
            welcome: Default::default(),
        }
    }

    /// Quick settings changed since the last call: the transition to play.
    fn qs_motion(&mut self) -> Option<Effect> {
        let new = QsShape::of(&self.st);
        if new == self.qs_shape {
            return None;
        }
        let old = std::mem::replace(&mut self.qs_shape, new);
        old.transition(&self.qs_shape, self.st.pos).map(|transition| Effect::Transition {
            window: "quicksettings".into(),
            transition,
        })
    }

    /// A new theme or accent: the whole desktop goes to it at once. Not on a
    /// new style: that rebuilds the bar as a new window.
    fn palette_fx(&mut self) -> Vec<Effect> {
        if !std::mem::take(&mut self.palette_fade) {
            return Vec::new();
        }
        crate::services::glass_wall::look();
        crate::services::behind::look();
        crate::ui::after(notch::kit::tell_gnome);
        crate::ui::after(|| cfg::with(crate::services::windows::apply));
        vec![Effect::Recolor]
    }

    /// `fx` plus the quick settings transition of this change.
    fn with_motion(&mut self, mut fx: Vec<Effect>) -> Vec<Effect> {
        fx.extend(self.welcome_fx());
        fx.extend(self.palette_fx());
        fx.extend(self.qs_motion());
        fx.extend(self.popups.effects(&self.st));
        fx.extend(self.bar_motion());
        fx.extend(self.osd_fx());
        fx.extend(self.tools_motion.effects(&self.st));
        fx.extend(notch::frame::effects(&mut self.st));
        fx.extend(self.example_fx());
        mic::sync(&self.st);
        fx
    }

    /// The example of a shortcut in Ajustes goes while it is in view.
    fn example_fx(&mut self) -> Vec<Effect> {
        use notch::keys::row::{self, Next};
        let now = settings_p3::example(&self.st);
        let msgs = match row::follow(&mut self.st, now) {
            Next::Nothing => return Vec::new(),
            Next::Wait => row::wait(),
            Next::Look => {
                let seen = focus::in_view(self, settings::WINDOW, settings::LIST, row::KEY);
                row::start(&mut self.st, seen)
            }
        };
        self.update_all(msgs)
    }

    /// Transitions of the bar, the tray popup and Ajustes for this change.
    fn bar_motion(&mut self) -> Vec<Effect> {
        let shown = self.bar_open && !(self.bar_hidden && cfg::with(Settings::autohide));
        let bar = shown.then(|| bar_window(self.st.pos));
        // The notch's pills move on their own (`ui::tween`).
        let mut fx = self.shapes.effects(&self.st, bar.filter(|w| !has_pills(w)));
        fx.extend(self.shapes.swap(notch::on(), bar.map(|w| (w, self.st.pos))));
        fx
    }

    /// The osds and the toasts changed since the last call: their
    /// transitions.
    fn osd_fx(&mut self) -> Vec<Effect> {
        let mut fx = self.osd_motion.step(&self.st, self.osd_visible, self.lock_osd_visible);
        let msgs = notch::cam::sync(&mut self.st);
        fx.extend(self.update_all(msgs));
        // With the notch they are one window, which goes when it is empty.
        let shown = [
            notch::on() && notch::note::shown(&self.st) && !notch::rec::on(&self.st),
            notch::osd_side::shown(&self.st),
            notch::live::shown(&self.st),
            notch::tray_drag::shown(&self.st),
            notch::rec::shown(&self.st),
            notch::cam::shown(&self.st),
        ];
        if std::mem::replace(&mut self.notch_shown, shown) != shown {
            fx.push(Effect::WindowsChanged);
        }
        fx
    }

    /// The daemon's app: loads the settings and re-applies what lives
    /// outside the bar (theme, accent, gestures, picom). The i3 include is
    /// written with the first `bar` command, once the position is known.
    pub fn with_settings(mut s: Settings) -> Self {
        let mut app = Self::new();
        app.welcome.due = cfg::live() && crate::services::welcome::first(crate::session::full(), cfg::path().exists(), &s);
        if app.welcome.due {
            crate::services::welcome::start(&mut s, crate::i18n::system_spanish(), crate::services::agenda::hours_of_12());
        }
        // On GNOME its theme wins: the bar follows and never pushes its own.
        if let Some(dark) = crate::services::appearance::gnome_dark() {
            let _ = s.set("bar.theme", Val::Str(if dark { "dark" } else { "light" }.into()));
        }
        let theme = s.theme();
        cfg::install(s.clone());
        settings_access::startup(&s);
        crate::theme::set_style(s.style());
        crate::theme::set_custom_accent(s.accent_rgb());
        pace(&s);
        if s.theme_auto() != "off" {
            app.pending.push(Effect::Timer { id: THEME_AUTO, ms: 1000 });
        }
        crate::theme::set_accent(&settings_other::effective_accent(&s, &app.st));
        if cfg::live() {
            crate::theme::write_firefox_palette();
        }
        crate::services::prefs::update(crate::services::prefs::Prefs::from_settings(&s));
        crate::services::gestures::configure(s.gestures(), s.gesture_sensitivity());
        if cfg::live() {
            crate::services::gestures::set_workspace_limit(s.workspace_count());
            crate::services::gestures::set_skip_empty(s.skip_empty());
        }
        // The desktop's own needs no telling (nobody chose one: the bar's).
        if crate::session::is_gnome() || crate::services::appearance::gnome_dark().is_some() {
            crate::theme::set(theme);
        } else if crate::theme::current() != theme {
            if let Err(e) = crate::theme::remember(theme) {
                eprintln!("nosbar: {e}");
            }
        }
        app.sync_notch_accent();
        app.palette_fade = false;
        notch::kit::tell_gnome();
        crate::services::windows::apply(&s);
        crate::services::rules::apply(&s);
        // Before the tiling: it says which workspace each window is of.
        crate::services::gnome_wm::split(s.b("workspaces.split"));
        crate::services::tiling::apply(s.b("windows.tiling"));
        if !s.avatar().is_empty() && !avatars::avatar_file().is_file() {
            avatars::apply(s.avatar());
        }
        let fx = s.effects(false);
        set_motion(fx);
        std::thread::spawn(move || cfg::apply_picom(fx));
        if cfg::live() {
            crate::services::screens::set_split(s.split_workspaces());
            main_monitor(&s);
        }
        settings_p2::startup(&s);
        settings_p3::apply(&s, &app.st);
        crate::bus::publish("settings", &s.to_json());
        app
    }

    /// The bar shows seconds: redraw it on the next second.
    fn clock_tick(&self) -> Option<Effect> {
        let pildora = crate::theme::pildora();
        let ticks = cfg::with(|s| {
            let seconds = |pildora| cfg::clock_has_seconds(&s.clock_effective(pildora));
            self.bar_open && if has_pills(bar_window(self.st.pos)) { s.notch_shows("clock") && seconds(false) } else { s.module("clock") && seconds(pildora) }
        });
        ticks.then(|| {
            let ms = 1000 - u64::from(chrono::Local::now().timestamp_subsec_millis()).min(999);
            Effect::Timer { id: CLOCK_TICK, ms: ms + 5 }
        })
    }

    /// The theme the automatic theme wants now (None = off).
    fn auto_theme(&self) -> Option<crate::theme::Theme> {
        use chrono::{Datelike, Timelike};
        let now = chrono::Local::now();
        let minute = i64::from(now.hour() * 60 + now.minute());
        // Sunrise and sunset where the weather is (the built-in city before it loads).
        let w = self.st.topic("weather");
        let (lat, lon) = match (w["lat"].as_f64(), w["lon"].as_f64()) {
            (Some(lat), Some(lon)) => (lat, lon),
            _ => {
                let p = crate::services::weather::Place::builtin();
                (p.lat, p.lon)
            }
        };
        let sun = cfg::sun_times(lat, lon, now.ordinal(), i64::from(now.offset().local_minus_utc() / 60));
        cfg::with(|s| s.auto_theme_at(minute, sun))
    }

    /// Switch the theme when the automatic one changed its mind; re-arm.
    fn check_auto_theme(&mut self) -> Vec<Effect> {
        let want = self.auto_theme();
        let changed = want != self.theme_auto_last;
        self.theme_auto_last = want;
        let mut fx = match want {
            Some(t) if changed && crate::theme::current() != t => self.theme_command(&[t.as_str()]).unwrap_or_else(|e| {
                eprintln!("nosbar: {e}");
                Vec::new()
            }),
            _ => Vec::new(),
        };
        if want.is_some() {
            // Next check on the next minute.
            let secs = 60 - u64::from(chrono::Timelike::second(&chrono::Local::now())).min(59);
            fx.push(Effect::Timer { id: THEME_AUTO, ms: secs * 1000 + 50 });
        }
        fx
    }

    /// The palette of the notch and its accent follow the settings: the
    /// palette's own accent, GNOME's, the wallpaper's or another. True when
    /// one changed.
    fn sync_notch_accent(&mut self) -> bool {
        let (palette, accent) = cfg::with(|s| (s.palette(), notch::wallpapers::accent_with(s.palette(), |k| s.s(k), &self.st)));
        let palette = crate::theme::set_palette(palette);
        let changed = crate::theme::set_notch_accent(accent) || palette;
        cfg::with(pace);
        if palette {
            // As in `remember_theme`.
            crate::services::glass_wall::look();
        }
        if palette && cfg::live() {
            crate::ui::after(crate::theme::write_firefox_palette);
        }
        self.palette_fade |= changed;
        changed
    }

    /// `notch.accent_apps`: GNOME's apps take the nearest of their accents.
    fn push_accent(&self) {
        if let Some(name) = cfg::with(|s| notch::wallpapers::apps_accent(s, &self.st)) {
            crate::services::appearance::set_accent(name);
        }
    }

    /// Change the settings, save them and apply what changed.
    fn update_settings(
        &mut self,
        f: impl FnOnce(&mut Settings) -> Result<(), String>,
    ) -> Result<Vec<Effect>, String> {
        let old = cfg::current();
        let mut new = cfg::edited(&old).unwrap_or_else(|| old.clone());
        f(&mut new)?;
        let changed = old.changed(&new);
        if changed.is_empty() {
            return Ok(Vec::new());
        }
        Ok(self.adopt(new, true))
    }

    /// `new` is what counts from here on, and in the file too if it is `kept`:
    /// the first setup shows what it only may be (`welcome`).
    fn adopt(&mut self, new: Settings, kept: bool) -> Vec<Effect> {
        let changed = cfg::with(|now| now.changed(&new));
        cfg::install(new.clone());
        settings::heard(None);
        if let Some(e) = kept.then(|| cfg::save(&new)).and_then(Result::err) {
            eprintln!("nosbar: settings: {e}");
        }
        crate::bus::publish("settings", &new.to_json());
        crate::services::prefs::update(crate::services::prefs::Prefs::from_settings(&new));
        let palette = ["bar.theme", "bar.accent", "wallpaper.accent", "bar.accent_color"];
        self.palette_fade |= changed.iter().any(|k| palette.contains(k)) && !changed.contains(&"bar.style");
        self.apply_settings(&changed, &new)
    }

    /// Live apply. Every key that touches something outside the views
    /// (which are rebuilt after any update) is handled here.
    fn apply_settings(&mut self, changed: &[&'static str], s: &Settings) -> Vec<Effect> {
        let mut fx = Vec::new();
        let mut picom = false;
        let mut phase2 = false;
        let mut phase3 = false;
        for key in changed {
            match *key {
                // The top bar comes or goes: the other one moves over.
                "notch.enabled" if self.bar_open => {
                    fx.extend(self.open_bar(BarPos::parse(s.bar_position()).unwrap_or(BarPos::Left)));
                }
                "bar.position" => {
                    let pos = BarPos::parse(s.bar_position()).unwrap_or(BarPos::Left);
                    remember_position(pos);
                    if self.bar_open && self.st.pos != pos.shown() {
                        fx.extend(self.open_bar(pos));
                    }
                }
                "bar.size" if self.bar_open => fx.extend(self.open_bar(self.st.pos)),
                "bar.theme" => {
                    remember_theme(s.theme());
                    fx.push(Effect::Repaint);
                }
                "bar.style" => {
                    remember_style(s.style());
                    set_accent(&settings_other::effective_accent(s, &self.st));
                    fx.push(Effect::Repaint);
                    // The bar's sizes and sides change with the style.
                    if self.bar_open {
                        let pos = BarPos::parse(s.bar_position()).unwrap_or(BarPos::Left);
                        fx.extend(self.open_bar(pos));
                    }
                    // Its clock too (12 h by default in pildora).
                    fx.extend(self.clock_tick());
                }
                "bar.accent" | "wallpaper.accent" => {
                    set_accent(&settings_other::effective_accent(s, &self.st));
                    fx.push(Effect::Repaint);
                }
                "bar.accent_color" => {
                    crate::theme::set_custom_accent(s.accent_rgb());
                    set_accent(&settings_other::effective_accent(s, &self.st));
                    fx.push(Effect::Repaint);
                }
                "notch.accent" | "notch.accent_apps" | "notch.palette" | "notch.palette_accent" => {
                    self.push_accent();
                    if self.sync_notch_accent() {
                        fx.push(Effect::Repaint);
                    }
                    if *key == "notch.palette" {
                        fx.extend(self.theme_left());
                    }
                }
                "bar.clock_format" | "bar.clock_hours" | "bar.clock_seconds" | "bar.clock" | "notch.hidden" | "notch.enabled" => {
                    fx.extend(self.clock_tick());
                    if *key == "notch.enabled" {
                        self.sync_notch_accent();
                        fx.push(Effect::WindowsChanged);
                    }
                }
                "bar.theme_auto" | "bar.theme_light" | "bar.theme_dark" => {
                    // Apply what it wants now, then follow it.
                    self.theme_auto_last = None;
                    if s.theme_auto() == "off" {
                        fx.push(Effect::CancelTimer(THEME_AUTO));
                    } else {
                        fx.push(Effect::Timer { id: THEME_AUTO, ms: 0 });
                    }
                }
                // The pildora dock is the capsule plus this gap.
                "bar.gap" if self.bar_open && crate::theme::pildora() => fx.extend(self.open_bar(self.st.pos)),
                "bar.opacity" => fx.push(Effect::Repaint),
                "notifications.position" | "notifications.osd_position" => {
                    phase3 = true;
                    fx.push(Effect::WindowsChanged);
                }
                "animations.speed" | "animations.icons" => pace(s),
                k if k.starts_with("accessibility.") => fx.extend(self.follow_access(s)),
                "bar.avatar" => avatars::apply(s.avatar()),
                "bar.autohide" => fx.push(Effect::WindowsChanged),
                // What opens there hangs from it, or not.
                "bar.outputs" => fx.extend([Effect::WindowsChanged, Effect::Repaint]),
                "display.main" if cfg::live() => {
                    main_monitor(s);
                    fx.extend([Effect::WindowsChanged, Effect::Repaint]);
                }
                "workspaces.gestures" | "workspaces.gesture_sensitivity" => {
                    crate::services::gestures::configure(s.gestures(), s.gesture_sensitivity());
                }
                // Tests share the process-wide limit: only the daemon sets it.
                "workspaces.count" if cfg::live() => {
                    crate::services::gestures::set_workspace_limit(s.workspace_count());
                }
                "workspaces.skip_empty" if cfg::live() => {
                    crate::services::gestures::set_skip_empty(s.skip_empty());
                }
                "workspaces.primary_only" => {
                    if cfg::live() {
                        crate::services::screens::set_split(s.split_workspaces());
                    }
                    self.sync_i3(s.primary_only());
                }
                "workspaces.split" if cfg::live() && crate::session::is_hyprland() => crate::services::screens::set_split(s.split_workspaces()),
                "workspaces.split" if cfg::live() => crate::services::gnome_wm::split(s.b("workspaces.split")),
                "windows.tiling" => {
                    // It changes which titles there are.
                    crate::services::windows::apply(s);
                    if cfg::live() {
                        crate::services::tiling::apply(s.b("windows.tiling"));
                    }
                }
                // The names of the dock's button.
                "general.language" => {
                    notch::kit::tell_gnome();
                    // The words are others, and so is the room they take.
                    fx.extend([Effect::WindowsChanged, Effect::Repaint]);
                }
                // The extension moves it (`notch::dock::sync`).
                "dock.position" => fx.push(Effect::WindowsChanged),
                k if k.starts_with("dock.") => {
                    settings_dock::apply(k, s);
                    if crate::services::dock::own() {
                        if k == "dock.enabled" {
                            dock::forget(&mut self.st);
                        }
                        fx.push(Effect::WindowsChanged);
                    }
                }
                crate::services::rules::KEY => crate::services::rules::apply(s),
                k if k.starts_with("windows.") => crate::services::windows::apply(s),
                k if k.starts_with("animations.") => picom = true,
                k if k.starts_with("notifications.") || k.starts_with("keyboard.") || k.starts_with("power.") => phase3 = true,
                k if k.starts_with("display.") || k.starts_with("sound.") => phase2 = true,
                _ => {}
            }
        }
        if phase3 {
            settings_p3::apply(s, &self.st);
        }
        if phase2 {
            settings_p2::apply(s);
        }
        if picom {
            let e = s.effects(self.low_battery);
            set_motion(e);
            std::thread::spawn(move || cfg::apply_picom(e));
            apply_hypr_effects(s);
        }
        fx
    }

    /// The size of the text and the contrast, as they are now: every window is
    /// laid out again, and the desktop gets the colors.
    fn follow_access(&mut self, s: &Settings) -> Vec<Effect> {
        if !settings_access::apply(s) {
            return Vec::new();
        }
        notch::kit::tell_gnome();
        crate::services::windows::apply(s);
        vec![Effect::Repaint, Effect::WindowsChanged]
    }

    /// The bar's gaps in i3: the generated include (global gap, none on the
    /// workspaces of the monitor without the bar), reloaded when it changed.
    /// Without the include (no i3-local), the old global `gaps ... all set`.
    fn sync_i3(&self, primary_only: bool) {
        // Unit tests never touch the session's i3.
        if !cfg::live() || crate::session::wm() != crate::session::Wm::I3 {
            return;
        }
        let pos = self.st.pos.as_str();
        let reserved = self.gap_reserved();
        let off = crate::services::screens::off_bar(primary_only, crate::services::screens::layout());
        std::thread::spawn(move || {
            let gap = crate::ui::scale::i3_gap(reserved);
            if !cfg::i3_include_usable() {
                if let Err(e) = i3::set_bar_gaps(pos, reserved) {
                    eprintln!("nosbar: gaps: {e}");
                }
                return;
            }
            match cfg::write_i3_include(pos, gap, primary_only, &off) {
                Ok(true) => {
                    if let Err(e) = i3::run_command("reload") {
                        eprintln!("nosbar: i3 reload: {e}");
                    }
                }
                Ok(false) => {}
                Err(e) => {
                    eprintln!("nosbar: settings: {e}");
                    let _ = i3::set_bar_gaps(pos, reserved);
                }
            }
        });
    }

    fn gap_reserved(&self) -> f32 {
        match self.st.pos {
            BarPos::Left | BarPos::Right => left_reserved(),
            BarPos::Top if notch::on() => notch::ZONE,
            BarPos::Top | BarPos::Bottom => top_reserved(),
        }
    }

    fn settings_command(&mut self, args: &[&str]) -> Result<Vec<Effect>, String> {
        const USAGE: &str =
            "usage: settings [toggle|open [SECTION]|close|search WORDS] | settings set KEY VALUE | settings reset SECTION|all";
        match args {
            [] | ["toggle"] => {
                let open = !self.st.open.contains(settings::WINDOW);
                Ok(self.set_open(settings::WINDOW, open))
            }
            ["open"] => Ok(self.set_open(settings::WINDOW, true)),
            // A page by its id ("bar", "display"...): scripts and review captures.
            ["open", section] => {
                // One of a page, that has a name of its own.
                let section = if *section == "accessibility" { &"general" } else { section };
                let i = settings::SECTIONS
                    .iter()
                    .position(|s| s.id == *section)
                    .ok_or_else(|| format!("settings: unknown section {section}"))?;
                let mut fx = self.set_open(settings::WINDOW, true);
                self.st.ui.insert(settings::SECTION_KEY, i as i64);
                settings::set_query(String::new());
                fx.extend(self.page_in_view());
                Ok(fx)
            }
            ["close"] => Ok(self.set_open(settings::WINDOW, false)),
            // Open on the results of a search (scripts and review captures).
            ["search", words @ ..] => {
                let fx = self.set_open(settings::WINDOW, true);
                settings::set_query(words.join(" "));
                Ok(fx)
            }
            ["set", key, value] => {
                let d = cfg::def(key).ok_or_else(|| format!("settings: unknown key {key}"))?;
                let v = d
                    .parse_cli(value)
                    .ok_or_else(|| format!("settings: invalid value for {key}: {value}"))?;
                self.set_setting(d.key, v)
            }
            ["reset", section] => self.update_settings(|s| settings::reset(section, s)),
            _ => Err(USAGE.into()),
        }
    }

    /// One key from the UI or the CLI. Position and theme go through their
    /// own commands so the bar and the theme hook behave as before.
    fn setting_effects(&mut self, key: &'static str, v: Val) -> Vec<Effect> {
        self.set_setting(key, v).unwrap_or_else(|e| {
            eprintln!("nosbar: {e}");
            Vec::new()
        })
    }

    fn set_setting(&mut self, key: &'static str, v: Val) -> Result<Vec<Effect>, String> {
        match (key, v.as_str()) {
            ("bar.position", Some(p)) => self.bar_command(&[p]),
            ("bar.theme", Some(t)) => self.theme_command(&[t]),
            _ => self.update_settings(|s| s.set(key, v)),
        }
    }

    fn open_bar(&mut self, pos: BarPos) -> Vec<Effect> {
        // Popups hang off the bar; Settings and the first setup follow it (they
        // change the bar).
        let stays = [welcome::WINDOW, settings::WINDOW].into_iter().find(|w| self.st.open.contains(w));
        let mut fx = self.close_all(stays.unwrap_or(""));
        self.st.pos = pos.shown();
        self.bar_open = true;
        let msgs = notch::bar_changed(&mut self.st);
        fx.extend(self.update_all(msgs));
        self.osd_visible = false;
        self.lock_osd_visible = false;
        self.sync_i3(cfg::with(Settings::primary_only));
        fx.extend([
            Effect::WindowsChanged,
            Effect::CancelTimer("osd"),
            Effect::CancelTimer("lock_osd"),
        ]);
        fx.extend(self.clock_tick());
        fx
    }

    fn theme_command(&mut self, args: &[&str]) -> Result<Vec<Effect>, String> {
        if let Some(fx) = self.themes_told(args) {
            return Ok(fx);
        }
        let theme = match args {
            ["toggle"] => crate::theme::current().toggled(),
            [value] => {
                crate::theme::Theme::parse(value).ok_or("usage: theme <dark|light|toggle>")?
            }
            _ => return Err("usage: theme <dark|light|toggle>".into()),
        };
        let fx = self.update_settings(|s| s.set("bar.theme", Val::Str(theme.as_str().into())))?;
        if fx.is_empty() && crate::theme::current() != theme {
            // Settings already said so but the palette differs: apply it.
            remember_theme(theme);
            self.palette_fade = true;
            return Ok(vec![Effect::Repaint]);
        }
        Ok(fx)
    }

    /// Remember an explicit position (settings + the old cache) and open the bar there.
    fn bar_at(&mut self, pos: BarPos) -> Result<Vec<Effect>, String> {
        let mut fx =
            self.update_settings(|s| s.set("bar.position", Val::Str(pos.as_str().into())))?;
        remember_position(pos);
        // apply_settings already moved an open bar; otherwise open it (or,
        // with no change, re-apply its gaps as before).
        if !(self.bar_open && self.st.pos == pos && !fx.is_empty()) {
            fx.extend(self.open_bar(pos));
        }
        Ok(fx)
    }

    fn bar_command(&mut self, args: &[&str]) -> Result<Vec<Effect>, String> {
        match args {
            [p @ ("left" | "top" | "right" | "bottom")] => self.bar_at(BarPos::parse(p).unwrap_or(BarPos::Left)),
            ["default", p] => {
                // Settings first (a position chosen there or migrated from
                // the old cache), then the cache, then i3's $bar_position.
                let chosen = cfg::with(|s| {
                    s.is_user_set("bar.position").then(|| s.bar_position().to_owned())
                });
                let pos = chosen
                    .or_else(|| if notch::on() { Some("top".into()) } else { i3::saved_bar_position() })
                    .and_then(|s| BarPos::parse(&s))
                    .or_else(|| BarPos::parse(p))
                    .ok_or("bar: position must be 'left', 'top', 'right' or 'bottom'")?;
                Ok(self.open_bar(pos))
            }
            ["toggle"] => {
                self.bar_at(self.st.pos.other())
            }
            _ => Err("usage: bar left|top|right|bottom | bar default left|top | bar toggle".into()),
        }
    }

    fn popup_name(name: &str) -> Result<&'static str, String> {
        POPUPS
            .iter()
            .copied()
            .find(|p| *p == name)
            .ok_or_else(|| format!("unknown window {name}"))
    }

    /// Refresh the data a popup shows right before it opens (bar-daemon did
    /// this in `toggle`).
    fn before_open(&mut self, name: &'static str) {
        match name {
            "rog" => {
                std::thread::spawn(crate::services::rog::refresh);
            }
            "app_launcher" => {
                self.st.launcher_query.clear();
                std::thread::spawn(|| apps::query(""));
            }
            "clipboard" => {
                self.st.clipboard_query.clear();
                std::thread::spawn(clipboard::reset_query);
            }
            "wallpapers" => {
                std::thread::spawn(wallpaper::refresh);
            }
            "display" => {
                std::thread::spawn(display::refresh);
            }
            settings::WINDOW => {
                settings::reset_ui();
                settings_other::set_shot_name_draft(None);
                std::thread::spawn(wallpaper::refresh);
                settings_p2::reset_ui();
                settings_p3::set_shortcut_query(String::new());
                notch::keys::row::reset(&mut self.st);
                avatars::refresh();
            }
            welcome::WINDOW => self.welcome_opened(),
            _ => {}
        }
        self.st.ui.retain(|k, _| !k.starts_with(name));
        ui::tween::forget(name);
    }

    /// The clipboard preview follows the pointer's row; once the arrows move
    /// the selection, it follows the selection until the pointer moves again.
    fn keyboard_took_focus(&mut self, list: NavList) {
        if list == CLIPBOARD_LIST {
            self.st.ui.insert(tools::CLIPBOARD_HOVER, -1);
        }
    }

    fn set_open(&mut self, name: &'static str, open: bool) -> Vec<Effect> {
        // Whoever opens it: with the notch there is no other menu.
        if let Some(place) = notch::instead(name).filter(|_| open && notch::on()) {
            let msgs = place.open(&mut self.st);
            return self.update_all(msgs);
        }
        if open == self.st.open.contains(name) {
            return Vec::new();
        }
        self.focus.clear();
        // It would take the keyboard under the lock screen.
        if open && self.st.topic("locked") == true {
            return Vec::new();
        }
        if open && name == tray::POPUP && tray::items(&self.st).is_empty() {
            // Nothing to show: an empty tray would be a dot by the bar.
            return Vec::new();
        }
        // The notch's page or popup that goes away with this change.
        let leaving = [notch::NOTCH, notch::POP]
            .into_iter()
            .find(|w| self.st.open.contains(w) && if open { name != snip::WINDOW } else { name == *w });
        let mut fx = match leaving {
            Some(w) => {
                let msgs = notch::window_closed(&mut self.st, w);
                self.update_all(msgs)
            }
            None => Vec::new(),
        };
        if open {
            // One popup at a time, like Aylur's setup. The capture bar is no
            // popup: an open one stays (under the frozen screen it is in).
            if name != snip::WINDOW {
                self.st.open.clear();
            }
            self.before_open(name);
            self.st.open.insert(name);
        } else {
            self.st.open.remove(name);
        }
        if !self.st.open.contains(settings::WINDOW) {
            self.keep();
            settings_p2::sleep();
        }
        fx.push(Effect::WindowsChanged);
        if open && name == settings::WINDOW {
            fx.extend(self.page_in_view());
        }
        fx
    }

    /// The page that Ajustes opens on is seen in the list at its side, where that is longer than the
    /// window: with a bigger text, or on a small screen. It takes laying out all of it, so nowhere else.
    fn page_in_view(&mut self) -> Vec<Effect> {
        if self.st.pages_fit() {
            return Vec::new();
        }
        focus::into_view(self, settings::WINDOW, &settings::nav_key(&self.st))
    }

    /// Close what is open, but for one window: one by one, a page of the notch
    /// lets go of what it follows.
    fn close_all(&mut self, but: &str) -> Vec<Effect> {
        self.st.open.clone().into_iter().filter(|w| *w != but).flat_map(|w| self.set_open(w, false)).collect()
    }

    fn run(args: Vec<String>) {
        // The tests press buttons, and this machine's radios are real.
        if cfg!(test) {
            return;
        }
        std::thread::spawn(move || {
            if let Err(e) = crate::ipc::dispatch(&args) {
                eprintln!("nosbar: {}: {e}", args.join(" "));
            }
        });
    }

    /// Backend command for Enter in a dialog: the selected row, or the first
    /// one while the topic has not arrived yet.
    fn submit_command(&self, field: &str) -> Option<Vec<String>> {
        let words = |w: &[&str]| Some(w.iter().map(|s| (*s).to_string()).collect());
        match field {
            "launcher" => match LAUNCHER_LIST
                .selected(&self.st)
                .and_then(|a| a["desktop"].as_str())
            {
                Some(desktop) => words(&["apps", "launch", desktop]),
                None => words(&["apps", "launch-first"]),
            },
            "clipboard" => match CLIPBOARD_LIST
                .selected(&self.st)
                .and_then(|i| i["id"].as_i64())
            {
                Some(id) => words(&["clipboard", "copy", &id.to_string()]),
                None => words(&["clipboard", "copy-first"]),
            },
            _ => None,
        }
    }

    fn submit(&mut self, field: &str) -> Vec<Effect> {
        if field == settings_p2::PASSWORD {
            settings_p2::submit_password(&self.st);
            return Vec::new();
        }
        if field == settings_p2::BT_CODE {
            settings_p2::submit_bt_code(&self.st);
            return Vec::new();
        }
        if field == settings_rules::FIND {
            let first = settings_rules::pick_first(&self.st);
            return self.update_all(first.into_iter().collect());
        }
        let window = match field {
            "launcher" => "app_launcher",
            "clipboard" => "clipboard",
            _ => return Vec::new(),
        };
        if let Some(args) = self.submit_command(field) {
            Self::run(args);
        }
        self.set_open(window, false)
    }

    /// Backend command for Enter in the wallpaper picker.
    fn wallpaper_command(&self) -> Option<Vec<String>> {
        let i = wallpaper_selected(&self.st)?["index"].as_i64()?;
        Some(vec!["wallpaper".into(), "set".into(), i.to_string()])
    }

    /// The picker stays open after Enter, like after a click.
    fn wallpaper_key(&mut self, key: KeyPress) -> Vec<Effect> {
        let (d_row, d_col) = match key {
            KeyPress::Escape => return self.on_outside_click(WALLPAPER_GRID.window),
            KeyPress::Enter => {
                if let Some(args) = self.wallpaper_command() {
                    Self::run(args);
                }
                return Vec::new();
            }
            KeyPress::Up => (-1, 0),
            KeyPress::Down => (1, 0),
            KeyPress::Left | KeyPress::BackTab => (0, -1),
            KeyPress::Right | KeyPress::Tab => (0, 1),
            _ => return Vec::new(),
        };
        wallpaper_move(&mut self.st, d_row, d_col);
        Vec::new()
    }

    fn has_notification_popups(&self) -> bool {
        !notch::on() && self.st.topic("notifications")["popups"]
            .as_array()
            .is_some_and(|p| !p.is_empty())
    }

    fn open_window_names(&self) -> Vec<String> {
        self.windows().into_iter().map(|w| w.name).collect()
    }
}

/// The old daemon's cache file, still read by `bar default` and scripts: of
/// the sessions without the notch, whose bar is another.
fn remember_position(pos: BarPos) {
    if cfg::live() && !notch::on() {
        if let Err(e) = i3::remember_bar_position(pos.as_str()) {
            eprintln!("nosbar: {e}");
        }
    }
}

/// How long things take: what the settings say, times what the theme does. And
/// when the icons move.
fn pace(s: &Settings) {
    ui::icon_motion::set_when(s.icons_move());
    ui::transition::set_duration_factor(s.anim_duration() * crate::theme::wears().2.duration);
}

/// Accent for the bar, and for Firefox when this is the real session.
fn set_accent(accent: &str) {
    crate::theme::set_accent(accent);
    if cfg::live() {
        crate::theme::write_firefox_palette();
    }
}

/// Palette + cache + on-theme hook (GTK, kitty, gsettings color-scheme). The
/// notch's side bar only changes the palette: the rest is of the others.
fn remember_style(style: crate::theme::ColorStyle) {
    if !cfg::live() || notch::on() {
        crate::theme::set_style(style);
    } else if let Err(e) = crate::theme::remember_style(style) {
        eprintln!("nosbar: {e}");
    }
}

fn remember_theme(theme: crate::theme::Theme) {
    if !cfg::live() {
        crate::theme::set(theme);
    } else if let Err(e) = crate::theme::remember(theme) {
        eprintln!("nosbar: {e}");
    }
    // What is behind the glass takes the longest: meanwhile the rest of the change goes on.
    crate::services::glass_wall::look();
    crate::services::screenshot::snip::redraw();
}

/// `$HOME/.config/eww/assets` (install.sh links eww/ there);
/// `NOSBAR_ASSETS` overrides it (examples use the repo copy).
pub fn assets_dir() -> &'static PathBuf {
    static DIR: OnceLock<PathBuf> = OnceLock::new();
    DIR.get_or_init(|| match std::env::var_os("NOSBAR_ASSETS") {
        Some(d) => PathBuf::from(d),
        None => {
            let home = std::env::var_os("HOME")
                .map(PathBuf::from)
                .unwrap_or_default();
            home.join(".config/eww/assets")
        }
    })
}

/// `e` has a tooltip with figures that move: they do while it shows.
fn live_tip(e: Element<Msg>, who: u8) -> Element<Msg> {
    e.on_hover(move |on| {
        crate::services::sys::watch(who, on);
        Msg::Many(Vec::new())
    })
}

/// How many notifications there are (the bell's tooltip).
fn notes_tip(count: i64) -> String {
    match count {
        0 => cfg::tr("Sin notificaciones", "No notifications").into(),
        1 => cfg::tr("1 notificación", "1 notification").into(),
        n => format!("{n} {}", cfg::tr("notificaciones", "notifications")),
    }
}

fn overlay(
    name: &str,
    close_on_outside: bool,
    click_through: bool,
    rect: Option<Rect>,
) -> WindowSpec {
    WindowSpec {
        name: name.into(),
        kind: WindowKind::Overlay {
            rect,
            close_on_outside,
            click_through,
        },
    }
}

/// Timers: the clock with seconds and the automatic theme.
const CLOCK_TICK: &str = "clock_tick";
const THEME_AUTO: &str = "theme_auto";

/// Ajustes → Animaciones y efectos in Hyprland (there is no picom): blur,
/// shadows and the compositor's animations are its windows' too, and go with
/// the rest of their look (`services/hypr/aspecto.rs`).
fn apply_hypr_effects(s: &Settings) {
    if crate::session::is_hyprland() && cfg::live() {
        crate::services::windows::apply(s);
    }
}

/// Ajustes → Accesibilidad for a process of its own: the size of its text and
/// its colors, as the bar has them.
pub(crate) fn reads(s: &Settings) {
    if cfg::live() {
        crate::services::access::glance();
    }
    settings_access::apply(s);
}

/// Ajustes → Animaciones (the low battery saver, game mode) for the engine's
/// transitions: off is instant, reduced only crossfades.
pub(crate) fn set_motion(e: cfg::Effects) {
    use ui::transition::{set_motion, Motion};
    set_motion(if !e.animations || crate::services::game::on() {
        Motion::Off
    } else if e.reduced {
        Motion::Reduced
    } else {
        Motion::Full
    });
}

/// The App entry points behind `with_motion` (quick settings transitions).
impl ShellApp {
    fn update_all(&mut self, msgs: Vec<Msg>) -> Vec<Effect> {
        msgs.into_iter().flat_map(|m| self.update_msg(m)).collect()
    }

    fn update_msg(&mut self, msg: Msg) -> Vec<Effect> {
        settings::heard(Some(&msg));
        match msg {
            Msg::Welcome(a) => self.welcome(a),
            Msg::Tray(key, action) => {
                if let Some(msgs) = notch::tray_own::click(&mut self.st, &key, &action) {
                    return self.update_all(msgs);
                }
                // An icon whose click is its menu.
                if matches!(action, crate::services::tray::Action::Activate) {
                    self.st.notch.pop_tray.expect(&key);
                }
                crate::services::tray::action(key, action, notch::on());
                Vec::new()
            }
            Msg::Run(args) => {
                if crate::services::recorder::take::control(&args) {
                    crate::services::recorder::take::own_click();
                }
                Self::run(args);
                Vec::new()
            }
            Msg::Latest(args) => {
                latest::run(args);
                Vec::new()
            }
            Msg::Spawn(cmd) => vec![Effect::Spawn(cmd)],
            Msg::Toggle(name) => {
                // The launcher, the clipboard, the wallpapers and the power
                // menu are pages of the notch when it is there.
                if let Some(Ok(msgs)) = notch::command(&mut self.st, &["toggle", name]) {
                    return self.update_all(msgs);
                }
                let open = !self.st.open.contains(name);
                self.set_open(name, open)
            }
            Msg::Close("osd") => {
                self.osd_visible = false;
                vec![Effect::CancelTimer("osd"), Effect::WindowsChanged]
            }
            Msg::Close(name) => self.set_open(name, false),
            Msg::ThemeToggle => match self.theme_command(&["toggle"]) {
                Ok(fx) => fx,
                Err(e) => {
                    eprintln!("nosbar: {e}");
                    Vec::new()
                }
            },
            Msg::BarToggle => self.bar_command(&["toggle"]).unwrap_or_default(),
            Msg::Input(field, text) if field.starts_with("notch/") => {
                let msgs = notch::typed(&mut self.st, field, text);
                self.update_all(msgs)
            }
            Msg::Submit(field) if field.starts_with("notch/") => {
                let msgs = notch::submit(&mut self.st, field);
                self.update_all(msgs)
            }
            Msg::Input(field, text) => {
                match field {
                    "launcher" => {
                        self.st.launcher_query = text.clone();
                        LAUNCHER_LIST.reset(&mut self.st);
                        std::thread::spawn(move || apps::query(&text));
                    }
                    "clipboard" => {
                        self.st.clipboard_query = text.clone();
                        CLIPBOARD_LIST.reset(&mut self.st);
                        Self::run(vec!["clipboard".into(), "query".into(), text]);
                    }
                    settings::SEARCH => settings::set_query(text),
                    settings_p3::SHORTCUTS_SEARCH => settings_p3::set_shortcut_query(text),
                    settings_rules::FIND => settings_rules::set_query(text),
                    settings_p2::PASSWORD => settings_p2::set_password(text),
                    settings_p2::BT_CODE => settings_p2::set_bt_code(text),
                    settings_other::SHOT_NAME_INPUT => {
                        if let Some(v) = settings_other::shot_name_input(text) {
                            return self.setting_effects("other.screenshot_name", v);
                        }
                    }
                    settings::CLOCK_INPUT => {
                        // Saved as soon as it is a valid format; meanwhile the
                        // field keeps the draft and shows the error.
                        if cfg::clock_format_valid(&text) {
                            settings::set_clock_draft(None);
                            return self.setting_effects("bar.clock_format", Val::Str(text));
                        }
                        settings::set_clock_draft(Some(text));
                    }
                    settings::ACCENT_INPUT => {
                        // Saved once it is a color (and picked as the accent).
                        if cfg::parse_hex(&text).is_some() {
                            settings::set_accent_draft(None);
                            let mut fx = self.setting_effects("bar.accent_color", Val::Str(text));
                            fx.extend(self.setting_effects("bar.accent", Val::Str("custom".into())));
                            return fx;
                        }
                        settings::set_accent_draft(Some(text));
                    }
                    // Text settings (Ctl::Text): the field name is the key.
                    key if cfg::def(key).is_some() => {
                        return self.setting_effects(key, Val::Str(text));
                    }
                    _ => {}
                }
                Vec::new()
            }
            Msg::Submit(field) => self.submit(field),
            Msg::SetUi(key, v) => {
                self.st.ui.insert(key, v);
                Vec::new()
            }
            Msg::ScrollUi(offset, list, id, step, max) => {
                let max = max.max(0);
                let base = if self.st.ui(list) == id { self.st.ui(offset).clamp(0, max) } else { 0 };
                self.st.ui.insert(list, id);
                self.st.ui.insert(offset, (base + step).clamp(0, max));
                Vec::new()
            }
            Msg::ScrollList(window, delta) => {
                if window == WALLPAPER_GRID.window {
                    wallpaper_seed(&mut self.st);
                }
                if let Some(list) = NavList::of(window) {
                    list.scroll(&mut self.st, delta);
                }
                Vec::new()
            }
            Msg::Many(msgs) => msgs.into_iter().flat_map(|m| self.update(m)).collect(),
            Msg::Drag(settings_p2::CANVAS, d) => settings_p2::drag(&self.st, d)
                .into_iter()
                .flat_map(|m| self.update(m))
                .collect(),
            Msg::Drag(source, d) => settings_notch::Board::of(source)
                .map(|b| settings_notch::drag(b, d))
                .unwrap_or_default()
                .into_iter()
                .flat_map(|m| self.update(m))
                .collect(),
            Msg::NoiseModel(id, what) => {
                crate::services::recorder::noise::act(id, what);
                Vec::new()
            }
            Msg::CaptionModel(id, what) => {
                crate::services::recorder::voice::shop::act(id, what);
                Vec::new()
            }
            Msg::Snip(act) => snip::update(&mut self.st, act)
                .into_iter()
                .flat_map(|m| self.update(m))
                .collect(),
            Msg::PersonModel(what) => {
                crate::services::recorder::matte::act(what);
                Vec::new()
            }
            Msg::Notch(act) => notch::update(&mut self.st, act)
                .into_iter()
                .flat_map(|m| self.update(m))
                .collect(),
            Msg::Dock(act) => {
                let msgs = dock::update(&mut self.st, act);
                self.dock_effects(msgs)
            }
            Msg::Switcher(act) => notch::switcher::update(&mut self.st, act).into_iter().flat_map(|m| self.update(m)).collect(),
            Msg::Show(name) => {
                // The notch may only change its page.
                self.focus.clear();
                self.set_open(name, true)
            }
            Msg::Arm(id, ms) => vec![Effect::Timer { id, ms }],
            Msg::Disarm(id) => vec![Effect::CancelTimer(id)],
            Msg::Motion(window, transition) => vec![Effect::Transition { window: window.into(), transition }],
            Msg::Focus(field, all) => self.update_msg(Msg::FocusIn(notch::NOTCH, field, all)),
            Msg::FocusIn(window, field, all) => vec![Effect::Focus { window: window.into(), field: field.into(), all }],
            Msg::IntoView(window, id) => focus::into_view(self, window, &id),
            Msg::Hold(window, id, msg) => focus::hold(self, window, &id, *msg),
            Msg::Setting(key, v) => self.setting_effects(key, v),
            Msg::Rules(act) => {
                let msgs = settings_rules::act(act);
                self.update_all(msgs)
            }
            Msg::Themes(act) => self.themes(act),
            Msg::Settings(list) => {
                let all = self.update_settings(|s| list.into_iter().try_for_each(|(k, v)| s.set(k, v)));
                all.unwrap_or_else(|e| {
                    eprintln!("nosbar: {e}");
                    Vec::new()
                })
            }
            Msg::WifiMenu(true) if notch::on() => self.set_open(wifi_menu::NAME, true),
            Msg::WifiList if notch::on() => self.update_msg(Msg::Toggle(wifi_menu::NAME)),
            Msg::WifiMenu(open) => {
                let fx = if open { self.set_open("quicksettings", true) } else { Vec::new() };
                if open {
                    self.st.ui.insert(wifi_menu::OPEN, 1);
                } else {
                    self.st.ui.remove(wifi_menu::OPEN);
                }
                wifi_menu::sync(wifi_menu::is_open(&self.st));
                fx
            }
            Msg::WifiList => {
                if wifi_menu::is_open(&self.st) {
                    self.set_open("quicksettings", false)
                } else {
                    self.update_msg(Msg::WifiMenu(true))
                }
            }
            Msg::SettingsReset(section) => {
                settings::set_clock_draft(None);
                settings::set_accent_draft(None);
                match self.update_settings(|s| settings::reset(section, s)) {
                    Ok(fx) => fx,
                    Err(e) => {
                        eprintln!("nosbar: {e}");
                        Vec::new()
                    }
                }
            }
        }
    }

    /// The dock did something: its menu may be up, or gone.
    fn dock_effects(&mut self, msgs: Vec<Msg>) -> Vec<Effect> {
        let mut fx = self.update_all(msgs);
        fx.push(Effect::WindowsChanged);
        fx
    }

    /// The same of a key or a click out of `window`: the menu of the dock closes now, and not
    /// with whatever comes next.
    fn effects_of(&mut self, window: &str, msgs: Vec<Msg>) -> Vec<Effect> {
        if matches!(window, dock::WINDOW | dock::MENU) { self.dock_effects(msgs) } else { self.update_all(msgs) }
    }

    fn topic_windows(&mut self, topic: &str, value: &Value) -> Vec<String> {
        let Some(name) = crate::bus::TOPICS.iter().copied().find(|t| *t == topic) else {
            return Vec::new();
        };
        if name == crate::services::recorder::take::meter::TOPIC {
            // Twenty times a second: only what shows it.
            self.st.topics.insert(name, value.clone());
            return mic::windows(&self.st);
        }
        if name == crate::services::hypr::vistas::TOPIC {
            // A few times a second: only what shows them.
            self.st.topics.insert(name, value.clone());
            let msgs = notch::switcher::topic(&mut self.st, name);
            let fx = self.update_all(msgs);
            self.pending.extend(fx);
            let shows = |w: &String| w == notch::switcher::WINDOW || w == dock::WINDOW || w == dock::MENU;
            return self.open_window_names().into_iter().filter(shows).collect();
        }
        if name == "outputs" {
            if let Some(layout) = settings_p2::layout_to_save(value) {
                if let Err(e) = self.update_settings(|s| s.set("display.outputs", Val::Str(layout))) {
                    eprintln!("nosbar: {e}");
                }
            }
            // External monitor on/off or a new primary: the gaps follow the bar.
            let layout = crate::services::screens::Layout::from_outputs(value);
            if crate::services::screens::set_layout(layout) && self.bar_open {
                self.sync_i3(cfg::with(Settings::primary_only));
            }
            // The pointer was on a monitor that is not there: nothing says it left.
            let on = |out: &str| bar::json_list(value, "outputs").iter().any(|o| o["enabled"] == true && o["name"] == out);
            notch::bar::gone(&mut self.st, on);
            dock::gone(&mut self.st, on);
        }
        if name == "sys" {
            let low = battery::Battery::from_sys(value).is_some_and(|b| b.low());
            if low != self.low_battery {
                self.low_battery = low;
                let (before, after) = cfg::with(|s| (s.effects(!low), s.effects(low)));
                if before != after {
                    set_motion(after);
                    std::thread::spawn(move || cfg::apply_picom(after));
                }
            }
            let previous = self.st.topic("sys");
            let clock = previous["clock"] != value["clock"];
            let network = previous["network"] != value["network"];
            // Connection lost or changed: look at the radio again, so the
            // icon tells "off" from "disconnected" (not every sample: the
            // rates change all the time).
            let link = |v: &Value| (v["network"]["type"].clone(), v["network"]["ssid"].clone());
            if link(previous) != link(value) && cfg::live() {
                Self::run(vec!["wifi".into(), "refresh".into()]);
            }
            let battery = previous["battery"] != value["battery"];
            // The top bar shows the charge, not the time left (every sample).
            let charge = |v: &Value| (v["battery"]["percent"].clone(), v["battery"]["status"].clone());
            let charge = charge(previous) != charge(value);
            let signal = previous["network"]["style"] != value["network"]["style"] || link(previous) != link(value);
            self.st.topics.insert(name, value.clone());
            if notch::on() {
                let msgs = notch::topic(&mut self.st, name);
                let fx = self.update_all(msgs);
                self.pending.extend(fx);
            }
            // CPU/RAM/disk/uptime are only visible in the calendar. Keep the
            // latest sample for opening it, without rebuilding unrelated trees.
            return self
                .open_window_names()
                .into_iter()
                .filter(|window| match window.as_str() {
                    "calendar" | notch::NOTCH | notch::POP => true,
                    w if has_pills(w) => clock || charge || signal,
                    w if w.starts_with("bar_") => clock || network || battery,
                    "quicksettings" => network,
                    "rog" => battery,
                    _ => false,
                })
                .collect();
        }
        if name == crate::services::recorder::take::look::TOPIC {
            // Thirty times a second: only what shows it.
            let learned = !value["modes"].is_null();
            self.st.topics.insert(name, value.clone());
            let shows = |w: &String| w == notch::CAM || (learned && w == settings::WINDOW);
            return self.open_window_names().into_iter().filter(shows).collect();
        }
        let had_popups = self.has_notification_popups();
        self.st.topics.insert(name, value.clone());
        if notch::on() {
            let msgs = notch::topic(&mut self.st, name);
            let fx = self.update_all(msgs);
            self.pending.extend(fx);
        }
        if name == "locked" && *value == true {
            for window in self.st.open.clone() {
                let fx = self.set_open(window, false);
                self.pending.extend(fx);
            }
        }
        if name == "tray" && self.st.open.contains("tray_menu") {
            let key = self.st.topic("tray_menu")["key"].as_str().unwrap_or("");
            let present = value["items"].as_array().is_some_and(|items| {
                items.iter().any(|i| {
                    format!(
                        "{}{}",
                        i["service"].as_str().unwrap_or(""),
                        i["path"].as_str().unwrap_or("")
                    ) == key
                })
            });
            if !present {
                self.st.open.remove("tray_menu");
                self.pending.push(Effect::WindowsChanged);
            }
        }
        // Last item gone: the overflow popup closes with the chevron.
        if name == "tray" && self.st.open.contains(tray::POPUP) && tray::items(&self.st).is_empty()
        {
            self.st.open.remove(tray::POPUP);
            self.pending.push(Effect::WindowsChanged);
        }
        if name == "settings" {
            return Vec::new();
        }
        if name == "wallpaper_accent" {
            let accent = cfg::with(|s| settings_other::effective_accent(s, &self.st));
            let bar = crate::theme::accent_name() != accent;
            if bar {
                set_accent(&accent);
                self.palette_fade = true;
            }
            let notch = self.sync_notch_accent();
            if notch {
                self.push_accent();
            }
            if bar || notch {
                let fade = self.palette_fx();
                self.pending.extend(fade);
                self.pending.push(Effect::Repaint);
            }
            return Vec::new();
        }
        if name == "rog" {
            // asusd came or went: it owns the AC/battery profile switch when present.
            let asusd = value["available"].as_bool().unwrap_or(false);
            cfg::with(|s| crate::services::power::configure(settings_p3::power_config(s, asusd)));
        }
        if name == crate::services::access::TOPIC {
            let s = cfg::current();
            set_motion(s.effects(self.low_battery));
            apply_hypr_effects(&s);
            crate::services::prefs::update(crate::services::prefs::Prefs::from_settings(&s));
            let fx = self.follow_access(&s);
            self.pending.extend(fx);
            return self.open_window_names();
        }
        if name == "game" {
            set_motion(cfg::with(|s| s.effects(self.low_battery)));
        }
        if name == "color_scheme" {
            // GNOME's color-scheme changed outside the bar: follow it.
            let theme = match value["scheme"].as_str() {
                Some("dark") => Some(crate::theme::Theme::Dark),
                Some("light") => Some(crate::theme::Theme::Light),
                _ => None,
            };
            let mut fx = Vec::new();
            if let Some(theme) = theme.filter(|t| *t != crate::theme::current()) {
                // Told back to GNOME, two quick changes would chase each other.
                crate::theme::hush(crate::session::full());
                fx = self.theme_command(&[theme.as_str()]).unwrap_or_default();
                crate::theme::hush(false);
            }
            if self.sync_notch_accent() {
                fx.push(Effect::Repaint);
            }
            let fade = self.palette_fx();
            self.pending.extend(fade);
            self.pending.extend(fx);
        }
        if name == "nightlight" && value["gnome"].is_object() {
            settings_p2::mirror_night(&value["gnome"]);
        }
        if name == crate::services::dock::TOPIC {
            settings_dock::mirror(value);
        }
        if name == crate::services::hypr::dock::TOPIC {
            // A pinned dock and a new monitor, or one in the way.
            self.pending.push(Effect::WindowsChanged);
            return vec![dock::WINDOW.into(), dock::MENU.into()];
        }
        if name == "wm" {
            // Only a fullscreen window on the bar's own monitor hides it. On a
            // full desktop the compositor does, monitor by monitor.
            let hide = !crate::session::full() && value["bar_fullscreen"]
                .as_bool()
                .or_else(|| value["fullscreen"].as_bool())
                .unwrap_or(false);
            if hide != self.bar_hidden {
                self.bar_hidden = hide;
                self.pending.push(Effect::WindowsChanged);
            }
        }
        if name == "notifications" && had_popups != self.has_notification_popups() {
            self.pending.push(Effect::WindowsChanged);
        }
        // A pairing question from the Bluetooth agent (e.g. the phone started
        // it): the dialog lives in Settings, so open it on the Bluetooth page.
        // With the notch the menu asks it, or the dashboard if its list of
        // devices is there.
        if name == "bluetooth"
            && settings_p2::bt_request_is_new(value)
            && !self.st.open.contains(settings::WINDOW)
            && notch::widgets::nets::shown(&self.st) != Some(notch::widgets::nets::List::Bluetooth)
        {
            let fx = if notch::on() {
                let msgs = notch::Place::Pop(notch::Pop::Bluetooth).open(&mut self.st);
                self.update_all(msgs)
            } else {
                let fx = self.set_open(settings::WINDOW, true);
                if let Some(i) = settings::SECTIONS.iter().position(|s| s.id == "bluetooth") {
                    self.st.ui.insert(settings::SECTION_KEY, i as i64);
                }
                fx
            };
            self.pending.extend(fx);
        }
        match name {
            // They come out of the notch (`notch::note`).
            "osd" | "lock_osd" if notch::on() => vec![notch::NOTE.into(), notch::OSD.into()],
            "osd" if value["kind"] == "none" => {
                let fx = self.update_msg(Msg::Close("osd"));
                self.pending.extend(fx);
                Vec::new()
            }
            "tray_menu" if notch::on() => {
                let key = self.st.topic("tray_menu")["key"].as_str().unwrap_or("").to_owned();
                let fx = self.update_msg(Msg::Notch(notch::Act::PopTray(notch::pop_tray::Act::Menu(key))));
                self.pending.extend(fx);
                Vec::new()
            }
            "tray_menu" => {
                let fx = self.set_open("tray_menu", true);
                self.pending.extend(fx);
                vec!["tray_menu".into()]
            }
            "osd" => {
                if !self.osd_visible {
                    self.osd_visible = true;
                    self.pending.push(Effect::WindowsChanged);
                }
                self.pending.push(Effect::Timer {
                    id: "osd",
                    ms: OSD_MS,
                });
                vec!["osd".into()]
            }
            "lock_osd" => {
                // X reports the initial lock state at login: only once the bar exists.
                if !self.bar_open {
                    return Vec::new();
                }
                if !self.lock_osd_visible {
                    self.lock_osd_visible = true;
                    self.pending.push(Effect::WindowsChanged);
                }
                self.pending.push(Effect::Timer {
                    id: "lock_osd",
                    ms: LOCK_OSD_MS,
                });
                vec!["lock_osd".into()]
            }
            "screen" => {
                if let (Some(w), Some(h)) = (value["width"].as_u64(), value["height"].as_u64()) {
                    self.st.screen = ui::scale::global().screen(Screen {
                        width: w as u32,
                        height: h as u32,
                    });
                }
                if self.bar_open {
                    self.sync_i3(cfg::with(Settings::primary_only));
                }
                self.open_window_names()
            }
            // Views are cheap to rebuild; the engine skips the upload when the
            // tree did not change.
            _ => {
                let mut windows = self.open_window_names();
                windows.retain(|w| !has_pills(w) || notch::bar::watches(&self.st, name));
                windows
            }
        }
    }

    fn command(&mut self, args: &[String]) -> (Result<(), String>, Vec<Effect>) {
        let a: Vec<&str> = args.iter().map(String::as_str).collect();
        match notch::command(&mut self.st, &a) {
            Some(Ok(msgs)) => return (Ok(()), self.update_all(msgs)),
            Some(Err(e)) => return (Err(e), Vec::new()),
            None => {}
        }
        let res = match a.as_slice() {
            ["theme", rest @ ..] => self.theme_command(rest),
            ["bar", rest @ ..] => self.bar_command(rest),
            ["settings", rest @ ..] => self.settings_command(rest),
            ["dock", rest @ ..] => dock::command(&mut self.st, rest).map(|msgs| self.dock_effects(msgs)),
            ["switcher", rest @ ..] => notch::switcher::command(&mut self.st, rest).map(|msgs| self.update_all(msgs)),
            ["toggle", w] => Self::popup_name(w).map(|n| {
                let open = !self.st.open.contains(n);
                self.set_open(n, open)
            }),
            ["open", w] => Self::popup_name(w).map(|n| self.set_open(n, true)),
            ["close", w] => Self::popup_name(w).map(|n| self.set_open(n, false)),
            ["close-all"] => Ok(self.close_all("")),
            // The screenshot overlay, inside the daemon (not an IPC command).
            ["release-keyboard"] => Ok(vec![Effect::ReleaseKeyboard]),
            ["hold-keyboard"] => Ok(vec![Effect::HoldKeyboard(true)]),
            ["regrab-keyboard"] => Ok(vec![Effect::HoldKeyboard(false)]),
            // The capture bar's session (services/screenshot/snip.rs).
            ["snip-open"] => {
                let fx = self.set_open(snip::WINDOW, true);
                snip::shown(&mut self.st);
                Ok(fx)
            }
            ["snip-close"] => {
                snip::done();
                Ok(self.set_open(snip::WINDOW, false))
            }
            ["snip-act", rest @ ..] => {
                let msgs = snip::parse_act(&self.st, rest).map(Msg::Snip).into_iter().collect();
                Ok(self.update_all(msgs))
            }
            [verb @ ("toggle" | "open" | "close"), ..] => Err(format!("usage: {verb} {}", POPUPS.join("|"))),
            _ => Err(format!("unknown command: {}", a.join(" "))),
        };
        match res {
            Ok(fx) => (Ok(()), fx),
            Err(e) => (Err(e), Vec::new()),
        }
    }

    fn window_view(&self, window: &str, screen: Screen) -> Element<Msg> {
        let st = &self.st;
        if window == welcome::WINDOW {
            return welcome::view(&self.welcome, st);
        }
        if let Some(e) = notch::view(st, window, screen).or_else(|| dock::view(st, window, screen)) {
            return e;
        }
        // The bar's popups go under the top bar, like the bar itself: each
        // one is laid out in what is left of the screen.
        let top = under_top();
        if top > 0.0 && !window.starts_with("bar_") && window != snip::WINDOW {
            let below = Screen { height: (screen.height as f32 - top).max(0.0) as u32, ..screen };
            return ui::overlay(vec![side_view(st, window, below)]).with(|s| s.padding.top = top);
        }
        side_view(st, window, screen)
    }

    fn outside_click(&mut self, window: &str) -> Vec<Effect> {
        if let Some(msgs) = self.of_its_own(window, None) {
            return self.effects_of(window, msgs);
        }
        match Self::popup_name(window) {
            Ok(n) => self.set_open(n, false),
            Err(_) => Vec::new(),
        }
    }

    /// The dock, the switcher and the first setup see to their own keys, and to
    /// a click out of them (`key` None). None: another window.
    fn of_its_own(&mut self, window: &str, key: Option<KeyPress>) -> Option<Vec<Msg>> {
        match window {
            dock::WINDOW | dock::MENU => Some(dock::key(&mut self.st, window, key)),
            notch::switcher::WINDOW => Some(notch::switcher::key(&mut self.st, key)),
            welcome::WINDOW => Some(welcome::key(key)),
            _ => None,
        }
    }

    /// Keyboard layouts: Up/Down (and Tab) move the highlight, Enter or
    /// Space switch to the highlighted layout, Escape closes.
    fn keyboard_key(&mut self, key: KeyPress) -> Vec<Effect> {
        let step = match key {
            KeyPress::Escape => return self.on_outside_click("keyboard"),
            KeyPress::Up | KeyPress::BackTab => -1,
            KeyPress::Down | KeyPress::Tab => 1,
            KeyPress::Enter => 0,
            KeyPress::Char(c) if c == " " => 0,
            _ => return Vec::new(),
        };
        if step == 0 {
            if let Some(args) = self.keyboard_submit() {
                Self::run(args);
            }
            return Vec::new();
        }
        let n = self.st.topic("keyboard")["layouts"].as_array().map_or(0, Vec::len) as i64;
        if n == 0 {
            return Vec::new();
        }
        let next = match keyboard_cursor(&self.st) {
            Some(i) => (i as i64 + step).clamp(0, n - 1),
            None if step > 0 => 0,
            None => n - 1,
        };
        self.st.ui.insert(KEYBOARD_SEL, next);
        Vec::new()
    }

    /// Backend command for Enter/Space in the layouts popup.
    fn keyboard_submit(&self) -> Option<Vec<String>> {
        let i = keyboard_cursor(&self.st)?;
        let index = self.st.topic("keyboard")["layouts"][i]["index"].as_i64()?;
        Some(vec!["keyboard".into(), "set".into(), index.to_string()])
    }

    /// Keys in a popup: the navigable lists, Escape.
    fn key_press(&mut self, window: &str, key: KeyPress) -> Vec<Effect> {
        if window == WALLPAPER_GRID.window {
            return self.wallpaper_key(key);
        }
        if let Some(msgs) = self.of_its_own(window, Some(key.clone())) {
            return self.effects_of(window, msgs);
        }
        if window == "keyboard" {
            return self.keyboard_key(key);
        }
        if window == notch::NOTCH || window == notch::POP {
            let msgs = notch::key(&mut self.st, window, key);
            return self.update_all(msgs);
        }
        if window == settings::WINDOW {
            if let Some(msg) = settings::key(&self.st, &key) {
                return self.update_msg(msg);
            }
        }
        let list = NavList::of(window);
        match (key, list) {
            (KeyPress::Escape, _) => self.on_outside_click(window),
            (KeyPress::Down | KeyPress::Tab, Some(l)) => {
                l.step(&mut self.st, 1);
                self.keyboard_took_focus(l);
                Vec::new()
            }
            (KeyPress::Up | KeyPress::BackTab, Some(l)) => {
                l.step(&mut self.st, -1);
                self.keyboard_took_focus(l);
                Vec::new()
            }
            // The search Input submits on its own; this is Enter without focus.
            (KeyPress::Enter, Some(l)) => self.submit(if l == LAUNCHER_LIST {
                "launcher"
            } else {
                "clipboard"
            }),
            _ => Vec::new(),
        }
    }
}

/// The window of the bar on that side.
/// `display.main`: the services that go by it look again.
fn main_monitor(s: &Settings) {
    if crate::session::is_hyprland() && crate::services::places::want(&s.s("display.main")) {
        crate::services::outputs::refresh();
        crate::services::hyprland::again();
        crate::services::screens::place_later();
        crate::services::hypr::dock::look();
    }
}

fn bar_window(pos: BarPos) -> &'static str {
    if pos == BarPos::Top && notch::on() { notch::BAR } else { pos.window() }
}
/// A bar made of the notch's pills: the top one, and the side one in its style.
fn has_pills(window: &str) -> bool {
    window == notch::BAR || (crate::theme::nosbar() && matches!(window, "bar_left" | "bar_right"))
}

/// The bar and what opens from it, in the style of Ajustes.
fn side_view(st: &State, window: &str, screen: Screen) -> Element<Msg> {
    if has_pills(window) {
        let left = BarPos::Left.window();
        return notch::side::view(st, if window == left { left } else { BarPos::Right.window() }, screen);
    }
    // One menu for the two bars: with the notch it has the notch's look.
    if window == settings::WINDOW && notch::on() {
        return settings::shown_on(st, screen);
    }
    // The one place that picks the pildora views.
    if crate::theme::pildora() {
        return pildora::view(st, window, screen);
    }
    match window {
        "bar_left" | "bar_right" => bar::vertical_on(st, screen),
        "bar_top" | "bar_bottom" => bar::horizontal_on(st, screen),
        "notifications_popup" => osd::notifications(st),
        "osd" => osd::volume(st),
        "lock_osd" => osd::lock(st),
        tray::POPUP => tray::popup(st, screen),
        "tray_menu" => tray::menu(st, screen),
        "calendar" => popups::calendar(st),
        "media" => popups::media(st),
        "quicksettings" => popups::quicksettings(st),
        "rog" => rog::panel(st, screen),
        "powermenu" => popups::powermenu(st),
        "app_launcher" => tools::app_launcher(st),
        settings::WINDOW => settings::shown_on(st, screen),
        "wallpapers" => tools::wallpapers(st),
        "clipboard" => tools::clipboard(st),
        "display" => tools::display(st),
        "keyboard" => tools::keyboard(st),
        snip::WINDOW => snip::view(st, screen),
        _ => ui::spacer(),
    }
}

impl App for ShellApp {
    type Msg = Msg;

    fn windows(&self) -> Vec<WindowSpec> {
        // The pages of `settings_p2` sleep once Settings is gone (close-all, another popup...),
        // and an open Bluetooth pairing question is answered "no".
        if !self.st.open.contains(settings::WINDOW) {
            settings_p2::sleep();
            // The list of devices asks on its own.
            if notch::widgets::nets::shown(&self.st) != Some(notch::widgets::nets::List::Bluetooth) {
                settings_p2::bt_panel_closed(&self.st);
            }
        }
        // The Wi-Fi list sleeps once quick settings closes or reopens.
        wifi_menu::sync(wifi_menu::is_open(&self.st));
        notch::bar::sync(&self.st);
        notch::dock::sync(&self.st, self.bar_open);
        snip::check_closed(&self.st);
        let panels = ["calendar", "quicksettings", "rog"].iter().any(|w| self.st.open.contains(*w));
        crate::services::sys::watch(crate::services::sys::PANELS, panels);
        crate::services::sys::watch(crate::services::sys::GRAPH, notch::on());
        let mut out = Vec::new();
        if !self.bar_open {
            return out;
        }
        // The bar is override-redirect (i3 can't stack a fullscreen window over
        // it), so it steps aside while the workspace shown on its monitor is
        // fullscreen (`wm.bar_fullscreen`).
        // Popups, OSD and notifications still open.
        if !(self.bar_hidden && cfg::with(Settings::autohide)) {
            // One bar: the top one with the notch, or the one of the side.
            let pos = self.st.pos;
            let (name, edge, thickness, zone) = match pos {
                BarPos::Top if notch::on() => (bar_window(pos), Edge::Top, notch::ZONE + notch::below(), notch::ZONE),
                BarPos::Left => (pos.window(), Edge::Left, left_dock(), self.gap_reserved()),
                BarPos::Right => (pos.window(), Edge::Right, left_dock(), self.gap_reserved()),
                BarPos::Top => (pos.window(), Edge::Top, top_dock(), self.gap_reserved()),
                BarPos::Bottom => (pos.window(), Edge::Bottom, top_dock(), self.gap_reserved()),
            };
            out.push(WindowSpec {
                name: name.into(),
                kind: WindowKind::Dock { edge, thickness: thickness as u32, zone: zone as u32, start: 0 },
            });
            if notch::live::shown(&self.st) {
                out.push(WindowSpec {
                    name: notch::LIVE.into(),
                    kind: WindowKind::Dock { edge: Edge::Top, thickness: (notch::ZONE + notch::below()) as u32, zone: 0, start: 0 },
                });
            }
        }
        out.extend(dock::windows(&self.st, self.bar_open));
        // Hidden popups retain bounded server surfaces; client buffers exist only while shown.
        if self.has_notification_popups() {
            out.push(overlay("notifications_popup", false, true, None));
        }
        for name in POPUPS {
            if !self.st.open.contains(name) {
                continue;
            }
            if DIALOGS.contains(name) {
                out.push(WindowSpec {
                    name: (*name).into(),
                    kind: WindowKind::Dialog { rect: None },
                });
            } else {
                out.push(overlay(name, true, false, None));
            }
        }
        // The capture bar: clicks outside it reach the overlay under it.
        if self.st.open.contains(snip::WINDOW) {
            out.push(overlay(snip::WINDOW, false, true, None));
        }
        if notch::on() && notch::rec::shown(&self.st) {
            out.push(overlay(notch::REC, false, true, None));
        }
        if notch::cam::shown(&self.st) {
            out.push(overlay(notch::CAM, false, true, None));
        }
        // It would cover the capture bar, which hangs from the same place, and
        // be in the video of a project: they wait in the list.
        if notch::on() && notch::note::shown(&self.st) && !self.st.open.contains(snip::WINDOW) && !notch::rec::on(&self.st) {
            out.push(overlay(notch::NOTE, false, true, None));
        }
        if notch::osd_side::shown(&self.st) {
            out.push(overlay(notch::OSD, false, true, None));
        }
        // Last: over the popup it may have opened.
        if notch::tray_drag::shown(&self.st) {
            out.push(overlay(notch::CARRY, false, true, None));
        }
        out.extend(notch::switcher::windows(&self.st));
        if self.osd_visible {
            out.push(overlay("osd", false, true, None));
        }
        if self.lock_osd_visible {
            out.push(overlay("lock_osd", false, true, None));
        }
        out
    }

    fn spot(&self, window: &str, screen: Screen) -> Option<Rect> {
        (window == settings::WINDOW).then(|| settings::at(&self.st, screen))
    }

    fn view_on(&self, window: &str, screen: Screen, output: &str) -> Element<Msg> {
        notch::bar::on_output(output, || self.view(window, screen))
    }

    fn view(&self, window: &str, screen: Screen) -> Element<Msg> {
        let mut el = self.window_view(window, screen);
        focus::mark(self, window, screen, &mut el);
        el
    }

    fn update(&mut self, msg: Msg) -> Vec<Effect> {
        self.popups.note(&msg);
        let fx = self.update_msg(msg);
        self.with_motion(fx)
    }

    fn only(&self, msg: &Msg) -> Option<&'static str> {
        match msg {
            Msg::ScrollUi(..) => Some(settings::WINDOW),
            Msg::Notch(act) if act.stays() => Some(notch::NOTCH),
            _ => None,
        }
    }

    fn on_topic(&mut self, topic: &str, value: &Value) -> Vec<String> {
        settings::heard(None);
        // Its pages and rows are the ones of what the machine has.
        if crate::services::machine::heard(topic, value) && self.st.open.contains(settings::WINDOW) {
            self.pending.extend([Effect::WindowsChanged, Effect::Repaint]);
        }
        let windows = self.topic_windows(topic, value);
        if let Some(fx) = self.qs_motion() {
            self.pending.push(fx);
        }
        let mut fx = self.popups.effects(&self.st);
        fx.extend(self.osd_fx());
        self.pending.extend(fx);
        let fx = self.bar_motion();
        self.pending.extend(fx);
        let fx = self.tools_motion.effects(&self.st);
        self.pending.extend(fx);
        let fx = self.example_fx();
        self.pending.extend(fx);
        mic::sync(&self.st);
        windows
    }

    fn on_command(&mut self, args: &[String]) -> (Result<(), String>, Vec<Effect>) {
        let (res, fx) = self.command(args);
        (res, self.with_motion(fx))
    }

    fn on_outside_click(&mut self, window: &str) -> Vec<Effect> {
        let fx = self.outside_click(window);
        self.with_motion(fx)
    }

    /// The Wi-Fi list of quick settings steps back (password prompt, then the
    /// list) before the panel closes.
    fn on_escape(&mut self, window: &str) -> Vec<Effect> {
        let fx = match wifi_menu::escape(window, &self.st).or_else(|| settings::escape(window)) {
            Some(msg) => self.update_msg(msg),
            // A page or popup steps back on its own (an edit) or closes.
            None if [notch::NOTCH, notch::POP, welcome::WINDOW].contains(&window) => self.key_press(window, KeyPress::Escape),
            None => self.outside_click(window),
        };
        self.with_motion(fx)
    }

    /// The scan icon of the Wi-Fi list turns; sliders and meters glide
    /// (`ui::tween`); a wallpaper's transition plays (`entrance`).
    fn animating(&self, window: &str) -> bool {
        (window == "quicksettings" && wifi_menu::spinning(&self.st))
            || (window == notch::NOTCH && notch::keys::playing(&self.st))
            || (window == settings::WINDOW && notch::keys::row::playing(&self.st))
            || ui::tween::moving(window)
            || entrance::playing(window)
    }

    /// The examples of the shortcuts move in steps, and nothing else then.
    fn still_for(&self, window: &str) -> Option<std::time::Duration> {
        if ui::tween::moving(window) || entrance::playing(window) {
            return None;
        }
        match window {
            notch::NOTCH => notch::keys::still_for(&self.st),
            settings::WINDOW => notch::keys::row::still_for(&self.st),
            _ => None,
        }
    }

    fn glided(&self, window: &str) -> Option<Vec<(&'static str, f32)>> {
        // The mark of the control the keyboard is on is placed by the view (`focus::mark`).
        (window == settings::WINDOW && !self.focus.is_on()).then(|| settings::glided(&self.st)).flatten()
    }

    fn moving_part(&self, window: &str) -> Option<Element<Msg>> {
        match window {
            // The control the keyboard is on may be there (`focus::mark`).
            notch::NOTCH if !self.focus.is_on() => notch::keys::part(&self.st),
            settings::WINDOW => crate::theme::in_notch_look(notch::on(), || notch::keys::row::part(&self.st)),
            _ => None,
        }
    }

    /// A popup or dialog holds the keyboard, so i3 does not see its
    /// shortcuts: run the one this key is bound to through i3 (the
    /// screenshot keys, Super+A to close the panel, volume...).
    fn on_shortcut(&mut self, window: &str, key: ui::ShortcutKey) -> ui::ShortcutStep<Effect> {
        use crate::services::input::{KeyEvent, Step};
        // The page of the shortcuts shows it instead.
        if window == notch::NOTCH && notch::page(&self.st) == Some(notch::Page::Keys) {
            return match notch::keys::shortcut(&mut self.st, &key) {
                Some(msgs) => {
                    let fx = self.update_all(msgs);
                    ui::ShortcutStep::Taken(self.with_motion(fx))
                }
                None => ui::ShortcutStep::Ignore,
            };
        }
        let ev = KeyEvent {
            sym: key.sym,
            code: key.code,
            mods: key.mods,
            release: key.release,
            typing: key.typing,
        };
        match self.shortcuts.key_live(&ev) {
            Step::Ignore => ui::ShortcutStep::Ignore,
            Step::Pending => ui::ShortcutStep::Pending,
            Step::Run(cmd) => {
                std::thread::spawn(move || {
                    if let Err(e) = i3::run_command(&cmd) {
                        eprintln!("nosbar: shortcut {cmd}: {e}");
                    }
                });
                ui::ShortcutStep::Ran(Vec::new())
            }
        }
    }

    fn on_chord(&mut self, window: &str, chord: ui::Chord) -> Option<Vec<Effect>> {
        // The fields of a theme have an undo of their own.
        let typing = chord.field.is_some_and(|f| f.starts_with("settings_theme_"));
        if window == settings::WINDOW && settings_themes::editing().is_some() && chord.ctrl('z') && !typing {
            let fx = self.themes(settings_themes::Act::Undo);
            return Some(self.with_motion(fx));
        }
        if *chord.key == KeyPress::Escape {
            if let Some(msgs) = notch::tray_drag::cancel(&mut self.st) {
                let fx = self.update_all(msgs);
                return Some(self.with_motion(fx));
            }
        }
        let fx = match focus::key(self, window, &chord) {
            Some(fx) => fx,
            None => {
                let msgs = notch::chord(&mut self.st, window, chord)?;
                self.update_all(msgs)
            }
        };
        Some(self.with_motion(fx))
    }

    fn on_press(&mut self, _window: &str) -> bool {
        self.focus.clear()
    }

    fn on_key(&mut self, window: &str, key: KeyPress) -> Vec<Effect> {
        let fx = self.key_press(window, key);
        self.with_motion(fx)
    }

    fn on_timer(&mut self, id: &'static str) -> Vec<Effect> {
        match id {
            "osd" => self.osd_visible = false,
            "lock_osd" => self.lock_osd_visible = false,
            // The bar is viewed again after any timer: that is the tick.
            CLOCK_TICK => return self.clock_tick().into_iter().collect(),
            THEME_AUTO => {
                let fx = self.check_auto_theme();
                return self.with_motion(fx);
            }
            id if id.starts_with("welcome/") => {
                let fx = self.welcome_timer(id);
                return self.with_motion(fx);
            }
            id if id.starts_with("dock/") => return self.update(Msg::Dock(dock::Act::Timer(id))),
            id if id.starts_with("switcher/") => return self.update(Msg::Switcher(notch::switcher::Act::Timer(id))),
            id if id.starts_with("notch/") => return self.update(Msg::Notch(notch::Act::Timer(id))),
            _ => return Vec::new(),
        }
        self.with_motion(vec![Effect::WindowsChanged])
    }

    fn view_scale(&self, window: &str) -> f32 {
        match window {
            // The notch's pills have one size, on whichever side.
            w if has_pills(w) => 1.0,
            "bar_left" | "bar_top" | "bar_right" | "bar_bottom" => bar_factor(),
            _ => 1.0,
        }
    }

    /// Settings opens centered on the monitor with the pointer, and what it
    /// carries is there too.
    fn on_pointer_monitor(&self, window: &str) -> bool {
        window == settings::WINDOW || window == snip::WINDOW || window == notch::CARRY || window == welcome::WINDOW
    }

    /// GNOME has a main monitor and they go there. Hyprland has none: where
    /// the user is working.
    fn opens_on(&self, window: &str) -> Option<String> {
        match window {
            notch::NOTE | notch::OSD | "osd" | "lock_osd" | "notifications_popup" if crate::session::is_hyprland() => crate::services::wm::focused_monitor(),
            _ => None,
        }
    }

    /// The bar and the dock, where Ajustes says (`services/places.rs`).
    fn on_monitor(&self, window: &str, output: &str) -> bool {
        match window {
            dock::WINDOW => crate::services::places::dock(output),
            _ => crate::services::places::bar(output),
        }
    }

    /// Ajustes may be what turned it off, with ten seconds to say so.
    fn outlives_monitor(&self, window: &str) -> bool {
        window == settings::WINDOW || window == welcome::WINDOW
    }

    /// The controls of a recording and the camera, out of the monitor that is
    /// recorded if there is another one (Hyprland can't leave them out).
    fn belongs_on(&self, window: &str) -> Option<String> {
        if window == notch::REC || window == notch::CAM { crate::services::recorder::take::look::aside() } else { None }
    }

    /// The Pantalla menu lists and changes the output it opened on.
    fn opened_on(&mut self, window: &str, output: &str) {
        if window == "display" {
            display::opened_on(output);
        }
        notch::opened_on(&mut self.st, window, output);
    }

    fn take_effects(&mut self) -> Vec<Effect> {
        std::mem::take(&mut self.pending)
    }
}

#[cfg(test)]
mod tests {
    /// All of Ajustes was laid out once more in the turn that opens it, on every Wayland.
    #[test]
    fn ajustes_is_laid_out_once_more_only_where_its_pages_do_not_fit() {
        use super::{ui, ShellApp};
        let mut app = ShellApp::new();
        assert!(app.st.pages_fit(), "nobody says how big the screens are");
        let tall = |app: &mut ShellApp, on: u32| app.st.topics.insert("outputs", serde_json::json!({"outputs": [{"enabled": false, "h": 0}, {"enabled": false, "h": 480}, {"enabled": true, "h": on}]}));
        tall(&mut app, 1280);
        assert!(app.st.pages_fit());
        ui::scale::set_text(150);
        assert!(!app.st.pages_fit());
        ui::scale::set_text(100);
        tall(&mut app, 720);
        assert!(!app.st.pages_fit());
    }

    #[test]
    fn sys_updates_only_dependent_windows_and_retains_closed_calendar_data() {
        let mut app = super::ShellApp::new();
        app.bar_open = true;
        app.st
            .open
            .extend(["app_launcher", "quicksettings", "rog", "calendar"]);
        let mut sample = serde_json::json!({"cpu": 10, "clock": {"hour": "12"}, "network": {"type": "wired"}, "battery": null});
        super::App::on_topic(&mut app, "sys", &sample);
        let check = |app: &mut super::ShellApp, sample: &serde_json::Value, expected: &[&str]| {
            let mut actual = super::App::on_topic(app, "sys", sample);
            actual.sort();
            let mut expected: Vec<_> = expected.iter().map(|s| s.to_string()).collect();
            expected.sort();
            assert_eq!(actual, expected);
        };
        sample["cpu"] = serde_json::json!(20);
        check(&mut app, &sample, &["calendar"]);
        sample["clock"]["hour"] = serde_json::json!("13");
        check(&mut app, &sample, &["bar_left", "calendar"]);
        sample["network"]["type"] = serde_json::json!("none");
        check(
            &mut app,
            &sample,
            &["bar_left", "calendar", "quicksettings"],
        );
        sample["battery"] = serde_json::json!({"percent": 80});
        app.st.pos = super::BarPos::Top;
        check(&mut app, &sample, &["bar_top", "calendar", "rog"]);
        app.st.open.remove("calendar");
        sample["cpu"] = serde_json::json!(30);
        check(&mut app, &sample, &[]);
        assert_eq!(app.st.topic("sys")["cpu"], 30);
    }

    #[test]
    fn nothing_is_open_under_the_lock_screen() {
        use super::notch;
        let mut app = super::ShellApp::new();
        app.bar_open = true;
        let open = |app: &super::ShellApp| super::App::windows(app).iter().filter(|w| !w.name.contains("bar")).count();
        app.set_open("calendar", true);
        assert_eq!(open(&app), 1);
        super::App::on_topic(&mut app, "locked", &true.into());
        assert_eq!(open(&app), 0);
        app.set_open("quicksettings", true);
        app.update_msg(super::Msg::Notch(notch::Act::Open(notch::Page::Launcher)));
        app.update_msg(super::Msg::Notch(notch::Act::Pop(notch::Pop::Clock)));
        assert_eq!((open(&app), notch::page(&app.st)), (0, None));
        super::App::on_topic(&mut app, "locked", &false.into());
        app.set_open("calendar", true);
        assert_eq!(open(&app), 1);
    }

    /// The capture bar opens over the popup that is open, which stays (the
    /// capture shows it); a popup opened meanwhile still ends the capture.
    #[test]
    fn the_capture_bar_keeps_the_open_popup() {
        let snip = super::snip::WINDOW;
        let mut app = super::ShellApp::new();
        app.bar_open = true;
        app.set_open("media", true);
        app.set_open(snip, true);
        assert!(app.st.open.contains("media") && app.st.open.contains(snip), "{:?}", app.st.open);
        app.set_open(snip, false);
        assert!(app.st.open.contains("media"), "{:?}", app.st.open);
        app.set_open(snip, true);
        app.set_open("calendar", true);
        assert_eq!(app.st.open.iter().copied().collect::<Vec<_>>(), ["calendar"]);
    }

    #[test]
    fn notifications_wait_for_the_capture_bar() {
        let mut s = super::Settings::builtin();
        s.set("notch.enabled", crate::settings::Val::Str("on".into())).unwrap();
        crate::settings::install(s);
        let snip = super::snip::WINDOW;
        let mut app = super::ShellApp::new();
        app.bar_open = true;
        let one = serde_json::json!([{"id": 1, "app_name": "App", "summary": "Hola", "body": "", "actions": []}]);
        super::App::on_topic(&mut app, "notifications", &serde_json::json!({"notifications": one, "popups": one}));
        let up = |app: &super::ShellApp| super::App::windows(app).iter().any(|w| w.name == super::notch::NOTE);
        assert!(up(&app));
        app.set_open(snip, true);
        assert!(!up(&app));
        app.set_open(snip, false);
        assert!(up(&app));
    }

    #[test]
    #[ignore = "VM sys invalidation benchmark; run in release with --ignored --nocapture"]
    fn bench_vm_sys_views() {
        use std::hint::black_box;
        let mut app = super::ShellApp::new();
        app.bar_open = true;
        let mut sample = serde_json::json!({"cpu": 0, "clock": {"hour": "12", "minutes": "00"}, "network": {"type": "wired"}, "battery": null});
        super::App::on_topic(&mut app, "sys", &sample);
        let at = std::time::Instant::now();
        let mut views = 0;
        for i in 0..10_000 {
            sample["cpu"] = serde_json::json!(i % 100);
            for name in super::App::on_topic(&mut app, "sys", black_box(&sample)) {
                black_box(super::App::view(&app, &name, super::Screen::default()));
                views += 1;
            }
        }
        println!(
            "VM 10000 CPU-only topics: {views} views, {:?}",
            at.elapsed()
        );
    }

    use super::*;
    use serde_json::json;

    fn app_with(apps: usize, clips: usize) -> ShellApp {
        let mut app = ShellApp::new();
        let list: Vec<Value> = (0..apps)
            .map(|i| json!({"name": format!("App {i}"), "desktop": format!("app{i}.desktop")}))
            .collect();
        app.st.topics.insert("apps", Value::Array(list));
        let items: Vec<Value> = (0..clips)
            .map(|i| json!({"id": 100 + i, "preview": "x"}))
            .collect();
        app.st
            .topics
            .insert("clipboard", json!({"count": clips, "items": items}));
        app
    }

    fn sel(app: &ShellApp, list: NavList) -> (usize, usize) {
        list.window_of(&app.st)
    }

    /// The layouts popup takes the arrow keys: the highlight starts on the
    /// active layout, moves (clamped), Enter/Space would set the highlighted
    /// one, Escape closes and the next opening starts on the active again.
    #[test]
    fn keyboard_layouts_follow_the_arrow_keys() {
        let mut app = ShellApp::new();
        app.st.topics.insert(
            "keyboard",
            json!({"layout": "latam", "layouts": [
                {"index": 0, "code": "us", "active": false},
                {"index": 1, "code": "latam", "active": true},
                {"index": 2, "code": "de", "active": false}]}),
        );
        app.update(Msg::Toggle("keyboard"));
        assert!(app.st.open.contains("keyboard"));
        assert_eq!(keyboard_cursor(&app.st), Some(1));
        app.on_key("keyboard", KeyPress::Down);
        assert_eq!(keyboard_cursor(&app.st), Some(2));
        app.on_key("keyboard", KeyPress::Down);
        assert_eq!(keyboard_cursor(&app.st), Some(2));
        app.on_key("keyboard", KeyPress::Up);
        app.on_key("keyboard", KeyPress::Up);
        assert_eq!(keyboard_cursor(&app.st), Some(0));
        assert_eq!(app.keyboard_submit(), Some(vec!["keyboard".to_string(), "set".into(), "0".into()]));
        app.on_key("keyboard", KeyPress::Escape);
        assert!(!app.st.open.contains("keyboard"));
        app.update(Msg::Toggle("keyboard"));
        assert_eq!(keyboard_cursor(&app.st), Some(1));
    }

    #[test]
    fn clipboard_preview_follows_arrows_after_hover() {
        let mut app = app_with(0, 3);
        let focus = |app: &ShellApp| tools::clipboard_focus(&app.st).map(|i| i["id"].clone());
        app.update(Msg::SetUi(tools::CLIPBOARD_HOVER, 102));
        assert_eq!(focus(&app), Some(json!(102)));
        app.on_key("clipboard", KeyPress::Down);
        assert_eq!(focus(&app), Some(json!(101)));
        app.on_key("clipboard", KeyPress::Down);
        assert_eq!(focus(&app), Some(json!(102)));
        // Moving the pointer onto a row takes the preview back.
        app.update(Msg::SetUi(tools::CLIPBOARD_HOVER, 100));
        assert_eq!(focus(&app), Some(json!(100)));
    }

    #[test]
    fn selection_clamps_and_keeps_row_visible() {
        let mut app = app_with(17, 0);
        let v = LAUNCHER_LIST.visible;
        assert_eq!(v, 7);
        app.on_key("app_launcher", KeyPress::Up);
        assert_eq!(sel(&app, LAUNCHER_LIST), (0, 0));
        for _ in 0..v {
            app.on_key("app_launcher", KeyPress::Down);
        }
        // Row 7 is the first one below the viewport: one row of scroll.
        assert_eq!(sel(&app, LAUNCHER_LIST), (v, 1));
        for _ in 0..40 {
            app.on_key("app_launcher", KeyPress::Tab);
        }
        assert_eq!(sel(&app, LAUNCHER_LIST), (16, 17 - v));
        app.on_key("app_launcher", KeyPress::BackTab);
        assert_eq!(sel(&app, LAUNCHER_LIST), (15, 17 - v));
        for _ in 0..40 {
            app.on_key("app_launcher", KeyPress::Up);
        }
        assert_eq!(sel(&app, LAUNCHER_LIST), (0, 0));
        // Other windows ignore the arrows.
        app.on_key("calendar", KeyPress::Down);
        assert_eq!(sel(&app, LAUNCHER_LIST), (0, 0));
    }

    #[test]
    fn selection_clamps_when_rows_shrink_and_wheel_scrolls() {
        let mut app = app_with(17, 0);
        for _ in 0..10 {
            LAUNCHER_LIST.step(&mut app.st, 1);
        }
        app.st
            .topics
            .insert("apps", json!([{"desktop": "a"}, {"desktop": "b"}]));
        assert_eq!(sel(&app, LAUNCHER_LIST), (1, 0));
        app.st.topics.insert("apps", json!([]));
        assert_eq!(sel(&app, LAUNCHER_LIST), (0, 0));
        assert_eq!(LAUNCHER_LIST.selected(&app.st), None);

        let mut app = app_with(17, 0);
        app.update(Msg::ScrollList("app_launcher", 1));
        app.update(Msg::ScrollList("app_launcher", 1));
        assert_eq!(sel(&app, LAUNCHER_LIST), (0, 2));
        for _ in 0..40 {
            app.update(Msg::ScrollList("app_launcher", 1));
        }
        assert_eq!(sel(&app, LAUNCHER_LIST), (0, 10));
        // A key brings the selection back into view.
        app.on_key("app_launcher", KeyPress::Down);
        assert_eq!(sel(&app, LAUNCHER_LIST), (1, 1));
    }

    #[test]
    fn selection_resets_on_query_and_open() {
        let mut app = app_with(17, 0);
        for _ in 0..9 {
            app.on_key("app_launcher", KeyPress::Down);
        }
        assert_eq!(sel(&app, LAUNCHER_LIST), (9, 3));
        app.update(Msg::Input("launcher", "fi".into()));
        assert_eq!(sel(&app, LAUNCHER_LIST), (0, 0));
        assert_eq!(app.st.launcher_query, "fi");

        for _ in 0..9 {
            app.on_key("app_launcher", KeyPress::Down);
        }
        app.set_open("calendar", true);
        app.set_open("app_launcher", true);
        assert_eq!(sel(&app, LAUNCHER_LIST), (0, 0));
    }

    /// `n` wallpapers in rows of 3 (the last one shorter), `active` marked.
    fn wallpapers(app: &mut ShellApp, n: usize, active: Option<usize>) {
        let cells: Vec<Value> = (0..n)
            .map(|i| json!({"index": i, "name": format!("w{i}"), "thumb": "", "active": Some(i) == active}))
            .collect();
        let rows: Vec<Value> = cells.chunks(3).map(|c| Value::Array(c.to_vec())).collect();
        app.st
            .topics
            .insert("wallpapers", json!({"dir": "/tmp", "rows": rows}));
    }

    #[test]
    fn wallpaper_grid_starts_at_active_and_clamps() {
        let mut app = ShellApp::new();
        assert_eq!(WALLPAPER_GRID.visible, 3);
        // No rows yet: keys do nothing.
        app.on_key("wallpapers", KeyPress::Down);
        assert_eq!(wallpaper_cursor(&app.st), (0, 0, 0));
        assert!(!app.st.ui.contains_key(WALLPAPER_GRID.sel));

        // 14 wallpapers: rows of 3, 3, 3, 3, 2. Active #10 = row 3, col 1,
        // scrolled so it is the last visible row.
        wallpapers(&mut app, 14, Some(10));
        assert_eq!(wallpaper_cursor(&app.st), (3, 1, 1));
        assert_eq!(
            app.wallpaper_command().unwrap().join(" "),
            "wallpaper set 10"
        );

        app.on_key("wallpapers", KeyPress::Right);
        assert_eq!(wallpaper_cursor(&app.st), (3, 2, 1));
        app.on_key("wallpapers", KeyPress::Right);
        assert_eq!(wallpaper_cursor(&app.st), (3, 2, 1));
        // Down to the shorter last row: the column clamps and it scrolls.
        app.on_key("wallpapers", KeyPress::Down);
        assert_eq!(wallpaper_cursor(&app.st), (4, 1, 2));
        assert_eq!(
            app.wallpaper_command().unwrap().join(" "),
            "wallpaper set 13"
        );
        app.on_key("wallpapers", KeyPress::Down);
        assert_eq!(wallpaper_cursor(&app.st), (4, 1, 2));
        for _ in 0..5 {
            app.on_key("wallpapers", KeyPress::Left);
        }
        assert_eq!(wallpaper_cursor(&app.st), (4, 0, 2));
        // Up past the viewport top scrolls back.
        for _ in 0..3 {
            app.on_key("wallpapers", KeyPress::Up);
        }
        assert_eq!(wallpaper_cursor(&app.st), (1, 0, 1));
        for _ in 0..5 {
            app.on_key("wallpapers", KeyPress::Up);
        }
        assert_eq!(wallpaper_cursor(&app.st), (0, 0, 0));
        assert_eq!(
            app.wallpaper_command().unwrap().join(" "),
            "wallpaper set 0"
        );

        // Reopening starts again at the active one: `before_open` drops the
        // window's ui keys (not called here, it rescans the wallpapers dir).
        for k in [WALLPAPER_GRID.sel, WALLPAPER_GRID.top, WALLPAPER_COL] {
            assert!(k.starts_with(WALLPAPER_GRID.window));
        }
        app.st.ui.retain(|k, _| !k.starts_with("wallpapers"));
        assert_eq!(wallpaper_cursor(&app.st), (3, 1, 1));
    }

    #[test]
    fn wallpaper_grid_follows_topic_and_wheel() {
        // The rows arrive after the picker opens (refresh runs in a thread).
        let mut app = ShellApp::new();
        assert_eq!(wallpaper_cursor(&app.st), (0, 0, 0));
        wallpapers(&mut app, 5, Some(4));
        assert_eq!(wallpaper_cursor(&app.st), (1, 1, 0));
        // No active wallpaper: the first one.
        wallpapers(&mut app, 5, None);
        assert_eq!(wallpaper_cursor(&app.st), (0, 0, 0));

        // The wheel scrolls without moving the selection; a key brings it back.
        let mut app = ShellApp::new();
        wallpapers(&mut app, 14, Some(1));
        app.update(Msg::ScrollList("wallpapers", 1));
        app.update(Msg::ScrollList("wallpapers", 1));
        app.update(Msg::ScrollList("wallpapers", 1));
        assert_eq!(wallpaper_cursor(&app.st), (0, 1, 2));
        app.on_key("wallpapers", KeyPress::Right);
        assert_eq!(wallpaper_cursor(&app.st), (0, 2, 0));

        // The grid shrinking under the selection clamps it.
        app.on_key("wallpapers", KeyPress::Down);
        app.on_key("wallpapers", KeyPress::Down);
        assert_eq!(wallpaper_cursor(&app.st), (2, 2, 0));
        wallpapers(&mut app, 4, None);
        assert_eq!(wallpaper_cursor(&app.st), (1, 0, 0));
        assert_eq!(
            app.wallpaper_command().unwrap().join(" "),
            "wallpaper set 3"
        );

        // Escape closes it (Enter is not pressed here: it would run
        // `wallpaper set` for real).
        app.st.open.insert("wallpapers");
        app.on_key("wallpapers", KeyPress::Escape);
        assert!(!app.st.open.contains("wallpapers"));
    }

    #[test]
    fn tray_chevron_toggles_popup_and_hides_without_items() {
        let mut app = ShellApp::new();
        app.bar_open = true;
        assert!(tray::bar(&app.st, false).is_none());
        let item = json!({"items": [{"id": "a", "service": ":1.5", "path": "/I", "title": "A",
            "status": "Active", "icon": {"name": "a"}}]});
        app.on_topic("tray", &item);
        assert!(tray::bar(&app.st, false).is_some());
        app.update(Msg::Toggle(tray::POPUP));
        assert!(app.windows().iter().any(|w| w.name == tray::POPUP));
        app.on_outside_click(tray::POPUP);
        assert!(!app.st.open.contains(tray::POPUP));
        app.update(Msg::Toggle(tray::POPUP));
        // Passive-only or empty tray: no chevron and the popup closes.
        let passive = json!({"items": [{"id": "a", "service": ":1.5", "path": "/I", "title": "A",
            "status": "Passive", "icon": {}}]});
        app.on_topic("tray", &passive);
        assert!(!app.st.open.contains(tray::POPUP));
        assert!(tray::bar(&app.st, true).is_none());
        // Emptied while open: it closes, going back into the bar.
        app.on_topic("tray", &item);
        app.update(Msg::Toggle(tray::POPUP));
        app.take_effects();
        app.on_topic("tray", &json!({"items": []}));
        assert!(!app.st.open.contains(tray::POPUP));
        let fx = app.take_effects();
        assert!(fx.iter().any(|e| matches!(e, Effect::Transition { window, .. } if window == tray::POPUP)));
    }

    #[test]
    fn enter_uses_the_selected_row() {
        let mut app = app_with(17, 3);
        let cmd = |app: &ShellApp, f| app.submit_command(f).unwrap().join(" ");
        assert_eq!(cmd(&app, "launcher"), "apps launch app0.desktop");
        app.on_key("app_launcher", KeyPress::Down);
        app.on_key("app_launcher", KeyPress::Down);
        assert_eq!(cmd(&app, "launcher"), "apps launch app2.desktop");

        assert_eq!(cmd(&app, "clipboard"), "clipboard copy 100");
        app.on_key("clipboard", KeyPress::Down);
        assert_eq!(cmd(&app, "clipboard"), "clipboard copy 101");
        for _ in 0..5 {
            app.on_key("clipboard", KeyPress::Down);
        }
        assert_eq!(cmd(&app, "clipboard"), "clipboard copy 102");

        let empty = ShellApp::new();
        assert_eq!(cmd(&empty, "launcher"), "apps launch-first");
        assert_eq!(cmd(&empty, "clipboard"), "clipboard copy-first");
        assert_eq!(empty.submit_command("other"), None);
    }

    /// Bounding box (x0, y0, x1, y1) of what `window` paints on a 1600x1000
    /// screen.
    fn painted(app: &ShellApp, window: &str) -> (u32, u32, u32, u32) {
        let screen = Screen { width: 1600, height: 1000 };
        let el = App::view(app, window, screen);
        let pm = crate::ui::render_pixmap_scaled(el, 1600, 1000, Default::default()).unwrap();
        let (mut x0, mut y0, mut x1, mut y1) = (u32::MAX, u32::MAX, 0, 0);
        for (i, px) in pm.data().chunks_exact(4).enumerate() {
            if px[3] > 200 {
                let (x, y) = (i as u32 % 1600, i as u32 / 1600);
                x0 = x0.min(x);
                y0 = y0.min(y);
                x1 = x1.max(x);
                y1 = y1.max(y);
            }
        }
        assert!(x0 <= x1, "{window} painted nothing");
        (x0, y0, x1, y1)
    }

    #[test]
    fn osd_and_toasts_go_where_ajustes_says() {
        let mut app = ShellApp::new();
        app.st.topics.insert("volume", json!({"icon": "\u{f057e}", "level": 40, "muted": false}));
        app.st.topics.insert(
            "notifications",
            json!({"popups": [{"id": 1, "app_name": "Prueba", "summary": "Aviso", "body": "Texto"}]}),
        );
        let with = |key: &str, value: &str| {
            let mut s = cfg::Settings::builtin();
            s.set(key, Val::Str(value.into())).unwrap();
            cfg::install(s);
        };
        let center = |b: (u32, u32, u32, u32)| ((b.0 + b.2) / 2, (b.1 + b.3) / 2);

        // OSD: the style's place is the right edge, centered.
        with("notifications.osd_position", "auto");
        let (x, y) = center(painted(&app, "osd"));
        assert!(x > 1300 && (400..600).contains(&y), "auto at {x},{y}");
        with("notifications.osd_position", "left");
        let (x, y) = center(painted(&app, "osd"));
        assert!(x < 300 && (400..600).contains(&y), "left at {x},{y}");
        with("notifications.osd_position", "bottom");
        let (x, y) = center(painted(&app, "osd"));
        assert!((700..900).contains(&x) && y > 700, "bottom at {x},{y}");

        // Toasts in each corner.
        for (pos, right, bottom) in
            [("top-left", false, false), ("top-right", true, false), ("bottom-left", false, true), ("bottom-right", true, true)]
        {
            with("notifications.position", pos);
            let (x, y) = center(painted(&app, "notifications_popup"));
            assert_eq!((x > 800, y > 500), (right, bottom), "{pos} at {x},{y}");
        }
        with("notifications.position", "top");
        let (x, y) = center(painted(&app, "notifications_popup"));
        assert!((600..1000).contains(&x) && y < 300, "top at {x},{y}");
        cfg::install(cfg::Settings::builtin());
    }
}
