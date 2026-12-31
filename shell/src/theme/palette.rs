//! The palettes of the notch's look (`notch.palette`): what every color of
//! `views::notch::kit` is, in dark and in light. The two of the shell are here,
//! color by color; the ones a person makes are files (`store`), worked out from
//! what they say (`derive`). All of them can be said as a `Skin`.

use super::store;
use crate::ui::Color;
use std::borrow::Cow;
use std::sync::{Arc, LazyLock};

/// A color in the dark theme and in the light one, 0xrrggbb.
pub type Pair = (u32, u32);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Palette {
    #[default]
    Nosbar,
    Midnight,
    /// The first one's hues on glass (`veil`).
    Glass,
    /// One of a file: its place in `store`, for as long as the shell runs.
    Own(u8),
}

impl Palette {
    /// The shell's.
    pub const ALL: &'static [Self] = &[Self::Nosbar, Self::Midnight, Self::Glass];
    /// `notch.palette`, in the order of `ALL`.
    pub const NAMES: &'static [&'static str] = &["nosbar", "midnight", "glass"];

    /// None: there is no theme of that name, or its file is broken.
    pub fn parse(value: &str) -> Option<Self> {
        match Self::NAMES.iter().position(|n| *n == value) {
            Some(i) => Some(Self::ALL[i]),
            None => store::find(value),
        }
    }
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Nosbar => Self::NAMES[0],
            Self::Midnight => Self::NAMES[1],
            Self::Glass => Self::NAMES[2],
            Self::Own(i) => store::slug(i),
        }
    }
    /// Its name for a person.
    pub fn label(self) -> String {
        match self {
            Self::Nosbar => "Nosbar".into(),
            Self::Midnight => "Midnight".into(),
            Self::Glass => crate::settings::tr("Vidrio", "Glass").into(),
            Self::Own(i) => store::name(i),
        }
    }
    /// As a number, for what keeps it (`theme::set_palette`), and back.
    pub(super) fn code(self) -> u16 {
        match self {
            Self::Nosbar => 0,
            Self::Midnight => 1,
            Self::Glass => 2,
            Self::Own(i) => 3 + u16::from(i),
        }
    }
    pub(super) fn of_code(code: u16) -> Self {
        match code {
            0 => Self::Nosbar,
            1 => Self::Midnight,
            2 => Self::Glass,
            n => Self::Own((n - 3) as u8),
        }
    }

    /// `f` of the ones of now, without keeping them: with more contrast it is
    /// another table.
    pub(super) fn with<R>(self, f: impl FnOnce(&Tones) -> R) -> R {
        match (self, super::contrasted()) {
            (Self::Nosbar, false) => f(&NOSBAR),
            (Self::Midnight, false) => f(&MIDNIGHT),
            (Self::Glass, false) => f(&GLASS),
            (Self::Own(i), sharp) => store::with(i, |t| f(if sharp { t.sharp() } else { t.tones() })),
            (_, true) => f(&self.tones()),
        }
    }
    /// The ones of now.
    pub fn tones(self) -> Arc<Tones> {
        if !super::contrasted() {
            return self.plain();
        }
        static SHARP: LazyLock<[Arc<Tones>; 2]> = LazyLock::new(|| [Arc::new(sharper(&NOSBAR, &SHARP_NOSBAR)), Arc::new(sharper(&MIDNIGHT, &SHARP_MIDNIGHT))]);
        match self {
            Self::Nosbar => SHARP[0].clone(),
            Self::Midnight => SHARP[1].clone(),
            // Black and white, with their edges: it is not glass any more.
            Self::Glass => SHARP[0].clone(),
            Self::Own(i) => store::with(i, |t| t.sharp().clone()),
        }
    }
    /// The same, whatever the contrast is.
    pub(super) fn plain(self) -> Arc<Tones> {
        static PLAIN: LazyLock<[Arc<Tones>; 3]> = LazyLock::new(|| [Arc::new(NOSBAR.clone()), Arc::new(MIDNIGHT.clone()), Arc::new(GLASS.clone())]);
        match self {
            Self::Nosbar => PLAIN[0].clone(),
            Self::Midnight => PLAIN[1].clone(),
            Self::Glass => PLAIN[2].clone(),
            Self::Own(i) => store::with(i, |t| t.tones().clone()),
        }
    }
    /// Its own accent of that name, or the first of them. None: it has none,
    /// and `notch.accent` rules.
    pub fn hue(self, name: &str) -> Option<Hue> {
        self.with(|t| t.accents.iter().find(|h| h.name == name).or(t.accents.first()).copied())
    }
}

/// One of a palette's own accents, and the nearest of GNOME's nine.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Hue {
    pub name: &'static str,
    pub gnome: &'static str,
    pub color: Pair,
    /// Text and icons on it.
    pub on: Pair,
}
impl Hue {
    /// The names of the ones of a file, which has none for them.
    pub const ORDER: [&'static str; super::skin::ACCENTS] = ["first", "second", "third", "fourth", "fifth", "sixth"];
}

#[derive(Clone, Debug, PartialEq)]
pub struct Tones {
    /// The notch, the bar's pills, popups and windows.
    pub bg: Pair,
    /// A card on `bg`; a button or a row on it, and under the pointer.
    pub pane: Pair,
    pub common: Pair,
    pub common_hover: Pair,
    /// The menus' own (`notch::pieces`; docs: the tokens of their design).
    /// `raised` is over `common`: a button under the pointer, the main one of
    /// some, what a slider has done. `track` and `knob`: a switch that is off.
    /// The ones of Ajustes and the editors (`kit::switch`) say less in the
    /// dark; on paper a track as pale as a button is lost, and a knob as black
    /// as the text is the first thing that is seen.
    pub raised: Pair,
    pub track: Pair,
    pub knob: Pair,
    pub track_low: Pair,
    pub track_low_over: Pair,
    pub knob_low: Pair,
    /// Their secondary text; the same, and the glyphs, on `raised`; dots and
    /// the bar of a scroll, which are never text; and what an action that ends
    /// or deletes says.
    pub dim: Pair,
    pub dim_raised: Pair,
    pub dots: Pair,
    pub danger: Pair,
    /// Outlines, separators and empty tracks.
    pub line: Pair,
    /// Text, secondary text, and what is off or empty.
    pub text: Pair,
    pub text2: Pair,
    pub text3: Pair,
    /// Its accents, the first one unless another is chosen
    /// (`notch.palette_accent`). None: `notch.accent`, any of its own.
    pub accents: Cow<'static, [Hue]>,
    /// Text and icons on the accent.
    pub on_accent: Pair,
    /// How much of the accent is left when it is only a tint.
    pub soft: (f32, f32),
    pub red: Pair,
    pub orange: Pair,
    pub yellow: Pair,
    pub green: Pair,
    pub teal: Pair,
    pub blue: Pair,
    pub sky: Pair,
    pub violet: Pair,
    pub pink: Pair,
    pub peach: Pair,
    /// A key of the keyboard, and its side under it.
    pub key_face: Pair,
    pub key_edge: Pair,
}

pub static NOSBAR: Tones = Tones {
    bg: (0x000000, 0xffffff),
    pane: (0x161718, 0xeff1f4),
    common: (0x242528, 0xe0e3e9),
    common_hover: (0x323438, 0xd2d6de),
    raised: (0x36383d, 0xcbd0da),
    track: (0x4a4d55, 0xaeb5c3),
    knob: (0xdce2ec, 0x454c60),
    track_low: (0x242528, 0xaeb5c3),
    track_low_over: (0x323438, 0x9fa7b7),
    knob_low: (0x8a94b0, 0x454c60),
    dim: (0x8f99b5, 0x555d73),
    dim_raised: (0xb4bcd0, 0x454c60),
    dots: (0x5a6178, 0x8c94a8),
    danger: (0xff9dae, 0xa5123a),
    line: (0x2a2b2f, 0xd5d9e0),
    text: (0xdce2ec, 0x17191d),
    text2: (0x8a94b0, 0x555d73),
    text3: (0x5a6178, 0x636c81),
    accents: Cow::Borrowed(&[]),
    on_accent: super::ON_NOTCH_ACCENT,
    soft: (0.22, 0.18),
    red: (0xff5470, 0xb41a3b),
    orange: (0xff8a3d, 0x9e3f00),
    yellow: (0xfde293, 0x775800),
    green: (0x86dfa5, 0x156b36),
    teal: (0x51e6e6, 0x096860),
    blue: (0x51a4e7, 0x1a5ab2),
    sky: (0x7dd3fc, 0x09628e),
    violet: (0xa78bfa, 0x6c3ec7),
    pink: (0xf497b1, 0xa72e52),
    peach: (0xffb454, 0xa33a06),
    key_face: (0x34373c, 0xffffff),
    key_edge: (0x090a0b, 0xb4bcca),
};

/// `--text-0`, which is `--bg-4`.
const ON_MIDNIGHT: Pair = (0x16181d, 0xffffff);

/// Midnight (refact0r/midnight-discord 2.1.1, `themes/midnight.theme.css`).
/// Dark is the theme's: `--bg-4..1`, `--text-1`, and the `-2` step of its
/// oklch hues (`-1` for `sky`). `text2` is `--text-3` two points lighter and
/// `text3` is `--text-4` fourteen points lighter: theirs don't read there.
/// The theme has no light side. Ours is made for it, with the same 220°
/// greys and the same hues, dark enough to read. Orange, peach, teal and
/// pink are in neither: same lightness and chroma, other hues.
pub static MIDNIGHT: Tones = Tones {
    bg: (0x16181d, 0xfbfcfd),
    pane: (0x1c1f26, 0xf3f5f9),
    common: (0x23272f, 0xe8ebf1),
    common_hover: (0x2b303b, 0xdce0e7),
    raised: (0x353c4a, 0xcfd5e0),
    track: (0x4a5365, 0xaeb7c7),
    knob: (0xedf0f8, 0x434b5a),
    track_low: (0x23272f, 0xaeb7c7),
    track_low_over: (0x2b303b, 0x9fa9bb),
    knob_low: (0x8b98b1, 0x434b5a),
    dim: (0x8b98b1, 0x535c6d),
    dim_raised: (0xb0bacd, 0x434b5a),
    dots: (0x596377, 0x8a94a6),
    danger: (0xefa3b9, 0xa01b3a),
    line: (0x2b303b, 0xdadde3),
    text: (0xedf0f8, 0x161b26),
    text2: (0x8b98b1, 0x535c6d),
    text3: (0x7a869f, 0x677183),
    accents: Cow::Borrowed(&[
        Hue { name: "blue", gnome: "teal", color: (0x46aec5, 0x006488), on: ON_MIDNIGHT },
        Hue { name: "purple", gnome: "purple", color: (0xb38bd2, 0x7f42a6), on: ON_MIDNIGHT },
        Hue { name: "green", gnome: "green", color: (0x4ab494, 0x036f4f), on: ON_MIDNIGHT },
        Hue { name: "yellow", gnome: "yellow", color: (0xc9ab56, 0x815c0a), on: ON_MIDNIGHT },
        Hue { name: "red", gnome: "pink", color: (0xda7d9b, 0xb21f41), on: ON_MIDNIGHT },
    ]),
    on_accent: ON_MIDNIGHT,
    soft: (0.15, 0.14),
    red: (0xda7d9b, 0xb21f41),
    orange: (0xeb9666, 0x9b4805),
    yellow: (0xc9ab56, 0x815c0a),
    green: (0x4ab494, 0x036f4f),
    teal: (0x43b2ac, 0x036c68),
    blue: (0x46aec5, 0x006488),
    sky: (0x58bed5, 0x006b8b),
    violet: (0xb38bd2, 0x7f42a6),
    pink: (0xe091be, 0xa13170),
    peach: (0xe5ab66, 0xa44408),
    key_face: (0x343a46, 0xffffff),
    key_edge: (0x0b0c0f, 0xb3bbc9),
};

/// `NOSBAR` on glass.
static GLASS: LazyLock<Tones> = LazyLock::new(|| super::veil::glazed(&NOSBAR));

/// More contrast (Ajustes → Accesibilidad): the surfaces of a palette closer to
/// its black or its paper, and what is read 7 to 1 on every one of them. The
/// hues are not here: each is its own, with as much white or black as that
/// takes (`sharper`).
pub(super) struct Sharp {
    pub surfaces: [Pair; 5],
    pub text: Pair,
    /// Secondary text, on any of them; and what is off, which says it with its
    /// lack of a box too.
    pub text2: Pair,
    pub text3: Pair,
    /// Its yellow, which with white in it could be a peach.
    pub yellow: Pair,
    /// 3 to 1 on all of them: outlines, separators, tracks, dots.
    pub line: Pair,
}

static SHARP_NOSBAR: Sharp = Sharp {
    surfaces: [(0x000000, 0xffffff), (0x0f1011, 0xf4f5f8), (0x1a1b1e, 0xe9ebf0), (0x26282c, 0xdee1e8), (0x2a2c31, 0xd9dce4)],
    text: (0xffffff, 0x000000),
    text2: (0xc8cedb, 0x30353f),
    text3: (0xaab1c0, 0x3e4553),
    yellow: NOSBAR.yellow,
    line: (0x7b8291, 0x6a7180),
};

static SHARP_MIDNIGHT: Sharp = Sharp {
    surfaces: [(0x0b0c0f, 0xffffff), (0x13151a, 0xf4f6fa), (0x1b1e25, 0xe8ebf1), (0x252932, 0xdde1e9), (0x2a2e38, 0xd8dde6)],
    text: (0xffffff, 0x000000),
    text2: (0xc4ccdb, 0x2e3441),
    text3: (0xa9b3c6, 0x3c4454),
    yellow: (0xe8dc72, 0x815c0a),
    line: (0x78839a, 0x687184),
};

/// `t` with the greys of `s` and its hues pushed until they read there.
pub(super) fn sharper(t: &Tones, s: &Sharp) -> Tones {
    let [bg, pane, common, common_hover, raised] = s.surfaces;
    let hex = |c: Color| u32::from(c.r) << 16 | u32::from(c.g) << 8 | u32::from(c.b);
    let read = |(dark, light): Pair| {
        let to = |c: u32, on: u32| hex(super::read_on(Color::hex(c), Color::hex(on), super::SHARP));
        (to(dark, raised.0), to(light, raised.1))
    };
    Tones {
        bg,
        pane,
        common,
        common_hover,
        raised,
        track: s.line,
        knob: (0xffffff, 0xffffff),
        track_low: s.line,
        track_low_over: s.line,
        knob_low: (0xffffff, 0xffffff),
        dim: s.text2,
        dim_raised: s.text2,
        dots: s.line,
        danger: read(t.danger),
        line: s.line,
        text: s.text,
        text2: s.text2,
        text3: s.text3,
        accents: t.accents.clone(),
        on_accent: (0x000000, 0xffffff),
        soft: t.soft,
        red: read(t.red),
        orange: read(t.orange),
        yellow: read(s.yellow),
        green: read(t.green),
        teal: read(t.teal),
        blue: read(t.blue),
        sky: read(t.sky),
        violet: read(t.violet),
        pink: read(t.pink),
        peach: read(t.peach),
        key_face: (0x26282c, 0xffffff),
        key_edge: (0x7b8291, 0x6a7180),
    }
}

/// The one of a pair for the theme of now.
pub fn of((dark, light): Pair) -> Color {
    Color::hex(if super::is_light() { light } else { dark })
}

/// How different two colors look: their distance in OKLab.
fn apart(a: Color, b: Color) -> f32 {
    let hex = |c: Color| u32::from(c.r) << 16 | u32::from(c.g) << 8 | u32::from(c.b);
    super::oklch::apart(hex(a), hex(b))
}

/// `soft_accent`, with less of the accent if `text` would not read on it: the
/// shell's own accents never need it, and any color can be one of a file's.
pub fn soft_accent_for(accent: Color, pane: Color, common: Color, raised: Color, text: Color) -> (Color, Color) {
    let (soft, over) = soft_accent(accent, pane, common, raised);
    let least = if super::contrasted() { super::SHARP } else { 4.5 };
    let reads = |k: f32| [soft, over].iter().all(|c| super::contrast(text, c.mix(pane, k)) >= least);
    let k = (0..20).map(|i| 1.0 - i as f32 * 0.05).find(|k| reads(*k)).unwrap_or(0.0);
    if k == 1.0 { (soft, over) } else { (soft.mix(pane, k), over.mix(pane, k)) }
}

/// The accent of something that is on, over `pane`, and the same under the
/// pointer: a fifth of the accent, and more of it for the ones with which it
/// would look like a button (`common`) or like one under the pointer
/// (`raised`), as a grey does, while its glyph can still be read on it. Where
/// that ends before it is told from them (light, a blue or a turquoise) it
/// gets more of its own hue, as light as it was.
pub fn soft_accent(accent: Color, pane: Color, common: Color, raised: Color) -> (Color, Color) {
    if super::contrasted() {
        // Its edge tells it (`pieces::dressed`); under its name there is
        // little of it, or the name would not read.
        return (accent.mix(pane, 0.14), accent.mix(pane, 0.2));
    }
    let of = |k: u8| accent.mix(pane, f32::from(k) / 100.0);
    let told = |c: Color| apart(c, common).min(apart(c, raised)) >= TOLD;
    let mut k = 20;
    while k < 40 && !told(of(k)) && super::contrast(accent, of(k + 1)) >= 3.0 {
        k += 1;
    }
    if told(of(k)) {
        return (of(k), of(k + 10));
    }
    // Its pure hue over white, down to where the glyph is lost too.
    let (low, high) = (accent.r.min(accent.g).min(accent.b), accent.r.max(accent.g).max(accent.b));
    let pure = |v: u8| (f32::from(v - low) * 255.0 / f32::from((high - low).max(1))).round() as u8;
    let pure = Color { r: pure(accent.r), g: pure(accent.g), b: pure(accent.b), a: accent.a };
    let tint = |k: u8| pure.mix(Color::hex(0xffffff), f32::from(k) / 100.0);
    let tint = (20..=60).rev().map(tint).find(|c| super::contrast(accent, *c) >= 3.0).unwrap_or(of(k));
    let soft = (0..=20).map(|i| tint.mix(of(k), i as f32 / 20.0)).find(|c| told(*c)).unwrap_or(of(k));
    (soft, accent.mix(soft, 0.1))
}
/// From here two colors side by side look like two (`apart`).
const TOLD: f32 = 0.045;

#[cfg(test)]
mod tests {
    use super::super::contrast;
    use super::*;

    fn sides(p: Pair) -> [Color; 2] {
        [Color::hex(p.0), Color::hex(p.1)]
    }
    /// The ones of ink. What the accent does on glass is in the tests of `veil`: there it is
    /// lifted until it reads, and what is on is a veil of it.
    fn of_ink() -> impl Iterator<Item = &'static Palette> {
        Palette::ALL.iter().filter(|p| **p != Palette::Glass)
    }

    #[test]
    fn own_accents_are_choices_of_the_setting() {
        for p in Palette::ALL {
            for h in p.tones().accents.iter() {
                assert!(crate::settings::PALETTE_ACCENTS.contains(&h.name), "{}", h.name);
                assert_eq!(p.hue(h.name).map(|h| h.color), Some(h.color));
            }
            assert_eq!(p.hue("other").map(|h| h.name), p.tones().accents.first().map(|h| h.name));
        }
        assert!(Palette::Nosbar.hue("blue").is_none());
    }

    #[test]
    fn names_go_both_ways() {
        assert_eq!(Palette::ALL.len(), Palette::NAMES.len());
        for (p, name) in Palette::ALL.iter().zip(Palette::NAMES) {
            assert_eq!((p.as_str(), Palette::parse(name)), (*name, Some(*p)));
        }
        assert_eq!((Palette::default(), Palette::parse("aylur")), (Palette::Nosbar, None));
    }

    /// The table of the design, dark and light. The blue and the turquoise of the light one
    /// have more of their hue: there they were as a button under the pointer.
    #[test]
    fn the_soft_accent_is_the_one_of_the_design() {
        let table: [(u32, u32, u32, u32); 11] = [
            (0xf75e7d, 0x43252c, 0xd11f42, 0xe9c5cf),
            (0xf7cf5a, 0x433c25, 0x946500, 0xdad1bc),
            (0x9cabc0, 0x40454c, 0x56657c, 0xbbc1cb),
            (0xe9ebef, 0x444647, 0x17191d, 0xbfc1c5),
            (0x60a5fa, 0x2b3f57, 0x2f6fe0, 0xbad0f8),
            (0x3fd0bd, 0x204541, 0x0b7d74, 0xa8d1d1),
            (0x6fd98f, 0x2a4232, 0x1a8042, 0xb5d2c4),
            (0xfb9f55, 0x483525, 0xbd5005, 0xe5d1c4),
            (0xff7385, 0x45292e, 0xd32046, 0xe9c5cf),
            (0xf490c4, 0x4e3543, 0xc2347e, 0xe4c2d6),
            (0xb79af7, 0x413a54, 0x7a4bd8, 0xcfc4ec),
        ];
        let n = &NOSBAR;
        for row in table {
            for (i, accent, want) in [(0, row.0, row.1), (1, row.2, row.3)] {
                let of = |p: Pair| sides(p)[i];
                let (soft, over) = soft_accent(Color::hex(accent), of(n.pane), of(n.common), of(n.raised));
                let want = Color::hex(want);
                let off = [soft.r.abs_diff(want.r), soft.g.abs_diff(want.g), soft.b.abs_diff(want.b)];
                assert!(off.iter().all(|d| *d <= 1), "{accent:06x}: {soft:?}, not {want:?}");
                assert!(over != soft && contrast(Color::hex(accent), soft) >= 3.0, "{accent:06x}");
            }
        }
    }

    /// Any accent a wallpaper gives: what is on is told from what is not and
    /// from the pointer, its glyph is seen and its name reads, in every
    /// palette.
    #[test]
    fn what_is_on_reads_with_any_accent() {
        for p in of_ink() {
            let t = p.tones();
            for hue in (0..360).step_by(12) {
                for full in [40, 110, 200, 255] {
                    let c = |at: i32| (255 - full * ((hue + at) % 360 - 180).abs().clamp(60, 120).abs_diff(120) as i32 / 60).clamp(0, 255) as u8;
                    let (dark, light) = super::super::notch_tuned([c(0), c(120), c(240)]);
                    for (i, accent) in [dark, light].into_iter().enumerate() {
                        let of = |p: Pair| sides(p)[i];
                        let accent = Color::hex(accent);
                        let (soft, over) = soft_accent(accent, of(t.pane), of(t.common), of(t.raised));
                        let what = format!("{p:?} {i} {accent:?} {soft:?}");
                        // At a fifth nobody looked at it yet (`soft_accent`).
                        assert!(contrast(accent, soft) >= 2.95, "{what}: its glyph");
                        assert!(contrast(of(t.text), soft) >= 4.5 && contrast(of(t.text), over) >= 4.5, "{what}: its name");
                        assert!(apart(soft, of(t.common)).min(apart(soft, of(t.raised))) >= TOLD, "{what}: told from the rest");
                        assert!(apart(soft, over) >= 0.015, "{what}: told from the pointer on it");
                    }
                }
            }
        }
    }

    /// The tones of the menus, where they go.
    #[test]
    fn the_menus_read_on_their_own_tones() {
        for p in Palette::ALL {
            let t = p.tones();
            for i in 0..2 {
                let read = |c: Pair, on: Pair| contrast(sides(c)[i], sides(on)[i]);
                for on in [t.bg, t.pane, t.common] {
                    assert!(read(t.dim, on) >= 4.5 && read(t.dim_raised, on) >= 4.5, "{p:?} {i}: {:.2}", read(t.dim, on));
                }
                assert!(read(t.dim_raised, t.raised) >= 4.5 && read(t.text, t.raised) >= 4.5, "{p:?} {i}: {:.2}", read(t.dim_raised, t.raised));
                assert!(read(t.danger, t.common) >= 4.5 && read(t.danger, t.raised) >= 4.5, "{p:?} {i}: {:.2}", read(t.danger, t.raised));
                assert!(read(t.raised, t.common) >= 1.18, "{p:?} {i}: {:.2}", read(t.raised, t.common));
            }
        }
    }

    /// Every token that is read, on every surface of the notch, in every palette
    /// and both themes: 4.5 to 1. Less than that, and why: `text3` in the dark
    /// (what is off or empty, 2.9), the first palette on what is under the
    /// pointer in the dark (4.0), and what is not read: `line`, `dots`, the
    /// tracks. The accent is in `the_accent_reads_wherever_it_is`.
    #[test]
    fn every_token_reads_on_every_surface() {
        for p in Palette::ALL {
            let t = p.tones();
            let read = [("text", t.text), ("text2", t.text2), ("dim", t.dim), ("dim_raised", t.dim_raised), ("danger", t.danger), ("red", t.red), ("orange", t.orange),
                ("yellow", t.yellow), ("green", t.green), ("teal", t.teal), ("blue", t.blue), ("sky", t.sky), ("violet", t.violet), ("pink", t.pink), ("peach", t.peach)];
            for (i, theme) in ["dark", "light"].into_iter().enumerate() {
                let over = if i == 0 && *p == Palette::Nosbar { 4.0 } else { 4.5 };
                for (on, s, least) in [("bg", t.bg, 4.5), ("pane", t.pane, 4.5), ("common", t.common, 4.5), ("common_hover", t.common_hover, over)] {
                    for (what, c) in read {
                        let r = contrast(sides(c)[i], sides(s)[i]);
                        assert!(r >= least, "{p:?} {theme}: {what} on {on} {r:.2}");
                    }
                }
                for s in [t.bg, t.pane] {
                    let r = contrast(sides(t.text3)[i], sides(s)[i]);
                    assert!(r >= if i == 0 { 2.9 } else { 4.5 }, "{p:?} {theme}: text3 {r:.2}");
                }
                // A switch that is off: its knob is told from its track, and the track from the card.
                for (track, knob, apart) in [(t.track, t.knob, 1.8), (t.track_low, t.knob_low, if i == 0 { 1.1 } else { 1.8 })] {
                    let (track, knob) = (sides(track)[i], sides(knob)[i]);
                    // On glass the knob is white, and told by the shade it leaves (`kit::knob_shade`).
                    if *p == Palette::Glass {
                        assert!(contrast(track, sides(t.pane)[i]) >= 1.45, "{theme}: a switch of glass");
                        continue;
                    }
                    assert!(contrast(knob, track) >= 4.0 && contrast(track, sides(t.pane)[i]) >= apart, "{p:?} {theme}: a switch");
                }
                // The colors of the tasks are told from one another as dots.
                let tags = [t.pink, t.peach, t.yellow, t.green, t.sky, t.violet].map(|c| sides(c)[i]);
                for (n, a) in tags.iter().enumerate() {
                    assert!(tags[..n].iter().all(|b| super::apart(*a, *b) >= 0.045), "{p:?} {theme}: tag {n}");
                }
                // The edge of a window, and of what has no fill.
                assert!(contrast(sides(t.line)[i], sides(t.bg)[i]) >= 1.3, "{p:?} {theme}: line");
            }
        }
    }

    /// Any accent there is (the names, the ones of a palette, the ones a
    /// wallpaper gives), on anything it is seen on: under its text, as text
    /// (`theme::notch_ink`), and as the glyph of what is on.
    #[test]
    fn the_accent_reads_wherever_it_is() {
        for p in of_ink() {
            let t = p.tones();
            let names = crate::settings::NOTCH_ACCENTS.iter().filter_map(|n| super::super::notch_palette(n));
            let wall = (0..360).step_by(15).flat_map(|hue| [0u8, 90, 200].map(|low| {
                let c = |at: i32| { let k = ((hue + at) % 360 - 180).abs() as f32 / 60.0 - 1.0; low + (k.clamp(0.0, 1.0) * f32::from(255 - low)) as u8 };
                super::super::notch_tuned([c(0), c(240), c(120)])
            }));
            // White, black and grey wallpapers too.
            let flat = [0u8, 128, 255].map(|v| super::super::notch_tuned([v; 3]));
            // A palette with accents of its own takes no other.
            let any = t.accents.is_empty().then(|| names.chain(wall).chain(flat));
            for (dark, light) in t.accents.iter().map(|h| h.color).chain(any.into_iter().flatten()) {
                for (i, accent) in [dark, light].into_iter().enumerate() {
                    let (accent, of) = (Color::hex(accent), |p: Pair| sides(p)[i]);
                    let ink = |on: Color| if i == 1 { super::super::darker_on(accent, on) } else { accent };
                    let what = format!("{p:?} {i} {accent:?}");
                    assert!(contrast(of(t.on_accent), accent) >= 4.5, "{what}: what is on it");
                    let read = ink(of(t.raised));
                    // In the dark it is the accent as it is.
                    let least = [2.5, 4.5][i];
                    for on in [t.bg, t.pane, t.common, t.common_hover, t.raised] {
                        assert!(contrast(read, of(on)) >= least, "{what}: on {on:?} {:.2}", contrast(read, of(on)));
                    }
                    // On its own tint, where there are no cards (`Kit::accent_soft`).
                    for on in [t.bg, t.pane] {
                        let tint = accent.mix(of(on), [t.soft.0, t.soft.1][i]);
                        assert!(contrast(read, tint) >= least, "{what}: on its tint {:.2}", contrast(read, tint));
                    }
                    let (soft, over) = soft_accent(accent, of(t.pane), of(t.common), of(t.raised));
                    for on in [soft, over] {
                        assert!(contrast(ink(over), on) >= [2.0, 4.5][i], "{what}: on what is on {:.2}", contrast(ink(over), on));
                    }
                }
            }
        }
    }

    /// With more contrast: 7 to 1 for all that is read, on every surface of
    /// both palettes and themes, what is off too, and with any accent; 3 to 1 for
    /// the lines and the tracks.
    #[test]
    fn with_more_contrast_all_of_it_reads_at_seven() {
        super::super::set_contrast(true);
        for p in Palette::ALL {
            let t = p.tones();
            let read = [("text", t.text), ("text2", t.text2), ("dim", t.dim), ("dim_raised", t.dim_raised), ("text3", t.text3), ("danger", t.danger), ("red", t.red),
                ("orange", t.orange), ("yellow", t.yellow), ("green", t.green), ("teal", t.teal), ("blue", t.blue), ("sky", t.sky), ("violet", t.violet), ("pink", t.pink), ("peach", t.peach)];
            for (i, theme) in ["dark", "light"].into_iter().enumerate() {
                let of = |p: Pair| sides(p)[i];
                let surfaces = [("bg", t.bg), ("pane", t.pane), ("common", t.common), ("common_hover", t.common_hover), ("raised", t.raised)];
                for (on, s) in surfaces {
                    for (what, c) in read {
                        // What is off is on a card or on a button.
                        if what == "text3" && ["common_hover", "raised"].contains(&on) {
                            continue;
                        }
                        let r = contrast(of(c), of(s));
                        assert!(r >= 7.0, "{p:?} {theme}: {what} on {on} {r:.2}");
                    }
                    for (what, c) in [("line", t.line), ("dots", t.dots), ("track", t.track), ("track_low", t.track_low)] {
                        let r = contrast(of(c), of(s));
                        assert!(r >= 3.0, "{p:?} {theme}: {what} on {on} {r:.2}");
                    }
                }
                // What is off, from what is there to press; a knob from its track.
                assert!(contrast(of(t.text), of(t.pane)) >= 1.7 * contrast(of(t.text3), of(t.pane)), "{p:?} {theme}: off");
                assert!(contrast(of(t.knob), of(t.track)) >= 3.0 && contrast(of(t.knob_low), of(t.track_low)) >= 3.0, "{p:?} {theme}: a switch");
                assert!(contrast(of(t.text), of(t.key_face)) >= 7.0, "{p:?} {theme}: a key");
                // Each surface is still apart from the one under it.
                assert!(surfaces.windows(2).all(|w| contrast(of(w[0].1), of(w[1].1)) >= 1.03), "{p:?} {theme}: {surfaces:?}");
                let tags = [t.pink, t.peach, t.yellow, t.green, t.sky, t.violet].map(of);
                for (n, a) in tags.iter().enumerate() {
                    assert!(tags[..n].iter().all(|b| super::apart(*a, *b) >= 0.045), "{p:?} {theme}: tag {n}");
                }
                let names = crate::settings::NOTCH_ACCENTS.iter().filter_map(|n| super::super::notch_palette(n));
                let wall = (0..360).step_by(15).flat_map(|hue| [0u8, 90, 200].map(|low| {
                    let c = |at: i32| { let k = ((hue + at) % 360 - 180).abs() as f32 / 60.0 - 1.0; low + (k.clamp(0.0, 1.0) * f32::from(255 - low)) as u8 };
                    super::super::notch_tuned([c(0), c(240), c(120)])
                }));
                for pair in t.accents.iter().map(|h| h.color).chain(names).chain(wall) {
                    let accent = super::super::sharp_accent(of(pair), i == 1, *p);
                    let what = format!("{p:?} {theme} {accent:?}");
                    assert!(contrast(of(t.on_accent), accent) >= 7.0, "{what}: what is on it");
                    let ink = |on: Color| super::super::read_on(accent, on, super::super::SHARP);
                    for (on, s) in surfaces {
                        assert!(contrast(accent, of(s)) >= 3.0, "{what}: as an edge or a box on {on}");
                        assert!(contrast(ink(of(t.raised)), of(s)) >= 7.0, "{what}: on {on}");
                    }
                    let (soft, over) = soft_accent(accent, of(t.pane), of(t.common), of(t.raised));
                    for on in [soft, over] {
                        assert!(contrast(ink(over), on) >= 7.0 && contrast(of(t.text), on) >= 7.0, "{what}: on what is on");
                    }
                    for on in [t.bg, t.pane] {
                        let tint = accent.mix(of(on), [t.soft.0, t.soft.1][i]);
                        assert!(contrast(of(t.text), tint) >= 7.0, "{what}: on its tint");
                    }
                }
            }
        }
        super::super::set_contrast(false);
    }

    /// Everything that is read, on everything it can be on, in both themes.
    #[test]
    fn midnight_reads_on_all_its_surfaces() {
        let m = &MIDNIGHT;
        let surfaces = [("bg", m.bg), ("pane", m.pane), ("common", m.common), ("hover", m.common_hover), ("key", m.key_face)];
        let hues = m.accents.iter().map(|h| (h.name, h.color));
        let texts = [("text", m.text), ("text2", m.text2), ("red", m.red), ("orange", m.orange), ("yellow", m.yellow), ("green", m.green), ("sky", m.sky),
            ("teal", m.teal), ("violet", m.violet), ("pink", m.pink), ("peach", m.peach)];
        for (i, theme) in ["dark", "light"].into_iter().enumerate() {
            for (on, s) in surfaces {
                let s = sides(s)[i];
                let least = |what: &str, c: Pair, min: f64| {
                    let r = contrast(sides(c)[i], s);
                    assert!(r >= min, "{theme}: {what} on {on} {r:.2}");
                };
                // On a key there is only `text`.
                if on == "key" {
                    least("text", m.text, 4.5);
                    continue;
                }
                texts.iter().for_each(|(what, c)| least(what, *c, 4.5));
                hues.clone().for_each(|(what, c)| least(what, c, 4.5));
                // The empty workspaces and the like; on a button it is an icon.
                least("text3", m.text3, if ["bg", "pane"].contains(&on) { 4.5 } else { 3.0 });
            }
            for (what, c) in hues.clone() {
                let c = sides(c)[i];
                assert!(contrast(sides(m.on_accent)[i], c) >= 4.5, "{theme}: text on {what}");
                // The accent on a tint of itself (`Kit::accent_soft`).
                for s in [m.bg, m.pane] {
                    let soft = c.mix(sides(s)[i], [m.soft.0, m.soft.1][i]);
                    assert!(contrast(c, soft) >= 4.5, "{theme}: {what} on its tint {:.2}", contrast(c, soft));
                }
            }
        }
    }

    /// Each surface is apart from the one under it, toward the text's side.
    #[test]
    fn midnight_goes_up_in_steps() {
        let m = &MIDNIGHT;
        for i in 0..2 {
            let ladder = [m.bg, m.pane, m.common, m.common_hover].map(|p| contrast(sides(p)[i], sides(m.text)[i]));
            assert!(ladder.windows(2).all(|w| w[0] > w[1] * 1.05), "{ladder:?}");
        }
    }
}
