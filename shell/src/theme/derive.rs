//! From a few colors, all of them: what a `Skin` says is taken as it is while it
//! can be read, the rest is worked out from its background and its accents, and
//! what could not be read is moved as little as it takes (`Nudge`), which the
//! editor shows. The floors are the ones of the tests of `palette`: 4.5 to 1 for
//! what is read.

use super::oklch::{apart, Lch};
use super::palette::{sharper, Hue, Pair, Sharp, Tones, NOSBAR};
use super::skin::{Kind, Material, Modes, Role, Side, Skin, Surface};
use super::veil::{self, laid, Veil, Veils};
use super::{contrast, luminance};
use crate::ui::Color;
use std::borrow::Cow;

/// What is read, on anything.
const READ: f64 = 4.5;
/// The same for what is worked out: it does not sit on the floor.
const EASY: f64 = 4.7;
/// An accent on what it is on: it is seen, and its text is another color.
const SEEN: f64 = 3.0;

/// The brightest a surface of a dark half is and the darkest one of a light half
/// (relative luminance): from there on what goes on it would not be read.
const SURFACES: [(f64, f64); 2] = [(0.0, 0.10), (0.30, 1.0)];
/// The same for the window, whose cards and buttons are a few steps further.
const WINDOW: [(f64, f64); 2] = [(0.0, 0.0437), (0.482, 1.0)];

/// Which of its colors is not the one that was asked for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum What {
    Background,
    Accent(usize),
    Role(Role),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Nudge {
    pub light: bool,
    pub what: What,
    pub asked: u32,
    pub used: u32,
}

pub struct Made {
    pub tones: Tones,
    pub nudges: Vec<Nudge>,
    /// The one of the skin, within what a glass can be.
    pub surface: Surface,
    pub veils: Veils,
}

fn y(rgb: u32) -> f64 {
    luminance(Color::hex(rgb))
}
pub(super) fn ratio(a: u32, b: u32) -> f64 {
    contrast(Color::hex(a), Color::hex(b))
}

/// `rgb` as light or as dark as it takes for `good`, the least it can: up to white,
/// or down to black. As it is if it already was.
fn moved(rgb: u32, up: bool, good: impl Fn(u32) -> bool) -> u32 {
    if good(rgb) {
        return rgb;
    }
    let from = Lch::of(rgb);
    let end = if up { 1.0 } else { 0.0 };
    // `far` is always good, or there is nothing that is.
    let (mut near, mut far, mut best) = (from.l, end, if up { 0xffffff } else { 0x000000 });
    for _ in 0..14 {
        let mid = (near + far) * 0.5;
        let c = from.at(mid).rgb();
        if good(c) {
            (far, best) = (mid, c);
        } else {
            near = mid;
        }
    }
    best
}

/// The color of that hue `least` to 1 from `on`, lighter or darker than it.
fn off(on: u32, least: f64, up: bool, tint: Lch) -> u32 {
    moved(tint.at(Lch::of(on).l).rgb(), up, |c| ratio(c, on) >= least)
}

/// `rgb` as light or dark as those two luminances let it be.
fn within(rgb: u32, (low, high): (f64, f64)) -> u32 {
    match y(rgb) {
        v if v > high => moved(rgb, false, |c| y(c) <= high),
        v if v < low => moved(rgb, true, |c| y(c) >= low),
        _ => rgb,
    }
}

/// Which half a background is of.
pub fn is_light(background: u32) -> bool {
    Lch::of(background).l >= 0.62
}

/// The background of the other half: its hue, on paper or at night.
fn other_background(rgb: u32, light: bool) -> u32 {
    let c = Lch::of(rgb);
    if light { Lch { l: 0.985, c: (c.c * 0.25).min(0.012), ..c }.rgb() } else { Lch { l: 0.2, c: (c.c * 0.8).min(0.018), ..c }.rgb() }
}

/// The accent of the other half: as strong, for the light it has there. Nobody chose
/// it, so it is one that takes white in light, and the dark ink at night.
fn other_accent(rgb: u32, light: bool) -> u32 {
    let c = Lch::of(rgb);
    if light {
        moved(Lch { l: c.l.min(0.56), ..c }.rgb(), false, |c| ratio(c, 0xffffff) >= EASY)
    } else {
        Lch { l: c.l.max(0.76), c: c.c.min(0.16), ..c }.rgb()
    }
}

/// What a half is made from, once what it does not say is taken from the other.
struct Seeds {
    background: u32,
    accents: Vec<u32>,
    /// Said by this half, and not worked out: only that is a nudge when it moves.
    own: bool,
    own_accents: usize,
}

fn seeds(skin: &Skin, light: bool) -> Seeds {
    let (side, other) = (skin.side(light), skin.side(!light));
    let background = side.background.or_else(|| other.background.map(|c| other_background(c, light)));
    let mut accents = side.accents.clone();
    accents.extend(other.accents.iter().skip(accents.len()).map(|c| other_accent(*c, light)));
    let of = |p: Pair| if light { p.1 } else { p.0 };
    Seeds { background: background.unwrap_or(of(NOSBAR.bg)), accents, own: side.background.is_some(), own_accents: side.accents.len() }
}

/// The background and the accents of a half before anything is moved: what the
/// editor starts from.
pub fn asked(skin: &Skin, light: bool) -> (u32, Vec<u32>) {
    let s = seeds(skin, light);
    (s.background, s.accents)
}

struct Half<'a> {
    /// On glass: what can be under what is read besides its surfaces. The body of a
    /// pane first, and a button on it with no card between them.
    behind: Option<[u32; 2]>,
    light: bool,
    side: &'a Side,
    t: Tones,
    nudges: Vec<Nudge>,
}

impl Half<'_> {
    fn at(&self, role: Role) -> u32 {
        let p = role.of(&self.t);
        if self.light { p.1 } else { p.0 }
    }
    fn bg(&self) -> u32 {
        if self.light { self.t.bg.1 } else { self.t.bg.0 }
    }
    fn note(&mut self, what: What, asked: u32, used: u32) {
        if asked != used {
            self.nudges.push(Nudge { light: self.light, what, asked, used });
        }
    }
    /// The role as it was said, if it was, or `made`; either of them through `fix`.
    fn put(&mut self, role: Role, made: impl FnOnce(&Self) -> u32, fix: impl Fn(&Self, u32) -> u32) {
        let said = self.side.roles.get(&role).copied();
        let asked = said.unwrap_or_else(|| made(self));
        let used = fix(self, asked);
        if said.is_some() {
            self.note(What::Role(role), asked, used);
        }
        role.put(&mut self.t, self.light, used);
    }

    /// Where a role is read, and how much it takes at the least. The dark palette of
    /// the shell has less under the pointer, and in what is off.
    fn floor(&self, kind: Kind) -> Vec<(u32, f64)> {
        let on = |r: Role| self.at(r);
        let over = if self.light || self.behind.is_some() { READ } else { 4.0 };
        let mut all = vec![(self.bg(), READ), (on(Role::Pane), READ), (on(Role::Common), READ)];
        match kind {
            Kind::Read => all.push((on(Role::CommonHover), over)),
            Kind::Raised => all.extend([(on(Role::CommonHover), READ), (on(Role::Raised), READ)]),
            Kind::Off => {
                let least = if self.light { READ } else { 2.9 };
                all = vec![(self.bg(), least), (on(Role::Pane), least)];
            }
            _ => all.clear(),
        }
        if let (Some([body, button]), Some((_, least))) = (self.behind, all.first().copied()) {
            all.push((body, least));
            if kind != Kind::Off {
                all.push((button, least));
            }
        }
        all
    }
    /// What a window is, for what goes on it: its color, or the body of its glass; and
    /// a card on it.
    fn under(&self) -> [u32; 2] {
        [self.behind.map_or(self.bg(), |b| b[0]), self.at(Role::Pane)]
    }
    /// The surfaces of a half of glass: what its veils look like where they are hardest
    /// to read on. One that was said is the color of its veil.
    fn glaze(&mut self, base: Lch, share: f32, veils: &mut Veils) {
        let light = self.light;
        let of = |p: Pair| if light { p.1 } else { p.0 };
        // As light and as strong as the shell's, in the hue of the background if it has one.
        let hued = |p: Pair| if base.c < 0.004 { of(p) } else { Lch { h: base.h, ..Lch::of(of(p)) }.rgb() };
        let own = veil::OWN;
        let said = |role: Role, or: u32| self.side.roles.get(&role).copied().unwrap_or(or);
        let body = of(veil::BODY);
        // One of any color has to leave room for what is read on it: a card more than what goes
        // on the card.
        let roomy = |c: u32, v: Veil, under: u32, (low, high): (f64, f64)| {
            let look = |c: u32| y(rgb_of(laid(Color::hex(c).alpha(v.much(light) * share), Color::hex(under))));
            moved(c, light, |c| if light { look(c) >= low } else { look(c) <= high })
        };
        const CARD: (f64, f64) = (0.42, 0.075);
        const ON_IT: (f64, f64) = (0.27, 0.15);
        let put = |to: &mut Pair, c: u32| if light { to.1 = c } else { to.0 = c };
        let card = roomy(said(Role::Pane, of(own.card)), Veil::Card, body, CARD);
        let on_it = |role: Role, or: Pair, v: Veil| roomy(said(role, hued(or)), v, body, ON_IT);
        put(&mut veils.card, card);
        put(&mut veils.common, on_it(Role::Common, own.common, Veil::Common));
        put(&mut veils.hover, on_it(Role::CommonHover, own.hover, Veil::Hover));
        put(&mut veils.raised, on_it(Role::Raised, own.raised, Veil::Raised));
        put(&mut veils.rest, hued(own.rest));
        let looks = veils.worst(light, share).map(rgb_of);
        for (role, c) in [Role::Pane, Role::Common, Role::CommonHover, Role::Raised].into_iter().zip(looks) {
            if let Some(asked) = self.side.roles.get(&role) {
                self.note(What::Role(role), *asked, c);
            }
            role.put(&mut self.t, light, c);
        }
        self.behind = Some([body, rgb_of(laid(veils.of(Veil::Common, light, share), Color::hex(body)))]);
    }
    fn read(&self, c: u32, kind: Kind) -> u32 {
        let floor = self.floor(kind);
        moved(c, !self.light, |c| floor.iter().all(|(on, least)| ratio(c, *on) >= *least))
    }
}

fn rgb_of(c: Color) -> u32 {
    u32::from(c.r) << 16 | u32::from(c.g) << 8 | u32::from(c.b)
}

fn half(skin: &Skin, light: bool, t: Tones, surface: &Surface, veils: &mut Veils) -> (Tones, Vec<Nudge>) {
    let from = seeds(skin, light);
    let up = !light;
    let i = usize::from(light);
    let mut h = Half { behind: None, light, side: skin.side(light), t, nudges: Vec::new() };

    let bg = within(from.background, WINDOW[i]);
    if from.own {
        h.note(What::Background, from.background, bg);
    }
    if light { h.t.bg.1 = bg } else { h.t.bg.0 = bg }
    let base = Lch::of(bg);

    // The surfaces go up in steps of contrast. On a black there is more room, and
    // the first ones need it to be seen at all.
    let black = (1.0 - y(bg) / 0.01).clamp(0.0, 1.0);
    let steps = if light {
        [1.10, 1.24, 1.39, 1.53]
    } else {
        [(1.09, 1.17), (1.22, 1.37), (1.40, 1.64), (1.64, 1.80)].map(|(a, b)| a + (b - a) * black)
    };
    let shade = Lch { c: base.c.min(0.06), ..base };
    let glass = surface.material == Material::Glass;
    if glass {
        h.glaze(base, surface.veil, veils);
    } else {
        for (role, step) in [Role::Pane, Role::Common, Role::CommonHover, Role::Raised].into_iter().zip(steps) {
            h.put(role, |h| off(h.bg(), step, up, shade), |_, c| within(c, SURFACES[i]));
        }
    }
    // What a veil that is none of those looks like on a card.
    let veiled = |v: Veil| { let c = veils.of(v, light, surface.veil); move |h: &Half| rgb_of(laid(c, Color::hex(h.at(Role::Pane)))) };

    // Greys with a breath of the background's hue.
    let ink = |c: f32| Lch { c: (base.c * 0.6 + 0.004).min(c), ..base };
    let ink = |c: f32| if base.c == 0.0 { base } else { ink(c) };
    let raised = |h: &Half| h.at(Role::Raised);
    h.put(Role::Text, |h| h.read(ink(0.018).at(if light { 0.21 } else { 0.935 }).rgb(), Kind::Raised), |h, c| h.read(c, Kind::Raised));
    for role in [Role::Text2, Role::Dim] {
        h.put(role, |h| off(h.at(Role::CommonHover), EASY, up, ink(0.045)), |h, c| h.read(c, Kind::Read));
    }
    h.put(Role::DimRaised, |h| off(raised(h), if glass { EASY } else { EASY + 0.8 }, up, ink(0.035)), |h, c| h.read(c, Kind::Raised));
    h.put(Role::Text3, |h| off(h.at(Role::Pane), EASY, up, ink(0.045)), |h, c| h.read(c, Kind::Off));

    let as_is = |_: &Half, c: u32| c;
    if glass {
        h.put(Role::Line, veiled(Veil::Line), as_is);
        h.put(Role::Dots, |h| off(h.at(Role::Common), 2.4, up, ink(0.045)), as_is);
        h.put(Role::Track, veiled(Veil::Track), as_is);
        h.put(Role::TrackLow, veiled(Veil::Track), as_is);
        h.put(Role::TrackLowOver, veiled(Veil::TrackOver), as_is);
    } else {
        h.put(Role::Line, |h| off(h.bg(), if light { 1.42 } else { 1.48 }, up, shade), as_is);
        h.put(Role::Dots, |h| off(h.bg(), 3.2, up, ink(0.045)), as_is);
        h.put(Role::Track, |h| off(h.at(Role::Pane), 1.95, up, ink(0.03)), as_is);
        // The one of Ajustes says less in the dark, and on paper it would be lost.
        h.put(Role::TrackLow, |h| if light { h.at(Role::Track) } else { h.at(Role::Common) }, as_is);
        h.put(Role::TrackLowOver, |h| if light { off(h.at(Role::Pane), 2.3, up, ink(0.03)) } else { h.at(Role::CommonHover) }, as_is);
    }
    let knob = |on: Role| move |h: &Half, c: u32| moved(c, y(h.at(on)) < 0.18, |c| ratio(c, h.at(on)) >= 4.0);
    h.put(Role::Knob, |h| if light { h.at(Role::DimRaised) } else { h.at(Role::Text) }, knob(Role::Track));
    h.put(Role::KnobLow, |h| if light { h.at(Role::DimRaised) } else { h.at(Role::Text2) }, knob(Role::TrackLow));
    h.put(Role::KeyFace, |h| if light { within(shade.at(1.0).rgb(), SURFACES[1]) } else { off(h.bg(), 1.72, up, shade) }, |_, c| within(c, SURFACES[i]));
    h.put(Role::KeyEdge, |h| if light { off(h.bg(), 1.9, up, shade) } else { shade.at(base.l * 0.6).rgb() }, as_is);

    // The hues are the shell's, as light as they have to be here; the second accent
    // takes the place of the one it is nearest to.
    let of = |p: Pair| if light { p.1 } else { p.0 };
    let hues = [Role::Red, Role::Orange, Role::Yellow, Role::Green, Role::Teal, Role::Blue, Role::Sky, Role::Violet, Role::Pink, Role::Peach];
    let second = from.accents.get(1).map(|c| Lch::of(*c)).filter(|c| c.c > 0.05).and_then(|c| {
        let near = hues.into_iter().map(|r| (r, Lch::of(of(r.of(&NOSBAR))).turn(c))).min_by(|a, b| a.1.total_cmp(&b.1));
        // The ones of the tasks are told from one another: they stay.
        near.filter(|(r, _)| [Role::Orange, Role::Teal, Role::Blue].contains(r))
    });
    for role in hues {
        let from = if second.is_some_and(|(r, _)| r == role) { from.accents[1] } else { of(role.of(&NOSBAR)) };
        let easy = |h: &Half, c: u32| moved(c, up, |c| ratio(c, h.at(Role::CommonHover)) >= EASY);
        h.put(role, |h| easy(h, from), |h, c| h.read(c, Kind::Read));
    }
    h.put(Role::Danger, |h| h.read(of(NOSBAR.danger), Kind::Raised), |h, c| h.read(c, Kind::Raised));

    // The accents: seen on a card and on the window, each with an ink that reads on it.
    let accents: Vec<u32> = from.accents.iter().map(|c| moved(*c, up, |c| h.under().iter().all(|on| ratio(c, *on) >= SEEN))).collect();
    let ink_for = |c: u32| {
        let night = Lch { l: 0.17, c: 0.02, ..Lch::of(c) }.rgb();
        // White in light and dark at night, as the shell's; then the other one. Between
        // the two there is a band where only pure black reads.
        let all = if light { [0xffffff, night, 0] } else { [night, 0xffffff, 0] };
        all.into_iter().find(|ink| ratio(*ink, c) >= READ).unwrap_or(0)
    };
    let first = accents.first().copied();
    h.put(Role::OnAccent, |_| first.map_or(of(NOSBAR.on_accent), ink_for), |_, ink| first.filter(|c| ratio(ink, *c) < READ).map_or(ink, ink_for));
    let said = h.side.roles.contains_key(&Role::OnAccent).then(|| h.at(Role::OnAccent));
    for (n, (asked, used)) in from.accents.iter().zip(&accents).enumerate() {
        if n < from.own_accents {
            h.note(What::Accent(n), *asked, *used);
        }
    }
    let old = std::mem::take(&mut h.t.accents);
    let all = accents.iter().enumerate().map(|(n, c)| {
        let on = said.filter(|ink| ratio(*ink, *c) >= READ).unwrap_or_else(|| ink_for(*c));
        let was = old.get(n).map_or(((*c, *c), (on, on)), |h| (h.color, h.on));
        let both = |was: Pair, now: u32| if light { (was.0, now) } else { (now, was.1) };
        Hue { name: Hue::ORDER[n], gnome: old.get(n).map_or_else(|| gnome(*c), |h| h.gnome), color: both(was.0, *c), on: both(was.1, on) }
    });
    h.t.accents = Cow::Owned(all.collect());

    // A tint of the accent, with its name on it.
    let soft = h.side.soft.unwrap_or(if light { 0.18 } else { 0.22 });
    let reads = |k: f32| {
        accents.iter().all(|c| {
            let ink = if glass { ink_on(*c, h.at(Role::CommonHover), up, super::GLASS_INK) } else { ink_on(*c, h.at(Role::Raised), up, READ) };
            h.under().iter().all(|on| ratio(h.at(Role::Text), mix(*c, *on, k)) >= READ && ratio(ink, mix(*c, *on, k)) >= READ)
        })
    };
    let soft = std::iter::successors(Some(soft), |k| (*k > 0.05).then_some(k - 0.02)).find(|k| reads(*k)).unwrap_or(0.05);
    if light { h.t.soft.1 = soft } else { h.t.soft.0 = soft }
    (h.t, h.nudges)
}

/// `k` of `c` over `on`, as the shell mixes them.
fn mix(c: u32, on: u32, k: f32) -> u32 {
    let m = Color::hex(c).mix(Color::hex(on), k);
    u32::from(m.r) << 16 | u32::from(m.g) << 8 | u32::from(m.b)
}

/// An accent when it is what is read on `on` (`theme::notch_ink_on`).
pub(super) fn ink_on(accent: u32, on: u32, up: bool, least: f64) -> u32 {
    moved(accent, up, |c| ratio(c, on) >= least)
}

/// The nearest of GNOME's nine.
fn gnome(rgb: u32) -> &'static str {
    let c = Lch::of(rgb);
    if c.c < 0.045 {
        return "slate";
    }
    let all = ["blue", "teal", "green", "yellow", "orange", "red", "pink", "purple"];
    let near = all.into_iter().filter_map(|n| Some((n, Lch::of(super::notch_palette(n)?.0).turn(c)))).min_by(|a, b| a.1.total_cmp(&b.1));
    near.map_or("blue", |(n, _)| n)
}

/// All the colors of a theme, and which of the ones asked for had to move.
pub fn make(skin: &Skin) -> Made {
    let (mut tones, mut nudges, mut surface, mut veils) = (NOSBAR.clone(), Vec::new(), skin.surface, veil::OWN);
    let to = |v: &mut f32, (least, most): (f32, f32)| *v = v.clamp(least, most);
    to(&mut surface.opacity, Surface::OPACITY);
    to(&mut surface.blur, Surface::BLUR);
    to(&mut surface.highlight, Surface::HIGHLIGHT);
    tones.accents = Cow::Borrowed(&[]);
    for light in [false, true] {
        let done = half(skin, light, tones, &surface, &mut veils);
        tones = done.0;
        nudges.extend(done.1);
    }
    // One half for the two.
    if skin.modes != Modes::Both {
        let light = skin.modes == Modes::Light;
        let same = |p: Pair| if light { (p.1, p.1) } else { (p.0, p.0) };
        tones.bg = same(tones.bg);
        for role in Role::ALL {
            let c = same(role.of(&tones)).0;
            role.put(&mut tones, false, c);
            role.put(&mut tones, true, c);
        }
        tones.accents.to_mut().iter_mut().for_each(|h| (h.color, h.on) = (same(h.color), same(h.on)));
        tones.soft = if light { (tones.soft.1, tones.soft.1) } else { (tones.soft.0, tones.soft.0) };
        nudges.retain(|n| n.light == light);
        for c in [&mut veils.card, &mut veils.common, &mut veils.hover, &mut veils.raised, &mut veils.rest] {
            *c = same(*c);
        }
    }
    Made { tones, nudges, surface, veils }
}

/// The same theme with more contrast: 7 to 1 for what is read.
pub fn sharp(t: &Tones) -> Tones {
    let side = |light: bool| {
        let of = |p: Pair| if light { p.1 } else { p.0 };
        let (up, was) = (!light, Lch::of(of(t.bg)));
        let bg = within(of(t.bg), if light { (0.92, 1.0) } else { (0.0, 0.004) });
        let shade = Lch { c: was.c.min(0.03), ..was };
        let [pane, common, hover, raised] = if light { [1.09, 1.18, 1.28, 1.33] } else { [1.10, 1.21, 1.40, 1.48] }.map(|k| off(bg, k, up, shade));
        let ink = Lch { c: was.c.min(0.02), ..was };
        ([bg, pane, common, hover, raised], if up { 0xffffff } else { 0 }, off(raised, 7.8, up, ink), off(common, 7.1, up, ink), off(raised, 3.1, up, ink))
    };
    let (d, l) = (side(false), side(true));
    let two = |i: usize| (d.0[i], l.0[i]);
    let s = Sharp { surfaces: [two(0), two(1), two(2), two(3), two(4)], text: (d.1, l.1), text2: (d.2, l.2), text3: (d.3, l.3), yellow: t.yellow, line: (d.4, l.4) };
    Tones { on_accent: (0x000000, 0xffffff), ..sharper(t, &s) }
}

/// The second one of two accents, or none: the farthest hue of some that is not the
/// first.
pub fn far_from(first: u32, all: &[u32]) -> Option<u32> {
    let c = Lch::of(first);
    all.iter().copied().filter(|o| Lch::of(*o).c > 0.05 && apart(first, *o) > 0.1).max_by(|a, b| Lch::of(*a).turn(c).total_cmp(&Lch::of(*b).turn(c)))
}

#[cfg(test)]
mod tests {
    use super::super::palette::{soft_accent_for, Palette};
    use super::*;

    /// The numbers of a generator that is always the same.
    pub fn any(seed: &mut u64) -> u32 {
        *seed ^= *seed << 13;
        *seed ^= *seed >> 7;
        *seed ^= *seed << 17;
        (*seed >> 20) as u32 & 0xff_ffff
    }

    fn of(p: Pair, light: bool) -> u32 {
        if light { p.1 } else { p.0 }
    }

    /// What the tests of `palette` ask of the shell's own, of any theme.
    fn all_reads(what: &str, t: &Tones) {
        for light in [false, true] {
            let what = format!("{what} {}", if light { "light" } else { "dark" });
            let on = |p: Pair| of(p, light);
            let read = [("text", t.text), ("text2", t.text2), ("dim", t.dim), ("dim_raised", t.dim_raised), ("danger", t.danger), ("red", t.red), ("orange", t.orange), ("yellow", t.yellow),
                ("green", t.green), ("teal", t.teal), ("blue", t.blue), ("sky", t.sky), ("violet", t.violet), ("pink", t.pink), ("peach", t.peach)];
            for s in [t.bg, t.pane, t.common, t.common_hover] {
                for (name, c) in read {
                    assert!(ratio(on(c), on(s)) >= READ, "{what}: {name} {:06x} on {:06x} {:.2}", on(c), on(s), ratio(on(c), on(s)));
                }
            }
            for (name, c) in [("text", t.text), ("dim_raised", t.dim_raised), ("danger", t.danger)] {
                assert!(ratio(on(c), on(t.raised)) >= READ, "{what}: {name} on raised");
            }
            for s in [t.bg, t.pane] {
                assert!(ratio(on(t.text3), on(s)) >= READ, "{what}: text3 {:.2}", ratio(on(t.text3), on(s)));
            }
            assert!(ratio(on(t.text), on(t.key_face)) >= READ, "{what}: a key");
            // Each surface is told from the one before it, and a switch from its card.
            for w in [t.bg, t.pane, t.common, t.common_hover, t.raised].windows(2) {
                assert!(ratio(on(w[0]), on(w[1])) >= 1.04, "{what}: {:06x} {:06x}", on(w[0]), on(w[1]));
            }
            for (track, knob) in [(t.track, t.knob), (t.track_low, t.knob_low)] {
                assert!(ratio(on(knob), on(track)) >= 4.0 && ratio(on(track), on(t.pane)) >= 1.08, "{what}: a switch");
            }
            assert!(ratio(on(t.line), on(t.bg)) >= 1.3, "{what}: line");
            let tags = [t.pink, t.peach, t.yellow, t.green, t.sky, t.violet].map(on);
            for (n, a) in tags.iter().enumerate() {
                assert!(tags[..n].iter().all(|b| apart(*a, *b) >= 0.03), "{what}: tag {n} {tags:06x?}");
            }
            for h in t.accents.iter() {
                let (a, up) = (on(h.color), !light);
                assert!(ratio(on(h.on), a) >= READ, "{what}: on {a:06x} {:06x}", on(h.on));
                let ink = ink_on(a, on(t.raised), up, READ);
                for s in [t.bg, t.pane] {
                    assert!(ratio(a, on(s)) >= SEEN, "{what}: accent {a:06x}");
                    let tint = mix(a, on(s), on_f(t.soft, light));
                    assert!(ratio(ink, tint) >= READ && ratio(on(t.text), tint) >= READ, "{what}: {a:06x} on its tint");
                }
                for s in [t.bg, t.pane, t.common, t.common_hover, t.raised] {
                    assert!(ratio(ink, on(s)) >= READ, "{what}: ink {ink:06x}");
                }
                let c = |p: Pair| Color::hex(on(p));
                let (soft, over) = soft_accent_for(Color::hex(a), c(t.pane), c(t.common), c(t.raised), c(t.text));
                for s in [soft, over] {
                    let s = u32::from(s.r) << 16 | u32::from(s.g) << 8 | u32::from(s.b);
                    assert!(ratio(on(t.text), s) >= READ, "{what}: a name on what is on, {a:06x} {s:06x}");
                }
            }
        }
    }
    fn on_f(p: (f32, f32), light: bool) -> f32 {
        if light { p.1 } else { p.0 }
    }

    fn of_two(background: u32, accent: u32) -> Skin {
        let mut s = Skin::default();
        *s.side_mut(is_light(background)) = Side { background: Some(background), accents: vec![accent], ..Side::default() };
        s
    }

    /// Any two colors there are, or three, make a theme where all is read.
    #[test]
    fn any_two_colors_make_a_theme_that_reads() {
        let mut seed = 0x9e37_79b9_7f4a_7c15;
        let ends = [0x000000, 0xffffff, 0x808080, 0xff0000, 0x00ff00, 0x0000ff, 0xffff00, 0x00ffff, 0xff00ff];
        let pairs = ends.into_iter().flat_map(|a| ends.map(|b| (a, b))).collect::<Vec<_>>();
        let all = pairs.into_iter().chain((0..600).map(|_| (any(&mut seed), any(&mut seed)))).collect::<Vec<_>>();
        for (n, (bg, accent)) in all.into_iter().enumerate() {
            let mut skin = of_two(bg, accent);
            if n % 3 == 0 {
                skin.side_mut(is_light(bg)).accents.push(bg.rotate_left(8) & 0xff_ffff ^ accent);
            }
            // The other way round too: that background in the wrong half.
            if n % 5 == 0 {
                skin = Skin { dark: skin.light, light: skin.dark, ..skin };
            }
            let made = make(&skin);
            all_reads(&format!("{bg:06x} {accent:06x}"), &made.tones);
            // Whatever moved is told, and it is what is used.
            for n in &made.nudges {
                assert_ne!(n.asked, n.used);
                match n.what {
                    What::Background => assert_eq!(of(made.tones.bg, n.light), n.used),
                    What::Accent(i) => assert_eq!(of(made.tones.accents[i].color, n.light), n.used),
                    What::Role(r) => assert_eq!(of(r.of(&made.tones), n.light), n.used),
                }
            }
            let light = skin.light.background.is_some();
            let kept = of(made.tones.bg, light) == bg;
            assert_eq!(kept, !made.nudges.iter().any(|n| n.what == What::Background), "{bg:06x}");
        }
    }

    /// So does any color put by hand in any place, and it says so when it moves.
    #[test]
    fn a_color_by_hand_is_kept_or_moved_in_sight() {
        let mut seed = 0x1234_5678_9abc_def1;
        for _ in 0..200 {
            let mut skin = of_two(any(&mut seed), any(&mut seed));
            for (n, role) in Role::ALL.iter().enumerate() {
                if any(&mut seed) as usize % Role::ALL.len() < 4 || n == any(&mut seed) as usize % 30 {
                    skin.side_mut(any(&mut seed) & 1 == 0).roles.insert(*role, any(&mut seed));
                }
            }
            let made = make(&skin);
            for light in [false, true] {
                let t = &made.tones;
                for (role, asked) in &skin.side(light).roles {
                    let used = of(role.of(t), light);
                    let told = made.nudges.iter().find(|n| n.light == light && n.what == What::Role(*role));
                    assert_eq!(told.map(|n| (n.asked, n.used)), (used != *asked).then_some((*asked, used)), "{role:?}");
                }
                let on = |p: Pair| of(p, light);
                let hover = if light { READ } else { 4.0 };
                for (s, least) in [(t.bg, READ), (t.pane, READ), (t.common, READ), (t.common_hover, hover)] {
                    for c in [t.text, t.text2, t.dim, t.dim_raised, t.danger, t.red, t.orange, t.yellow, t.green, t.teal, t.blue, t.sky, t.violet, t.pink, t.peach] {
                        assert!(ratio(on(c), on(s)) >= least, "{:06x} on {:06x}: {skin:?}", on(c), on(s));
                    }
                }
                for h in t.accents.iter() {
                    assert!(ratio(on(h.on), on(h.color)) >= READ, "{:06x} on {:06x}", on(h.on), on(h.color));
                }
            }
        }
    }

    /// The shell's own go through it as they are: they are themes like the others.
    #[test]
    fn the_ones_of_the_shell_come_out_as_they_went_in() {
        for p in Palette::ALL {
            let made = make(&Skin::of(*p));
            assert!(made.nudges.is_empty(), "{p:?}: {:?}", made.nudges);
            let t = p.plain();
            assert_eq!((made.tones.bg, made.tones.soft), (t.bg, t.soft));
            for role in Role::ALL {
                // Its veils are not said: they are of the hue of its background.
                if *p == Palette::Glass && role.is_veil() {
                    let near = |c: (u32, u32)| (0..24).step_by(8).all(|i| ((c.0 >> i & 255) as i32 - (c.1 >> i & 255) as i32).abs() <= 6);
                    let (a, b) = (role.of(&made.tones), role.of(&t));
                    assert!(near((a.0, b.0)) && near((a.1, b.1)), "{role:?} {a:06x?} {b:06x?}");
                    continue;
                }
                assert_eq!(role.of(&made.tones), role.of(&t), "{p:?} {role:?}");
            }
            assert_eq!(made.tones.accents.iter().map(|h| h.color).collect::<Vec<_>>(), t.accents.iter().map(|h| h.color).collect::<Vec<_>>());
        }
    }

    /// With more contrast, 7 to 1.
    #[test]
    fn with_more_contrast_any_theme_reads_at_seven() {
        let mut seed = 0xdead_beef_cafe_f00d;
        for _ in 0..200 {
            let (bg, accent) = (any(&mut seed), any(&mut seed));
            let t = sharp(&make(&of_two(bg, accent)).tones);
            for light in [false, true] {
                let on = |p: Pair| of(p, light);
                let what = format!("{bg:06x} {accent:06x} {light}");
                for s in [t.bg, t.pane, t.common, t.common_hover, t.raised] {
                    for (n, c) in [t.text, t.text2, t.dim, t.dim_raised, t.danger, t.red, t.orange, t.yellow, t.green, t.teal, t.blue, t.sky, t.violet, t.pink, t.peach].into_iter().enumerate() {
                        assert!(ratio(on(c), on(s)) >= 7.0, "{what}: {n} {:06x} on {:06x} {:.2}", on(c), on(s), ratio(on(c), on(s)));
                    }
                    for c in [t.line, t.dots, t.track, t.track_low] {
                        assert!(ratio(on(c), on(s)) >= 3.0, "{what}: line");
                    }
                }
                for s in [t.bg, t.pane, t.common] {
                    assert!(ratio(on(t.text3), on(s)) >= 7.0, "{what}: text3");
                }
                assert!(ratio(on(t.knob), on(t.track)) >= 3.0, "{what}: knob");
            }
        }
    }

    /// Of glass, with any two colors: what is read is read on everything its veils can
    /// look like, over the worst body there can be, with any accent of theirs.
    #[test]
    fn a_theme_of_glass_reads_over_anything() {
        let mut seed = 0x0bad_cafe_1234_5678;
        let known = [(0x000000, 0x60a5fa), (0x10141a, 0x7cc4a1), (0x2e3440, 0x81a1c1), (0xffffff, 0x2f6fe0), (0xfdf6e3, 0x268bd2), (0xff0000, 0xffff00), (0x808080, 0x808080)];
        let all: Vec<_> = known.into_iter().chain((0..300).map(|_| (any(&mut seed), any(&mut seed)))).collect();
        for (n, (bg, accent)) in all.into_iter().enumerate() {
            let mut skin = of_two(bg, accent);
            skin.surface = Surface { opacity: (n % 5) as f32 * 0.25, veil: 1.0 - (n % 3) as f32 * 0.3, ..Surface::GLASS };
            // A veil of any color too.
            if n % 4 == 3 {
                let role = [Role::Pane, Role::Common, Role::CommonHover, Role::Raised][n / 4 % 4];
                skin.side_mut(n % 8 == 3).roles.insert(role, any(&mut seed));
            }
            let made = make(&skin);
            assert!((0.2..=1.0).contains(&made.surface.opacity), "{bg:06x}");
            for light in [false, true] {
                let what = format!("{bg:06x} {accent:06x} {light}");
                let (t, on) = (&made.tones, |p: Pair| of(p, light));
                let body = Color::hex(on(veil::BODY));
                let v = |v: Veil| made.veils.of(v, light, made.surface.veil);
                let card = laid(v(Veil::Card), body);
                let looks = [body, card, laid(v(Veil::Common), card), laid(v(Veil::Common), body), laid(v(Veil::Hover), card)].map(rgb_of);
                let read = [t.text, t.text2, t.dim, t.dim_raised, t.danger, t.red, t.orange, t.yellow, t.green, t.teal, t.blue, t.sky, t.violet, t.pink, t.peach];
                for s in looks {
                    for (n, c) in read.into_iter().enumerate() {
                        assert!(ratio(on(c), s) >= READ, "{what}: {n} {:06x} on {s:06x} {:.2}", on(c), ratio(on(c), s));
                    }
                }
                for s in [card, body].map(|b| rgb_of(laid(v(Veil::Raised), b))) {
                    for c in [t.text, t.dim_raised, t.danger] {
                        assert!(ratio(on(c), s) >= READ, "{what}: {:06x} on raised {s:06x} {:.2}", on(c), ratio(on(c), s));
                    }
                }
                let a = &t.accents[0];
                assert!(ratio(on(a.on), on(a.color)) >= READ && ratio(on(a.color), rgb_of(body)) >= SEEN, "{what}: the accent");
            }
        }
    }

    /// One half for the two: the same in dark and in light.
    #[test]
    fn a_theme_of_one_half_is_the_same_in_both() {
        let mut skin = of_two(0x10141a, 0x7cc4a1);
        skin.modes = Modes::Dark;
        let t = make(&skin).tones;
        assert_eq!(t.bg, (0x10141a, 0x10141a));
        assert!(Role::ALL.iter().all(|r| r.of(&t).0 == r.of(&t).1));
        assert_eq!(t.accents[0].color, (0x7cc4a1, 0x7cc4a1));
    }

    /// What a theme takes to be worked out, which it is each time the pointer moves
    /// over a color, and what a view pays to ask for one of its colors.
    #[test]
    #[ignore = "prints times"]
    fn what_a_theme_costs() {
        use std::time::Instant;
        let mut seed = 7;
        let all: Vec<Skin> = (0..500).map(|_| of_two(any(&mut seed), any(&mut seed))).collect();
        let t = Instant::now();
        let n: usize = all.iter().map(|s| make(s).nudges.len()).sum();
        println!("a theme: {:.0} us ({n})", t.elapsed().as_secs_f64() * 1e6 / 500.0);
        let slug = super::super::store::create(Skin { name: "Costs".into(), ..all[0].clone() }).unwrap();
        for p in [Palette::Nosbar, Palette::parse(&slug).unwrap()] {
            super::super::scoped_palette(Some(p));
            let t = Instant::now();
            let sum: u32 = (0..100_000).map(|_| u32::from(super::super::tone(|t| t.text).r)).sum();
            println!("a color of {}: {:.0} ns ({sum})", p.as_str(), t.elapsed().as_secs_f64() * 1e9 / 100_000.0);
        }
        super::super::scoped_palette(None);
        super::super::store::remove(&slug).unwrap();
    }
}
