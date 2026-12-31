//! The picture behind a pane of glass, as the pane shows it: `deep`, frosted
//! and toned (the body, which is a copy of it), and `clear`, almost as it is
//! (what the rim bends). Making one takes the time of many frames: it is never
//! done on the UI's thread.
//!
//! The glass is clear: what is behind is seen with its shapes and its colors, stronger
//! than they are, out of focus and some of the way to a gray (`Through`); there is no
//! ceiling, and what is bright stays bright. What is written on it is read by its ink
//! (`glass::ink`) and by the shade each letter has under it (`glass::halo`), and not by
//! what the pane hides.
//!
//! Over what is of the other side it goes further (`Recipe::smoke`): the dark one is smoked, so
//! that a light ink reads over a white window, and the light one milky, so that a dark one does
//! over a black one.
//!
//! With less than all its depth (`Recipe::clear`) it goes to the frosted one, where no
//! pixel of `deep` is lighter (light: darker) than `LIMIT`, whatever there is behind:
//! there it says where the shapes are by spending on them all the light it has, and
//! their color.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

/// The most light there is in a body, in the dark; the least, in light: relative
/// luminances. With the grain, #464646 and #c6c6c6.
pub const LIMIT: [f32; 2] = [0.0585, 0.570];
/// With more contrast.
const SHARP: [f32; 2] = [0.012, 0.86];
/// And never this near the other end: glass over black is still seen.
const LEAST: [f32; 2] = [0.0050, 0.925];
/// What a piece with more body than the pane goes to, in the dark and in light.
pub const TINT: [u32; 2] = [0xff16_100e, 0xfffc_f8f6];
/// The gray that glass goes to, in the dark and in light, and how much of the way: a lens,
/// that hides nothing, and the pane that is `OWN` of the way from it. From there on it is held
/// in too (`LIMIT`).
/// In the dark it goes further and to a deeper one: over a light gray wallpaper it is still the
/// dark one of the two.
const GRAY: [f32; 2] = [60.0, 236.0];
const WAY: [(f32, f32); 2] = [(0.10, 0.42), (0.10, 0.33)];
/// The same of a dark one that is all smoked (`Recipe::smoke`): over a light gray wallpaper a
/// light ink reads on it, and the shapes behind it and their colors are still there.
const SMOKED: (f32, f32) = (20.0, 0.66);
/// And how much color is left in it: with all of it what is behind would be as pure as ink.
const SMOKED_HUE: f32 = 0.86;
/// The same in light (milk): where what is behind is dark a dark ink has to read on it too, and it
/// is never less light than this (`veil::BODY`, the darkest that the colors of a theme are read on),
/// and a bit more by how light that is; how softly one ends and the other begins. What is light
/// enough by itself, a light gray and up, is as clear as with none.
const MILK: (f32, f32, f32) = (198.0, 0.09, 12.0);
/// How the two go with its depth: later than all it has, down to the shell's own (`OWNED` of the way
/// from a lens to a whole pane), or what is written on a control of Ajustes over a light wallpaper
/// is under 4.5. From there to the lens they go as fast all the way, and are nothing at the end: what
/// is on the glass is told by itself by then (`theme::clearer`), and its ink turns where the pane is
/// of the other side. As before down to the end, the last step of who moved it took six parts in ten
/// of them at once, and the whole shell went from dark to light.
const LAST: f32 = 0.2;
const OWNED: f32 = 0.6;
/// How much color is left of what there was, in each of the two.
const HUE: [(f32, f32); 2] = [(0.92, 1.13), (0.92, 1.05)];
/// A piece of glass on the pane that is clearer than it: how much of the way from `deep` to
/// `clear`, of 256. And one with a little more body, for what has a label on it
/// (`deepen`): in the dark and in light.
pub const CLEARER: u32 = 128;
pub const BODY_LABEL: [u32; 2] = [36, 40];
/// Under this much of its depth it is not clear at all, and how far from clear to there the
/// pane starts to be held in. The shell's own is a bit nearer to the lens (`Surface::GLASS`).
const FROSTED: f32 = 0.6;
const OWN: f32 = 1.0 / 3.0;
/// The light of a room that has no color, a gray wallpaper: the one of thick glass,
/// that is cold.
const COLD: [f32; 3] = [0.76, 1.0, 1.36];
/// What is behind is made at one part in this many of its size.
const Q: usize = 4;

/// What the theme asks of the glass.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Recipe {
    pub light: bool,
    /// How frosted the body is: sigma, logical px.
    pub frost: f32,
    /// How much comes through: 1.0 all, a clear lens; `FROSTED`, within `LIMIT`; and from
    /// there down, times that ceiling (light: how far from white the floor is).
    pub depth: f32,
    /// A color in the light of the room, and how much of it: sRGB.
    pub tint: ([u8; 3], f32),
    /// The light in the rim, 1.0 at rest.
    pub glow: f32,
    /// More contrast: hardly glass, and no rim.
    pub sharp: bool,
    /// How much of a smoked one it is in the dark, and of a milky one in light, 0..=1.
    pub smoke: f32,
}
impl Default for Recipe {
    fn default() -> Self {
        Self { light: false, frost: 5.0, depth: 0.87, tint: ([0; 3], 0.0), glow: 1.0, sharp: false, smoke: 0.0 }
    }
}
impl Recipe {
    /// How far from a lens it is to the frosted one, 0..=1.
    fn thick(&self) -> f32 {
        if self.sharp { 1.0 } else { ((1.0 - self.depth) / (1.0 - FROSTED)).clamp(0.0, 1.0) }
    }
    /// How clear it is, 0..=1: none of the ceiling, or all of it.
    pub fn clear(&self) -> f32 {
        1.0 - ((self.thick() - OWN) / (1.0 - OWN)).clamp(0.0, 1.0)
    }
    /// What it does to a color. `tint`: the gray it goes to, 0..=1.
    fn through(&self, tint: [f32; 3]) -> Through {
        let k = (self.thick() / OWN).clamp(0.0, 1.0);
        // The smoke and the milk are what the ink is read by.
        let last = if k > OWNED - 1e-3 { k.powf(LAST) } else { OWNED.powf(LAST) * k / OWNED };
        let deep = k + (last - k) * self.smoked();
        let ((lens, pane), (least, most)) = (WAY[usize::from(self.light)], HUE[usize::from(self.light)]);
        let pane = pane + (SMOKED.1 - pane) * self.smoked();
        let most = most + (SMOKED_HUE - most) * self.smoked();
        let way = lens + (pane - lens) * deep;
        let milk = if self.light && !self.sharp { self.smoke.clamp(0.0, 1.0) * last } else { 0.0 };
        Through { keep: 1.0 - way, hue: least + (most - least) * k, add: tint.map(|v| v * 255.0 * way), own: self.gray() * way, milk }
    }
    fn smoked(&self) -> f32 {
        if self.light { 0.0 } else { self.smoke.clamp(0.0, 1.0) }
    }
    /// The gray it goes to, 0..=255.
    fn gray(&self) -> f32 {
        GRAY[usize::from(self.light)] + (SMOKED.0 - GRAY[0]) * self.smoked()
    }
    /// The sigma of its frost, px.
    fn sigma(&self, scale: f32) -> f32 {
        // With more contrast nothing is seen through it but some light.
        if self.sharp { 36.0 * scale } else { self.frost.clamp(0.0, 40.0) * scale }
    }
    /// The ceiling of its body (light: the floor).
    pub fn limit(&self) -> f32 {
        let (m, k) = (usize::from(self.light), (0.2 + (self.depth - 0.2) * 0.8 / (FROSTED - 0.2)).clamp(0.2, 1.0));
        let most = if self.sharp { SHARP[m] } else { LIMIT[m] };
        if self.light { 1.0 - (1.0 - most) * k } else { most * k }
    }
}

/// What clear glass does to a color, in sRGB steps of 255: what it keeps of its light and of
/// its color, and what there is of its own.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Through {
    pub keep: f32,
    pub hue: f32,
    pub add: [f32; 3],
    /// How light `add` is, and how much of `MILK` there is in it.
    own: f32,
    milk: f32,
}
impl Through {
    /// A lens: nearly nothing.
    pub fn lens(light: bool) -> Self {
        let m = usize::from(light);
        Self { keep: 1.0 - WAY[m].0, hue: HUE[m].0, add: [GRAY[m] * WAY[m].0; 3], own: GRAY[m] * WAY[m].0, milk: 0.0 }
    }
    /// How smoked it is, 0..=1: by the gray it goes to.
    pub fn smoked(&self) -> f32 {
        let way = (1.0 - self.keep).max(0.01);
        ((GRAY[0] - self.own / way) / (GRAY[0] - SMOKED.0)).clamp(0.0, 1.0)
    }
    /// What there is of gray in it, of a color as light as `l`: what its hue has not, and the milk.
    #[inline(always)]
    pub fn gray(&self, l: f32) -> f32 {
        let (least, more, soft) = MILK;
        let lacks = least + more * l - (self.keep * l + self.own);
        let t = lacks + soft;
        let t = if t > 0.0 { t } else { 0.0 };
        let t = if t < 2.0 * soft { t } else { 2.0 * soft };
        let past = if lacks > soft { lacks - soft } else { 0.0 };
        l * (self.keep - self.hue) + (t * t / (4.0 * soft) + past) * self.milk
    }
    #[inline(always)]
    pub fn of(&self, c: [f32; 3]) -> [f32; 3] {
        let gray = self.gray(0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2]);
        let one = |i: usize| {
            let v = c[i] * self.hue + gray + self.add[i];
            let v = if v > 0.0 { v } else { 0.0 };
            if v < 255.0 { v } else { 255.0 }
        };
        [one(0), one(1), one(2)]
    }
    #[inline(always)]
    pub fn px(&self, p: u32) -> u32 {
        let c = self.of([p & 255, p >> 8 & 255, p >> 16 & 255].map(|v| v as i32 as f32));
        whole(c[0] + 0.5) as u32 | (whole(c[1] + 0.5) as u32) << 8 | (whole(c[2] + 0.5) as u32) << 16 | 0xff00_0000
    }
}

/// One that has no pixels: how much ink there is in the body and in the rim,
/// 0..=1, and which. What is left of the body is for the blur of the compositor.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Veil {
    pub body: f32,
    pub rim: f32,
    pub ink: [u8; 3],
}

/// RGBA in a u32, R in the lowest byte, opaque.
#[derive(Clone, Debug)]
pub struct Behind {
    /// No two pictures have the same one.
    pub id: u64,
    /// Where on the output its first pixel is.
    pub at: (i32, i32),
    pub w: usize,
    pub h: usize,
    pub light: bool,
    pub glow: f32,
    pub sharp: bool,
    /// The light of the room, sRGB: what the rim has where nothing is behind.
    pub room: [f32; 3],
    /// The lightness of what is behind that takes all the light of the body: `Lamp::levels`.
    pub levels: (f32, f32),
    /// What it does to a color, and how much of it is that and not the frosted one.
    pub through: Through,
    pub clears: f32,
    /// The same one in every theme.
    pub clear: Arc<Vec<u32>>,
    pub deep: Vec<u32>,
    /// It has no pixels: the compositor blurs what is behind.
    pub veil: Option<Veil>,
    /// It is only for a moment: a better one is being made.
    pub soon: bool,
    /// `cells`, once somebody asked for them.
    pub cells: OnceLock<Arc<super::ink::Cells>>,
}

fn next() -> u64 {
    static LAST: AtomicU64 = AtomicU64::new(1);
    LAST.fetch_add(1, Ordering::Relaxed)
}

impl Behind {
    /// What `px` (`w`x`h`, at `at` on an output that has `scale` px for each
    /// logical one) is behind the glass. `room`: the light of the wallpaper
    /// (`ambient`), for a region of something else.
    pub fn of(px: &[u32], (w, h): (usize, usize), at: (i32, i32), scale: f32, r: &Recipe, room: Option<[f32; 3]>) -> Self {
        Ground::of(px, (w, h), at, scale, r, room).glass(r, None)
    }

    /// The same of a picture that already is at one part in `Q` of its size. `levels`:
    /// the ones of each of its cells, or what two panes of the same place show of it
    /// would not be the same where they meet.
    pub fn of_cells(cells: &[u32], (sw, sh): (usize, usize), at: (i32, i32), scale: f32, r: &Recipe, room: Option<[f32; 3]>, levels: Option<Vec<[f32; 3]>>) -> Self {
        assert_eq!(cells.len(), sw * sh);
        let (w, h) = (sw * Q, sh * Q);
        let room = tinted(room.unwrap_or_else(|| ambient(cells)), r.tint);
        let q = grid(r, scale);
        let small = shrunk(cells, sw, sh, q / Q);
        let levels = levels.map(|l| fewer(&l, (sw, sh), q / Q));
        let clear = enlarged(cells, (sw, sh));
        let through = Tone::tinted(r, room).2;
        let (deep, levels) = deep(small, (sw.div_ceil(q / Q), sh.div_ceil(q / Q)), q, &clear, (w, h), at, scale, r, room, levels);
        Self { id: next(), at, w, h, light: r.light, glow: r.glow, sharp: r.sharp, room: room_light(room), levels, through, clears: r.clear(), clear: Arc::new(clear), deep, veil: None, soon: false, cells: Default::default() }
    }

    /// Something that can't be looked at: its color, in the light of the room.
    pub fn flat(px: u32, (w, h): (usize, usize), at: (i32, i32), r: &Recipe, room: Option<[f32; 3]>) -> Self {
        let px = px | 0xff00_0000;
        let room = tinted(room.unwrap_or_else(|| ambient(&[px])), r.tint);
        let tone = Tone { levels: (0.0, 1.0), ..Tone::of(&[linear(px)], r, room) };
        let one = [tone.of_light(linear(px)); 1];
        Self { id: next(), at, w, h, light: r.light, glow: r.glow, sharp: r.sharp, room: room_light(room), levels: tone.levels, through: tone.through, clears: r.clear(), clear: Arc::new(vec![px; w * h]), deep: grown(&one, (1, 1), Q, (w, h), at, Sheen::of(r, 1.0)), veil: None, soon: false, cells: Default::default() }
    }

    /// The same with no pixels, for the moment until there is something better: it
    /// costs nothing. Its rim has its light, and bends nothing.
    pub fn plain(px: u32, r: &Recipe, room: Option<[f32; 3]>) -> Self {
        let px = px | 0xff00_0000;
        let room = tinted(room.unwrap_or_else(|| ambient(&[px])), r.tint);
        let tone = Tone { levels: (0.0, 1.0), ..Tone::of(&[linear(px)], r, room) };
        let ink = tone.of_light(linear(px)).map(|v| (v * 255.0 + 0.5) as u8);
        Self { room: room_light(room), veil: Some(Veil { body: 1.0, rim: 1.0, ink }), ..Self::blurred(r) }
    }

    /// Nothing is known of it: the compositor blurs it, and the ink over it is
    /// what a text needs on the worst there can be.
    pub fn blurred(r: &Recipe) -> Self {
        let ink = if r.light { [246, 248, 252] } else { [14, 16, 22] };
        // As much of it as keeps the worst there can be behind, white (in light,
        // black), within the limit: what was checked against that reads here too.
        let (worst, limit) = (if r.light { 0.0 } else { 255.0 }, r.limit());
        let within = |a: f32| {
            let l = luminance(pack(ink.map(|v| f32::from(v) * a + worst * (1.0 - a))));
            if r.light { l >= limit } else { l <= limit }
        };
        let body = (60..100).map(|a| a as f32 / 100.0).find(|a| within(*a)).unwrap_or(1.0);
        let rim = if r.sharp { body } else { 0.42 };
        let veil = Veil { body, rim, ink };
        Self { id: next(), at: (0, 0), w: 0, h: 0, light: r.light, glow: r.glow, sharp: r.sharp, room: [235.0, 240.0, 250.0], levels: (0.0, 1.0), through: Through::default(), clears: 0.0, clear: Default::default(), deep: Vec::new(), veil: Some(veil), soon: false, cells: Default::default() }
    }

    /// `k` (0..=1) of the way from `a` to `b`, which are of the same place.
    pub fn mixed(a: &Self, b: &Self, k: f32) -> Option<Self> {
        if (a.at, a.w, a.h, a.light) != (b.at, b.w, b.h, b.light) || a.veil.is_some() || b.veil.is_some() {
            return None;
        }
        let k = (k.clamp(0.0, 1.0) * 256.0) as u32;
        let both = |a: &[u32], b: &[u32]| a.iter().zip(b).map(|(a, b)| lerp_px(*a, *b, k)).collect();
        Some(Self { id: next(), clear: Arc::new(both(&a.clear, &b.clear)), deep: both(&a.deep, &b.deep), ..b.shell() })
    }

    /// What there is of `wall` at a place `w`x`h`, with `sheets` over it, the lowest
    /// first: what a pane has in its first frames, before the pictures of the windows
    /// it is over come. It is a copy and a few flat colors, on the UI's thread.
    ///
    /// `room`: the light of the wallpaper. `shore`: see `Shore`. `had`: what the pane had, that is there still.
    #[allow(clippy::too_many_arguments)]
    pub fn meanwhile(wall: &Self, at: (i32, i32), (w, h): (usize, usize), scale: f32, r: &Recipe, room: [f32; 3], sheets: &[Sheet], shore: Option<&Shore>, had: Option<&Self>) -> Option<Self> {
        if wall.veil.is_some() || wall.w == 0 || wall.h == 0 || (wall.light, wall.sharp) != (r.light, r.sharp) || w == 0 || h == 0 {
            return None;
        }
        let room = tinted(room, r.tint);
        let soft = (r.sigma(scale) * 1.7).max(1.0);
        let sheen = Sheen::of(r, scale);
        // How much of each there is in a column, and in a row: in the body and in the rim.
        let between = |n: usize, from: i32, (a, b): (f32, f32), soft: f32| -> Vec<f32> {
            let ease = |t: f32| { let t = t.clamp(0.0, 1.0); t * t * (3.0 - 2.0 * t) };
            (0..n).map(|i| from as f32 + i as f32 + 0.5).map(|v| ease((v - a) / (2.0 * soft) + 0.5) * ease((b - v) / (2.0 * soft) + 0.5)).collect()
        };
        let far = shore.map(|s| (s.across(w, at.0), s.down(h, at.1)));
        /// Its columns: how much of it there is in each, the ones that have some and the
        /// ones that have nothing else.
        struct Across(Vec<f32>, (usize, usize), (usize, usize));
        impl Across {
            fn of(k: Vec<f32>) -> Self {
                let from = |least: f32| {
                    let a = k.iter().position(|v| *v >= least).unwrap_or(0);
                    (a, k.iter().rposition(|v| *v >= least).map_or(a, |b| b + 1))
                };
                let (some, all) = (from(1.0 / 256.0), from(ALL));
                Self(k, some, all)
            }
            /// `color` of each eight columns over a row, that has `k` of it.
            fn lay(&self, row: &mut [u32], k: f32, color: impl Fn(usize) -> u32) {
                let Self(ks, (from, to), all) = self;
                let (a, b) = if k >= ALL { *all } else { (*to, *to) };
                for (from, to) in [(*from, a), (b.max(a), *to)] {
                    let mut x = from;
                    while x < to {
                        let (c, end) = (color(x / 8), ((x / 8 + 1) * 8).min(to));
                        row[x..end].iter_mut().zip(&ks[x..end]).for_each(|(px, a)| *px = lerp_px(*px, c, (k * a * 256.0) as u32));
                        x = end;
                    }
                }
                let mut x = a;
                while x < b {
                    let end = ((x / 8 + 1) * 8).min(b);
                    row[x..end].fill(color(x / 8));
                    x = end;
                }
            }
        }
        const ALL: f32 = 0.998;
        struct Laid {
            deep: (Across, Vec<f32>),
            clear: (Across, Vec<f32>),
            body: [f32; 3],
            ink: u32,
        }
        let laid: Vec<Laid> = sheets
            .iter()
            .map(|s| {
                let [x0, y0, x1, y1] = s.at;
                let mut deep = (between(w, at.0, (x0, x1), soft), between(h, at.1, (y0, y1), soft));
                if let Some((across, down)) = &far {
                    deep.0.iter_mut().zip(across).for_each(|(k, s)| *k *= s);
                    deep.1.iter_mut().zip(down).for_each(|(k, s)| *k *= s);
                }
                let c = linear(s.lamp.color);
                let tone = Tone { levels: s.lamp.levels, ..Tone::of(&[c], r, room) };
                Laid { deep: (Across::of(deep.0), deep.1), clear: (Across::of(between(w, at.0, (x0, x1), 1.0)), between(h, at.1, (y0, y1), 1.0)), body: tone.of_light(c).map(|v| v * 255.0), ink: s.lamp.color | 0xff00_0000 }
            })
            .collect();
        let had = had.filter(|b| b.veil.is_none() && b.light == r.light && b.w > 0);
        const ROWS: usize = 32;
        let (mut clear, mut deep) = (vec![0u32; w * h], vec![0u32; w * h]);
        {
            let parts: Vec<_> = clear.chunks_mut(w * ROWS).zip(deep.chunks_mut(w * ROWS)).map(Mutex::new).collect();
            // From the edge on it is the last pixel there is.
            let left = (wall.at.0 - at.0).clamp(0, w as i32) as usize;
            let there = (wall.at.0 + wall.w as i32 - at.0).clamp(left as i32, w as i32) as usize;
            super::hands::all(parts.len(), |i| {
                let mut part = parts[i].lock().unwrap_or_else(|e| e.into_inner());
                let (clear, deep) = &mut *part;
                // The light on the sheets, that changes little from one row to the next.
                let mut colors = vec![0u32; laid.len() * w.div_ceil(8)];
                let of = |n: usize| n * w.div_ceil(8)..(n + 1) * w.div_ceil(8);
                for (j, (clear, deep)) in clear.chunks_mut(w).zip(deep.chunks_mut(w)).enumerate() {
                    let y = i * ROWS + j;
                    if j % 8 == 0 {
                        for (n, l) in laid.iter().enumerate() {
                            let white = if r.light { 255.0 } else { 0.0 };
                            colors[of(n)].iter_mut().enumerate().for_each(|(x, c)| {
                                let k = sheen.at(at.0 + x as i32 * 8 + 4, at.1 + y as i32 + 4);
                                *c = pack(l.body.map(|v| v + (white - v) * k));
                            });
                        }
                    }
                    let from = (y as i32 + at.1 - wall.at.1).clamp(0, wall.h as i32 - 1) as usize * wall.w;
                    // What a sheet covers whole is not copied: it is most of it.
                    let hides = |part: fn(&Laid) -> &(Across, Vec<f32>)| laid.iter().map(part).filter(|l| l.1[y] >= ALL).map(|l| l.0 .2).max_by_key(|(a, b)| b - a).unwrap_or((0, 0));
                    for (to, all, (a, b)) in [(&mut *clear, &*wall.clear, hides(|l| &l.clear)), (&mut *deep, &wall.deep, hides(|l| &l.deep))] {
                        let row = &all[from..][..wall.w];
                        to[..left].fill(row[0]);
                        to[there..].fill(row[wall.w - 1]);
                        for (from, end) in [(left, a.clamp(left, there)), (b.clamp(left, there), there)] {
                            if end > from {
                                to[from..end].copy_from_slice(&row[(at.0 + from as i32 - wall.at.0) as usize..][..end - from]);
                            }
                        }
                    }
                    for (n, l) in laid.iter().enumerate() {
                        let colors = &colors[of(n)];
                        l.deep.0.lay(deep, l.deep.1[y], |x| colors[x]);
                        l.clear.0.lay(clear, l.clear.1[y], |_| l.ink);
                    }
                }
            });
        }
        let mut all = Self { id: next(), at, w, h, clear: Arc::new(clear), deep, ..wall.shell() };
        if let Some(b) = had {
            all.paste(b, 24.0 * scale);
        }
        Some(all)
    }

    /// What there is of `b` in it, over what it has, softly where it ends within it.
    fn paste(&mut self, b: &Self, soft: f32) {
        let (x0, y0) = (b.at.0.max(self.at.0), b.at.1.max(self.at.1));
        let (x1, y1) = ((b.at.0 + b.w as i32).min(self.at.0 + self.w as i32), (b.at.1 + b.h as i32).min(self.at.1 + self.h as i32));
        if x0 >= x1 || y0 >= y1 {
            return;
        }
        let ends = |v: i32, (a, b): (i32, i32), (from, to): (i32, i32)| {
            let near = |d: i32, ends: bool| if ends { (d as f32 / soft).clamp(0.0, 1.0) } else { 1.0 };
            near(v - a, a > from) * near(b - 1 - v, b < to)
        };
        let across: Vec<f32> = (x0..x1).map(|x| ends(x, (x0, x1), (self.at.0, self.at.0 + self.w as i32))).collect();
        let wide = self.w;
        let (own_clear, own_deep) = (Arc::make_mut(&mut self.clear), &mut self.deep);
        for y in y0..y1 {
            let k = 256.0 * ends(y, (y0, y1), (self.at.1, self.at.1 + self.h as i32));
            let to = (y - self.at.1) as usize * wide + (x0 - self.at.0) as usize;
            let from = (y - b.at.1) as usize * b.w + (x0 - b.at.0) as usize;
            for (own, its) in [(&mut *own_clear, &*b.clear), (&mut *own_deep, &b.deep)] {
                own[to..][..across.len()].iter_mut().zip(&its[from..]).zip(&across).for_each(|((own, its), a)| *own = lerp_px(*own, *its, (k * a) as u32));
            }
        }
    }

    /// Near the shore its body is the one of `wall`, as a bar has it.
    pub fn ashore(&mut self, wall: &Self, shore: &Shore) {
        if self.veil.is_some() || wall.veil.is_some() || (wall.light, wall.sharp) != (self.light, self.sharp) {
            return;
        }
        let (across, down) = (shore.across(self.w, self.at.0), shore.down(self.h, self.at.1));
        let edges = across.iter().position(|k| *k >= 1.0).map(|a| (a, across.iter().rposition(|k| *k >= 1.0).map_or(a, |b| b + 1)));
        for (y, k) in down.iter().enumerate() {
            let there = y as i32 + self.at.1 - wall.at.1;
            if there < 0 || there >= wall.h as i32 {
                continue;
            }
            let wide = &wall.deep[there as usize * wall.w..][..wall.w];
            let row = &mut self.deep[y * self.w..][..self.w];
            let mut mix = |x: usize| {
                let at = x as i32 + self.at.0 - wall.at.0;
                if let Some(p) = usize::try_from(at).ok().and_then(|x| wide.get(x)) {
                    row[x] = lerp_px(*p, row[x], (across[x] * k * 256.0) as u32);
                }
            };
            match edges.filter(|_| *k >= 1.0) {
                // Only its ends.
                Some((a, b)) => (0..a).chain(b..self.w).for_each(&mut mix),
                None => (0..self.w).for_each(&mut mix),
            }
        }
    }

    /// All of it but the pictures.
    fn shell(&self) -> Self {
        Self { clear: Default::default(), deep: Vec::new(), cells: Default::default(), ..*self }
    }

    /// The same with other pixels, of all of it or of some rectangle: at `at`, `w`x`h`.
    pub(super) fn showing(&self, at: (i32, i32), (w, h): (usize, usize), clear: Vec<u32>, deep: Vec<u32>) -> Self {
        Self { id: next(), at, w, h, clear: Arc::new(clear), deep, ..self.shell() }
    }
    /// What there is of it in there (px of the output): x0, y0, x1, y1. None: nothing.
    pub(super) fn within(&self, [x0, y0, x1, y1]: [i32; 4]) -> Option<[i32; 4]> {
        let (x0, y0) = (x0.max(self.at.0), y0.max(self.at.1));
        let (x1, y1) = (x1.min(self.at.0 + self.w as i32), y1.min(self.at.1 + self.h as i32));
        (x0 < x1 && y0 < y1 && self.veil.is_none()).then_some([x0, y0, x1, y1])
    }

    /// It was made for that theme.
    pub fn is_of(&self, r: &Recipe) -> bool {
        (self.light, self.sharp) == (r.light, r.sharp)
    }
    /// It has all of that part of the output.
    pub fn covers(&self, [x0, y0, x1, y1]: [i32; 4]) -> bool {
        self.veil.is_some() || (x0 >= self.at.0 && y0 >= self.at.1 && x1 <= self.at.0 + self.w as i32 && y1 <= self.at.1 + self.h as i32)
    }
    pub fn bytes(&self) -> usize {
        (self.clear.len() + self.deep.len()) * 4
    }
}

/// What there is behind the glass before a theme says which one: what is frosted and what
/// is not are the same in the dark and in light, and they are most of the work.
pub struct Ground {
    at: (i32, i32),
    size: (usize, usize),
    scale: f32,
    /// How many px a cell of it has, and how frosted it is.
    q: usize,
    frost: (f32, f32),
    small: Vec<[f32; 3]>,
    room: [f32; 3],
    /// It takes much more than the rest: not kept for a theme that is not there.
    clear: Option<Arc<Vec<u32>>>,
}
impl Ground {
    pub fn of(px: &[u32], (w, h): (usize, usize), at: (i32, i32), scale: f32, r: &Recipe, room: Option<[f32; 3]>) -> Self {
        assert_eq!(px.len(), w * h);
        let q = grid(r, scale);
        let frost = frost(r, scale, q);
        let mut one = Self { at, size: (w, h), scale, q, frost, small: Vec::new(), room: room.unwrap_or_else(|| ambient(px)), clear: None };
        let small = || {
            let mut small = shrunk(px, w, h, q);
            frosted(&mut small, w.div_ceil(q), h.div_ceil(q), frost);
            small
        };
        if px.len() < LITTLE {
            (one.small, one.clear) = (small(), Some(Arc::new(softened(px, w, h))));
            return one;
        }
        std::thread::scope(|s| {
            let clear = s.spawn(|| softened(px, w, h));
            one.small = small();
            one.clear = clear.join().ok().map(Arc::new);
        });
        one
    }
    /// It is as good for that theme.
    pub fn fits(&self, r: &Recipe, size: (usize, usize), scale: f32) -> bool {
        let q = grid(r, scale);
        (self.size, self.scale, self.q, self.frost) == (size, scale, q, frost(r, scale, q))
    }
    /// The ink is back.
    pub fn rest(&mut self) {
        self.clear = None;
    }
    /// As that theme has it. `px`: the picture, if it is at hand.
    pub fn glass(&mut self, r: &Recipe, px: Option<&(dyn Fn() -> Option<Vec<u32>> + Sync)>) -> Behind {
        let ((w, h), q) = (self.size, self.q);
        let room = tinted(self.room, r.tint);
        let small = self.small.clone();
        let body = |clear: Option<&Vec<u32>>| {
            toned(small, (w.div_ceil(q), h.div_ceil(q)), q, clear.map(|px| (&px[..], SOFTENED)), (w, h), self.at, self.scale, r, room, None, self.frost.0)
        };
        let sharp = || px.and_then(|px| px()).filter(|px| px.len() == w * h).map(|px| Arc::new(softened(&px, w, h)));
        let ((deep, levels), clear) = match self.clear.clone() {
            // Clear glass is made of it.
            None if fine(r, self.scale) => {
                let clear = sharp();
                (body(clear.as_deref()), clear)
            }
            None => std::thread::scope(|s| {
                let clear = s.spawn(sharp);
                (body(None), clear.join().ok().flatten())
            }),
            had => (body(had.as_deref()), had),
        };
        // Without it the rim shows the body.
        let clear = clear.unwrap_or_else(|| Arc::new(deep.clone()));
        self.clear = Some(clear.clone());
        Behind { id: next(), at: self.at, w, h, light: r.light, glow: r.glow, sharp: r.sharp, room: room_light(room), levels, through: Tone::tinted(r, room).2, clears: r.clear(), clear, deep, veil: None, soon: false, cells: Default::default() }
    }
}

/// All that is kept of something once its picture is gone: one color, and from how dark
/// to how light it goes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Lamp {
    pub color: u32,
    pub levels: (f32, f32),
}
impl Lamp {
    /// Of a picture at one part in `Q`, `w` wide.
    pub fn of(cells: &[u32], w: usize) -> Self {
        // As it is once it is frosted: what is written on a page is a shade of it.
        const PATCH: usize = 8;
        let h = cells.len() / w.max(1);
        let small = shrunk(cells, w, h, PATCH);
        let mean = small.iter().fold([0.0f32; 3], |s, c| std::array::from_fn(|i| s[i] + c[i])).map(|v| v / small.len().max(1) as f32);
        Self { color: pack(mean.map(|v| srgb(v) * 255.0)), levels: if small.is_empty() { (0.0, 1.0) } else { levels(&small) } }
    }
    /// Of something nobody saw.
    pub fn plain(color: u32) -> Self {
        Self { color, levels: (0.0, 1.0) }
    }
}

/// A window there is no picture of yet: x0, y0, x1, y1 on its output, px.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sheet {
    pub at: [f32; 4],
    pub lamp: Lamp,
}

/// Where the room of the bars ends, px of the output from its edges. A bar shows the
/// wallpaper, whatever window is beside it: what hangs from it starts from that, and is
/// over the windows this far from it, or there is a line between the two.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shore {
    /// x0, y0, x1, y1. None: no bar there.
    pub at: [Option<f32>; 4],
    pub reach: f32,
}
impl Shore {
    fn along(&self, n: usize, from: i32, a: Option<f32>, b: Option<f32>) -> Vec<f32> {
        let far = |d: Option<f32>| d.map_or(1.0, |d| { let t = (d / self.reach.max(1.0)).clamp(0.0, 1.0); t * t * (3.0 - 2.0 * t) });
        (0..n).map(|i| from as f32 + i as f32 + 0.5).map(|v| far(a.map(|a| v - a)) * far(b.map(|b| b - v))).collect()
    }
    /// How much of the windows there is in each column.
    fn across(&self, w: usize, x: i32) -> Vec<f32> {
        self.along(w, x, self.at[0], self.at[2])
    }
    fn down(&self, h: usize, y: i32) -> Vec<f32> {
        self.along(h, y, self.at[1], self.at[3])
    }
}

// ------------------------------------------------------------------ colors

fn lin() -> &'static [f32; 256] {
    static T: OnceLock<[f32; 256]> = OnceLock::new();
    T.get_or_init(|| {
        std::array::from_fn(|i| {
            linear_of(i as f32 / 255.0)
        })
    })
}
pub(super) fn linear_of(c: f32) -> f32 {
    if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
}
pub(super) fn srgb(c: f32) -> f32 {
    let c = c.clamp(0.0, 1.0);
    if c <= 0.003_130_8 { c * 12.92 } else { 1.055 * c.powf(1.0 / 2.4) - 0.055 }
}
fn linear(p: u32) -> [f32; 3] {
    let l = lin();
    [l[(p & 255) as usize], l[(p >> 8 & 255) as usize], l[(p >> 16 & 255) as usize]]
}
fn light_of(c: [f32; 3]) -> f32 {
    0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2]
}
/// Relative luminance of an opaque pixel (WCAG).
pub fn luminance(p: u32) -> f32 {
    light_of(linear(p))
}
/// Of two luminances.
pub fn contrast(a: f32, b: f32) -> f32 {
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}
fn pack(c: [f32; 3]) -> u32 {
    let q = |v: f32| (v + 0.5).clamp(0.0, 255.0) as u32;
    q(c[0]) | q(c[1]) << 8 | q(c[2]) << 16 | 0xff00_0000
}
#[inline(always)]
pub fn lerp_px(a: u32, b: u32, k: u32) -> u32 {
    let i = 256 - k;
    let rb = ((a & 0x00ff_00ff) * i + (b & 0x00ff_00ff) * k) >> 8 & 0x00ff_00ff;
    let ga = ((a >> 8 & 0x00ff_00ff) * i + (b >> 8 & 0x00ff_00ff) * k) & 0xff00_ff00;
    rb | ga
}

/// An opaque pixel `k` (of 256) of the way to what the glass is of its own: a piece with
/// more body than what it is on.
#[inline(always)]
pub fn deepen(px: u32, k: u32, light: bool) -> u32 {
    lerp_px(px, TINT[usize::from(light)], k)
}

/// Oklab: lightness, and the two that say the color, from linear light.
pub(super) fn lab([r, g, b]: [f32; 3]) -> [f32; 3] {
    let l = (0.412_221_46 * r + 0.536_332_55 * g + 0.051_445_995 * b).max(0.0).cbrt();
    let m = (0.211_903_5 * r + 0.680_699_5 * g + 0.107_396_96 * b).max(0.0).cbrt();
    let s = (0.088_302_46 * r + 0.281_718_85 * g + 0.629_978_7 * b).max(0.0).cbrt();
    [0.210_454_26 * l + 0.793_617_8 * m - 0.004_072_047 * s, 1.977_998_5 * l - 2.428_592_2 * m + 0.450_593_7 * s, 0.025_904_037 * l + 0.782_771_77 * m - 0.808_675_8 * s]
}
pub(super) fn unlab([l, a, b]: [f32; 3]) -> [f32; 3] {
    let c = |x: f32, y: f32| { let v = l + x * a + y * b; v * v * v };
    let (l, m, s) = (c(0.396_337_78, 0.215_803_76), c(-0.105_561_346, -0.063_854_17), c(-0.089_484_18, -1.291_485_5));
    [4.076_741_7 * l - 3.307_711_6 * m + 0.230_969_94 * s, -1.268_438 * l + 2.609_757_4 * m - 0.341_319_4 * s, -0.004_196_086_3 * l - 0.703_418_6 * m + 1.707_614_7 * s]
}

/// The color of a wallpaper as a light: its mean, each pixel by how much color
/// it has, with a luminance of 1. Linear.
pub fn ambient(px: &[u32]) -> [f32; 3] {
    let mut sum = [0.0f64; 3];
    for p in px.iter().step_by((px.len() / 40_000).max(1) | 1) {
        let c = linear(*p);
        let (hi, lo) = (c[0].max(c[1]).max(c[2]), c[0].min(c[1]).min(c[2]));
        let k = (hi - lo) / (hi + 0.05) + 0.02;
        (0..3).for_each(|i| sum[i] += f64::from(c[i] * k));
    }
    let y = (0.2126 * sum[0] + 0.7152 * sum[1] + 0.0722 * sum[2]).max(1e-9);
    sum.map(|v| (v / y) as f32)
}
fn tinted(room: [f32; 3], (color, much): ([u8; 3], f32)) -> [f32; 3] {
    let [_, a, b] = lab(room);
    let gray = (1.0 - (a * a + b * b).sqrt() / 0.035).max(0.0);
    let room: [f32; 3] = std::array::from_fn(|i| room[i] + (COLD[i] - room[i]) * gray);
    let c = color.map(|v| lin()[usize::from(v)]);
    let (y, k) = (light_of(c).max(1e-3), much.clamp(0.0, 1.0));
    std::array::from_fn(|i| room[i] + (c[i] / y - room[i]) * k)
}
/// As the color of a bright line.
fn room_light(room: [f32; 3]) -> [f32; 3] {
    let most = room[0].max(room[1]).max(room[2]).max(1e-3);
    room.map(|v| 255.0 * srgb(0.45 + 0.55 * v / most))
}

/// Where a picture is, from dark to light: a night with a few lamps and the snow at
/// noon both have shapes in them, and there are seventy steps of gray to say them all.
fn levels(px: &[[f32; 3]]) -> (f32, f32) {
    let mut all: Vec<f32> = px.iter().step_by((px.len() / 20_000).max(1)).map(|c| lab(*c)[0]).collect();
    all.sort_by(f32::total_cmp);
    let at = |k: f32| all[((all.len() - 1) as f32 * k) as usize];
    // What is one color stays one: it is not stretched until its noise shows.
    let (a, b) = (at(0.02) * 0.80, 1.0 + (at(0.985) - 1.0) * 0.80);
    let (mid, half) = ((a + b) * 0.5, ((b - a) * 0.5).max(0.14));
    ((mid - half).max(0.0), (mid + half).max(half * 2.0))
}

/// From the light that comes through to what is seen.
struct Tone {
    light: bool,
    limit: f32,
    /// The lightness it goes between.
    ends: (f32, f32),
    /// The ones of the picture that take all of that.
    levels: (f32, f32),
    room: [f32; 2],
    /// How clear it is, and what it does then.
    clear: f32,
    through: Through,
}
impl Tone {
    fn of(px: &[[f32; 3]], r: &Recipe, room: [f32; 3]) -> Self {
        // Between two colors that are both as dark as they can be there is one a
        // hair darker.
        let limit = r.limit() + if r.light { 0.005 } else { 0.0 };
        let m = usize::from(r.light);
        // A bit inside, for what the grain adds.
        let end = |y: f32| y.cbrt();
        let ends = if r.light {
            (end(limit) + 0.004, end(LEAST[m].max(limit + 0.5 * (1.0 - limit))))
        } else {
            (end(LEAST[m].min(limit * 0.4)), end(limit) - 0.004)
        };
        let (ra, rb, through) = Self::tinted(r, room);
        Self { light: r.light, limit, ends, levels: levels(px), room: [ra, rb], clear: r.clear(), through }
    }
    /// The color there is in the light of the room, and what clear glass does.
    fn tinted(r: &Recipe, room: [f32; 3]) -> (f32, f32, Through) {
        let [_, ra, rb] = lab(room);
        let much = (ra * ra + rb * rb).sqrt().max(1e-4);
        let k = much.min(0.10) / much;
        let gray = r.gray() / 255.0;
        // The one a person asked for has its color.
        let dyed = unlab([lab([linear_of(gray); 3])[0], ra * k, rb * k]).map(srgb);
        let much = r.tint.1.clamp(0.0, 1.0);
        (ra * k, rb * k, r.through(dyed.map(|v| gray + (v - gray) * much)))
    }

    /// Clear glass over that.
    fn through(&self, c: [f32; 3]) -> [f32; 3] {
        self.through.of(c.map(|v| srgb(v) * 255.0)).map(|v| v / 255.0)
    }

    /// Linear light in, sRGB 0..=1 out.
    fn of_light(&self, c: [f32; 3]) -> [f32; 3] {
        self.of_light_in(c, self.levels)
    }
    /// With the levels of that place.
    fn of_light_in(&self, c: [f32; 3], levels: (f32, f32)) -> [f32; 3] {
        if self.clear >= 1.0 {
            return self.through(c);
        }
        let held = self.within(c, levels);
        if self.clear <= 0.0 {
            return held;
        }
        let clear = self.through(c);
        std::array::from_fn(|i| held[i] + (clear[i] - held[i]) * self.clear)
    }
    /// The frosted one: all that is behind, between two ends.
    fn within(&self, c: [f32; 3], levels: (f32, f32)) -> [f32; 3] {
        let [l, mut a, mut b] = lab(c);
        let u = ((l - levels.0) / (levels.1 - levels.0)).clamp(0.0, 1.0);
        let chroma = (a * a + b * b).sqrt();
        // A gray takes the light of the room, or the glass over it would be one more.
        let gray = (1.0 - chroma / 0.05).max(0.0);
        let to;
        if self.light {
            to = self.ends.0 + (self.ends.1 - self.ends.0) * u;
            // How much color there is in what is dark is more than it seems.
            let c = chroma * (to / l.max(0.12)).sqrt();
            let most = 0.105;
            let k = most * (1.0 - (-c * 1.35 / most).exp()) / chroma.max(1e-4);
            (a, b) = (a * k, b * k);
            let k = gray * gray * 0.28;
            (a, b) = (a + self.room[0] * k, b + self.room[1] * k);
        } else {
            to = self.ends.0 + (self.ends.1 - self.ends.0) * u.powf(0.86);
            // It loses light and keeps its color. A yellow without light is an
            // olive to the eye: it goes amber, as in a glass of beer.
            if b > 0.0 {
                a += b * 0.42 * (1.0 - to / l.max(to)) * ((a + 0.05) / 0.06).clamp(0.0, 1.0);
            }
            let chroma = (a * a + b * b).sqrt();
            let most = 0.120;
            // What has little of it gets more, or a pale sky ends in a charcoal.
            let c = chroma * (to / l.max(0.10)).powf(0.62) * (1.25 + 1.1 * (-chroma / 0.035).exp());
            let k = most * (1.0 - (-c / most).exp()) / chroma.max(1e-4);
            (a, b) = (a * k, b * k);
            // The more light there is, the more of it: over a white page it would be slate.
            let k = gray * gray * (0.55 + 0.35 * u);
            (a, b) = (a + self.room[0] * k, b + self.room[1] * k);
        }
        self.held(to, a, b).map(srgb)
    }

    /// That color with as much of it as there can be, within the limit.
    fn held(&self, l: f32, a: f32, b: f32) -> [f32; 3] {
        let of = |k: f32| unlab([l, a * k, b * k]);
        let fits = |c: [f32; 3]| c.iter().all(|v| (-0.0004..=1.0).contains(v));
        let mut c = of(1.0);
        if !fits(c) {
            let (mut lo, mut hi) = (0.0, 1.0);
            for _ in 0..7 {
                let mid = (lo + hi) * 0.5;
                if fits(of(mid)) { lo = mid } else { hi = mid }
            }
            c = of(lo);
        }
        let c = c.map(|v| v.clamp(0.0, 1.0));
        let now = light_of(c);
        if self.light && now < self.limit {
            let k = (1.0 - self.limit) / (1.0 - now);
            c.map(|v| 1.0 - (1.0 - v) * k)
        } else if !self.light && now > self.limit {
            c.map(|v| v * self.limit / now)
        } else {
            c
        }
    }
}

// ------------------------------------------------------------------ pictures

/// Off the UI's thread, on as many as there are for it.
pub(crate) fn rows<T: Send>(px: &mut [T], w: usize, f: impl Fn(usize, &mut [T]) + Sync) {
    shared(px, w, 1 << 14, || (), |_, y, row| f(y, row));
}
/// `least`: how many are worth another thread, that takes some 50 us to come. `own`:
/// what each of them works with. Nothing is taken from the heap for each row: there are
/// two of them for all the threads (`ui::tune_heap`), and the UI's, that lays out what
/// opens at that very moment, stood in line behind these for 20 ms.
fn shared<T: Send, S>(px: &mut [T], w: usize, least: usize, own: impl Fn() -> S + Sync, f: impl Fn(&mut S, usize, &mut [T]) + Sync) {
    let h = px.len() / w.max(1);
    let most = std::thread::available_parallelism().map_or(4, |n| n.get() / 2).clamp(1, 8);
    let n = (px.len() / least).clamp(1, most).min(h.max(1));
    if n < 2 {
        let mut own = own();
        return px.chunks_mut(w.max(1)).enumerate().for_each(|(y, row)| f(&mut own, y, row));
    }
    let each = h.div_ceil(n);
    std::thread::scope(|s| {
        for (i, part) in px.chunks_mut(w * each).enumerate() {
            let (f, own) = (&f, &own);
            s.spawn(move || {
                let mut own = own();
                part.chunks_mut(w).enumerate().for_each(|(y, row)| f(&mut own, i * each + y, row));
            });
        }
    });
}
/// Of what takes a nanosecond for each.
const LITTLE: usize = 1 << 17;

/// How many px a cell of the body has each way: with all its frost there is nothing in it
/// that small, and it is made in a fourth of the time.
fn grid(r: &Recipe, scale: f32) -> usize {
    if r.sigma(scale) >= 12.0 { 2 * Q } else { Q }
}

/// The body, from the light of its cells of `q` px, and its levels. `own`: the ones of
/// each cell, the first two. `px`: all that is behind, for the glass that hides nothing of it.
#[allow(clippy::too_many_arguments)]
fn deep(mut small: Vec<[f32; 3]>, (sw, sh): (usize, usize), q: usize, px: &[u32], size: (usize, usize), at: (i32, i32), scale: f32, r: &Recipe, room: [f32; 3], own: Option<Vec<[f32; 3]>>) -> (Vec<u32>, (f32, f32)) {
    let frost = frost(r, scale, q);
    frosted(&mut small, sw, sh, frost);
    toned(small, (sw, sh), q, Some((px, 0.0)), size, at, scale, r, room, own, frost.0)
}
/// Clear, and with so little frost that its cells would be seen: all of it, or a part.
fn fine(r: &Recipe, scale: f32) -> bool {
    r.sigma(scale) < FINE && r.clear() > 0.0
}
/// How frosted the cells of `q` px are, a sigma in cells, and how much quieter what is busy
/// is: all that a theme says of them. Clear glass is not made of them, and has them as they are.
fn frost(r: &Recipe, scale: f32, q: usize) -> (f32, f32) {
    if fine(r, scale) && r.clear() >= 1.0 { (0.0, 0.0) } else { (r.sigma(scale) / q as f32, 1.0 - r.clear()) }
}
/// `deep` of what is frosted already. `px`: what is behind, at its size, and how soft it is
/// (a sigma, px). Without it clear glass is made of the cells too.
#[allow(clippy::too_many_arguments)]
fn toned(small: Vec<[f32; 3]>, cells: (usize, usize), q: usize, px: Option<(&[u32], f32)>, size: (usize, usize), at: (i32, i32), scale: f32, r: &Recipe, room: [f32; 3], own: Option<Vec<[f32; 3]>>, sigma: f32) -> (Vec<u32>, (f32, f32)) {
    let mut tone = Tone::of(&small, r, room);
    let Some((px, soft)) = px.filter(|_| fine(r, scale)) else {
        return celled(small, cells, q, size, at, scale, r, own, sigma, &tone);
    };
    let clear = thin(px, size, at, (r.sigma(scale).powi(2) - soft * soft).max(0.0).sqrt(), &tone, Sheen::of(r, scale));
    if r.clear() >= 1.0 {
        return (clear, tone.levels);
    }
    // The two of them apart, and as much of each as there is.
    let k = (std::mem::replace(&mut tone.clear, 0.0) * 256.0) as u32;
    let (mut held, levels) = celled(small, cells, q, size, at, scale, r, own, sigma, &tone);
    shared(&mut held, size.0, LITTLE, || (), |_, y, row| row.iter_mut().zip(&clear[y * size.0..]).for_each(|(p, c)| *p = lerp_px(*p, *c, k)));
    (held, levels)
}
/// The body as its cells have it.
#[allow(clippy::too_many_arguments)]
fn celled(mut small: Vec<[f32; 3]>, (sw, sh): (usize, usize), q: usize, size: (usize, usize), at: (i32, i32), scale: f32, r: &Recipe, own: Option<Vec<[f32; 3]>>, sigma: f32, tone: &Tone) -> (Vec<u32>, (f32, f32)) {
    if let Some(mut own) = own {
        if sigma >= 0.25 {
            blur(&mut own, sw, sh, sigma);
        }
        shared(&mut small, sw, 1 << 12, || (), |_, y, row| {
            row.iter_mut().zip(&own[y * sw..]).for_each(|(c, l)| *c = tone.of_light_in(*c, (l[0], l[1].max(l[0] + 0.05))));
        });
    } else {
        shared(&mut small, sw, 1 << 12, || (), |_, _, row| row.iter_mut().for_each(|c| *c = tone.of_light(*c)));
    }
    (grown(&small, (sw, sh), q, size, at, Sheen::of(r, scale)), tone.levels)
}

/// The mean of each `q`x`q` of them.
fn fewer(px: &[[f32; 3]], (w, h): (usize, usize), q: usize) -> Vec<[f32; 3]> {
    if q < 2 {
        return px.to_vec();
    }
    let mut out = Vec::with_capacity(w.div_ceil(q) * h.div_ceil(q));
    for y in (0..h).step_by(q) {
        for x in (0..w).step_by(q) {
            let (mut c, mut n) = ([0.0f32; 3], 0.0);
            for row in y..(y + q).min(h) {
                for p in &px[row * w + x..row * w + (x + q).min(w)] {
                    (0..3).for_each(|i| c[i] += p[i]);
                    n += 1.0;
                }
            }
            out.push(c.map(|v| v / n));
        }
    }
    out
}

/// Less than this, a sigma in px, is worked out on every pixel.
const FINE: f32 = 4.5;
/// Clear glass: each pixel of what is behind, hardly out of focus, and toned (`Tone::through`).
fn thin(px: &[u32], (w, h): (usize, usize), at: (i32, i32), sigma: f32, tone: &Tone, sheen: Sheen) -> Vec<u32> {
    // Half of a Gaussian, that adds up to 256 with its other half.
    let n = (sigma * 2.6).ceil().max(1.0) as usize;
    let raw: Vec<f32> = (0..=n).map(|i| (-0.5 * (i as f32 / sigma.max(0.3)).powi(2)).exp()).collect();
    let all = raw[0] + 2.0 * raw[1..].iter().sum::<f32>();
    let mut half: Vec<u16> = raw.iter().map(|v| (v / all * 256.0).round() as u16).collect();
    half[0] = 256 - 2 * half[1..].iter().sum::<u16>();
    let mut out = vec![0u32; w * h];
    if w == 0 || h == 0 {
        return out;
    }
    shared(&mut out, w, 1 << 15, || (vec![[0u16; 4]; w + 2 * n], vec![0u32; w]), |(down, soft), y, row| {
        #[cfg(target_arch = "x86_64")]
        {
            #[target_feature(enable = "avx2")]
            #[allow(clippy::too_many_arguments)]
            fn wide(row: &mut [u32], px: &[u32], h: usize, y: usize, half: &[u16], down: &mut [[u16; 4]], soft: &mut [u32], at: (i32, i32), tone: &Tone, sheen: Sheen) {
                thin_row(row, px, h, y, half, down, soft, at, tone, sheen);
            }
            if std::is_x86_feature_detected!("avx2") {
                // SAFETY: it has it.
                return unsafe { wide(row, px, h, y, &half, down, soft, at, tone, sheen) };
            }
        }
        thin_row(row, px, h, y, &half, down, soft, at, tone, sheen);
    });
    out
}
#[allow(clippy::too_many_arguments)]
#[inline(always)]
fn thin_row(row: &mut [u32], px: &[u32], h: usize, y: usize, half: &[u16], down: &mut [[u16; 4]], soft: &mut [u32], at: (i32, i32), tone: &Tone, sheen: Sheen) {
    #[cfg(target_arch = "x86_64")]
    let done = half.len() <= HALF && std::arch::is_x86_feature_detected!("avx2") && {
        // SAFETY: the processor has it.
        unsafe { soft_row(px, h, y, half, down, soft) };
        true
    };
    #[cfg(not(target_arch = "x86_64"))]
    let done = false;
    if !done {
        soft_each(px, h, y, half, down, soft);
    }
    // `Tone::through`, and the light and the grain of `grained`.
    let white = if sheen.light { 255.0 } else { 0.0 };
    let y = at.1 + y as i32;
    for (i, (out, p)) in row.iter_mut().zip(soft.iter()).enumerate() {
        let x = at.0 + i as i32;
        let c = [p & 255, p >> 8 & 255, p >> 16 & 255].map(|v| v as i32 as f32);
        let c = tone.through.of(c);
        let grain = (hash(x, y) + hash(x + 811, y) - 1.0) * 0.5 + 0.5;
        let lit = sheen.at(x, y);
        let one = |i: usize| {
            let v = c[i] + (white - c[i]) * lit + grain;
            let v = if v > 0.0 { v } else { 0.0 };
            whole(if v < 255.0 { v } else { 255.0 }) as u32
        };
        *out = one(0) | one(1) << 8 | one(2) << 16 | 0xff00_0000;
    }
}

/// The most there is of half a Gaussian (`FINE`).
const HALF: usize = 16;
/// Row `y` of `px`, as wide as `soft`, out of focus: `half` of a Gaussian, that adds up to 256.
/// `down`: `half.len() - 1` more at each side.
#[inline(always)]
fn soft_each(px: &[u32], h: usize, y: usize, half: &[u16], down: &mut [[u16; 4]], soft: &mut [u32]) {
    let (w, n) = (soft.len(), half.len() - 1);
    let of = |y: usize| &px[y * w..][..w];
    let bytes = |p: u32| p.to_le_bytes().map(u16::from);
    // Down, and then across: what adds up to 256 fits in sixteen bits.
    let mid = &mut down[n..n + w];
    mid.iter_mut().zip(of(y)).for_each(|(d, p)| *d = bytes(*p).map(|v| v * half[0]));
    for (i, k) in half.iter().enumerate().skip(1) {
        let (a, b) = (of(y.saturating_sub(i)), of((y + i).min(h - 1)));
        for ((d, a), b) in mid.iter_mut().zip(a).zip(b) {
            let (a, b) = (bytes(*a), bytes(*b));
            (0..4).for_each(|c| d[c] += (a[c] + b[c]) * k);
        }
    }
    mid.iter_mut().for_each(|d| *d = d.map(|v| v >> 8));
    let (first, last) = (down[n], down[n + w - 1]);
    down[..n].fill(first);
    down[n + w..].fill(last);
    for (x, out) in soft.iter_mut().enumerate() {
        let at = &down[x..x + 2 * n + 1];
        let mut sum = at[n].map(|v| v * half[0] + 128);
        for (i, k) in half.iter().enumerate().skip(1) {
            (0..4).for_each(|c| sum[c] += (at[n - i][c] + at[n + i][c]) * k);
        }
        *out = u32::from_le_bytes(sum.map(|v| (v >> 8) as u8));
    }
}
/// `soft_each`, eight at a time: the same numbers, in a tenth of the time. A change of theme waits
/// for a whole wallpaper of it.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn soft_row(px: &[u32], h: usize, y: usize, half: &[u16], down: &mut [[u16; 4]], soft: &mut [u32]) {
    use std::arch::x86_64::*;
    let (w, n) = (soft.len(), half.len() - 1);
    let of = |y: usize| &px[y * w..][..w];
    let mut k = [_mm256_setzero_si256(); HALF];
    k.iter_mut().zip(half).for_each(|(k, v)| *k = _mm256_set1_epi16(*v as i16));
    let k = &k[..half.len()];
    // (Nothing from the heap: `shared`.)
    let (each, mut rows) = (of(y), [(&px[..0], &px[..0]); HALF]);
    rows.iter_mut().take(n).enumerate().for_each(|(i, r)| *r = (of(y.saturating_sub(i + 1)), of((y + i + 1).min(h - 1))));
    let rows = &rows[..n];
    let mid = &mut down[n..n + w];
    let whole = w / 4 * 4;
    let mut x = 0;
    while x < whole {
        // SAFETY: four pixels from `x` on are within each row, and within `mid`.
        unsafe {
            let load = |row: &[u32]| _mm256_cvtepu8_epi16(_mm_loadu_si128(row.as_ptr().add(x).cast()));
            let mut sum = _mm256_mullo_epi16(load(each), k[0]);
            for ((a, b), k) in rows.iter().zip(&k[1..]) {
                sum = _mm256_add_epi16(sum, _mm256_mullo_epi16(_mm256_add_epi16(load(a), load(b)), *k));
            }
            _mm256_storeu_si256(mid.as_mut_ptr().add(x).cast(), _mm256_srli_epi16::<8>(sum));
        }
        x += 4;
    }
    let bytes = |p: u32| p.to_le_bytes().map(u16::from);
    for x in whole..w {
        let mut sum = bytes(each[x]).map(|v| v * half[0]);
        for ((a, b), k) in rows.iter().zip(&half[1..]) {
            let (a, b) = (bytes(a[x]), bytes(b[x]));
            (0..4).for_each(|c| sum[c] += (a[c] + b[c]) * k);
        }
        mid[x] = sum.map(|v| v >> 8);
    }
    let (first, last) = (down[n], down[n + w - 1]);
    down[..n].fill(first);
    down[n + w..].fill(last);
    let whole = w / 8 * 8;
    let mut x = 0;
    while x < whole {
        // SAFETY: `down` has `n` more at each side of the eight from `x` on, that are within `soft`.
        unsafe {
            let at = down.as_ptr().add(x + n);
            let four = |at: *const [u16; 4]| {
                let mut sum = _mm256_add_epi16(_mm256_mullo_epi16(_mm256_loadu_si256(at.cast()), k[0]), _mm256_set1_epi16(128));
                for (i, k) in k.iter().enumerate().skip(1) {
                    let two = _mm256_add_epi16(_mm256_loadu_si256(at.sub(i).cast()), _mm256_loadu_si256(at.add(i).cast()));
                    sum = _mm256_add_epi16(sum, _mm256_mullo_epi16(two, *k));
                }
                _mm256_srli_epi16::<8>(sum)
            };
            let both = _mm256_packus_epi16(four(at), four(at.add(4)));
            _mm256_storeu_si256(soft.as_mut_ptr().add(x).cast(), _mm256_permute4x64_epi64::<0b11_01_10_00>(both));
        }
        x += 8;
    }
    for (x, out) in soft.iter_mut().enumerate().skip(whole) {
        let at = &down[x..x + 2 * n + 1];
        let mut sum = at[n].map(|v| v * half[0] + 128);
        for (i, k) in half.iter().enumerate().skip(1) {
            (0..4).for_each(|c| sum[c] += (at[n - i][c] + at[n + i][c]) * k);
        }
        *out = u32::from_le_bytes(sum.map(|v| (v >> 8) as u8));
    }
}

/// In linear light: lights bloom instead of going gray.
fn shrunk(px: &[u32], w: usize, h: usize, q: usize) -> Vec<[f32; 3]> {
    let (sw, sh) = (w.div_ceil(q), h.div_ceil(q));
    let mut small = vec![[0.0f32; 3]; sw * sh];
    shared(&mut small, sw, (LITTLE / (q * q).max(1)).max(1), || (), |_, y, row| {
        for (x, out) in row.iter_mut().enumerate() {
            let (mut c, mut n) = ([0.0; 3], 0.0);
            for j in y * q..(y * q + q).min(h) {
                for p in &px[j * w + x * q..j * w + (x * q + q).min(w)] {
                    let l = linear(*p);
                    (0..3).for_each(|i| c[i] += l[i]);
                    n += 1.0;
                }
            }
            *out = c.map(|v| v / n);
        }
    });
    small
}

/// The frost. What is small and busy is quieter than what is big: a leaf is
/// still a leaf and a lamp still a lamp, and a wall of them is no fog. (`quiet`: how
/// much of that; through clear glass it is as busy as it is.)
fn frosted(px: &mut Vec<[f32; 3]>, w: usize, h: usize, (sigma, quiet): (f32, f32)) {
    if sigma < 0.25 {
        return;
    }
    blur(px, w, h, sigma);
    if quiet <= 0.0 {
        return;
    }
    let mut far = px.clone();
    blur(&mut far, w, h, sigma * 3.2);
    let y = |c: &[f32; 3]| light_of(*c).sqrt();
    let n = (px.len() / 7).max(1) as f32;
    let busy = px.iter().zip(&far).step_by(7).map(|(a, b)| (y(a) - y(b)).abs()).sum::<f32>() / n;
    let keep = 1.0 - quiet * 0.38 * ((busy - 0.03) / 0.10).clamp(0.0, 1.0);
    if keep < 0.99 {
        shared(px, w, LITTLE, || (), |_, y, row| {
            for (c, f) in row.iter_mut().zip(&far[y * w..]) {
                (0..3).for_each(|i| c[i] = (f[i] + (c[i] - f[i]) * keep).max(0.0));
            }
        });
    }
}

/// Three boxes are a Gaussian to the eye.
fn blur(px: &mut Vec<[f32; 3]>, w: usize, h: usize, sigma: f32) {
    // The half width of each of them that adds up to it, whole ones: the
    // difference goes in the last.
    let ideal = ((4.0 * sigma * sigma + 1.0).sqrt() - 1.0) * 0.5;
    for r in [ideal.floor(), ideal.round(), ideal.ceil()] {
        let r = r as usize;
        if r > 0 {
            // Rows, and then the columns: each pass leaves it turned.
            *px = pass(px, w, h, r);
            *px = pass(px, h, w, r);
        }
    }
}
fn pass(px: &[[f32; 3]], w: usize, h: usize, r: usize) -> Vec<[f32; 3]> {
    let mut lines = vec![[0.0f32; 3]; w * h];
    shared(&mut lines, w, LITTLE / 4, || (), |_, y, out| {
        let row = &px[y * w..(y + 1) * w];
        let at = |i: isize| row[i.clamp(0, w as isize - 1) as usize];
        let mut s = [0.0f32; 3];
        for i in -(r as isize)..=r as isize {
            let c = at(i);
            (0..3).for_each(|k| s[k] += c[k]);
        }
        let n = 1.0 / (2 * r + 1) as f32;
        for (x, o) in out.iter_mut().enumerate() {
            *o = s.map(|v| (v * n).max(0.0));
            let (a, b) = (at(x as isize + r as isize + 1), at(x as isize - r as isize));
            (0..3).for_each(|k| s[k] += a[k] - b[k]);
        }
    });
    let mut turned = vec![[0.0f32; 3]; w * h];
    shared(&mut turned, h, LITTLE, || (), |_, x, out| out.iter_mut().enumerate().for_each(|(y, o)| *o = lines[y * w + x]));
    turned
}

/// 0..=1, of the place.
#[inline(always)]
fn hash(x: i32, y: i32) -> f32 {
    let mut h = (x as u32).wrapping_mul(0x9E37_79B1) ^ (y as u32).wrapping_mul(0x85EB_CA77);
    h = (h ^ (h >> 15)).wrapping_mul(0x2C1B_3C6D);
    h = (h ^ (h >> 12)).wrapping_mul(0x297A_2D39);
    ((h ^ (h >> 15)) & 0xff_ffff) as i32 as f32 / 16_777_215.0
}

/// `Q` times as big each way: between the middles of the cells.
fn enlarged(cells: &[u32], (sw, sh): (usize, usize)) -> Vec<u32> {
    let w = sw * Q;
    let mut out = vec![0u32; w * sh * Q];
    // Which two, and how much of the second one, of 256.
    let taken = |i: usize, most: usize| {
        let at = (2 * i + 1) as isize * 128 / Q as isize - 128;
        let first = at.div_euclid(256).clamp(0, most as isize - 1) as usize;
        (first, (first + 1).min(most - 1), if at < 0 { 0 } else { at as u32 % 256 })
    };
    shared(&mut out, w, LITTLE, || vec![0u32; sw], |line, y, row| {
        let (a, b, v) = taken(y, sh);
        line.iter_mut().zip(&cells[a * sw..]).zip(&cells[b * sw..]).for_each(|((o, a), b)| *o = lerp_px(*a, *b, v));
        for (x, out) in row.iter_mut().enumerate() {
            let (i, j, u) = taken(x, sw);
            *out = lerp_px(line[i], line[j], u);
        }
    });
    out
}

/// The light on a sheet of glass is not the same all over it: over one flat color,
/// a white page, a pane would be a card. It is of the place on the output as the
/// grain is, wide and slanted, and only goes away from the limit.
#[derive(Clone, Copy)]
struct Sheen {
    light: bool,
    much: f32,
    /// Of a turn, for each px.
    step: f32,
}
impl Sheen {
    fn of(r: &Recipe, scale: f32) -> Self {
        Self { light: r.light, much: if r.sharp { 0.0 } else { if r.light { 0.22 } else { 0.34 } } * (1.0 - r.clear()), step: 1.0 / (640.0 * scale.max(0.01)) }
    }
    /// How much of it there is at a place.
    #[inline(always)]
    fn at(&self, x: i32, y: i32) -> f32 {
        let t = (x as f32 * 0.55 + y as f32) * self.step;
        // (No `floor`: it would be a call for each. It is never that far.)
        let t = t + 64.0;
        let t = t - whole(t) as f32;
        // Up and down, smooth at both ends.
        let u = 1.0 - (2.0 * t - 1.0).abs();
        u * u * (3.0 - 2.0 * u) * self.much
    }
}

/// Back to its size, with a grain of one step, or a sky shows its bands. The
/// grain is of the place on the output: a region has the one of the whole.
fn grown(small: &[[f32; 3]], (sw, sh): (usize, usize), q: usize, (w, h): (usize, usize), at: (i32, i32), sheen: Sheen) -> Vec<u32> {
    let mut out = vec![0u32; w * h];
    shared(&mut out, w, LITTLE, || vec![0f32; 3 * w], |own, y, row| {
        let fy = ((y as f32 + 0.5) / q as f32 - 0.5).clamp(0.0, sh as f32 - 1.0);
        let (iy, v) = (fy as usize, fy.fract());
        let (a, b) = (&small[iy * sw..][..sw], &small[(iy + 1).min(sh - 1) * sw..][..sw]);
        // Each color by itself, so that a row goes eight pixels at a time.
        for (i, own) in own.chunks_exact_mut(w).enumerate() {
            let of = |c: usize| (a[c][i] + (b[c][i] - a[c][i]) * v) * 255.0;
            // Up to the middle of the first cell, from there to the one of the next, and so on.
            let first = (q / 2).min(w);
            own[..first].fill(of(0));
            let mut last = of(0);
            for (c, own) in own[first..].chunks_mut(q).enumerate() {
                let next = of((c + 1).min(sw - 1));
                let step = (next - last) / q as f32;
                own.iter_mut().enumerate().for_each(|(k, o)| *o = last + step * (k as f32 + 0.5));
                last = next;
            }
        }
        let (r, more) = own.split_at(w);
        let (g, b) = more.split_at(w);
        #[cfg(target_arch = "x86_64")]
        {
            #[target_feature(enable = "avx2")]
            fn wide(row: &mut [u32], of: [&[f32]; 3], at: (i32, i32), sheen: Sheen) {
                grained(row, of, at, sheen);
            }
            if std::is_x86_feature_detected!("avx2") {
                // SAFETY: it has it.
                return unsafe { wide(row, [r, g, b], (at.0, y as i32 + at.1), sheen) };
            }
        }
        grained(row, [r, g, b], (at.0, y as i32 + at.1), sheen);
    });
    out
}
/// Of what is known to fit: `as` looks at each whether it does, and a row of them went
/// pixel by pixel.
#[inline(always)]
fn whole(v: f32) -> i32 {
    // SAFETY: no output is as far as an `i32` goes, nor is any of them not a number.
    unsafe { v.to_int_unchecked() }
}
/// A row of it, from its colors (0..=255), whose first pixel is at `at` of the output.
#[inline(always)]
fn grained(row: &mut [u32], [r, g, b]: [&[f32]; 3], at: (i32, i32), sheen: Sheen) {
    let n = row.len();
    let (r, g, b) = (&r[..n], &g[..n], &b[..n]);
    let white = if sheen.light { 255.0 } else { 0.0 };
    for (i, out) in row.iter_mut().enumerate() {
        let x = at.0 + i as i32;
        let grain = (hash(x, at.1) + hash(x + 811, at.1) - 1.0) * 0.9 + 0.5;
        let k = sheen.at(x, at.1);
        let one = |v: f32| {
            let v = v + (white - v) * k + grain;
            let v = if v > 0.0 { v } else { 0.0 };
            whole(if v < 255.0 { v } else { 255.0 }) as u32
        };
        *out = one(r[i]) | one(g[i]) << 8 | one(b[i]) << 16 | 0xff00_0000;
    }
}

/// The sigma of `softened`, px.
const SOFTENED: f32 = 1.155;
/// A hint of blur, so that what is squeezed in the rim doesn't sparkle.
fn softened(px: &[u32], w: usize, h: usize) -> Vec<u32> {
    let mut out = vec![0u32; w * h];
    shared(&mut out, w, LITTLE, || vec![0u16; 4 * w + 16], |down, y, row| {
        // Down, and then across: sums of nine, and of nine of them, fit in sixteen bits.
        let five: [&[u32]; 5] = std::array::from_fn(|i| &px[(y + i).saturating_sub(2).min(h - 1) * w..][..w]);
        #[cfg(target_arch = "x86_64")]
        {
            #[target_feature(enable = "avx2")]
            fn wide(row: &mut [u32], five: [&[u32]; 5], down: &mut [u16]) {
                tent(row, five, down);
            }
            if std::is_x86_feature_detected!("avx2") {
                // SAFETY: it has it.
                return unsafe { wide(row, five, down) };
            }
        }
        tent(row, five, down);
    });
    out
}
/// The same pixels as bytes.
fn bytes(px: &[u32]) -> &[u8] {
    // SAFETY: any four bytes are a pixel, and the other way around.
    unsafe { std::slice::from_raw_parts(px.as_ptr().cast(), px.len() * 4) }
}
/// Byte by byte, all alike: so it goes many of them at a time.
#[inline(always)]
fn tent(row: &mut [u32], five: [&[u32]; 5], down: &mut [u16]) {
    let n = row.len() * 4;
    let [a, b, c, d, e] = five.map(|r| &bytes(r)[..n]);
    let mid = &mut down[8..n + 8];
    for i in 0..n {
        mid[i] = u16::from(a[i]) + 2 * u16::from(b[i]) + 3 * u16::from(c[i]) + 2 * u16::from(d[i]) + u16::from(e[i]);
    }
    for k in 0..4 {
        let (first, last) = (down[8 + k], down[n + 4 + k]);
        (down[k], down[4 + k], down[n + 8 + k], down[n + 12 + k]) = (first, first, last, last);
    }
    let of = |px: usize| &down[4 * px..4 * px + n];
    let (a, b, c, d, e) = (of(0), of(1), of(2), of(3), of(4));
    // SAFETY: as in `bytes`.
    let out = unsafe { std::slice::from_raw_parts_mut(row.as_mut_ptr().cast::<u8>(), n) };
    for i in 0..n {
        let sum = a[i] + 2 * b[i] + 3 * c[i] + 2 * d[i] + e[i] + 40;
        // By 81.
        out[i] = (u32::from(sum) * 51_782 >> 22) as u8;
    }
    row.iter_mut().for_each(|p| *p |= 0xff00_0000);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// «Transparencia» from one end to the other, a step at a time, dark and light: over anything the
    /// pane goes a little each time, and the last step is one more. (It took 78 and 106 levels at once.)
    #[test]
    fn every_step_to_the_clear_end_is_a_small_one() {
        use crate::theme::skin::Surface;
        for light in [false, true] {
            for paper in [0xffff_ffffu32, 0xff00_0000, 0xff80_8080, 0xff20_60e0] {
                let mut had: Option<(f32, f32)> = None;
                let (mut steps, mut most) = (0, 0.0f32);
                for i in 0..=400 {
                    let mut s = Surface::GLASS;
                    s.set_clear(i as f32 / 400.0);
                    if had.is_some_and(|h| h.0 == s.opacity) {
                        continue;
                    }
                    let r = Recipe { light, frost: s.blur, depth: s.opacity, smoke: s.smoke, ..Recipe::default() };
                    let b = Behind::flat(paper, (8, 8), (0, 0), &r, None);
                    let seen = b.deep.iter().map(|p| srgb(luminance(*p)) * 255.0).sum::<f32>() / 64.0;
                    if let Some((_, was)) = had {
                        most = most.max((seen - was).abs());
                        assert!((seen - was).abs() < 15.0, "light {light}, {paper:08x}, {}: {was} -> {seen}", s.opacity);
                    }
                    (had, steps) = (Some((s.opacity, seen)), steps + 1);
                }
                assert!(steps > 40, "{steps}");
                eprintln!("light {light}, over {paper:08x}: {steps} steps, the biggest of {most:.1}");
            }
        }
    }

    /// Out of focus eight at a time is, byte by byte, what it is one by one: whatever the size, at
    /// every edge, and with as much frost as it is used with.
    #[test]
    #[cfg(target_arch = "x86_64")]
    fn a_row_out_of_focus_is_the_same_both_ways() {
        if !std::arch::is_x86_feature_detected!("avx2") {
            return;
        }
        for (w, h) in [(1, 1), (7, 3), (8, 40), (29, 9), (133, 31)] {
            let px: Vec<u32> = (0..w * h).map(|i| 0xff00_0000 | (i as u32 + 7).wrapping_mul(2_654_435_761) >> 8).chain([0xffff_ffff]).collect();
            for n in [1usize, 2, 5, 9, HALF - 1] {
                let mut half: Vec<u16> = (0..=n).map(|i| (170 / (n + 1 + i)) as u16).collect();
                half[0] = 256 - 2 * half[1..].iter().sum::<u16>();
                for y in 0..h {
                    let (mut down, mut a, mut b) = (vec![[0u16; 4]; w + 2 * n], vec![0u32; w], vec![0u32; w]);
                    soft_each(&px[..w * h], h, y, &half, &mut down, &mut a);
                    let mut down = vec![[0u16; 4]; w + 2 * n];
                    // SAFETY: it was looked at.
                    unsafe { soft_row(&px[..w * h], h, y, &half, &mut down, &mut b) };
                    assert!(a == b, "{w}x{h}, row {y}, {n}");
                }
            }
        }
    }
}
