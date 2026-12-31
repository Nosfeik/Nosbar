//! The shade under what is written on glass. The glass is clear and what is behind it is
//! anything: it is where the words are that it is made to read, and only as much as it takes.
//!
//! `Halo` is where: around the letters, whole next to them and gone a few px away. It is
//! worked out once from their raster and kept with it. How much is of each pixel that is
//! under them when they are painted, whatever that is (the pane, a piece of glass, a veil):
//! one that would not read under that ink goes as far as it takes, and the others nothing.
//! So two that lie over each other are one, and over what is dark there is no shade at all.

use super::behind::{contrast, lerp_px};
use crate::ui::Color;
use tiny_skia::Pixmap;

/// What a text and a glyph have over what is right under them, and a bit: at the end of a
/// stroke there is not all of the shade, and the colors are weighed with a square, and not
/// with the curve of the screen.
pub const TEXT: f32 = 4.5 * 1.19;
pub const GLYPH: f32 = 3.0 * 1.15;
/// With this much of that it reads, with a bit to spare and no shade; and how much lighter (or
/// darker) what is under it is where there is all of its shade, by how it is known (`Comes`).
const ENOUGH: [f32; 3] = [0.88, 0.90, 0.88];
/// What an ink is to have for no shade at all to come (`ink::nearer`), and a hair.
pub fn enough(least: f32) -> f32 {
    least * 0.91
}
const COMES: [f32; 3] = [0.0, 0.03, 0.012];

#[cfg(test)]
thread_local! {
    static NONE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}
/// What `paint` draws has no shade under anything: what they add is what is not the same with them.
#[cfg(test)]
pub(crate) fn without<R>(paint: impl FnOnce() -> R) -> R {
    NONE.set(true);
    let out = paint();
    NONE.set(false);
    out
}

/// How far the shade of letters `size` px tall goes.
pub fn reach(size: f32) -> i32 {
    (size * 0.8).clamp(8.0, 24.0).ceil() as i32
}

/// How much shade there is in each pixel around some letters.
pub struct Halo {
    /// Its first pixel, from the box of the text.
    pub x: i32,
    pub y: i32,
    pub w: usize,
    pub h: usize,
    cover: Vec<u8>,
}
impl Halo {
    /// Of `ink`, whose first pixel is at `at` of the box of the text.
    pub fn of(ink: &Pixmap, at: (i32, i32), size: f32) -> Self {
        super::costs();
        let far = reach(size);
        let (iw, ih) = (ink.width() as usize, ink.height() as usize);
        let (w, h) = (iw + 2 * far as usize, ih + 2 * far as usize);
        // It is soft: made at half its size, with a cell more at the end for what is between.
        let (sw, sh) = (w / 2 + 2, h / 2 + 2);
        let mut own = vec![0f32; sw * sh];
        for (y, row) in ink.data().chunks_exact(iw * 4).enumerate() {
            let to = &mut own[(y + far as usize) / 2 * sw..][..sw];
            for (x, p) in row.as_chunks::<4>().0.iter().enumerate() {
                if p[3] > 0 {
                    to[(x + far as usize) / 2] += f32::from(p[3]) * (1.0 / (4.0 * 255.0));
                }
            }
        }
        let mut wide = own.clone();
        let mut room = vec![0f32; sw * sh];
        boxed(&mut own, &mut room, sw, 1);
        // Three of them end where it does.
        let most = (far as usize / 2).saturating_sub(1).max(3);
        for r in [most / 3, (most + 1) / 3, (most + 2) / 3] {
            boxed(&mut wide, &mut room, sw, r);
        }
        let all: Vec<f32> = own.iter().zip(&wide).map(|(n, f)| 1.0 - (1.0 - (n * 14.0).min(1.0)) * (1.0 - (f * 6.0).min(0.94))).collect();
        let mut cover = vec![0u8; w * h];
        for (y, row) in cover.chunks_exact_mut(w).enumerate() {
            // Between the middles of the cells.
            let (up, down, k) = if y % 2 == 0 { ((y / 2).saturating_sub(1), y / 2, 0.75) } else { (y / 2, y / 2 + 1, 0.25) };
            lerp_rows(row, &all[up * sw..][..sw], &all[down * sw..][..sw], k);
        }
        Self { x: at.0 - far, y: at.1 - far, w, h, cover }
    }

    /// As it is under letters that go down (`turns` of a quarter to the right: 1), or up (3).
    /// Its place is then from the middle of the box of the text, that is `size` big.
    pub fn turned(&self, turns: i32, size: (f32, f32)) -> Self {
        let (cx, cy) = (self.x as f32 + self.w as f32 * 0.5 - size.0 * 0.5, self.y as f32 + self.h as f32 * 0.5 - size.1 * 0.5);
        let (w, h) = (self.h, self.w);
        let right = turns.rem_euclid(4) == 1;
        let cover = (0..w * h)
            .map(|i| {
                let (x, y) = (i % w, i / w);
                let (u, v) = if right { (y, self.h - 1 - x) } else { (self.w - 1 - y, x) };
                self.cover[v * self.w + u]
            })
            .collect();
        let (cx, cy) = if right { (-cy, cx) } else { (cy, -cx) };
        Self { x: (cx - w as f32 * 0.5).round() as i32, y: (cy - h as f32 * 0.5).round() as i32, w, h, cover }
    }

    /// The shade on `on`, with the box of the text at `at` of it.
    pub fn lay(&self, on: &mut Sheet, at: (i32, i32), shade: &Shade) {
        super::costs();
        let (x, y) = (at.0 + self.x, at.1 + self.y);
        let [x0, y0, x1, y1] = on.within([x, y, x + self.w as i32, y + self.h as i32]);
        if x0 >= x1 {
            return;
        }
        for j in y0..y1 {
            let cover = &self.cover[(j - y) as usize * self.w..][(x0 - x) as usize..(x1 - x) as usize];
            on.row(x0, j, cover, shade);
        }
    }
}

/// The same under a block of text that fills `area` ([x0, y0, x1, y1]): soft at its edges.
pub fn pool(on: &mut Sheet, area: [i32; 4], soft: f32, shade: &Shade) {
    let [x0, y0, x1, y1] = on.within(area);
    if x0 >= x1 || y0 >= y1 {
        return;
    }
    let near = |v: i32, a: i32, b: i32| {
        let t = ((v - a).min(b - 1 - v) as f32 / soft.max(1.0)).clamp(0.0, 1.0);
        t * t * (3.0 - 2.0 * t)
    };
    let across: Vec<f32> = (x0..x1).map(|x| near(x, area[0], area[2]) * 255.0).collect();
    let mut cover = vec![0u8; across.len()];
    for y in y0..y1 {
        let k = near(y, area[1], area[3]);
        cover.iter_mut().zip(&across).for_each(|(c, a)| *c = (a * k) as u8);
        on.row(x0, y, &cover, shade);
    }
}

/// How a shade comes where what is under an ink stops being enough for it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Comes {
    /// All there is of it, a bit before that: over something busy, on a glass that is clearer than
    /// the shell's own.
    Whole,
    /// Softly, on the shell's own: what reads there as it is has none, or there would be a blot
    /// around a word that asks for nothing.
    Soft,
    /// The same at once, where what is under it is known for sure (`level`, on a smoked pane).
    Sure,
}
/// Which way and how far an ink asks what is under it to go.
#[derive(Clone, Copy)]
pub struct Shade {
    /// Under a light ink it goes darker.
    dark: bool,
    /// How much of the way to black, or to white, of 256, by how light what is there is.
    way: [u16; 256],
    /// Whatever is behind there, it is taken for a gray as light as that (`level`).
    level: Option<u32>,
}
impl Shade {
    /// What is under it by that, if it says so (`level`).
    pub fn leveled(&self) -> Option<u32> {
        self.level
    }
    /// The same wherever it is laid: all of the pane is as light as that for it. What is in a
    /// list goes with it, and is not another thing at each step.
    pub fn level(self, seen: Option<u8>) -> Self {
        Self { level: seen.map(|v| u32::from_le_bytes([v, v, v, 255])), ..self }
    }
    /// For `ink` to have `least` over what it is on.
    pub fn of(ink: Color, least: f32, comes: Comes) -> Self {
        type Key = (Color, u32, Comes);
        thread_local! {
            static LAST: std::cell::RefCell<Vec<(Key, Shade)>> = const { std::cell::RefCell::new(Vec::new()) };
        }
        let key = (ink, least.to_bits(), comes);
        LAST.with_borrow_mut(|all| {
            if let Some(i) = all.iter().position(|(k, _)| *k == key) {
                return all[i].1;
            }
            if all.len() >= 12 {
                all.remove(0);
            }
            let one = Self::made(ink, least, comes);
            all.push((key, one));
            one
        })
    }
    /// So much of it, 0..=1.
    pub fn part(self, k: f32) -> Self {
        let k = (k.clamp(0.0, 1.0) * 256.0) as u32;
        if k == 256 { self } else { Self { way: self.way.map(|v| (u32::from(v) * k >> 8) as u16), ..self } }
    }
    fn made(ink: Color, least: f32, comes: Comes) -> Self {
        let dark = {
            let y = crate::theme::luminance(ink) as f32;
            contrast(y, 0.0) >= contrast(y, 1.0)
        };
        let a = f32::from(ink.a) / 255.0;
        // The gray that reads under it, 0..=1. One that lets some of that through is less of
        // an ink for it, and needs more.
        let reads = |least: f32| {
            let mut to = if dark { 0.3 } else { 0.7 };
            for _ in 0..4 {
                let seen = [ink.r, ink.g, ink.b].map(|v| (f32::from(v) * a + to * 255.0 * (1.0 - a) + 0.5) as u8);
                let y = crate::theme::luminance(Color { r: seen[0], g: seen[1], b: seen[2], a: 255 }) as f32;
                let ground = if dark { (y + 0.05) / least - 0.05 } else { (y + 0.05) * least - 0.05 };
                to = super::behind::srgb(ground.clamp(0.004, 0.92));
            }
            to
        };
        // And the one from which on it needs some.
        let (to, from) = (reads(least), reads(least * ENOUGH[comes as usize]));
        // One that is hardly there has as little of it.
        let much = (a * 2.0).min(1.0) * 256.0;
        let way = std::array::from_fn(|i| {
            let v = i as f32 / 255.0;
            // (In the dark it is the square of it: `row`.)
            let (a, past) = if dark {
                (1.0 - to / v.sqrt().max(to), v.sqrt() - from)
            } else {
                (1.0 - (1.0 - to) / (1.0 - v.min(to)), from - v)
            };
            let over = COMES[comes as usize];
            let t = if over > 0.0 { (past / over).clamp(0.0, 1.0) } else { 1.0 };
            (a * much * t * t * (3.0 - 2.0 * t)).ceil() as u16
        });
        Self { dark, way, level: None }
    }
    /// What `own` is with `cover` of it, `seen` being it over what is behind.
    #[inline(always)]
    fn light(&self, seen: u32) -> usize {
        let [r, g, b] = [seen & 255, seen >> 8 & 255, seen >> 16 & 255];
        (if self.dark { (54 * r * r + 183 * g * g + 19 * b * b) >> 16 } else { (54 * r + 183 * g + 19 * b) >> 8 }) as usize & 255
    }
    #[inline(always)]
    fn on(&self, own: u32, seen: u32, cover: u8) -> u32 {
        let k = u32::from(self.way[self.light(seen)]) * u32::from(cover) / 255;
        if k == 0 { own } else { lerp_px(own, if self.dark { 0xff00_0000 } else { 0xffff_ffff }, k) }
    }
}

/// What it is laid on: premultiplied RGBA, and what will be seen through it where it is
/// not whole.
pub struct Sheet<'a> {
    pub px: &'a mut [[u8; 4]],
    pub stride: usize,
    /// Where it may be: [x0, y0, x1, y1] of `px`.
    pub clip: [i32; 4],
    /// The body of the pane, and where the first pixel of `px` is on it. None: nobody knows.
    pub under: Option<(&'a super::Behind, (i32, i32))>,
    /// It is in a lens, that shows what is behind and not the body.
    pub clear: bool,
    /// What the pane goes for its ink to read (`ground`), where `px` does not have it.
    pub ground: Option<&'a super::ground::Under>,
}
impl Sheet<'_> {
    /// Whether anything there is what `shade` would change. What is behind is out of focus: one
    /// of each few px says it. Most words read as they are, and their shade is never made.
    pub fn asks(&self, area: [i32; 4], shade: &Shade) -> bool {
        // (A bit before it asks for some.)
        let asks = |v: usize| shade.way[if shade.dark { (v + 6).min(255) } else { v.saturating_sub(6) }] > 0;
        self.any(area, shade.level, |px| asks(shade.light(px))).unwrap_or(true)
    }
    /// What there is under some words where that is worst for their ink: the lightest of it for a
    /// light one (`dark`), or the darkest. None: nobody knows, or there is nothing of it here.
    pub fn worst(&self, area: [i32; 4], level: Option<u32>, dark: bool) -> Option<Color> {
        let mut worst: Option<(u32, u32)> = None;
        self.any(area, level, |px| {
            let [r, g, b, _] = px.to_le_bytes().map(u32::from);
            let v = 54 * r * r + 183 * g * g + 19 * b * b;
            if worst.is_none_or(|w| if dark { v > w.0 } else { v < w.0 }) {
                worst = Some((v, px));
            }
            false
        })?;
        worst.map(|(_, px)| px.to_le_bytes()).map(|[r, g, b, _]| Color::rgb(r, g, b))
    }
    /// Whether all of that is in what is painted.
    pub fn has(&self, area: [i32; 4]) -> bool {
        self.within(area) == area
    }
    /// Whether `f` says yes to any of what is seen there (what is painted over the body of the
    /// pane), one of each few px. None: nobody knows what is behind some of it.
    fn any(&self, area: [i32; 4], level: Option<u32>, mut f: impl FnMut(u32) -> bool) -> Option<bool> {
        super::costs();
        const STEP: usize = 4;
        let [x0, y0, x1, y1] = self.within(area);
        if x0 >= x1 || y0 >= y1 {
            return Some(false);
        }
        let (b, (dx, dy)) = self.under.filter(|(b, _)| b.veil.is_none())?;
        let rows = (y0..y1).step_by(STEP);
        if let Some(level) = level.filter(|_| !self.clear) {
            for y in rows {
                if self.px[y as usize * self.stride..][x0 as usize..x1 as usize].iter().step_by(STEP).any(|px| f(super::over(level, u32::from_le_bytes(*px)))) {
                    return Some(true);
                }
            }
            return Some(false);
        }
        let own = if self.clear { &b.clear[..] } else { &b.deep[..] };
        // (What a lens shows has the tone of its pane.)
        let lens = self.clear.then(|| super::lens::Glass::of(b));
        let ground = self.ground.filter(|_| !self.clear);
        let mut body = Vec::new();
        let from = x0 + dx - b.at.0;
        for y in rows {
            let v = y + dy - b.at.1;
            if v < 0 || v as usize >= b.h || from < 0 || (x1 + dx - b.at.0) as usize > b.w {
                return None;
            }
            let row = &self.px[y as usize * self.stride..][x0 as usize..x1 as usize];
            let mut under = &own[v as usize * b.w + from as usize..][..(x1 - x0) as usize];
            if let Some(g) = ground {
                body.clear();
                body.extend_from_slice(under);
                g.body(x0 + dx, y + dy, &mut body);
                under = &body;
            }
            if row.iter().zip(under).step_by(STEP).any(|(px, own)| {
                let own = own | 0xff00_0000;
                f(super::over(lens.as_ref().map_or(own, |l| l.px(own)), u32::from_le_bytes(*px)))
            }) {
                return Some(true);
            }
        }
        Some(false)
    }
    fn within(&self, [x0, y0, x1, y1]: [i32; 4]) -> [i32; 4] {
        let c = self.clip;
        [x0.max(c[0]), y0.max(c[1]), x1.min(c[2]), y1.min(c[3])]
    }
    fn row(&mut self, x: i32, y: i32, cover: &[u8], shade: &Shade) {
        if cover.is_empty() {
            return;
        }
        #[cfg(test)]
        if NONE.get() {
            return;
        }
        let row = &mut self.px[y as usize * self.stride + x as usize..][..cover.len()];
        if let Some(level) = shade.level.filter(|_| !self.clear) {
            for (px, cover) in row.iter_mut().zip(cover).filter(|(_, c)| **c > 0) {
                let own = u32::from_le_bytes(*px);
                *px = shade.on(own, super::over(level, own), *cover).to_le_bytes();
            }
            return;
        }
        let mut body = Vec::new();
        let deep = self.under.and_then(|(b, (dx, dy))| {
            let (x, y) = (x + dx - b.at.0, y + dy - b.at.1);
            let there = b.veil.is_none() && x >= 0 && y >= 0 && (y as usize) < b.h && x as usize + cover.len() <= b.w;
            let px = if self.clear { &b.clear[..] } else { &b.deep[..] };
            there.then(|| &px[y as usize * b.w + x as usize..][..cover.len()])
        });
        let deep = match (deep, self.ground.filter(|_| !self.clear), self.under) {
            (Some(deep), Some(g), Some((_, (dx, dy)))) => {
                body.extend_from_slice(deep);
                g.body(x + dx, y + dy, &mut body);
                Some(&body[..])
            }
            (Some(deep), None, Some((b, _))) if self.clear => {
                let lens = super::lens::Glass::of(b);
                body.extend(deep.iter().map(|p| lens.px(*p)));
                Some(&body[..])
            }
            _ => deep,
        };
        for (i, (px, cover)) in row.iter_mut().zip(cover).enumerate() {
            if *cover == 0 {
                continue;
            }
            let own = u32::from_le_bytes(*px);
            let seen = match deep {
                _ if own >> 24 == 255 => own,
                Some(deep) => super::over(deep[i] | 0xff00_0000, own),
                // Nobody knows what is behind it: it stays.
                None => continue,
            };
            *px = shade.on(own, seen, *cover).to_le_bytes();
        }
    }
}

/// The mean of the `2 r + 1` around each, across and down. What is past its ends is nothing.
fn boxed(px: &mut [f32], room: &mut [f32], w: usize, r: usize) {
    if r == 0 {
        return;
    }
    let n = 1.0 / (2 * r + 1) as f32;
    for (row, out) in px.chunks_exact(w).zip(room.chunks_exact_mut(w)) {
        let mut s: f32 = row[..r.min(w)].iter().sum();
        for x in 0..w {
            s += if x + r < w { row[x + r] } else { 0.0 };
            out[x] = s * n;
            s -= if x >= r { row[x - r] } else { 0.0 };
        }
    }
    let h = room.len() / w;
    let mut s = vec![0f32; w];
    let add = |s: &mut [f32], y: usize, k: f32| s.iter_mut().zip(&room[y * w..]).for_each(|(s, v)| *s += v * k);
    (0..r.min(h)).for_each(|y| add(&mut s, y, 1.0));
    for y in 0..h {
        if y + r < h {
            add(&mut s, y + r, 1.0);
        }
        px[y * w..][..w].iter_mut().zip(&s).for_each(|(o, s)| *o = if *s > 1e-4 { s * n } else { 0.0 });
        if y >= r {
            add(&mut s, y - r, -1.0);
        }
    }
}
/// A row at twice the size of its cells, `k` of the way from `up` to `down`.
fn lerp_rows(row: &mut [u8], up: &[f32], down: &[f32], k: f32) {
    let at = |i: usize| up[i] + (down[i] - up[i]) * k;
    let mut last = at(0);
    for (i, two) in row.chunks_mut(2).enumerate() {
        let (here, next) = (at(i), at(i + 1));
        two[0] = ((here + (last - here) * 0.25) * 255.0) as u8;
        if let Some(second) = two.get_mut(1) {
            *second = ((here + (next - here) * 0.25) * 255.0) as u8;
        }
        last = here;
    }
}
