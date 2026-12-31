//! Ajustes de la barra: `~/.config/nosbar/settings.toml`.
//!
//! Solo la barra lee y escribe ese archivo. Los valores salen en capas:
//! los defaults de aquí (`DEFS`), luego los del perfil del repo
//! (`profiles/<perfil>/nosbar.toml`, junto al `i3.conf` que apunta
//! `~/.config/i3-local/profile.conf`) y al final lo que cambió el usuario.
//! El archivo del usuario guarda solo lo que difiere de los defaults, así que
//! un cambio en el perfil sí llega a quien no tocó ese ajuste.
//!
//! El formato es un subconjunto de TOML (secciones, `clave = valor` con
//! cadenas, enteros, flotantes y booleanos, comentarios `#`). Un archivo que
//! falta o una línea inválida no rompe nada: se usan los defaults y se avisa
//! en el log. La escritura es atómica (archivo temporal + rename).
//!
//! Lo que toca i3 o X (gaps de la barra por workspace, workspaces en el monitor principal)
//! se escribe además en `~/.config/i3-local/zz-nosbar-settings.conf`, que el
//! `include ~/.config/i3-local/*.conf` del config de i3 ya carga, y los
//! efectos de picom en `~/.config/nosbar/picom.conf` (copia del
//! `~/.config/picom/picom.conf` con reglas extra al final).

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use crate::services::access;

/// Versión del formato del archivo. Sube cuando cambie el significado de una clave.
pub const VERSION: i64 = 1;

#[derive(Clone, Debug, PartialEq)]
pub enum Val {
    Bool(bool),
    Int(i64),
    Float(f64),
    Str(String),
}

impl Val {
    pub fn as_bool(&self) -> Option<bool> {
        match self {
            Self::Bool(b) => Some(*b),
            _ => None,
        }
    }
    pub fn as_int(&self) -> Option<i64> {
        match self {
            Self::Int(i) => Some(*i),
            _ => None,
        }
    }
    pub fn as_float(&self) -> Option<f64> {
        match self {
            Self::Float(f) => Some(*f),
            Self::Int(i) => Some(*i as f64),
            _ => None,
        }
    }
    pub fn as_str(&self) -> Option<&str> {
        match self {
            Self::Str(s) => Some(s),
            _ => None,
        }
    }

    fn to_toml(&self) -> String {
        match self {
            Self::Bool(b) => b.to_string(),
            Self::Int(i) => i.to_string(),
            Self::Float(f) => {
                let s = format!("{f}");
                if s.contains(['.', 'e', 'E']) || !f.is_finite() {
                    s
                } else {
                    format!("{s}.0")
                }
            }
            Self::Str(s) => quote(s),
        }
    }

    pub fn to_json(&self) -> serde_json::Value {
        match self {
            Self::Bool(b) => (*b).into(),
            Self::Int(i) => (*i).into(),
            Self::Float(f) => (*f).into(),
            Self::Str(s) => s.as_str().into(),
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub enum Kind {
    Bool,
    /// The same, or "auto": what the system says (services/access.rs).
    Auto,
    Int(i64, i64),
    Float(f64, f64),
    Choice(&'static [&'static str]),
    /// Free text (paths). Empty is allowed.
    Text,
    /// strftime for the bar clock (chrono).
    Clock,
    /// `#rrggbb` (the custom accent).
    Color,
    /// A theme by its name: one of the shell's (`theme::Palette::NAMES`) or the one
    /// of a file (`theme::store`), which may be gone when it is read.
    Theme,
    /// Comma-separated order of these names: unknown or repeated names are
    /// rejected, missing ones go at the end in this order, and the full
    /// default order is stored as "" (the file keeps only real changes).
    Order(&'static [&'static str]),
}

#[derive(Clone, Copy, Debug)]
enum D {
    B(bool),
    I(i64),
    F(f64),
    S(&'static str),
}

pub struct Def {
    pub key: &'static str,
    pub kind: Kind,
    default: D,
}

/// A value of this setting written as JSON (`Val::to_json`).
pub fn val(key: &str, v: &serde_json::Value) -> Option<(&'static str, Val)> {
    use serde_json::Value;
    let d = def(key)?;
    let v = match (v, d.kind) {
        (Value::Bool(b), _) => Val::Bool(*b),
        (Value::Number(n), Kind::Float(..)) => Val::Float(n.as_f64()?),
        (Value::Number(n), _) => Val::Int(n.as_i64()?),
        (Value::String(s), _) => Val::Str(s.clone()),
        _ => return None,
    };
    Some((d.key, d.coerce(v)?))
}

impl Def {
    pub fn default_val(&self) -> Val {
        match self.default {
            D::B(b) => Val::Bool(b),
            D::I(i) => Val::Int(i),
            D::F(f) => Val::Float(f),
            D::S(s) => Val::Str(s.into()),
        }
    }

    pub fn section(&self) -> &'static str {
        self.key.split_once('.').map_or("", |(s, _)| s)
    }

    pub fn name(&self) -> &'static str {
        self.key.split_once('.').map_or(self.key, |(_, n)| n)
    }

    /// Type check and clamp. None = the value can't be used for this key.
    pub fn coerce(&self, v: Val) -> Option<Val> {
        match (self.kind, v) {
            (Kind::Bool | Kind::Auto, Val::Bool(b)) => Some(Val::Bool(b)),
            (Kind::Auto, Val::Str(s)) => (s == "auto").then_some(Val::Str(s)),
            (Kind::Int(lo, hi), Val::Int(i)) => Some(Val::Int(i.clamp(lo, hi))),
            (Kind::Int(lo, hi), Val::Float(f)) if f.is_finite() && f.fract() == 0.0 => {
                Some(Val::Int((f as i64).clamp(lo, hi)))
            }
            (Kind::Float(lo, hi), v @ (Val::Float(_) | Val::Int(_))) => {
                let f = v.as_float()?;
                f.is_finite().then(|| Val::Float((f.clamp(lo, hi) * 100.0).round() / 100.0))
            }
            // A file from before the style was called "nosbar" still says it.
            (Kind::Choice(list), Val::Str(s)) if s == "ambxst" && list.contains(&"nosbar") => Some(Val::Str("nosbar".into())),
            (Kind::Choice(list), Val::Str(s)) => list.contains(&s.as_str()).then_some(Val::Str(s)),
            (Kind::Text, Val::Str(s)) => (!s.contains('\n')).then_some(Val::Str(s)),
            (Kind::Clock, Val::Str(s)) => clock_format_valid(&s).then_some(Val::Str(s)),
            (Kind::Theme, Val::Str(s)) => crate::theme::store::is_slug(&s).then_some(Val::Str(s)),
            (Kind::Color, Val::Str(s)) => parse_hex(&s).map(|rgb| Val::Str(format!("#{rgb:06x}"))),
            (Kind::Order(names), Val::Str(s)) => normalize_order(&s, names).map(Val::Str),
            _ => None,
        }
    }

    /// Value typed on the command line (`nosbar settings set KEY VALUE`).
    pub fn parse_cli(&self, s: &str) -> Option<Val> {
        let v = match self.kind {
            Kind::Auto if s == "auto" => Val::Str(s.into()),
            Kind::Bool | Kind::Auto => match s {
                "true" | "on" | "yes" | "1" => Val::Bool(true),
                "false" | "off" | "no" | "0" => Val::Bool(false),
                _ => return None,
            },
            Kind::Int(..) => Val::Int(s.trim().parse().ok()?),
            Kind::Float(..) => Val::Float(s.trim().parse().ok()?),
            Kind::Choice(_) | Kind::Text | Kind::Clock | Kind::Color | Kind::Theme | Kind::Order(_) => Val::Str(s.into()),
        };
        self.coerce(v)
    }
}

pub const SECTIONS: &[&str] = &["general", "bar", "notch", "workspaces", "animations", "display", "network", "bluetooth", "sound", "notifications", "keyboard", "power", "wallpaper", "notes", "other", "recorder", "windows", "dock", "accessibility", "themes"];

pub const SIZES: &[&str] = &["compact", "normal", "big"];
pub const ACCENTS: &[&str] = &[
    "mono", "blue", "teal", "green", "yellow", "orange", "red", "magenta", "purple", "custom",
];
/// `notch.accent`: GNOME's accent (or blue), the wallpaper's, none, and
/// GNOME's nine.
pub const NOTCH_ACCENTS: &[&str] = &[
    "system", "wallpaper", "mono", "blue", "teal", "green", "yellow", "orange", "red", "pink", "purple", "slate",
];
/// `notch.palette_accent`: the ones of a palette that has its own
/// (`theme::Tones::accents`); a file's have no name but their place.
pub const PALETTE_ACCENTS: &[&str] = &["blue", "purple", "green", "yellow", "red", "first", "second", "third", "fourth", "fifth", "sixth"];
/// `notch.web_search` at first.
pub const DEFAULT_SEARCH: &str = "https://www.google.com/search?q=";
pub const DEFAULT_CLOCK: &str = "%H:%M";
/// The custom accent before the user picks one.
pub const DEFAULT_ACCENT_COLOR: &str = "#ff8fab";
/// Modules of the bar, in the default order (`bar.order`, pildora): the
/// flexible space goes right after the workspaces.
pub const MODULES: &[&str] = &["avatar", "workspaces", "tools", "tray", "media", "indicators", "battery", "clock"];

/// Pieces of the top bar, in the default order: the ones before "notch" on
/// the left (`notch.order`).
pub const NOTCH_PIECES: &[&str] =
    &["launcher", "workspaces", "overview", "notch", "presets", "tools", "updates", "tray", "controls", "battery", "clock", "power"];
/// Where a setting of the bar is kept while the notch is on. The file is also
/// i3's and Hyprland's, whose bar keeps its own place and style (a build
/// without these keys writes them back as they were).
fn beside_notch(key: &str) -> Option<&'static str> {
    match key {
        "bar.position" => Some("notch.bar_position"),
        "bar.style" => Some("notch.bar_style"),
        "bar.gap" => Some("notch.bar_gap"),
        _ => None,
    }
}

pub static DEFS: &[Def] = &[
    Def { key: "general.language", kind: Kind::Choice(&["en", "es", "auto"]), default: D::S("en") },
    // The first setup was done, or left (views/welcome.rs).
    Def { key: "general.welcomed", kind: Kind::Bool, default: D::B(false) },
    // Right and bottom: aylur and midnight draw them beside the top bar with
    // the notch, and use left / top without it.
    Def { key: "bar.position", kind: Kind::Choice(&["left", "top", "right", "bottom"]), default: D::S("left") },
    Def { key: "bar.size", kind: Kind::Choice(SIZES), default: D::S("normal") },
    Def { key: "bar.clock", kind: Kind::Bool, default: D::B(true) },
    Def { key: "bar.media", kind: Kind::Bool, default: D::B(true) },
    Def { key: "bar.tray", kind: Kind::Bool, default: D::B(true) },
    Def { key: "bar.tools", kind: Kind::Bool, default: D::B(true) },
    Def { key: "bar.indicators", kind: Kind::Bool, default: D::B(true) },
    // The battery's percentage under it (beside it in the top bar).
    Def { key: "bar.battery_percent", kind: Kind::Bool, default: D::B(true) },
    Def { key: "bar.clock_format", kind: Kind::Clock, default: D::S(DEFAULT_CLOCK) },
    Def { key: "bar.avatar", kind: Kind::Text, default: D::S("") },
    Def { key: "bar.autohide", kind: Kind::Bool, default: D::B(true) },
    // With several monitors: on each, or on the main one (services/places.rs).
    Def { key: "bar.outputs", kind: Kind::Choice(&["all", "main"]), default: D::S("all") },
    Def { key: "bar.accent", kind: Kind::Choice(ACCENTS), default: D::S("mono") },
    Def { key: "bar.theme", kind: Kind::Choice(&["dark", "light"]), default: D::S("dark") },
    Def { key: "bar.style", kind: Kind::Choice(crate::theme::ColorStyle::NAMES), default: D::S("aylur") },
    // What each piece shows. Every default keeps the look there was.
    Def { key: "bar.show_avatar", kind: Kind::Bool, default: D::B(true) },
    Def { key: "bar.workspaces", kind: Kind::Bool, default: D::B(true) },
    Def { key: "bar.battery", kind: Kind::Bool, default: D::B(true) },
    Def { key: "bar.power", kind: Kind::Bool, default: D::B(true) },
    Def { key: "bar.order", kind: Kind::Order(MODULES), default: D::S("") },
    // "auto": what each style does (24 h; the 12a's 12 h in pildora).
    Def { key: "bar.clock_hours", kind: Kind::Choice(&["auto", "24", "12"]), default: D::S("auto") },
    Def { key: "bar.clock_seconds", kind: Kind::Bool, default: D::B(false) },
    // "auto": the date beside the time where the style shows it (the
    // horizontal bar of aylur and midnight).
    Def { key: "bar.clock_date", kind: Kind::Choice(&["auto", "on", "off"]), default: D::S("auto") },
    Def { key: "bar.accent_color", kind: Kind::Color, default: D::S(DEFAULT_ACCENT_COLOR) },
    // Automatic theme: by the hours below or by sunrise and sunset.
    Def { key: "bar.theme_auto", kind: Kind::Choice(&["off", "schedule", "sun"]), default: D::S("off") },
    Def { key: "bar.theme_light", kind: Kind::Int(0, 1439), default: D::I(420) },
    Def { key: "bar.theme_dark", kind: Kind::Int(0, 1439), default: D::I(1140) },
    // Pildora: space between the capsule and the screen edge.
    Def { key: "bar.gap", kind: Kind::Int(0, 32), default: D::I(12) },
    // The last upright place it had: where `bar toggle` goes from the top.
    Def { key: "bar.side", kind: Kind::Choice(&["left", "right"]), default: D::S("left") },
    Def { key: "bar.opacity", kind: Kind::Float(0.4, 1.0), default: D::F(1.0) },
    // The top bar with the notch (views/notch): auto = on GNOME.
    Def { key: "notch.enabled", kind: Kind::Choice(&["auto", "on", "off"]), default: D::S("auto") },
    // `beside_notch`: the bar on top, its style on a side, and the capsule at
    // the pills' distance.
    Def { key: "notch.bar_position", kind: Kind::Choice(&["left", "top", "right", "bottom"]), default: D::S("top") },
    Def { key: "notch.bar_style", kind: Kind::Choice(crate::theme::ColorStyle::NAMES), default: D::S("nosbar") },
    Def { key: "notch.bar_gap", kind: Kind::Int(0, 32), default: D::I(4) },
    // Its pieces: their order, with the notch between both sides, and the
    // ones left out (comma-separated).
    Def { key: "notch.order", kind: Kind::Order(NOTCH_PIECES), default: D::S("") },
    Def { key: "notch.hidden", kind: Kind::Text, default: D::S("") },
    // The two sides of the bar as long as each other, with the closed notch in
    // the middle; as long as what they have, with the same room at both sides
    // of the notch; or with it in the middle of the screen whatever they have.
    Def { key: "notch.place", kind: Kind::Choice(&["sym", "even", "center"]), default: D::S("sym") },
    // To be as long as the other, the longer side keeps what matters least for
    // when the pointer is on it (views/notch/bar.rs, `TUCKS`).
    Def { key: "notch.tuck", kind: Kind::Bool, default: D::B(true) },
    Def { key: "notch.weather", kind: Kind::Bool, default: D::B(true) },
    // The sessions of Claude Code, while there are any (services/claude.rs).
    Def { key: "notch.claude", kind: Kind::Bool, default: D::B(true) },
    // An SVG of one color takes the accent; the ghost while it isn't there.
    Def { key: "notch.launcher_icon", kind: Kind::Text, default: D::S("") },
    // The avatar in its place, and in which bar.
    Def { key: "notch.launcher_photo", kind: Kind::Choice(&["side", "always", "off"]), default: D::S("always") },
    // The closed notch while something plays: its buttons under the
    // pointer or always, or nothing of it; and what the wheel changes.
    Def { key: "notch.media", kind: Kind::Choice(&["hover", "always", "off"]), default: D::S("hover") },
    Def { key: "notch.scroll", kind: Kind::Choice(&["volume", "track"]), default: D::S("volume") },
    // The tunnel's address and the pinned target (views/notch/bar_vpn.rs):
    // auto = while there is a tunnel.
    Def { key: "notch.vpn", kind: Kind::Choice(&["auto", "always", "off"]), default: D::S("auto") },
    // Tray icons behind the arrow and the order of the ones put by hand
    // (`Item::app`, separated by |), and the minutes of the pomodoro and the
    // countdown (services/timer.rs).
    Def { key: "notch.tray_hidden", kind: Kind::Text, default: D::S("") },
    Def { key: "notch.tray_order", kind: Kind::Text, default: D::S("") },
    Def { key: "notch.focus_min", kind: Kind::Int(1, 180), default: D::I(25) },
    Def { key: "notch.break_min", kind: Kind::Int(1, 60), default: D::I(5) },
    Def { key: "notch.timer_min", kind: Kind::Int(1, 720), default: D::I(10) },
    // The colors of all of it, dark and light (`theme::Palette`), and the
    // accent of a palette that has its own.
    Def { key: "notch.palette", kind: Kind::Theme, default: D::S("nosbar") },
    Def { key: "notch.palette_accent", kind: Kind::Choice(PALETTE_ACCENTS), default: D::S("blue") },
    // Its accent, apart from the bar's (`theme::notch_accent`), and whether
    // GNOME's apps take the nearest of theirs too.
    Def { key: "notch.accent", kind: Kind::Choice(NOTCH_ACCENTS), default: D::S("system") },
    Def { key: "notch.accent_apps", kind: Kind::Bool, default: D::B(false) },
    // The line around the bar and the dock (views/notch/contour.rs): never,
    // where the wallpaper hides them, or always.
    Def { key: "notch.outline", kind: Kind::Choice(&["off", "auto", "always"]), default: D::S("off") },
    // The face of the sliders of the menus (views/notch/pieces.rs): the box
    // that fills up to the ghost, or the line up to it with its number.
    Def { key: "notch.slider", kind: Kind::Choice(&["fill", "line"]), default: D::S("fill") },
    // Hours between two looks for updates of the packages (services/updates.rs).
    Def { key: "notch.updates", kind: Kind::Choice(&["off", "1", "3", "6", "12", "24"]), default: D::S("3") },
    // Where the launcher searches the web; the text goes at the end.
    Def { key: "notch.web_search", kind: Kind::Text, default: D::S(DEFAULT_SEARCH) },
    // Its metrics page: ms between samples and the graph's zoom.
    Def { key: "notch.metrics_interval", kind: Kind::Int(500, 10_000), default: D::I(2100) },
    Def { key: "notch.metrics_zoom", kind: Kind::Float(0.0, 1.0), default: D::F(0.4) },
    // Pantalla, Sonido. Defaults keep today's behavior: no night light,
    // no idle lock or blanking, 5 % volume step, no saved monitor layout.
    // "auto" (sunset to sunrise) is GNOME's; on GNOME these four mirror its own.
    Def { key: "display.night_light", kind: Kind::Choice(&["off", "on", "schedule", "auto"]), default: D::S("off") },
    Def { key: "display.night_temp", kind: Kind::Float(2500.0, 6500.0), default: D::F(4000.0) },
    Def { key: "display.night_start", kind: Kind::Int(0, 1439), default: D::I(1200) },
    Def { key: "display.night_end", kind: Kind::Int(0, 1439), default: D::I(420) },
    Def { key: "display.screen_off", kind: Kind::Int(0, 600), default: D::I(0) },
    Def { key: "display.lock", kind: Kind::Int(0, 600), default: D::I(0) },
    Def { key: "display.outputs", kind: Kind::Text, default: D::S("") },
    // The main monitor, by its connector, where the desktop has none
    // (Hyprland; services/places.rs). Empty: the laptop's.
    Def { key: "display.main", kind: Kind::Text, default: D::S("") },
    Def { key: "sound.volume_step", kind: Kind::Int(1, 25), default: D::I(5) },
    // The apps that play, each with its level, in the menu of the sound.
    Def { key: "sound.menu_apps", kind: Kind::Bool, default: D::B(true) },
    Def { key: "workspaces.count", kind: Kind::Int(1, 10), default: D::I(10) },
    Def { key: "workspaces.gestures", kind: Kind::Bool, default: D::B(true) },
    Def { key: "workspaces.gesture_sensitivity", kind: Kind::Float(0.5, 2.0), default: D::F(1.0) },
    Def { key: "workspaces.primary_only", kind: Kind::Bool, default: D::B(false) },
    // On GNOME, the first half on the primary monitor and the rest on the
    // second one, each showing its own (gnome/nosbar@nosfeik/reparto.js).
    Def { key: "workspaces.split", kind: Kind::Bool, default: D::B(true) },
    // Swipes go to the next/previous workspace with windows (then a new one).
    Def { key: "workspaces.skip_empty", kind: Kind::Bool, default: D::B(true) },
    // What each one shows (views/notch/bar_ws.rs): rings with a dot in the
    // occupied ones, dots, its number, 一二三, or the last used app there as a
    // glyph or as its own icon (services/wsicons.rs).
    Def { key: "workspaces.style", kind: Kind::Choice(&["circles", "dots", "numbers", "kanji", "glyphs", "icons"]), default: D::S("circles") },
    // The current one, on the notch's bar: the ghost in the place of what it
    // shows, that on the accent, or a line of it below.
    Def { key: "workspaces.current", kind: Kind::Choice(&["ghost", "fill", "line"]), default: D::S("ghost") },
    // Off, only the ones with windows and the current one are there.
    Def { key: "workspaces.empty", kind: Kind::Bool, default: D::B(true) },
    Def { key: "workspaces.wheel", kind: Kind::Bool, default: D::B(true) },
    Def { key: "workspaces.icon_style", kind: Kind::Choice(&["color", "grey", "nerd"]), default: D::S("color") },
    // Every window alike, on GNOME (services/windows.rs). The gap is also the
    // one between tiled windows.
    Def { key: "windows.titles", kind: Kind::Bool, default: D::B(true) },
    Def { key: "windows.radius", kind: Kind::Float(0.0, 24.0), default: D::F(12.0) },
    Def { key: "windows.gap", kind: Kind::Float(0.0, 24.0), default: D::F(8.0) },
    // GNOME's windows share the screen by themselves (services/tiling.rs).
    Def { key: "windows.tiling", kind: Kind::Bool, default: D::B(false) },
    // Tiled, they go without their titles whatever `windows.titles` says.
    Def { key: "windows.tiling_titles", kind: Kind::Bool, default: D::B(false) },
    // Hyprland arranges its own (services/hypr/aspecto.rs): how, and how
    // thick the border of its windows is, in the accent.
    Def { key: "windows.layout", kind: Kind::Choice(&["dwindle", "master", "scrolling"]), default: D::S("dwindle") },
    Def { key: "windows.border", kind: Kind::Float(0.0, 6.0), default: D::F(2.0) },
    // GNOME's activities view. Off, nothing opens it (modulos/vista.js).
    Def { key: "windows.overview", kind: Kind::Bool, default: D::B(false) },
    // The workspace of an app and whether it floats (services/rules.rs).
    Def { key: "windows.rules", kind: Kind::Text, default: D::S("") },
    // The desktop's dock (services/dock.rs): on GNOME they mirror its own,
    // but for the place. "auto" is the edge across from the bar, and "other"
    // what the dock does and has no word here.
    Def { key: "dock.enabled", kind: Kind::Bool, default: D::B(true) },
    Def { key: "dock.position", kind: Kind::Choice(&["auto", "bottom", "left", "right"]), default: D::S("auto") },
    Def { key: "dock.icon_size", kind: Kind::Float(24.0, 80.0), default: D::F(40.0) },
    // As long as its icons, or from one end of its edge to the other.
    Def { key: "dock.length", kind: Kind::Choice(&["icons", "edge"]), default: D::S("icons") },
    Def { key: "dock.hide", kind: Kind::Choice(&["never", "covered", "always"]), default: D::S("always") },
    Def { key: "dock.push", kind: Kind::Bool, default: D::B(true) },
    // On every monitor, or only on the main one (services/places.rs).
    Def { key: "dock.outputs", kind: Kind::Bool, default: D::B(true) },
    Def { key: "dock.running", kind: Kind::Bool, default: D::B(true) },
    Def { key: "dock.launcher", kind: Kind::Bool, default: D::B(true) },
    Def { key: "dock.trash", kind: Kind::Bool, default: D::B(false) },
    Def { key: "dock.drives", kind: Kind::Bool, default: D::B(false) },
    Def { key: "dock.indicator", kind: Kind::Choice(&["dashes", "dots", "line", "other"]), default: D::S("dashes") },
    Def { key: "dock.click", kind: Kind::Choice(&["cycle", "minimize", "previews", "other"]), default: D::S("cycle") },
    // Ours, where the desktop has none (services/hypr/dock.rs): the ids of
    // its apps, in order. GNOME keeps its own list.
    Def { key: "dock.pinned", kind: Kind::Text, default: D::S("") },
    Def { key: "dock.wheel", kind: Kind::Choice(&["none", "windows", "workspaces", "other"]), default: D::S("none") },
    Def { key: "animations.enabled", kind: Kind::Bool, default: D::B(true) },
    Def { key: "animations.reduce_on_low_battery", kind: Kind::Bool, default: D::B(true) },
    Def { key: "animations.reduced", kind: Kind::Auto, default: D::S("auto") },
    Def { key: "animations.blur", kind: Kind::Bool, default: D::B(false) },
    Def { key: "animations.shadows", kind: Kind::Bool, default: D::B(true) },
    Def { key: "animations.corners", kind: Kind::Bool, default: D::B(true) },
    // In percent, on top of the scale of each monitor (`ui::scale::set_text`).
    Def { key: "accessibility.text", kind: Kind::Choice(&["auto", "100", "112", "125", "150"]), default: D::S("auto") },
    Def { key: "accessibility.contrast", kind: Kind::Auto, default: D::S("auto") },
    // Duration of the bar's own transitions (ui::transition, ui::tween).
    Def { key: "animations.speed", kind: Kind::Choice(&["slow", "normal", "fast"]), default: D::S("normal") },
    // When the icons move (ui::icon_motion).
    Def { key: "animations.icons", kind: Kind::Choice(&["used", "hover", "still"]), default: D::S("used") },
    // Notificaciones, teclado y touchpad, energía.
    Def { key: "notifications.timeout", kind: Kind::Int(2, 30), default: D::I(5) },
    Def { key: "notifications.dnd_schedule", kind: Kind::Bool, default: D::B(false) },
    Def { key: "notifications.dnd_from", kind: Kind::Int(0, 23), default: D::I(22) },
    Def { key: "notifications.dnd_to", kind: Kind::Int(0, 23), default: D::I(7) },
    // Opt-in (off = the bar as it was before Ajustes): auto do not disturb,
    // grouping, the low battery warning and the power menu confirmation.
    Def { key: "notifications.dnd_fullscreen", kind: Kind::Bool, default: D::B(false) },
    Def { key: "notifications.dnd_sharing", kind: Kind::Bool, default: D::B(false) },
    Def { key: "notifications.group", kind: Kind::Bool, default: D::B(false) },
    Def { key: "notifications.rules", kind: Kind::Text, default: D::S("") },
    // "auto": where each style puts them (next to the bar or top right).
    Def { key: "notifications.position", kind: Kind::Choice(NOTE_POSITIONS), default: D::S("auto") },
    Def { key: "notifications.osd_position", kind: Kind::Choice(&["auto", "right", "left", "bottom"]), default: D::S("auto") },
    Def { key: "keyboard.layouts", kind: Kind::Text, default: D::S("") },
    Def { key: "keyboard.switch", kind: Kind::Choice(&["super_space", "alt_shift", "ctrl_shift", "caps"]), default: D::S("super_space") },
    Def { key: "keyboard.repeat", kind: Kind::Choice(&["slow", "normal", "fast", "very_fast"]), default: D::S("normal") },
    Def { key: "keyboard.tap", kind: Kind::Bool, default: D::B(true) },
    Def { key: "keyboard.natural_scroll", kind: Kind::Bool, default: D::B(false) },
    Def { key: "keyboard.touchpad_speed", kind: Kind::Float(-1.0, 1.0), default: D::F(0.0) },
    Def { key: "power.auto", kind: Kind::Bool, default: D::B(false) },
    Def { key: "power.profile_ac", kind: Kind::Choice(crate::services::power::PROFILES), default: D::S("balanced") },
    Def { key: "power.profile_battery", kind: Kind::Choice(crate::services::power::PROFILES), default: D::S("power-saver") },
    Def { key: "power.low_battery", kind: Kind::Int(0, 50), default: D::I(0) },
    Def { key: "power.confirm", kind: Kind::Bool, default: D::B(false) },
    // services::prefs: wallpaper and Otros.
    Def { key: "wallpaper.folder", kind: Kind::Text, default: D::S("") },
    Def { key: "wallpaper.rotate", kind: Kind::Bool, default: D::B(false) },
    Def { key: "wallpaper.interval", kind: Kind::Int(1, 1440), default: D::I(30) },
    Def { key: "wallpaper.accent", kind: Kind::Bool, default: D::B(false) },
    // How a new one comes in, on GNOME and Hyprland (views/entrance.rs).
    Def { key: "wallpaper.transition", kind: Kind::Choice(WALL_TRANSITIONS), default: D::S("fade") },
    Def { key: "wallpaper.transition_ms", kind: Kind::Int(200, 3000), default: D::I(900) },
    Def { key: "wallpaper.transition_side", kind: Kind::Choice(&["right", "left", "down", "up"]), default: D::S("right") },
    Def { key: "wallpaper.transition_from", kind: Kind::Choice(&["pointer", "center"]), default: D::S("pointer") },
    // Folder of the notch's notes ("" = services::notes::default_folder) and
    // the terminal programs open in ("" = $TERMINAL, then the first one found).
    Def { key: "notes.folder", kind: Kind::Text, default: D::S("") },
    // The shortcuts of the recorder's editor that are the user's (`studio/keys.rs`).
    Def { key: "recorder.editor.keys", kind: Kind::Text, default: D::S("") },
    // How much the editor's preview is worth; what is exported is always whole.
    Def { key: "recorder.editor.preview", kind: Kind::Choice(&["light", "normal", "sharp"]), default: D::S("normal") },
    Def { key: "other.terminal", kind: Kind::Text, default: D::S("") },
    Def { key: "other.screenshot_watermark", kind: Kind::Text, default: D::S("") },
    Def { key: "other.screenshot_watermark_on", kind: Kind::Bool, default: D::B(false) },
    Def { key: "other.screenshot_folder", kind: Kind::Text, default: D::S("") },
    Def { key: "other.screenshot_name", kind: Kind::Clock, default: D::S(crate::services::prefs::SHOT_NAME) },
    Def { key: "other.weather_city", kind: Kind::Text, default: D::S("") },
    Def { key: "other.player", kind: Kind::Text, default: D::S(crate::services::prefs::PLAYER) },
    // Barra de captura (Super+Shift+S, views/snip.rs): el último modo y el
    // audio de las grabaciones (salida y entrada por default).
    Def { key: "other.capture_mode", kind: Kind::Choice(crate::services::screenshot::snip::MODE_KEYS), default: D::S("rectangle") },
    Def { key: "other.capture_system_audio", kind: Kind::Bool, default: D::B(true) },
    Def { key: "other.capture_mic", kind: Kind::Bool, default: D::B(false) },
    // GNOME: segundos antes de tomarla, la flecha del mouse y ajustar antes.
    Def { key: "other.capture_delay", kind: Kind::Int(0, 10), default: D::I(0) },
    Def { key: "other.capture_cursor", kind: Kind::Bool, default: D::B(false) },
    Def { key: "other.capture_adjust", kind: Kind::Bool, default: D::B(false) },
    // Grabadora (services/recorder/take): un proyecto para el editor o un
    // MP4 listo. Carpeta "" = Videos/Nosbar; micrófono "" = el de siempre;
    // cámara "" = la primera.
    Def { key: "recorder.project", kind: Kind::Bool, default: D::B(true) },
    Def { key: "recorder.folder", kind: Kind::Text, default: D::S("") },
    Def { key: "recorder.countdown", kind: Kind::Int(0, 10), default: D::I(3) },
    Def { key: "recorder.mic_device", kind: Kind::Text, default: D::S("") },
    Def { key: "recorder.camera", kind: Kind::Bool, default: D::B(false) },
    Def { key: "recorder.camera_device", kind: Kind::Text, default: D::S("") },
    Def { key: "recorder.hide_controls", kind: Kind::Bool, default: D::B(false) },
    // The keys pressed go in the project: none, only shortcuts and keys that
    // write nothing, or all that is typed.
    Def { key: "recorder.keys", kind: Kind::Choice(crate::services::recorder::take::keys::Mode::NAMES), default: D::S("off") },
    // Zooms from the clicks put on a new recording by themselves, how close
    // a new zoom gets, and the "zoom here" button on the bar while recording.
    Def { key: "recorder.zoom.auto", kind: Kind::Bool, default: D::B(true) },
    Def { key: "recorder.zoom.scale", kind: Kind::Float(1.2, 4.0), default: D::F(1.8) },
    Def { key: "recorder.zoom.motion", kind: Kind::Choice(&["calm", "normal", "quick"]), default: D::S("normal") },
    // How much the picture of a new recording is blurred while a zoom moves
    // it: 0 is not at all.
    Def { key: "recorder.zoom.blur", kind: Kind::Float(0.0, 1.0), default: D::F(0.4) },
    Def { key: "recorder.bar.zoom_mark", kind: Kind::Bool, default: D::B(false) },
    // The microphone of a new recording: how loud (1 = as it comes) and
    // without the noise of the room. And whether the system's volume of it is
    // turned down while it records, if it is so loud that it is cut.
    Def { key: "recorder.mic.gain", kind: Kind::Float(0.0, 2.0), default: D::F(1.0) },
    Def { key: "recorder.mic.auto_level", kind: Kind::Bool, default: D::B(true) },
    Def { key: "recorder.mic.denoise", kind: Kind::Bool, default: D::B(true) },
    // With what (services/recorder/noise): any other name is the one inside.
    Def { key: "recorder.mic.denoise_model", kind: Kind::Text, default: D::S("builtin") },
    // What the camera is asked for, if it has it; and its window while it
    // records (views/notch/cam.rs): shown, how big, and where, as parts of
    // the room there is across and down.
    Def { key: "recorder.camera.size", kind: Kind::Text, default: D::S("1280x720") },
    Def { key: "recorder.camera.fps", kind: Kind::Int(5, 120), default: D::I(30) },
    Def { key: "recorder.camera.preview", kind: Kind::Bool, default: D::B(true) },
    Def { key: "recorder.camera.preview_size", kind: Kind::Choice(&["small", "medium", "large"]), default: D::S("medium") },
    Def { key: "recorder.camera.preview_at", kind: Kind::Text, default: D::S("1,1") },
    // The blurred band around the webcam's bubble.
    Def { key: "recorder.camera.halo", kind: Kind::Bool, default: D::B(true) },
    // What the bubble does while the view is close.
    Def { key: "recorder.camera.zoom", kind: Kind::Choice(&["off", "shrink", "grow"]), default: D::S("shrink") },
    // The format a new recording opens with, by the preset's name.
    Def { key: "recorder.export.preset", kind: Kind::Text, default: D::S("original") },
    // How a new recording looks: like the last one that was edited, or as the
    // look with this name (services/recorder/looks.rs).
    Def { key: "recorder.look.keep", kind: Kind::Bool, default: D::B(true) },
    Def { key: "recorder.look.default", kind: Kind::Text, default: D::S("") },
    // The file it makes stays on the clipboard, to be pasted in a chat.
    Def { key: "recorder.export.copy", kind: Kind::Bool, default: D::B(false) },
    // The recorder's captions (services/recorder/voice): 0 = half the cores.
    Def { key: "recorder.captions.model", kind: Kind::Choice(&["tiny", "base", "small", "medium", "turbo"]), default: D::S("base") },
    Def { key: "recorder.captions.language", kind: Kind::Choice(crate::services::recorder::voice::tongues::CODES), default: D::S("auto") },
    Def { key: "recorder.captions.threads", kind: Kind::Int(0, 64), default: D::I(0) },
];

/// The extension's (`modulos/fondo.js`), which `services/hypr/fondo` also has, and any of them or none.
pub const WALL_TRANSITIONS: &[&str] =
    &["fade", "wipe", "wave", "circle", "slide", "blinds", "pixels", "dissolve", "zoom", "random", "none"];

pub const NOTE_POSITIONS: &[&str] = &["auto", "top-left", "top", "top-right", "bottom-left", "bottom-right"];

pub fn def(key: &str) -> Option<&'static Def> {
    DEFS.iter().find(|d| d.key == key)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BarSize {
    Compact,
    Normal,
    Big,
}

impl BarSize {
    /// Extra scale of the bar window over the global HiDPI scale.
    pub fn factor(self) -> f32 {
        match self {
            Self::Compact => 0.85,
            Self::Normal => 1.0,
            Self::Big => 1.15,
        }
    }
}

/// Effective settings: defaults (built-in + profile) under the user's values.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Settings {
    base: BTreeMap<&'static str, Val>,
    user: BTreeMap<&'static str, Val>,
    /// Keys this version doesn't know (a newer build wrote them): full key →
    /// raw TOML value, written back as they were so a downgrade loses nothing.
    extra: BTreeMap<String, String>,
    /// Keys that show what the desktop has (`mirror`), with what the file
    /// said about them: that is what `to_toml` keeps writing.
    mirrored: BTreeMap<&'static str, Option<Val>>,
}

impl Settings {
    /// Built-in defaults only.
    pub fn builtin() -> Self {
        Self {
            base: DEFS.iter().map(|d| (d.key, d.default_val())).collect(),
            user: BTreeMap::new(),
            extra: BTreeMap::new(),
            mirrored: BTreeMap::new(),
        }
    }

    /// Built-in defaults with a profile's defaults file applied on top.
    pub fn with_profile(profile: Option<&str>, warn: &mut Vec<String>) -> Self {
        let mut s = Self::builtin();
        if let Some(text) = profile {
            parse(text, warn, |k, v| {
                s.base.insert(k, v);
            }, |_, _| {});
        }
        s
    }

    /// Load the user's file on top of `self`'s defaults.
    pub fn apply_user(&mut self, text: &str, warn: &mut Vec<String>) {
        let mut user = BTreeMap::new();
        let mut extra = BTreeMap::new();
        parse(text, warn, |k, v| {
            user.insert(k, v);
        }, |k, raw| {
            extra.insert(k, raw);
        });
        self.extra.extend(extra);
        for (k, v) in user {
            if self.base.get(k) != Some(&v) {
                self.user.insert(k, v);
            }
        }
    }

    /// `self` with the user's file as `text` has it now. What shows the
    /// desktop's keeps doing so.
    fn reread(&self, text: &str, warn: &mut Vec<String>) -> Self {
        let mut s = Self { base: self.base.clone(), user: BTreeMap::new(), extra: BTreeMap::new(), mirrored: BTreeMap::new() };
        s.apply_user(text, warn);
        for k in self.mirrored.keys() {
            s.mirror(k, self.get(k));
        }
        s
    }

    /// The key that has it now (`beside_notch`).
    fn own<'a>(&self, key: &'a str) -> &'a str {
        beside_notch(key).filter(|_| self.notch()).unwrap_or(key)
    }

    pub fn get(&self, key: &str) -> Val {
        let key = self.own(key);
        if let Some(v) = self.user.get(key).cloned().or_else(|| self.default_of(key)) {
            return v;
        }
        debug_assert!(false, "unknown setting {key}");
        def(key).map(Def::default_val).unwrap_or(Val::Bool(false))
    }

    /// `get`, where it is.
    fn at(&self, key: &str) -> Option<&Val> {
        let key = self.own(key);
        self.user.get(key).or_else(|| self.base.get(key))
    }

    pub fn default_of(&self, key: &str) -> Option<Val> {
        self.base.get(self.own(key)).cloned()
    }

    /// The top bar with the notch is on ("auto": where nosbar is the whole
    /// desktop).
    pub fn notch(&self) -> bool {
        match self.s("notch.enabled").as_str() {
            "on" => true,
            "off" => false,
            _ => crate::session::full(),
        }
    }

    /// The launcher's icon is the avatar, in a bar that stands or lies.
    pub fn launcher_photo(&self, upright: bool) -> bool {
        match self.s("notch.launcher_photo").as_str() {
            "side" => upright,
            v => v == "always",
        }
    }

    /// The one bar on screen is the top one, with the notch's pills; else it
    /// is the side bar and the notch only shows what is open.
    pub fn top_bar(&self) -> bool {
        self.notch() && matches!(crate::views::BarPos::parse(self.bar_position()).map(|p| p.shown_for(true)), Some(crate::views::BarPos::Top))
    }

    /// The user (or a migration) chose this value; not just a default.
    pub fn is_user_set(&self, key: &str) -> bool {
        self.user.contains_key(self.own(key))
    }

    pub fn set(&mut self, key: &str, v: Val) -> Result<(), String> {
        let d = def(self.own(key)).ok_or_else(|| format!("settings: unknown key {key}"))?;
        let v = d
            .coerce(v.clone())
            .ok_or_else(|| format!("settings: invalid value for {key}: {v:?}"))?;
        if key == "bar.position" && matches!(v.as_str(), Some("left" | "right")) {
            self.set("bar.side", v.clone())?;
        }
        if self.default_of(d.key).as_ref() == Some(&v) {
            self.user.remove(d.key);
        } else {
            self.user.insert(d.key, v);
        }
        Ok(())
    }

    /// `set` for a value that belongs to the desktop (GNOME's night light):
    /// from then on the file keeps its own, for the other sessions.
    pub fn mirror(&mut self, key: &'static str, v: Val) {
        let file = self.user.get(key).cloned();
        self.mirrored.entry(key).or_insert(file);
        let _ = self.set(key, v);
    }

    pub fn set_cli(&mut self, key: &str, value: &str) -> Result<(), String> {
        let d = def(key).ok_or_else(|| format!("settings: unknown key {key}"))?;
        let v = d
            .parse_cli(value)
            .ok_or_else(|| format!("settings: invalid value for {key}: {value}"))?;
        self.set(key, v)
    }

    /// Back to the defaults of one section ("all" = every section).
    pub fn reset(&mut self, section: &str) -> Result<(), String> {
        if section != "all" && !SECTIONS.contains(&section) {
            return Err(format!("settings: unknown section {section}"));
        }
        self.user
            .retain(|k, _| section != "all" && def(k).is_some_and(|d| d.section() != section));
        self.extra
            .retain(|k, _| section != "all" && k.split_once('.').is_some_and(|(s, _)| s != section));
        Ok(())
    }

    /// Back to the default.
    pub fn unset(&mut self, key: &str) {
        self.user.remove(self.own(key));
    }

    /// Keys whose effective value differs between `self` and `other`.
    pub fn changed(&self, other: &Settings) -> Vec<&'static str> {
        DEFS.iter()
            .map(|d| d.key)
            .filter(|k| self.at(k) != other.at(k))
            .collect()
    }

    /// The user's file: only what differs from the defaults.
    pub fn to_toml(&self) -> String {
        // In the language it says.
        let mut out = crate::i18n::either(
            self.english(),
            "# Ajustes de nosbar. Los escribe la barra (Ajustes, Super+Coma);\n\
             # aquí solo queda lo que cambiaste respecto a los defaults.\n",
            "# The settings of nosbar. The bar writes them (Settings, Super+Comma);\n\
             # only what you changed from the defaults is here.\n",
        )
        .to_owned();
        out.push_str(&format!("version = {VERSION}\n"));
        let mut sections: Vec<&str> = SECTIONS.to_vec();
        for k in self.extra.keys() {
            if let Some((sec, _)) = k.split_once('.') {
                if !sections.contains(&sec) {
                    sections.push(sec);
                }
            }
        }
        for section in sections {
            let mut keys: Vec<(&str, String)> = DEFS
                .iter()
                .filter(|d| d.section() == section)
                .filter_map(|d| {
                    let v = self.mirrored.get(d.key).map_or(self.user.get(d.key), Option::as_ref);
                    Some((d.name(), v?.to_toml()))
                })
                .collect();
            keys.extend(self.extra.iter().filter_map(|(k, raw)| {
                let (sec, name) = k.split_once('.')?;
                (sec == section).then(|| (name, raw.clone()))
            }));
            if keys.is_empty() {
                continue;
            }
            out.push_str(&format!("\n[{section}]\n"));
            for (name, v) in keys {
                out.push_str(&format!("{name} = {v}\n"));
            }
        }
        out
    }

    pub fn to_json(&self) -> serde_json::Value {
        let mut map = serde_json::Map::new();
        for d in DEFS {
            map.insert(d.key.into(), self.get(d.key).to_json());
        }
        serde_json::Value::Object(map)
    }

    // ------------------------------------------------------------ typed access

    pub fn b(&self, key: &str) -> bool {
        self.at(key).map_or_else(|| self.get(key).as_bool(), Val::as_bool).unwrap_or(false)
    }
    pub fn s(&self, key: &str) -> String {
        match self.at(key) {
            Some(v) => v.as_str().unwrap_or("").to_owned(),
            None => self.get(key).as_str().unwrap_or("").to_owned(),
        }
    }

    pub fn english(&self) -> bool {
        crate::i18n::says_english(self.get("general.language").as_str().unwrap_or(""))
    }
    pub fn bar_position(&self) -> &'static str {
        match self.s("bar.position").as_str() {
            "top" => "top",
            "right" => "right",
            "bottom" => "bottom",
            _ => "left",
        }
    }
    pub fn bar_size(&self) -> BarSize {
        match self.s("bar.size").as_str() {
            "compact" => BarSize::Compact,
            "big" => BarSize::Big,
            _ => BarSize::Normal,
        }
    }
    pub fn module(&self, name: &str) -> bool {
        self.b(&format!("bar.{name}"))
    }
    pub fn battery_percent(&self) -> bool {
        self.b("bar.battery_percent")
    }
    pub fn clock_format(&self) -> String {
        self.s("bar.clock_format")
    }
    pub fn avatar(&self) -> String {
        self.s("bar.avatar")
    }
    pub fn autohide(&self) -> bool {
        self.b("bar.autohide")
    }
    pub fn accent(&self) -> String {
        self.s("bar.accent")
    }
    pub fn style(&self) -> crate::theme::ColorStyle {
        crate::theme::ColorStyle::parse(&self.s("bar.style")).unwrap_or_default()
    }
    /// The colors of the notch; without it the older bars have theirs.
    pub fn palette(&self) -> crate::theme::Palette {
        self.notch().then(|| crate::theme::Palette::parse(&self.s("notch.palette"))).flatten().unwrap_or_default()
    }
    pub fn theme(&self) -> crate::theme::Theme {
        crate::theme::Theme::parse(&self.s("bar.theme")).unwrap_or_default()
    }
    pub fn workspace_count(&self) -> i64 {
        self.get("workspaces.count").as_int().unwrap_or(10).clamp(1, 10)
    }
    pub fn gestures(&self) -> bool {
        self.b("workspaces.gestures")
    }
    pub fn gesture_sensitivity(&self) -> f64 {
        self.get("workspaces.gesture_sensitivity").as_float().unwrap_or(1.0)
    }
    pub fn primary_only(&self) -> bool {
        self.b("workspaces.primary_only")
    }
    /// Each monitor has workspaces of its own: `workspaces.split` on Hyprland,
    /// as on GNOME; the other key, which says the opposite, on i3 and Sway.
    pub fn split_workspaces(&self) -> bool {
        if crate::session::is_hyprland() { self.b("workspaces.split") } else { !self.primary_only() }
    }
    pub fn skip_empty(&self) -> bool {
        self.b("workspaces.skip_empty")
    }
    /// The titles there are now: tiling has its own setting.
    pub fn window_titles(&self) -> bool {
        self.b(if self.b("windows.tiling") { "windows.tiling_titles" } else { "windows.titles" })
    }
    pub fn window_radius(&self) -> u32 {
        self.get("windows.radius").as_float().unwrap_or(12.0).clamp(0.0, 24.0).round() as u32
    }
    pub fn window_gap(&self) -> u32 {
        self.get("windows.gap").as_float().unwrap_or(8.0).clamp(0.0, 24.0).round() as u32
    }
    /// Occupied workspaces show the last used app instead of a ring. The
    /// older bars have no other look: they draw the rest as rings.
    pub fn ws_icons(&self) -> bool {
        matches!(self.s("workspaces.style").as_str(), "icons" | "glyphs")
    }
    /// "color", "grey" or "nerd".
    pub fn ws_icon_style(&self) -> &'static str {
        if self.s("workspaces.style") == "glyphs" {
            return "nerd";
        }
        match self.s("workspaces.icon_style").as_str() {
            "grey" => "grey",
            "nerd" => "nerd",
            _ => "color",
        }
    }
    /// One of `MODULES` is shown (the avatar's switch is `bar.show_avatar`:
    /// `bar.avatar` is the picture).
    pub fn shows(&self, module: &str) -> bool {
        match module {
            "avatar" => self.b("bar.show_avatar"),
            m => self.module(m),
        }
    }
    /// `MODULES` in the order the pildora bar lays them out.
    pub fn order(&self) -> Vec<&'static str> {
        order_of(&self.s("bar.order"))
    }
    /// `NOTCH_PIECES` in the order of the top bar.
    pub fn notch_order(&self) -> Vec<&'static str> {
        ordered(&self.s("notch.order"), NOTCH_PIECES)
    }
    /// The top bar shows this piece (the notch always).
    pub fn notch_shows(&self, piece: &str) -> bool {
        piece == "notch" || !self.s("notch.hidden").split(',').any(|w| w.trim() == piece)
    }
    /// The closed notch is as far from one side of the bar as from the other.
    pub fn notch_even(&self) -> bool {
        self.s("notch.place") != "center"
    }
    /// And they are as long as each other.
    pub fn notch_sym(&self) -> bool {
        self.s("notch.place") == "sym"
    }
    /// The bar is made of the notch's pieces and the one of the updates is there.
    pub fn updates_piece(&self) -> bool {
        let pieces = self.top_bar() || (self.notch() && self.style() == crate::theme::ColorStyle::Nosbar);
        pieces && self.notch_shows("updates")
    }
    /// `notch.hidden` with `piece` in it or out of it.
    pub fn notch_hidden_with(&self, piece: &str, hide: bool) -> String {
        let hidden = |p: &str| if p == piece { hide && p != "notch" } else { !self.notch_shows(p) };
        NOTCH_PIECES.iter().copied().filter(|p| hidden(p)).collect::<Vec<_>>().join(",")
    }
    /// The clock's strftime: a custom `bar.clock_format`, or the built-in
    /// one with `bar.clock_hours` (auto: 12 h in pildora) and seconds.
    pub fn clock_effective(&self, pildora: bool) -> String {
        let fmt = self.clock_format();
        if fmt != DEFAULT_CLOCK {
            return fmt;
        }
        builtin_clock(self.clock_12h(pildora), self.b("bar.clock_seconds")).to_owned()
    }
    /// The built-in clock uses 12 hours (`auto`: pildora's 12a look).
    pub fn clock_12h(&self, pildora: bool) -> bool {
        match self.s("bar.clock_hours").as_str() {
            "12" => true,
            "24" => false,
            _ => pildora,
        }
    }
    /// The clock on the bar shows 12 hours, a format of its own included.
    pub fn clock_shows_12h(&self, pildora: bool) -> bool {
        use chrono::format::{Item, Numeric, StrftimeItems};
        let fmt = self.clock_effective(pildora);
        let mut hours = StrftimeItems::new(&fmt).filter_map(|i| match i {
            Item::Numeric(Numeric::Hour12, _) => Some(true),
            Item::Numeric(Numeric::Hour, _) => Some(false),
            _ => None,
        });
        hours.next().unwrap_or_else(|| self.clock_12h(pildora))
    }
    /// The date beside the time in a horizontal bar; `style_default` is
    /// what the style does on `auto`.
    pub fn clock_date(&self, style_default: bool) -> bool {
        match self.s("bar.clock_date").as_str() {
            "on" => true,
            "off" => false,
            _ => style_default,
        }
    }
    /// The custom accent, 0xrrggbb.
    pub fn accent_rgb(&self) -> u32 {
        parse_hex(&self.s("bar.accent_color")).unwrap_or(0xff8fab)
    }
    /// "off", "schedule" or "sun".
    pub fn theme_auto(&self) -> &'static str {
        match self.s("bar.theme_auto").as_str() {
            "schedule" => "schedule",
            "sun" => "sun",
            _ => "off",
        }
    }
    /// What the automatic theme wants at `minute` of the day (0..1440);
    /// `sun` = today's sunrise and sunset in minutes. None when it is off
    /// (or "sun" without sun times).
    pub fn auto_theme_at(&self, minute: i64, sun: Option<(i64, i64)>) -> Option<crate::theme::Theme> {
        let (light, dark) = match self.theme_auto() {
            "schedule" => (
                self.get("bar.theme_light").as_int().unwrap_or(420),
                self.get("bar.theme_dark").as_int().unwrap_or(1140),
            ),
            "sun" => sun?,
            _ => return None,
        };
        let day = if light <= dark {
            (light..dark).contains(&minute)
        } else {
            minute >= light || minute < dark
        };
        Some(if day { crate::theme::Theme::Light } else { crate::theme::Theme::Dark })
    }
    /// Pildora: logical px between the capsule and the screen edge.
    pub fn bar_gap(&self) -> f32 {
        self.get("bar.gap").as_int().unwrap_or(12).clamp(0, 32) as f32
    }
    /// Opacity of the bar's background (its content stays opaque).
    pub fn bar_opacity(&self) -> f32 {
        self.get("bar.opacity").as_float().unwrap_or(1.0).clamp(0.4, 1.0) as f32
    }
    /// Factor on the duration of the bar's transitions.
    pub fn anim_duration(&self) -> f32 {
        match self.s("animations.speed").as_str() {
            "slow" => 1.5,
            "fast" => 0.6,
            _ => 1.0,
        }
    }
    /// One of `NOTE_POSITIONS`.
    pub fn note_position(&self) -> &'static str {
        let v = self.s("notifications.position");
        NOTE_POSITIONS.iter().copied().find(|p| *p == v).unwrap_or("auto")
    }
    /// "auto", "right", "left" or "bottom".
    pub fn osd_position(&self) -> &'static str {
        match self.s("notifications.osd_position").as_str() {
            "right" => "right",
            "left" => "left",
            "bottom" => "bottom",
            _ => "auto",
        }
    }
    /// How big what is read is, in percent.
    pub fn text_size(&self) -> u32 {
        self.s("accessibility.text").parse().unwrap_or_else(|_| access::now().text)
    }
    pub fn contrast(&self) -> bool {
        self.get("accessibility.contrast").as_bool().unwrap_or_else(|| access::now().contrast)
    }
    /// When the icons move.
    pub fn icons_move(&self) -> crate::ui::icon_motion::When {
        use crate::ui::icon_motion::When;
        match self.s("animations.icons").as_str() {
            "hover" => When::Hover,
            "still" => When::Never,
            _ => When::Used,
        }
    }
    pub fn effects(&self, low_battery: bool) -> Effects {
        let reduce = low_battery && self.b("animations.reduce_on_low_battery");
        Effects {
            animations: self.b("animations.enabled") && !reduce,
            reduced: self.get("animations.reduced").as_bool().unwrap_or_else(|| access::now().still),
            blur: self.b("animations.blur"),
            shadows: self.b("animations.shadows"),
            corners: self.b("animations.corners"),
        }
    }
}

/// `#rrggbb` or `rrggbb` (any case, spaces around) as 0xrrggbb.
pub fn parse_hex(s: &str) -> Option<u32> {
    let h = s.trim();
    let h = h.strip_prefix('#').unwrap_or(h);
    (h.len() == 6 && h.chars().all(|c| c.is_ascii_hexdigit()))
        .then(|| u32::from_str_radix(h, 16).ok())
        .flatten()
}

/// `bar.order` checked and completed (see `Kind::Order`).
fn normalize_order(s: &str, names: &[&'static str]) -> Option<String> {
    let mut out: Vec<&'static str> = Vec::new();
    for w in s.split(',').map(str::trim).filter(|w| !w.is_empty()) {
        let name = names.iter().copied().find(|n| *n == w)?;
        if out.contains(&name) {
            return None;
        }
        out.push(name);
    }
    // One that came after the order was saved goes where it is by default,
    // before the next one; of a few names by hand, the rest follows them.
    let saved = 2 * out.len() > names.len();
    for (i, n) in names.iter().enumerate() {
        if !out.contains(n) {
            let next = names[i + 1..].iter().find_map(|m| out.iter().position(|o| o == m));
            out.insert(next.filter(|_| saved).unwrap_or(out.len()), n);
        }
    }
    Some(if out == names { String::new() } else { out.join(",") })
}

/// The modules in the order of a `bar.order` value ("" = `MODULES`).
pub fn order_of(value: &str) -> Vec<&'static str> {
    ordered(value, MODULES)
}

/// `names` in the order of a `Kind::Order` value.
fn ordered(value: &str, names: &[&'static str]) -> Vec<&'static str> {
    normalize_order(value, names)
        .filter(|s| !s.is_empty())
        .map_or_else(|| names.to_vec(), |s| s.split(',').filter_map(|w| names.iter().copied().find(|m| *m == w)).collect())
}

/// `order` with `module` moved one place earlier (`-1`) or later (`1`),
/// as a `bar.order` value.
pub fn move_module(order: &[&'static str], module: &str, step: i64) -> String {
    moved(order, module, step, MODULES)
}

/// `move_module` for the pieces of the top bar.
pub fn move_notch_piece(order: &[&'static str], piece: &str, step: i64) -> String {
    moved(order, piece, step, NOTCH_PIECES)
}

fn moved(order: &[&'static str], module: &str, step: i64, names: &[&'static str]) -> String {
    let mut v = order.to_vec();
    if let Some(i) = v.iter().position(|m| *m == module) {
        let j = i as i64 + step;
        if (0..v.len() as i64).contains(&j) {
            v.swap(i, j as usize);
        }
    }
    normalize_order(&v.join(","), names).unwrap_or_default()
}

/// The built-in clock formats.
pub fn builtin_clock(h12: bool, seconds: bool) -> &'static str {
    match (h12, seconds) {
        (false, false) => "%H:%M",
        (false, true) => "%H:%M:%S",
        (true, false) => "%I:%M %p",
        (true, true) => "%I:%M:%S %p",
    }
}

/// The format shows seconds: the bar then redraws every second.
pub fn clock_has_seconds(fmt: &str) -> bool {
    ["%S", "%T", "%X", "%r", "%s"].iter().any(|s| fmt.contains(s))
}

/// Sunrise and sunset (local minutes of the day) at `lat`/`lon` on the day
/// of year `doy`, for a UTC offset of `offset_min`. NOAA's approximation
/// (good to a few minutes). None inside polar day or night.
pub fn sun_times(lat: f64, lon: f64, doy: u32, offset_min: i64) -> Option<(i64, i64)> {
    use std::f64::consts::PI;
    let g = 2.0 * PI / 365.0 * (f64::from(doy) - 1.0);
    let eqtime = 229.18
        * (0.000075 + 0.001868 * g.cos() - 0.032077 * g.sin() - 0.014615 * (2.0 * g).cos() - 0.040849 * (2.0 * g).sin());
    let decl = 0.006918 - 0.399912 * g.cos() + 0.070257 * g.sin() - 0.006758 * (2.0 * g).cos() + 0.000907 * (2.0 * g).sin()
        - 0.002697 * (3.0 * g).cos()
        + 0.00148 * (3.0 * g).sin();
    let lat_r = lat.to_radians();
    let cos_ha = (90.833f64.to_radians().cos() / (lat_r.cos() * decl.cos())) - lat_r.tan() * decl.tan();
    if !(-1.0..=1.0).contains(&cos_ha) {
        return None;
    }
    let ha = cos_ha.acos().to_degrees();
    let local = |m: f64| ((m + offset_min as f64).round() as i64).rem_euclid(1440);
    Some((local(720.0 - 4.0 * (lon + ha) - eqtime), local(720.0 - 4.0 * (lon - ha) - eqtime)))
}

// ---------------------------------------------------------------- toml subset

fn quote(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            c if c.is_control() => out.push_str(&format!("\\u{:04X}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// A quoted string at the start of `s`: (value, rest after the closing quote).
fn unquote(s: &str) -> Option<(String, &str)> {
    let mut chars = s.strip_prefix('"')?.char_indices();
    let body = &s[1..];
    let mut out = String::new();
    while let Some((i, c)) = chars.next() {
        match c {
            '"' => return Some((out, &body[i + 1..])),
            '\\' => match chars.next()?.1 {
                '"' => out.push('"'),
                '\\' => out.push('\\'),
                'n' => out.push('\n'),
                't' => out.push('\t'),
                'u' => {
                    let hex: String = (0..4).filter_map(|_| chars.next().map(|c| c.1)).collect();
                    out.push(char::from_u32(u32::from_str_radix(&hex, 16).ok()?)?);
                }
                _ => return None,
            },
            c => out.push(c),
        }
    }
    None
}

/// `'literal'` strings (no escapes).
fn unquote_literal(s: &str) -> Option<(String, &str)> {
    let body = s.strip_prefix('\'')?;
    let end = body.find('\'')?;
    Some((body[..end].to_owned(), &body[end + 1..]))
}

fn parse_value(raw: &str) -> Option<Val> {
    let raw = raw.trim();
    let (v, rest) = if raw.starts_with('"') {
        let (s, rest) = unquote(raw)?;
        (Val::Str(s), rest)
    } else if raw.starts_with('\'') {
        let (s, rest) = unquote_literal(raw)?;
        (Val::Str(s), rest)
    } else {
        let (token, rest) = raw.split_once('#').map_or((raw, ""), |(t, r)| (t, r));
        let token = token.trim().replace('_', "");
        let v = match token.as_str() {
            "true" => Val::Bool(true),
            "false" => Val::Bool(false),
            t => match t.parse::<i64>() {
                Ok(i) => Val::Int(i),
                Err(_) => Val::Float(t.parse::<f64>().ok().filter(|f| f.is_finite())?),
            },
        };
        let _ = rest;
        return Some(v);
    };
    let rest = rest.trim();
    (rest.is_empty() || rest.starts_with('#')).then_some(v)
}

/// Parse the TOML subset, calling `set` for every valid known key and `keep`
/// (full key, raw value) for well-formed keys this version doesn't know.
/// Problems go to `warn` and the line is skipped.
fn parse(
    text: &str,
    warn: &mut Vec<String>,
    mut set: impl FnMut(&'static str, Val),
    mut keep: impl FnMut(String, String),
) {
    let mut section = String::new();
    for (n, line) in text.lines().enumerate() {
        let n = n + 1;
        let t = line.trim();
        if t.is_empty() || t.starts_with('#') {
            continue;
        }
        if let Some(rest) = t.strip_prefix('[') {
            match rest.split_once(']') {
                Some((name, tail)) if tail.trim().is_empty() || tail.trim().starts_with('#') => {
                    section = name.trim().to_owned();
                }
                _ => warn.push(format!("line {n}: bad section header")),
            }
            continue;
        }
        let Some((key, raw)) = t.split_once('=') else {
            warn.push(format!("line {n}: expected key = value"));
            continue;
        };
        let key = key.trim().trim_matches('"');
        let Some(v) = parse_value(raw) else {
            warn.push(format!("line {n}: bad value for {key}"));
            continue;
        };
        if section.is_empty() {
            if key == "version" {
                match v.as_int() {
                    Some(ver) if ver > VERSION => {
                        warn.push(format!("version {ver} is newer than {VERSION}: unknown keys are ignored"));
                    }
                    Some(_) => {}
                    None => warn.push(format!("line {n}: version must be an integer")),
                }
            } else {
                warn.push(format!("line {n}: {key} outside a section"));
            }
            continue;
        }
        let full = format!("{section}.{key}");
        let Some(d) = def(&full).or_else(|| def(&migrate_key(&full))) else {
            warn.push(format!("line {n}: unknown setting {full} (kept as is)"));
            keep(full, raw.trim().to_owned());
            continue;
        };
        // A piece of another version is skipped: the order of the rest stands.
        let v = match (d.kind, v) {
            (Kind::Order(names), Val::Str(s)) => {
                let (ours, others): (Vec<&str>, Vec<&str>) = s.split(',').map(str::trim).partition(|w| w.is_empty() || names.contains(w));
                if !others.is_empty() {
                    warn.push(format!("line {n}: {full}: skipped {}", others.join(", ")));
                }
                Val::Str(ours.join(","))
            }
            (_, v) => v,
        };
        match d.coerce(v.clone()) {
            Some(v) => set(d.key, v),
            None => warn.push(format!("line {n}: invalid value for {full}: {v:?}")),
        }
    }
}

/// Old key names, kept readable after a rename.
fn migrate_key(key: &str) -> String {
    match key {
        "animations.picom_blur" => "animations.blur".into(),
        "animations.picom_shadows" => "animations.shadows".into(),
        "animations.picom_corners" => "animations.corners".into(),
        "workspaces.sensitivity" => "workspaces.gesture_sensitivity".into(),
        other => other.into(),
    }
}

// ---------------------------------------------------------------- files

pub fn config_dir() -> PathBuf {
    std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| crate::services::util::home().join(".config"))
}

pub fn path() -> PathBuf {
    match std::env::var_os("NOSBAR_SETTINGS") {
        Some(p) => PathBuf::from(p),
        None => config_dir().join("nosbar/settings.toml"),
    }
}

/// `profiles/<perfil>/nosbar.toml` of the installed profile: next to the
/// file `~/.config/i3-local/profile.conf` links to. `NOSBAR_DEFAULTS`
/// overrides it.
pub fn profile_defaults_path() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("NOSBAR_DEFAULTS") {
        return Some(PathBuf::from(p));
    }
    let link = config_dir().join("i3-local/profile.conf");
    let target = std::fs::canonicalize(link).ok()?;
    Some(target.parent()?.join("nosbar.toml"))
}

/// The user's file as this process read or wrote it last.
static SEEN: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);

fn saw(text: &str) {
    *SEEN.lock().unwrap_or_else(|e| e.into_inner()) = Some(text.to_owned());
}

/// `file` could not be written: what is in it is not somebody else's.
pub(crate) fn not_kept(file: &Path) {
    if file == path() {
        saw(&std::fs::read(file).map_or_else(|_| String::new(), |b| String::from_utf8_lossy(&b).into_owned()));
    }
}

/// `now` with what someone wrote in the file since then, if they did: the
/// next save would take it away.
pub fn edited(now: &Settings) -> Option<Settings> {
    // One of ours that is not there yet is not somebody else's.
    if !live() || crate::services::disk::waits(&path()) {
        return None;
    }
    let text = String::from_utf8_lossy(&std::fs::read(path()).ok()?).into_owned();
    if SEEN.lock().unwrap_or_else(|e| e.into_inner()).as_ref().is_none_or(|seen| *seen == text) {
        return None;
    }
    saw(&text);
    let mut warn = Vec::new();
    let s = now.reread(&text, &mut warn);
    report(warn);
    Some(s)
}

/// Only the damaged lines are lost, and the next change writes the file
/// without them: it is kept as it was.
fn report(warn: Vec<String>) {
    if warn.iter().any(|w| !w.ends_with("(kept as is)")) && live() {
        let _ = std::fs::copy(path(), path().with_extension("toml.damaged"));
    }
    for w in warn {
        eprintln!("nosbar: settings: {w}");
    }
}

/// Read everything; never fails. Problems are logged.
pub fn load() -> Settings {
    let mut warn = Vec::new();
    let profile = profile_defaults_path().and_then(|p| std::fs::read_to_string(p).ok());
    let mut s = Settings::with_profile(profile.as_deref(), &mut warn);
    for w in warn.drain(..) {
        eprintln!("nosbar: settings (profile): {w}");
    }
    match std::fs::read(path()) {
        Ok(bytes) => {
            let text = String::from_utf8_lossy(&bytes);
            s.apply_user(&text, &mut warn);
            saw(&text);
            report(std::mem::take(&mut warn));
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            saw("");
            migrate_legacy(&mut s, &crate::services::util::cache_dir());
        }
        Err(e) => warn.push(format!("{}: {e}", path().display())),
    }
    for w in warn {
        eprintln!("nosbar: settings: {w}");
    }
    s
}

/// First start with settings: take the bar position and theme the old
/// daemon remembered in `~/.cache/bar-daemon/{bar-position,theme}`.
pub fn migrate_legacy(s: &mut Settings, cache: &Path) {
    let read = |name: &str| {
        std::fs::read_to_string(cache.join(name))
            .ok()
            .map(|t| t.trim().to_owned())
    };
    if let Some(pos) = read("bar-position").filter(|p| (p == "left" || p == "top") && !s.notch()) {
        let _ = s.set("bar.position", Val::Str(pos));
    }
    if let Some(theme) = read("theme").filter(|t| t == "dark" || t == "light") {
        let _ = s.set("bar.theme", Val::Str(theme));
    }
}

/// Atomic write; creates the folder.
pub fn write_atomic(path: &Path, content: impl AsRef<[u8]>) -> Result<(), String> {
    let dir = path.parent().ok_or("settings: bad path")?;
    std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("settings");
    // Unique per write: threads of this process may write the same file at once.
    static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let seq = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let tmp = dir.join(format!(".{name}.{}.{seq}.tmp", std::process::id()));
    std::fs::write(&tmp, content).and_then(|()| std::fs::rename(&tmp, path)).map_err(|e| {
        // Half a file of a full disk.
        let _ = std::fs::remove_file(&tmp);
        format!("{}: {e}", path.display())
    })
}

/// Write only when the content changed. Ok(true) = written.
pub fn write_if_changed(path: &Path, content: &str) -> Result<bool, String> {
    if std::fs::read_to_string(path).is_ok_and(|old| old == content) {
        return Ok(false);
    }
    write_atomic(path, content).map(|()| true)
}

/// Unit tests never write the user's files nor signal their processes.
pub fn live() -> bool {
    !cfg!(test)
}

pub fn save(s: &Settings) -> Result<(), String> {
    if !live() {
        return Ok(());
    }
    let s = s.clone();
    let text = move || {
        let text = s.to_toml();
        saw(&text);
        text
    };
    crate::services::disk::write(path(), text).inspect_err(|_| not_kept(&path()))
}

// ---------------------------------------------------------------- UI thread store

thread_local! {
    static CURRENT: RefCell<Settings> = RefCell::new(Settings::builtin());
}

/// The settings the views read. Lives on the UI thread (each test thread
/// gets its own copy with the built-in defaults).
pub fn with<R>(f: impl FnOnce(&Settings) -> R) -> R {
    CURRENT.with(|c| f(&c.borrow()))
}

pub fn current() -> Settings {
    with(Settings::clone)
}

pub fn install(s: Settings) {
    crate::i18n::install(s.english());
    CURRENT.with(|c| *c.borrow_mut() = s);
}

pub use crate::i18n::tr;

// ---------------------------------------------------------------- clock

pub fn clock_format_valid(fmt: &str) -> bool {
    use chrono::format::{Item, StrftimeItems};
    use std::fmt::Write;
    // Some specifiers parse but fail when formatted (e.g. `%#z`): try it too.
    !fmt.trim().is_empty()
        && fmt.len() <= 64
        && StrftimeItems::new(fmt).all(|i| !matches!(i, Item::Error))
        && write!(String::new(), "{}", chrono::Local::now().format(fmt)).is_ok()
}

/// A time of the day in 12 or 24 hours, like the clock on the bar:
/// "3:05 PM", "15:05".
pub fn day_time(hour: u32, minute: u32) -> String {
    if with(|s| s.clock_shows_12h(false)) {
        format!("{}:{minute:02} {}", hour12(hour), if hour % 24 < 12 { "AM" } else { "PM" })
    } else {
        format!("{hour:02}:{minute:02}")
    }
}
/// 0 and 12 are both 12.
pub fn hour12(hour: u32) -> u32 {
    (hour + 11) % 12 + 1
}

/// `fmt` applied to `t`; None for an invalid format (never panics). Day
/// and month names (`%a %A %b %B %h`, also inside `%c`) follow
/// `general.language`; chrono itself only knows English.
pub fn format_clock<Tz: chrono::TimeZone>(fmt: &str, t: &chrono::DateTime<Tz>) -> Option<String>
where
    Tz::Offset: std::fmt::Display,
{
    format_clock_in(fmt, t, crate::i18n::english())
}

/// `format_clock` in English or Spanish, whatever the settings say.
pub fn format_clock_in<Tz: chrono::TimeZone>(fmt: &str, t: &chrono::DateTime<Tz>, english: bool) -> Option<String>
where
    Tz::Offset: std::fmt::Display,
{
    use crate::i18n::{day_in, month_in, start};
    use chrono::format::{Fixed, Item, StrftimeItems};
    use chrono::Datelike;
    use std::fmt::Write;
    if !clock_format_valid(fmt) {
        return None;
    }
    let mut out = String::new();
    if english {
        write!(out, "{}", t.format(fmt)).ok()?;
        return Some(out);
    }
    let (day, month) = (day_in(t.weekday(), false), month_in(t.month0(), false));
    let items = StrftimeItems::new(fmt).map(|i| match i {
        Item::Fixed(Fixed::ShortWeekdayName) => Item::Literal(start(day, 3)),
        Item::Fixed(Fixed::LongWeekdayName) => Item::Literal(day),
        Item::Fixed(Fixed::ShortMonthName) => Item::Literal(start(month, 3)),
        Item::Fixed(Fixed::LongMonthName) => Item::Literal(month),
        other => other,
    });
    write!(out, "{}", t.format_with_items(items)).ok()?;
    Some(out)
}

/// The vertical bar stacks the clock: groups split at ':' get the dotted
/// separator between them, words inside a group go on their own lines.
/// "14:30" → [["14"], ["30"]], "02:30 PM" → [["02"], ["30", "PM"]].
pub fn clock_lines(text: &str) -> Vec<Vec<String>> {
    text.split(':')
        .map(|g| g.split_whitespace().map(str::to_owned).collect::<Vec<_>>())
        .filter(|g| !g.is_empty())
        .collect()
}

// ---------------------------------------------------------------- i3

pub fn i3_include_path() -> PathBuf {
    config_dir().join("i3-local/zz-nosbar-settings.conf")
}

/// Generated i3 include: the bar's gap (i3 units), no gap on the workspaces
/// of the monitor without the bar (`off_bar`, see `services::screens`), and
/// with "all on the primary" the workspaces' output. Otherwise 1-5/6-10 are
/// placed by the bar over IPC (output names change with the MUX).
pub fn i3_include(pos: &str, gap: u32, primary_only: bool, off_bar: &[i64]) -> String {
    let side = match pos {
        "top" | "right" | "bottom" => pos,
        _ => "left",
    };
    let mut out = tr(
        "# Generado por nosbar (Ajustes). No lo edites: la barra lo reescribe.\n\
         # Así los ajustes que tocan i3 sobreviven a un reload.\n",
        "# Written by nosbar (Settings). Don't edit it: the bar writes it again.\n\
         # It keeps the settings that are i3's through a reload.\n",
    )
    .to_owned();
    let px = |s: &str| if s == side { gap } else { 0 };
    out.push_str(&format!("gaps left {}\ngaps top {}\n", px("left"), px("top")));
    // Only written for these sides, so the include stays as before otherwise.
    if matches!(side, "right" | "bottom") {
        out.push_str(&format!("gaps right {}\ngaps bottom {}\n", px("right"), px("bottom")));
    }
    for n in off_bar {
        out.push_str(&format!("workspace {n} gaps {side} 0\n"));
    }
    if primary_only {
        for n in 1..=10 {
            out.push_str(&format!("workspace {n} output primary\n"));
        }
    }
    out
}

/// Whether the include can be written (i3-local exists: install.sh creates it).
pub fn i3_include_usable() -> bool {
    !crate::session::is_wayland() && live() && i3_include_path().parent().is_some_and(Path::is_dir)
}

/// Write the include if it is usable; true if it changed.
pub fn write_i3_include(pos: &str, gap: u32, primary_only: bool, off_bar: &[i64]) -> Result<bool, String> {
    if !i3_include_usable() {
        return Ok(false);
    }
    // i3 reads every file there: the one with the old name would undo ours.
    let _ = std::fs::remove_file(i3_include_path().with_file_name("zz-aylur-settings.conf"));
    write_if_changed(&i3_include_path(), &i3_include(pos, gap, primary_only, off_bar))
}

// ---------------------------------------------------------------- picom

/// Ajustes → Animaciones → Movimiento reducido: every window and popup only
/// fades (the same curves as picom.conf), so the state change still reads but
/// nothing moves. The old workspace fades out in 220 ms on the accelerating
/// curve, so it barely drops while the new one fades in and the wallpaper
/// doesn't show between them. GTK apps wait 80 ms and close at once, like in picom.conf
/// (they map before drawing and empty their surface before unmap). Not on the bar, tooltips, the screenshot overlay or the
/// lockscreen, which keep their own rules.
const REDUCED_MOTION: &str = "  # nosbar: less motion, only fades
  { match = \"window_type != 'dock' && window_type != 'tooltip' && \
class_g != 'nosbar-screenshot' && class_g != 'nosbar-lock'\";
    animations = (
      { triggers = [ \"open\", \"show\" ];
        opacity = { curve = \"cubic-bezier(0.33, 1, 0.68, 1)\"; duration = 0.16; start = 0; end = \"window-raw-opacity\"; };
        shadow-opacity = \"opacity\"; blur-opacity = \"opacity\"; },
      { triggers = [ \"close\" ];
        opacity = { curve = \"cubic-bezier(0.3, 0, 0.8, 0.15)\"; duration = 0.12; start = \"window-raw-opacity-before\"; end = 0; };
        shadow-opacity = \"opacity\"; blur-opacity = \"opacity\"; },
      { triggers = [ \"hide\" ];
        opacity = { curve = \"cubic-bezier(0.3, 0, 0.8, 0.15)\"; duration = 0.22; start = \"window-raw-opacity-before\"; end = 0; };
        shadow-opacity = \"opacity\"; blur-opacity = \"opacity\"; }
    ); },
  # GTK apps (as in picom.conf): they wait 80 ms and go at once.
  { match = \"window_type = 'normal' && !override_redirect && _GTK_APPLICATION_ID@\";
    animations = (
      { triggers = [ \"open\" ];
        opacity = { curve = \"cubic-bezier(0.33, 1, 0.68, 1)\"; delay = 0.08; duration = 0.16; start = 0; end = \"window-raw-opacity\"; };
        shadow-opacity = \"opacity\"; blur-opacity = \"opacity\"; },
      { triggers = [ \"close\" ]; opacity = 0; }
    ); },
  # The popups of the bar are drawn already when they are mapped.
  { match = \"class_g = 'nosbar' && window_type != 'dock' && window_type != 'tooltip'\";
    animations = (
      { triggers = [ \"open\", \"show\" ];
        opacity = { curve = \"cubic-bezier(0.33, 1, 0.68, 1)\"; duration = 0.16; start = 0; end = \"window-raw-opacity\"; }; }
    ); },
  # The quick settings animate themselves (ui::transition, only fades here).
  { match = \"class_g = 'nosbar' && name = 'quicksettings'\"; animations = (); },
  # These animate themselves too.
  { match = \"class_g = 'nosbar' && (name = 'calendar' || name = 'media' || \
name = 'powermenu' || name = 'tray_menu' || name = 'rog')\"; animations = (); },
  # Settings and the tray too.
  { match = \"class_g = 'nosbar' && (name = 'settings' || name = 'systray')\"; animations = (); },
  # The OSDs and the notifications too (ui::transition).
  { match = \"class_g = 'nosbar' && (name = 'osd' || name = 'lock_osd' || name = 'notifications_popup')\"; animations = (); },
  # Launcher, clipboard, wallpapers, display, keyboard and capture.
  { match = \"class_g = 'nosbar' && (name = 'app_launcher' || name = 'clipboard' || \
name = 'wallpapers' || name = 'display' || name = 'keyboard' || name = 'snip')\"; animations = (); }";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Effects {
    pub animations: bool,
    /// Movimiento reducido: fades only, nothing slides or scales.
    pub reduced: bool,
    pub blur: bool,
    pub shadows: bool,
    pub corners: bool,
}

impl Effects {
    /// What picom.conf already does: no extra rules needed.
    pub fn is_default(&self) -> bool {
        self.animations && !self.reduced && !self.blur && self.shadows && self.corners
    }

    /// Rules appended at the end of picom's `rules` list (the last one wins).
    pub fn rules(&self) -> Vec<String> {
        // Every window: picom has no literal "true" condition.
        const ALL: &str = "width >= 0";
        let mut out = Vec::new();
        if self.blur {
            out.push(
                "  # nosbar: blur behind the windows (not its popups, which are as big as the screen)\n  \
                 { match = \"class_g != 'nosbar' && class_g != 'nosbar-screenshot' && \
                 class_g != 'nosbar-lock' && \
                 window_type != 'dock' && window_type != 'desktop'\"; blur-background = true; }"
                    .to_owned(),
            );
        }
        if !self.shadows {
            out.push(format!("  # nosbar: no shadows\n  {{ match = \"{ALL}\"; shadow = false; }}"));
        }
        if !self.corners {
            out.push(format!("  # nosbar: no rounded corners\n  {{ match = \"{ALL}\"; corner-radius = 0; }}"));
        }
        if !self.animations {
            out.push(format!("  # nosbar: no animations\n  {{ match = \"{ALL}\"; animations = (); }}"));
        } else if self.reduced {
            out.push(REDUCED_MOTION.to_owned());
        }
        out
    }
}

#[derive(Debug, PartialEq, Eq)]
enum RulesList {
    /// Byte offsets of its `(` and `)`.
    At(usize, usize),
    Absent,
    Broken,
}

/// The top-level `rules` list, skipping strings and comments (libconfig:
/// `#`, `//`, `/* */`).
fn find_rules_list(text: &str) -> RulesList {
    let b = text.as_bytes();
    let mut i = 0;
    let mut depth = 0i32;
    let mut open: Option<usize> = None;
    let mut expect_rules_paren = false;
    let mut saw_rules = false;
    while i < b.len() {
        let c = b[i];
        match c {
            b'"' => {
                i += 1;
                while i < b.len() && b[i] != b'"' {
                    if b[i] == b'\\' {
                        i += 1;
                    }
                    i += 1;
                }
            }
            b'#' => {
                while i < b.len() && b[i] != b'\n' {
                    i += 1;
                }
            }
            b'/' if b.get(i + 1) == Some(&b'/') => {
                while i < b.len() && b[i] != b'\n' {
                    i += 1;
                }
            }
            b'/' if b.get(i + 1) == Some(&b'*') => {
                i += 2;
                while i + 1 < b.len() && !(b[i] == b'*' && b[i + 1] == b'/') {
                    i += 1;
                }
                i += 1;
            }
            b'(' | b'{' | b'[' => {
                if c == b'(' && expect_rules_paren && depth == 0 {
                    open = Some(i);
                }
                expect_rules_paren = false;
                depth += 1;
            }
            b')' | b'}' | b']' => {
                depth -= 1;
                if depth < 0 {
                    return RulesList::Broken;
                }
                if depth == 0 && c == b')' {
                    if let Some(o) = open {
                        return RulesList::At(o, i);
                    }
                }
            }
            b'r' if depth == 0
                && text[i..].starts_with("rules")
                && (i == 0 || !(b[i - 1].is_ascii_alphanumeric() || b[i - 1] == b'-' || b[i - 1] == b'_')) =>
            {
                let rest = text[i + 5..].trim_start();
                if rest.starts_with('=') || rest.starts_with(':') {
                    expect_rules_paren = true;
                    saw_rules = true;
                }
                i += 4;
            }
            c if expect_rules_paren && !(c.is_ascii_whitespace() || c == b'=' || c == b':') => {
                expect_rules_paren = false;
            }
            _ => {}
        }
        i += 1;
    }
    if saw_rules {
        RulesList::Broken
    } else {
        RulesList::Absent
    }
}

/// picom.conf with the effect rules added. None when the base has no
/// well-formed `rules` list and rules are needed.
pub fn picom_config(base: &str, e: &Effects) -> Option<String> {
    let rules = e.rules();
    let header = tr(
        "# Generado por nosbar (Ajustes) desde ~/.config/picom/picom.conf.\n\
         # No lo edites: la barra lo reescribe. Edita el original.\n",
        "# Written by nosbar (Settings) from ~/.config/picom/picom.conf.\n\
         # Don't edit it: the bar writes it again. Edit the original.\n",
    );
    if rules.is_empty() {
        return Some(format!("{header}{base}"));
    }
    let body = rules.join(",\n");
    let (open, close) = match find_rules_list(base) {
        RulesList::At(o, c) => (o, c),
        RulesList::Absent => {
            return Some(format!("{header}{base}\nrules = (\n{body}\n);\n"));
        }
        RulesList::Broken => return None,
    };
    let inner = strip_comments(&base[open + 1..close]);
    let sep = if inner.trim().is_empty() { "" } else { "," };
    Some(format!(
        "{header}{}{sep}\n{body}\n{}",
        &base[..close],
        &base[close..]
    ))
}

fn strip_comments(s: &str) -> String {
    s.lines()
        .map(|l| match l.find('#') {
            Some(i) if !l[..i].contains('"') => &l[..i],
            _ => l,
        })
        .collect::<Vec<_>>()
        .join("\n")
}

pub fn picom_base_path() -> PathBuf {
    config_dir().join("picom/picom.conf")
}

pub fn picom_generated_path() -> PathBuf {
    config_dir().join("nosbar/picom.conf")
}

/// picom processes of this user: (pid, command line).
fn picom_processes() -> Vec<(i32, String)> {
    use std::os::unix::fs::MetadataExt;
    let uid = unsafe { libc::getuid() };
    let Ok(rd) = std::fs::read_dir("/proc") else {
        return Vec::new();
    };
    rd.flatten()
        .filter_map(|e| {
            let pid: i32 = e.file_name().to_str()?.parse().ok()?;
            if e.metadata().ok()?.uid() != uid {
                return None;
            }
            let comm = std::fs::read_to_string(e.path().join("comm")).ok()?;
            if comm.trim() != "picom" {
                return None;
            }
            let cmd = std::fs::read(e.path().join("cmdline")).ok()?;
            Some((pid, String::from_utf8_lossy(&cmd).replace('\0', " ")))
        })
        .collect()
}

/// picom's own check of a config file (`--diagnostics` parses it and exits;
/// safe with another compositor running). Err(first error) only when picom
/// rejects it; without picom or a display there is nothing to check against.
fn picom_check(path: &Path) -> Result<(), String> {
    use std::io::Read;
    use std::process::Stdio;
    let Ok(mut child) = crate::services::util::command("picom")
        .arg("--config")
        .arg(path)
        .arg("--diagnostics")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
    else {
        return Ok(());
    };
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    let status = loop {
        match child.try_wait() {
            Ok(Some(st)) => break st,
            Ok(None) if std::time::Instant::now() < deadline => {
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return Ok(());
            }
        }
    };
    if status.success() {
        return Ok(());
    }
    let mut err = String::new();
    if let Some(mut e) = child.stderr.take() {
        let _ = e.read_to_string(&mut err);
    }
    if err.contains("Can't open display") {
        return Ok(());
    }
    Err(err
        .lines()
        .find(|l| l.contains("ERROR"))
        .unwrap_or("picom rejected it")
        .trim()
        .to_owned())
}

/// Write `text` to `target` only if picom accepts it. Ok(true) = written.
fn write_picom_checked(target: &Path, text: &str) -> Result<bool, String> {
    if std::fs::read_to_string(target).is_ok_and(|old| old == text) {
        return Ok(false);
    }
    let check = target.with_extension("conf.check");
    write_atomic(&check, text)?;
    if let Err(e) = picom_check(&check) {
        let _ = std::fs::remove_file(&check);
        return Err(format!("generated picom config rejected, keeping the old one: {e}"));
    }
    std::fs::rename(&check, target).map_err(|e| {
        let _ = std::fs::remove_file(&check);
        format!("{}: {e}", target.display())
    })?;
    Ok(true)
}

/// Write the generated picom config and make the running picom use it:
/// SIGUSR1 (picom re-reads its config) if it already runs with it, or a
/// restart with `--config <generated>` when it runs with another file and
/// the effects differ from it. Without picom (VM) only the file is written.
/// Calls are serialized and the latest wanted effects win, whatever order
/// the threads started in.
pub fn apply_picom(e: Effects) {
    use std::sync::Mutex;
    static WANT: Mutex<Option<Effects>> = Mutex::new(None);
    static RUN: Mutex<()> = Mutex::new(());
    if crate::session::is_wayland() || !live() {
        return;
    }
    *WANT.lock().unwrap_or_else(|p| p.into_inner()) = Some(e);
    let _run = RUN.lock().unwrap_or_else(|p| p.into_inner());
    let Some(e) = WANT.lock().unwrap_or_else(|p| p.into_inner()).take() else {
        return;
    };
    apply_picom_now(e);
}

fn apply_picom_now(e: Effects) {
    let base_path = picom_base_path();
    let Ok(base) = std::fs::read_to_string(&base_path) else {
        return;
    };
    let Some(text) = picom_config(&base, &e) else {
        eprintln!("nosbar: settings: {} has no usable rules list", base_path.display());
        return;
    };
    let target = picom_generated_path();
    let changed = match write_picom_checked(&target, &text) {
        Ok(c) => c,
        Err(err) => {
            eprintln!("nosbar: settings: {err}");
            return;
        }
    };
    let procs = picom_processes();
    if procs.is_empty() {
        return;
    }
    let target_s = target.to_string_lossy().into_owned();
    let ours: Vec<i32> = procs
        .iter()
        .filter(|(_, cmd)| cmd.contains(&target_s))
        .map(|p| p.0)
        .collect();
    if !ours.is_empty() {
        if changed {
            for pid in ours {
                unsafe { libc::kill(pid, libc::SIGUSR1) };
            }
        }
        return;
    }
    if e.is_default() {
        return;
    }
    let script = format!(
        "pkill -x -u \"$(id -u)\" picom; timeout 3 sh -c 'while pgrep -x -u \"$(id -u)\" picom >/dev/null; do sleep 0.1; done'; exec picom --config '{}'",
        target_s.replace('\'', "'\\''")
    );
    if let Err(err) = crate::services::util::spawn("sh", &["-c", &script]) {
        eprintln!("nosbar: settings: picom: {err}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_match_the_current_look() {
        let s = Settings::builtin();
        assert_eq!(s.bar_position(), "left");
        assert_eq!(s.bar_size(), BarSize::Normal);
        for m in ["clock", "media", "tray", "tools", "indicators"] {
            assert!(s.module(m), "{m}");
        }
        assert_eq!(s.clock_format(), "%H:%M");
        assert_eq!(s.accent(), "mono");
        assert_eq!(s.theme(), crate::theme::Theme::Dark);
        assert_eq!(s.workspace_count(), 10);
        assert!(s.autohide() && s.gestures() && !s.primary_only());
        assert!(s.english());
        assert!(s.effects(false).is_default());
        assert!(s.effects(false).rules().is_empty());
        // Every default passes its own validation.
        for d in DEFS {
            assert_eq!(d.coerce(d.default_val()), Some(d.default_val()), "{}", d.key);
            assert!(SECTIONS.contains(&d.section()), "{}", d.key);
        }
        // The defaults write an empty file (version only).
        assert!(!s.to_toml().contains('['));
    }

    #[test]
    fn parse_serialize_round_trip_and_sparse_file() {
        let mut s = Settings::builtin();
        s.set("bar.size", Val::Str("big".into())).unwrap();
        s.set("bar.clock", Val::Bool(false)).unwrap();
        s.set("bar.avatar", Val::Str("/home/u/Pictures/a \"b\".png".into())).unwrap();
        s.set("bar.clock_format", Val::Str("%I:%M %p".into())).unwrap();
        s.set("workspaces.count", Val::Int(6)).unwrap();
        s.set("workspaces.gesture_sensitivity", Val::Float(1.5)).unwrap();
        // Setting a default value keeps it out of the file.
        s.set("bar.media", Val::Bool(true)).unwrap();
        let text = s.to_toml();
        assert!(text.contains("[bar]\nsize = \"big\"\n"), "{text}");
        assert!(text.contains("gesture_sensitivity = 1.5\n"));
        assert!(!text.contains("media"));
        assert!(!text.contains("[general]") && !text.contains("[animations]"));
        let mut warn = Vec::new();
        let mut back = Settings::builtin();
        back.apply_user(&text, &mut warn);
        assert!(warn.is_empty(), "{warn:?}");
        assert_eq!(back, s);
        assert_eq!(back.avatar(), "/home/u/Pictures/a \"b\".png");
        assert_eq!(back.workspace_count(), 6);
    }

    #[test]
    fn invalid_input_is_tolerated_line_by_line() {
        let text = "version = 1\n\
                    garbage line\n\
                    [bar]\n\
                    size = \"huge\"\n\
                    clock = false # sin reloj\n\
                    accent = 'teal'\n\
                    nope = 1\n\
                    clock_format = \"%Q\"\n\
                    [workspaces]\n\
                    count = 42\n\
                    gesture_sensitivity = 9\n\
                    [broken\n\
                    primary_only = \"yes\"\n";
        let mut warn = Vec::new();
        let mut s = Settings::builtin();
        s.apply_user(text, &mut warn);
        assert_eq!(s.bar_size(), BarSize::Normal);
        assert!(!s.module("clock"));
        assert_eq!(s.accent(), "teal");
        assert_eq!(s.clock_format(), DEFAULT_CLOCK);
        // Out of range numbers are clamped, not dropped.
        assert_eq!(s.workspace_count(), 10);
        assert_eq!(s.gesture_sensitivity(), 2.0);
        assert!(!s.primary_only());
        assert_eq!(warn.len(), 6, "{warn:?}");
        // Not even TOML: defaults.
        let mut s = Settings::builtin();
        s.apply_user("\u{0}\u{1}[[[", &mut warn);
        assert_eq!(s, Settings::builtin());
    }

    #[test]
    fn profile_defaults_layer_and_reset() {
        let mut warn = Vec::new();
        let mut s = Settings::with_profile(Some("[animations]\nenabled = false\n"), &mut warn);
        assert!(warn.is_empty());
        assert!(!s.effects(false).animations);
        // The profile value is a default: not written, and reset returns to it.
        assert!(!s.to_toml().contains("enabled"));
        s.set("animations.enabled", Val::Bool(true)).unwrap();
        s.set("animations.blur", Val::Bool(true)).unwrap();
        s.set("bar.size", Val::Str("compact".into())).unwrap();
        assert!(s.to_toml().contains("enabled = true"));
        assert_eq!(s.changed(&Settings::with_profile(Some("[animations]\nenabled = false\n"), &mut warn)),
            vec!["bar.size", "animations.enabled", "animations.blur"]);
        s.reset("animations").unwrap();
        assert!(!s.effects(false).animations);
        assert!(!s.effects(false).blur);
        assert_eq!(s.bar_size(), BarSize::Compact);
        s.reset("all").unwrap();
        assert_eq!(s.bar_size(), BarSize::Normal);
        assert!(s.reset("nope").is_err());
    }

    #[test]
    fn migration_from_legacy_caches_and_old_keys() {
        let dir = std::env::temp_dir().join(format!("nosbar-settings-mig-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("bar-position"), "top\n").unwrap();
        std::fs::write(dir.join("theme"), "light\n").unwrap();
        let mut s = Settings::builtin();
        migrate_legacy(&mut s, &dir);
        assert_eq!(s.bar_position(), "top");
        assert!(s.is_user_set("bar.position"));
        assert_eq!(s.theme(), crate::theme::Theme::Light);
        std::fs::write(dir.join("bar-position"), "diagonal").unwrap();
        std::fs::remove_file(dir.join("theme")).unwrap();
        let mut s = Settings::builtin();
        migrate_legacy(&mut s, &dir);
        assert_eq!(s, Settings::builtin());
        std::fs::remove_dir_all(&dir).unwrap();
        // Renamed keys and a newer version still load.
        let mut warn = Vec::new();
        let mut s = Settings::builtin();
        s.apply_user("version = 7\n[animations]\npicom_blur = true\n", &mut warn);
        assert!(s.effects(false).blur);
        assert_eq!(warn.len(), 1);
    }

    #[test]
    fn unknown_keys_survive_a_save() {
        // Written by a newer build: this one keeps them (`[later]` is no section yet).
        let text = "version = 1\n[bar]\nsize = \"big\"\nfuture = \"x # y\" # c\n\
                    [later]\nlayouts = \"us,latam\"\nrepeat = 30\n";
        let mut warn = Vec::new();
        let mut s = Settings::builtin();
        s.apply_user(text, &mut warn);
        assert_eq!(warn.len(), 3, "{warn:?}");
        let out = s.to_toml();
        assert!(out.contains("[bar]\nsize = \"big\"\nfuture = \"x # y\" # c\n"), "{out}");
        assert!(out.contains("[later]\nlayouts = \"us,latam\"\nrepeat = 30\n"), "{out}");
        let mut back = Settings::builtin();
        back.apply_user(&out, &mut Vec::new());
        assert_eq!(back, s);
        s.reset("bar").unwrap();
        assert!(!s.to_toml().contains("future") && s.to_toml().contains("[later]"));
        s.reset("all").unwrap();
        assert!(!s.to_toml().contains('['));
    }

    #[test]
    fn clock_never_panics_on_any_short_format() {
        use chrono::TimeZone;
        let t = chrono::Local.with_ymd_and_hms(2026, 12, 7, 14, 5, 9).unwrap();
        let chars: Vec<char> = "%-_0#:.3+zZaAHMSIpPsfjnteEOé9 ".chars().collect();
        for a in &chars {
            for b in &chars {
                for c in &chars {
                    for d in ["%", "%%", ""] {
                        let fmt = format!("{d}{a}{b}{c}");
                        let shown = format_clock(&fmt, &t);
                        assert_eq!(shown.is_some(), clock_format_valid(&fmt), "{fmt:?}");
                    }
                }
            }
        }
    }

    /// With the notch the one bar starts on top and with its style. What is
    /// chosen there and what the other sessions have don't touch each other.
    #[test]
    fn the_notch_keeps_its_own_bar() {
        use crate::theme::ColorStyle;
        let file = "[bar]\nposition = \"top\"\nstyle = \"pildora\"\ngap = 20\n";
        let bar = |s: &Settings| (s.bar_position(), s.style(), s.bar_gap());
        let switch = |s: &mut Settings, v: &str| s.set_cli("notch.enabled", v).unwrap();
        let theirs = ("top", ColorStyle::Pildora, 20.0);
        let mut s = Settings::builtin();
        s.apply_user(file, &mut Vec::new());
        switch(&mut s, "off");
        assert_eq!(bar(&s), theirs);
        let before = s.clone();
        switch(&mut s, "on");
        assert_eq!(bar(&s), ("top", ColorStyle::Nosbar, 4.0));
        assert!(s.top_bar() && s.module("tray") && s.module("power") && s.module("battery"));
        assert!(!s.is_user_set("bar.position"));
        assert!(before.changed(&s).contains(&"bar.style"));
        // Chosen, and back after a restart.
        for (k, v) in [("bar.position", "right"), ("bar.style", "aylur"), ("bar.gap", "12")] {
            s.set_cli(k, v).unwrap();
        }
        assert!(s.is_user_set("bar.position"));
        let mut back = Settings::builtin();
        back.apply_user(&s.to_toml(), &mut Vec::new());
        assert_eq!(bar(&back), ("right", ColorStyle::Aylur, 12.0));
        switch(&mut back, "off");
        assert_eq!(bar(&back), theirs);
        // Its defaults, chosen or given back, leave the others' lines too.
        s.set_cli("bar.position", "top").unwrap();
        s.unset("bar.style");
        s.unset("bar.gap");
        assert_eq!(bar(&s), ("top", ColorStyle::Nosbar, 4.0));
        let text = s.to_toml();
        assert!(text.contains("position = \"top\"\nstyle = \"pildora\"\n") && text.contains("gap = 20\n"), "{text}");
        assert!(!text.contains("bar_"), "{text}");
    }

    #[test]
    fn the_side_it_had_is_kept() {
        let mut s = Settings::builtin();
        assert_eq!(s.s("bar.side"), "left");
        for (to, side) in [("right", "right"), ("top", "right"), ("bottom", "right"), ("left", "left"), ("top", "left")] {
            s.set_cli("bar.position", to).unwrap();
            assert_eq!((s.bar_position(), s.s("bar.side").as_str()), (to, side));
        }
        // Not without the change, and also with the bar of the notch.
        s.set_cli("notch.enabled", "on").unwrap();
        assert!(s.set_cli("bar.position", "diagonal").is_err());
        s.set_cli("bar.position", "right").unwrap();
        assert_eq!(s.s("bar.side"), "right");
    }

    #[test]
    fn cli_values() {
        let mut s = Settings::builtin();
        s.set_cli("bar.tray", "off").unwrap();
        s.set_cli("workspaces.count", "4").unwrap();
        s.set_cli("bar.position", "top").unwrap();
        assert!(!s.module("tray"));
        assert_eq!(s.workspace_count(), 4);
        assert!(s.set_cli("bar.position", "diagonal").is_err());
        assert!(s.set_cli("bar.nope", "1").is_err());
        assert!(s.set_cli("bar.clock_format", "%").is_err());
        let json = s.to_json();
        assert_eq!(json["bar.tray"], false);
        assert_eq!(json["workspaces.count"], 4);
    }

    #[test]
    fn atomic_write_and_changed_only() {
        let dir = std::env::temp_dir().join(format!("nosbar-settings-w-{}", std::process::id()));
        let p = dir.join("sub/settings.toml");
        assert_eq!(write_if_changed(&p, "a = 1\n"), Ok(true));
        assert_eq!(write_if_changed(&p, "a = 1\n"), Ok(false));
        assert_eq!(write_if_changed(&p, "a = 2\n"), Ok(true));
        assert_eq!(std::fs::read_to_string(&p).unwrap(), "a = 2\n");
        let leftovers = std::fs::read_dir(dir.join("sub")).unwrap().count();
        assert_eq!(leftovers, 1);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn other_times_go_with_the_clock_on_the_bar() {
        let mut s = Settings::builtin();
        for (fmt, h12) in [("%H:%M", false), ("%I:%M %p", true), ("%a %-I:%M", true), ("%l:%M", true), ("%r", true), ("%T", false), ("%A", false)] {
            s.set("bar.clock_format", Val::Str(fmt.into())).unwrap();
            assert_eq!(s.clock_shows_12h(false), h12, "{fmt}");
        }
        s.set_cli("bar.clock_hours", "12").unwrap();
        assert!(s.clock_shows_12h(false));
        s.set("bar.clock_format", Val::Str("%H:%M:%S".into())).unwrap();
        assert!(!s.clock_shows_12h(false));
        assert_eq!([0, 1, 11, 12, 13, 23].map(hour12), [12, 1, 11, 12, 1, 11]);
        assert_eq!((day_time(7, 5), day_time(20, 30)), ("07:05".into(), "20:30".into()));
    }

    #[test]
    fn clock_formats_and_lines() {
        crate::i18n::install(false);
        use chrono::TimeZone;
        let t = chrono::Utc.with_ymd_and_hms(2026, 12, 7, 14, 5, 9).unwrap();
        assert_eq!(format_clock("%H:%M", &t).as_deref(), Some("14:05"));
        assert_eq!(format_clock("%I:%M %p", &t).as_deref(), Some("02:05 PM"));
        assert_eq!(format_clock_in("%a %d", &t, true).as_deref(), Some("Mon 07"));
        assert_eq!(format_clock("%a %d", &t).as_deref(), Some("lun 07"));
        let es = |f| format_clock_in(f, &t, false).unwrap();
        assert_eq!(es("%A %e de %B, %b %h %%a"), "lunes  7 de diciembre, dic dic %a");
        assert_eq!(es("%c"), "lun dic  7 14:05:09 2026");
        for bad in ["", "   ", "%Q", "%", "%H:%", "%#z"] {
            assert_eq!(format_clock(bad, &t), None, "{bad:?}");
            assert!(!clock_format_valid(bad));
        }
        assert!(!clock_format_valid(&"%H".repeat(40)));
        assert_eq!(clock_lines("14:05"), vec![vec!["14"], vec!["05"]]);
        assert_eq!(clock_lines("02:05 PM"), vec![vec!["02".to_string()], vec!["05".into(), "PM".into()]]);
        assert_eq!(clock_lines("Mon 07"), vec![vec!["Mon".to_string(), "07".into()]]);
        assert!(clock_lines(" : ").is_empty());
    }

    #[test]
    fn new_keys_default_to_the_current_look() {
        let s = Settings::builtin();
        for m in MODULES {
            assert!(s.shows(m), "{m}");
        }
        assert_eq!(s.order(), MODULES);
        assert_eq!(s.clock_effective(false), "%H:%M");
        // Pildora's built-in clock is the 12a's 12 hours.
        assert_eq!(s.clock_effective(true), "%I:%M %p");
        assert!(s.clock_date(true) && !s.clock_date(false));
        assert_eq!(s.theme_auto(), "off");
        assert_eq!(s.auto_theme_at(720, Some((420, 1140))), None);
        assert_eq!(s.bar_gap(), 12.0);
        assert_eq!(s.bar_opacity(), 1.0);
        assert_eq!(s.anim_duration(), 1.0);
        assert_eq!((s.note_position(), s.osd_position()), ("auto", "auto"));
        assert_eq!(s.accent_rgb(), 0xff8fab);
        assert!(!s.to_toml().contains('['));
    }

    #[test]
    fn new_keys_parse_and_clamp() {
        let mut s = Settings::builtin();
        // Hex colors: with or without '#', any case; stored as #rrggbb.
        s.set_cli("bar.accent_color", "#A0B1C2").unwrap();
        assert_eq!(s.get("bar.accent_color"), Val::Str("#a0b1c2".into()));
        s.set_cli("bar.accent_color", "0a0b0c").unwrap();
        assert_eq!(s.accent_rgb(), 0x0a0b0c);
        for bad in ["#12345", "#1234567", "#ggg000", "", "red"] {
            assert!(s.set_cli("bar.accent_color", bad).is_err(), "{bad}");
        }
        s.set_cli("bar.accent", "custom").unwrap();
        assert_eq!(s.accent(), "custom");
        // Out of range numbers are clamped.
        s.set_cli("bar.gap", "99").unwrap();
        assert_eq!(s.bar_gap(), 32.0);
        s.set_cli("bar.gap", "-4").unwrap();
        assert_eq!(s.bar_gap(), 0.0);
        s.set_cli("bar.opacity", "0.1").unwrap();
        assert_eq!(s.bar_opacity(), 0.4);
        s.set_cli("bar.theme_light", "5000").unwrap();
        assert_eq!(s.get("bar.theme_light"), Val::Int(1439));
        // Choices outside the list are refused.
        for (k, v) in [("bar.clock_hours", "13"), ("bar.clock_date", "yes"), ("bar.theme_auto", "moon"),
                       ("animations.speed", "warp"), ("notifications.position", "center"), ("notifications.osd_position", "top")] {
            assert!(s.set_cli(k, v).is_err(), "{k}={v}");
        }
        s.set_cli("animations.speed", "fast").unwrap();
        assert_eq!(s.anim_duration(), 0.6);
        s.set_cli("notifications.position", "bottom-left").unwrap();
        s.set_cli("notifications.osd_position", "left").unwrap();
        assert_eq!((s.note_position(), s.osd_position()), ("bottom-left", "left"));
        // Written and read back the same.
        let text = s.to_toml();
        let mut back = Settings::builtin();
        let mut warn = Vec::new();
        back.apply_user(&text, &mut warn);
        assert!(warn.is_empty(), "{warn:?}");
        assert_eq!(back, s);
    }

    #[test]
    fn module_order_is_checked_completed_and_sparse() {
        let mut s = Settings::builtin();
        s.set_cli("bar.order", "clock, avatar").unwrap();
        assert_eq!(s.order(), ["clock", "avatar", "workspaces", "tools", "tray", "media", "indicators", "battery"]);
        assert_eq!(s.get("bar.order"), Val::Str("clock,avatar,workspaces,tools,tray,media,indicators,battery".into()));
        // Unknown or repeated names: refused, the old order stays.
        assert!(s.set_cli("bar.order", "clock,nope").is_err());
        assert!(s.set_cli("bar.order", "clock,clock").is_err());
        assert_eq!(s.order()[0], "clock");
        // The default order is stored as "" (nothing in the file).
        s.set_cli("bar.order", &MODULES.join(",")).unwrap();
        assert_eq!(s.get("bar.order"), Val::Str(String::new()));
        assert!(!s.to_toml().contains("order"));
        // Moving: one place, never past the ends.
        let order = s.order();
        assert_eq!(order_of(&move_module(&order, "workspaces", -1))[..2], ["workspaces", "avatar"]);
        assert_eq!(move_module(&order, "avatar", -1), "");
        assert_eq!(order_of(&move_module(&order, "clock", -1))[6..], ["clock", "battery"]);
        assert_eq!(move_module(&order, "clock", 1), "");
        // A hand-edited file with garbage keeps the default order.
        let mut warn = Vec::new();
        let mut s = Settings::builtin();
        s.apply_user("[bar]\norder = \"tray,tray\"\n", &mut warn);
        assert_eq!(warn.len(), 1);
        assert_eq!(s.order(), MODULES);
    }

    /// A version with one piece more saved the order, and this one reads it.
    #[test]
    fn an_order_with_a_piece_from_another_version_keeps_the_rest() {
        let (mut s, mut warn) = (Settings::builtin(), Vec::new());
        let theirs = "power,radar,clock,launcher,workspaces,overview,presets,tools,notch,updates,tray,controls,battery";
        s.apply_user(&format!("[notch]\norder = \"{theirs}\"\n"), &mut warn);
        assert_eq!(s.notch_order().join(","), theirs.replace("radar,", ""));
        assert_eq!(warn.len(), 1, "{warn:?}");
        // By hand it is a mistake, and it says so.
        assert!(s.set_cli("notch.order", theirs).is_err());
        // Nothing known in it: as it comes.
        let mut s = Settings::builtin();
        s.apply_user("[notch]\norder = \"radar\"\n", &mut warn);
        assert_eq!(s.notch_order(), NOTCH_PIECES);
    }

    #[test]
    fn notch_pieces_move_and_hide() {
        let mut s = Settings::builtin();
        assert_eq!(s.notch_order(), NOTCH_PIECES);
        let moved = move_notch_piece(&s.notch_order(), "overview", 1);
        s.set_cli("notch.order", &moved).unwrap();
        assert_eq!(s.notch_order()[2..4], ["notch", "overview"]);
        s.set_cli("notch.hidden", &s.notch_hidden_with("tray", true)).unwrap();
        s.set_cli("notch.hidden", &s.notch_hidden_with("power", true)).unwrap();
        assert!(!s.notch_shows("tray") && !s.notch_shows("power") && s.notch_shows("clock"));
        s.set_cli("notch.hidden", &s.notch_hidden_with("tray", false)).unwrap();
        assert_eq!(s.s("notch.hidden"), "power");
        // An order from before a piece was there: it goes by the next one.
        s.set_cli("notch.order", "launcher,workspaces,overview,presets,tools,notch,tray,controls,battery,clock,power").unwrap();
        assert_eq!(s.notch_order()[5..8], ["notch", "updates", "tray"]);
        s.set_cli("notch.order", "power,launcher").unwrap();
        assert_eq!(s.notch_order()[..3], ["power", "launcher", "workspaces"]);
        // The notch itself can't go.
        s.set_cli("notch.hidden", &s.notch_hidden_with("notch", true)).unwrap();
        assert!(s.notch_shows("notch"));
        assert_eq!(s.s("notch.hidden"), "power");
    }

    #[test]
    fn built_in_clock_follows_hours_and_seconds() {
        let mut s = Settings::builtin();
        s.set_cli("bar.clock_hours", "24").unwrap();
        assert_eq!(s.clock_effective(true), "%H:%M");
        s.set_cli("bar.clock_seconds", "on").unwrap();
        assert_eq!(s.clock_effective(false), "%H:%M:%S");
        s.set_cli("bar.clock_hours", "12").unwrap();
        assert_eq!(s.clock_effective(false), "%I:%M:%S %p");
        assert!(clock_has_seconds(&s.clock_effective(false)));
        // A custom format wins over both.
        s.set_cli("bar.clock_format", "%a %H:%M").unwrap();
        assert_eq!(s.clock_effective(true), "%a %H:%M");
        assert!(!clock_has_seconds("%a %H:%M"));
        assert!(clock_has_seconds("%T") && clock_has_seconds("%H:%M:%S"));
        for (h12, sec) in [(false, false), (false, true), (true, false), (true, true)] {
            assert!(clock_format_valid(builtin_clock(h12, sec)));
        }
        s.set_cli("bar.clock_date", "off").unwrap();
        assert!(!s.clock_date(true));
    }

    #[test]
    fn automatic_theme_by_hours_and_by_the_sun() {
        use crate::theme::Theme::{Dark, Light};
        let mut s = Settings::builtin();
        s.set_cli("bar.theme_auto", "schedule").unwrap();
        // 07:00 to 19:00 light.
        assert_eq!(s.auto_theme_at(419, None), Some(Dark));
        assert_eq!(s.auto_theme_at(420, None), Some(Light));
        assert_eq!(s.auto_theme_at(1139, None), Some(Light));
        assert_eq!(s.auto_theme_at(1140, None), Some(Dark));
        // Light across midnight (night shift).
        s.set_cli("bar.theme_light", "1320").unwrap();
        s.set_cli("bar.theme_dark", "360").unwrap();
        assert_eq!(s.auto_theme_at(0, None), Some(Light));
        assert_eq!(s.auto_theme_at(720, None), Some(Dark));
        s.set_cli("bar.theme_auto", "sun").unwrap();
        assert_eq!(s.auto_theme_at(720, None), None);
        assert_eq!(s.auto_theme_at(720, Some((400, 1100))), Some(Light));
        assert_eq!(s.auto_theme_at(1200, Some((400, 1100))), Some(Dark));
        // Mexico City (UTC-6) on Dec 17: sunrise ~07:05, sunset ~18:05.
        let (rise, set) = sun_times(19.43, -99.13, 351, -360).unwrap();
        assert!((410..440).contains(&rise), "{rise}");
        assert!((1070..1100).contains(&set), "{set}");
        // Polar night: no sun times.
        assert_eq!(sun_times(80.0, 15.0, 355, 60), None);
    }

    /// GNOME's night light shows in Ajustes, but the file keeps the bar's own
    /// for i3 and Hyprland, also after changing it from Ajustes.
    #[test]
    fn mirrored_values_stay_out_of_the_file() {
        let mut s = Settings::builtin();
        s.apply_user("[display]\nnight_light = \"on\"\nnight_start = 1320\n", &mut Vec::new());
        let before = s.to_toml();
        s.mirror("display.night_light", Val::Str("off".into()));
        s.mirror("display.night_start", Val::Int(1200));
        s.mirror("display.night_temp", Val::Float(2700.0));
        assert_eq!((s.s("display.night_light").as_str(), s.get("display.night_temp")), ("off", Val::Float(2700.0)));
        assert_eq!(s.to_toml(), before);
        s.set_cli("display.night_light", "schedule").unwrap();
        s.set_cli("bar.gap", "20").unwrap();
        s.mirror("display.night_light", Val::Str("schedule".into()));
        let file = s.to_toml();
        assert!(file.contains("night_light = \"on\"") && file.contains("night_start = 1320") && file.contains("gap = 20"), "{file}");
        assert!(!file.contains("night_temp"), "{file}");
    }

    /// The file changed by hand with the bar open.
    #[test]
    fn a_file_edited_by_hand_is_read_again() {
        let mut s = Settings::with_profile(Some("[bar]\ngap = 12\n"), &mut Vec::new());
        s.apply_user("[bar]\nopacity = 0.8\n[display]\nnight_light = \"on\"\n", &mut Vec::new());
        s.mirror("display.night_light", Val::Str("off".into()));
        let mut warn = Vec::new();
        let r = s.reread("[bar]\nclock_seconds = true\n[display]\nnight_light = \"schedule\"\n[bar\n", &mut warn);
        assert_eq!((r.get("bar.gap"), r.get("bar.opacity"), r.get("bar.clock_seconds")), (Val::Int(12), Val::Float(1.0), Val::Bool(true)));
        assert_eq!(r.s("display.night_light"), "off", "the desktop's");
        assert!(r.to_toml().contains("night_light = \"schedule\""), "{}", r.to_toml());
        assert_eq!(warn.len(), 1, "{warn:?}");
    }

    #[test]
    fn tiled_windows_have_no_titles_until_asked_for() {
        let mut s = Settings::builtin();
        assert!(s.window_titles());
        s.set_cli("windows.tiling", "on").unwrap();
        assert!(!s.window_titles());
        s.set_cli("windows.tiling_titles", "on").unwrap();
        assert!(s.window_titles());
        // Neither setting touches the other one.
        s.set_cli("windows.titles", "off").unwrap();
        assert!(s.window_titles());
        s.set_cli("windows.tiling", "off").unwrap();
        assert!(!s.window_titles());
        s.reset("windows").unwrap();
        assert!(s.window_titles() && !s.b("windows.tiling_titles"));
    }

    /// Restablecer of each section takes the new keys back too.
    #[test]
    fn the_notch_comes_up_by_itself_on_a_full_desktop() {
        use crate::session::{pretend, Wm};
        let mut s = Settings::builtin();
        for (wm, on) in [(Wm::I3, false), (Wm::Hyprland, true), (Wm::Sway, false), (Wm::Gnome, true), (Wm::Other, false)] {
            let _session = pretend(wm);
            assert_eq!(s.notch(), on, "{wm:?}");
        }
        let _session = pretend(Wm::Hyprland);
        s.set_cli("notch.enabled", "off").unwrap();
        assert!(!s.notch());
    }

    #[test]
    fn section_reset_covers_the_new_keys() {
        let mut s = Settings::builtin();
        for (k, v) in [
            ("bar.order", "clock,avatar"),
            ("bar.clock_seconds", "on"),
            ("bar.accent_color", "#123456"),
            ("bar.theme_auto", "sun"),
            ("bar.gap", "20"),
            ("bar.opacity", "0.8"),
            ("animations.speed", "fast"),
            ("notifications.position", "top-left"),
            ("notifications.osd_position", "bottom"),
        ] {
            s.set_cli(k, v).unwrap();
        }
        s.reset("bar").unwrap();
        assert_eq!(s.get("bar.order"), Val::Str(String::new()));
        assert_eq!(s.get("bar.opacity"), Val::Float(1.0));
        assert_eq!(s.get("animations.speed"), Val::Str("fast".into()));
        s.reset("animations").unwrap();
        s.reset("notifications").unwrap();
        assert!(s.to_toml().lines().all(|l| l.is_empty() || l.starts_with('#') || l.starts_with("version")), "{}", s.to_toml());
    }

    /// `recorder.camera` is a switch and `recorder.camera.halo` another one:
    /// both survive a save, and what was not touched stays out of the file.
    #[test]
    fn the_recorders_new_keys_are_written_and_read_back() {
        let mut s = Settings::builtin();
        assert!(s.b("recorder.zoom.auto") && s.b("recorder.mic.auto_level") && s.b("recorder.mic.denoise") && s.b("recorder.camera.halo"));
        assert!(!s.b("recorder.bar.zoom_mark"));
        assert_eq!((s.get("recorder.zoom.scale"), s.get("recorder.mic.gain"), s.s("recorder.zoom.motion")), (Val::Float(1.8), Val::Float(1.0), "normal".into()));
        assert_eq!(s.s("recorder.export.preset"), "original");
        assert_eq!(s.get("recorder.zoom.blur"), Val::Float(0.4));
        for (k, v) in [("recorder.camera", "on"), ("recorder.camera.halo", "off"), ("recorder.mic.gain", "9"), ("recorder.zoom.scale", "1"), ("recorder.export.preset", "reels")] {
            s.set_cli(k, v).unwrap();
        }
        assert_eq!((s.get("recorder.zoom.scale"), s.get("recorder.mic.gain")), (Val::Float(1.2), Val::Float(2.0)));
        let (mut back, mut warn) = (Settings::builtin(), Vec::new());
        back.apply_user(&s.to_toml(), &mut warn);
        assert!(warn.is_empty(), "{warn:?}");
        assert_eq!(back, s);
        assert!(back.b("recorder.camera") && !back.b("recorder.camera.halo") && !back.is_user_set("recorder.mic.denoise"));
    }

    /// A settings.toml written by an older build
    /// loads with the same values, and the new keys stay at their defaults.
    #[test]
    fn a_file_from_the_installed_version_loads_the_same() {
        let old = "# Ajustes de nosbar.\nversion = 1\n\n[bar]\nposition = \"top\"\naccent = \"teal\"\n\
                   clock_format = \"%I:%M %p\"\nindicators = false\nstyle = \"pildora\"\n\n[workspaces]\ncount = 6\n\
                   style = \"circles\"\n\n[animations]\nreduced = true\n\n[notifications]\ntimeout = 8\n\n\
                   [display]\nnight_light = \"schedule\"\nnight_temp = 3500.0\n";
        let mut warn = Vec::new();
        let mut s = Settings::builtin();
        s.apply_user(old, &mut warn);
        assert!(warn.is_empty(), "{warn:?}");
        assert_eq!(s.bar_position(), "top");
        assert_eq!(s.accent(), "teal");
        assert_eq!(s.clock_format(), "%I:%M %p");
        assert!(!s.module("indicators") && !s.ws_icons() && s.effects(false).reduced);
        assert_eq!(s.workspace_count(), 6);
        assert_eq!(s.get("notifications.timeout"), Val::Int(8));
        assert_eq!(s.style(), crate::theme::ColorStyle::Pildora);
        // The new keys: defaults, and nothing new is written back.
        for k in ["bar.order", "bar.gap", "bar.opacity", "bar.theme_auto", "animations.speed", "notifications.position"] {
            assert!(!s.is_user_set(k), "{k}");
        }
        let mut back = Settings::builtin();
        back.apply_user(&s.to_toml(), &mut Vec::new());
        assert_eq!(back, s);
        // Resetting a section drops its new keys too.
        s.set_cli("bar.gap", "4").unwrap();
        s.set_cli("animations.speed", "slow").unwrap();
        s.reset("bar").unwrap();
        assert_eq!(s.bar_gap(), 12.0);
        assert_eq!(s.anim_duration(), 1.5);
    }

    #[test]
    fn i3_include_generation() {
        let left = i3_include("left", 53, true, &[]);
        assert!(left.contains("\ngaps left 53\ngaps top 0\n"));
        assert_eq!(left.matches("output primary\n").count(), 10);
        assert!(!left.contains(" gaps "));
        // 1-5 / 6-10 split: no output lines (the bar places them), and no gap
        // on the workspaces of the monitor without the bar.
        let top = i3_include("top", 35, false, &[6, 7]);
        assert!(top.contains("\ngaps left 0\ngaps top 35\n"));
        assert!(!top.contains(" output "));
        assert!(top.contains("\nworkspace 6 gaps top 0\nworkspace 7 gaps top 0\n"));
        let left = i3_include("left", 53, false, &[1]);
        assert!(left.contains("\nworkspace 1 gaps left 0\n"));
        // Right and bottom (pildora): their own side, the others at 0.
        let right = i3_include("right", 64, false, &[6]);
        assert!(right.contains("\ngaps left 0\ngaps top 0\ngaps right 64\ngaps bottom 0\n"));
        assert!(right.contains("\nworkspace 6 gaps right 0\n"));
        let bottom = i3_include("bottom", 64, false, &[]);
        assert!(bottom.contains("\ngaps right 0\ngaps bottom 64\n"));
        // Only comments and i3 directives.
        for line in left.lines().chain(top.lines()) {
            assert!(line.starts_with('#') || line.starts_with("gaps ") || line.starts_with("workspace "), "{line}");
        }
    }

    /// The laptop picom.conf, alone and with every Ajustes effect, must load
    /// in the installed picom: an expression it can't take (it segfaulted on
    /// `(1 - 0.97)`) makes the bar keep the old file without saying why.
    /// Skipped where picom or a display is missing (picom_check says Ok).
    #[test]
    fn picom_accepts_the_laptop_config_with_every_effect() {
        let base = include_str!("../../profiles/laptop/picom.conf");
        let dir = std::env::temp_dir().join(format!("nosbar-picom-check-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for (i, reduced, animations) in [(0, false, true), (1, true, true), (2, false, false)] {
            let e = Effects { animations, reduced, blur: i == 1, shadows: i != 2, corners: i != 1 };
            let path = dir.join(format!("{i}.conf"));
            std::fs::write(&path, picom_config(base, &e).unwrap()).unwrap();
            assert_eq!(picom_check(&path), Ok(()), "{e:?}");
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn reduced_motion_keeps_only_fades() {
        let reduced = Effects { animations: true, reduced: true, blur: false, shadows: true, corners: true };
        assert!(!reduced.is_default());
        let rules = reduced.rules().join("\n");
        assert!(rules.contains("nosbar: less motion"), "{rules}");
        assert!(rules.contains("opacity = {"), "{rules}");
        for moving in ["offset-x", "offset-y", "scale-x", "scale-y", "crop-x", "preset"] {
            assert!(!rules.contains(moving), "{moving} in {rules}");
        }
        // The bar, the screenshot overlay and the lockscreen keep their own rules.
        for kept in ["window_type != 'dock'", "class_g != 'nosbar-screenshot'", "class_g != 'nosbar-lock'"] {
            assert!(rules.contains(kept), "{kept}");
        }
        // Without animations there is nothing to reduce.
        let off = Effects { animations: false, ..reduced };
        assert!(!off.rules().join("\n").contains("movimiento reducido"));
        let mut s = Settings::builtin();
        s.set("animations.reduced", Val::Bool(true)).unwrap();
        assert!(s.effects(false).reduced);
    }

    #[test]
    fn picom_rules_go_at_the_end_of_the_rules_list() {
        let base = include_str!("../../profiles/laptop/picom.conf");
        let all = Effects { animations: true, reduced: false, blur: false, shadows: true, corners: true };
        let same = picom_config(base, &all).unwrap();
        assert!(same.ends_with(base));
        let off = Effects { animations: false, reduced: false, blur: true, shadows: false, corners: false };
        let out = picom_config(base, &off).unwrap();
        // To check it with picom itself (see ARCHITECTURE.md):
        // NOSBAR_PICOM_DUMP=/tmp/x.conf scripts/dev/cargo-prueba test --lib picom_rules
        if let Some(p) = std::env::var_os("NOSBAR_PICOM_DUMP") {
            std::fs::write(p, &out).unwrap();
        }
        let RulesList::At(open, close) = find_rules_list(&out) else { panic!() };
        let list = &out[open..close];
        // The extra rules are the last items of the same list, after a comma.
        let tail = &list[list.rfind("class_g = 'nosbar-screenshot'").unwrap()..];
        for rule in ["blur-background = true", "shadow = false; }", "corner-radius = 0; }", "animations = (); }"] {
            assert!(tail.contains(rule), "{rule}");
        }
        assert!(tail.contains("animations = (); }\n,\n  # nosbar"), "{tail}");
        let count = |t: &str, c: char| t.matches(c).count() as i64;
        assert_eq!(count(&out, '(') - count(base, '('), count(&out, ')') - count(base, ')'));
        assert_eq!(find_rules_list(base), find_rules_list(&same[same.len() - base.len()..]));
        // Small files.
        let e = Effects { animations: false, reduced: false, blur: false, shadows: true, corners: true };
        let empty = picom_config("shadow = true;\nrules = ();\n", &e).unwrap();
        assert!(empty.contains("rules = (\n  # nosbar: no animations\n  { match"), "{empty}");
        assert!(!empty.contains("(,"));
        let none = picom_config("shadow = true; # rules here? no\n", &e).unwrap();
        assert!(none.contains("\nrules = (\n"));
        let one = picom_config("rules = ( { match = \"a\"; shadow = false; } # x\n);\n", &e).unwrap();
        assert!(one.contains("} # x\n,\n  # nosbar"), "{one}");
        assert_eq!(picom_config("rules = ( { match = \"(\" ;\n", &e), None);
    }

    #[test]
    fn a_damaged_file_loses_only_its_damaged_lines() {
        let mut s = Settings::builtin();
        for d in DEFS {
            if let Kind::Bool = d.kind {
                let _ = s.set(d.key, Val::Bool(d.default_val() != Val::Bool(true)));
            }
        }
        s.set("bar.clock_format", Val::Str("%H:%M \"é\"".into())).unwrap();
        let sample = s.to_toml();
        for text in crate::garbage::texts_like(&sample, 400) {
            let mut warn = Vec::new();
            let mut s = Settings::with_profile(Some(&text), &mut warn);
            s.apply_user(&text, &mut warn);
            Settings::builtin().apply_user(&s.to_toml(), &mut warn);
            let _ = (parse_hex(&text), order_of(&text), clock_lines(&text), clock_has_seconds(&text));
            let _ = (clock_format_valid(&text), format_clock_in(&text, &chrono::Local::now(), false), picom_config(&text, &s.effects(false)));
        }
        // One bad byte in the middle.
        let mut bytes = sample.clone().into_bytes();
        let at = sample.find("clock_format").unwrap() + 18;
        bytes[at] = 0xff;
        let mut back = Settings::builtin();
        back.apply_user(&String::from_utf8_lossy(&bytes), &mut Vec::new());
        assert_eq!(DEFS.iter().filter(|d| back.get(d.key) != s.get(d.key)).map(|d| d.key).collect::<Vec<_>>(), ["bar.clock_format"]);
    }

    #[test]
    fn the_language_is_the_same_on_every_thread() {
        let mut s = Settings::builtin();
        s.set("general.language", Val::Str("es".into())).unwrap();
        install(s.clone());
        assert_eq!(tr("hola", "hello"), "hola");
        // A service: no settings of its own there, those of `prefs`.
        assert_eq!(std::thread::spawn(|| tr("hola", "hello")).join().unwrap(), "hello");
        assert!(!crate::services::prefs::Prefs::from_settings(&s).english);
    }
}
