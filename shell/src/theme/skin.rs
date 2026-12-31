//! A theme as data: what `notch.palette` names. The ones the shell comes with and
//! the ones a person makes are the same thing, and any of them can be written as
//! the file of the others (`~/.config/nosbar/themes/<name>.toml`):
//!
//! ```toml
//! version = 1
//! name = "Selva"
//!
//! [dark]
//! background = "#10141a"
//! accent = "#7cc4a1"
//! ```
//!
//! That is a whole theme: `derive` works out the rest of the dark side, and the
//! light side from the dark one. Any role of `Role` can be said too, by its name.

use super::palette::{Pair, Palette, Tones};
use crate::settings::{parse_hex, tr};
use std::collections::BTreeMap;
use std::fmt::Write;

pub const VERSION: i64 = 1;
/// Accents a theme can have.
pub const ACCENTS: usize = 6;

/// Where a color of a theme has to be read, or what it has to be.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// Things go on it.
    Surface,
    /// It is read, on every surface up to the one under the pointer.
    Read,
    /// It is read on `raised` too.
    Raised,
    /// What is off or empty: on the window and on a card.
    Off,
    /// The knob of a switch, on its track.
    Knob,
    /// On the accents.
    OnAccent,
    /// Lines, tracks, dots: seen, not read.
    Seen,
}

macro_rules! roles {
    ($($role:ident $field:ident $kind:ident tr($es:literal, $en:literal),)*) => {
        /// The colors of `Tones` a theme can say one by one. The window's is its
        /// background.
        #[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
        pub enum Role { $($role,)* }

        impl Role {
            pub const ALL: &'static [Self] = &[$(Self::$role,)*];
            /// Its name in the file.
            pub fn key(self) -> &'static str {
                match self { $(Self::$role => stringify!($field),)* }
            }
            pub fn kind(self) -> Kind {
                match self { $(Self::$role => Kind::$kind,)* }
            }
            pub fn title(self) -> &'static str {
                match self { $(Self::$role => tr($es, $en),)* }
            }
            pub fn of(self, t: &Tones) -> Pair {
                match self { $(Self::$role => t.$field,)* }
            }
            /// On glass what is said of it is the color of a veil.
            pub fn is_veil(self) -> bool {
                matches!(self, Self::Pane | Self::Common | Self::CommonHover | Self::Raised | Self::Line | Self::Track | Self::TrackLow | Self::TrackLowOver)
            }
            pub(super) fn put(self, t: &mut Tones, light: bool, rgb: u32) {
                let pair = match self { $(Self::$role => &mut t.$field,)* };
                if light { pair.1 = rgb } else { pair.0 = rgb }
            }
        }
    };
}

roles! {
    Pane pane Surface tr("Tarjeta", "Card"),
    Common common Surface tr("Botón", "Button"),
    CommonHover common_hover Surface tr("Botón bajo el puntero", "Button, hovered"),
    Raised raised Surface tr("Botón principal", "Main button"),
    KeyFace key_face Surface tr("Tecla", "Key"),
    Text text Raised tr("Texto", "Text"),
    Text2 text2 Read tr("Texto secundario", "Secondary text"),
    Text3 text3 Off tr("Texto apagado", "Text, off"),
    Dim dim Read tr("Texto de los menús", "Menu text"),
    DimRaised dim_raised Raised tr("Glifos", "Glyphs"),
    OnAccent on_accent OnAccent tr("Texto sobre el acento", "Text on accent"),
    Line line Seen tr("Líneas", "Lines"),
    Dots dots Seen tr("Puntos", "Dots"),
    Track track Seen tr("Interruptor", "Switch"),
    Knob knob Knob tr("Perilla", "Knob"),
    TrackLow track_low Seen tr("Interruptor (Ajustes)", "Switch (Settings)"),
    TrackLowOver track_low_over Seen tr("El mismo, puntero", "The same, hovered"),
    KnobLow knob_low Knob tr("Perilla (Ajustes)", "Knob (Settings)"),
    KeyEdge key_edge Seen tr("Canto de la tecla", "Key edge"),
    Danger danger Raised tr("Borrar", "Delete"),
    Red red Read tr("Rojo", "Red"),
    Orange orange Read tr("Naranja", "Orange"),
    Yellow yellow Read tr("Amarillo", "Yellow"),
    Green green Read tr("Verde", "Green"),
    Teal teal Read tr("Turquesa", "Teal"),
    Blue blue Read tr("Azul", "Blue"),
    Sky sky Read tr("Celeste", "Sky"),
    Violet violet Read tr("Violeta", "Violet"),
    Pink pink Read tr("Rosa", "Pink"),
    Peach peach Read tr("Durazno", "Peach"),
}

/// The dark or the light half of a theme, as it was asked for.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Side {
    /// The window's. None: from the other half.
    pub background: Option<u32>,
    /// The first is the one in use unless `notch.palette_accent` says another.
    /// None in either half: `notch.accent` rules, as in the theme of the shell.
    pub accents: Vec<u32>,
    /// How much of the accent is left when it is only a tint.
    pub soft: Option<f32>,
    /// The ones said one by one.
    pub roles: BTreeMap<Role, u32>,
}

impl Side {
    fn is_empty(&self) -> bool {
        *self == Self::default()
    }
}

/// Which halves it has. One with one half looks the same in dark and in light.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Modes {
    #[default]
    Both,
    Dark,
    Light,
}
impl Modes {
    const NAMES: [(&'static str, Self); 3] = [("both", Self::Both), ("dark", Self::Dark), ("light", Self::Light)];
}

/// Times what the shell has: 1.0 is as it is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shape {
    /// Every corner. 0.0: square.
    pub radius: f32,
    /// How thick the lines around things are. 0.0: none.
    pub border: f32,
    /// How dark the shadow of what floats is. 0.0: none.
    pub shadow: f32,
}
impl Default for Shape {
    fn default() -> Self {
        Self { radius: 1.0, border: 1.0, shadow: 1.0 }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Material {
    /// Its color, and nothing behind it.
    #[default]
    Solid,
    /// What is behind shows through it.
    Glass,
}
impl Material {
    const NAMES: [(&'static str, Self); 2] = [("solid", Self::Solid), ("glass", Self::Glass)];
}

/// `Surface::smoke` of the shell's own glass: the one number that says which of the two darks
/// it is, and which of the two lights.
pub const SMOKE: f32 = 1.0;

/// What the surfaces are made of: the panes (`kit::surface`), and what is on them. A
/// solid one uses none of the numbers.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Surface {
    pub material: Material,
    /// How much of what is behind comes through: 1.0 all of it, a clear lens; the shell's own
    /// is a fifth of the way from there to 0.6, where nothing passes `veil::BODY`; and from
    /// there down it goes on from that.
    pub opacity: f32,
    /// How much there is of what is on the window (cards, buttons, lines) over it,
    /// 0..=1: they are veils.
    pub veil: f32,
    /// How blurred what is behind is: the sigma, in logical pixels.
    pub blur: f32,
    /// How much of the accent there is in the light that comes through, 0..=1.
    pub tint: f32,
    /// How bright the light on its edge is, 1.0 the shell's.
    pub highlight: f32,
    /// How smoked the glass of the dark is, 0..=1. 0: over something light the pane is a gray in
    /// the middle, with dark ink. 1: it takes the light away until a light ink reads over a light
    /// wallpaper, and what is behind is still seen. In light the same, the other way round (milk):
    /// 0, over something dark it is a gray in the middle, with light ink; 1, it is never too dark
    /// for a dark one.
    pub smoke: f32,
}
impl Surface {
    /// The shell's own glass.
    pub const GLASS: Self = Self { material: Material::Glass, opacity: 0.92, veil: 1.0, blur: 3.0, tint: 0.0, highlight: 1.0, smoke: SMOKE };
    /// Last night's: nothing of what is behind passes `veil::BODY`.
    const FROSTED: (f32, f32) = (0.6, 12.0);
    /// How clear it is, from the frosted one (0) to a lens that hides nothing (1): the one
    /// number of a glass that a person moves.
    pub fn clear(&self) -> f32 {
        ((self.opacity - Self::FROSTED.0) / (1.0 - Self::FROSTED.0)).clamp(0.0, 1.0)
    }
    /// With its frost, that goes with it: by the shell's own, a fifth of the way from the lens.
    pub fn set_clear(&mut self, v: f32) {
        let (v, own) = (v.clamp(0.0, 1.0), Self::GLASS.clear());
        let blur = if v > own { Self::GLASS.blur * (1.0 - v) / (1.0 - own) } else { Self::FROSTED.1 + (Self::GLASS.blur - Self::FROSTED.1) * v / own };
        // What a file says is short. (Past the shell's own each step is seen twice as much.)
        let steps = if v > own { 200.0 } else { 100.0 };
        self.opacity = ((Self::FROSTED.0 + (1.0 - Self::FROSTED.0) * v) * steps).round() / steps;
        self.blur = (blur * 2.0).round() / 2.0;
    }
    /// What the numbers can be: the frost, the ceiling and the light.
    pub const BLUR: (f32, f32) = (0.0, 40.0);
    pub const OPACITY: (f32, f32) = (0.2, 1.0);
    pub const HIGHLIGHT: (f32, f32) = (0.0, 1.5);
}
impl Default for Surface {
    /// Solid; and with only its material said, the glass of the shell.
    fn default() -> Self {
        Self { material: Material::Solid, ..Self::GLASS }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Easing {
    /// The shell's own curves.
    #[default]
    Standard,
    /// It goes a little past where it stops, and comes back.
    Spring,
    /// It arrives slowly, with no hurry at the start.
    Gentle,
}
impl Easing {
    const NAMES: [(&'static str, Self); 3] = [("standard", Self::Standard), ("spring", Self::Spring), ("gentle", Self::Gentle)];
}

/// How things move.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Motion {
    /// Times what everything takes: 2.0 is half as fast. Over `animations.speed`,
    /// and nothing where that says that nothing moves.
    pub duration: f32,
    pub easing: Easing,
}
impl Default for Motion {
    fn default() -> Self {
        Self { duration: 1.0, easing: Easing::Standard }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Skin {
    pub name: String,
    pub modes: Modes,
    pub dark: Side,
    pub light: Side,
    pub shape: Shape,
    pub surface: Surface,
    pub motion: Motion,
}

/// What is wrong with a file, and the line it is on (0: not of a line).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Broken {
    pub line: usize,
    pub why: Why,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Why {
    /// Neither `key = value`, nor `[section]`.
    Shape,
    Section(String),
    Key(String),
    Color(String),
    /// Not one of what the key takes.
    Value(String),
    /// No background and no accent in it.
    Empty,
    /// It could not be read.
    File(String),
}

impl std::fmt::Display for Broken {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if self.line > 0 {
            write!(f, "{} {}: ", tr("Línea", "Line"), self.line)?;
        }
        match &self.why {
            Why::Shape => write!(f, "{}", tr("falta «clave = valor»", "expected \"key = value\"")),
            Why::Section(s) => write!(f, "{} [{s}]", tr("no existe", "there is no")),
            Why::Key(k) => write!(f, "{} «{k}»", tr("no existe", "there is no")),
            Why::Color(v) => write!(f, "{v} {}", tr("no es un color", "is not a color")),
            Why::Value(v) => write!(f, "{v} {}", tr("no es válido", "is not valid")),
            Why::Empty => write!(f, "{}", tr("no tiene colores", "it has no colors")),
            Why::File(e) => write!(f, "{e}"),
        }
    }
}

pub fn hex(rgb: u32) -> String {
    format!("#{rgb:06x}")
}

fn of_name<T: Copy>(names: &[(&str, T)], v: &str) -> Option<T> {
    names.iter().find(|(n, _)| *n == v).map(|(_, t)| *t)
}
fn name_of<T: PartialEq>(names: &[(&'static str, T)], v: T) -> &'static str {
    names.iter().find(|(_, t)| *t == v).map_or("", |(n, _)| n)
}

/// `"text" # comment` without what is after it, and unquoted if it had quotes.
fn value(raw: &str) -> Option<String> {
    let raw = raw.trim();
    let Some(rest) = raw.strip_prefix('"') else {
        let bare = raw.split('#').next().unwrap_or("").trim();
        return (!bare.is_empty()).then(|| bare.to_owned());
    };
    let (mut out, mut chars) = (String::new(), rest.chars());
    loop {
        match chars.next()? {
            '\\' => out.push(chars.next()?),
            '"' => break,
            c => out.push(c),
        }
    }
    let after = chars.as_str().trim_start();
    (after.is_empty() || after.starts_with('#')).then_some(out)
}

impl Skin {
    pub fn side(&self, light: bool) -> &Side {
        if light { &self.light } else { &self.dark }
    }
    pub fn side_mut(&mut self, light: bool) -> &mut Side {
        if light { &mut self.light } else { &mut self.dark }
    }

    /// One of the shell's, said color by color.
    pub fn of(palette: Palette) -> Self {
        let t = palette.plain();
        let side = |light: bool| {
            let of = |p: Pair| if light { p.1 } else { p.0 };
            Side {
                background: Some(of(t.bg)),
                accents: t.accents.iter().map(|h| of(h.color)).collect(),
                soft: Some(if light { t.soft.1 } else { t.soft.0 }),
                // The ones of glass are veils, which the hue of its background makes.
                roles: Role::ALL.iter().filter(|r| palette != Palette::Glass || !r.is_veil()).map(|r| (*r, of(r.of(&t)))).collect(),
            }
        };
        let surface = if palette == Palette::Glass { Surface::GLASS } else { Surface::default() };
        Self { name: palette.label(), dark: side(false), light: side(true), surface, ..Self::default() }
    }

    /// What there is in a file.
    pub fn parse(text: &str) -> Result<Self, Broken> {
        let mut skin = Self::default();
        let mut section = String::new();
        // One of a newer nosbar can have what this one does not know.
        let mut newer = false;
        for (i, raw) in text.lines().enumerate() {
            let broken = |why| Broken { line: i + 1, why };
            let line = raw.trim().trim_start_matches('\u{feff}');
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            if let Some(name) = line.strip_prefix('[') {
                let name = name.split(']').next().filter(|_| line.contains(']')).ok_or_else(|| broken(Why::Shape))?;
                section = name.trim().to_owned();
                if !["dark", "light", "shape", "surface", "motion"].contains(&section.as_str()) && !newer {
                    return Err(broken(Why::Section(section)));
                }
                continue;
            }
            let (key, v) = line.split_once('=').ok_or_else(|| broken(Why::Shape))?;
            let (key, v) = (key.trim(), value(v).ok_or_else(|| broken(Why::Shape))?);
            if section.is_empty() && key == "version" {
                newer = v.parse::<i64>().map_err(|_| broken(Why::Value(v)))? > VERSION;
                continue;
            }
            match skin.take(&section, key, v) {
                Err(Why::Key(_) | Why::Value(_)) if newer => {}
                done => done.map_err(broken)?,
            }
        }
        if skin.dark.is_empty() && skin.light.is_empty() {
            return Err(Broken { line: 0, why: Why::Empty });
        }
        Ok(skin)
    }

    fn take(&mut self, section: &str, key: &str, v: String) -> Result<(), Why> {
        let number = |to: std::ops::RangeInclusive<f32>| v.parse::<f32>().ok().filter(|n| to.contains(n)).ok_or_else(|| Why::Value(v.clone()));
        let color = |s: &str| parse_hex(s.trim()).ok_or_else(|| Why::Color(s.trim().to_owned()));
        let unknown = || Why::Key(key.to_owned());
        match section {
            "" => match key {
                "name" => self.name = clean_name(&v),
                "modes" => self.modes = of_name(&Modes::NAMES, &v).ok_or(Why::Value(v))?,
                _ => return Err(unknown()),
            },
            "dark" | "light" => {
                let side = self.side_mut(section == "light");
                match key {
                    "background" => side.background = Some(color(&v)?),
                    "accent" => {
                        let all = v.split(',').map(color).collect::<Result<Vec<_>, _>>()?;
                        side.accents = if all.len() <= ACCENTS { all } else { return Err(Why::Value(v)) };
                    }
                    "soft" => side.soft = Some(number(0.0..=0.5)?),
                    _ => {
                        let role = Role::ALL.iter().find(|r| r.key() == key).ok_or_else(unknown)?;
                        side.roles.insert(*role, color(&v)?);
                    }
                }
            }
            "shape" => match key {
                "radius" => self.shape.radius = number(0.0..=2.0)?,
                "border" => self.shape.border = number(0.0..=3.0)?,
                "shadow" => self.shape.shadow = number(0.0..=2.0)?,
                _ => return Err(unknown()),
            },
            "surface" => match key {
                "material" => self.surface.material = of_name(&Material::NAMES, &v).ok_or(Why::Value(v))?,
                "opacity" => self.surface.opacity = number(0.0..=1.0)?,
                "veil" => self.surface.veil = number(0.0..=1.0)?,
                "blur" => self.surface.blur = number(0.0..=64.0)?,
                "tint" => self.surface.tint = number(0.0..=1.0)?,
                "highlight" => self.surface.highlight = number(0.0..=2.0)?,
                "smoke" => self.surface.smoke = number(0.0..=1.0)?,
                _ => return Err(unknown()),
            },
            "motion" => match key {
                "duration" => self.motion.duration = number(0.25..=4.0)?,
                "easing" => self.motion.easing = of_name(&Easing::NAMES, &v).ok_or(Why::Value(v))?,
                _ => return Err(unknown()),
            },
            _ => {}
        }
        Ok(())
    }

    /// The file: only what is not as in any other, and all the numbers of a glass.
    pub fn to_toml(&self) -> String {
        let mut out = format!("version = {VERSION}\nname = \"{}\"\n", self.name.replace('\\', "\\\\").replace('"', "\\\""));
        if self.modes != Modes::Both {
            let _ = writeln!(out, "modes = \"{}\"", name_of(&Modes::NAMES, self.modes));
        }
        for (name, side) in [("dark", &self.dark), ("light", &self.light)] {
            if side.is_empty() {
                continue;
            }
            let _ = writeln!(out, "\n[{name}]");
            if let Some(c) = side.background {
                let _ = writeln!(out, "background = \"{}\"", hex(c));
            }
            if !side.accents.is_empty() {
                let _ = writeln!(out, "accent = \"{}\"", side.accents.iter().map(|c| hex(*c)).collect::<Vec<_>>().join(", "));
            }
            if let Some(v) = side.soft {
                let _ = writeln!(out, "soft = {v}");
            }
            for (role, c) in &side.roles {
                let _ = writeln!(out, "{} = \"{}\"", role.key(), hex(*c));
            }
        }
        let mut section = |name: &str, lines: Vec<(&str, String, bool)>| {
            let lines: String = lines.into_iter().filter(|l| l.2).map(|(k, v, _)| format!("{k} = {v}\n")).collect();
            if !lines.is_empty() {
                let _ = write!(out, "\n[{name}]\n{lines}");
            }
        };
        let (a, b) = (self.shape, Shape::default());
        section("shape", vec![("radius", a.radius.to_string(), a.radius != b.radius), ("border", a.border.to_string(), a.border != b.border), ("shadow", a.shadow.to_string(), a.shadow != b.shadow)]);
        // Of a glass, all of it: what is not in a file is as the shell's own, and that one is
        // another with each nosbar. A glass that somebody chose stays as it was chosen.
        let (a, b) = (self.surface, Surface::default());
        let all = a.material == Material::Glass;
        section(
            "surface",
            vec![
                ("material", format!("\"{}\"", name_of(&Material::NAMES, a.material)), a.material != b.material),
                ("opacity", a.opacity.to_string(), all || a.opacity != b.opacity),
                ("veil", a.veil.to_string(), all || a.veil != b.veil),
                ("blur", a.blur.to_string(), all || a.blur != b.blur),
                ("tint", a.tint.to_string(), all || a.tint != b.tint),
                ("highlight", a.highlight.to_string(), all || a.highlight != b.highlight),
                ("smoke", a.smoke.to_string(), all || a.smoke != b.smoke),
            ],
        );
        let (a, b) = (self.motion, Motion::default());
        section("motion", vec![("duration", a.duration.to_string(), a.duration != b.duration), ("easing", format!("\"{}\"", name_of(&Easing::NAMES, a.easing)), a.easing != b.easing)]);
        out
    }
}

/// A name on one line and no longer than its card.
pub fn clean_name(name: &str) -> String {
    let name: String = name.chars().filter(|c| !c.is_control()).collect();
    name.trim().chars().take(32).collect::<String>().trim_end().to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_goes_and_comes_back() {
        let mut s = Skin { name: "Selva \"de\" noche \\ día".into(), modes: Modes::Dark, ..Skin::default() };
        s.dark = Side { background: Some(0x10141a), accents: vec![0x7cc4a1, 0xe0a35c], soft: Some(0.3), roles: [(Role::Text, 0xf0f0f0), (Role::Peach, 0xffb454)].into() };
        s.shape.radius = 0.5;
        s.surface = Surface { material: Material::Glass, opacity: 0.6, veil: 0.2, blur: 24.0, tint: 0.1, highlight: 0.4, smoke: 0.5 };
        s.motion = Motion { duration: 1.25, easing: Easing::Spring };
        assert_eq!(Skin::parse(&s.to_toml()), Ok(s.clone()));
        for p in Palette::ALL {
            let s = Skin::of(*p);
            assert_eq!(Skin::parse(&s.to_toml()), Ok(s), "{p:?}");
        }
        // The least there can be, as somebody would write it.
        let least = Skin::parse("# mine\nname = \"A\"\n[dark] # night\nbackground = \"#101010\" # black\naccent=\"#ff0000\"").unwrap();
        assert_eq!((least.dark.background, &least.dark.accents[..], least.light.is_empty()), (Some(0x101010), &[0xff0000][..], true));
    }

    #[test]
    fn a_broken_one_says_where() {
        let line = |text: &str| Skin::parse(text).map_err(|b| (b.line, b.why)).unwrap_err();
        assert_eq!(line("name = \"A\"\n\n[dark]\nbackground = \"#12\""), (4, Why::Color("#12".into())));
        assert_eq!(line("[dark]\naccent = \"#112233, red\""), (2, Why::Color("red".into())));
        assert_eq!(line("[dark]\ntexto = \"#ffffff\""), (2, Why::Key("texto".into())));
        assert_eq!(line("name = \"A\"\n[noche]"), (2, Why::Section("noche".into())));
        assert_eq!(line("name = \"A\"\nnada"), (2, Why::Shape));
        assert_eq!(line("name = \"A"), (1, Why::Shape));
        assert_eq!(line("[dark]\nbackground = \"#101010\"\n[motion]\nduration = 90"), (4, Why::Value("90".into())));
        assert_eq!(line("name = \"A\"").0, 0);
        assert_eq!(line("").1, Why::Empty);
        // Bytes of anything do not stop it.
        for text in ["\u{0}\u{1}=", "[", "]", "=", "= =", "[dark", "a = \"\\", "\u{feff}[dark]\nbackground = \"#101010\""] {
            let _ = Skin::parse(text);
        }
    }

    /// What a later version writes and this one does not know is left out.
    #[test]
    fn one_of_a_newer_version_is_read_as_far_as_it_goes() {
        let text = "version = 9\nname = \"A\"\nglow = 3\n[dark]\nbackground = \"#101010\"\nhalo = \"#ffffff\"\n[surface]\nmaterial = \"water\"\n[sound]\nclick = 1";
        let s = Skin::parse(text).unwrap();
        assert_eq!((s.dark.background, s.surface), (Some(0x101010), Surface::default()));
        assert!(Skin::parse(&text.replace("version = 9", "version = 1")).is_err());
    }
}
