//! Aylur's SCSS (eww/scss/colors.scss, variables.scss, common.scss)
//! translated to runtime colors and style helpers. Views build on these instead
//! of hard-coding values.

use crate::ui::{Color, Edges, Fill, Radius, Shadow, Style};
use crate::views::notch::kit as nk;

mod cli;
mod derive;
mod oklch;
mod palette;
pub mod schemes;
pub mod skin;
pub mod store;
pub(crate) mod veil;
pub use cli::{client, export, import};
pub use derive::{asked, is_light as is_paper, Nudge, What};
pub use oklch::Lch;
pub use palette::{soft_accent_for, Hue, Pair, Palette, Tones};
pub use skin::Skin;
pub use veil::{laid, soft_veils, Veil, BODY};
use palette::MIDNIGHT;

// Palettes: Aylur's eww/scss/colors_{dark,light}.scss.
use std::sync::atomic::{AtomicU16, AtomicU8, Ordering};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(u8)]
pub enum Theme {
    #[default]
    Dark,
    Light,
}

impl Theme {
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "dark" => Some(Self::Dark),
            "light" => Some(Self::Light),
            _ => None,
        }
    }
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Dark => "dark",
            Self::Light => "light",
        }
    }
    pub fn toggled(self) -> Self {
        match self {
            Self::Dark => Self::Light,
            Self::Light => Self::Dark,
        }
    }
}

/// What is worn: theme, style and palette (`Palette::code`). Only the UI thread
/// changes it, and only it asks: who helps it to paint is given colors.
struct Worn {
    theme: AtomicU8,
    style: AtomicU8,
    palette: AtomicU16,
}

impl Worn {
    const fn new() -> Self {
        Self { theme: AtomicU8::new(Theme::Dark as u8), style: AtomicU8::new(ColorStyle::Aylur as u8), palette: AtomicU16::new(0) }
    }
}

/// All that the colors come from, at a time.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Wore {
    theme: u8,
    style: u8,
    palette: u16,
    contrast: bool,
    accent: (u8, u32, [u32; 2]),
}

thread_local! {
    /// What this thread sees worn, and nobody else (`Wore::on`).
    static ASIDE: std::cell::Cell<Option<&'static Aside>> = const { std::cell::Cell::new(None) };
}
struct Aside {
    worn: Worn,
    contrast: std::sync::atomic::AtomicBool,
    accent: AtomicU8,
    custom: std::sync::atomic::AtomicU32,
    notch: [std::sync::atomic::AtomicU32; 2],
}

impl Wore {
    pub fn now() -> Self {
        let (theme, style, palette) = worn(|w| (w.theme.load(Ordering::Relaxed), w.style.load(Ordering::Relaxed), w.palette.load(Ordering::Relaxed)));
        let accent = (accent_index(), custom_accent(), accent_of(|a| [0, 1].map(|i| a[i].load(Ordering::Relaxed))));
        Self { theme, style, palette, contrast: contrasted(), accent }
    }
    /// Run `f` as if it was still worn: only this thread sees it so. The ones that make what is
    /// behind the glass, or read what is written, go on with the one there is.
    pub fn on<T>(self, f: impl FnOnce() -> T) -> T {
        thread_local! {
            static OWN: &'static Aside = Box::leak(Box::new(Aside { worn: Worn::new(), contrast: Default::default(), accent: Default::default(), custom: Default::default(), notch: Default::default() }));
        }
        let a = OWN.with(|a| *a);
        a.worn.theme.store(self.theme, Ordering::Relaxed);
        a.worn.style.store(self.style, Ordering::Relaxed);
        a.worn.palette.store(self.palette, Ordering::Relaxed);
        a.contrast.store(self.contrast, Ordering::Relaxed);
        a.accent.store(self.accent.0, Ordering::Relaxed);
        a.custom.store(self.accent.1, Ordering::Relaxed);
        a.notch.iter().zip(self.accent.2).for_each(|(to, v)| to.store(v, Ordering::Relaxed));
        let was = ASIDE.replace(Some(a));
        let out = f();
        ASIDE.set(was);
        out
    }
}

fn worn<T>(f: impl FnOnce(&Worn) -> T) -> T {
    if let Some(a) = ASIDE.get() {
        return f(&a.worn);
    }
    #[cfg(not(test))]
    {
        static NOW: Worn = Worn::new();
        f(&NOW)
    }
    // Of the tests, that run beside each other, each one has its own.
    #[cfg(test)]
    {
        thread_local! {
            static NOW: Worn = const { Worn::new() };
        }
        NOW.with(f)
    }
}

#[cfg(test)]
thread_local! {
    /// Theme and style that win over what is worn (`scoped`), for as long as a
    /// test says.
    static SCOPED: std::cell::Cell<Option<(Theme, ColorStyle)>> = const { std::cell::Cell::new(None) };
}

/// Pin the theme and the style (None = back to the ones that are worn).
#[cfg(test)]
pub fn scoped(v: Option<(Theme, ColorStyle)>) {
    SCOPED.with(|c| c.set(v));
}

#[cfg(test)]
fn scoped_now() -> Option<(Theme, ColorStyle)> {
    SCOPED.with(std::cell::Cell::get)
}

pub fn current() -> Theme {
    #[cfg(test)]
    if let Some((t, _)) = scoped_now() {
        return t;
    }
    if worn(|w| w.theme.load(Ordering::Relaxed)) == Theme::Light as u8 {
        Theme::Light
    } else {
        Theme::Dark
    }
}

/// Only the UI thread changes the theme; offscreen examples set it explicitly.
pub fn set(theme: Theme) {
    worn(|w| w.theme.store(theme as u8, Ordering::Relaxed));
}
/// The light half of the theme is the one drawn: the one of now, or the only one
/// it has.
pub fn is_light() -> bool {
    let modes = match palette() {
        Palette::Own(i) => store::modes(i),
        _ => skin::Modes::Both,
    };
    match modes {
        skin::Modes::Both => current() == Theme::Light,
        one => one == skin::Modes::Light,
    }
}

/// Color style on top of the light/dark mode (Ajustes → Barra → Estilo).
/// Midnight (refact0r/midnight-discord) only has a dark palette: in light
/// mode the bar keeps its own light colors.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(u8)]
pub enum ColorStyle {
    #[default]
    Aylur,
    Midnight,
    /// The design called 12a: floating capsule, Lexend
    /// and Phosphor line icons, its own dark and light palettes.
    Pildora,
    /// The side bar as the top one stood on its side (`views/notch/side.rs`).
    /// Only with the notch: without it, it is Aylur.
    Nosbar,
}

impl ColorStyle {
    pub const NAMES: &'static [&'static str] = &["aylur", "midnight", "pildora", "nosbar"];
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "aylur" => Some(Self::Aylur),
            "midnight" => Some(Self::Midnight),
            "pildora" => Some(Self::Pildora),
            // What it was called before it had a look of its own.
            "nosbar" | "ambxst" => Some(Self::Nosbar),
            _ => None,
        }
    }
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Aylur => "aylur",
            Self::Midnight => "midnight",
            Self::Pildora => "pildora",
            Self::Nosbar => "nosbar",
        }
    }
}

pub fn style() -> ColorStyle {
    #[cfg(test)]
    if let Some((_, s)) = scoped_now() {
        return s;
    }
    match worn(|w| w.style.load(Ordering::Relaxed)) {
        v if v == ColorStyle::Midnight as u8 => ColorStyle::Midnight,
        v if v == ColorStyle::Pildora as u8 => ColorStyle::Pildora,
        v if v == ColorStyle::Nosbar as u8 => ColorStyle::Nosbar,
        _ => ColorStyle::Aylur,
    }
}

/// The pildora style is in use (dark or light).
pub fn pildora() -> bool {
    style() == ColorStyle::Pildora && !notch_look()
}

/// The side bar looks like the top one.
pub fn nosbar() -> bool {
    style() == ColorStyle::Nosbar && crate::views::notch::on()
}

#[cfg(test)]
thread_local! {
    /// The palette, as `SCOPED`.
    static SCOPED_PALETTE: std::cell::Cell<Option<Palette>> = const { std::cell::Cell::new(None) };
}

#[cfg(test)]
pub fn scoped_palette(p: Option<Palette>) {
    SCOPED_PALETTE.with(|c| c.set(p));
}

/// Whose colors the notch and all that goes with it have (`notch.palette`),
/// whatever the shape of the bar. Without the notch it is always the first
/// one (`Settings::palette`): the older bars have theirs in the style.
pub fn palette() -> Palette {
    #[cfg(test)]
    if let Some(p) = SCOPED_PALETTE.with(std::cell::Cell::get) {
        return p;
    }
    Palette::of_code(worn(|w| w.palette.load(Ordering::Relaxed)))
}

/// Only the UI thread changes it, like the theme. True when it changed.
pub fn set_palette(palette: Palette) -> bool {
    #[cfg(test)]
    if let Some(before) = SCOPED_PALETTE.with(std::cell::Cell::get) {
        scoped_palette(Some(palette));
        return before != palette;
    }
    worn(|w| w.palette.swap(palette.code(), Ordering::Relaxed)) != palette.code()
}

/// More contrast (`accessibility.contrast`): the palettes have another table for
/// it (`palette::sharper`), and what the pieces say with a tint they say with an
/// edge too. True when it changed. Only the UI thread changes it.
pub fn set_contrast(on: bool) -> bool {
    contrast_flag(|f| f.swap(on, Ordering::Relaxed)) != on
}
pub fn contrasted() -> bool {
    contrast_flag(|f| f.load(Ordering::Relaxed))
}
fn contrast_flag<T>(f: impl FnOnce(&std::sync::atomic::AtomicBool) -> T) -> T {
    use std::sync::atomic::AtomicBool;
    if let Some(a) = ASIDE.get() {
        return f(&a.contrast);
    }
    #[cfg(not(test))]
    {
        static ON: AtomicBool = AtomicBool::new(false);
        f(&ON)
    }
    // Of the tests, that run beside each other, each one has its own.
    #[cfg(test)]
    {
        thread_local! {
            static ON: AtomicBool = const { AtomicBool::new(false) };
        }
        ON.with(f)
    }
}
/// What is read has at least this on what it is on, then.
const SHARP: f64 = 7.0;

/// A color of the palette in use.
pub fn tone(which: fn(&Tones) -> Pair) -> Color {
    palette::of(palette().with(which))
}

/// What the theme in use has besides its colors (`skin`): the corners, lines and
/// shadows, what its surfaces are made of, and how it moves.
pub fn wears() -> (skin::Shape, skin::Surface, skin::Motion) {
    match palette() {
        Palette::Own(i) => store::with(i, |l| (l.skin.shape, l.surface, l.skin.motion)),
        Palette::Glass => (Default::default(), skin::Surface::GLASS, Default::default()),
        _ => Default::default(),
    }
}

/// Tokens of the 12a design, dark and light.
/// Everything the pildora views paint comes from here. Beside the notch they
/// go with its palette when it is not the first one.
pub mod pl {
    use super::{Pair, Palette, Tones};
    use crate::ui::{Color, Shadow};

    fn pick(dark: u32, light: u32) -> Color {
        Color::hex(if super::is_light() { light } else { dark })
    }
    fn or(own: Pair, which: fn(&Tones) -> Pair) -> Color {
        if super::palette() == Palette::Nosbar { pick(own.0, own.1) } else { super::tone(which) }
    }
    /// The bar's capsule.
    pub fn bar() -> Color {
        or((0x141417, 0xfbfbfc), |t| t.bg)
    }
    /// Popups: quick settings, music, notifications.
    pub fn panel() -> Color {
        or((0x1c1c21, 0xffffff), |t| t.bg)
    }
    pub fn surface() -> Color {
        or((0x26262c, 0xf1f2f5), |t| t.pane)
    }
    pub fn surface2() -> Color {
        or((0x2f2f36, 0xe7e8ec), |t| t.common)
    }
    /// 1 px inner line of capsules and cards.
    pub fn line() -> Color {
        if super::is_light() {
            Color::rgb(0, 0, 0).alpha(0.07)
        } else {
            Color::rgb(255, 255, 255).alpha(0.06)
        }
    }
    /// 1 px outline of a slider's empty track: 3.6:1 or more against
    /// the panel, so the end of the control shows at zero.
    pub fn track_line() -> Color {
        or((0x75757a, 0x858589), |t| t.text3)
    }
    /// Inner outline of covers and avatars.
    pub fn image_line() -> Color {
        if super::is_light() {
            Color::rgb(0, 0, 0).alpha(0.10)
        } else {
            Color::rgb(255, 255, 255).alpha(0.10)
        }
    }
    pub fn text() -> Color {
        or((0xececf0, 0x18181c), |t| t.text)
    }
    pub fn text2() -> Color {
        or((0xa3a3ad, 0x5d5d66), |t| t.text2)
    }
    /// The 12a's blue, or the accent chosen in Ajustes → Barra → Color
    /// de acento.
    pub fn accent() -> Color {
        if super::one_accent() {
            return super::notch_accent();
        }
        if super::accent_index() != 0 {
            return super::accent_color(super::accent_name());
        }
        own_accent()
    }
    /// The blue, whatever was chosen.
    pub fn own_accent() -> Color {
        pick(0x8fb4ff, 0x3d6fe0)
    }
    pub fn on_accent() -> Color {
        if super::one_accent() {
            return super::on_notch_accent();
        }
        if super::accent_index() != 0 {
            let dark = super::luminance(accent()) > 0.3;
            return Color::hex(if dark { 0x171717 } else { 0xffffff });
        }
        pick(0x0e1526, 0xffffff)
    }
    /// The accent faded into the panel (the 12a's 0x2e3444 / 0xe8eefb for
    /// its blue).
    pub fn accent_soft() -> Color {
        if super::accent_index() != 0 || super::one_accent() {
            let light = super::is_light();
            return accent().mix(panel(), if light { 0.12 } else { 0.16 });
        }
        pick(0x2e3444, 0xe8eefb)
    }
    /// Desktop behind the review captures (not painted by the bar).
    pub fn backdrop() -> Color {
        pick(0x3a3d44, 0xcfd2d8)
    }
    /// `0 8px 24px`: black at 35 % in dark, rgb(20 24 40) at 12 % in light.
    pub fn shadow() -> Shadow {
        Shadow {
            x: 0.0,
            y: 8.0,
            blur: 24.0,
            spread: 0.0,
            color: if super::is_light() {
                Color::rgb(20, 24, 40).alpha(0.12)
            } else {
                Color::rgb(0, 0, 0).alpha(0.35)
            },
            inset: false,
        }
    }
}

/// Only the UI thread (and the lockscreen at start) changes it, like the theme.
pub fn set_style(style: ColorStyle) {
    worn(|w| w.style.store(style as u8, Ordering::Relaxed));
}

/// The older bars wear Midnight: it is their style, which only has the dark
/// one, or the palette of the notch they stand beside, which has both.
pub fn midnight() -> bool {
    !notch_look() && !pildora() && (palette() != Palette::Nosbar || style() == ColorStyle::Midnight && !is_light())
}
/// A color of theirs then: the palette's beside the notch, or their style's.
fn night(which: fn(&Tones) -> Pair) -> Color {
    if palette() != Palette::Nosbar { tone(which) } else { palette::of(which(&MIDNIGHT)) }
}

/// Theme color of the older bars: Midnight's (or the palette's) when it is in use,
/// else Aylur's dark or light.
fn pal(which: fn(&Tones) -> Pair, dark: u32, light: u32) -> Color {
    if midnight() { night(which) } else { palette::of((dark, light)) }
}

pub fn restore() {
    let value = std::fs::read_to_string(crate::services::util::cache_dir().join("theme"))
        .ok()
        .and_then(|s| Theme::parse(s.trim()))
        .unwrap_or_default();
    set(value);
}

/// Apply the theme and copy it to `~/.cache/bar-daemon/theme`, which
/// `theme-mono apply` reads when the session starts. settings.toml is what
/// the bar follows, so a cache that can't be written doesn't stop the change.
pub fn remember(theme: Theme) -> Result<(), String> {
    let cached = write_cache("theme", theme.as_str());
    set(theme);
    run_hook();
    cached
}

/// Same for the style (`~/.cache/bar-daemon/style`).
pub fn remember_style(style: ColorStyle) -> Result<(), String> {
    let cached = write_cache("style", style.as_str());
    set_style(style);
    write_firefox_palette();
    run_hook();
    cached
}

/// `~/.cache/bar-daemon/firefox.css`: the bar's colors as CSS variables for
/// Firefox (a userChrome or userContent of yours can import it from the profile's
/// `chrome` folder). Dark and light are both in it, so Firefox switches between them
/// live with the desktop color-scheme; style and accent apply when Firefox
/// starts. Scoped to Firefox's own pages so websites never see the variables.
pub fn write_firefox_palette() {
    if let Err(e) = write_cache("firefox.css", &firefox_palette()) {
        eprintln!("nosbar: {e}");
    }
}

pub fn firefox_palette() -> String {
    let saved = current();
    set(Theme::Dark);
    let dark = palette_vars("    ");
    set(Theme::Light);
    let light = palette_vars("      ");
    set(saved);
    format!(
        "/* nosbar: {style}, accent {accent}. Generated, do not edit. */\n\
         @-moz-document url-prefix(\"chrome:\"), url-prefix(\"about:\") {{\n  \
         :root {{\n{dark}  }}\n  \
         @media (prefers-color-scheme: light) {{\n    :root {{\n{light}    }}\n  }}\n}}",
        style = style().as_str(),
        accent = accent_name(),
    )
}

/// Opaque colors for the current mode: Firefox paints them on its own
/// surfaces, not over the bar's background.
fn palette_vars(indent: &str) -> String {
    let (bg, fg) = (bg(), fg());
    let over = |share: f32| fg.mix(bg, share);
    let is_night = midnight();
    let pick = |which: fn(&Tones) -> Pair, share: f32| if is_night { night(which) } else { over(share) };
    let muted = pick(|t| t.text2, 0.6);
    let surface_br = pick(|t| t.common_hover, 0.16);
    let accent = accent();
    [
        ("bg", bg),
        ("fg", fg),
        ("muted", muted),
        ("surface", pick(|t| t.pane, 0.06)),
        ("surface-hi", pick(|t| t.common, 0.10)),
        ("surface-br", surface_br),
        ("border", surface_br),
        ("accent", accent),
        ("accent-fg", accent_fg()),
        ("accent-soft", accent.mix(bg, 0.2)),
        ("red", red()),
    ]
    .iter()
    .map(|(name, c)| format!("{indent}--nf-{name}: #{:02x}{:02x}{:02x};\n", c.r, c.g, c.b))
    .collect()
}

fn write_cache(name: &str, value: &str) -> Result<(), String> {
    let text = format!("{value}\n");
    crate::services::disk::write(crate::services::util::cache_dir().join(name), || text).map_err(|e| format!("theme: {e}"))
}

thread_local! {
    static HUSH: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// While on, a theme change stays in the bar: it came from the desktop.
pub fn hush(on: bool) {
    HUSH.set(on);
}

/// `$XDG_CONFIG_HOME/nosbar/on-theme <dark|light> <aylur|midnight>`, if
/// it exists, so other programs (kitty, the shell, GTK, i3) can follow the
/// bar. Detached, never blocks.
fn run_hook() {
    if HUSH.get() {
        return;
    }
    // A full desktop's apps follow its color-scheme, and the hook (theme-mono)
    // writes over the gtk.css and terminal settings the user has there.
    if crate::session::full() {
        return crate::services::appearance::set_color_scheme(current() == Theme::Dark);
    }
    let (theme, style) = (current(), style());
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| crate::services::util::home().join(".config"));
    let hook = base.join("nosbar/on-theme");
    if hook.is_file() {
        let args = [theme.as_str(), style.as_str()];
        if let Err(e) = crate::services::util::spawn(&hook.to_string_lossy(), &args) {
            eprintln!("nosbar: theme hook: {e}");
        }
    } else {
        // No hook: at least GTK/GNOME apps follow (color-scheme).
        crate::services::appearance::set_color_scheme(theme == Theme::Dark);
    }
}

pub fn red() -> Color {
    if notch_look() {
        return nk::red();
    }
    pal(|t| t.red, 0xe67090, 0xf66151)
}
pub fn green() -> Color {
    if notch_look() {
        return nk::green();
    }
    pal(|t| t.green, 0x43c383, 0x57e389)
}
pub fn yellow() -> Color {
    if notch_look() {
        return nk::yellow();
    }
    pal(|t| t.yellow, 0xd8e77b, 0xf6d32d)
}
pub fn blue() -> Color {
    if notch_look() {
        return tone(|t| t.blue);
    }
    pal(|t| t.blue, 0x51a4e7, 0x62a0ea)
}
pub fn magenta() -> Color {
    if notch_look() {
        return nk::pink();
    }
    pal(|t| t.violet, 0x9077e7, 0xc061cb)
}
pub fn teal() -> Color {
    if notch_look() {
        return tone(|t| t.teal);
    }
    pal(|t| t.teal, 0x51e6e6, 0x5bc8af)
}
pub fn orange() -> Color {
    if notch_look() {
        return nk::orange();
    }
    pal(|t| t.orange, 0xe79e64, 0xffa348)
}
pub fn bg() -> Color {
    if notch_look() {
        return nk::bg();
    }
    if pildora() {
        return pl::panel();
    }
    pal(|t| t.bg, 0x171717, 0xffffff)
}
pub fn fg() -> Color {
    if notch_look() {
        return nk::text();
    }
    if pildora() {
        return pl::text();
    }
    pal(|t| t.text, 0xeeeeee, 0x1f1f1f)
}
/// Secondary text (times, metadata, hints): Midnight's own, else the
/// foreground at 60 %.
pub fn muted() -> Color {
    if notch_look() {
        return nk::text2();
    }
    if pildora() {
        return pl::text2();
    }
    if midnight() {
        night(|t| t.text2)
    } else {
        fg().alpha(0.6)
    }
}
/// Text on an accent fill: the background color for the grey accent, dark
/// text on the colored ones (all of them are light enough in both themes).
pub fn accent_fg() -> Color {
    if one_accent() {
        return on_notch_accent();
    }
    if pildora() && accent_index() == 0 {
        return pl::on_accent();
    }
    // A custom accent can be dark: light text on it then.
    if accent_name() == "custom" {
        let c = accent();
        return if luminance(c) > 0.3 { Color::hex(0x171717) } else { Color::hex(0xffffff) };
    }
    // Midnight: `--text-0` (the main background) on every accent.
    if accent_index() == 0 || midnight() {
        bg()
    } else {
        Color::hex(0x171717)
    }
}

/// Settings (Barra → Acento): index into `settings::ACCENTS`, 0 = "mono"
/// (the foreground color, the bar's original look).
fn accent_at<T>(f: impl FnOnce(&AtomicU8) -> T) -> T {
    if let Some(a) = ASIDE.get() {
        return f(&a.accent);
    }
    #[cfg(not(test))]
    {
        static ACCENT: AtomicU8 = AtomicU8::new(0);
        f(&ACCENT)
    }
    // Of the tests, that run beside each other, each one has its own.
    #[cfg(test)]
    {
        thread_local! {
            static ACCENT: AtomicU8 = const { AtomicU8::new(0) };
        }
        ACCENT.with(f)
    }
}

fn accent_index() -> u8 {
    accent_at(|a| a.load(Ordering::Relaxed))
}

/// Only the UI thread changes it, like the theme. Unknown names = mono.
pub fn set_accent(name: &str) {
    let i = crate::settings::ACCENTS
        .iter()
        .position(|a| *a == name)
        .unwrap_or(0);
    accent_at(|a| a.store(i as u8, Ordering::Relaxed));
}

/// Ajustes → Barra → Color propio (`bar.accent_color`), 0xrrggbb.
static CUSTOM_ACCENT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0xff8fab);

pub fn set_custom_accent(rgb: u32) {
    CUSTOM_ACCENT.store(rgb & 0xff_ffff, Ordering::Relaxed);
}
fn custom_accent() -> u32 {
    ASIDE.get().map_or(&CUSTOM_ACCENT, |a| &a.custom).load(Ordering::Relaxed)
}

/// Name of the accent in use (`settings::ACCENTS`).
pub fn accent_name() -> &'static str {
    crate::settings::ACCENTS.get(accent_index() as usize).copied().unwrap_or("mono")
}

/// Color of an accent name in the current theme (the picker's swatches).
pub fn accent_color(name: &str) -> Color {
    let light = is_light();
    let pick = |dark: u32, l: u32| Color::hex(if light { l } else { dark });
    match name {
        "blue" => blue(),
        "teal" => teal(),
        "green" => green(),
        "yellow" => yellow(),
        "orange" => orange(),
        "red" => red(),
        "magenta" if midnight() => night(|t| t.pink),
        "purple" if midnight() => night(|t| t.violet),
        "magenta" => pick(0xdc8add, 0xc061cb),
        "purple" => pick(0x9077e7, 0x9141ac),
        "custom" => Color::hex(custom_accent()),
        // "Default": Midnight's blue, pildora's own accent, the grey
        // foreground otherwise.
        _ if midnight() => blue(),
        _ if pildora() => pl::own_accent(),
        _ => fg(),
    }
}

/// The notch's accent, dark theme and light theme (`notch.accent`): the one of
/// everything while the notch is on (`one_accent`).
fn accent_of<T>(f: impl FnOnce(&[std::sync::atomic::AtomicU32; 2]) -> T) -> T {
    use std::sync::atomic::AtomicU32;
    if let Some(a) = ASIDE.get() {
        return f(&a.notch);
    }
    #[cfg(not(test))]
    {
        static NOW: [AtomicU32; 2] = [AtomicU32::new(0x60a5fa), AtomicU32::new(0x2f6fe0)];
        f(&NOW)
    }
    // Of the tests, that run beside each other, each one has its own.
    #[cfg(test)]
    {
        thread_local! {
            static NOW: [AtomicU32; 2] = const { [AtomicU32::new(0x60a5fa), AtomicU32::new(0x2f6fe0)] };
        }
        NOW.with(f)
    }
}

/// True when it changed.
pub fn set_notch_accent((dark, light): (u32, u32)) -> bool {
    let set = |i: usize, v: u32| accent_of(|a| a[i].swap(v, Ordering::Relaxed)) != v;
    set(0, dark) | set(1, light)
}

pub fn notch_accent() -> Color {
    accent_in(is_light())
}
/// The one of that half of the theme, in use or not.
fn accent_in(light: bool) -> Color {
    let of = |light: bool| Color::hex(accent_of(|a| a[usize::from(light)].load(Ordering::Relaxed)));
    let mut c = of(light);
    // On the shell's own glass what is on is as deep in the dark as in light, with white on it.
    // One with hardly any hue (a slate, a gray) would not be told from what is off: it stays.
    if !contrasted() && !light && palette() == Palette::Glass {
        c = Some(of(true)).filter(|c| oklch::Lch::of(rgb(*c)).c > 0.075).unwrap_or(c);
    }
    if contrasted() { sharp_accent(c, light, palette()) } else { c }
}
/// The accent as the glyph of what is on screen, on the shell's own glass: its light half in the
/// dark, which keeps its hue where `notch_ink`, that reads on anything, is all but white.
pub fn notch_bright() -> Color {
    if is_light() || palette() != Palette::Glass {
        return notch_ink();
    }
    // With some white: a name is read on it too.
    Color::hex(accent_of(|a| a[0].load(Ordering::Relaxed))).mix(Color::hex(0xffffff), 0.78)
}
/// `accent` so that what goes on it reads, and it is seen on what it is on.
fn sharp_accent(accent: Color, light: bool, of: Palette) -> Color {
    thread_local! {
        static LAST: std::cell::Cell<Option<((Color, bool, Palette, u64), Color)>> = const { std::cell::Cell::new(None) };
    }
    let key = (accent, light, of, store::turn());
    if let Some((_, c)) = LAST.get().filter(|(was, _)| *was == key) {
        return c;
    }
    let (t, side) = (of.tones(), |p: Pair| Color::hex(if light { p.1 } else { p.0 }));
    // In the dark it is also what is read, and lighter than its text by far.
    let c = read_on(accent, side(if light { t.on_accent } else { t.raised }), SHARP);
    LAST.set(Some((key, c)));
    c
}

fn rgb(c: Color) -> u32 {
    u32::from(c.r) << 16 | u32::from(c.g) << 8 | u32::from(c.b)
}

/// What the accent has as a glyph on glass, over a grey: over a hue it can be a little less.
const GLASS_INK: f64 = 5.5;

/// The accent when it is what is read, not what is under it: text, a glyph, the
/// ghost. Every accent reads on the dark theme; on the light one it is as dark
/// as it takes to be read on the darkest thing of the menus (`Tones::raised`).
pub fn notch_ink() -> Color {
    // On glass `raised` is there for the letters: an accent that reads on it is white.
    notch_ink_on(tone(if is_glass() { |t| t.common_hover } else { |t| t.raised }))
}
/// The same on `surface`, which has some of the accent in it.
pub fn notch_ink_on(surface: Color) -> Color {
    let c = notch_accent();
    match (contrasted(), is_light()) {
        (true, _) => read_on(c, surface, SHARP),
        // The accent of a file is only sure to be seen in the dark too.
        _ if matches!(palette(), Palette::Own(_) | Palette::Glass) => own_ink(c, surface, !is_light()),
        (_, true) => darker_on(c, surface),
        _ => c,
    }
}

/// The accent as what is on is filled with it (`Fill::gel`): on glass it moves as little as it
/// takes for `on_notch_accent` to be read on it.
pub fn notch_gel() -> Color {
    type Gel = ((Color, Color, bool), Color);
    thread_local! {
        static LAST: std::cell::Cell<Option<Gel>> = const { std::cell::Cell::new(None) };
    }
    let accent = notch_accent();
    if !is_glass() {
        return accent;
    }
    let key = (accent, on_notch_accent(), is_light());
    if let Some((_, c)) = LAST.get().filter(|(was, _)| *was == key) {
        return c;
    }
    let c = gel_for(key.0, key.1);
    LAST.set(Some((key, c)));
    c
}
fn gel_for(accent: Color, on: Color) -> Color {
    let away = if luminance(on) < 0.18 { Color::rgb(255, 255, 255) } else { Color::rgb(0, 0, 0) };
    (0..=25).map(|i| away.mix(accent, i as f32 * 0.02)).find(|c| contrast(on, *c) >= 4.5).unwrap_or(accent)
}
/// What is full of the accent on a pane of that half of the theme, and what is read on it. A pane
/// whose ink is the opposite one (`ui::glass::ink`) has the accent of that side too, or it would be
/// about as light as what is behind. `pane`: how light a clear one is where it is worst, of 255:
/// there it is told from what is off by `TOLD`, with as little white, or black, as that takes.
pub fn full_accent(light: bool, pane: Option<u8>) -> (Color, Color) {
    type Full = ((Color, Color, bool, Option<u8>), (Color, Color));
    thread_local! {
        static LAST: std::cell::Cell<[Option<Full>; 4]> = const { std::cell::Cell::new([None; 4]) };
    }
    let key = (accent_in(light), on_accent_in(light), light, pane);
    let [a, b, c, d] = LAST.get();
    if let Some((_, full)) = [a, b, c, d].into_iter().flatten().find(|(was, _)| *was == key) {
        return full;
    }
    let (mut gel, mut on) = (gel_for(key.0, key.1), key.1);
    if let Some(v) = pane {
        let off = veil::laid(veil::Sure::BUTTON.veil(light), Color::rgb(v, v, v));
        let away = if light { Color::rgb(0, 0, 0) } else { Color::rgb(255, 255, 255) };
        gel = (0..=50).map(|i| away.mix(gel, i as f32 * 0.02)).find(|c| contrast(*c, off) >= TOLD).unwrap_or(away);
        if contrast(on, gel) < 4.5 {
            on = Color::hex(if light { ON_NOTCH_ACCENT.1 } else { ON_NOTCH_ACCENT.0 });
        }
    }
    LAST.set([Some((key, (gel, on))), a, b, c]);
    (gel, on)
}
/// What is on is told from what is off by this at the least, on glass that is clearer than the
/// shell's own.
const TOLD: f64 = 3.05;
/// `c`, a color of the theme that is full of its accent, as it is on a pane of that half
/// (`full_accent`). One on its way there from an empty track (`off`, and what that one is there)
/// too. None: it is another thing.
pub fn full_as(c: Color, light: bool, pane: Option<u8>, off: impl FnOnce() -> Color) -> Option<Color> {
    if light == is_light() && pane.is_none() {
        return None;
    }
    let own = notch_track(false).0;
    if c.a <= own.a {
        return None;
    }
    let (was, accent) = (notch_gel(), notch_accent());
    let is = || full_accent(light, pane).0;
    let near = |a: Color, b: Color| [(a.r, b.r), (a.g, b.g), (a.b, b.b)].iter().all(|(a, b)| a.abs_diff(*b) <= 2);
    if c.a < 255 {
        let t = f32::from(c.a - own.a) / f32::from(255 - own.a);
        return near(was.mix(own, t), c).then(|| is().mix(off(), t));
    }
    // (Under the pointer, and pressed.)
    let by = |ink: Color| near(accent.mix(ink, 0.86), c).then(|| is().mix(ink, 0.86));
    if c == was || c == accent { Some(is()) } else { by(tone(|t| t.text)).or_else(|| by(notch_bg())) }
}
/// How much clearer than the shell's own the glass in use is, 0..=1: what is on the pane has to be
/// told by itself there. All of it a fourth of the way to the lens: with less of it a control over
/// something busy is not seen.
pub fn clearer() -> f32 {
    let Palette::Own(_) = palette() else { return 0.0 };
    let (own, is) = (skin::Surface::GLASS.clear(), wears().1.clear());
    if !is_glass() || is <= own { 0.0 } else { ((is - own) / (1.0 - own) * 4.0).min(1.0) }
}
/// `derive::ink_on`, which every glyph in the accent asks for in every frame.
fn own_ink(accent: Color, surface: Color, up: bool) -> Color {
    type Ink = ((Color, Color, bool), Color);
    thread_local! {
        static LAST: std::cell::Cell<[Option<Ink>; 4]> = const { std::cell::Cell::new([None; 4]) };
    }
    let key = (accent, surface, up);
    let [a, b, c, d] = LAST.get();
    if let Some((_, ink)) = [a, b, c, d].into_iter().flatten().find(|(was, _)| *was == key) {
        return ink;
    }
    let least = if is_glass() { GLASS_INK } else { 4.5 };
    let ink = Color::hex(derive::ink_on(rgb(accent), rgb(surface), up, least));
    LAST.set([Some((key, ink)), a, b, c]);
    ink
}

/// Accents of the notch by name (GNOME's nine and "mono"), dark and light:
/// near-black text reads on the first, white on the second.
pub fn notch_palette(name: &str) -> Option<(u32, u32)> {
    Some(match name {
        "mono" => (0xe9ebef, 0x17191d),
        "blue" => (0x60a5fa, 0x2f6fe0),
        "teal" => (0x3fd0bd, 0x0b7d74),
        "green" => (0x6fd98f, 0x1a8042),
        "yellow" => (0xf7cf5a, 0x946500),
        "orange" => (0xfb9f55, 0xbd5005),
        "red" => (0xff7385, 0xd32046),
        "pink" => (0xf490c4, 0xc2347e),
        "purple" => (0xb79af7, 0x7a4bd8),
        "slate" => (0x9cabc0, 0x56657c),
        _ => return None,
    })
}

/// The same for any color (the wallpaper's): its hue, with the lightness
/// both themes need.
pub fn notch_tuned([r, g, b]: [u8; 3]) -> (u32, u32) {
    let (h, s, _) = crate::services::dominant::hsv([r, g, b]);
    let at = |s: f32, v: f32| {
        let f = |n: f32| {
            let k = (n + h / 60.0) % 6.0;
            ((v - v * s * k.min(4.0 - k).clamp(0.0, 1.0)) * 255.0).round() as u32
        };
        f(5.0) << 16 | f(3.0) << 8 | f(1.0)
    };
    // Lighter or darker until its text reads.
    let reads = |rgb: u32, text: u32| contrast(Color::hex(rgb), Color::hex(text)) >= 4.5;
    let mut dark = at(s.clamp(0.4, 0.62), 0.97);
    let mut light = at(s.clamp(0.6, 0.85), 0.82);
    for i in 1..=10 {
        let k = i as f32 * 0.06;
        if !reads(dark, ON_NOTCH_ACCENT.0) {
            dark = at(s.clamp(0.4, 0.62) * (1.0 - k), 1.0);
        }
        if !reads(light, ON_NOTCH_ACCENT.1) {
            light = at(0.85, 0.82 - k);
        }
    }
    (dark, light)
}

/// The notch and what hangs from it, and its lines.
pub fn notch_bg() -> Color {
    tone(|t| t.bg)
}
pub fn notch_line() -> Color {
    surfaced(|t| t.line, Veil::Line)
}
/// It is made of glass, not of ink: `wears().1.material`. Not with more contrast: then
/// it is black or white, with an edge around each thing.
pub fn is_glass() -> bool {
    !contrasted() && match palette() {
        Palette::Own(i) => store::with(i, |l| l.surface.material == skin::Material::Glass),
        p => p == Palette::Glass,
    }
}
/// A surface of the notch's look: its color, or on glass its veil.
fn surfaced(which: fn(&Tones) -> Pair, v: Veil) -> Color {
    if !is_glass() {
        return tone(which);
    }
    let light = is_light();
    match palette() {
        Palette::Own(i) => store::with(i, |l| l.veils.of(v, light, l.surface.veil)),
        _ => veil::OWN.of(v, light, 1.0),
    }
}
/// The veil a theme has there, if it is one of glass: for its picture in the list.
pub fn veil_of(palette: Palette, v: Veil) -> Option<Color> {
    let light = is_light();
    match palette {
        Palette::Glass => Some(veil::OWN.of(v, light, 1.0)),
        Palette::Own(i) => store::with(i, |l| (l.surface.material == skin::Material::Glass).then(|| l.veils.of(v, light, l.surface.veil))),
        _ => None,
    }
}
/// The surfaces, from the card up: what the `kit` paints with. Their opaque looks, for
/// what cannot let anything through and for what has to be read on them, are `tone`.
pub fn notch_pane() -> Color {
    surfaced(|t| t.pane, Veil::Card)
}
pub fn notch_common() -> Color {
    surfaced(|t| t.common, Veil::Common)
}
pub fn notch_common_hover() -> Color {
    surfaced(|t| t.common_hover, Veil::Hover)
}
pub fn notch_raised() -> Color {
    surfaced(|t| t.raised, Veil::Raised)
}
/// The chosen one of some, and the row where one is: on glass a hair more than `notch_raised`, for
/// a switch that is off is as much of a veil and is no choice (`ui::glass::piece::of`).
pub fn notch_chosen() -> Color {
    let c = notch_raised();
    if is_glass() { Color { a: c.a.saturating_add(1), ..c } } else { c }
}
/// The tab on screen on glass, over the ones it is beside: dark, and what it says is of the accent.
pub fn notch_tab() -> Color {
    Color::rgb(0, 0, 0).alpha(if is_light() { 0.09 } else { 0.42 })
}
/// What a slider has done, over its box.
pub fn notch_done() -> Color {
    surfaced(|t| t.raised, Veil::Done)
}
/// A switch that is off, and under the pointer. `low`: the one of Ajustes.
pub fn notch_track(low: bool) -> (Color, Color) {
    let off = surfaced(if low { |t| t.track_low } else { |t| t.track }, Veil::Track);
    (off, surfaced(|t| t.track_low_over, Veil::TrackOver))
}
/// What a pane is made of (`kit::surface`): an island of the bar, a window of the notch, a menu,
/// the dock, a notice. `notch_bg` is a color, and stays for what is one: ink, the letters on
/// something full, what covers a picture.
pub fn notch_surface() -> Fill {
    if is_glass() { Fill::glass(notch_bg()) } else { notch_bg().into() }
}
/// The same for what floats and is under 40 tall: a name.
pub fn notch_surface_thin() -> Fill {
    if is_glass() { Fill::thin(notch_bg()) } else { notch_bg().into() }
}
/// Both, for what the older bars have too.
pub fn surface() -> Fill {
    if notch_look() { notch_surface() } else { bg().into() }
}
pub fn surface_thin() -> Fill {
    if notch_look() { notch_surface_thin() } else { bg().into() }
}

/// The color in the light of a glass, and how much of it: the background of a person's theme,
/// as far as it has a hue (a black one leaves the light of the wallpaper as it is), or the
/// accent, if its file says how much. The shell's own glass has none.
pub fn dye() -> (Color, f32) {
    let accent = wears().1.tint;
    if accent > 0.0 || !matches!(palette(), Palette::Own(_)) {
        return (notch_accent(), accent);
    }
    let bg = notch_bg();
    let hue = Lch::of(u32::from(bg.r) << 16 | u32::from(bg.g) << 8 | u32::from(bg.b)).c;
    // Black and white have a little of one in most palettes, and that is not to be seen.
    (bg, 0.92 * ((hue - 0.015) / 0.02).clamp(0.0, 1.0))
}

/// Text on the accents `notch_palette` and `notch_tuned` give.
pub const ON_NOTCH_ACCENT: (u32, u32) = (0x08111f, 0xffffff);

pub fn hover_fg() -> Color {
    fg()
}
/// By default the bar is greys only: the accent (selection, checks, rings,
/// sliders) is the foreground color, not Aylur's blue. Settings can pick one
/// of the theme colors instead. Warnings keep red/yellow.
pub fn accent() -> Color {
    if one_accent() {
        return notch_accent();
    }
    accent_color(accent_name())
}

/// `accent` as text or a glyph (`notch_ink`). The one of the older bars is left to
/// `readable_text`.
pub fn accent_ink() -> Color {
    if one_accent() { notch_ink() } else { accent() }
}

thread_local! {
    static WORN: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// What `view` draws takes the notch's colors, whatever the style of the
/// side bar (Ajustes, which is one for the two).
pub fn in_notch_look<R>(on: bool, view: impl FnOnce() -> R) -> R {
    let before = WORN.replace(on);
    let out = view();
    WORN.set(before);
    out
}
pub fn notch_look() -> bool {
    WORN.get()
}

/// With the notch there is one accent (`notch.accent`), also for the side bar
/// in its older styles.
fn one_accent() -> bool {
    notch_look() || crate::views::notch::on()
}

/// Text and icons on the accent in use: each one of a theme has its own.
pub fn on_notch_accent() -> Color {
    on_accent_in(is_light())
}
fn on_accent_in(light: bool) -> Color {
    let side = |(dark, bright): Pair| Color::hex(if light { bright } else { dark });
    if !contrasted() && palette() == Palette::Glass {
        // (A hair off the white of what is written on the pane: that one turns with what is
        // behind it, and this one doesn't. `Painter::turns`)
        return Color::hex(if luminance(accent_in(light)) < 0.18 { 0xffffff - 1 } else { ON_NOTCH_ACCENT.0 });
    }
    if !matches!(palette(), Palette::Own(_)) || contrasted() {
        return side(palette().with(|t| t.on_accent));
    }
    let accent = accent_in(light);
    side(palette().with(|t| t.accents.iter().find(|h| side(h.color) == accent).map_or(t.on_accent, |h| h.on)))
}

// variables.scss
pub const WM_GAPS: f32 = 12.0;
pub const RADII: f32 = 13.0;
pub const SPACING: f32 = 8.0;
pub const WIDGET_RADIUS: f32 = RADII;
pub const BUTTON_RADIUS: f32 = RADII;
pub const PANEL_RADIUS: f32 = RADII;
pub const PANEL_BUTTON_RADIUS: f32 = RADII * 0.8;
pub const POPOVER_RADIUS: f32 = RADII * 1.8;
pub const POPOVER_PADDING: f32 = 14.0;
pub const BORDER_WIDTH: f32 = 1.0;
pub const FONT_SIZE: f32 = 14.0;

/// Margin of `.vpanel` inside the `bar_left` dock. eww's window was 69 px
/// wide (`margin: $wm_gaps` on both sides) while i3 only reserved 53 px. The
/// dock window is 61 px (views::LEFT_DOCK): 8 px on each side leave room for
/// the panel's shadow and keep the panel as wide as before (45 px).
pub fn vbar_margin() -> Edges {
    Edges::trbl(WM_GAPS, 8.0, WM_GAPS, 8.0)
}

/// Margin around the floating panels: tighter beside the notch, where they
/// line up with the bar.
pub fn gaps() -> f32 {
    if crate::settings::with(|s| s.notch()) {
        crate::views::EDGE
    } else {
        WM_GAPS
    }
}

// Midnight has solid greys for these instead of the foreground at low alpha.
pub fn hover() -> Color {
    if notch_look() {
        return nk::common_hover();
    }
    if pildora() {
        return pl::surface2();
    }
    if midnight() {
        return night(|t| t.common_hover);
    }
    fg().transparentize(0.84)
}
pub fn widget_bg() -> Color {
    if notch_look() {
        return nk::pane();
    }
    if pildora() {
        return pl::surface();
    }
    if midnight() {
        return night(|t| t.pane);
    }
    fg().transparentize(0.94)
}
pub fn button_bg() -> Color {
    if notch_look() {
        return nk::common();
    }
    if pildora() {
        return pl::surface2();
    }
    if midnight() {
        return night(|t| t.common);
    }
    fg().transparentize(0.92)
}
/// rgba(255, 255, 255, 0.002)
pub fn border_color() -> Color {
    Color::rgb(255, 255, 255).alpha(0.002)
}
/// rgba(255, 255, 255, 0.02)
pub fn popover_border_color() -> Color {
    if pildora() {
        return pl::line();
    }
    if midnight() {
        return night(|t| t.line);
    }
    Color::rgb(255, 255, 255).alpha(0.02)
}
/// 2px 2px 2px rgba(0,0,0,0.5): dark letters on a light panel only get dirty
/// with it.
pub fn text_shadow() -> Shadow {
    Shadow {
        x: 2.0,
        y: 2.0,
        blur: 2.0,
        spread: 0.0,
        color: Color::rgba(0, 0, 0, if is_light() { 0 } else { 128 }),
        inset: false,
    }
}

/// 1 px inset border in `color`, for views that draw their own outline.
pub fn inset_border_pub(color: Color) -> Shadow {
    inset_border(color)
}

fn inset_border(color: Color) -> Shadow {
    Shadow {
        x: 0.0,
        y: 0.0,
        blur: 0.0,
        spread: BORDER_WIDTH,
        color,
        inset: true,
    }
}

// ---------------------------------------------------------------- mixins

/// `@include widget($radii)`
pub fn widget(radii: f32) -> Style {
    Style {
        radius: Radius::all(radii),
        color: Some(fg()),
        background: Some(widget_bg()),
        shadows: vec![inset_border(border_color())],
        ..Style::new()
    }
}

/// `@include button(...)`: (normal, hover, active) styles.
pub fn button(flat: bool, radii: f32) -> (Style, Style, Style) {
    let normal = Style {
        radius: Radius::all(radii),
        color: Some(fg()),
        background: Some(if flat {
            Color::TRANSPARENT
        } else {
            button_bg()
        }),
        shadows: if flat {
            vec![]
        } else {
            vec![inset_border(border_color())]
        },
        ..Style::new()
    };
    let hover = Style {
        background: Some(hover()),
        color: Some(hover_fg()),
        shadows: vec![inset_border(border_color())],
        ..Style::new()
    };
    let active = Style {
        background: Some(accent()),
        color: Some(accent_fg()),
        shadows: vec![inset_border(border_color())],
        ..Style::new()
    };
    (normal, hover, active)
}

/// `@include floating_widget($shadow, $padding)`
pub fn floating_widget(shadow: bool, padding: f32) -> Style {
    let mut shadows = Vec::new();
    if shadow {
        shadows.push(Shadow {
            x: 0.0,
            y: 0.0,
            blur: 5.0,
            spread: 0.0,
            color: Color::rgba(0, 0, 0, 153),
            inset: false,
        });
    }
    shadows.push(inset_border(popover_border_color()));
    let mut s = Style {
        shadows,
        radius: Radius::all(POPOVER_RADIUS),
        margin: Edges::all(gaps()),
        color: Some(fg()),
        padding: Edges::all(padding),
        ..Style::new()
    };
    s.fill(surface());
    s
}

/// Keep GNOME accents as fills; text uses an opaque, darker variant in light
/// mode. The legacy SCSS's pale accents/disabled alpha have no accessible text
/// counterpart. Check against the darkest ordinary button surface (hover over
/// widget over white); dark mode is an exact identity, including alpha.
pub fn readable_text(color: Color) -> Color {
    readable_text_for(current(), color)
}

fn readable_text_for(theme: Theme, color: Color) -> Color {
    // The 12a palettes already keep text at 4.5:1 or more, and so do the ones
    // of the notch after the first: also the white on their accent.
    let kept = palette() != Palette::Nosbar && color.a == 255;
    if theme == Theme::Dark || color.a == 0 || kept || pildora() || notch_look() {
        return color;
    }
    let text = color
        .alpha(1.0)
        .mix(Color::hex(0xffffff), color.a as f32 / 255.0)
        .alpha(1.0);
    toward(Color::rgb(0, 0, 0), text, Color::hex(0xcfcfcf), if contrasted() { SHARP } else { 4.5 })
}

/// `text` as it is if it can be read on `surface`, or with as much black as
/// that takes.
fn darker_on(text: Color, surface: Color) -> Color {
    toward(Color::rgb(0, 0, 0), text, surface, 4.5)
}

/// `text` as it is if it has `least` on `surface`, or with as much white or
/// black, whichever is far from it, as that takes.
fn read_on(text: Color, surface: Color, least: f64) -> Color {
    let end = if luminance(surface) < 0.18 { Color::rgb(255, 255, 255) } else { Color::rgb(0, 0, 0) };
    toward(end, text, surface, least)
}

fn toward(end: Color, text: Color, surface: Color, least: f64) -> Color {
    if contrast(text, surface) >= least {
        return text;
    }
    // Eight steps suffice for 8-bit channels; keep the darker endpoint.
    let (mut low, mut high) = (0.0, 1.0);
    for _ in 0..8 {
        let mid = (low + high) * 0.5;
        if contrast(text.mix(end, mid), surface) >= least {
            low = mid;
        } else {
            high = mid;
        }
    }
    text.mix(end, low)
}

pub(crate) fn luminance(c: Color) -> f64 {
    let linear = |v: u8| {
        let v = v as f64 / 255.0;
        if v <= 0.04045 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * linear(c.r) + 0.7152 * linear(c.g) + 0.0722 * linear(c.b)
}

pub(crate) fn contrast(a: Color, b: Color) -> f64 {
    let (a, b) = (luminance(a), luminance(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What goes on as it was is painted in the colors it had, and nobody else sees them.
    #[test]
    fn what_was_worn_is_seen_only_by_who_asks() {
        set(Theme::Dark);
        set_palette(Palette::Glass);
        set_notch_accent((0x123456, 0x654321));
        let look = || (current(), palette(), notch_accent(), fg(), contrasted());
        let (was, dark) = (Wore::now(), look());
        set(Theme::Light);
        set_palette(Palette::Nosbar);
        set_notch_accent((0xaabbcc, 0xccbbaa));
        let (is, light) = (Wore::now(), look());
        assert!(was != is && dark != light);
        assert_eq!(was.on(look), dark);
        assert_eq!(was.on(|| is.on(look)), light, "one in the other");
        assert_eq!((look(), Wore::now()), (light, is), "and after it");
        // (In the tests each thread has its own: what is worn there is not this one's either way.)
        assert_eq!(was.on(|| std::thread::spawn(|| ASIDE.get().is_none()).join().unwrap()), true);
    }

    #[test]
    fn firefox_palette_has_both_modes_and_keeps_the_theme() {
        let before = current();
        let css = firefox_palette();
        assert_eq!(current(), before);
        assert!(css.contains("@-moz-document url-prefix(\"chrome:\"), url-prefix(\"about:\")"));
        let (dark, light) = css.split_once("@media (prefers-color-scheme: light)").unwrap();
        assert!(dark.contains("--nf-bg: #171717;") || dark.contains("--nf-bg: #16181d;"));
        assert!(light.contains("--nf-bg: #ffffff;"));
        for name in ["fg", "muted", "surface", "surface-hi", "surface-br", "accent", "accent-fg", "accent-soft", "red"] {
            assert_eq!(css.matches(&format!("--nf-{name}:")).count(), 2, "{name}");
        }
    }

    /// `scripts/dev/cargo-prueba test -- --ignored firefox_palette_samples`: the palettes for
    /// trying userChrome in a throwaway Firefox (target/firefox/*.css).
    #[test]
    #[ignore]
    fn firefox_palette_samples() {
        let out = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("target/firefox");
        std::fs::create_dir_all(&out).unwrap();
        for (style, accent) in [(ColorStyle::Aylur, "mono"), (ColorStyle::Midnight, "mono"), (ColorStyle::Aylur, "orange")] {
            set_style(style);
            set_accent(accent);
            let name = format!("{}-{accent}.css", style.as_str());
            std::fs::write(out.join(name), firefox_palette()).unwrap();
        }
        set_style(ColorStyle::Aylur);
        set_accent("mono");
    }

    /// What the notch paints with each palette, in both themes; the first one
    /// is as it was before there were others.
    #[test]
    fn the_notch_wears_its_palette() {
        let seen = || [nk::bg(), nk::pane(), nk::common(), nk::common_hover(), nk::line(), nk::text(), nk::text2(), nk::text3(), nk::on_accent(), nk::red()];
        for (palette, theme, want) in [
            (Palette::Nosbar, Theme::Dark, [0x000000, 0x161718, 0x242528, 0x323438, 0x2a2b2f, 0xdce2ec, 0x8a94b0, 0x5a6178, 0x08111f, 0xff5470]),
            (Palette::Nosbar, Theme::Light, [0xffffff, 0xeff1f4, 0xe0e3e9, 0xd2d6de, 0xd5d9e0, 0x17191d, 0x555d73, 0x636c81, 0xffffff, 0xb41a3b]),
            (Palette::Midnight, Theme::Dark, [0x16181d, 0x1c1f26, 0x23272f, 0x2b303b, 0x2b303b, 0xedf0f8, 0x8b98b1, 0x7a869f, 0x16181d, 0xda7d9b]),
            (Palette::Midnight, Theme::Light, [0xfbfcfd, 0xf3f5f9, 0xe8ebf1, 0xdce0e7, 0xdadde3, 0x161b26, 0x535c6d, 0x677183, 0xffffff, 0xb21f41]),
        ] {
            scoped_palette(Some(palette));
            for style in [ColorStyle::Aylur, ColorStyle::Midnight, ColorStyle::Pildora, ColorStyle::Nosbar] {
                scoped(Some((theme, style)));
                assert_eq!(seen(), want.map(Color::hex), "{palette:?} {theme:?} {style:?}");
                // Ajustes, whatever the side bar is.
                in_notch_look(true, || assert_eq!((bg(), widget_bg(), fg(), muted()), (nk::bg(), nk::pane(), nk::text(), nk::text2())));
            }
        }
        scoped(None);
        scoped_palette(None);
    }

    /// A side bar of the older styles goes with Midnight in light too; as a
    /// style of its own it is only dark, as it was.
    #[test]
    fn the_older_bars_wear_midnight_too() {
        let with = |palette, theme, style| {
            scoped_palette(Some(palette));
            scoped(Some((theme, style)));
            (bg(), fg())
        };
        let (dark, light) = ((Color::hex(0x16181d), Color::hex(0xedf0f8)), (Color::hex(0xfbfcfd), Color::hex(0x161b26)));
        for style in [ColorStyle::Aylur, ColorStyle::Midnight, ColorStyle::Pildora] {
            assert_eq!(with(Palette::Midnight, Theme::Dark, style), dark, "{style:?}");
            assert_eq!(with(Palette::Midnight, Theme::Light, style), light, "{style:?}");
        }
        assert_eq!(with(Palette::Nosbar, Theme::Dark, ColorStyle::Midnight), dark);
        assert_eq!(with(Palette::Nosbar, Theme::Light, ColorStyle::Midnight), with(Palette::Nosbar, Theme::Light, ColorStyle::Aylur));
        assert_eq!(with(Palette::Nosbar, Theme::Dark, ColorStyle::Pildora).0, Color::hex(0x1c1c21));
        scoped(None);
        scoped_palette(None);
    }

    #[test]
    fn theme_values_and_toggle() {
        assert_eq!(Theme::default(), Theme::Dark);
        for theme in [Theme::Dark, Theme::Light] {
            assert_eq!(Theme::parse(theme.as_str()), Some(theme));
            assert_eq!(theme.toggled().toggled(), theme);
            assert_ne!(theme.toggled(), theme);
        }
        assert_eq!(Theme::parse("toggle"), None);
        assert_eq!(Theme::parse("invalid"), None);
    }

    #[test]
    fn light_text_contrast_and_dark_identity() {
        for c in [
            0xf66151, 0x57e389, 0x62a0ea, 0xf6d32d, 0xc061cb, 0x5bc8af, 0xffa348, 0x1f1f1f,
        ] {
            for alpha in [0.1, 0.3, 0.5, 0.7, 1.0] {
                let color = Color::hex(c).alpha(alpha);
                assert_eq!(readable_text_for(Theme::Dark, color), color);
                let text = readable_text_for(Theme::Light, color);
                assert!(contrast(text, Color::hex(0xcfcfcf)) >= 4.5);
                assert!(contrast(text, Color::hex(0xffffff)) >= 4.5);
            }
        }
        assert_eq!(
            readable_text_for(Theme::Light, Color::TRANSPARENT),
            Color::TRANSPARENT
        );
    }

    #[test]
    fn text_reads_on_every_accent_of_the_notch() {
        let reads = |(dark, light): (u32, u32), what: &str| {
            for (bg, text) in [(dark, ON_NOTCH_ACCENT.0), (light, ON_NOTCH_ACCENT.1)] {
                let c = contrast(Color::hex(bg), Color::hex(text));
                assert!(c >= 4.5, "{what}: {bg:06x} {c:.2}");
            }
        };
        for name in crate::settings::NOTCH_ACCENTS {
            match notch_palette(name) {
                Some(pair) => reads(pair, name),
                None => assert!(["system", "wallpaper"].contains(name)),
            }
        }
        // Any wallpaper's color, down to a dull or a very dark one.
        for h in 0..24u32 {
            for (lo, hi) in [(0u8, 255u8), (90, 130), (5, 40), (200, 250)] {
                let f = |shift: u32| {
                    let k = ((h + shift) % 24) as f32 / 24.0;
                    lo + ((k * 6.0 - 3.0).abs() - 1.0).clamp(0.0, 1.0).mul_add(f32::from(hi - lo), 0.0) as u8
                };
                let rgb = [f(0), f(16), f(8)];
                reads(notch_tuned(rgb), &format!("{rgb:?}"));
            }
        }
    }

    #[test]
    fn a_tuned_color_keeps_its_hue() {
        for rgb in [0x8a3324u32, 0x1d6b4f, 0x24508a, 0x7a2f8f] {
            let b = |v: u32| [(v >> 16) as u8, (v >> 8) as u8, v as u8];
            let hue = |v: u32| crate::services::dominant::hsv(b(v)).0;
            let (dark, light) = notch_tuned(b(rgb));
            for c in [dark, light] {
                let d = (hue(c) - hue(rgb)).abs();
                assert!(d.min(360.0 - d) < 3.0, "{rgb:06x} {c:06x}");
            }
        }
    }
}
