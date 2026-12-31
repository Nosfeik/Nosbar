//! Glass: what is on a pane is a veil, a color and how much there is of it, so what
//! is behind the window is seen through all of it. The colors that are read on them are
//! chosen for a pane as light as `BODY` (light: as dark): a veil has a known part of a
//! known color, and so a card on it and a button on the card have one look each there.
//! Those looks are the surfaces of the `Tones` of a theme of glass, and everything is
//! checked against them. Clear glass can be lighter than that: there each letter brings
//! under it the shade it lacks (`ui::glass::Halo`).

use super::palette::{Pair, Tones};
use crate::ui::Color;

/// The body of a frosted pane where it is hardest to read on: the lightest it can be in the
/// dark, the darkest in light (`ui::glass::LIMIT`, as a grey).
pub const BODY: Pair = (0x464646, 0xc6c6c6);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Veil {
    /// A card: it takes light away in the dark, and is milk in light.
    Card,
    /// A button or a row, the same under the pointer, and the main one of some.
    Common,
    Hover,
    Raised,
    /// A separator, the edge of what has one, an empty track.
    Line,
    /// A switch that is off, and under the pointer.
    Track,
    TrackOver,
    /// What a slider has done, over its box.
    Done,
}

impl Veil {
    #[cfg(test)]
    pub const ALL: [Self; 8] = [Self::Card, Self::Common, Self::Hover, Self::Raised, Self::Line, Self::Track, Self::TrackOver, Self::Done];

    /// How much there is of it, in the dark and in light.
    pub fn much(self, light: bool) -> f32 {
        let (dark, bright) = match self {
            Self::Card => (0.13, 0.20),
            Self::Common => (0.13, 0.085),
            Self::Hover => (0.18, 0.12),
            Self::Raised => (0.22, 0.145),
            Self::Line => (0.11, 0.09),
            Self::Track => (0.22, 0.21),
            Self::TrackOver => (0.27, 0.26),
            Self::Done => (0.22, 0.17),
        };
        if light { bright } else { dark }
    }
}

/// The colors of the veils of a theme: of its cards, its buttons, the same under the
/// pointer, the main ones, and of everything else.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Veils {
    pub card: Pair,
    pub common: Pair,
    pub hover: Pair,
    pub raised: Pair,
    pub rest: Pair,
}

/// White in the dark, and in light an ink that has hardly any blue.
const SKY: Pair = (0xffffff, 0x0d1220);
/// The ones of the shell's own glass.
pub const OWN: Veils = Veils { card: (0x000000, 0xffffff), common: SKY, hover: SKY, raised: SKY, rest: SKY };

impl Veils {
    pub fn color(&self, v: Veil) -> Pair {
        match v {
            Veil::Card => self.card,
            Veil::Common => self.common,
            Veil::Hover => self.hover,
            Veil::Raised => self.raised,
            _ => self.rest,
        }
    }
    /// `v` with `share` of what it has of its own (`Surface::veil`).
    pub fn of(&self, v: Veil, light: bool, share: f32) -> Color {
        let (dark, bright) = self.color(v);
        Color::hex(if light { bright } else { dark }).alpha(v.much(light) * share)
    }
    /// The surfaces of the table: what each looks like over the worst body, a button on its
    /// card. `raised` on the worse of the two, which without one of its own is the pane.
    pub fn worst(&self, light: bool, share: f32) -> [Color; 4] {
        let body = Color::hex(if light { BODY.1 } else { BODY.0 });
        let on = |v: Veil, under: Color| laid(self.of(v, light, share), under);
        let card = on(Veil::Card, body);
        let y = |c: Color| super::luminance(c);
        let raised = [body, card].map(|under| on(Veil::Raised, under));
        let raised = if (y(raised[0]) < y(raised[1])) == light { raised[0] } else { raised[1] };
        [card, on(Veil::Common, card), on(Veil::Hover, card), raised]
    }
}

/// On a glass of a person's that is clearer than the shell's own (`theme::clearer`) the pane says
/// nothing of itself: over a busy picture so much white in the dark is not seen, and takes what is
/// on nearer to what is off. There a button and an empty track go away from the accent, which is
/// light on a dark pane and dark on a light one, with a line around them that says where they end.
/// How much of it there is, and of the line; in the dark and in light.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sure {
    veil: [(u32, f32); 2],
    line: [f32; 2],
}
impl Sure {
    pub const BUTTON: Self = Self { veil: [(0x000000, 0.24), (0xffffff, 0.48)], line: [0.17, 0.20] };
    pub const TRACK: Self = Self { veil: [(0x000000, 0.50), (0xffffff, 0.68)], line: [0.48, 0.52] };
    /// The chosen one of some, that keeps its veil.
    pub const CHOSEN: Self = Self { veil: [(0xffffff, 0.0); 2], line: [0.52, 0.60] };
    pub fn veil(&self, light: bool) -> Color {
        let (c, much) = self.veil[usize::from(light)];
        Color::hex(c).alpha(much)
    }
    pub fn line(&self, light: bool) -> f32 {
        self.line[usize::from(light)]
    }
}

/// A veil over another one, or over something opaque: the one color that looks the
/// same. An opaque one hides what is under it.
pub fn laid(top: Color, under: Color) -> Color {
    let (a, b) = (f32::from(top.a) / 255.0, f32::from(under.a) / 255.0);
    let whole = a + b * (1.0 - a);
    if top.a == 255 || whole <= 0.0 {
        return top;
    }
    let of = |t: u8, u: u8| ((f32::from(t) * a + f32::from(u) * b * (1.0 - a)) / whole).round() as u8;
    Color { r: of(top.r, under.r), g: of(top.g, under.g), b: of(top.b, under.b), a: (whole * 255.0).round() as u8 }
}

/// Something that is on, the same under the pointer, and the accent as a glyph on either:
/// the accent as a veil, with less of it where a name would not read on it over `card`,
/// the look of one. `buttons`: how one looks on it at rest and raised. An accent with hardly any
/// hue (a slate) would look like them: that one is a stronger veil, and of more of its hue. In
/// light with half of all it can have at the least: a darker gray is not seen as what is on.
pub fn soft_veils(accent: Color, card: Color, buttons: [Color; 2], text: Color) -> (Color, Color, Color) {
    let (soft, over) = if super::is_light() { (0.20, 0.27) } else { (0.28, 0.38) };
    let reads = |c: Color, k: f32| super::contrast(text, laid(c.alpha(k), card)) >= 4.85;
    let told = |c: Color, k: f32, least: f32| buttons.iter().all(|b| super::oklch::apart(hex(laid(c.alpha(k), card)), hex(*b)) >= least);
    let dressed = |c: Color, soft: f32, over: f32| {
        let most = |k: f32| (0..=20).map(|i| k * (1.0 - i as f32 * 0.04)).find(|k| reads(c, *k)).unwrap_or(k * 0.2);
        let over = most(over);
        // Told from the pointer on it.
        (c, most(soft).min(over * 0.78), over)
    };
    let plain = dressed(accent, soft, over);
    let stronger = || {
        (if super::is_light() { 10 } else { 0 }..=12).find_map(|hue| {
            let c = hued(accent, hue as f32 * 0.05);
            let k = (0..=20).map(|i| soft * (1.0 + i as f32 * 0.05)).take_while(|k| reads(c, k * 1.3)).find(|k| told(c, *k, 0.045))?;
            Some((c, k, k * 1.3))
        })
    };
    let (c, soft, over) = if told(plain.0, plain.1, 0.026) { plain } else { stronger().unwrap_or(plain) };
    let look = laid(c.alpha(over), card);
    (c.alpha(soft), c.alpha(over), Color::hex(super::derive::ink_on(hex(accent), hex(look), !super::is_light(), super::GLASS_INK)))
}
/// `c` with `k` of it as pure as its hue can be. One with none stays.
fn hued(c: Color, k: f32) -> Color {
    let (low, high) = (c.r.min(c.g).min(c.b), c.r.max(c.g).max(c.b));
    if high - low <= 8 {
        return c;
    }
    let pure = |v: u8| (f32::from(v - low) * 255.0 / f32::from(high - low)).round() as u8;
    Color { r: pure(c.r), g: pure(c.g), b: pure(c.b), a: c.a }.mix(c, k)
}

fn hex(c: Color) -> u32 {
    u32::from(c.r) << 16 | u32::from(c.g) << 8 | u32::from(c.b)
}

/// `t` on glass: its hues with as much white, or black, as it takes to read there.
pub fn glazed(t: &Tones) -> Tones {
    let (dark, light) = (OWN.worst(false, 1.0).map(hex), OWN.worst(true, 1.0).map(hex));
    let [pane, common, hover, raised] = std::array::from_fn(|i| (dark[i], light[i]));
    let over = |on: Pair, least: f64| move |(d, l): Pair| {
        let to = |c: u32, on: u32| hex(super::read_on(Color::hex(c), Color::hex(on), least));
        (to(d, on.0), to(l, on.1))
    };
    // A button with no card under it is the darker of the two in light.
    let bare = |light: bool| hex(laid(OWN.of(Veil::Common, light, 1.0), Color::hex(if light { BODY.1 } else { BODY.0 })));
    let bare = (bare(false), bare(true));
    // (In light the worst body has a hue, and takes more of it.)
    let at = |c: Pair, least: f64| over(bare, least)(over(hover, least)(c));
    let read = |c: Pair| (at(c, 4.7).0, at(c, 4.9).1);
    let track = |v: Veil| {
        let on = |light: bool, card: u32| hex(laid(OWN.of(v, light, 1.0), Color::hex(card)));
        (on(false, pane.0), on(true, pane.1))
    };
    Tones {
        bg: (0x0c0e13, 0xffffff),
        pane,
        common,
        common_hover: hover,
        raised,
        track: track(Veil::Track),
        knob: (0xf1f4fa, 0x2a3142),
        track_low: track(Veil::Track),
        track_low_over: track(Veil::TrackOver),
        knob_low: (0xf1f4fa, 0x2a3142),
        dim: (0xe0e5ee, 0x333b4d),
        dim_raised: over(raised, 4.8)((0xe8ecf4, 0x333b4d)),
        // (In light it is a glyph too, the one of a group with nothing in it: 3 on a control.)
        dots: (0xa3abbd, 0x4c566b),
        danger: over(raised, 5.4)(t.danger),
        line: track(Veil::Line),
        text: (0xffffff, 0x0c0d10),
        // Not far from the first one: the darker it is, the more shade it needs under it.
        text2: (0xe0e5ee, 0x333b4d),
        text3: (0xc2c9d7, 0x414a60),
        accents: std::borrow::Cow::Borrowed(&[]),
        on_accent: t.on_accent,
        soft: (0.18, 0.16),
        red: read(t.red),
        orange: read(t.orange),
        // With white in it, its yellow and its peach would be one.
        yellow: read((0xeadf6e, t.yellow.1)),
        green: read(t.green),
        teal: read(t.teal),
        blue: read(t.blue),
        sky: read(t.sky),
        violet: read(t.violet),
        pink: read(t.pink),
        peach: read(t.peach),
        key_face: (0x53565f, 0xffffff),
        key_edge: (0x14161b, 0x9aa3b4),
    }
}

#[cfg(test)]
mod tests {
    use super::super::{contrast, gel_for, luminance, notch_palette, notch_tuned, palette::Palette, scoped, scoped_palette, ColorStyle, Theme};
    use super::*;

    /// Bodies of a pane as light as they can be, or as dark in light, of every hue there is
    /// and of none.
    fn bodies(light: bool) -> Vec<Color> {
        let limit = luminance(Color::hex(if light { BODY.1 } else { BODY.0 }));
        let linear = |c: f64| if c <= 0.0031308 { c * 12.92 } else { 1.055 * c.powf(1.0 / 2.4) - 0.055 };
        let hues = (0..360).step_by(15).flat_map(|h| [0.35, 0.7, 1.0].map(|s| {
            let c = |at: i32| 1.0 - s * (1.0 - (f64::from((h + at) % 360 - 180).abs() / 60.0 - 1.0).clamp(0.0, 1.0));
            [c(0), c(240), c(120)]
        }));
        let of = |[r, g, b]: [f64; 3]| {
            let own = 0.2126 * r + 0.7152 * g + 0.0722 * b;
            // Darker by its light, and lighter with white in it.
            let k = |v: f64| if own >= limit { v * limit / own } else { v + (1.0 - v) * (limit - own) / (1.0 - own) };
            let q = |v: f64| (linear(k(v)) * 255.0).round() as u8;
            Color::rgb(q(r), q(g), q(b))
        };
        std::iter::once(Color::hex(if light { BODY.1 } else { BODY.0 })).chain(hues.map(of)).collect()
    }
    fn accents() -> Vec<Pair> {
        let names = crate::settings::NOTCH_ACCENTS.iter().filter_map(|n| notch_palette(n));
        let wall = (0..360).step_by(15).flat_map(|hue| [0u8, 90, 200].map(|low| {
            let c = |at: i32| { let k = ((hue + at) % 360 - 180).abs() as f32 / 60.0 - 1.0; low + (k.clamp(0.0, 1.0) * f32::from(255 - low)) as u8 };
            notch_tuned([c(0), c(240), c(120)])
        }));
        names.chain(wall).chain([0u8, 128, 255].map(|v| notch_tuned([v; 3]))).collect()
    }
    fn half(p: Pair, light: bool) -> Color {
        Color::hex(if light { p.1 } else { p.0 })
    }

    /// The colors of the shell's glass, on every veil over every body there can be.
    #[test]
    fn contrast_on_glass() {
        let t = Palette::Glass.plain();
        for light in [false, true] {
            let read = [("text", t.text), ("text2", t.text2), ("dim", t.dim), ("dim_raised", t.dim_raised), ("danger", t.danger), ("red", t.red), ("orange", t.orange), ("yellow", t.yellow),
                ("green", t.green), ("teal", t.teal), ("blue", t.blue), ("sky", t.sky), ("violet", t.violet), ("pink", t.pink), ("peach", t.peach)];
            let v = |v: Veil| OWN.of(v, light, 1.0);
            for body in bodies(light) {
                let card = laid(v(Veil::Card), body);
                let looks = [("pane", body), ("card", card), ("button", laid(v(Veil::Common), card)), ("button on the pane", laid(v(Veil::Common), body)), ("hover", laid(v(Veil::Hover), card))];
                for (on, s) in looks {
                    for (what, c) in read {
                        let r = contrast(half(c, light), s);
                        assert!(r >= 4.5, "{light} {body:?}: {what} on {on} {r:.2}");
                    }
                    assert!(contrast(half(t.text3, light), s) >= if on.starts_with("button") || on == "hover" { 2.9 } else { 4.2 }, "{light} {body:?}: text3 on {on} {:.2}", contrast(half(t.text3, light), s));
                }
                for (on, s) in [("raised", laid(v(Veil::Raised), card)), ("raised on the pane", laid(v(Veil::Raised), body))] {
                    for (what, c) in [("text", t.text), ("dim_raised", t.dim_raised), ("danger", t.danger)] {
                        let r = contrast(half(c, light), s);
                        assert!(r >= 4.5, "{light} {body:?}: {what} on {on} {r:.2}");
                    }
                }
                // The track of a switch on its card: its knob is white, with a shade of its own.
                let track = laid(v(Veil::Track), card);
                assert!(contrast(track, card) >= 1.4, "{light} {body:?}: a switch {:.2}", contrast(track, card));
            }
        }
    }

    /// The accent on glass, any there is: as a glyph wherever it is seen, as what is on
    /// under a name, and as a drop under the chosen one, from its root to its lip.
    #[test]
    fn any_accent_reads_on_glass() {
        scoped_palette(Some(Palette::Glass));
        let t = Palette::Glass.plain();
        for (light, theme) in [(false, Theme::Dark), (true, Theme::Light)] {
            scoped(Some((theme, ColorStyle::Nosbar)));
            let of = |p: Pair| half(p, light);
            let v = |v: Veil| OWN.of(v, light, 1.0);
            let all = bodies(light);
            for accent in accents().into_iter().map(of) {
                let ink = Color::hex(super::super::derive::ink_on(hex(accent), hex(of(t.common_hover)), !light, super::super::GLASS_INK));
                let (soft, over, on_ink) = soft_veils(accent, of(t.pane), [of(t.common), of(t.raised)], of(t.text));
                assert!(over.a > soft.a, "{accent:?}: told from the pointer on it");
                for button in [t.common, t.raised].map(of) {
                    let far = super::super::oklch::apart(hex(laid(soft, of(t.pane))), hex(button));
                    assert!(far >= 0.026, "{light} {accent:?}: what is on looks like what is off, {far:.3}");
                }
                for body in &all {
                    let card = laid(v(Veil::Card), *body);
                    for (on, s) in [("pane", *body), ("card", card), ("button", laid(v(Veil::Common), card)), ("hover", laid(v(Veil::Hover), card))] {
                        assert!(contrast(ink, s) >= 4.5, "{accent:?} {body:?}: {ink:?} on {on} {:.2}", contrast(ink, s));
                    }
                    assert!(contrast(ink, laid(v(Veil::Raised), card)) >= 3.0, "{accent:?}: on raised");
                    for s in [soft, over].map(|c| laid(c, card)) {
                        let (name, glyph) = (contrast(of(t.text), s), contrast(on_ink, s));
                        assert!(name >= 4.5 && glyph >= 4.5, "{accent:?} {body:?}: on what is on {name:.2} {glyph:.2}");
                    }
                }
                let on = of(t.on_accent);
                let gel = gel_for(accent, on);
                assert!(contrast(on, gel) >= 4.5, "{accent:?}: {gel:?}");
            }
        }
        scoped(None);
        scoped_palette(None);
    }

    /// One over another is the one color that looks as both.
    #[test]
    fn two_veils_are_one() {
        let (a, b, under) = (Color::hex(0xeef3ff).alpha(0.205), Color::hex(0x000000).alpha(0.15), Color::hex(0x9a4020));
        let (both, one) = (laid(a, laid(b, under)), laid(laid(a, b), under));
        assert!([(both.r, one.r), (both.g, one.g), (both.b, one.b)].iter().all(|(a, b)| a.abs_diff(*b) <= 1), "{both:?} {one:?}");
        assert_eq!((laid(under, a), laid(Color::TRANSPARENT, a).a), (under, a.a));
    }

    /// With more contrast there is no glass: black or white, and an edge.
    #[test]
    fn with_more_contrast_it_is_ink() {
        scoped_palette(Some(Palette::Glass));
        assert!(super::super::is_glass() && super::super::notch_pane().a < 255);
        super::super::set_contrast(true);
        let (glass, pane, bg) = (super::super::is_glass(), super::super::notch_pane(), super::super::notch_bg());
        super::super::set_contrast(false);
        assert!(!glass && pane.a == 255 && [Color::hex(0), Color::hex(0xffffff)].contains(&bg), "{pane:?} {bg:?}");
        scoped_palette(None);
    }
}
