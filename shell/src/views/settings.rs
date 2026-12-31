//! Settings panel (Ajustes): a dialog centered on the monitor with the
//! pointer, categories on the left, the selected category on the right and a
//! search box on top that filters settings across every category.
//!
//! Values live in `crate::settings` (UI thread store); every control sends
//! `Msg::Setting(key, value)` and the app saves and applies it at once.

use std::cell::RefCell;

use super::{BarPos, Msg, State};
use super::settings_p2 as p2;
use crate::settings::{self as cfg, tr, Settings, Val};
use crate::services::{gnome, machine};
use crate::session::Wm;
use crate::theme as t;
use crate::ui::icons as ic;
use super::settings_access as sa;
use super::settings_dock as sd;
use super::settings_monitors as smo;
use super::settings_rec as sr;
use super::settings_look as look;
use super::settings_rules as rules;
use super::settings_themes as st;
use super::settings_ws as ws;
use super::settings_notch as sn;
use super::settings_other as so;
use crate::ui::{self, tween, Align, Color, Edges, Element, Ellipsize, FontWeight, Kind, Radius, Screen, Shows, Style};

pub const WINDOW: &str = "settings";
/// `State::ui` key of the selected category (index into `SECTIONS`).
pub const SECTION_KEY: &str = "settings_section";
/// `Msg::Input` fields.
pub const SEARCH: &str = "settings_search";
/// View-transition names: the page that slides and the sidebar highlight.
pub const PAGE: &str = "settings-page";
const NAV_HIGHLIGHT: &str = "settings-nav-hl";
pub const CLOCK_INPUT: &str = "settings_clock";
/// The custom accent's hex field.
pub const ACCENT_INPUT: &str = "settings_accent_hex";

const WIDTH: f32 = 900.0;
const HEIGHT: f32 = 656.0;
/// Room for the longest category, bold, with 12 px after it: the
/// selection's round end showed cut on «Animaciones y efectos» at 236.
const SIDEBAR: f32 = 240.0;
/// The sidebar with its icons only: the 22 px icon, its 12 px each side
/// and the column's padding (16 left, 12 right).
const SIDEBAR_ICONS: f32 = 16.0 + 12.0 + 22.0 + 12.0 + 12.0;
/// Above and under a category's name, and between two: all of them fit in
/// `HEIGHT`, the last one too.
const NAV_PAD: f32 = 7.0;
const NAV_GAP: f32 = 2.0;
/// What a row card spends around its contents: the page's padding (16
/// right, 8 left), the list's 6 px for the scroll indicator and the
/// card's own 16 px each side.
const ROW_PAD: f32 = (16.0 + 8.0) + 6.0 + 2.0 * 16.0;
/// Least room a row needs: the widest hand-made control (Cada cuánto's
/// presets, 322 px in English with the pildora style) and a few px more.
/// A panel that leaves less next to the full sidebar keeps only its icons
/// (a 1.25 scale on a turned monitor: 615 px).
const ROW_MIN: f32 = 330.0;
/// Smallest panel when the monitor is tiny (or the scale huge).
const MIN_WIDTH: f32 = 480.0;
const MIN_HEIGHT: f32 = 320.0;
/// Least room a row leaves its label and hint before the control goes
/// under them.
const TEXT_MIN: f32 = 160.0;

const ICON_SEARCH: &str = "\u{f002}";
const ICON_CLOSE: &str = "\u{f0156}";
const ICON_RESET: &str = "\u{f0450}";
const ICON_MINUS: &str = "\u{f0374}";
const ICON_PLUS: &str = "\u{f0415}";
const ICON_CHECK: &str = "\u{f012c}";
/// Default launcher glyph of the bar (no avatar).
const ICON_ARCH: &str = "\u{f327}";

// ---------------------------------------------------------------- view-local state

#[derive(Default)]
struct UiState {
    query: String,
    /// Text of the free clock field while it is not a valid format.
    clock_draft: Option<String>,
    /// Text of the hex field while it is not a color yet.
    accent_draft: Option<String>,
}

thread_local! {
    static UI: RefCell<UiState> = RefCell::new(UiState::default());
}

/// Fresh search and clock field when the panel opens.
pub fn reset_ui() {
    st::reset_ui();
    sn::reset_ui();
    rules::reset_ui();
    UI.with(|u| *u.borrow_mut() = UiState::default());
}

pub fn set_query(q: String) {
    UI.with(|u| u.borrow_mut().query = q);
}

pub fn query() -> String {
    UI.with(|u| u.borrow().query.clone())
}

pub fn set_clock_draft(d: Option<String>) {
    UI.with(|u| u.borrow_mut().clock_draft = d);
}

fn clock_draft() -> Option<String> {
    UI.with(|u| u.borrow().clock_draft.clone())
}

pub fn set_accent_draft(d: Option<String>) {
    UI.with(|u| u.borrow_mut().accent_draft = d);
}

fn accent_draft() -> Option<String> {
    UI.with(|u| u.borrow().accent_draft.clone())
}

// ---------------------------------------------------------------- catalog

pub struct Section {
    /// `crate::settings` section, for the reset button.
    pub id: &'static str,
    es: &'static str,
    en: &'static str,
    icon: &'static str,
}

impl Section {
    pub fn title(&self) -> &'static str {
        tr(self.es, self.en)
    }
    /// The bar's is the bar where it is, `at` that edge.
    pub(super) fn icon(&self, at: BarPos) -> &'static str {
        match at {
            _ if self.id != "bar" => self.icon,
            BarPos::Top => ic::BAR_TOP,
            BarPos::Left => ic::BAR_LEFT,
            BarPos::Right => ic::BAR_RIGHT,
            BarPos::Bottom => ic::BAR_BOTTOM,
        }
    }
    /// Its name in both languages.
    #[cfg(test)]
    pub fn titles(&self) -> [&'static str; 2] {
        [self.es, self.en]
    }
}

use super::settings_p3 as p3;

pub const SECTIONS: &[Section] = &[
    Section { id: "bar", es: "Barra", en: "Bar", icon: ic::BAR_LEFT },
    Section { id: "workspaces", es: "Workspaces", en: "Workspaces", icon: ic::WORKSPACES },
    Section { id: "animations", es: "Animaciones y efectos", en: "Animations & effects", icon: ic::ANIMATIONS },
    Section { id: "display", es: "Pantalla", en: "Display", icon: ic::DISPLAY },
    Section { id: "network", es: "Red", en: "Network", icon: ic::WIFI },
    Section { id: "bluetooth", es: "Bluetooth", en: "Bluetooth", icon: ic::BLUETOOTH },
    Section { id: "sound", es: "Sonido", en: "Sound", icon: ic::VOLUME },
    Section { id: "notifications", es: "Notificaciones", en: "Notifications", icon: ic::BELL },
    Section { id: "keyboard", es: "Teclado y touchpad", en: "Keyboard & touchpad", icon: ic::KEYBOARD },
    Section { id: "power", es: "Energía", en: "Power", icon: ic::ENERGY },
    Section { id: "wallpaper", es: "Fondos", en: "Wallpapers", icon: ic::WALLPAPERS },
    Section { id: "other", es: "Otros", en: "Other", icon: ic::OTHER },
    Section { id: "general", es: "General", en: "General", icon: ic::SETTINGS },
    Section { id: "notch", es: "Barra superior", en: "Top bar", icon: ic::BAR_TOP },
    Section { id: "windows", es: "Ventanas", en: "Windows", icon: ic::WINDOWS },
    Section { id: "dock", es: "Dock", en: "Dock", icon: ic::DOCK },
    Section { id: sr::ID, es: "Grabadora", en: "Recorder", icon: ic::RECORDER },
    Section { id: st::ID, es: "Temas", en: "Themes", icon: super::notch::kit::g::PALETTE },
];

/// The sections as the list shows them: the top bar beside the bar and the
/// windows beside the workspaces (they are the last in `SECTIONS`, so the
/// others keep their index), the dock, if there is one, beside the bar, and
/// the recorder after the wallpapers.
/// With the notch the bar is one and so is its page.
fn nav_order() -> impl Iterator<Item = (usize, &'static Section)> {
    let notch = (!super::notch::on()).then_some(NOTCH);
    let windows = gnome::offers("aspecto").then_some(WINDOWS);
    let dock = crate::services::dock::known().then_some(sd::PAGE);
    // It is the notch's look that they are of.
    let themes = super::notch::on().then_some(THEMES);
    let all = std::iter::once(0).chain(notch).chain(dock).chain(themes).chain([1]).chain(windows).chain(2..OTHER).chain([sr::PAGE]).chain(OTHER..NOTCH);
    all.map(|i| (i, &SECTIONS[i])).filter(|(_, s)| !machine::no_page(s.id))
}
const NOTCH: usize = SECTIONS.len() - 5;
const WINDOWS: usize = SECTIONS.len() - 4;
const THEMES: usize = SECTIONS.len() - 1;
const OTHER: usize = 11;

/// Where a section is in that list.
pub fn nav_place(section: usize) -> usize {
    nav_order().position(|(i, _)| i == section).unwrap_or(0)
}

// ---------------------------------------------------------------- the page of the one bar

/// The rows of a page in groups: their name, and the ids.
pub type Group = ((&'static str, &'static str), &'static [&'static str]);

/// Barra beside the notch: what `bar.*` and `notch.*` have for the bar, each
/// thing once, whatever its side. `one_bar` says which ones do something.
const BAR_PAGE: &[Group] = &[
    (("", ""), &["position", "notch_place", "notch_tuck", "notch_outline", "size", "opacity", "gap", "autohide", "notch_on"]),
    (
        ("Piezas", "Pieces"),
        &[
            "notch_pieces", "order", "mod_avatar", "mod_workspaces", "mod_clock", "mod_media", "mod_tray", "mod_tools", "mod_indicators",
            "mod_battery", "battery_percent", "mod_power", "notch_media", "notch_scroll", "notch_weather", "notch_claude", "notch_vpn", "notch_updates", "notch_photo", "notch_launcher", "notch_tray",
        ],
    ),
    (("Reloj", "Clock"), &["clock_hours", "clock_seconds", "clock_date", "clock_format"]),
    (("Avatar", "Avatar"), &["avatar"]),
];
/// Otros, with what the notch has that is not of the bar.
const OTHER_PAGE: &[Group] = &[
    (("Capturas", "Screenshots"), &["shot_watermark", "shot_folder", "shot_name"]),
    (("Reloj y clima", "Clock and weather"), &["notch_focus", "notch_break", "notch_timer", "weather_city"]),
    (("Apps", "Apps"), &["notch_search", "player", "terminal", "notes_folder", "clipboard"]),
];

fn groups(section: usize) -> Option<&'static [Group]> {
    match SECTIONS[section].id {
        _ if !super::notch::on() => None,
        "bar" => Some(BAR_PAGE),
        "other" => Some(OTHER_PAGE),
        "dock" => Some(sd::GROUPS),
        sr::ID => Some(sr::GROUPS),
        "general" => Some(sa::GROUPS),
        st::ID => Some(st::GROUPS),
        _ => None,
    }
}

fn entry(id: &str) -> Option<&'static Entry> {
    ENTRIES.iter().find(|e| e.id == id)
}

/// The page a row is on, and its place there.
fn spot(e: &Entry) -> (usize, usize) {
    let other = ENTRIES.iter().find(|e| e.id == "shot_folder").map_or(0, |e| e.section);
    for page in [0, other, THEMES] {
        let mut ids = groups(page).into_iter().flatten().flat_map(|(_, ids)| *ids);
        if let Some(at) = ids.position(|id| *id == e.id) {
            return (page, at);
        }
    }
    (landing(e.section), 0)
}

/// Where a section is shown: the one of the top bar is Barra with the notch.
fn landing(section: usize) -> usize {
    if nav_order().any(|(i, _)| i == section) { section } else { 0 }
}

/// The one bar is made of the notch's pieces, or of the modules of `bar.*`.
pub(super) fn made_of_pieces(s: &Settings) -> bool {
    let pos = BarPos::parse(s.bar_position()).map_or(BarPos::Top, |p| p.shown_for(true));
    s.notch() && (s.top_bar() || (s.style() == t::ColorStyle::Nosbar && !pos.horizontal()))
}

/// Whether a row does something with the one bar as it is: on top it is the
/// notch's, on a side it takes the style chosen. None: it is not about that.
fn one_bar(id: &str, s: &Settings) -> Option<bool> {
    use t::ColorStyle::Pildora;
    let pos = BarPos::parse(s.bar_position()).map_or(BarPos::Top, |p| p.shown_for(true));
    let style = s.style();
    let pieces = made_of_pieces(s);
    Some(match id {
        // The shape of a side bar is only for the CLI and the presets.
        "style" => false,
        // Each is with another one: `stand_in`.
        "theme_auto" | "accent" | "accent_color" | "wall_accent" => false,
        "size" | "opacity" => !pieces,
        "ws_current" => pieces,
        "gap" | "order" => !pieces && style == Pildora,
        "mod_power" => !pieces && style != Pildora,
        "mod_battery" => !pieces && s.module("indicators"),
        "battery_percent" => !pieces && s.module("indicators") && s.module("battery"),
        "clock_date" => !pieces && pos.horizontal(),
        id if id.starts_with("mod_") => !pieces,
        "notch_launcher" => pieces && !s.launcher_photo(!pos.horizontal()),
        "notch_pieces" | "notch_weather" | "notch_claude" | "notch_photo" | "notch_media" | "notch_scroll" | "notch_vpn" | "notch_place" | "notch_outline" => pieces,
        "notch_tuck" => pieces && s.notch_sym(),
        "notch_updates" => s.updates_piece(),
        "notch_tray" => pieces || style == Pildora,
        // There it is always on.
        "notch_on" => !crate::session::full(),
        _ => return None,
    })
}

/// The row that has what this one had, with the notch.
fn stand_in(e: &'static Entry) -> &'static Entry {
    let to = match e.id {
        "theme_auto" => "theme",
        "accent" | "accent_color" | "wall_accent" => "notch_accent",
        _ => return e,
    };
    entry(to).unwrap_or(e)
}

/// The keys a row of the bar's page writes.
pub(super) fn keys(e: &Entry) -> Vec<&'static str> {
    let custom: &[&str] = match e.id {
        "position" => &["bar.position"],
        "theme" => &["bar.theme", "bar.theme_auto"],
        "theme_light" => &["bar.theme_light"],
        "theme_dark" => &["bar.theme_dark"],
        "opacity" => &["bar.opacity"],
        "order" => &["bar.order"],
        "clock_hours" => &["bar.clock_hours"],
        "clock_seconds" => &["bar.clock_seconds"],
        "clock_format" => &["bar.clock_format"],
        "avatar" => &["bar.avatar"],
        "ws_style" => &["workspaces.style"],
        "ws_icon_style" => &["workspaces.icon_style"],
        "ws_current" => &["workspaces.current"],
        "notch_pieces" => &["notch.order", "notch.hidden"],
        "notch_accent" => &["notch.accent", "notch.palette_accent"],
        "notch_outline" => &["notch.outline"],
        "notch_launcher" => &["notch.launcher_icon"],
        "notch_tray" => &["notch.tray_hidden", "notch.tray_order"],
        "notch_search" => &["notch.web_search"],
        "notch_focus" => &["notch.focus_min"],
        "notch_break" => &["notch.break_min"],
        "notch_timer" => &["notch.timer_min"],
        "notes_folder" => &["notes.folder"],
        "a11y_text" => &["accessibility.text"],
        "a11y_contrast" => &["accessibility.contrast"],
        "anim_reduced" => &["animations.reduced"],
        id if id.starts_with("rec_") => sr::keys(id),
        _ => &[],
    };
    match &e.ctl {
        Ctl::Switch(k) | Ctl::Select(k, _) | Ctl::Stepper(k) | Ctl::Slider(k, ..) | Ctl::Text(k, _) if custom.is_empty() => vec![k],
        _ => custom.to_vec(),
    }
}

/// «Restablecer» of a page. Barra beside the notch gives back the rows it
/// shows: the file is also the other sessions', and what it has for them stays.
/// So does light or dark, which is all of GNOME's.
pub fn reset(section: &str, s: &mut Settings) -> Result<(), String> {
    let page = SECTIONS.iter().position(|p| p.id == section);
    if page != Some(0) || !super::notch::on() {
        let was = s.clone();
        s.reset(section)?;
        // What this desktop has no row for is only the others'.
        let no_row = |e: &&Entry| {
            of_the_desktop(e.id)
                || s.notch() && (matches!(e.id, "n_position" | "n_osd_position" | "n_group") || one_bar(e.id, s) == Some(false))
        };
        let theirs = ENTRIES.iter().filter(|e| Some(e.section) == page).filter(no_row).flat_map(keys);
        // Nor what is on another page, or in a window of its own, nor the rules
        // of the apps: somebody made them one by one, and each has its undo.
        let elsewhere = ENTRIES.iter().filter(|e| Some(e.section) != page).flat_map(keys).chain([sr::ELSEWHERE, crate::services::rules::KEY]);
        let elsewhere = elsewhere.filter(|k| page.is_some() && cfg::def(k).is_some_and(|d| d.section() == section));
        for k in theirs.chain(elsewhere).filter(|k| was.is_user_set(k)).collect::<Vec<_>>() {
            s.set(k, was.get(k))?;
        }
        if page == Some(sa::PAGE) {
            sa::KEYS.iter().for_each(|k| s.unset(k));
        }
        if page == Some(sr::PAGE) {
            // The sounds it takes are kept with the captures.
            ENTRIES.iter().filter(|e| e.section == sr::PAGE).flat_map(keys).for_each(|k| s.unset(k));
        }
    }
    let Some(groups) = page.and_then(groups) else { return Ok(()) };
    let rows = groups.iter().flat_map(|(_, ids)| *ids).filter_map(|id| entry(id));
    let keys: Vec<_> = rows.filter(|e| !["notch_on", "theme"].contains(&e.id) && applies(e, s)).flat_map(keys).collect();
    keys.into_iter().for_each(|k| s.unset(k));
    Ok(())
}

/// How a setting is edited. Most take their bounds and options from the
/// key's `crate::settings::Def`; `Custom` builds anything else.
pub enum Ctl {
    /// Bool key: toggle switch.
    Switch(&'static str),
    /// Choice key: pill of buttons (value, Spanish, English).
    Select(&'static str, &'static [(&'static str, &'static str, &'static str)]),
    /// Int key: − value + (bounds from the Def).
    Stepper(&'static str),
    /// Float key: slider over the Def's range, rounded to `step`, shown with `unit`.
    Slider(&'static str, f64, &'static str),
    /// Text key: single-line field (`Msg::Input(key, text)` saves it live).
    Text(&'static str, &'static str),
    Custom(fn(&State, &Settings) -> Element<Msg>),
}

pub struct Entry {
    pub id: &'static str,
    /// Index into `SECTIONS`.
    pub section: usize,
    es: &'static str,
    en: &'static str,
    hint_es: &'static str,
    hint_en: &'static str,
    /// Extra search words (both languages).
    keywords: &'static str,
    pub ctl: Ctl,
    /// The control goes below the label, full width.
    wide: bool,
}

/// One settings row. Keep `ENTRIES` grouped by section.
#[allow(clippy::too_many_arguments)]
pub const fn e(
    id: &'static str,
    section: usize,
    es: &'static str,
    en: &'static str,
    hint_es: &'static str,
    hint_en: &'static str,
    keywords: &'static str,
    ctl: Ctl,
) -> Entry {
    Entry { id, section, es, en, hint_es, hint_en, keywords, ctl, wide: false }
}

/// The control under the label, full width (grids, lists).
pub const fn wide(entry: Entry) -> Entry {
    Entry { wide: true, ..entry }
}

const SIZE_OPTS: &[(&str, &str, &str)] = &[("compact", "Compacta", "Compact"), ("normal", "Normal", "Normal"), ("big", "Grande", "Large")];

pub const ENTRIES: &[Entry] = &[
    e("position", 0, "Posición", "Position", "Izquierda, arriba, derecha o abajo (las dos últimas con Píldora)", "Left, top, right or bottom (the last two with Pill)", "lado side vertical horizontal",
        Ctl::Custom(position_control)),
    e("size", 0, "Tamaño", "Size", "Compacta, normal o grande", "Compact, normal or large", "altura ancho grosor height width",
        Ctl::Select("bar.size", SIZE_OPTS)),
    e("theme", 0, "Modo", "Mode", "Claro u oscuro; las apps GTK lo siguen", "Light or dark; GTK apps follow it", "tema theme modo oscuro claro dark light color-scheme gtk",
        Ctl::Select("bar.theme", &[("dark", "Oscuro", "Dark"), ("light", "Claro", "Light")])),
    e("theme_auto", 0, "Tema automático", "Automatic theme", "Claro de día y oscuro de noche, por horario o con el sol del clima", "Light by day and dark by night, on a schedule or from sunrise to sunset in the weather city", "tema theme automático automatic horario schedule atardecer sunset amanecer sunrise sol sun noche night día day",
        Ctl::Select("bar.theme_auto", &[("off", "Apagado", "Off"), ("schedule", "Horario", "Schedule"), ("sun", "Con el sol", "Sunset to sunrise")])),
    e("theme_light", 0, "Claro desde", "Light from", "Hora en que cambia a claro", "When it switches to light", "tema theme automático automatic horario schedule claro light hora time",
        Ctl::Custom(p2::theme_light_control)),
    e("theme_dark", 0, "Oscuro desde", "Dark from", "Hora en que cambia a oscuro", "When it switches to dark", "tema theme automático automatic horario schedule oscuro dark hora time",
        Ctl::Custom(p2::theme_dark_control)),
    e("style", 0, "Estilo", "Style", "Aylur, Midnight (solo en oscuro) o Píldora; kitty, GTK e i3 lo siguen", "Aylur, Midnight (dark only) or Pill; kitty, GTK and i3 follow it", "midnight discord pildora píldora pill paleta palette colores colors tema theme",
        Ctl::Select("bar.style", &[("nosbar", "Nosbar", "Nosbar"), ("aylur", "Aylur", "Aylur"), ("midnight", "Midnight", "Midnight"), ("pildora", "Píldora", "Pill")])),
    e("accent", 0, "Color de acento", "Accent color", "En la barra y sus popups", "In the bar and its popups", "color colour azul blue",
        Ctl::Custom(|_, s| swatches(&s.accent()))),
    e("accent_color", 0, "Color propio", "Custom color", "En hexadecimal, como #ff8fab", "In hex, like #ff8fab", "color colour acento accent propio custom hex hexadecimal rgb",
        Ctl::Custom(accent_hex_control)),
    e("opacity", 0, "Opacidad", "Opacity", "Del fondo de la barra; con compositor se ve lo de atrás", "Of the bar's background; with a compositor what is behind shows through", "transparencia transparency opacidad opacity fondo background alpha",
        Ctl::Custom(opacity_control)),
    e("gap", 0, "Separación del borde", "Gap from the edge", "Píldora: espacio entre la barra y la orilla de la pantalla", "Pill: space between the bar and the screen's edge", "separación gap margen margin borde edge orilla flotante floating pildora píldora pill",
        Ctl::Stepper("bar.gap")),
    e("autohide", 0, "Ocultar en pantalla completa", "Hide in full screen", "Se quita si la ventana enfocada está en pantalla completa", "Steps aside while the focused window is fullscreen", "auto ocultar autohide fullscreen",
        Ctl::Switch("bar.autohide")),
    e("mod_avatar", 0, "Avatar", "Avatar", "Botón del panel", "Panel button", "módulo module avatar foto picture perfil profile", Ctl::Switch("bar.show_avatar")),
    e("mod_workspaces", 0, "Workspaces", "Workspaces", "Módulo de la barra", "Bar module", "módulo module workspaces escritorios", Ctl::Switch("bar.workspaces")),
    e("mod_clock", 0, "Reloj", "Clock", "Módulo de la barra", "Bar module", "módulo module hora time", Ctl::Switch("bar.clock")),
    e("mod_media", 0, "Reproductor", "Media", "Controles de música", "Music controls", "módulo module música music spotify player", Ctl::Switch("bar.media")),
    e("mod_tray", 0, "Bandeja", "Tray", "Íconos de las apps en segundo plano", "Background app icons", "módulo module tray systray", Ctl::Switch("bar.tray")),
    e("mod_tools", 0, "Herramientas", "Tools", "Portapapeles, pantalla, fondos y selector de color", "Clipboard, display, wallpapers and color picker", "módulo module tools clipboard wallpaper", Ctl::Switch("bar.tools")),
    e("mod_indicators", 0, "Indicadores", "Indicators", "Volumen, red, batería y notificaciones", "Volume, network, battery and notifications", "módulo module volumen wifi batería battery", Ctl::Switch("bar.indicators")),
    e("mod_battery", 0, "Batería", "Battery", "Junto a los indicadores", "With the indicators", "módulo module batería battery pila", Ctl::Switch("bar.battery")),
    // Self-explanatory: no hint line.
    e("battery_percent", 0, "Porcentaje de batería", "Battery percentage", "", "", "batería battery porcentaje percentage número number indicadores indicators", Ctl::Switch("bar.battery_percent")),
    e("mod_power", 0, "Apagar", "Power", "", "", "módulo module apagar power menú menu sesión session", Ctl::Switch("bar.power")),
    wide(e("order", 0, "Orden de los módulos", "Module order", "Píldora: hasta los workspaces van al inicio, la hora al centro y lo demás al final", "Pill: up to the workspaces at the start, the time in the middle, the rest at the end", "orden order módulos modules mover move acomodar arrange pildora píldora pill",
        Ctl::Custom(sn::modules))),
    e("clock_hours", 0, "Horas del reloj", "Clock hours", "Del formato predeterminado; automático según el estilo", "Of the default format; automatic follows the style", "reloj clock hora time 12 24 am pm formato format",
        Ctl::Custom(clock_hours_control)),
    e("clock_seconds", 0, "Segundos en el reloj", "Clock seconds", "En el formato predeterminado", "In the default format", "reloj clock hora time segundos seconds",
        Ctl::Custom(clock_seconds_control)),
    e("clock_date", 0, "Fecha en el reloj", "Clock date", "Junto a la hora en la barra horizontal", "Beside the time in the horizontal bar", "reloj clock fecha date día day panel",
        Ctl::Select("bar.clock_date", &[("auto", "Automática", "Automatic"), ("on", "Sí", "Yes"), ("off", "No", "No")])),
    wide(e("clock_format", 0, "Formato del reloj", "Clock format", "Elige uno o escribe tu formato strftime", "Pick one or type a strftime format", "hora 12 24 am pm strftime time",
        Ctl::Custom(clock_control))),
    wide(e("avatar", 0, "Imagen del avatar", "Avatar picture", "Imágenes de ~/Pictures", "Images from ~/Pictures", "foto imagen picture photo perfil profile",
        Ctl::Custom(avatar_control))),
    e("ws_count", 1, "Cantidad", "Count", "Workspaces que muestra la barra (1 a 10)", "Workspaces shown in the bar (1 to 10)", "número number escritorios", Ctl::Stepper("workspaces.count")),
    e("ws_empty", 1, "Workspaces vacíos", "Empty workspaces", "", "", "mostrar show ocultar hide sin ventanas ocupados occupied escritorios", Ctl::Switch("workspaces.empty")),
    e("ws_style", 1, "Indicadores", "Indicators", "", "", "íconos de apps app icons aplicaciones círculos circles puntos dots números numbers kanji japonés japanese glifos glyphs nerd font monocromo monochrome estilo style",
        Ctl::Custom(ws::style)),
    e("ws_icon_style", 1, "Estilo de íconos", "Icon style", "A color, en gris como la barra o con glifos de Nerd Font", "In color, gray like the bar or as Nerd Font glyphs", "íconos icons apps color gris grey gray monocromo monochrome nerd font glifos glyphs",
        Ctl::Custom(ws::icon_style)),
    wide(e("ws_current", 1, "Workspace actual", "Current workspace", "", "", "activo active fantasma ghost resaltado filled acento accent línea line indicador indicator marca mark",
        Ctl::Custom(ws::current))),
    e("ws_wheel", 1, "Rueda del mouse", "Mouse wheel", "", "", "scroll rueda wheel touchpad cambiar switch barra bar", Ctl::Switch("workspaces.wheel")),
    e("ws_gestures", 1, "Gestos de 3 dedos", "3-finger gestures", "Desliza en el touchpad para cambiar de workspace", "Swipe on the touchpad to switch workspaces", "touchpad swipe deslizar", Ctl::Switch("workspaces.gestures")),
    e("ws_sensitivity", 1, "Sensibilidad del gesto", "Gesture sensitivity", "Más alta, menos distancia", "Higher means a shorter swipe", "touchpad swipe distancia distance",
        Ctl::Slider("workspaces.gesture_sensitivity", 0.1, "×")),
    e("ws_skip_empty", 1, "Saltar workspaces vacíos", "Skip empty workspaces", "El gesto va al siguiente con ventanas; después del último, a uno nuevo", "Swipes go to the next one with windows; past the last, to a new one", "touchpad swipe gesto gesture deslizar vacíos empty ocupados occupied saltar skip",
        Ctl::Switch("workspaces.skip_empty")),
    e("ws_split", 1, "Repartir entre monitores", "Split between monitors", "", "", "monitor pantalla externa external dos two hyprland 1 5 6 10 independientes independent separados separate", Ctl::Switch("workspaces.split")),
    e("ws_primary", 1, "Todo en el monitor principal", "All on the primary monitor", "Si no, del 6 al 10 van al monitor externo", "Otherwise 6 to 10 go to the external monitor", "monitor pantalla externa external output", Ctl::Switch("workspaces.primary_only")),
    e("anim_enabled", 2, "Animaciones", "Animations", "Fade y deslizamiento: ~250 ms al entrar, ~150 al salir", "Fade and slide: ~250 ms in, ~150 out", "animación animation transiciones picom", Ctl::Switch("animations.enabled")),
    e("anim_speed", 2, "Velocidad", "Speed", "De las transiciones de la barra y sus ventanas", "Of the bar's and its windows' transitions", "animación animation velocidad speed rápido fast lento slow duración duration",
        Ctl::Select("animations.speed", &[("slow", "Lenta", "Slow"), ("normal", "Normal", "Normal"), ("fast", "Rápida", "Fast")])),
    e("anim_icons", 2, "Íconos", "Icons", "", "", "iconos animación animation icon mover move hover pasar puntero pointer mouse clic click quietos still distraer",
        Ctl::Select("animations.icons", &[("used", "Al usarlos", "When used"), ("hover", "También al pasar", "Also on hover"), ("still", "Quietos", "Still")])),
    e("anim_battery", 2, "Reducir con batería baja", "Reduce on low battery", "Sin animaciones abajo del 20 % sin cargar", "No animations below 20 % while discharging", "batería battery energía power ahorro", Ctl::Switch("animations.reduce_on_low_battery")),
    e("fx_blur", 2, "Blur", "Blur", "Desenfoque detrás de las ventanas transparentes", "Blur behind transparent windows", "picom desenfoque transparencia", Ctl::Switch("animations.blur")),
    e("fx_shadows", 2, "Sombras", "Shadows", "Sombras de las ventanas", "Window shadows", "picom sombra shadow", Ctl::Switch("animations.shadows")),
    e("fx_corners", 2, "Esquinas redondeadas", "Rounded corners", "Esquinas de las ventanas", "Window corners", "picom radio radius esquinas", Ctl::Switch("animations.corners")),
    wide(e("a11y_text", sa::PAGE, "Tamaño del texto", "Text size", "", "", "accesibilidad accessibility letra letras grande chico zoom escala scale font fuente leer read big bigger", Ctl::Custom(sa::text))),
    e("a11y_contrast", sa::PAGE, "Más contraste", "More contrast", "", "", "accesibilidad accessibility alto contraste high contrast colores colors ver see", Ctl::Custom(sa::contrast)),
    e("anim_reduced", sa::PAGE, "Menos movimiento", "Less motion", "", "", "accesibilidad accessibility movimiento reducido reduced motion animaciones animations mareo", Ctl::Custom(sa::motion)),
    // Pantalla, Red, Sonido (views/settings_p2.rs).
    wide(e("disp_outputs", 3, "Monitores", "Monitors", "Resolución, frecuencia y escala; se confirma en 10 s", "Resolution, refresh rate and scale; confirm within 10 s", "resolución resolution modo mode hz frecuencia refresh escala scale dpi xrandr monitor",
        Ctl::Custom(p2::outputs_control))),
    wide(e("disp_arrange", 3, "Acomodo", "Arrangement", "Arrastra los monitores para acomodarlos", "Drag the monitors to arrange them", "monitores externo external acomodar arrange arrastrar drag",
        Ctl::Custom(p2::arrange_control))),
    wide(e("disp_bar", 3, "Barra", "Bar", "", "", "monitores monitors pantallas displays screens todos all cada every principal main primary externo external dos two",
        Ctl::Custom(smo::bar))),
    wide(e("disp_dock", 3, "Dock", "Dock", "", "", "monitores monitors pantallas displays screens todos all cada every principal main primary externo external dos two",
        Ctl::Custom(smo::dock))),
    e("disp_brightness", 3, "Brillo", "Brightness", "Brillo de la pantalla", "Screen brightness", "brillo brightness luz backlight",
        Ctl::Custom(p2::brightness_control)),
    e("disp_night", 3, "Luz nocturna", "Night light", "Colores más cálidos, a mano o por horario", "Warmer colors, by hand or on a schedule", "luz nocturna night light redshift gamma cálido warm azul blue",
        Ctl::Custom(p2::night_control)),
    e("disp_night_temp", 3, "Temperatura", "Temperature", "Más baja, más cálida", "Lower is warmer", "luz nocturna night light kelvin temperatura temperature",
        Ctl::Slider("display.night_temp", 100.0, " K")),
    e("disp_night_start", 3, "Empieza", "Starts", "Hora de encender la luz nocturna", "When the night light turns on", "luz nocturna night light horario schedule hora time",
        Ctl::Custom(p2::night_start_control)),
    e("disp_night_end", 3, "Termina", "Ends", "Hora de apagarla", "When it turns off", "luz nocturna night light horario schedule hora time",
        Ctl::Custom(p2::night_end_control)),
    e("disp_screen_off", 3, "Apagar la pantalla", "Turn off the screen", "", "", "inactividad idle dpms apagar blank pantalla screen",
        Ctl::Custom(p2::screen_off_control)),
    e("disp_lock", 3, "Bloquear", "Lock", "", "", "inactividad idle bloqueo lock i3lock",
        Ctl::Custom(p2::lock_control)),
    wide(e("net_wifi", 4, "Wi-Fi", "Wi-Fi", "Redes cerca; la contraseña se pide aquí", "Networks in range; the password is asked here", "wifi red network inalámbrica wireless ssid contraseña password conectar connect",
        Ctl::Custom(p2::wifi_control))),
    wide(e("net_saved", 4, "Redes guardadas", "Saved networks", "Las que no están cerca", "The ones out of range", "wifi guardadas saved olvidar forget",
        Ctl::Custom(p2::saved_control))),
    wide(e("net_speed", 4, "Velocidad", "Speed", "Bajada y subida del último minuto", "Download and upload over the last minute", "velocidad speed tráfico traffic bajada download subida upload",
        Ctl::Custom(p2::speed_control))),
    wide(e("net_vpn", 4, "VPN", "VPN", "Conexiones VPN de NetworkManager", "NetworkManager VPN connections", "vpn wireguard openvpn networkmanager",
        Ctl::Custom(p2::vpn_control))),
    e("bt_adapter", 5, "Bluetooth", "Bluetooth", "Enciende o apaga el adaptador", "Turn the adapter on or off", "bluetooth adaptador adapter encender apagar on off radio",
        Ctl::Custom(p2::bt_adapter_control)),
    wide(e("bt_paired", 5, "Dispositivos emparejados", "Paired devices", "Conectar, desconectar u olvidar; con su batería si la reporta", "Connect, disconnect or forget; with their battery when it's reported", "bluetooth emparejados paired conectar connect desconectar disconnect olvidar forget batería battery audífonos headphones mouse teclado keyboard",
        Ctl::Custom(p2::bt_paired_control))),
    wide(e("bt_available", 5, "Dispositivos disponibles", "Available devices", "Los que están cerca y no se han emparejado", "Nearby devices that aren't paired yet", "bluetooth buscar scan escanear disponibles available cerca nearby emparejar pair nuevo new",
        Ctl::Custom(p2::bt_available_control))),
    wide(e("snd_output", 6, "Salida", "Output", "Dónde suena todo", "Where sound plays", "sonido sound audio salida output bocinas speakers audífonos headphones volumen volume",
        Ctl::Custom(p2::sound_output_control))),
    wide(e("snd_input", 6, "Entrada", "Input", "Micrófono", "Microphone", "sonido sound audio entrada input micrófono microphone mic",
        Ctl::Custom(p2::sound_input_control))),
    wide(e("snd_apps", 6, "Volumen por app", "Volume per app", "Apps que están sonando", "Apps playing sound", "sonido sound volumen volume app aplicación mezclador mixer",
        Ctl::Custom(p2::sound_apps_control))),
    e("snd_menu", 6, "Apps en el menú de sonido", "Apps in the sound menu", "", "", "sonido sound popup menú menu volumen volume app mezclador mixer",
        Ctl::Switch("sound.menu_apps")),
    e("snd_step", 6, "Paso de volumen", "Volume step", "Cuánto cambian las teclas de volumen", "How much the volume keys change it", "sonido sound volumen volume teclas keys paso step",
        Ctl::Stepper("sound.volume_step")),
    // Notificaciones, Teclado y touchpad, Energía (views/settings_p3.rs).
    e("n_dnd", 7, "No molestar", "Do not disturb", "Los avisos van directo al historial", "Notifications go straight to the history", "notificaciones notifications dnd silencio silence",
        Ctl::Custom(p3::c_dnd)),
    e("n_timeout", 7, "Duración del aviso", "Popup duration", "Segundos que se queda cada aviso", "Seconds each popup stays", "notificaciones notifications tiempo timeout segundos seconds",
        Ctl::Stepper("notifications.timeout")),
    e("n_schedule", 7, "No molestar por horario", "Scheduled do not disturb", "Todos los días en el horario de abajo", "Every day in the hours below", "dnd horario schedule noche night",
        Ctl::Switch("notifications.dnd_schedule")),
    e("n_hours", 7, "Horario", "Hours", "Si la hora final es menor, cruza la medianoche", "An earlier end hour crosses midnight", "dnd horario schedule horas hours",
        Ctl::Custom(p3::c_hours)),
    e("n_fullscreen", 7, "En pantalla completa", "In full screen", "No molestar mientras una ventana está en pantalla completa", "Do not disturb while a window is fullscreen", "dnd fullscreen juego game video",
        Ctl::Switch("notifications.dnd_fullscreen")),
    e("n_sharing", 7, "Al compartir pantalla", "While sharing the screen", "Meet, Teams o Zoom compartiendo (Chromium, Firefox, Zoom)", "Meet, Teams or Zoom sharing (Chromium, Firefox, Zoom)", "dnd compartir share screen pantalla presentar present",
        Ctl::Switch("notifications.dnd_sharing")),
    wide(e("n_rules", 7, "Reglas por app", "Per-app rules", "Silenciar: solo historial. Prioridad: aparece aunque esté en no molestar", "Mute: history only. Priority: shows even in do not disturb", "notificaciones notifications app silenciar mute prioridad priority reglas rules",
        Ctl::Custom(p3::c_rules))),
    wide(e("n_position", 7, "Posición de los avisos", "Popup position", "Automática: junto a la barra o arriba a la derecha, según el estilo", "Automatic: next to the bar or top right, by style", "notificaciones notifications posición position esquina corner arriba top abajo bottom izquierda left derecha right",
        Ctl::Select("notifications.position", &[("auto", "Automática", "Automatic"), ("top-left", "Arriba izq.", "Top left"), ("top", "Arriba", "Top"), ("top-right", "Arriba der.", "Top right"), ("bottom-left", "Abajo izq.", "Bottom left"), ("bottom-right", "Abajo der.", "Bottom right")]))),
    e("n_osd_position", 7, "Posición del OSD", "OSD position", "Volumen y brillo", "Volume and brightness", "osd volumen volume brillo brightness posición position derecha right izquierda left abajo bottom",
        Ctl::Select("notifications.osd_position", &[("auto", "Automática", "Automatic"), ("right", "Derecha", "Right"), ("left", "Izquierda", "Left"), ("bottom", "Abajo", "Bottom")])),
    e("n_history", 7, "Historial", "History", "Las últimas 100 sobreviven a un reinicio", "The last 100 survive a restart", "notificaciones notifications historial history borrar clear agrupar group",
        Ctl::Custom(p3::c_history)),
    e("n_group", 7, "Agrupar por app", "Group by app", "Más de 3 de una app se juntan en el centro", "More than 3 from one app fold together in the center", "notificaciones notifications agrupar group apilar stack",
        Ctl::Switch("notifications.group")),
    wide(e("k_layouts", 8, "Distribuciones", "Layouts", "", "", "teclado keyboard distribución layout idioma latam us",
        Ctl::Custom(p3::c_layouts))),
    e("k_switch", 8, "Atajo para cambiar", "Shortcut to switch", "", "", "teclado keyboard atajo shortcut cambiar switch distribución layout",
        Ctl::Select("keyboard.switch", p3::SWITCH_OPTS)),
    e("k_repeat", 8, "Repetición de teclas", "Key repeat", "", "", "teclado keyboard repetición repeat xset velocidad rate",
        Ctl::Custom(p3::repeat_control)),
    e("k_tap", 8, "Tocar para hacer clic", "Tap to click", "", "", "touchpad tap clic click tocar",
        Ctl::Custom(p3::c_tap)),
    e("k_natural", 8, "Scroll natural", "Natural scrolling", "", "", "touchpad scroll natural desplazamiento",
        Ctl::Custom(p3::c_natural)),
    e("k_speed", 8, "Velocidad del touchpad", "Touchpad speed", "", "", "touchpad velocidad speed puntero pointer aceleración acceleration",
        Ctl::Custom(p3::c_speed)),
    wide(e("k_shortcuts", 8, "Atajos", "Shortcuts", "", "", "atajos shortcuts teclas keys bindsym i3 combinaciones",
        Ctl::Custom(p3::c_shortcuts))),
    e("p_profile", 9, "Perfil de energía", "Power profile", "", "", "energía power perfil profile rendimiento performance ahorro saver",
        Ctl::Custom(p3::c_ppd)),
    e("p_asus", 9, "Perfil de energía", "Power profile", "", "", "energía power asus asusctl rog perfil profile silencioso quiet",
        Ctl::Custom(p3::c_asus)),
    e("p_auto", 9, "Cambio automático", "Switch automatically", "", "", "energía power automático auto batería battery cargador charger",
        Ctl::Custom(p3::c_auto)),
    e("p_auto_ac", 9, "Con el cargador", "Plugged in", "", "", "energía power cargador charger ac",
        Ctl::Custom(p3::c_auto_ac)),
    e("p_auto_battery", 9, "Con batería", "On battery", "", "", "energía power batería battery",
        Ctl::Custom(p3::c_auto_battery)),
    e("p_low", 9, "Aviso de batería baja", "Low battery warning", "", "", "batería battery baja low aviso warning",
        Ctl::Custom(p3::c_low_battery)),
    e("p_charge", 9, "Límite de carga", "Charge limit", "", "", "batería battery carga charge límite limit asusctl",
        Ctl::Custom(p3::c_charge)),
    e("p_confirm", 9, "Confirmar al apagar", "Confirm power actions", "", "", "apagar shutdown reiniciar restart sesión logout confirmar confirm menú menu",
        Ctl::Switch("power.confirm")),
    // Wallpaper and Otros (views/settings_other.rs).
    wide(e("wall_picker", 10, "Fondo", "Wallpaper", "Clic en uno para ponerlo", "Click one to set it", "fondo background wallpaper selector picker imagen image",
        Ctl::Custom(so::wallpaper_grid))),
    e("wall_folder", 10, "Carpeta", "Folder", "De dónde salen los fondos", "Where the wallpapers come from", "fondo background wallpaper directorio directory ruta path",
        Ctl::Text("wallpaper.folder", "~/.config/wallpapers")),
    e("wall_rotate", 10, "Rotación automática", "Automatic rotation", "Pasa al siguiente de la carpeta cada cierto tiempo", "Moves to the next one in the folder every so often", "fondo background cambiar change rotar rotate slideshow",
        Ctl::Switch("wallpaper.rotate")),
    e("wall_interval", 10, "Cada cuánto", "Interval", "Tiempo entre fondos al rotar", "Time between wallpapers while rotating", "fondo background wallpaper intervalo minutos minutes rotación rotation",
        Ctl::Custom(so::wallpaper_interval)),
    e("wall_accent", 10, "Acento del fondo", "Accent from the wallpaper", "El acento más parecido a su color dominante", "The accent closest to its dominant color", "color acento accent dominante dominant fondo background",
        Ctl::Custom(so::wallpaper_accent)),
    // GNOME's extension brings them in (views/entrance.rs).
    wide(e("wall_entrance", 10, "Transición", "Transition", "", "", "fondo background wallpaper animación animation efecto effect cambiar change fundido fade cortina wipe ola wave círculo circle deslizar slide persianas blinds pixeles pixels disolver dissolve zoom azar random ninguna none",
        Ctl::Custom(|st, s| super::entrance::picker(st, s, WINDOW, "settings/entrance", row_width(st), super::entrance::COLUMNS)))),
    e("wall_entrance_side", 10, "Dirección", "Direction", "", "", "fondo background wallpaper transición transition lado side derecha right izquierda left arriba up abajo down",
        Ctl::Custom(super::entrance::side)),
    e("wall_entrance_from", 10, "Desde", "From", "", "", "fondo background wallpaper transición transition círculo circle puntero pointer mouse centro center",
        Ctl::Custom(super::entrance::from)),
    e("wall_entrance_ms", 10, "Duración", "Duration", "", "", "fondo background wallpaper transición transition animación animation velocidad speed segundos seconds",
        Ctl::Custom(super::entrance::time)),
    e("shot_watermark", 11, "Marca de agua", "Watermark", "Texto de la píldora en las capturas", "Text in the screenshots' pill", "captura screenshot nombre name firma apagar off quitar",
        Ctl::Custom(watermark_control)),
    e("shot_folder", 11, "Carpeta de capturas", "Screenshots folder", "Dónde se guardan", "Where they are saved", "captura screenshot directorio directory pictures ruta path",
        Ctl::Custom(so::shot_folder)),
    wide(e("shot_name", 11, "Nombre de las capturas", "Screenshot file name", "Elige uno o escribe tu formato strftime", "Pick one or type a strftime format", "captura screenshot archivo file formato format fecha date",
        Ctl::Custom(so::shot_name))),
    e("notes_folder", 11, "Carpeta de notas", "Notes folder", "", "", "notas notes markdown obsidian vault directorio directory ruta path",
        Ctl::Custom(so::notes_folder)),
    e("terminal", 11, "Terminal", "Terminal", "", "", "kitty foot ptyxis consola console",
        Ctl::Custom(so::terminal)),
    e("weather_city", 11, "Ciudad del clima", "Weather city", "Si hay varias, escribe «Ciudad, País»", "If there are several, type «City, Country»", "clima weather ubicación location tiempo temperatura",
        Ctl::Custom(so::weather_city)),
    wide(e("player", 11, "Reproductor preferido", "Preferred player", "El que muestra la barra cuando hay varios", "The one the bar shows when there are several", "música music media mpris spotify reproductor",
        Ctl::Custom(so::player))),
    e("clipboard", 11, "Historial del portapapeles", "Clipboard history", "Solo en memoria: se borra al reiniciar", "Memory only: gone after a restart", "clipboard portapapeles copiar copy pegar paste historial history",
        Ctl::Custom(so::clipboard)),
    e("language", 12, "Idioma", "Language", "", "", "idioma language español spanish english inglés sistema system automático automatic",
        Ctl::Select("general.language", &[("en", "English", "English"), ("es", "Español", "Español"), ("auto", "El del sistema", "System")])),
    e("welcome", 12, "Configuración inicial", "First setup", "", "", "bienvenida welcome asistente wizard guía guide empezar start",
        Ctl::Custom(super::welcome::again)),
    e("notch_on", 13, "Barra con notch", "Bar with a notch", "", "", "nosbar muesca notch barra superior arriba top bar gnome activar enable",
        Ctl::Custom(sn::enabled)),
    wide(e("notch_pieces", 13, "Píldoras", "Pills", "", "", "orden order mover move acomodar arrange arrastrar drag ocultar hide mostrar show módulos modules piezas pieces lanzador launcher espacios overview vista general presets herramientas tools bandeja tray controles controls batería battery reloj clock hora time energía power",
        Ctl::Custom(sn::pieces))),
    e("notch_place", 13, "Alineación", "Alignment", "", "", "notch lugar place centro center centrar middle huecos gaps separación separaciones simétrico simétrica symmetric iguales equal",
        Ctl::Select("notch.place", &[("sym", "Simétrica", "Symmetric"), ("even", "Huecos iguales", "Equal gaps"), ("center", "Notch al centro", "Centered notch")])),
    e("notch_tuck", 13, "Desplegar al pasar el puntero", "Expand on hover", "", "", "guardar ocultar esconder tuck hide hover simétrica symmetric compacta compact plegar fold puntero pointer",
        Ctl::Switch("notch.tuck")),
    wide(e("notch_palette", THEMES, "Temas", "Themes", "", "", "tema theme colores colors paleta palette midnight discord nosbar crear create propio custom editar edit importar import exportar export base16",
        Ctl::Custom(st::list))),
    e("notch_accent", 13, "Acento", "Accent", "", "", "color colour azul blue verde green rojo red morado purple rosa pink fondo wallpaper gnome sistema system monocromo monochrome",
        Ctl::Custom(sn::accent)),
    e("notch_accent_apps", 13, "Acento en las apps", "Accent in apps", "", "", "color colour gnome gtk aplicaciones applications",
        Ctl::Switch("notch.accent_apps")),
    wide(e("notch_outline", 13, "Contorno", "Outline", "", "", "borde orilla línea linea line border edge halo visible ver",
        Ctl::Custom(sn::outline))),
    e("notch_weather", 13, "Clima", "Weather", "", "", "barra bar temperatura temperature pronóstico forecast",
        Ctl::Switch("notch.weather")),
    e("notch_claude", 13, "Claude", "Claude", "", "", "claude code sesiones sessions agentes agents barra bar ia ai espera waiting",
        Ctl::Switch("notch.claude")),
    e("notch_vpn", 13, "VPN y target", "VPN and target", "", "", "vpn tun0 ip dirección address túnel tunnel objetivo openvpn wireguard isla island",
        Ctl::Select("notch.vpn", &[("auto", "Al conectarla", "When connected"), ("always", "Siempre", "Always"), ("off", "No", "No")])),
    e("notch_updates", 13, "Buscar actualizaciones", "Check for updates", "", "", "paquetes packages pacman aur yay paru arch kernel update upgrade",
        Ctl::Select("notch.updates", &[
            ("off", "No", "No"), ("1", "Cada hora", "Every hour"), ("3", "Cada 3 horas", "Every 3 hours"),
            ("6", "Cada 6 horas", "Every 6 hours"), ("12", "Cada 12 horas", "Every 12 hours"), ("24", "Cada día", "Every day"),
        ])),
    e("notch_photo", 13, "Foto en el lanzador", "Photo in the launcher", "", "", "avatar perfil profile picture imagen image fantasma ghost ícono icon lanzador launcher",
        Ctl::Select("notch.launcher_photo", &[("side", "Barra lateral", "Side bar"), ("always", "Siempre", "Always"), ("off", "No", "No")])),
    e("notch_launcher", 13, "Ícono del lanzador", "Launcher icon", "", "", "svg fantasma ghost ícono icon lanzador launcher imagen image archivo file",
        Ctl::Custom(sn::launcher_icon)),
    e("notch_media", 13, "Controles de música", "Music controls", "", "", "música music media reproductor player spotify notch cerrado closed",
        Ctl::Select("notch.media", &[("hover", "Al pasar el puntero", "On hover"), ("always", "Siempre", "Always"), ("off", "No", "No")])),
    e("notch_scroll", 13, "Rueda sobre el notch", "Wheel on the notch", "", "", "scroll rueda wheel mouse volumen volume pista canción track song",
        Ctl::Select("notch.scroll", &[("volume", "Volumen", "Volume"), ("track", "Canción", "Track")])),
    wide(e("notch_tray", 13, "Íconos de la bandeja", "Tray icons", "", "", "bandeja tray systray ocultos hidden ocultar hide mostrar show segundo plano background apps",
        Ctl::Custom(sn::tray_icons))),
    e("notch_focus", 13, "Concentración", "Focus", "", "", "pomodoro minutos minutes trabajo work enfoque temporizador timer",
        Ctl::Custom(sn::focus)),
    e("notch_break", 13, "Descanso", "Break", "", "", "pomodoro minutos minutes pausa rest temporizador timer",
        Ctl::Custom(sn::pause)),
    e("notch_timer", 13, "Temporizador", "Timer", "", "", "cuenta regresiva countdown minutos minutes alarma alarm",
        Ctl::Custom(sn::timer)),
    wide(e("notch_search", 13, "Buscador web", "Web search", "", "", "buscar internet motor engine google duckduckgo brave bing navegador browser lanzador launcher",
        Ctl::Custom(sn::web_search))),
    e("win_tiling", 14, "Mosaico", "Tiling", "", "", "ventanas windows tiling tile mosaico acomodar arrange wm hyprland i3 dwindle", Ctl::Switch("windows.tiling")),
    e("win_layout", 14, "Acomodo", "Layout", "", "", "ventanas windows tiling tile mosaico acomodar arrange hyprland dwindle master scrolling espiral columnas",
        Ctl::Select("windows.layout", &[("dwindle", "Espiral", "Dwindle"), ("master", "Principal", "Master"), ("scrolling", "Columnas", "Scrolling")])),
    e("win_titles", 14, "Título", "Title", "", "", "ventanas windows nombre name barra bar texto text",
        Ctl::Switch("windows.titles")),
    e("win_tiling_titles", 14, "Título en mosaico", "Title in tiling", "", "", "ventanas windows nombre name barra bar texto text tile",
        Ctl::Switch("windows.tiling_titles")),
    e("win_radius", 14, "Esquinas", "Corners", "", "", "ventanas windows radio radius redondas rounded redondear",
        Ctl::Slider("windows.radius", 1.0, " px")),
    e("win_gap", 14, "Margen", "Margin", "", "", "ventanas windows separación gap aire orilla edge maximizada maximized mosaico tiling",
        Ctl::Slider("windows.gap", 1.0, " px")),
    e("win_border", 14, "Borde", "Border", "", "", "ventanas windows orilla edge marco frame línea line acento accent color grosor thickness",
        Ctl::Slider("windows.border", 1.0, " px")),
    e("win_overview", 14, "Vista de actividades", "Activities view", "", "", "ventanas windows vista general overview activities resumen super esquina corner gesto gesture gnome",
        Ctl::Switch("windows.overview")),
    wide(e("win_rules", 14, "Apps", "Apps", "", "", "reglas rules workspace workspaces escritorio desktop abrir open ventanas windows flotar flotante float floating tamaño size asignar assign mandar siempre always",
        Ctl::Custom(rules::control))),
    e("dock_on", 15, "Dock", "Dock", "", "", "mostrar show ocultar hide quitar remove apagar prender on off",
        Ctl::Switch("dock.enabled")),
    wide(e("dock_position", 15, "Posición", "Position", "", "", "lado side orilla edge abajo bottom izquierda left derecha right",
        Ctl::Custom(sd::position))),
    e("dock_size", 15, "Tamaño de los íconos", "Icon size", "", "", "tamaño size altura height grande big chico small grosor thickness",
        Ctl::Slider("dock.icon_size", 4.0, " px")),
    e("dock_length", 15, "Largo", "Length", "", "", "ancho width panel mode completo full orilla edge barra bar íconos icons",
        Ctl::Select("dock.length", &[("icons", "Sus íconos", "Its icons"), ("edge", "Toda la orilla", "Whole edge")])),
    e("dock_hide", 15, "Esconderse", "Hide", "", "", "ocultar autohide auto hide fijar pin fijo fixed intellihide siempre visible always",
        Ctl::Select("dock.hide", &[("never", "Nunca", "Never"), ("covered", "Si estorba", "When in the way"), ("always", "Siempre", "Always")])),
    e("dock_push", 15, "Empujar para que salga", "Push the edge to show it", "", "", "presión pressure orilla edge puntero pointer mostrar reveal",
        Ctl::Switch("dock.push")),
    e("dock_running", 15, "Apps abiertas sin fijar", "Unpinned open apps", "", "", "íconos icons running corriendo ventanas windows favoritos favorites",
        Ctl::Switch("dock.running")),
    e("dock_launcher", 15, "Botón del lanzador", "Launcher button", "", "", "íconos icons cuadritos show apps grid aplicaciones applications",
        Ctl::Switch("dock.launcher")),
    e("dock_trash", 15, "Papelera", "Trash", "", "", "íconos icons basura bin",
        Ctl::Switch("dock.trash")),
    e("dock_drives", 15, "Discos", "Drives", "", "", "íconos icons usb volúmenes volumes montados mounted memorias",
        Ctl::Switch("dock.drives")),
    e("dock_indicator", 15, "Marca de las apps abiertas", "Open app indicator", "", "", "íconos icons indicador running indicator rayitas dashes puntos dots línea line",
        Ctl::Select("dock.indicator", &[("dashes", "Rayitas", "Dashes"), ("dots", "Puntos", "Dots"), ("line", "Línea", "Line")])),
    e("dock_click", 15, "Clic en la app en uso", "Click on the active app", "", "", "mouse click ventanas windows minimizar minimize vistas previas previews",
        Ctl::Select("dock.click", &[("cycle", "Siguiente ventana", "Next window"), ("minimize", "Minimizar", "Minimize"), ("previews", "Vistas previas", "Previews")])),
    e("dock_wheel", 15, "Rueda", "Wheel", "", "", "mouse scroll ventanas windows",
        Ctl::Select("dock.wheel", &[("none", "Nada", "Nothing"), ("windows", "Ventanas", "Windows"), ("workspaces", "Workspaces", "Workspaces")])),
    e("rec_project", 16, "Al terminar", "After recording", "", "", "grabación recording proyecto project editar edit video directo quick mp4 guardar save",
        Ctl::Custom(sr::project)),
    e("rec_countdown", 16, "Cuenta regresiva", "Countdown", "", "", "grabación recording retardo delay segundos seconds espera wait",
        Ctl::Stepper("recorder.countdown")),
    e("rec_controls", 16, "Mostrar los controles", "Show the controls", "", "", "grabación recording ocultar hide botones buttons pausa pause detener stop barra bar",
        Ctl::Custom(sr::controls)),
    e("rec_pressed", 16, "Teclas en el video", "Keys in the video", "", "", "grabación recording teclado keyboard atajos shortcuts mostrar show contraseña password texto text",
        Ctl::Select("recorder.keys", &[("shortcuts", "Atajos", "Shortcuts"), ("all", "Todo, hasta contraseñas", "Everything, including passwords"), ("off", "Ninguna", "None")])),
    e("rec_folder", 16, "Carpeta", "Folder", "", "", "grabación recording proyectos projects videos guardar save directorio directory ruta path",
        Ctl::Custom(so::rec_folder)),
    e("rec_system", 16, "Audio del sistema", "System audio", "", "", "grabación recording sonido sound bocinas speakers salida output",
        Ctl::Custom(sr::system)),
    e("rec_mic", 16, "Micrófono", "Microphone", "", "", "grabación recording sonido sound audio voz voice mic",
        Ctl::Custom(sr::mic_on)),
    wide(e("rec_mic_device", 16, "Cuál micrófono", "Which microphone", "", "", "grabación recording sonido sound audio voz voice mic entrada input dispositivo device",
        Ctl::Custom(sr::mic_device))),
    e("rec_mic_gain", 16, "Volumen del micrófono", "Microphone volume", "", "", "grabación recording sonido sound audio voz voice ganancia gain saturado saturated clipping nivel level mic",
        Ctl::Custom(sr::gain)),
    e("rec_level", 16, "Nivel automático", "Automatic level", "", "", "grabación recording sonido sound audio micrófono microphone mic voz voice volumen volume saturado saturated clipping bajar lower",
        Ctl::Switch("recorder.mic.auto_level")),
    e("rec_denoise", 16, "Quitar ruido", "Remove noise", "", "", "grabación recording sonido sound audio micrófono microphone mic voz voice supresión suppression denoise limpiar clean fondo background",
        Ctl::Switch("recorder.mic.denoise")),
    wide(e("rec_denoise_model", 16, "Modelo de ruido", "Noise model", "", "", "grabación recording sonido sound supresión suppression quitar remove denoise limpiar clean mejor better descargar download rnnoise deepfilternet",
        Ctl::Custom(sr::denoise_model))),
    e("rec_camera", 16, "Cámara", "Camera", "", "", "grabación recording webcam video cara face",
        Ctl::Switch("recorder.camera")),
    wide(e("rec_camera_device", 16, "Cuál cámara", "Which camera", "", "", "grabación recording webcam video dispositivo device",
        Ctl::Custom(sr::camera_device))),
    wide(e("rec_camera_size", 16, "Resolución de la cámara", "Camera resolution", "", "", "grabación recording webcam video tamaño size calidad quality 1080p 720p pixeles pixels",
        Ctl::Custom(sr::camera_size))),
    e("rec_camera_fps", 16, "Cuadros por segundo de la cámara", "Camera frames per second", "", "", "grabación recording webcam video fps frame rate 30 60",
        Ctl::Custom(sr::camera_fps)),
    e("rec_preview", 16, "Verme al grabar", "Self view while recording", "", "", "webcam cámara camera vista previa preview espejo mirror ventana window flotante floating",
        Ctl::Switch("recorder.camera.preview")),
    e("rec_preview_size", 16, "Tamaño de la vista previa", "Preview size", "", "", "webcam cámara camera vista previa preview espejo mirror flotante floating verme myself",
        Ctl::Select("recorder.camera.preview_size", &[("small", "Chica", "Small"), ("medium", "Mediana", "Medium"), ("large", "Grande", "Large")])),
    e("rec_halo", 16, "Halo de la cámara", "Camera halo", "", "", "webcam blur difuminado desenfoque borroso borde edge burbuja bubble alrededor around",
        Ctl::Switch("recorder.camera.halo")),
    e("rec_camera_zoom", 16, "Cámara con el zoom", "Camera during zoom", "", "", "webcam burbuja bubble tamaño size achicar agrandar chica grande small big reaccionar react",
        Ctl::Select("recorder.camera.zoom", &[("off", "Igual", "Same"), ("shrink", "Achicar", "Shrink"), ("grow", "Agrandar", "Grow")])),
    wide(e("rec_person_model", 16, "Modelo de fondo de la cámara", "Camera background model", "", "", "webcam quitar remove blur difuminar desenfocar persona person cuarto room descargar download mediapipe",
        Ctl::Custom(sr::person_model))),
    e("rec_zoom_auto", 16, "Zooms automáticos", "Automatic zooms", "", "", "clics clicks sugeridos suggested acercar puntero pointer solos",
        Ctl::Switch("recorder.zoom.auto")),
    e("rec_zoom_scale", 16, "Acercamiento", "Zoom level", "", "", "zoom cantidad amount escala scale cuánto",
        Ctl::Slider("recorder.zoom.scale", 0.1, "×")),
    e("rec_zoom_motion", 16, "Movimiento", "Motion", "", "", "zoom suave smooth calmado calm rápido quick fast velocidad speed animación animation",
        Ctl::Select("recorder.zoom.motion", &[("calm", "Calmado", "Calm"), ("normal", "Normal", "Normal"), ("quick", "Rápido", "Quick")])),
    e("rec_zoom_blur", 16, "Barrido del zoom", "Zoom motion blur", "", "", "zoom desenfoque blur movimiento cámara motion borroso",
        Ctl::Custom(sr::zoom_blur)),
    e("rec_zoom_mark", 16, "Botón de zoom al grabar", "Zoom button while recording", "", "", "marca mark barra bar aquí here",
        Ctl::Switch("recorder.bar.zoom_mark")),
    e("rec_look", 16, "Estilo al empezar", "Starting look", "", "", "estilos looks plantilla template preset fondo background cursor puntero pointer última last recordar remember predeterminado default",
        Ctl::Custom(sr::starts)),
    wide(e("rec_captions_model", 16, "Modelo de los subtítulos", "Caption model", "", "", "whisper voz voice texto text transcribir transcribe precisión accuracy mejor better descargar download medium turbo large",
        Ctl::Custom(super::settings_subs::models))),
    wide(e("rec_captions_language", 16, "Idioma de los subtítulos", "Caption language", "", "", "whisper español spanish inglés english transcribir transcribe francés french portugués portuguese alemán german",
        Ctl::Custom(super::settings_subs::languages))),
    e("rec_captions_threads", 16, "Hilos para los subtítulos", "Caption threads", "", "", "whisper cpu núcleos cores procesador processor",
        Ctl::Stepper("recorder.captions.threads")),
    e("rec_editor_preview", 16, "Vista previa del editor", "Editor preview", "", "", "grabación recording calidad quality resolución resolution nítida sharp ligera light rápido fast proxy",
        Ctl::Select("recorder.editor.preview", &[("light", "Ligera", "Light"), ("normal", "Normal", "Normal"), ("sharp", "Nítida", "Sharp")])),
    e("rec_keys", 16, "Atajos del editor", "Editor shortcuts", "", "", "teclas keys teclado keyboard combinaciones",
        Ctl::Custom(sr::shortcuts)),
    wide(e("rec_format", 16, "Formato", "Format", "", "", "exportar export reels tiktok shorts instagram youtube vertical horizontal 9:16 16:9 1:1 4:5 cuadrado square feed tamaño size resolución resolution 1080p 4k original salida output",
        Ctl::Custom(sr::format))),
    e("rec_export_copy", 16, "Copiar al terminar", "Copy when done", "", "", "exportar export portapapeles clipboard archivo file pegar paste teams whatsapp",
        Ctl::Switch("recorder.export.copy")),
];

/// GNOME does these itself, or has nothing like them: Mutter's own swipe,
/// workspaces and window corners and shadows, and the extension hides both
/// bars under a fullscreen window. One id less here brings its row back.
fn gnome_has(id: &str) -> bool {
    matches!(
        id,
        "autohide" | "ws_gestures" | "ws_sensitivity" | "ws_skip_empty" | "ws_primary" | "fx_blur" | "fx_shadows" | "fx_corners"
    )
}

/// The same for Hyprland: one id less brings its row back, and what a part
/// of `services/hypr` replaces goes once it is there.
fn hyprland_has(id: &str) -> bool {
    match id {
        // It draws a fullscreen window over the bars by itself.
        "autohide" => true,
        // It always tiles (`win_layout`), and has no activities.
        "win_tiling" | "win_tiling_titles" | "win_overview" => true,
        // `win_radius` says how round, and none is 0.
        "fx_corners" => gnome::offers("aspecto"),
        // `ws_split` is the one of both desktops.
        "ws_primary" => gnome::offers("espacios.repartir"),
        _ => false,
    }
}

/// The desktop does this itself, or has nothing like it.
fn of_the_desktop(id: &str) -> bool {
    match crate::session::wm() {
        Wm::Gnome => gnome_has(id) || matches!(id, "win_layout" | "win_border"),
        Wm::Hyprland => hyprland_has(id),
        _ => false,
    }
}

/// Rows that only make sense with another setting (the icon style only
/// with app icons on the workspaces), style or desktop.
fn applies(entry: &Entry, s: &Settings) -> bool {
    if of_the_desktop(entry.id) || st::hides(entry.id) {
        return false;
    }
    if let Some(on) = s.notch().then(|| one_bar(entry.id, s)).flatten() {
        return on;
    }
    match entry.id {
        // There the bar is laid out in the pixels of the screen.
        "a11y_text" => cfg!(test) || crate::session::wm() != Wm::I3,
        // Off, the page is only the switch that brings it back.
        id if id.starts_with("notch_") && id != "notch_on" => s.notch(),
        // Whoever applies them says so: GNOME's extension, or our session.
        "win_rules" => crate::services::rules::kept(),
        "welcome" => crate::session::full(),
        id if id.starts_with("win_") => gnome::offers("aspecto"),
        // The notch shows both, and always groups.
        "n_position" | "n_osd_position" | "n_group" => !s.notch(),
        "snd_menu" => s.notch(),
        id if id.starts_with("dock_") => sd::applies(id, s),
        "order" | "gap" => t::pildora(),
        "mod_power" => !t::pildora(),
        // The battery is drawn among the indicators.
        "mod_battery" => s.module("indicators"),
        "battery_percent" => s.module("indicators") && s.module("battery"),
        // The vertical bar has no room for it.
        "clock_date" => BarPos::parse(s.bar_position()).is_some_and(|p| p.shown().horizontal()),
        "ws_icon_style" => s.s("workspaces.style") == "icons",
        "ws_current" => false,
        "ws_wheel" => crate::session::full(),
        "ws_split" => gnome::offers("espacios.repartir"),
        "theme_light" | "theme_dark" => s.theme_auto() == "schedule",
        "accent_color" => s.accent() == "custom",
        id if id.starts_with("wall_entrance") => {
            gnome::offers("fondo.entrada")
                && match id {
                    "wall_entrance_side" => super::entrance::has_side(s),
                    "wall_entrance_from" => super::entrance::has_from(s),
                    "wall_entrance_ms" => super::entrance::has_time(s),
                    _ => true,
                }
        }
        id if id.starts_with("rec_") => sr::applies(id, s),
        _ => true,
    }
}

/// Rows shown but dimmed and inert: they can't work in this session (Sway: no
/// swipes of ours, no i3 config to read). Keep the Wayland list in step with
/// what services do.
pub fn enabled(id: &str) -> bool {
    // Hyprland's own 3-finger gesture covers all of the swipes; the shortcut
    // list reads i3's config; Hyprland draws a fullscreen window over the
    // bar's layer by itself, so "autohide" has nothing to switch there.
    let x11_only = matches!(id, "ws_skip_empty" | "k_shortcuts" | "autohide");
    // The desktop's shortcuts are there; GNOME's swipes are Mutter's own.
    let gnome = crate::session::is_gnome();
    let here = match id {
        "k_shortcuts" => gnome::offers("atajos.lista"),
        // Its swipe takes it as an option (services/input_hypr.rs).
        "ws_skip_empty" => crate::session::is_hyprland(),
        _ => false,
    };
    !(x11_only && crate::session::is_wayland() && !here)
        && !(gnome && matches!(id, "ws_gestures" | "ws_sensitivity"))
        && !(id == "opacity" && !crate::ui::translucent())
}

/// Rows whose feature turned out missing here, from its topic: the night
/// light (and its temperature and hours) where no output takes gamma ramps.
fn available(id: &str, st: &State) -> bool {
    // GNOME has its own swipe and its own workspaces on several monitors.
    let gnome_has = matches!(id, "ws_gestures" | "ws_sensitivity" | "ws_skip_empty" | "ws_primary");
    !(id.starts_with("disp_night") && st.topic("nightlight")["available"] == false)
        && !(gnome_has && crate::session::is_gnome())
}

/// Rows about something this machine doesn't have, from its topic.
fn missing(id: &str, st: &State) -> bool {
    match id {
        _ if machine::no_row(id) => true,
        // The same knob of the kernel: asusd's, with its profile for the
        // charger and the battery, or else power-profiles-daemon's.
        "p_profile" => p3::asusd(st),
        "p_asus" | "p_charge" => !p3::asusd(st),
        // No package manager known.
        "notch_updates" => st.topic("updates").is_null(),
        "disp_bar" | "disp_dock" => smo::missing(id),
        id if id.starts_with("rec_") => sr::missing(id, st),
        _ => false,
    }
}

fn shows(entry: &Entry, st: &State, s: &Settings) -> bool {
    applies(entry, s) && !missing(entry.id, st)
}

/// Lowercase without accents, for matching.
fn fold(s: &str) -> String {
    s.chars()
        .flat_map(char::to_lowercase)
        .map(|c| match c {
            'á' | 'à' | 'ä' | 'â' => 'a',
            'é' | 'è' | 'ë' | 'ê' => 'e',
            'í' | 'ì' | 'ï' | 'î' => 'i',
            'ó' | 'ò' | 'ö' | 'ô' => 'o',
            'ú' | 'ù' | 'ü' | 'û' => 'u',
            'ñ' => 'n',
            c => c,
        })
        .collect()
}

impl Entry {
    fn label(&self) -> &'static str {
        tr(self.es, self.en)
    }
    /// What it is found by: its label, hint, keywords and the category name,
    /// in both languages.
    fn hay(&self) -> String {
        let s = &SECTIONS[self.section];
        fold(&[self.es, self.en, self.hint_es, self.hint_en, self.keywords, s.es, s.en, s.id].join(" "))
    }
    /// Every word of the query is there.
    #[cfg(test)]
    pub fn matches(&self, query: &str) -> bool {
        has_words(&self.hay(), &fold(query))
    }
}

/// Every word of `q` is in `hay`, both folded.
fn has_words(hay: &str, q: &str) -> bool {
    let mut words = q.split_whitespace().peekable();
    words.peek().is_some() && words.all(|w| hay.contains(w))
}

/// What the panel shows, for its transitions (`bar_motion`): the page of a
/// category, or the settings a search found.
#[derive(Clone, Debug, PartialEq)]
pub enum Page {
    Section(usize),
    Search(Vec<&'static str>),
}

pub fn page(st: &State) -> Page {
    let q = query();
    if q.trim().is_empty() {
        return Page::Section(landing(st.ui(SECTION_KEY).max(0) as usize));
    }
    cfg::with(|s| Page::Search(found(&q).iter().map(|f| f.0).filter(|e| shows(e, st, s)).map(|e| e.id).collect()))
}

/// Whether that one is among them, without the others.
pub fn has_row(st: &State, section: usize, id: &str) -> bool {
    let there = match groups(section) {
        Some(groups) => groups.iter().any(|(_, ids)| ids.contains(&id)),
        None => entry(id).is_some_and(|e| e.section == section),
    };
    there && entry(id).is_some_and(|e| cfg::with(|s| shows(e, st, s)))
}

/// The settings of a category that show now.
pub fn rows(st: &State, section: usize) -> Vec<&'static str> {
    let all: Vec<&Entry> = match groups(section) {
        Some(groups) => groups.iter().flat_map(|(_, ids)| *ids).filter_map(|id| entry(id)).collect(),
        None => ENTRIES.iter().filter(|e| e.section == section).collect(),
    };
    cfg::with(|s| all.into_iter().filter(|e| shows(e, st, s)).map(|e| e.id).collect())
}

/// Settings matching `query`, grouped by category as the sidebar has them.
pub fn search(query: &str) -> Vec<&'static Entry> {
    found(query).iter().map(|f| f.0).collect()
}

/// A setting that was found, and the page it is on.
type Found = (&'static Entry, usize);

/// What decides what a search finds: its text, whether there is a notch, and
/// the categories there are.
type Sought = (String, bool, Vec<usize>);

/// `search` with the page of each one. The same letter asks for it several
/// times (the window, its transition, the services it wakes): once is enough.
fn found(query: &str) -> std::rc::Rc<Vec<Found>> {
    static HAYS: std::sync::OnceLock<Vec<String>> = std::sync::OnceLock::new();
    thread_local! {
        static LAST: RefCell<Option<(Sought, std::rc::Rc<Vec<Found>>)>> = const { RefCell::new(None) };
    }
    let notch = super::notch::on();
    let sought = (fold(query), notch, nav_order().map(|(i, _)| i).collect::<Vec<_>>());
    if let Some(found) = LAST.with_borrow(|l| l.as_ref().filter(|(s, _)| *s == sought).map(|(_, f)| f.clone())) {
        return found;
    }
    let hays = HAYS.get_or_init(|| ENTRIES.iter().map(Entry::hay).collect());
    let mut found: Vec<_> = ENTRIES.iter().zip(hays).filter(|(_, hay)| has_words(hay, &sought.0)).map(|(e, _)| e).collect();
    if notch {
        let mut seen = std::collections::HashSet::new();
        found = found.into_iter().map(stand_in).filter(|e| seen.insert(e.id)).collect();
    }
    let mut placed: Vec<_> = found.into_iter().map(|e| (e, spot(e))).map(|(e, (page, at))| ((nav_place(page), at), (e, page))).collect();
    placed.sort_by_key(|(order, _)| *order);
    let found = std::rc::Rc::new(placed.into_iter().map(|(_, f)| f).collect::<Vec<_>>());
    LAST.set(Some((sought, found.clone())));
    found
}

// ---------------------------------------------------------------- pieces

fn label(s: impl Into<String>, size: f32) -> Element<Msg> {
    ui::text(s).halign(Align::Start).with(|st| st.font_size = Some(look::size(size)))
}

pub(super) fn muted(s: impl Into<String>, size: f32) -> Element<Msg> {
    ui::text_with(s, Ellipsize::End, false, None)
        .halign(Align::Start)
        .with(|st| {
            st.font_size = Some(look::size(size));
            st.color = Some(t::muted());
        })
}

/// Inner width of a row card on this screen: the panel's width less the
/// sidebar, the page's and the row's padding.
pub fn row_width(st: &State) -> f32 {
    let screen = PANEL_SCREEN.get().unwrap_or(st.screen);
    let (width, _, _, _) = placement(screen, st.pos, super::popup_spacer_left(), super::popup_spacer_top());
    if look::on() {
        return width - sidebar(width) - look::row_pad();
    }
    width - sidebar(width) - ROW_PAD
}

/// How tall the window is on this screen.
pub fn panel_height(st: &State) -> f32 {
    let screen = PANEL_SCREEN.get().unwrap_or(st.screen);
    placement(screen, st.pos, super::popup_spacer_left(), super::popup_spacer_top()).1
}

/// Width of the sidebar in a panel `width` wide: the full one, or its
/// icons when the rows would not fit next to it.
fn sidebar(width: f32) -> f32 {
    if look::on() {
        return if width - look::TABS - look::row_pad() < ROW_MIN { look::TABS_ICONS } else { look::TABS };
    }
    if width - SIDEBAR - ROW_PAD < ROW_MIN {
        SIDEBAR_ICONS
    } else {
        SIDEBAR
    }
}

/// A row that wraps: `items` in as many rows as it takes to fit in `max`,
/// each measured as built (the ui has no wrapping container).
pub fn flow(items: Vec<Element<Msg>>, max: f32, gap: f32, row_gap: f32) -> Element<Msg> {
    let mut rows: Vec<Vec<Element<Msg>>> = Vec::new();
    let mut used = 0.0;
    for item in items {
        let (w, item) = natural_width(item);
        match rows.last_mut() {
            Some(row) if used + gap + w <= max + ui::give(row.len()) => {
                used += gap + w;
                row.push(item);
            }
            _ => {
                used = w;
                rows.push(vec![item]);
            }
        }
    }
    ui::column(rows.into_iter().map(|r| ui::row(r).spacing(gap)).collect()).spacing(row_gap)
}

/// Width of `el` with all the room it wants, and `el` back.
pub fn natural_width(el: Element<Msg>) -> (f32, Element<Msg>) {
    let probe = ui::row(vec![el]).key("settings_flow_probe").halign(Align::Start).valign(Align::Start).with(|s| s.font = look::font());
    let w = ui::locate(&probe, 4000.0, 400.0, "settings_flow_probe").map_or(0.0, |r| r.2);
    let ui::Kind::Box { mut children, .. } = probe.kind else { unreachable!() };
    (w, children.pop().expect("probe child"))
}

fn glyph(s: &str, size: f32) -> Element<Msg> {
    if look::on() {
        return look::glyph(s, size);
    }
    ui::text(s).with(|st| st.font_size = Some(size))
}

fn set(key: &'static str, v: Val) -> Msg {
    Msg::Setting(key, v)
}

/// Flat button: transparent until hovered.
fn flat_button(child: Element<Msg>, msg: Msg, key: String, radius: f32) -> Element<Msg> {
    let (normal, hover, pressed) = t::button(true, radius);
    ui::row(vec![child.expand(true)])
        .style(normal)
        .hover(hover)
        .pressed(pressed)
        .on_click(msg)
        .key(key)
}

/// Raised button (widget background).
fn raised_button(child: Element<Msg>, msg: Msg, key: String, radius: f32) -> Element<Msg> {
    let (normal, hover, pressed) = t::button(false, radius);
    ui::row(vec![child.expand(true)])
        .style(normal)
        .hover(hover)
        .pressed(pressed)
        .on_click(msg)
        .key(key)
}

// ---------------------------------------------------------------- contrast

fn luminance(c: Color) -> f64 {
    let linear = |v: u8| {
        let v = f64::from(v) / 255.0;
        if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
    };
    0.2126 * linear(c.r) + 0.7152 * linear(c.g) + 0.0722 * linear(c.b)
}

pub(super) fn contrast(a: Color, b: Color) -> f64 {
    let (a, b) = (luminance(a), luminance(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

/// `top` (maybe translucent) painted over an opaque `under`.
pub(super) fn over(top: Color, under: Color) -> Color {
    let a = f32::from(top.a) / 255.0;
    let m = |t: u8, u: u8| (f32::from(t) * a + f32::from(u) * (1.0 - a)).round() as u8;
    Color::rgb(m(top.r, under.r), m(top.g, under.g), m(top.b, under.b))
}

/// The rows' card, opaque (it is translucent in Aylur; on glass, what it looks like
/// where it is hardest to read on).
pub fn card_color() -> Color {
    if t::is_glass() && look::on() {
        return t::tone(|t| t.pane);
    }
    over(t::widget_bg(), t::bg())
}

/// The same of the window itself.
fn window_color() -> Color {
    if t::is_glass() && look::on() {
        return Color::hex(if t::is_light() { t::BODY.1 } else { t::BODY.0 });
    }
    t::bg()
}

/// 1 px outline of a control whose edge is all there is to see (a switch
/// that is off, a text field): the text color faded into `under` only as
/// far as 3:1 against it (WCAG non-text contrast), so it stays quiet.
pub fn edge_line(under: Color) -> Color {
    edge_line_for(over(t::fg(), under), under)
}

fn edge_line_for(ink: Color, under: Color) -> Color {
    (6..=20)
        .map(|i| ink.mix(under, i as f32 / 20.0))
        .find(|c| contrast(*c, under) >= 3.2)
        .unwrap_or(ink)
}

/// A slider whose `track` px track gets the same 1 px line round it: the
/// bare track (pildora `surface2`, fg at 12 % elsewhere) was 1.1-1.25:1
/// against the card, as faint as the off switch. The line is a pill 2 px
/// taller and wider drawn under the slider, which keeps its own colors.
pub fn grooved(bar: Element<Msg>, track: f32) -> Element<Msg> {
    let h = track + 2.0;
    let groove = ui::row(Vec::new())
        .with(|s| {
            s.height = Some(h);
            s.background = Some(edge_line(card_color()));
            s.radius = Radius::all(h / 2.0);
        })
        .valign(Align::Center);
    ui::overlay(vec![groove, bar.with(|s| s.margin = Edges::vh(0.0, 1.0)).valign(Align::Center)])
}

/// The plain slider's track (fg at 12 %) made opaque on the card, so the
/// groove under it shows only as the ring and not through the track.
pub fn track_color() -> Color {
    over(t::fg().transparentize(0.88), card_color())
}

/// A text field on `under`: the theme's field with that outline.
pub fn field_style(under: Color) -> Style {
    if look::on() {
        return look::field_style(under == t::bg());
    }
    let mut s = t::button(false, t::RADII).0;
    s.shadows = vec![t::inset_border_pub(edge_line(under))];
    s
}

pub fn switch(key: &'static str, on: bool) -> Element<Msg> {
    switch_with(on, set(key, Val::Bool(!on)), format!("settings_sw_{key}"))
}

/// A switch that sends `msg`. Pildora: the 12a's states, an accent pill
/// with a check when on and a surface circle when off, in a box of the
/// same size so nothing around it moves.
pub fn switch_with(on: bool, msg: Msg, key: String) -> Element<Msg> {
    if look::on() {
        return look::switch(on, msg, key);
    }
    if t::pildora() {
        use super::pildora::tokens as pl;
        let mark = if on {
            ui::row(vec![ph(PH_CHECK, 14.0).expand(true)]).with(|s| {
                s.width = Some(44.0);
                s.height = Some(24.0);
                s.radius = Radius::all(12.0);
                s.background = Some(pl::accent());
                s.color = Some(pl::on_accent());
            })
        } else {
            ui::row(vec![]).with(|s| {
                s.width = Some(24.0);
                s.height = Some(24.0);
                s.radius = Radius::all(12.0);
                s.background = Some(pl::surface2());
                // The 12a's surface circle, outlined at 3:1 against the card
                // (on its own it was 1.09:1 in light).
                s.shadows = vec![super::pildora::widgets::inner_line(edge_line(card_color()))];
            })
        };
        return ui::row(vec![mark.halign(Align::End).valign(Align::Center)])
            .with(|s| {
                s.width = Some(44.0);
                s.height = Some(24.0);
            })
            .hover(Style { opacity: 0.85, ..Style::new() })
            .halign(Align::End)
            .valign(Align::Center)
            .on_click(msg)
            .key(key);
    }
    let knob = ui::row(vec![])
        .with(|s| {
            s.width = Some(18.0);
            s.height = Some(18.0);
            s.radius = Radius::all(9.0);
            s.background = Some(if on { t::accent_fg() } else { t::fg().transparentize(0.25) });
        })
        .valign(Align::Center);
    let children = if on { vec![ui::spacer(), knob] } else { vec![knob, ui::spacer()] };
    ui::row(children)
        .with(|s| {
            s.width = Some(44.0);
            s.height = Some(24.0);
            s.padding = Edges::all(3.0);
            s.radius = Radius::all(12.0);
            s.background = Some(if on { t::accent() } else { t::fg().transparentize(0.86) });
            if !on {
                // Off, the track's edge at 3:1 against the card.
                s.shadows.push(t::inset_border_pub(edge_line(card_color())));
            }
        })
        .hover(Style { opacity: 0.85, ..Style::new() })
        .halign(Align::End)
        .valign(Align::Center)
        .on_click(msg)
        .key(key)
}

/// Phosphor glyph (the pildora style's icon font, or the notch's).
pub(super) fn ph(glyph: &str, size: f32) -> Element<Msg> {
    ui::text(glyph).with(|s| {
        s.font = Some(if look::on() { ui::Font::Phosphor } else { ui::Font::Icons });
        s.font_size = Some(size);
        s.font_weight = Some(FontWeight::Normal);
    })
}

pub(super) const PH_CHECK: &str = "\u{e182}";
const PH_RESET: &str = "\u{e038}";
pub(super) const PH_CARET_LEFT: &str = "\u{e138}";
pub(super) const PH_CARET_RIGHT: &str = "\u{e13a}";
pub(super) const PH_CARET_UP: &str = "\u{e13c}";
pub(super) const PH_CARET_DOWN: &str = "\u{e136}";

/// One choice out of a few, as a pill of buttons.
pub fn select(key: &'static str, current: &str, options: &[(&'static str, &'static str, &'static str)]) -> Element<Msg> {
    select_then(key, current, options, None)
}

/// `select` that also sends `then` with the choice.
fn select_then(key: &'static str, current: &str, options: &[(&'static str, &'static str, &'static str)], then: Option<Msg>) -> Element<Msg> {
    if look::on() {
        return select_look(key, current, options, then, f32::MAX);
    }
    select_box(ui::row(select_buttons(key, current, options, then)).spacing(2.0))
}

/// `select` in as many lines as it takes to be `max` wide at most.
pub(super) fn select_wrapped(key: &'static str, current: &str, options: &[(&'static str, &'static str, &'static str)], max: f32) -> Element<Msg> {
    if look::on() {
        return select_look(key, current, options, None, max);
    }
    select_box(flow(select_buttons(key, current, options, None), max - 6.0, 2.0, 2.0))
}

fn select_look(
    key: &'static str,
    current: &str,
    options: &[(&'static str, &'static str, &'static str)],
    then: Option<Msg>,
    room: f32,
) -> Element<Msg> {
    let choices = options.iter().map(|(value, es, en)| {
        let msg = set(key, Val::Str((*value).into()));
        let msg = match &then {
            Some(m) => Msg::Many(vec![msg, m.clone()]),
            None => msg,
        };
        look::Choice { icon: look::picture(key, value), ..look::Choice::new(tr(es, en), *value == current, msg, format!("settings_seg_{key}_{value}")) }
    });
    look::segments(key, choices.collect(), room)
}

fn select_buttons(
    key: &'static str,
    current: &str,
    options: &[(&'static str, &'static str, &'static str)],
    then: Option<Msg>,
) -> Vec<Element<Msg>> {
    let pill = t::pildora();
    options
        .iter()
        .map(|(value, es, en)| {
            let text = tr(es, en);
            let selected = *value == current;
            let b = ui::row(vec![ui::text(text).with(|s| s.font_size = Some(13.0)).expand(true)])
                .with(|s| {
                    s.padding = Edges::vh(6.0, 14.0);
                    s.radius = Radius::all(9.0);
                    if selected {
                        s.background = Some(t::accent());
                        s.color = Some(t::accent_fg());
                        s.font_weight = Some(if pill { FontWeight::Medium } else { FontWeight::Bold });
                    }
                })
                .key(format!("settings_seg_{key}_{value}"));
            if selected {
                b
            } else {
                let msg = set(key, Val::Str((*value).into()));
                b.hover(Style { background: Some(t::hover()), ..Style::new() })
                    .on_click(match &then {
                        Some(m) => Msg::Many(vec![msg, m.clone()]),
                        None => msg,
                    })
            }
        })
        .collect()
}

/// The sides the bar can take with this style (`BarPos::shown`).
fn position_control(st: &State, s: &Settings) -> Element<Msg> {
    let mut sides = [("left", "Izquierda", "Left"), ("top", "Arriba", "Top"), ("right", "Derecha", "Right"), ("bottom", "Abajo", "Bottom")];
    if look::on() {
        // Top is the usual one there.
        sides.swap(0, 1);
    }
    let at = |v: &str| BarPos::parse(v).map_or(BarPos::Left, BarPos::shown);
    let options: Vec<_> = sides.into_iter().filter(|(v, ..)| at(v).as_str() == *v).collect();
    if look::on() {
        return look::sides(&options, at(s.bar_position()).as_str(), row_width(st));
    }
    select("bar.position", at(s.bar_position()).as_str(), &options)
}

fn select_box(buttons: Element<Msg>) -> Element<Msg> {
    let pill = t::pildora();
    buttons
        .with(|s| {
            s.padding = Edges::all(3.0);
            s.radius = Radius::all(12.0);
            s.background = Some(if pill { super::pildora::tokens::surface2() } else { t::fg().transparentize(0.94) });
        })
        .halign(Align::End)
        .valign(Align::Center)
        .nav(ui::Nav::Pick)
}

/// The number with its unit, if it has one.
fn stepper_value(key: &str, value: i64) -> String {
    match key {
        "notifications.timeout" => format!("{value} s"),
        "sound.volume_step" => format!("{value}%"),
        "recorder.countdown" => format!("{value} s"),
        // By the cores there are.
        "recorder.captions.threads" if value == 0 => "Auto".into(),
        _ => value.to_string(),
    }
}

pub fn stepper(key: &'static str, value: i64, lo: i64, hi: i64) -> Element<Msg> {
    if look::on() {
        let to = |v: i64| (lo..=hi).contains(&v).then(|| set(key, Val::Int(v)));
        return look::stepper(key, to(value - 1), stepper_value(key, value), to(value + 1));
    }
    let step = |icon: &str, to: i64, enabled: bool, name: &str| {
        let b = ui::row(vec![glyph(icon, 16.0).expand(true)])
            .with(|s| {
                s.width = Some(32.0);
                s.height = Some(32.0);
                s.radius = Radius::all(if t::pildora() { 16.0 } else { 10.0 });
                s.background = Some(t::button_bg());
                if !enabled {
                    s.color = Some(t::fg().transparentize(0.7));
                }
            })
            .key(format!("settings_step_{key}_{name}"));
        if enabled {
            b.hover(Style { background: Some(t::hover()), ..Style::new() })
                .on_click(set(key, Val::Int(to)))
        } else {
            b
        }
    };
    ui::row(vec![
        step(ICON_MINUS, value - 1, value > lo, "minus"),
        label(stepper_value(key, value), 15.0)
            .with(|s| {
                s.min_width = Some(40.0);
                s.font_weight = Some(FontWeight::Bold);
            })
            .halign(Align::Center),
        step(ICON_PLUS, value + 1, value < hi, "plus"),
    ])
    .spacing(6.0)
    .halign(Align::End)
    .valign(Align::Center)
    .nav(ui::Nav::Step)
}

/// Slider for a Float key over `lo..=hi`, rounded to `step`.
pub fn slider(key: &'static str, value: f64, lo: f64, hi: f64, step: f64, unit: &str) -> Element<Msg> {
    // To the right, warmer, like the dashboard's and GNOME's.
    let (lo, hi) = if key == "display.night_temp" { (hi, lo) } else { (lo, hi) };
    let span = hi - lo;
    let frac = if span == 0.0 { 0.0 } else { ((value - lo) / span).clamp(0.0, 1.0) as f32 };
    let decimals = if step >= 1.0 { 0 } else if step >= 0.1 { 1 } else { 2 };
    slider_shown(key, frac, format!("{value:.decimals$}{unit}"), move |v| {
        let raw = lo + f64::from(v.clamp(0.0, 1.0)) * span;
        Msg::Setting(key, Val::Float((raw / step).round() * step))
    })
}

/// A 200 px slider and its value; the 12a slider in pildora.
pub(super) fn slider_shown(
    key: &'static str,
    frac: f32,
    shown: String,
    on_change: impl Fn(f32) -> Msg + Send + Sync + 'static,
) -> Element<Msg> {
    if look::on() {
        return look::slider(format!("settings_slider_{key}"), frac, shown, None, on_change);
    }
    let bar = if t::pildora() {
        let mut bar = super::pildora::widgets::slider(format!("{WINDOW}/{key}"), frac, 24.0, on_change);
        // The wheel is the page's: going down it, the slider that came under
        // the pointer changed on its own.
        bar.on_scroll = None;
        let bar = bar.nav(ui::Nav::Level(frac));
        grooved(bar, super::pildora::tokens::TRACK)
    } else {
        let bar = ui::slider(frac, ui::Direction::Row, track_color(), t::accent(), 6.0, on_change)
            .key(format!("settings_slider_{key}"));
        grooved(bar, 6.0)
    };
    ui::row(vec![
        bar.with(|s| s.width = Some(200.0)).valign(Align::Center),
        label(shown, 13.0).with(|s| s.min_width = Some(44.0)),
    ])
    .spacing(12.0)
    .halign(Align::End)
    .valign(Align::Center)
}

/// A field whose placeholder (an example, or the value it inherits) is
/// Text 2, 4.5:1 or more on the field: the engine draws placeholders at
/// half the text color, 3.3:1 on the light field. The placeholder becomes
/// a label under the see-through input, gone once there is a value (the
/// value itself is Text 1). The box (fill, outline, size) moves to the
/// wrapper; the input keeps its padding and font.
pub fn placeheld(mut input: Element<Msg>) -> Element<Msg> {
    let text = match &mut input.kind {
        Kind::Input { value, placeholder, .. } if value.is_empty() && !placeholder.is_empty() => std::mem::take(placeholder),
        _ => return input,
    };
    let mut boxed = std::mem::replace(&mut input.style, Style::new());
    let pad = std::mem::take(&mut boxed.padding);
    input.style = Style {
        padding: pad,
        color: boxed.color,
        font: boxed.font,
        font_size: boxed.font_size,
        font_weight: boxed.font_weight,
        ..Style::new()
    };
    let label = ui::text_with(text, Ellipsize::End, false, None)
        .with(|s| {
            s.color = Some(t::muted());
            s.font = boxed.font;
            s.font_size = boxed.font_size;
            s.margin = Edges { top: 0.0, right: pad.right, bottom: 0.0, left: pad.left };
        })
        .halign(Align::Start)
        .valign(Align::Center);
    let (halign, valign, expand) = (input.halign, input.valign, input.expand);
    let tooltip = input.tooltip.take();
    let transition = input.transition.take();
    input.halign = Align::Fill;
    input.valign = Align::Fill;
    input.expand = false;
    let mut wrapper = ui::overlay(vec![label, input]).style(boxed);
    wrapper.halign = halign;
    wrapper.valign = valign;
    wrapper.expand = expand;
    wrapper.tooltip = tooltip;
    wrapper.transition = transition;
    wrapper
}

/// Single-line field for a Text key; `Msg::Input(key, text)` saves as you type.
pub fn text_field(key: &'static str, value: &str, placeholder: &str) -> Element<Msg> {
    let mut input = ui::input(key, value, placeholder, move |v| Msg::Input(key, v), None)
        .style(field_style(card_color()))
        .with(|s| {
            s.padding = Edges::vh(7.0, 11.0);
            s.width = Some(260.0);
        })
        .halign(Align::End)
        .valign(Align::Center);
    if let Kind::Input { autofocus, .. } = &mut input.kind {
        *autofocus = false;
    }
    placeheld(input)
}

/// The watermark name and its switch (`other.screenshot_watermark_on`):
/// off, Super+S saves the capture without the pill and the editor starts
/// without it.
fn watermark_control(_st: &State, s: &Settings) -> Element<Msg> {
    let on = s.get("other.screenshot_watermark_on").as_bool().unwrap_or(false);
    let field = text_field(
        "other.screenshot_watermark",
        s.get("other.screenshot_watermark").as_str().unwrap_or(""),
        crate::services::screenshot::edit::default_name(),
    )
    .with(|st| {
        st.width = Some(200.0);
        if !on {
            st.opacity = 0.5;
        }
    });
    ui::row(vec![field, switch("other.screenshot_watermark_on", on)])
        .spacing(12.0)
        .halign(Align::End)
        .valign(Align::Center)
}

/// Rows of `columns` cells (avatar picker and any other grid).
/// `grid` with as many columns, up to `columns`, as fit in `room`.
pub fn grid_in(cells: Vec<Element<Msg>>, columns: usize, spacing: f32, room: f32) -> Element<Msg> {
    let cells: Vec<(f32, Element<Msg>)> = cells.into_iter().map(natural_width).collect();
    let fits = |n: usize| cells.chunks(n).all(|c| c.iter().map(|m| m.0).sum::<f32>() + spacing * (c.len() - 1) as f32 <= room + ui::give(c.len() - 1));
    let n = (1..=columns.max(1)).rev().find(|n| fits(*n)).unwrap_or(1);
    grid(cells.into_iter().map(|m| m.1).collect(), n, spacing)
}

pub fn grid(cells: Vec<Element<Msg>>, columns: usize, spacing: f32) -> Element<Msg> {
    let mut rows = Vec::new();
    let mut it = cells.into_iter().peekable();
    while it.peek().is_some() {
        rows.push(ui::row(it.by_ref().take(columns.max(1)).collect()).spacing(spacing));
    }
    ui::column(rows).spacing(spacing)
}

fn swatches(current: &str) -> Element<Msg> {
    let cells = cfg::ACCENTS
        .iter()
        .map(|name| {
            let selected = *name == current;
            let color = t::accent_color(name);
            let mark = glyph(if selected { ICON_CHECK } else { "" }, 15.0).with(|s| {
                s.color = Some(if *name == "custom" {
                    Color::hex(if luminance(color) > 0.3 { 0x171717 } else { 0xffffff })
                } else if *name == "mono" || t::midnight() {
                    t::bg()
                } else {
                    Color::hex(0x171717)
                })
            });
            swatch(color, mark, selected, accent_name(name))
                .on_click(set("bar.accent", Val::Str((*name).into())))
                .key(format!("settings_accent_{name}"))
        })
        .collect();
    dots_row(ui::row(cells).spacing(2.0)).nav(ui::Nav::Grid(format!("settings_accent_{current}").into()))
}

/// The dots end where the other controls do; the ring goes past.
pub fn dots_row(dots: Element<Msg>) -> Element<Msg> {
    if look::on() {
        return dots.halign(Align::End).valign(Align::Center);
    }
    dots.halign(Align::End).valign(Align::Center).with(|s| s.margin.right = -4.0)
}

/// A color to pick, with a ring while it is the one in use.
pub fn swatch(color: Color, mark: Element<Msg>, selected: bool, name: &'static str) -> Element<Msg> {
    if look::on() {
        return look::swatch(color, mark, selected, name);
    }
    let dot = ui::row(vec![mark.expand(true)]).with(|s| {
        s.width = Some(24.0);
        s.height = Some(24.0);
        s.radius = Radius::all(12.0);
        s.background = Some(color);
    });
    ui::row(vec![dot])
        .with(|s| {
            s.padding = Edges::all(2.0);
            s.radius = Radius::all(15.0);
            s.border_width = 2.0;
            s.border_color = Some(if selected { t::fg().transparentize(0.2) } else { Color::TRANSPARENT });
        })
        .hover(Style { border_color: Some(t::fg().transparentize(0.6)), ..Style::new() })
        .tooltip(name)
}

fn accent_name(name: &str) -> &'static str {
    match name {
        "blue" => tr("Azul", "Blue"),
        "teal" => tr("Turquesa", "Teal"),
        "green" => tr("Verde", "Green"),
        "yellow" => tr("Amarillo", "Yellow"),
        "orange" => tr("Naranja", "Orange"),
        "red" => tr("Rojo", "Red"),
        "magenta" => tr("Magenta", "Magenta"),
        "purple" => tr("Morado", "Purple"),
        "custom" => tr("Propio", "Custom"),
        _ if t::midnight() => tr("Azul de Midnight", "Midnight blue"),
        _ if t::pildora() => tr("Azul de Píldora", "Pill blue"),
        _ => tr("Gris (original)", "Gray (original)"),
    }
}

/// The custom accent: its swatch and the hex field (saved once it is a
/// color; meanwhile the field keeps the draft).
fn accent_hex_control(_st: &State, s: &Settings) -> Element<Msg> {
    let current = s.get("bar.accent_color").as_str().unwrap_or(cfg::DEFAULT_ACCENT_COLOR).to_owned();
    let draft = accent_draft();
    let valid = draft.as_deref().is_none_or(|d| cfg::parse_hex(d).is_some());
    let mut input = ui::input(ACCENT_INPUT, draft.unwrap_or(current), "#ff8fab", |v| Msg::Input(ACCENT_INPUT, v), None)
        .style(field_style(card_color()))
        .with(|st| {
            st.padding = Edges::vh(7.0, 11.0);
            st.font = Some(ui::Font::Mono);
            st.width = Some(120.0);
            if !valid {
                st.color = Some(t::red());
            }
        })
        .valign(Align::Center);
    if let Kind::Input { autofocus, .. } = &mut input.kind {
        *autofocus = false;
    }
    let input = placeheld(input);
    let dot = ui::row(vec![]).with(|st| {
        st.width = Some(24.0);
        st.height = Some(24.0);
        st.radius = Radius::all(12.0);
        st.background = Some(Color::hex(s.accent_rgb()));
    });
    ui::row(vec![dot.valign(Align::Center), input]).spacing(10.0).halign(Align::End).valign(Align::Center)
}

/// Ajustes → Barra → Opacidad, in percent.
fn opacity_control(_st: &State, s: &Settings) -> Element<Msg> {
    let v = f64::from(s.bar_opacity());
    let frac = ((v - 0.4) / 0.6).clamp(0.0, 1.0) as f32;
    slider_shown("bar.opacity", frac, format!("{:.0}%", v * 100.0), |f| {
        let raw = 0.4 + 0.6 * f64::from(f.clamp(0.0, 1.0));
        Msg::Setting("bar.opacity", Val::Float((raw * 20.0).round() / 20.0))
    })
}

/// Ajustes → Barra → Horas: picking one goes back to the default format.
fn clock_hours_control(_st: &State, s: &Settings) -> Element<Msg> {
    select_then(
        "bar.clock_hours",
        s.get("bar.clock_hours").as_str().unwrap_or("auto"),
        &[("auto", "Automático", "Automatic"), ("24", "24 h", "24 h"), ("12", "12 h", "12 h")],
        Some(set("bar.clock_format", Val::Str(cfg::DEFAULT_CLOCK.into()))),
    )
}

fn clock_seconds_control(_st: &State, s: &Settings) -> Element<Msg> {
    let on = s.get("bar.clock_seconds").as_bool().unwrap_or(false) && s.clock_format() == cfg::DEFAULT_CLOCK;
    switch_with(
        on,
        Msg::Many(vec![
            set("bar.clock_format", Val::Str(cfg::DEFAULT_CLOCK.into())),
            set("bar.clock_seconds", Val::Bool(!on)),
        ]),
        "settings_sw_bar.clock_seconds".into(),
    )
}

/// Clock presets (strftime); each one shows itself.
pub const CLOCK_PRESETS: &[&str] = &["%H:%M", "%I:%M %p", "%-I:%M", "%H:%M %a", "%a %d %H:%M"];

/// The time the examples of a format are written with. In a test it stands still: two pictures of a
/// page are the same whatever the second they are taken in.
pub fn sample_time() -> chrono::DateTime<chrono::Local> {
    #[cfg(not(test))]
    return chrono::Local::now();
    #[cfg(test)]
    chrono::TimeZone::with_ymd_and_hms(&chrono::Local, 2026, 12, 28, 20, 48, 36).unwrap()
}

fn clock_control(st: &State, s: &Settings) -> Element<Msg> {
    let now = sample_time();
    let current = s.clock_format();
    // The default follows Horas and Segundos (and the style): it can come out
    // as another preset, and one button is enough for the two.
    let builtin = cfg::builtin_clock(s.clock_12h(t::pildora()), s.get("bar.clock_seconds") == Val::Bool(true));
    let mut in_use = String::new();
    let presets: Vec<Element<Msg>> = CLOCK_PRESETS
        .iter()
        .filter(|fmt| **fmt == cfg::DEFAULT_CLOCK || **fmt != builtin)
        .map(|fmt| {
            let shown = if *fmt == cfg::DEFAULT_CLOCK { builtin } else { fmt };
            let selected = *fmt == current || shown == current;
            let preview = cfg::format_clock(shown, &now).unwrap_or_default();
            let content = ui::text(preview).with(|s| {
                s.font_size = Some(15.0);
                s.font_weight = Some(FontWeight::Bold);
                s.padding = Edges::vh(8.0, 6.0);
            });
            let b = raised_button(
                content,
                Msg::Input(CLOCK_INPUT, (*fmt).into()),
                format!("settings_clock_{fmt}"),
                12.0,
            );
            if selected {
                in_use = format!("settings_clock_{fmt}");
                if look::on() {
                    return look::chosen(b).nav(ui::Nav::Picture);
                }
                b.with(|s| {
                    s.shadows.push(ui::Shadow { x: 0.0, y: 0.0, blur: 0.0, spread: 2.0, color: t::accent(), inset: true })
                })
            } else {
                b
            }
            .nav(ui::Nav::Picture)
        })
        .collect();
    let draft = clock_draft();
    let value = draft.clone().unwrap_or_else(|| current.clone());
    let preview = match cfg::format_clock(&value, &now) {
        Some(p) if draft.is_none() || cfg::clock_format_valid(&value) => {
            ui::text(p).with(|s| s.font_size = Some(13.0))
        }
        _ => ui::text(tr("Formato inválido", "Invalid format")).with(|s| {
            s.font_size = Some(13.0);
            s.color = Some(t::red());
        }),
    };
    let mut input = ui::input(
        CLOCK_INPUT,
        value,
        "%H:%M",
        |v| Msg::Input(CLOCK_INPUT, v),
        Some(Msg::Submit(CLOCK_INPUT)),
    )
    .style(field_style(card_color()))
    .with(|s| {
        s.padding = Edges::vh(7.0, 11.0);
        s.font = Some(ui::Font::Mono);
        s.width = Some(220.0);
    });
    if let Kind::Input { autofocus, .. } = &mut input.kind {
        *autofocus = false;
    }
    let input = placeheld(input);
    // All the presets in one row of equal cells; on a narrow screen as many
    // per row as fit, still equal, and the preview under the field.
    let room = row_width(st);
    let mut widest = 0.0f32;
    let presets: Vec<_> = presets
        .into_iter()
        .map(|p| {
            let (w, p) = natural_width(p);
            widest = widest.max(w);
            p
        })
        .collect();
    let columns = (((room + 6.0) / (widest + 6.0)).floor() as usize).clamp(1, presets.len().max(1));
    let mut rows = Vec::new();
    let mut it = presets.into_iter().peekable();
    while it.peek().is_some() {
        let mut cells: Vec<_> = it.by_ref().take(columns).collect();
        cells.resize_with(columns, ui::spacer);
        rows.push(ui::row(cells).spacing(6.0).homogeneous(true));
    }
    let field = ui::row(vec![input, preview.valign(Align::Center).halign(Align::Start)]).spacing(14.0);
    let (w, field) = natural_width(field);
    let field = if w > room {
        let ui::Kind::Box { children, .. } = field.kind else { unreachable!() };
        ui::column(children).spacing(8.0)
    } else {
        field
    };
    let presets = ui::column(rows).spacing(6.0).nav(ui::Nav::Grid(in_use.into()));
    ui::column(vec![presets, field]).spacing(10.0)
}

const AVATAR_CELL: f32 = 56.0;
const AVATAR_COLUMNS: usize = 9;

fn avatar_control(st: &State, s: &Settings) -> Element<Msg> {
    let data = st.topic("avatars");
    let current = s.avatar();
    let cell = |child: Element<Msg>, selected: bool, msg: Msg, key: String, tip: String| {
        ui::row(vec![child])
            .with(|s| {
                s.padding = Edges::all(3.0);
                s.radius = Radius::all(AVATAR_CELL / 2.0 + 5.0);
                s.border_width = 2.0;
                s.border_color = Some(if selected { t::accent() } else { Color::TRANSPARENT });
            })
            .hover(Style { border_color: Some(t::fg().transparentize(0.6)), ..Style::new() })
            .on_click(msg)
            .key(key)
            .tooltip(tip)
            .nav(ui::Nav::Picture)
    };
    let round = |e: Element<Msg>| {
        e.with(|s| {
            s.width = Some(AVATAR_CELL);
            s.height = Some(AVATAR_CELL);
            s.radius = Radius::all(AVATAR_CELL / 2.0);
            s.background = Some(t::widget_bg());
        })
    };
    // First cell: the bar's default avatar (the one it shows without a choice).
    let default = super::assets_dir().join(super::bar::AVATAR);
    let default = if default.is_file() {
        round(ui::image(default, true))
    } else {
        round(ui::row(vec![glyph(ICON_ARCH, 24.0).expand(true)]))
    };
    let mut cells = vec![cell(
        default,
        current.is_empty(),
        set("bar.avatar", Val::Str(String::new())),
        "settings_avatar_none".into(),
        tr("Avatar predeterminado", "Default avatar").into(),
    )];
    let items = data["items"].as_array().map(Vec::as_slice).unwrap_or(&[]);
    let mut in_use = "settings_avatar_none".to_owned();
    for (i, it) in items.iter().enumerate() {
        let path = it["path"].as_str().unwrap_or("");
        let thumb = it["thumb"].as_str().unwrap_or("");
        let img = if thumb.is_empty() {
            round(ui::row(vec![]))
        } else {
            round(ui::image(thumb, true))
        };
        let name = std::path::Path::new(path)
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        if path == current {
            in_use = format!("settings_avatar_{i}");
        }
        cells.push(cell(
            img,
            path == current,
            set("bar.avatar", Val::Str(path.into())),
            format!("settings_avatar_{i}"),
            name,
        ));
    }
    let nav = ui::Nav::Grid(in_use.into());
    // Up to nine in a row, as many as fit (a narrow panel takes fewer).
    let room = row_width(st);
    let (columns, gap) = if look::on() { look::spread(room, AVATAR_CELL + 10.0, 4.0) } else { (AVATAR_COLUMNS, 4.0) };
    let mut rows = vec![grid_in(cells, columns, gap, room).nav(nav)];
    let note = if data.is_null() {
        Some(tr("Buscando imágenes en ~/Pictures…", "Looking for images in ~/Pictures…"))
    } else if items.is_empty() {
        Some(tr("No hay imágenes en ~/Pictures", "No images in ~/Pictures"))
    } else {
        None
    };
    if let Some(n) = note {
        rows.push(muted(n, 12.0));
    }
    ui::column(rows).spacing(4.0)
}

pub(super) fn control(entry: &Entry, st: &State, s: &Settings) -> Element<Msg> {
    if look::on() && entry.id == "theme" {
        let now = if s.theme_auto() == "off" { s.s("bar.theme") } else { s.theme_auto().to_owned() };
        return look::themes(&now, row_width(st));
    }
    if !query().trim().is_empty() && p2::unknown(entry.id, st) {
        return so::text_button(ic::SETTINGS, tr("Abrir", "Open"), go_to(entry.section), &format!("settings_open_{}", entry.id));
    }
    if let Some(live) = p3::gnome_control(entry.id, st) {
        return live;
    }
    match &entry.ctl {
        Ctl::Switch(key) => switch(key, s.get(key).as_bool().unwrap_or(false)),
        Ctl::Select(key, all) => select(key, s.get(key).as_str().unwrap_or(""), all),
        Ctl::Stepper(key) => {
            let (lo, hi) = match cfg::def(key).map(|d| d.kind) {
                Some(cfg::Kind::Int(lo, hi)) => (lo, hi),
                _ => (0, 100),
            };
            stepper(key, s.get(key).as_int().unwrap_or(lo), lo, hi)
        }
        Ctl::Slider(key, step, unit) => {
            let (lo, hi) = match cfg::def(key).map(|d| d.kind) {
                Some(cfg::Kind::Float(lo, hi)) => (lo, hi),
                _ => (0.0, 1.0),
            };
            slider(key, s.get(key).as_float().unwrap_or(lo), lo, hi, *step, unit)
        }
        Ctl::Text(key, placeholder) => text_field(key, s.get(key).as_str().unwrap_or(""), placeholder),
        Ctl::Custom(f) => f(st, s),
    }
}

pub(super) fn setting_row(entry: &Entry, st: &State, s: &Settings) -> Element<Msg> {
    // The hints only feed the search.
    // The page of the one bar says already that they are its pieces.
    let name = if look::on() && matches!(entry.id, "notch_pieces" | "order") { tr("Orden", "Order") } else { entry.label() };
    let texts = label(name, 14.0)
        .with(|s| s.font_weight = Some(FontWeight::Bold))
        .valign(Align::Center)
        .expand(true);
    // On a narrow screen (a turned monitor) a control that leaves its
    // label too little room goes under it, and a choice that still
    // doesn't fit takes more lines.
    let room = row_width(st);
    // In the look a choice goes beside its name, and Posición is drawn.
    let wide = match entry.id {
        "position" | "player" if look::on() => entry.id == "position",
        "ws_style" => ws::drawn(s),
        _ => entry.wide,
    };
    let ctl = control(entry, st, s);
    // What goes under its name anyway is not measured: the shortcuts are a
    // long list, viewed each frame while an example goes.
    let (width, mut ctl) = if wide && !matches!(entry.ctl, Ctl::Select(..)) { (0.0, ctl) } else { natural_width(ctl) };
    let under = wide || width + 16.0 + TEXT_MIN > room;
    if let Ctl::Select(key, all) = &entry.ctl {
        if under && width > room && !p3::gnome_keeps(entry.id) {
            ctl = select_wrapped(key, s.get(key).as_str().unwrap_or(""), all, room).halign(Align::Start);
        }
    }
    if under && !wide {
        ctl = ctl.halign(Align::Start);
    }
    if !enabled(entry.id) || !available(entry.id, st) {
        // Dimmed, and a layer on top takes the clicks.
        let (h, v) = (ctl.halign, ctl.valign);
        ctl = ui::overlay(vec![ctl.with(|s| s.opacity = 0.4), ui::spacer().on_click(Msg::Many(Vec::new()))])
            .halign(h)
            .valign(v);
    }
    let corner = match entry.id {
        "net_wifi" => p2::wifi_corner(st),
        "bt_available" => p2::bt_scan_corner(st),
        "k_shortcuts" => p3::keys_corner(st),
        "win_rules" => rules::corner(st),
        _ => Vec::new(),
    };
    let body = if under {
        let title = if corner.is_empty() { texts } else { ui::row(std::iter::once(texts).chain(corner).collect()).spacing(8.0) };
        ui::column(vec![title, ctl]).spacing(12.0)
    } else {
        ui::row(vec![texts, ctl]).spacing(16.0)
    };
    let body = body.key(format!("settings_row_{}", entry.id)).nav(ui::Nav::Row);
    if look::on() {
        return look::row(body);
    }
    body.with(|s| {
        s.padding = Edges::vh(11.0, 16.0);
        s.min_height = Some(36.0);
        s.radius = Radius::all(14.0);
        s.background = Some(t::widget_bg());
    })
}

/// A category's icon and name, 12 px of padding on each side.
fn nav_content(icon: &str, title: &str) -> Element<Msg> {
    ui::row(vec![glyph(icon, 18.0).with(|s| s.min_width = Some(22.0)), label(title, 14.0)])
        .spacing(10.0)
        .with(|s| s.padding = Edges::vh(NAV_PAD, 12.0))
}

fn go_to(section: usize) -> Msg {
    Msg::Many(vec![Msg::SetUi(SECTION_KEY, section as i64), Msg::Input(SEARCH, String::new())])
}

/// Up and Down go through the categories (`focus` takes Tab into the rows).
pub fn key(st: &State, key: &ui::KeyPress) -> Option<Msg> {
    let Page::Section(at) = page(st) else { return None };
    let at = nav_place(at);
    let n = nav_order().count();
    let next = match key {
        ui::KeyPress::Down | ui::KeyPress::Tab => at + 1,
        ui::KeyPress::Up | ui::KeyPress::BackTab => at + n - 1,
        _ => return None,
    };
    nav_order().nth(next % n).map(|(i, _)| go_to(i))
}

/// Escape empties the search before it closes the window (and before that,
/// `focus` leaves the row).
pub fn escape(window: &str) -> Option<Msg> {
    if window == WINDOW && rules::picking() {
        return Some(Msg::Rules(rules::Act::Pick(false)));
    }
    (window == WINDOW && !query().is_empty()).then(|| Msg::Input(SEARCH, String::new()))
}

/// `icons`: the narrow sidebar, the category's icon alone (same padding,
/// same highlight).
/// The key of the page that is open, in the list at the side.
pub fn nav_key(st: &State) -> String {
    format!("settings_nav_{}", SECTIONS[landing(st.ui(SECTION_KEY).max(0) as usize)].id)
}
fn nav_item(i: usize, sec: &Section, active: bool, icons: bool, bar: BarPos) -> Element<Msg> {
    let content = || {
        if icons {
            ui::row(vec![glyph(sec.icon(bar), 18.0).with(|s| s.min_width = Some(22.0))]).with(|s| s.padding = Edges::vh(NAV_PAD, 12.0))
        } else {
            nav_content(sec.icon(bar), sec.title())
        }
    };
    let content = if active {
        // A name fading from a weight to the other reads twice.
        let bold = content().with(|s| s.font_weight = Some(FontWeight::Bold));
        ui::overlay(vec![content().shows(Shows::Moving), bold.shows(Shows::AtRest)])
    } else {
        content()
    };
    flat_button(content, go_to(i), format!("settings_nav_{}", sec.id), 12.0).transition(format!("settings-nav-{}", sec.id))
}

/// The categories, `on` the one on screen: its highlight is a layer under all
/// of them, where it slides to the next one (view transition).
fn nav_column(on: Option<usize>, side: f32, bar: BarPos) -> Element<Msg> {
    let item = |at: usize, (i, sec): (usize, &'static Section)| nav_item(i, sec, on == Some(at), side < SIDEBAR, bar);
    let tall = nav_order().next().map_or(0.0, |first| measured(item(0, first), side).0);
    let back = nav_order().enumerate().map(|(at, _)| {
        let e = ui::row(vec![]).with(|s| s.height = Some(tall));
        if on != Some(at) {
            return e;
        }
        e.transition_under(NAV_HIGHLIGHT).with(|s| {
            s.background = Some(t::fg().transparentize(0.88));
            s.radius = Radius::all(12.0);
        })
    });
    let items = nav_order().enumerate().map(|(at, s)| item(at, s));
    let column = |list: Vec<Element<Msg>>| ui::column(list).spacing(NAV_GAP);
    ui::overlay(vec![column(back.collect()), column(items.collect())])
}

fn search_box(q: &str) -> Element<Msg> {
    let input = ui::input(
        SEARCH,
        q,
        "",
        |v| Msg::Input(SEARCH, v),
        Some(Msg::Submit(SEARCH)),
    )
    .with(|s| s.padding = Edges::vh(4.0, 0.0))
    .expand(true);
    if look::on() {
        return look::search(placeheld(input));
    }
    search_frame(placeheld(input))
}

fn search_frame(inside: Element<Msg>) -> Element<Msg> {
    let icon = glyph(ICON_SEARCH, 14.0).with(|s| s.color = Some(t::fg().transparentize(0.3)));
    ui::row(vec![icon, inside])
        .spacing(10.0)
        .style(field_style(t::bg()))
        // 22 px on the right (8 of damage slack + the 13 px corner): the
        // caret's blink repaints the input plus 8 px, and a repaint that cuts
        // the outline's rounded corner comes out 1/255 off the full frame.
        .with(|s| s.padding = Edges { top: 6.0, right: 22.0, bottom: 6.0, left: 14.0 })
        .expand(true)
}

/// Height of `el` laid out `width` wide, and `el` back.
fn measured(el: Element<Msg>, width: f32) -> (f32, Element<Msg>) {
    let probe = ui::column(vec![el])
        .key("settings_measure")
        .with(|s| {
            s.width = Some(width);
            s.font_size = Some(t::FONT_SIZE);
            s.font = look::font();
        })
        .halign(Align::Start)
        .valign(Align::Start);
    let h = ui::locate(&probe, width, 4000.0, "settings_measure").map_or(0.0, |r| r.3);
    let ui::Kind::Box { mut children, .. } = probe.kind else { unreachable!() };
    (h, children.pop().expect("measured child"))
}

/// `State::ui` keys of the page's scroll: the offset in px and the list
/// it belongs to (a category, or a search), so another page starts at 0.
const SCROLL: &str = "settings_scroll";
const SCROLL_LIST: &str = "settings_scroll_list";
/// The key of the list.
pub const LIST: &str = "settings_list";
/// A wheel step, the engine's own, and how long the list takes there.
const SCROLL_STEP: f32 = 48.0;
const SCROLL_MS: u32 = 140;
/// The scroll indicator: 3 px wide, never shorter than this.
const THUMB_W: f32 = 3.0;
const THUMB_MIN: f32 = 24.0;
/// The keys of what scrolls and of the indicator.
const ROWS: &str = "settings_rows";
const THUMB: &str = "settings_scroll_thumb";
/// Rows are built a bit over and under the view: a shadow, a rounded pixel.
const NEAR: f32 = 12.0;
/// And this much further where the list goes, so that not every frame of it has to view new ones.
const AHEAD: f32 = 560.0;
/// How long it waits for rows to be measured, and how often it looks for time for them.
const MEASURES: (u32, u32) = (240, 60);
/// What plays by itself in a row goes this slow while the list is on its way: each step is a view.
const PLAYS: std::time::Duration = std::time::Duration::from_millis(32);

/// Top and length of the scroll indicator for a `view` px window on
/// `content` px scrolled `off`; none when everything is in view.
pub fn thumb(view: f32, content: f32, off: f32) -> Option<(f32, f32)> {
    let max = content - view;
    if max < 1.0 || view <= 0.0 {
        return None;
    }
    let len = (view * view / content).clamp(THUMB_MIN.min(view), view);
    Some(((off.clamp(0.0, max) / max * (view - len)).round(), len.round()))
}

/// Which list the scroll offset is for: the category, or (negative) the
/// search being shown.
fn list_id(section: usize, query: Option<&str>) -> i64 {
    match query {
        None => section as i64,
        Some(q) => {
            use std::hash::{Hash, Hasher};
            let mut h = std::collections::hash_map::DefaultHasher::new();
            q.trim().hash(&mut h);
            -((h.finish() >> 1) as i64) - 1
        }
    }
}

/// Something of a page's list, built only while it is in view: of the rest
/// what counts is how tall it is.
struct Item<'a> {
    /// What it is, to remember its height by.
    id: (Chrome, &'static str),
    /// Its name in the transitions.
    name: String,
    /// What its height goes by, besides the window: the value of its setting.
    /// None: by anything (a list of networks), so until something is `heard`.
    by: Option<u64>,
    build: Box<dyn Fn() -> Element<Msg> + 'a>,
}

/// What a row is dressed in: the same one is not as tall in each.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Chrome {
    Title,
    FirstTitle,
    Row,
    /// Without its name.
    Bare,
}

/// What the height of every row goes by: the width of the list, the scale of
/// the monitor (with the size of the text), the look and the language.
type Around = (u32, u32, [bool; 4]);

thread_local! {
    /// The rows that were measured, on each monitor, and with what (`Item::by`).
    static HEIGHTS: RefCell<std::collections::HashMap<(Around, Chrome, &'static str), (u64, f32)>> = RefCell::default();
    /// How many times something was `heard`.
    static HEARD: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    /// The list that was shown last, for its offset to start where it is.
    static SHOWN: std::cell::Cell<Option<i64>> = const { std::cell::Cell::new(None) };
    static WHOLE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// What a view may take to measure rows that are out of it.
    pub(super) static SPARE: std::cell::Cell<std::time::Duration> = const { std::cell::Cell::new(std::time::Duration::from_micros(800)) };
}

/// The list as it was viewed last: moved, it is viewed again only for what is not in it.
#[derive(Clone, Copy)]
struct Last {
    id: i64,
    /// `HEARD` then.
    heard: u64,
    room: f32,
    content: f32,
    /// Of the indicator.
    len: f32,
    /// Its rows that were built, from where to where in what scrolls.
    built: (f32, f32),
    at: std::time::Instant,
}

thread_local! {
    static LAST: std::cell::Cell<Option<Last>> = const { std::cell::Cell::new(None) };
}

/// What moves in the window while its list goes where the wheel sent it, if nothing else does
/// and all that comes in view was built (`App::glided`).
pub fn glided(st: &State) -> Option<Vec<(&'static str, f32)>> {
    let late = |l: &Last| super::notch::keys::row::playing(st) && ui::transition::now().saturating_duration_since(l.at) >= PLAYS;
    let l = LAST.get().filter(|l| l.heard == HEARD.get() && !late(l) && st.ui(SCROLL_LIST) == l.id && SHOWN.get() == Some(l.id))?;
    let key = format!("{WINDOW}/scroll");
    if WHOLE.get() || tween::resting() || tween::moving_but(WINDOW, &key) {
        return None;
    }
    let most = (l.content - l.room).max(0.0).ceil();
    let to = (st.ui(SCROLL) as f32).clamp(0.0, most);
    // At rest there is no way to go: a view, that also ends whatever else moved.
    if !tween::glides(&key) && tween::shown(&key) == Some(to) {
        return None;
    }
    let off = tween::value(&key, to, SCROLL_MS).clamp(0.0, most);
    let there = off - NEAR >= l.built.0 && off + l.room + NEAR <= l.built.1;
    let (top, _) = thumb(l.room, l.content, off).filter(|t| there && t.1 == l.len)?;
    Some(vec![(ROWS, -off), (THUMB, top)])
}

/// Something changed that a row may show: what typing in the search, scrolling
/// and going to another page are not.
pub fn heard(msg: Option<&Msg>) {
    let same = matches!(msg, Some(Msg::Many(_) | Msg::ScrollUi(..) | Msg::Input(SEARCH, _) | Msg::SetUi(SECTION_KEY, _)));
    if !same {
        HEARD.set(HEARD.get() + 1);
    }
}

/// `f` with every row in the views of the window, also what is scrolled out:
/// for the keyboard, that goes from one to the next.
pub fn whole<T>(f: impl FnOnce() -> T) -> T {
    let was = WHOLE.replace(true);
    let out = f();
    WHOLE.set(was);
    out
}

/// The list is where it has to be in the next view, without going there:
/// what is under the pointer stays under it.
pub fn jump() {
    SHOWN.set(None);
}

/// What the height of a setting's row goes by (`Item::by`).
fn by(e: &Entry, s: &Settings) -> Option<u64> {
    use std::hash::{Hash, Hasher};
    // The desktop's own values; or drawn in a way of their own.
    if crate::session::is_gnome() || matches!(e.id, "position" | "theme" | "player" | "ws_style") {
        return None;
    }
    let key = match &e.ctl {
        Ctl::Switch(_) | Ctl::Text(..) => return Some(0),
        Ctl::Select(key, _) | Ctl::Stepper(key) | Ctl::Slider(key, ..) => key,
        Ctl::Custom(_) => return None,
    };
    let mut h = std::collections::hash_map::DefaultHasher::new();
    match s.get(key) {
        Val::Bool(v) => v.hash(&mut h),
        Val::Int(v) => v.hash(&mut h),
        Val::Float(v) => v.to_bits().hash(&mut h),
        Val::Str(v) => v.hash(&mut h),
    }
    Some(h.finish())
}

/// How tall `el` is in a list `width` wide, and `el` back.
fn tall(el: Element<Msg>, width: f32) -> (f32, Element<Msg>) {
    let expand = el.expand;
    let probe = ui::row(vec![el.expand(true)]).with(|s| {
        s.width = Some(width);
        s.font_size = Some(t::FONT_SIZE);
        s.font = look::font();
    });
    let h = ui::extent(&probe, width).1;
    let ui::Kind::Box { mut children, .. } = probe.kind else { unreachable!() };
    (h, children.pop().expect("measured row").expand(expand))
}

/// The page's rows in a `room` tall window that runs down to the page's
/// bottom padding, cutting the row that goes on, plus a 3 px indicator
/// when there is more than fits. The view keeps the offset (the engine's
/// scroll draws no indicator and does not say where it is): the wheel goes
/// to `on_scroll` and the rows move up by a negative top margin.
/// The first letter of a search finds a hundred rows and a dozen fit: what is
/// out of view is an empty box as tall as the row (`whole`: all of them are
/// built), in its place, so that nothing else changes.
fn scrolled(st: &State, key: String, id: i64, items: Vec<Item>, width: f32, room: f32) -> Element<Msg> {
    /// A name and its control: what a row is taken for until it is measured.
    const USUAL: f32 = 56.0;
    let (gap, gutter) = if look::on() { (look::ROW_GAP, look::GUTTER) } else { (8.0, 6.0) };
    let all = WHOLE.get();
    let saved = if st.ui(SCROLL_LIST) == id { st.ui(SCROLL) as f32 } else { 0.0 };
    let around = (width.to_bits(), ui::scale::global().factor().to_bits(), [look::on(), t::pildora(), t::nosbar(), crate::i18n::english()]);
    let stamp = |item: &Item| item.by.map_or(HEARD.get() << 1, |v| v | 1);
    let measure = |item: &Item, el: Element<Msg>| {
        let (h, el) = tall(el, width - gutter);
        HEIGHTS.with_borrow_mut(|known| {
            // A few monitors and languages: more is somebody trying sizes.
            if known.len() > 4096 {
                known.clear();
            }
            known.insert((around, item.id.0, item.id.1), (stamp(item), h))
        });
        (h, el)
    };
    // The last height of each, and which ones may have another one by now.
    let kept: Vec<_> = HEIGHTS.with_borrow(|known| items.iter().map(|i| known.get(&(around, i.id.0, i.id.1)).copied()).collect());
    let mut heights: Vec<f32> = kept.iter().map(|k| k.map_or(USUAL, |k| k.1)).collect();
    let mut old: Vec<usize> = (0..items.len()).filter(|&i| kept[i].is_none_or(|k| k.0 != stamp(&items[i]))).collect();
    old.sort_by_key(|&i| kept[i].is_some());
    let mut rows: Vec<Option<Element<Msg>>> = items.iter().map(|_| None).collect();
    let mut fresh = vec![false; items.len()];
    // The one that leaves out what is not seen of itself, and where it was when it was built.
    let mut banded = None;
    const AROUND: f32 = 160.0;
    let between = ui::whole(gap);
    let extent = |heights: &[f32]| heights.iter().sum::<f32>() + between * heights.len().saturating_sub(1) as f32;
    let most = |content: f32| (content - room).max(0.0).ceil();
    let mut content = extent(&heights);
    // On its way where the wheel sends it; another page is just there.
    let to = saved.clamp(0.0, most(content));
    let off = {
        if all || tween::resting() {
            to
        } else {
            let key = format!("{WINDOW}/scroll");
            if SHOWN.replace(Some(id)) != Some(id) {
                tween::glide(&key, to, to, 0);
            }
            tween::value(&key, to, SCROLL_MS).clamp(0.0, most(content))
        }
    };
    let far = |on: bool| if on { NEAR + AHEAD } else { NEAR };
    let (over, under) = (far(to < off), far(to > off));
    let time = std::time::Instant::now();
    let mut left = old.into_iter().peekable();
    // A view that was asked for only to measure (below) measures one, whatever it takes.
    let measures = format!("{WINDOW}/measures");
    let mut owed = !all && !tween::resting() && tween::glides(&measures) && !tween::moving_but(WINDOW, &measures);
    // What is in view is always as tall as it is now. Once more if that, or a
    // row out of view that was measured again, moves something.
    for turn in 0..3 {
        let mut y = -off.min(most(content));
        let mut same = true;
        for (i, item) in items.iter().enumerate() {
            let seen = all || (y < room + under && y + heights[i] > -over);
            let long = !all && item.id.1 == "win_rules";
            let moved = long && banded.is_some_and(|at: f32| (at - y).abs() > AROUND * 0.5);
            if seen && (!fresh[i] || moved) {
                if long {
                    rules::BAND.set(Some((-y - over.max(AROUND), room - y + under.max(AROUND))));
                    banded = Some(y);
                }
                let mut el = rows[i].take().filter(|_| !moved).unwrap_or_else(|| (item.build)());
                rules::BAND.set(None);
                if !all && kept[i].is_none_or(|k| k.0 & 1 == 0 || k.0 != stamp(item)) {
                    let (h, back) = measure(item, el);
                    same &= h == heights[i];
                    (heights[i], el) = (h, back);
                }
                (rows[i], fresh[i]) = (Some(el), true);
                let near = y < room + NEAR && y + heights[i] > -NEAR;
                if item.id.1 == "rec_camera_device" && near && !all && !tween::resting() && query().trim().is_empty() {
                    sr::camera_in_view(st);
                }
            }
            y += heights[i] + between;
        }
        // The others wait for a view with time for them: until then they
        // only count in how long the indicator is.
        while !all && turn < 2 && to == off && left.peek().is_some() && (std::mem::take(&mut owed) || time.elapsed() < SPARE.get()) {
            let i = left.next().expect("a row to measure");
            if !fresh[i] {
                // Only how tall it is: with none of its rules.
                rules::BAND.set((items[i].id.1 == "win_rules").then_some((f32::MAX, f32::MIN)));
                let el = (items[i].build)();
                rules::BAND.set(None);
                let h = measure(&items[i], el).0;
                same &= h == heights[i];
                heights[i] = h;
            }
        }
        content = extent(&heights);
        if same {
            break;
        }
    }
    // One that was never measured counts as a usual one, and the indicator had another length with
    // each view that found time for some: a few views more, apart, until there is none.
    if !all && !tween::resting() {
        let unknown = HEIGHTS.with_borrow(|known| items.iter().filter(|i| !known.contains_key(&(around, i.id.0, i.id.1))).count()) as f32;
        if unknown > 0.0 && tween::shown(&measures).is_none() {
            tween::glide(&measures, unknown + 1.0, unknown, MEASURES.0);
        }
        tween::paced(&measures, unknown, MEASURES.0, MEASURES.1);
    }
    // From where to where of what scrolls there is no row left out.
    let mut built = (f32::MIN, f32::MAX);
    let mut y = 0.0;
    for (seen, h) in fresh.iter().zip(&heights) {
        let past = y >= off + room;
        if !seen && past {
            built.1 = y;
            break;
        }
        y += h + between;
        if !seen {
            built.0 = y - between;
        }
    }
    if banded.is_some() {
        built = (built.0.max(off - over.max(AROUND)), built.1.min(off + room + under.max(AROUND)));
    }
    let rows = items.iter().zip(rows).zip(fresh).zip(&heights).map(|(((item, el), seen), h)| match el.filter(|_| seen) {
        Some(el) => el.transition(item.name.clone()),
        None => ui::row(vec![]).with(|s| s.height = Some(*h)).transition(item.name.clone()),
    });
    let mut column = ui::column(rows.collect()).spacing(gap).with(|s| s.padding.right = gutter);
    if all {
        // With nothing left out it is measured as it will be laid out.
        (content, column) = tall(column, width);
    }
    let max = most(content);
    let off = if all { saved.clamp(0.0, max) } else { off.min(max) };
    let list = ui::scroll(key, column.key(ROWS).with(|s| s.margin.top = -off)).with(|s| s.height = Some(room));
    if !all && !tween::resting() {
        LAST.set(None);
    }
    let Some((top, len)) = thumb(room, content, off) else {
        return list;
    };
    if !all && !tween::resting() {
        LAST.set(Some(Last { id, heard: HEARD.get(), room, content, len, built, at: ui::transition::now() }));
    }
    // A step, not an offset: a burst of wheel steps reaches the app before
    // the view is built again, and each one has to count.
    let list = list.on_scroll(move |dir| {
        let step = if dir == ui::ScrollDir::Up { -SCROLL_STEP } else { SCROLL_STEP };
        Msg::ScrollUi(SCROLL, SCROLL_LIST, id, step as i64, max as i64)
    });
    let bar = ui::row(vec![])
        .with(|s| {
            s.width = Some(THUMB_W);
            s.height = Some(len);
            s.radius = Radius::all(THUMB_W / 2.0);
            s.background = Some(edge_line(window_color()));
            s.margin.top = top;
            if look::on() {
                s.margin.right = (gutter - THUMB_W).ceil() / 2.0;
            }
        })
        .halign(Align::End)
        .valign(Align::Start)
        .key(THUMB)
        .transition(format!("settings-thumb-{id}-{top}-{len}"));
    ui::overlay(vec![list, bar]).with(|s| s.height = Some(room))
}

/// `view` is not the one the window shows (`glided`).
#[cfg(test)]
pub(super) fn aside<T>(view: impl FnOnce() -> T) -> T {
    let was = LAST.get();
    let out = view();
    LAST.set(was);
    out
}

/// The rows whose height is kept, and it.
#[cfg(test)]
pub(super) fn heights() -> Vec<(&'static str, f32)> {
    HEIGHTS.with_borrow(|known| known.iter().map(|((_, _, id), (_, h))| (*id, *h)).collect())
}

/// What a step of the wheel over the list of `el` says, if it moves.
#[cfg(test)]
pub(super) fn wheel(el: &Element<Msg>, down: bool) -> Option<Msg> {
    fn find<'a>(el: &'a Element<Msg>, is: &dyn Fn(&Element<Msg>) -> bool) -> Option<&'a Element<Msg>> {
        if is(el) {
            return Some(el);
        }
        (0..ui::child_count(el)).find_map(|i| find(ui::child_at(el, i)?, is))
    }
    let list = find(find(el, &|e| e.key.as_deref() == Some(LIST))?, &|e| e.on_scroll.is_some())?;
    Some(list.on_scroll.as_ref()?(if down { ui::ScrollDir::Down } else { ui::ScrollDir::Up }))
}

/// How far the list is.
pub fn offset(st: &State) -> i64 {
    st.ui(SCROLL)
}

#[cfg(test)]
pub(super) fn scroll_to(st: &mut State, section: usize, off: i64) {
    st.ui.insert(SCROLL_LIST, list_id(landing(section), None));
    st.ui.insert(SCROLL, off);
}

/// The panel on the bar's monitor (`State::screen`).
pub fn view(st: &State) -> Element<Msg> {
    view_on(st, st.screen)
}

/// The panel on a monitor of `screen` logical size, with all of its rows.
pub fn view_on(st: &State, screen: Screen) -> Element<Msg> {
    whole(|| shown_on(st, screen))
}

/// The panel on a monitor of `screen` logical size (the one under the
/// pointer when Settings opened), as the screen has it: what is scrolled out
/// is not built.
pub fn shown_on(st: &State, screen: Screen) -> Element<Msg> {
    let before = PANEL_SCREEN.replace(Some(screen));
    // Beside the notch it is one more of its pages, whatever the bar's style.
    let el = t::in_notch_look(super::notch::on(), || cfg::with(|s| panel_view(st, s, screen)));
    PANEL_SCREEN.set(before);
    el
}

thread_local! {
    /// The monitor the panel is being built for (`view_on`): its rows
    /// measure against it, not against the session's screen (on Wayland
    /// each output has its own size).
    static PANEL_SCREEN: std::cell::Cell<Option<Screen>> = const { std::cell::Cell::new(None) };
}

/// Panel size and the top-left of its margin box: centered on the monitor,
/// never under the bar (left or top) and never past the other edges. The
/// panel shrinks to fit small monitors; `screen` 0×0 (offscreen tests) keeps
/// the full size next to the bar.
pub fn placement(screen: Screen, pos: BarPos, bar_left: f32, bar_top: f32) -> (f32, f32, f32, f32) {
    let (left, top) = match pos {
        BarPos::Left => (bar_left, 0.0),
        BarPos::Top => (0.0, bar_top),
        BarPos::Right | BarPos::Bottom => (0.0, 0.0),
    };
    let (right, bottom) = match pos {
        BarPos::Right => (bar_left, 0.0),
        BarPos::Bottom => (0.0, bar_top),
        BarPos::Left | BarPos::Top => (0.0, 0.0),
    };
    // What the notch's bar already took from the monitor on top: the window
    // stays in the same place when the bar goes to a side.
    let over = super::under_top();
    let monitor = Screen { height: screen.height + over as u32, ..screen };
    let (full_w, full_h) = if super::notch::on() { look::window(monitor, nav_order().count()) } else { (WIDTH, HEIGHT) };
    if screen.width == 0 || screen.height == 0 {
        return (full_w, full_h, left, top);
    }
    let (sw, sh) = (screen.width as f32, screen.height as f32);
    let gaps = 2.0 * t::gaps();
    let width = full_w.min((sw - left - right - gaps).max(MIN_WIDTH));
    let height = full_h.min((sh - top - bottom - gaps).max(MIN_HEIGHT));
    let x = ((sw - width - gaps) / 2.0).min(sw - right - width - gaps).max(left).round();
    let y = ((sh - over - height - gaps) / 2.0).min(sh - bottom - height - gaps).max(top).round();
    (width, height, x, y)
}

/// The search box. With a dialog open it is plain text, so its password field
/// gets the keyboard.
fn search_field(st: &State, q: &str) -> Element<Msg> {
    if !p2::modal_open(st) {
        return search_box(q);
    }
    let shown = label(q, 14.0);
    if look::on() {
        return look::search(shown);
    }
    search_frame(shown.with(|s| s.padding = Edges::vh(4.0, 0.0)).expand(true))
}

/// The window without the notch: the search on top, the categories on the
/// left and the page, whose list takes the width and height it is given.
fn framed(
    search: Element<Msg>,
    nav: Element<Msg>,
    title: String,
    reset: Option<&'static str>,
    list: impl FnOnce(f32, f32) -> Element<Msg>,
    (width, height, side): (f32, f32, f32),
) -> Element<Msg> {
    let close = flat_button(
        glyph(ICON_CLOSE, 18.0).with(|s| s.padding = Edges::all(8.0)),
        Msg::Close(WINDOW),
        "settings_close".into(),
        12.0,
    )
    .tooltip(tr("Cerrar", "Close"));
    let top = ui::row(vec![search, close])
        .spacing(10.0)
        .with(|s| s.padding = Edges::trbl(16.0, 16.0, 12.0, 16.0));
    // Scrolls when the panel is short (small monitor or a big scale).
    let nav = ui::scroll("settings_nav", nav.with(|s| s.padding = Edges::trbl(4.0, 12.0, 16.0, 16.0)))
        .with(|s| s.width = Some(side));
    let mut header = vec![label(title, 20.0).with(|s| s.font_weight = Some(FontWeight::Bold)), ui::spacer()];
    if let Some(id) = reset {
        header.push(
            raised_button(
                ui::row(vec![if t::pildora() { ph(PH_RESET, 15.0) } else { glyph(ICON_RESET, 15.0) }, label(tr("Restablecer", "Reset"), 13.0)])
                    .spacing(6.0)
                    .with(|s| s.padding = Edges::vh(6.0, 12.0)),
                Msg::SettingsReset(id),
                format!("settings_reset_{id}"),
                10.0,
            )
            .on_release()
            .valign(Align::Center),
        );
    }
    let (top_h, top) = measured(top, width);
    let (header_h, header) = measured(ui::row(header).with(|s| s.min_height = Some(30.0)), width - side - 24.0);
    // The list's window runs down to the page's 16 px bottom padding.
    let room = height - top_h - 4.0 - header_h - 12.0 - 16.0;
    let list = list(width - side - 24.0, room);
    let content = ui::column(vec![header.with(|s| s.margin.bottom = 12.0), list])
        .with(|s| {
            s.padding = Edges::trbl(4.0, 16.0, 16.0, 8.0);
            // The panel's width, whatever the rows found ask for (a search
            // with a wide row pushed every row past the panel's edge).
            s.width = Some(width - side);
        })
        .expand(true)
        .transition(PAGE);
    ui::column(vec![top, ui::row(vec![nav, content]).expand(true)])
        .style(t::floating_widget(true, 0.0))
        .with(|s| {
            s.width = Some(width);
            s.height = Some(height);
            s.radius = Radius::all(22.0);
            s.font_size = Some(t::FONT_SIZE);
            s.shadows.push(t::inset_border_pub(t::fg().transparentize(0.91)));
        })
}

/// Where all of it is on a monitor of `screen` logical size, with its shadow (more or less: it is
/// asked for by steps).
pub fn at(st: &State, screen: Screen) -> crate::ui::Rect {
    const SHADOW: f32 = 25.0;
    let (w, h, x, y) = placement(screen, st.pos, super::popup_spacer_left(), super::popup_spacer_top());
    let (w, h) = ((w + 2.0 * SHADOW).ceil(), (h + 2.0 * SHADOW).ceil());
    let around = t::gaps() - SHADOW;
    crate::ui::Rect { x: (x + around).floor() as i32, y: (y + around).floor() as i32, w: w as u32, h: h as u32 }
}

fn panel_view(st: &State, s: &Settings, screen: Screen) -> Element<Msg> {
    let q = query();
    let searching = !q.trim().is_empty();
    let section = landing(st.ui(SECTION_KEY).max(0) as usize);

    let (width, height, x, y) = placement(screen, st.pos, super::popup_spacer_left(), super::popup_spacer_top());
    let side = sidebar(width);

    let row = |e: &'static Entry, bare: bool| Item {
        id: (if bare { Chrome::Bare } else { Chrome::Row }, e.id),
        name: format!("settings-row-{}", e.id),
        by: by(e, s),
        build: Box::new(move || {
            if bare {
                return look::row(ui::column(vec![control(e, st, s)]).key(format!("settings_row_{}", e.id)).nav(ui::Nav::Row));
            }
            setting_row(e, st, s)
        }),
    };
    let head = |title: &'static str, name: String, first: bool| Item {
        id: (if first { Chrome::FirstTitle } else { Chrome::Title }, title),
        name,
        by: Some(0),
        build: Box::new(move || {
            if look::on() {
                return look::group(title, first);
            }
            muted(title, 12.0).with(|s| {
                s.margin = Edges::trbl(if first { 0.0 } else { 8.0 }, 0.0, 0.0, 4.0);
                s.font_weight = Some(FontWeight::Bold);
            })
        }),
    };
    let results = || {
        let mut rows = Vec::new();
        let mut last = usize::MAX;
        for &(e, page) in found(&q).iter().filter(|(e, _)| shows(e, st, s)) {
            if page != last {
                last = page;
                rows.push(head(SECTIONS[page].title(), format!("settings-hdr-{}", SECTIONS[page].id), rows.is_empty()));
            }
            rows.push(row(e, false));
        }
        if rows.is_empty() {
            let nothing = || {
                if look::on() {
                    return super::notch::kit::empty(super::notch::kit::g::MAGNIFIER, tr("Sin resultados", "No results")).with(|s| s.margin.top = 80.0);
                }
                muted(tr("Nada coincide con la búsqueda", "Nothing matches the search"), 14.0).halign(Align::Center)
            };
            rows.push(Item { id: (Chrome::Bare, ""), name: "settings-nothing".into(), by: Some(0), build: Box::new(nothing) });
        }
        rows
    };
    let category = || {
        let Some(groups) = groups(section) else {
            return ENTRIES.iter().filter(|e| e.section == section && shows(e, st, s)).map(|e| row(e, false)).collect();
        };
        let mut rows = Vec::new();
        for ((es, en), ids) in groups {
            let mut shown = ids.iter().filter_map(|id| entry(id)).filter(|e| shows(e, st, s)).peekable();
            if shown.peek().is_some() && !es.is_empty() {
                rows.push(head(tr(es, en), format!("settings-group-{en}"), rows.is_empty()));
            }
            // These cards have the name of their group right above.
            rows.extend(shown.map(|e| row(e, matches!(e.id, "notch_pieces" | "order" | "avatar" | "notch_palette"))));
        }
        rows
    };
    let (title, rows, list_key, id): (String, Vec<Item>, String, i64) = if searching {
        (tr("Resultados", "Results").into(), results(), "settings_list_search".into(), list_id(section, Some(&q)))
    } else {
        (SECTIONS[section].title().into(), category(), format!("settings_list_{section}"), list_id(section, None))
    };
    // Pages without settings of their own (Red, Bluetooth) have nothing to reset.
    // Nor has the keyboard's on GNOME, which keeps them all itself.
    let own = !(SECTIONS[section].id == "keyboard" && p3::gnome_keeps("k_layouts"));
    let reset = !searching && own && cfg::DEFS.iter().any(|d| d.section() == SECTIONS[section].id);
    let reset = reset.then_some(SECTIONS[section].id);
    // The services of the page on screen wake up.
    p2::shown((!searching).then(|| SECTIONS[section].id));
    let at = (!searching).then(|| nav_place(section));
    let panel = if look::on() {
        let tabs = nav_order().map(|(i, sec)| (sec.icon(st.pos), sec.title(), go_to(i), sec.id)).collect();
        let tabs = look::tabs(tabs, at, side == look::TABS, NAV_HIGHLIGHT);
        let list = scrolled(st, list_key, id, rows, width - side - look::page_pad(), height - look::list_top()).key(LIST);
        look::panel(search_field(st, &q), tabs, &title, reset, list, (width, height, side))
    } else {
        let list = |width, room| scrolled(st, list_key, id, rows, width, room).key(LIST);
        framed(search_field(st, &q), nav_column(at, side, st.pos), title, reset, list, (width, height, side))
    }
    .key("settings_panel");

    let panel = match p2::modal(st) {
        // Same box as the panel (its margin leaves room for the shadow).
        Some(m) => ui::overlay(vec![
            panel,
            m.halign(Align::Start).valign(Align::Start).with(|s| {
                s.width = Some(width);
                s.height = Some(height);
                s.margin = t::floating_widget(true, 0.0).margin;
            })
            .transition("settings-modal"),
        ]),
        None => panel,
    };
    ui::overlay(vec![
        ui::spacer().on_click(Msg::Close(WINDOW)),
        panel.halign(Align::Start).valign(Align::Start).with(|s| {
            s.margin.left += x;
            s.margin.top += y;
        }),
    ])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ids(q: &str) -> Vec<&'static str> {
        search(q).iter().map(|e| e.id).collect()
    }

    #[test]
    fn search_filters_across_categories_and_languages() {
        assert!(ids("").is_empty());
        assert!(ids("   ").is_empty());
        assert_eq!(ids("reloj"), ["mod_clock", "clock_hours", "clock_seconds", "clock_date", "clock_format", "notch_pieces"]);
        // Accents and case don't matter; English words work in Spanish mode.
        assert_eq!(ids("POSICION"), ["position", "dock_position", "n_position", "n_osd_position"]);
        assert_eq!(ids("clock"), ["mod_clock", "clock_hours", "clock_seconds", "clock_date", "clock_format", "notch_pieces"]);
        // Category names match their settings (the Barra rows that name them too).
        assert_eq!(ids("workspaces").len(), 14);
        for look in ["app icons", "kanji", "números", "dots", "nerd font", "círculos"] {
            assert!(ids(look).contains(&"ws_style"), "{look}");
        }
        assert!(ids("fantasma").contains(&"ws_current") && ids("workspace highlight").is_empty());
        assert_eq!((ids("rueda del mouse"), ids("ocultar vacíos")), (vec!["ws_wheel"], vec!["ws_empty"]));
        assert!(ids("estilo iconos").contains(&"ws_icon_style"));
        assert_eq!(ids("íconos gris nerd"), ["ws_icon_style"]);
        // Every word must match.
        assert_eq!(ids("picom sombras"), ["fx_shadows"]);
        assert!(ids("picom").len() >= 4);
        assert!(ids("batería").contains(&"anim_battery"));
        assert!(ids("batería").contains(&"mod_indicators"));
        assert!(ids("zzz").is_empty());
    }

    #[test]
    fn bluetooth_has_its_own_page_and_tailscale_is_gone() {
        let bt = SECTIONS.iter().position(|s| s.id == "bluetooth").unwrap();
        assert_eq!(SECTIONS[bt - 1].id, "network");
        let page: Vec<_> = ENTRIES.iter().filter(|e| e.section == bt).map(|e| e.id).collect();
        assert_eq!(page, ["bt_adapter", "bt_paired", "bt_available"]);
        // Nothing about Bluetooth or Tailscale left in Red.
        let net = SECTIONS.iter().position(|s| s.id == "network").unwrap();
        for e in ENTRIES.iter().filter(|e| e.section == net) {
            let words = [e.id, e.es, e.en, e.hint_es, e.hint_en, e.keywords].join(" ").to_lowercase();
            assert!(!words.contains("bluetooth") && !words.contains("tailscale"), "{}", e.id);
        }
        assert!(ids("tailscale").is_empty());
        // Found in both languages.
        for q in ["bluetooth", "emparejar", "pair", "audífonos bluetooth", "headphones bluetooth", "batería bluetooth", "battery bluetooth", "buscar dispositivos", "scan devices"] {
            let found = ids(q);
            assert!(!found.is_empty() && found.iter().all(|id| id.starts_with("bt_")), "{q}: {found:?}");
        }
        assert_eq!(ids("bluetooth").len(), 3);
        // Skip empty workspaces, both languages.
        assert_eq!(ids("saltar vacios"), ["ws_skip_empty"]);
        assert_eq!(ids("skip empty"), ["ws_skip_empty"]);
        assert_eq!(cfg::def("workspaces.skip_empty").map(|d| d.default_val()), Some(Val::Bool(true)));
    }

    #[test]
    fn panel_is_centered_and_stays_on_screen() {
        let sc = |width, height| Screen { width, height };
        // The laptop at 1.6: 2560×1600 → 1600×1000 logical, bar left (69).
        let (w, h, x, y) = placement(sc(1600, 1000), BarPos::Left, 69.0, 35.0);
        assert_eq!((w, h), (WIDTH, HEIGHT));
        let gaps = 2.0 * t::WM_GAPS;
        assert_eq!((x, y), ((1600.0 - WIDTH - gaps) / 2.0, (1000.0 - HEIGHT - gaps) / 2.0));
        assert_eq!(placement(sc(1600, 1000), BarPos::Top, 69.0, 35.0), (w, h, x, y));
        for (screen, pos) in [
            (sc(1600, 1000), BarPos::Left),
            (sc(1600, 1000), BarPos::Top),
            (sc(1280, 720), BarPos::Left),
            (sc(1280, 720), BarPos::Top),
            (sc(1024, 640), BarPos::Left),
            (sc(800, 600), BarPos::Left),
            (sc(800, 600), BarPos::Top),
            (sc(640, 400), BarPos::Left), // 2560×1600 at 4×
            (sc(640, 400), BarPos::Top),
            (sc(960, 540), BarPos::Left), // 1920×1080 at 2×
        ] {
            let (bar_left, bar_top) = (69.0, 35.0);
            let (w, h, x, y) = placement(screen, pos, bar_left, bar_top);
            let (sw, sh) = (screen.width as f32, screen.height as f32);
            // The margin box is inside the monitor and clear of the bar.
            assert!(x >= if pos == BarPos::Left { bar_left } else { 0.0 }, "{screen:?} {pos:?} x={x}");
            assert!(y >= if pos == BarPos::Top { bar_top } else { 0.0 }, "{screen:?} {pos:?} y={y}");
            assert!(x + w + gaps <= sw + 0.5 && y + h + gaps <= sh + 0.5, "{screen:?} {pos:?} {w}x{h}+{x}+{y}");
            // Centered whenever the bar doesn't push it.
            let cx = x + (w + gaps) / 2.0;
            if x > bar_left {
                assert!((cx - sw / 2.0).abs() <= 0.5, "{screen:?} {pos:?}");
            }
            let cy = y + (h + gaps) / 2.0;
            if y > bar_top {
                assert!((cy - sh / 2.0).abs() <= 0.5, "{screen:?} {pos:?}");
            }
        }
        // Offscreen tests (no screen): full size next to the bar.
        assert_eq!(placement(sc(0, 0), BarPos::Left, 69.0, 35.0), (WIDTH, HEIGHT, 69.0, 0.0));
        // The view uses it: the panel row sits at the computed margin.
        let mut app = super::super::ShellApp::new();
        app.st.screen = sc(1600, 1000);
        let el = view(&app.st);
        let Kind::Overlay { children } = &el.kind else { panic!() };
        let panel = &children[1];
        assert_eq!(panel.style.margin.left, x + t::WM_GAPS);
        assert_eq!(panel.style.margin.top, y + t::WM_GAPS);
    }

    /// The window does not move under the pointer that moves the bar.
    #[test]
    fn the_window_stays_where_it_is_when_the_bar_moves() {
        let mut s = Settings::builtin();
        s.set_cli("notch.enabled", "on").unwrap();
        for (width, height) in [(2560, 1600), (1600, 1000), (1920, 1080), (1280, 800)] {
            s.set_cli("bar.position", "top").unwrap();
            cfg::install(s.clone());
            let under = super::super::under_top();
            assert!(under > 0.0);
            let below = Screen { width, height: height - under as u32 };
            let (w, h, x, y) = placement(below, BarPos::Top, super::super::popup_spacer_left(), super::super::popup_spacer_top());
            s.set_cli("bar.position", "left").unwrap();
            cfg::install(s.clone());
            let side = placement(Screen { width, height }, BarPos::Left, super::super::popup_spacer_left(), super::super::popup_spacer_top());
            assert_eq!((w, h, x, y + under), side, "{width}x{height}");
        }
        cfg::install(Settings::builtin());
    }

    #[test]
    fn catalog_is_consistent() {
        let s = Settings::builtin();
        let st = super::super::ShellApp::new();
        for (i, sec) in SECTIONS.iter().enumerate() {
            assert!(cfg::SECTIONS.contains(&sec.id));
            assert!(ENTRIES.iter().any(|e| e.section == i), "{}", sec.id);
        }
        for e in ENTRIES {
            assert!(e.section < SECTIONS.len());
            // Every entry has a real control.
            let c = control(e, &st.st, &s);
            assert!(!matches!(&c.kind, Kind::Box { children, .. } if children.is_empty()), "{}", e.id);
            assert!(e.matches(e.es) && e.matches(e.en), "{}", e.id);
            // Keys exist, with the kind their control edits, in this section.
            let (key, ok): (&str, fn(&cfg::Kind) -> bool) = match &e.ctl {
                Ctl::Switch(k) => (k, |k| matches!(k, cfg::Kind::Bool)),
                Ctl::Select(k, opts) => {
                    let d = cfg::def(k).unwrap_or_else(|| panic!("{k}"));
                    let cfg::Kind::Choice(valid) = d.kind else { panic!("{k}") };
                    assert!(opts.iter().all(|(v, ..)| valid.contains(v)), "{k}");
                    (k, |_| true)
                }
                Ctl::Stepper(k) => (k, |k| matches!(k, cfg::Kind::Int(..))),
                Ctl::Slider(k, ..) => (k, |k| matches!(k, cfg::Kind::Float(..))),
                Ctl::Text(k, _) => (k, |k| matches!(k, cfg::Kind::Text | cfg::Kind::Clock)),
                Ctl::Custom(_) => continue,
            };
            let d = cfg::def(key).unwrap_or_else(|| panic!("{key}"));
            assert!(ok(&d.kind), "{key}");
            assert_eq!(d.section(), SECTIONS[e.section].id, "{key}");
        }
        let mut seen = std::collections::HashSet::new();
        assert!(ENTRIES.iter().all(|e| seen.insert(e.id)));
        for fmt in CLOCK_PRESETS {
            assert!(cfg::clock_format_valid(fmt), "{fmt}");
        }
    }

    #[test]
    fn icon_style_only_with_app_icons() {
        let entry = ENTRIES.iter().find(|e| e.id == "ws_icon_style").unwrap();
        let mut s = Settings::builtin();
        // The launcher's icon goes with the photo.
        s.set("notch.launcher_photo", Val::Str("off".into())).unwrap();
        // Default: circles.
        assert!(!s.ws_icons() && !applies(entry, &s));
        s.set("workspaces.style", Val::Str("icons".into())).unwrap();
        assert!(applies(entry, &s) && s.ws_icon_style() == "color");
        s.set("workspaces.style", Val::Str("circles".into())).unwrap();
        // Only the rows that hang on another setting, on the style, on the
        // bar's side, on the notch or on GNOME hide.
        let hanging = ["ws_icon_style", "ws_current", "ws_wheel", "ws_split", "theme_light", "theme_dark", "accent_color", "order", "gap", "clock_date", "snd_menu", "rec_halo", "rec_format", "welcome"];
        let top_bar = |e: &&Entry| e.id.starts_with("notch_") && e.id != "notch_on";
        let of_gnome = |e: &&Entry| [WINDOWS, sd::PAGE].contains(&e.section) || e.id.starts_with("wall_entrance");
        assert!(ENTRIES.iter().filter(|e| !hanging.contains(&e.id) && !top_bar(e) && !of_gnome(e)).all(|e| applies(e, &s)));
        assert!(!ENTRIES.iter().filter(of_gnome).any(|e| applies(e, &s)));
        assert!(!ENTRIES.iter().filter(top_bar).any(|e| applies(e, &s)));
        s.set_cli("notch.enabled", "on").unwrap();
        assert!(ENTRIES.iter().filter(top_bar).all(|e| applies(e, &s)));
    }

    /// Each desktop has the rows of what it does: GNOME's as ever, Hyprland's
    /// as its parts come (`services/hypr`), and none of them leaves a page
    /// or a row that does nothing.
    #[test]
    fn each_desktop_has_its_own_rows() {
        use crate::services::hypr;
        let mut s = Settings::builtin();
        s.set_cli("wallpaper.transition", "wipe").unwrap();
        let here = |ids: &[&'static str]| -> Vec<&str> { ids.iter().copied().filter(|id| applies(entry(id).unwrap(), &s)).collect() };
        let page = |i: usize| nav_order().any(|(p, _)| p == i);
        const WINDOW: &[&str] = &["win_tiling", "win_layout", "win_titles", "win_tiling_titles", "win_radius", "win_gap", "win_border", "win_overview"];
        const REST: &[&str] = &["autohide", "ws_wheel", "ws_gestures", "ws_split", "ws_primary", "fx_blur", "fx_corners", "wall_entrance", "wall_entrance_side", "notch_on", "notch_place"];
        {
            let _gnome = crate::session::pretend(Wm::Gnome);
            assert_eq!(here(WINDOW), ["win_tiling", "win_titles", "win_tiling_titles", "win_radius", "win_gap", "win_overview"]);
            assert_eq!(here(REST), ["ws_wheel", "ws_split", "wall_entrance", "wall_entrance_side", "notch_place"]);
            assert!(page(WINDOWS) && enabled("k_shortcuts") && !enabled("ws_gestures"));
        }
        let _hypr = crate::session::pretend(Wm::Hyprland);
        assert_eq!(here(WINDOW), [""; 0]);
        assert_eq!(here(REST), ["ws_wheel", "ws_gestures", "ws_primary", "fx_blur", "fx_corners", "notch_place"]);
        assert!(!page(WINDOWS) && !enabled("k_shortcuts") && enabled("ws_gestures"));
        hypr::pretend(&["aspecto", "espacios.repartir", "fondo.entrada", "atajos.lista"]);
        assert_eq!(here(WINDOW), ["win_layout", "win_titles", "win_radius", "win_gap", "win_border"]);
        assert_eq!(here(REST), ["ws_wheel", "ws_gestures", "ws_split", "fx_blur", "wall_entrance", "wall_entrance_side", "notch_place"]);
        assert!(page(WINDOWS) && enabled("k_shortcuts"));
    }

    #[test]
    fn rows_about_what_the_machine_lacks_are_gone() {
        use serde_json::json;
        let mut app = super::super::ShellApp::new();
        // (`settings_monitors` tests its own.)
        let ours = |id: &&str| !["disp_bar", "disp_dock"].contains(id);
        let gone = |app: &super::super::ShellApp| -> Vec<&str> { ENTRIES.iter().map(|e| e.id).filter(ours).filter(|id| missing(id, &app.st)).collect() };
        // A topic that hasn't come takes nothing about the touchpad away.
        assert_eq!(gone(&app), ["p_asus", "p_charge", "notch_updates", "rec_camera", "rec_camera_device", "rec_camera_size", "rec_camera_fps", "rec_preview", "rec_preview_size"], "nor is there a camera");
        super::super::snip::cameras().push(crate::services::recorder::take::Device { path: "/none".into(), name: "Webcam".into() });
        assert_eq!(gone(&app), ["p_asus", "p_charge", "notch_updates", "rec_camera_size", "rec_camera_fps"], "until it says what it offers");
        crate::services::recorder::take::modes::teach("/none", "1280x720@30");
        assert_eq!(gone(&app), ["p_asus", "p_charge", "notch_updates"]);
        let hear = |app: &mut super::super::ShellApp, name: &'static str, v: serde_json::Value| {
            machine::heard(name, &v);
            app.st.topics.insert(name, v);
        };
        hear(&mut app, "updates", json!({"count": 0}));
        hear(&mut app, "input", json!({"touchpad": null}));
        hear(&mut app, "rog", json!({"available": true, "charge_limit": 80}));
        assert_eq!(gone(&app), ["k_tap", "k_natural", "k_speed", "p_profile"]);
        hear(&mut app, "input", json!({"touchpad": {"tap": true}}));
        assert_eq!(gone(&app), ["p_profile"]);

        // A desktop PC on a cable, without asusd or power-profiles-daemon.
        assert!(rows(&app.st, 9).contains(&"p_low") && nav_order().any(|(_, s)| s.id == "bluetooth"));
        for (name, v) in [
            ("rog", json!({"available": false})),
            ("power", json!({"available": false})),
            ("sys", json!({"battery": null})),
            ("brightness", json!({"level": null})),
            ("wifi", json!({"available": false, "manager": false})),
            ("bluetooth", json!({"available": false})),
            ("volume", json!({"output": {}, "mute": {"level": null}})),
        ] {
            hear(&mut app, name, v);
        }
        assert_eq!(rows(&app.st, 9), ["p_confirm"], "what is left of Energía");
        assert_eq!(rows(&app.st, 4), ["net_speed"]);
        assert!(!rows(&app.st, 3).contains(&"disp_brightness") && !rows(&app.st, 6).contains(&"snd_input"));
        assert!(!nav_order().any(|(_, s)| s.id == "bluetooth"), "a page with nothing in it");
        assert_eq!(landing(5), 0, "nor does a command open it");
        // Somebody plugs one in.
        hear(&mut app, "bluetooth", json!({"available": true, "powered": false}));
        assert!(nav_order().any(|(_, s)| s.id == "bluetooth") && landing(5) == 5);
    }

    #[test]
    fn new_rows_appear_with_their_setting_and_search_finds_them() {
        let find = |id: &str| ENTRIES.iter().find(|e| e.id == id).unwrap();
        let mut s = Settings::builtin();
        assert!(!applies(find("theme_light"), &s) && !applies(find("accent_color"), &s));
        s.set_cli("bar.theme_auto", "schedule").unwrap();
        s.set_cli("bar.accent", "custom").unwrap();
        assert!(applies(find("theme_light"), &s) && applies(find("theme_dark"), &s) && applies(find("accent_color"), &s));
        s.set_cli("bar.theme_auto", "sun").unwrap();
        assert!(!applies(find("theme_dark"), &s));
        // Both languages.
        for (q, id) in [("tema automatico", "theme_auto"), ("automatic theme", "theme_auto"), ("atardecer", "theme_auto"),
                        ("hex", "accent_color"), ("transparencia", "opacity"), ("opacity", "opacity"),
                        ("separacion", "gap"), ("gap", "gap"), ("orden modulos", "order"), ("module order", "order"),
                        ("segundos", "clock_seconds"), ("seconds", "clock_seconds"), ("fecha", "clock_date"),
                        ("velocidad animacion", "anim_speed"), ("animation speed", "anim_speed"),
                        ("posicion osd", "n_osd_position"), ("osd position", "n_osd_position"),
                        ("avisos esquina", "n_position"), ("bateria modulo", "mod_battery"),
                        ("barra superior", "notch_on"), ("top bar", "notch_on"), ("pildoras", "notch_pieces"),
                        ("mover reloj", "notch_pieces"), ("hide battery", "notch_pieces"), ("acento notch", "notch_accent"),
                        ("accent wallpaper", "notch_accent"), ("clima", "notch_weather"), ("tun0", "notch_vpn"), ("objetivo", "notch_vpn"), ("icono lanzador", "notch_launcher"),
                        ("launcher icon", "notch_launcher"), ("rueda", "notch_scroll"), ("wheel", "notch_scroll"),
                        ("iconos bandeja", "notch_tray"), ("tray icons", "notch_tray"), ("pomodoro", "notch_focus"),
                        ("descanso", "notch_break"), ("break", "notch_break"), ("temporizador", "notch_timer"),
                        ("countdown", "notch_timer"), ("buscador web", "notch_search"), ("web search", "notch_search"),
                        ("duckduckgo", "notch_search")] {
            assert!(ids(q).contains(&id), "{q}: {:?}", ids(q));
        }
    }

    #[test]
    fn rows_that_cannot_work_here() {
        // Tests never run inside Wayland or pildora (global style = aylur).
        assert!(enabled("ws_gestures") && enabled("k_shortcuts") && enabled("autohide") && enabled("position"));
        // A disabled row: dimmed, and its click goes to an inert layer.
        let mut st = super::super::ShellApp::new();
        st.st.topics.insert("nightlight", serde_json::json!({"available": false}));
        let e = ENTRIES.iter().find(|e| e.id == "disp_night").unwrap();
        let row = setting_row(e, &st.st, &Settings::builtin());
        let Kind::Box { children, .. } = &row.kind else { panic!() };
        let Kind::Overlay { children: layers } = &children[1].kind else { panic!("not an overlay") };
        assert_eq!(layers[0].style.opacity, 0.4);
        assert!(matches!(&layers[1].on_click, Some(Msg::Many(m)) if m.is_empty()));
    }

    /// Posición offers the sides the bar can take: without the top beside the
    /// notch, where an old "top" is the bottom.
    #[test]
    fn position_offers_what_the_bar_can_take() {
        let app = super::super::ShellApp::new();
        let sides = |s: &Settings| -> Vec<&str> {
            cfg::install(s.clone());
            let el = position_control(&app.st, s);
            let mut found = Vec::new();
            text_flags(&el, &mut found);
            let shown = ["Left", "Top", "Right", "Bottom"];
            shown.into_iter().filter(|w| found.iter().any(|(t, ..)| t == w)).collect()
        };
        let mut s = Settings::builtin();
        s.set_cli("general.language", "en").unwrap();
        assert_eq!(sides(&s), ["Left", "Top"]);
        // The notch's bar goes anywhere (on GNOME the dock has the bottom).
        s.set_cli("notch.enabled", "on").unwrap();
        s.set_cli("bar.position", "top").unwrap();
        assert_eq!(sides(&s), ["Left", "Top", "Right", "Bottom"]);
        assert_eq!(BarPos::Top.shown(), BarPos::Top);
        cfg::install(Settings::builtin());
        assert!(ENTRIES.iter().filter(|e| gnome_has(e.id)).count() == 8);
    }

    /// What Barra shows with the notch on, and what stays without it.
    fn bar_rows(cli: &[(&str, &str)]) -> Vec<&'static str> {
        let mut s = Settings::builtin();
        for (k, v) in cli {
            s.set_cli(k, v).unwrap();
        }
        cfg::install(s.clone());
        let shown: Vec<_> = match groups(0) {
            Some(g) => g.iter().flat_map(|(_, ids)| *ids).filter_map(|id| entry(id)).filter(|e| applies(e, &s)).map(|e| e.id).collect(),
            None => ENTRIES.iter().filter(|e| e.section == 0 && applies(e, &s)).map(|e| e.id).collect(),
        };
        cfg::install(Settings::builtin());
        shown
    }

    /// With the notch the two sections of the bars are one: every row is on
    /// one page and none is twice.
    #[test]
    fn one_page_for_both_bars() {
        let mut s = Settings::builtin();
        s.set_cli("notch.enabled", "on").unwrap();
        cfg::install(s);
        let ids: Vec<_> = [BAR_PAGE, OTHER_PAGE, st::GROUPS].into_iter().flatten().flat_map(|(_, ids)| *ids).collect();
        let mut once = std::collections::HashSet::new();
        for id in &ids {
            assert!(once.insert(**id) && entry(id).is_some(), "{id}");
        }
        let other = SECTIONS.iter().position(|s| s.id == "other").unwrap();
        for e in ENTRIES.iter().filter(|e| [0, NOTCH, other].contains(&e.section)) {
            // The shape of the bar has no row there.
            assert!(once.contains(stand_in(e).id) != (e.id == "style"), "{} is lost", e.id);
        }
        // Neither the tabs nor the old name of the section lead elsewhere.
        assert!(nav_order().all(|(i, _)| i != NOTCH));
        assert_eq!(landing(NOTCH), 0);
        cfg::install(Settings::builtin());
        assert!(nav_order().any(|(i, _)| i == NOTCH));
        assert_eq!(landing(NOTCH), NOTCH);
    }

    #[test]
    fn only_what_the_bar_of_now_uses() {
        let has = |cli: &[(&str, &str)], yes: &[&str], no: &[&str]| {
            let rows = bar_rows(cli);
            assert!(yes.iter().all(|id| rows.contains(id)), "{cli:?} {rows:?}");
            assert!(!no.iter().any(|id| rows.contains(id)), "{cli:?} {rows:?}");
            assert_eq!(rows[0], "position");
        };
        let on = ("notch.enabled", "on");
        let all = ["position", "clock_format", "avatar"];
        has(&[on], &all, &["style", "accent", "theme_auto", "size", "opacity", "order", "mod_tray", "mod_battery"]);
        has(&[on], &["notch_pieces", "notch_media", "notch_tray"], &[]);
        for side in ["left", "right"] {
            let at = ("bar.position", side);
            has(&[on, at], &all, &["style", "accent", "size", "order", "mod_tray"]);
            has(&[on, at], &["notch_pieces"], &[]);
            has(&[on, at, ("bar.style", "pildora")], &["size", "order", "gap", "notch_tray"], &["style", "notch_pieces", "mod_power"]);
            for style in ["aylur", "midnight"] {
                has(&[on, at, ("bar.style", style)], &["size", "opacity", "mod_tray"], &["style", "order", "gap", "notch_pieces", "clock_date"]);
            }
        }
        // Without the notch, as it was.
        has(&[("notch.enabled", "off")], &["style", "accent", "theme_auto", "size", "mod_tray"], &["notch_pieces", "notch_palette", "notch_accent"]);
    }

    /// The shape of the bar is not offered beside the notch, by the page or
    /// the search, and one that was saved keeps working.
    #[test]
    fn no_shapes_beside_the_notch() {
        let found = |s: &Settings, q: &str| {
            cfg::install(s.clone());
            let found: Vec<_> = search(q).into_iter().filter(|e| applies(e, s)).map(|e| e.id).collect();
            cfg::install(Settings::builtin());
            found
        };
        let mut s = Settings::builtin();
        s.set_cli("notch.enabled", "off").unwrap();
        assert!(found(&s, "pildora").contains(&"style"));
        s.set_cli("notch.enabled", "on").unwrap();
        s.set_cli("bar.position", "left").unwrap();
        for style in t::ColorStyle::NAMES {
            s.set_cli("bar.style", style).unwrap();
            assert_eq!((s.s("notch.bar_style"), s.style().as_str()), (style.to_string(), *style));
            for q in ["estilo", "style", "aylur", "pildora", "pill", "midnight"] {
                assert!(!found(&s, q).contains(&"style"), "{style} {q}");
            }
            assert!(found(&s, "midnight").contains(&"notch_palette"));
        }
        s.set_cli("bar.style", "pildora").unwrap();
        cfg::install(s.clone());
        reset("bar", &mut s).unwrap();
        assert_eq!(s.style().as_str(), "pildora", "what the page does not show stays");
        cfg::install(Settings::builtin());
    }

    /// Restablecer on Barra leaves alone what it does not show, and takes
    /// what came from the other section.
    #[test]
    fn reset_goes_by_what_the_page_shows() {
        let mut s = Settings::builtin();
        for (k, v) in [("notch.enabled", "on"), ("notch.accent", "red"), ("notch.palette", "midnight"), ("notch.palette_accent", "red"), ("notch.scroll", "track"), ("bar.accent", "teal"), ("bar.size", "big"), ("notch.focus_min", "50"), ("bar.theme", "light")] {
            s.set_cli(k, v).unwrap();
        }
        cfg::install(s.clone());
        reset("bar", &mut s).unwrap();
        assert_eq!(s.s("bar.theme"), "light", "GNOME's stays");
        assert_eq!(s.s("notch.scroll"), "volume");
        // The colors have a page of their own.
        assert_eq!((s.s("notch.accent"), s.s("notch.palette"), s.s("notch.palette_accent")), ("red".into(), "midnight".into(), "red".into()));
        // The old accent and size are of i3's bar.
        assert_eq!((s.s("bar.accent"), s.s("bar.size")), ("teal".into(), "big".into()));
        assert_eq!(s.get("notch.focus_min").as_int(), Some(50));
        assert!(super::super::notch::on(), "the notch stays");
        reset("other", &mut s).unwrap();
        assert_eq!(s.get("notch.focus_min").as_int(), Some(25));
        // So is where theirs puts the notifications, but not how long they stay.
        for (k, v) in [("notifications.position", "top"), ("notifications.timeout", "9"), ("notes.folder", "/n")] {
            s.set_cli(k, v).unwrap();
        }
        reset("notifications", &mut s).unwrap();
        reset("other", &mut s).unwrap();
        assert_eq!((s.s("notifications.position"), s.get("notifications.timeout").as_int()), ("top".into(), Some(5)));
        assert_eq!(s.s("notes.folder"), "");
        cfg::install(Settings::builtin());
        s.set_cli("notch.enabled", "off").unwrap();
        cfg::install(s.clone());
        reset("bar", &mut s).unwrap();
        assert_eq!(s.s("bar.accent"), "mono");
        cfg::install(Settings::builtin());
    }

    #[test]
    fn search_beside_the_notch_finds_each_thing_once() {
        let mut s = Settings::builtin();
        s.set_cli("notch.enabled", "on").unwrap();
        cfg::install(s);
        for (q, id) in [("acento", "notch_accent"), ("tema automatico", "theme"), ("posicion", "position"), ("pomodoro", "notch_focus"), ("midnight", "notch_palette"), ("paleta", "notch_palette")] {
            let found = ids(q);
            assert_eq!(found.iter().filter(|i| **i == id).count(), 1, "{q}: {found:?}");
            assert!(!["accent", "theme_auto", "accent_color"].iter().any(|i| found.contains(i)), "{q}: {found:?}");
        }
        cfg::install(Settings::builtin());
    }

    /// Turned monitors (768 px wide, and 615 with a 1.25 scale; bar on the
    /// left) and a wide one, in every style and both languages: nothing of
    /// a row sticks out of its card, and no card keeps a gap under what it
    /// shows (the hint cut word by word, Posición's "Abajo" outside the
    /// card).
    #[test]
    fn rows_fit_a_turned_screen() {
        use crate::theme::{scoped, ColorStyle, Theme};
        for (style, english) in [ColorStyle::Aylur, ColorStyle::Midnight, ColorStyle::Pildora]
            .into_iter()
            .flat_map(|st| [(st, false), (st, true)])
        {
            scoped(Some((Theme::Dark, style)));
            let mut s = Settings::builtin();
            if english {
                s.set("general.language", Val::Str("en".into())).unwrap();
            }
            cfg::install(s.clone());
            rows_fit(&s);
        }
        scoped(None);
        cfg::install(Settings::builtin());
    }

    /// The same with the look of the notch, in the two shapes of the bar.
    #[test]
    fn rows_fit_beside_the_notch() {
        for (side, language) in [("top", "es"), ("left", "en")] {
            let mut s = Settings::builtin();
            for (k, v) in [("notch.enabled", "on"), ("bar.position", side), ("general.language", language)] {
                s.set_cli(k, v).unwrap();
            }
            cfg::install(s.clone());
            t::in_notch_look(true, || rows_fit(&s));
        }
        cfg::install(Settings::builtin());
    }

    fn rows_fit(s: &Settings) {
        let style = crate::theme::style();
        let mut app = super::super::ShellApp::new();
        long_samples(&mut app.st);
        let mut probe = crate::ui::probe::Probe::new();
        for width in [1920, 1024, 800, 768, 740, 720, 700, 680, 640, 615, 600, 560] {
            app.st.screen = crate::ui::Screen { width, height: 1024 };
            // The chips in order glide to another screen's places.
            ui::tween::forget(WINDOW);
            let card = row_width(&app.st) + 2.0 * 16.0;
            let case = format!("{style:?} {width}");
            for e in ENTRIES {
                // The control, to find it: the row's second child.
                let mut row = setting_row(e, &app.st, s);
                let Kind::Box { children, .. } = &mut row.kind else { panic!() };
                let ctl_key = children[1].key.get_or_insert_with(|| "settings_test_ctl".into()).clone();
                // As in the page: full width, its own height.
                let row = ui::column(vec![row])
                    .with(|s| {
                        s.width = Some(card);
                        s.font_size = Some(t::FONT_SIZE);
                    })
                    .halign(Align::Start)
                    .valign(Align::Start);
                let (_, _, w, h) = probe.rect_of(&row, card, 2000.0, &format!("settings_row_{}", e.id)).unwrap();
                assert!(w <= card + 0.5, "{case}: {} is {w} px in a {card} px card", e.id);
                let inks = probe.ink(&row, card, 2000.0);
                for ink in &inks {
                    let (x, _, iw, _) = ink.rect;
                    assert!(x >= -0.5 && x + iw <= card + 0.5, "{case}: {} {} at {x}+{iw} of {card}", e.id, ink.what);
                }
                // Under the lowest text or icon: its control's padding and
                // the card's, nothing more.
                let ctl = probe.rect_of(&row, card, 2000.0, &ctl_key).unwrap();
                let bottom = inks.iter().map(|i| i.rect.1 + i.rect.3).fold(ctl.1 + ctl.3, f32::max);
                assert!(h <= 58.0 || h - bottom <= 32.0, "{case}: {} has {} px under its last line", e.id, h - bottom);
                // Full width keeps the clock presets in one row.
                if width == 1920 && e.id == "clock_format" {
                    let tops: Vec<f32> = CLOCK_PRESETS
                        .iter()
                        .filter_map(|f| probe.rect_of(&row, card, 2000.0, &format!("settings_clock_{f}")))
                        .map(|r| r.1)
                        .collect();
                    // Pildora's default is the 12 h one: shown once.
                    assert_eq!(tops.len(), CLOCK_PRESETS.len() - usize::from(t::pildora()));
                    assert!(tops.iter().all(|y| *y == tops[0]), "{tops:?}");
                }
            }
        }
    }

    /// Pantalla, Red and Sonido with their widest texts: a VM's monitors (ten
    /// modes, four digits on both sides), six refresh rates and six scales,
    /// the volume at 100 % and a long device name.
    fn long_samples(st: &mut State) {
        use serde_json::json;
        super::super::settings_p2::shots::sample(st);
        let res: Vec<_> = ["2560x1600", "2048x1152", "1920x1440", "1920x1200", "1920x1080", "1856x1392", "1792x1344", "1680x1050", "1600x1200", "1280x800"]
            .iter()
            .map(|r| json!({"res": r, "rates": [240.0, 165.0, 144.0, 120.0, 75.0, 59.94]}))
            .collect();
        let output = |name: &str, x: i64, primary: bool| {
            json!({"name": name, "primary": primary, "enabled": true, "x": x, "y": 0, "w": 1920, "h": 1440, "mode": "1920x1440", "rate": 59.94,
                   "scale": 1.0, "preferred": "1280x800", "scales": [1.0, 1.25, 1.33, 1.5, 1.6, 2.0], "resolutions": res})
        };
        st.topics.insert(
            "outputs",
            json!({"dpi": 1.0, "layout": "", "pending": null, "error": null, "save_seq": 0,
                   "outputs": [output("Virtual-1", 0, true), output("Virtual-2", 1920, false)]}),
        );
        st.topics.insert("volume", json!({"level": 100, "muted": false}));
        st.topics.insert("brightness", json!({"level": 100}));
        let a = &mut st.topics.get_mut("audio_devices").unwrap();
        a["sinks"][0]["description"] = json!("Audio interno Estéreo analógico (bocinas y audífonos)");
        a["sources"][0]["volume"] = json!(100);
        a["apps"][0]["volume"] = json!(100);
        a["apps"][0]["media"] = json!("Una canción con un título bastante largo - En vivo");
        // More pictures in ~/Pictures than Avatar's nine columns.
        let thumb = super::super::assets_dir().join(super::super::bar::AVATAR);
        let pics: Vec<_> = (0..20).map(|i| json!({"path": format!("/tmp/avatar-{i}.png"), "thumb": thumb})).collect();
        st.topics.insert("avatars", json!({"items": pics}));
        st.topics.insert("shortcuts", super::super::notch::keys::sample::shortcuts());
    }

    #[test]
    fn night_light_row_is_disabled_without_gamma() {
        let mut app = super::super::ShellApp::new();
        let e = ENTRIES.iter().find(|e| e.id == "disp_night").unwrap();
        let dimmed = |st: &State| {
            let row = setting_row(e, st, &Settings::builtin());
            let Kind::Box { children, .. } = &row.kind else { panic!() };
            matches!(&children[1].kind, Kind::Overlay { children: l } if l[0].style.opacity == 0.4)
        };
        assert!(!dimmed(&app.st));
        app.st.topics.insert("nightlight", serde_json::json!({"active": false, "available": true}));
        assert!(!dimmed(&app.st));
        app.st.topics.insert("nightlight", serde_json::json!({"active": false, "available": false}));
        assert!(dimmed(&app.st));
    }

    /// The indicator of a page gets to the length of all its rows by itself, also where no view
    /// has time to spare, and then nothing asks for more views.
    #[test]
    fn the_indicator_gets_to_its_length_by_itself() {
        use std::time::Duration;
        let mut s = Settings::builtin();
        for (k, v) in [("notch.enabled", "on"), ("bar.position", "top")] {
            s.set_cli(k, v).unwrap();
        }
        cfg::install(s);
        let mut app = super::super::ShellApp::new();
        let st = &mut app.st;
        st.screen = Screen { width: 2048, height: 1280 };
        st.open = [WINDOW].into();
        st.ui.insert(SECTION_KEY, SECTIONS.iter().position(|s| s.id == "bar").unwrap() as i64);
        // As the screen has it: `view` builds every row.
        let content = |st: &State| {
            let _ = shown_on(st, st.screen);
            LAST.get().map(|l| l.content).expect("a page longer than its window")
        };
        let anew = |spare: Duration| {
            HEIGHTS.with_borrow_mut(std::collections::HashMap::clear);
            tween::forget(WINDOW);
            SPARE.set(spare);
        };
        let zero = std::time::Instant::now();
        ui::transition::set_now(Some(zero));
        anew(Duration::MAX);
        let whole = content(st);
        anew(Duration::ZERO);
        let first = content(st);
        let (mut last, mut views) = (first, 0);
        while tween::moving(WINDOW) {
            views += 1;
            assert!(views < 200, "it does not rest");
            ui::transition::set_now(Some(zero + Duration::from_millis(60 * views)));
            last = content(st);
        }
        ui::transition::set_now(None);
        SPARE.set(Duration::from_micros(800));
        cfg::install(Settings::builtin());
        assert!(first != whole && last == whole && views > 2, "{first} {last} {whole} in {views}");
    }

    #[test]
    fn language_switches_the_panel_strings() {
        use crate::ui::App;
        let mut app = super::super::ShellApp::new();
        assert_eq!((SECTIONS[0].title(), ENTRIES[0].label()), ("Bar", "Position"));
        // What is open says it at once, with no restart, and all of it: the
        // same window, drawn again.
        app.st.open = [WINDOW].into();
        let said = |app: &super::super::ShellApp| {
            let mut out = Vec::new();
            crate::ui::probe::Probe::new().ink(&view(&app.st), 1200.0, 760.0).into_iter().for_each(|i| out.extend(i.what.strip_prefix("text:").map(str::to_owned)));
            out
        };
        assert!(said(&app).iter().any(|t| t == "Network"));
        for (choice, name) in [("es", "Red"), ("en", "Network"), ("auto", "Network")] {
            let fx = app.on_command(&["settings", "set", "general.language", choice].map(String::from));
            assert!(fx.0.is_ok() && fx.1.iter().any(|e| matches!(e, crate::ui::Effect::Repaint)), "{choice}");
            assert!(said(&app).iter().any(|t| t == name), "{choice}: {:?}", said(&app));
        }
        crate::i18n::PRETEND.set(true);
        cfg::install(cfg::current());
        assert_eq!(SECTIONS[0].title(), "Barra", "auto, in Spanish");
        cfg::install(Settings::builtin());
    }

    /// Offscreen PNGs of the panel and the bar for review:
    /// `scripts/dev/cargo-prueba test --release --lib render_settings_pngs -- --ignored`
    /// (writes target/settings-shots/). Changes the global theme: run alone.
    #[test]
    #[ignore = "writes review PNGs"]
    fn render_settings_pngs() {
        use crate::ui::Screen;
        use serde_json::json;
        let out = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("target/settings-shots");
        let mut app = super::super::ShellApp::new();
        app.st.screen = Screen { width: 1200, height: 760 };
        app.st.topics.insert(
            "sys",
            json!({"clock": {"hour": "14", "minutes": "05", "panel": "14:05  |  Dec. 07. Monday"},
                   "network": {"type": "wifi", "style": "high", "icon": "x", "label": "Casa"},
                   "battery": {"percent": 64, "status": "Discharging"}}),
        );
        let ws: Vec<_> = (1..=10).map(|i| json!({"id": i, "windows": i % 3})).collect();
        app.st.topics.insert("wm", json!({"workspaces": ws, "active": 2}));
        app.st.topics.insert("avatars", json!({"items": [], "dir": "/home/u/Pictures"}));
        for theme in [crate::theme::Theme::Dark, crate::theme::Theme::Light] {
            crate::theme::set(theme);
            for (i, sec) in SECTIONS.iter().enumerate() {
                app.st.ui.insert(SECTION_KEY, i as i64);
                let el = view(&app.st);
                ui::render_to_png(&el, 1200, 760, &out.join(format!("{}-{}.png", theme.as_str(), sec.id))).unwrap();
            }
            set_query("picom".into());
            ui::render_to_png(&view(&app.st), 1200, 760, &out.join(format!("{}-search.png", theme.as_str()))).unwrap();
            set_query(String::new());
        }
        // Pantalla with two X11 outputs (Xvfb has only one): the primary's
        // badge and the other's button.
        let o = |name: &str, x: i32, primary: bool| {
            json!({"name": name, "primary": primary, "enabled": true, "x": x, "y": 0, "w": 1920, "h": 1200,
                "mode": "1920x1200", "rate": 60.0, "scale": 1.0, "sink": false, "preferred": "1920x1200",
                "resolutions": [{"res": "1920x1200", "rates": [60.0]}, {"res": "1920x1080", "rates": [60.0]}]})
        };
        app.st.topics.insert(
            "outputs",
            json!({"dpi": 1.0, "layout": "", "pending": null, "error": null, "save_seq": 0,
                "outputs": [o("eDP-1", 0, true), o("HDMI-1-0", 1920, false)]}),
        );
        app.st.screen = Screen { width: 1600, height: 1000 };
        app.st.ui.insert(SECTION_KEY, SECTIONS.iter().position(|s| s.id == "display").unwrap() as i64);
        for theme in [crate::theme::Theme::Dark, crate::theme::Theme::Light] {
            crate::theme::set(theme);
            let path = out.join(format!("{}-display-two-x11.png", theme.as_str()));
            ui::render_to_png(&view(&app.st), 1600, 1000, &path).unwrap();
        }
        app.st.screen = Screen { width: 1200, height: 760 };
        crate::theme::set(crate::theme::Theme::Dark);
        let mut s = Settings::builtin();
        for (size, accent) in [("compact", "blue"), ("normal", "mono"), ("big", "orange")] {
            s.set("bar.size", Val::Str(size.into())).unwrap();
            s.set("bar.accent", Val::Str(accent.into())).unwrap();
            s.set("workspaces.count", Val::Int(5)).unwrap();
            s.set("bar.clock_format", Val::Str("%I:%M %p".into())).unwrap();
            cfg::install(s.clone());
            crate::theme::set_accent(accent);
            let f = super::super::bar_factor();
            let scale = crate::ui::scale::Scale::new(1.0).times(f);
            let w = super::super::left_dock();
            crate::ui::render_to_png_scaled(super::super::bar::vertical(&app.st), (w / f).round() as u32, (760.0 / f) as u32, scale, None, &out.join(format!("bar-left-{size}.png"))).unwrap();
            app.st.pos = BarPos::Top;
            crate::ui::render_to_png_scaled(super::super::bar::horizontal(&app.st), (1200.0 / f) as u32, 35, scale, None, &out.join(format!("bar-top-{size}.png"))).unwrap();
            app.st.pos = BarPos::Left;
        }
        crate::theme::set_accent("mono");
        cfg::install(Settings::builtin());
    }

    /// Every text of `el` with its wrap and ellipsize flags.
    fn text_flags(el: &Element<Msg>, out: &mut Vec<(String, bool, Ellipsize)>) {
        match &el.kind {
            ui::Kind::Text { text, wrap, ellipsize, .. } => out.push((text.clone(), *wrap, *ellipsize)),
            ui::Kind::Box { children, .. } | ui::Kind::Overlay { children } => {
                children.iter().for_each(|c| text_flags(c, out));
            }
            _ => {}
        }
    }

    /// A row is its name and its control: the hints only feed the search.
    #[test]
    fn rows_show_no_help_text() {
        let app = super::super::ShellApp::new();
        let s = Settings::builtin();
        // Its own: without them the language is the process's, which other
        // tests change meanwhile.
        cfg::install(s.clone());
        for e in ENTRIES {
            let mut found = Vec::new();
            text_flags(&setting_row(e, &app.st, &s), &mut found);
            assert!(found.iter().any(|(t, ..)| t == e.label()), "{}", e.id);
            for hint in [e.hint_es, e.hint_en] {
                assert!(hint.is_empty() || !found.iter().any(|(t, ..)| t == hint), "{}: {hint}", e.id);
            }
        }
    }

    /// Chips go on as many rows as it takes to stay inside the card.
    #[test]
    fn flow_keeps_every_chip_inside_the_width() {
        let chips: Vec<Element<Msg>> = (0..12)
            .map(|i| {
                ui::row(vec![label(format!("Distribución {i}"), 12.0)])
                    .with(|s| s.padding = Edges::vh(4.0, 9.0))
                    .key(format!("chip_{i}"))
            })
            .collect();
        let el = flow(chips, 300.0, 5.0, 5.0);
        let mut rows = std::collections::BTreeSet::new();
        for i in 0..12 {
            let (x, y, w, _) = ui::locate(&el, 300.0, 2000.0, &format!("chip_{i}")).unwrap();
            assert!(x + w <= 300.5, "chip {i} ends at {}", x + w);
            rows.insert(y.round() as i64);
        }
        assert!(rows.len() > 1 && rows.len() < 12, "{rows:?}");
    }

    /// Crítica 1: the outline of an off switch or a field reaches 3:1
    /// against the card in every style and theme, and stays close to it.
    #[test]
    fn outlines_reach_three_to_one_against_the_card() {
        let hex = Color::hex;
        let cards = [
            ("pildora light", hex(0x18181c), hex(0xf1f2f5)),
            ("pildora dark", hex(0xececf0), hex(0x26262c)),
            ("aylur light", hex(0x1f1f1f), over(hex(0x1f1f1f).transparentize(0.94), hex(0xffffff))),
            ("aylur dark", hex(0xeeeeee), over(hex(0xeeeeee).transparentize(0.94), hex(0x171717))),
        ];
        for (name, ink, card) in cards {
            let line = edge_line_for(ink, card);
            let c = contrast(line, card);
            assert!((3.0..4.5).contains(&c), "{name}: {c:.2}");
        }
        // The panel's own colors, whatever style the tests run with.
        assert!(contrast(edge_line(card_color()), card_color()) >= 3.0);
        assert!(contrast(edge_line(t::bg()), t::bg()) >= 3.0);
    }

    /// The slider's ring: a pill under the slider, 2 px taller than the
    /// track, in the outline color; the plain track is opaque over it.
    #[test]
    fn sliders_get_the_outline_round_their_track() {
        let bar = ui::slider(0.5, ui::Direction::Row, track_color(), t::accent(), 6.0, |_| Msg::Many(Vec::new()));
        let Kind::Overlay { children } = grooved(bar, 6.0).kind else { panic!("not an overlay") };
        assert_eq!(children[0].style.height, Some(8.0));
        assert_eq!(children[0].style.background, Some(edge_line(card_color())));
        assert!(matches!(children[1].kind, Kind::Slider { .. }));
        assert_eq!(track_color().a, 255);
    }

    /// The indicator: as long as the share in view, from the top to the
    /// bottom of the window as the list goes.
    #[test]
    fn the_indicator_follows_the_offset() {
        assert_eq!(thumb(400.0, 1000.0, 0.0), Some((0.0, 160.0)));
        assert_eq!(thumb(400.0, 1000.0, 300.0), Some((120.0, 160.0)));
        assert_eq!(thumb(400.0, 1000.0, 600.0), Some((240.0, 160.0)));
        assert_eq!(thumb(400.0, 1000.0, 900.0), Some((240.0, 160.0)));
        // Very long lists keep a thumb that can be seen.
        assert_eq!(thumb(400.0, 40_000.0, 0.0), Some((0.0, THUMB_MIN)));
        assert_eq!(thumb(400.0, 400.0, 0.0), None);
        assert_eq!(thumb(400.0, 300.0, 0.0), None);
        assert!(list_id(3, None) >= 0 && list_id(3, Some("brillo")) < 0);
        assert_ne!(list_id(3, Some("brillo")), list_id(3, Some("blur")));
    }

    fn locate(el: &Element<Msg>, key: &str) -> (f32, f32, f32, f32) {
        ui::locate(el, 1600.0, 1000.0, key).unwrap_or_else(|| panic!("no {key}"))
    }

    fn find<'a>(el: &'a Element<Msg>, key: &str) -> Option<&'a Element<Msg>> {
        if el.key.as_deref() == Some(key) {
            return Some(el);
        }
        match &el.kind {
            Kind::Box { children, .. } | Kind::Overlay { children } => children.iter().find_map(|c| find(c, key)),
            Kind::Scroll { child, .. } => find(child, key),
            _ => None,
        }
    }

    /// The list runs down to 16–24 px from the panel's edge, the row that
    /// goes on is cut there, and the wheel moves it under a 3 px indicator.
    #[test]
    fn the_list_runs_to_the_footer_and_the_wheel_moves_it() {
        use crate::ui::App;
        let mut app = super::super::ShellApp::new();
        app.st.screen = Screen { width: 1600, height: 1000 };
        let bar = SECTIONS.iter().position(|s| s.id == "bar").unwrap();
        app.st.ui.insert(SECTION_KEY, bar as i64);
        let el = view_on(&app.st, app.st.screen);
        let panel = locate(&el, "settings_panel");
        let list = locate(&el, "settings_list");
        let gap = panel.1 + panel.3 - (list.1 + list.3);
        assert!((16.0..=24.0).contains(&gap), "list ends {gap} px from the edge");
        let first = locate(&el, "settings_row_position").1;
        let thumb0 = locate(&el, "settings_scroll_thumb");
        assert_eq!(thumb0.2, THUMB_W);
        assert_eq!(thumb0.1, list.1);
        // A wheel step down: rows up by one step, the indicator down.
        let wheel = |el: &Element<Msg>, dir| {
            let scroll = find(el, "settings_list").and_then(|l| match &l.kind {
                Kind::Overlay { children } => children.first(),
                _ => None,
            });
            (scroll.and_then(|s| s.on_scroll.as_ref()).expect("on_scroll"))(dir)
        };
        let down = wheel(&el, ui::ScrollDir::Down);
        app.update(down);
        let el = view_on(&app.st, app.st.screen);
        assert_eq!(locate(&el, "settings_row_position").1, first - SCROLL_STEP);
        assert!(locate(&el, "settings_scroll_thumb").1 > thumb0.1);
        // Up past the top stops at the top.
        for _ in 0..3 {
            let up = wheel(&view_on(&app.st, app.st.screen), ui::ScrollDir::Up);
            app.update(up);
        }
        assert_eq!(locate(&view_on(&app.st, app.st.screen), "settings_row_position").1, first);
        // A burst of steps on one view (several wheel events before the
        // next frame): each one counts.
        let el = view_on(&app.st, app.st.screen);
        for _ in 0..3 {
            app.update(wheel(&el, ui::ScrollDir::Down));
        }
        let el = view_on(&app.st, app.st.screen);
        assert_eq!(locate(&el, "settings_row_position").1, first - 3.0 * SCROLL_STEP);
        for _ in 0..3 {
            app.update(wheel(&el, ui::ScrollDir::Up));
        }
        assert_eq!(locate(&view_on(&app.st, app.st.screen), "settings_row_position").1, first);
        // Another page starts at its top.
        let down = wheel(&view_on(&app.st, app.st.screen), ui::ScrollDir::Down);
        app.update(down);
        let display = SECTIONS.iter().position(|s| s.id == "display").unwrap();
        app.st.ui.insert(SECTION_KEY, display as i64);
        let el = view_on(&app.st, app.st.screen);
        assert_eq!(locate(&el, "settings_list").1, locate(&el, "settings_row_disp_outputs").1);
    }

    /// Pantalla with two monitors: the first view already shows 56 px or
    /// more of the arrangement map (it was all under the edge).
    #[test]
    fn two_monitors_show_the_map_in_the_first_view() {
        let mut app = super::super::ShellApp::new();
        app.st.screen = Screen { width: 1600, height: 1000 };
        let o = |name: &str, x: i32, primary: bool| {
            serde_json::json!({"name": name, "primary": primary, "enabled": true, "x": x, "y": 0, "w": 1600, "h": 1000,
                "mode": "1600x1000", "rate": 60.0, "scale": 1.0, "sink": false, "preferred": "1600x1000",
                "resolutions": [{"res": "1920x1080", "rates": [60.0]}, {"res": "1600x1000", "rates": [60.0]}]})
        };
        app.st.topics.insert(
            "outputs",
            serde_json::json!({"dpi": 1.0, "layout": "", "pending": null, "error": null, "save_seq": 0,
                "outputs": [o("WAYLAND-1", 0, true), o("EXTRA-1", 1600, false)]}),
        );
        let display = SECTIONS.iter().position(|s| s.id == "display").unwrap();
        app.st.ui.insert(SECTION_KEY, display as i64);
        let el = view_on(&app.st, app.st.screen);
        let list = locate(&el, "settings_list");
        let map = locate(&el, p2::CANVAS);
        let shown = (list.1 + list.3).min(map.1 + map.3) - map.1;
        assert!(shown >= 56.0, "only {shown} px of the map in view");
    }

    /// The whole list of categories shows at the panel's own height.
    #[test]
    fn the_sidebar_needs_no_scrolling() {
        let mut app = super::super::ShellApp::new();
        let screen = crate::ui::Screen { width: 1920, height: 1080 };
        app.st.screen = screen;
        let el = view_on(&app.st, screen);
        let mut probe = crate::ui::probe::Probe::new();
        let panel = probe.rect_of(&el, 1920.0, 1080.0, "settings_panel").unwrap();
        let (last, _) = nav_order().last().unwrap();
        let last = probe.rect_of(&el, 1920.0, 1080.0, &format!("settings_nav_{}", SECTIONS[last].id)).unwrap();
        assert!(last.1 + last.3 + 12.0 <= panel.1 + panel.3, "{last:?} in {panel:?}");
    }

    /// Every category fits the sidebar, bold, with its 12 px after the
    /// name, so the selection keeps its round end. At each output's scale:
    /// letters round to whole pixels and take more room at some.
    #[test]
    fn categories_fit_the_sidebar() {
        for sec in SECTIONS {
            for title in [sec.es, sec.en] {
                for scale in [1.0, 1.25, 1.5, 5.0 / 3.0, 2.0] {
                    let el = nav_content(sec.icon, title).with(|s| s.font_weight = Some(FontWeight::Bold));
                    let w = ui::scale::viewing(ui::scale::Scale::output(scale), || ui::measure(el, 1000.0).0);
                    assert!(w <= SIDEBAR - 28.0, "{title}: {w} px in {} at {scale}", SIDEBAR - 28.0);
                }
            }
        }
    }

    /// Down to a turned 768 px monitor the sidebar keeps its names; on a
    /// narrower one (615: 1.25 scale) it keeps the icons alone, the same
    /// buttons and selection, and nothing of the panel goes past its edge.
    #[test]
    fn sidebar_keeps_the_icons_alone_when_narrow() {
        use crate::theme::{scoped, ColorStyle, Theme};
        let mut probe = crate::ui::probe::Probe::new();
        for style in [ColorStyle::Aylur, ColorStyle::Pildora] {
            scoped(Some((Theme::Dark, style)));
            let mut app = super::super::ShellApp::new();
            for (w, full) in [(1920, true), (1024, true), (768, true), (615, false), (560, false)] {
                let screen = crate::ui::Screen { width: w, height: 1024 };
                app.st.screen = screen;
                let el = view_on(&app.st, screen);
                let (sw, sh) = (w as f32, 1024.0);
                let inks = probe.ink(&el, sw, sh);
                for (_, sec) in nav_order() {
                    let b = probe.rect_of(&el, sw, sh, &format!("settings_nav_{}", sec.id)).unwrap();
                    let inside: Vec<_> = inks
                        .iter()
                        .filter(|i| i.rect.0 >= b.0 - 0.5 && i.rect.0 + i.rect.2 <= b.0 + b.2 + 0.5 && i.rect.1 >= b.1 - 0.5 && i.rect.1 + i.rect.3 <= b.1 + b.3 + 0.5)
                        .collect();
                    assert_eq!(inside.len(), if full { 2 } else { 1 }, "{style:?} {w} {}: {inside:?}", sec.id);
                    // The sidebar less its 16 px left and 12 px right.
                    assert_eq!(b.2, if full { SIDEBAR } else { SIDEBAR_ICONS } - 28.0, "{style:?} {w} {}", sec.id);
                }
                let panel = probe.rect_of(&el, sw, sh, "settings_panel").unwrap();
                for i in inks.iter().filter(|i| i.rect.1 < panel.1 + panel.3) {
                    assert!(i.rect.0 + i.rect.2 <= panel.0 + panel.2 + 0.5, "{style:?} {w}: {} past the panel", i.what);
                }
            }
        }
        scoped(None);
    }

    /// Placeholders (examples, inherited values) are Text 2 at 4.5:1 or
    /// more on the field; a value is the input's own text.
    #[test]
    fn placeholders_are_readable_text_two() {
        let field = text_field("other.screenshot_watermark", "", "Ada");
        let Kind::Overlay { children } = &field.kind else { panic!("no placeholder label") };
        assert!(matches!(&children[0].kind, Kind::Text { text, .. } if text == "Ada"));
        assert_eq!(children[0].style.color, Some(t::muted()));
        assert!(matches!(&children[1].kind, Kind::Input { placeholder, .. } if placeholder.is_empty()));
        assert!(children[1].style.background.is_none() && field.style.background.is_some());
        assert_eq!(field.style.width, Some(260.0));
        let typed = text_field("other.screenshot_watermark", "Mío", "Ada");
        assert!(matches!(typed.kind, Kind::Input { .. }));
        // The field's fill on the card, both pildora palettes.
        for theme in [crate::theme::Theme::Light, crate::theme::Theme::Dark] {
            crate::theme::scoped(Some((theme, crate::theme::ColorStyle::Pildora)));
            let fill = field_style(card_color()).background.map(|f| over(f, card_color())).unwrap();
            let c = contrast(t::muted(), fill);
            crate::theme::scoped(None);
            assert!(c >= 4.5, "{theme:?}: {c:.2}");
        }
    }

    #[test]
    fn the_keyboard_walks_the_pages_and_clears_the_search() {
        use crate::ui::App;
        let mut app = super::super::ShellApp::new();
        let at = |app: &super::super::ShellApp| app.st.ui(SECTION_KEY);
        // As the sidebar has them: the top bar goes after the bar.
        app.on_key(WINDOW, ui::KeyPress::Down);
        assert_eq!(SECTIONS[at(&app) as usize].id, "notch");
        app.on_key(WINDOW, ui::KeyPress::Down);
        assert_eq!(SECTIONS[at(&app) as usize].id, "workspaces");
        app.on_key(WINDOW, ui::KeyPress::Up);
        app.on_key(WINDOW, ui::KeyPress::Up);
        app.on_key(WINDOW, ui::KeyPress::BackTab);
        assert_eq!(SECTIONS[at(&app) as usize].id, "general");
        app.on_key(WINDOW, ui::KeyPress::Tab);
        assert_eq!(at(&app), 0);

        app.update(Msg::Input(SEARCH, "luz".into()));
        app.on_key(WINDOW, ui::KeyPress::Down);
        assert_eq!((at(&app), query().as_str()), (0, "luz"));
        assert!(escape(WINDOW).is_some());
        app.on_escape(WINDOW);
        assert!(query().is_empty() && escape(WINDOW).is_none());
    }
}
