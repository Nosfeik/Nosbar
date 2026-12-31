//! A pane of glass on the screen: a shape (rounded boxes that run into each
//! other as drops do, and into the edge they hang from), the picture behind it
//! bent in its rim, and a hair of light on its outline.
//!
//! In the rim the picture is pulled from inside, the more the nearer to the outline: the
//! outer half of it is a mirror, and nothing from outside is ever seen there. It is less out
//! of focus than the body, and its colors part a bit.
//!
//! What a pixel is depends on where it is on the output and how far it is from
//! the outline, and on nothing else: a pane that moves only changes at its
//! edges, and two that touch are painted each by itself and no seam shows.
//!
//! Pixels are premultiplied RGBA in a u32, R in the lowest byte.

use std::sync::OnceLock;

use super::behind::{lerp_px, Behind, Through, Veil};

/// `src` (premultiplied) over `dst`.
#[inline(always)]
pub fn over(dst: u32, src: u32) -> u32 {
    let ia = 255 - (src >> 24);
    if ia == 255 {
        return dst;
    }
    let (rb, ga) = (dst & 0x00ff_00ff, dst >> 8 & 0x00ff_00ff);
    let (rb, ga) = (rb * ia + 0x0080_0080, ga * ia + 0x0080_0080);
    let rb = (rb + (rb >> 8 & 0x00ff_00ff)) >> 8 & 0x00ff_00ff;
    let ga = (ga + (ga >> 8 & 0x00ff_00ff)) & 0xff00_ff00;
    src.wrapping_add(rb | ga)
}
/// All of a pixel at `k` (0..=256).
#[inline(always)]
pub fn dim(px: u32, k: u32) -> u32 {
    ((px & 0x00ff_00ff) * k >> 8 & 0x00ff_00ff) | ((px >> 8 & 0x00ff_00ff) * k & 0xff00_ff00)
}
#[inline(always)]
pub fn over_at(dst: u32, src: u32, k: u32) -> u32 {
    over(dst, dim(src, k))
}

// --------------------------------------------------------------- its shape

/// A rounded box, px of the output.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Slab {
    pub x0: f32,
    pub y0: f32,
    pub x1: f32,
    pub y1: f32,
    pub r: f32,
    /// How much smaller its arcs with the others are than the ones of the shape: one
    /// that hardly comes out has no room for them.
    pub less: f32,
    /// How wide its rim can be; 0.0: as the one of the pane. Wider than its corners are
    /// round, what is bent there would have a crease from each of them.
    pub rim: f32,
}
impl Slab {
    pub fn new(x: f32, y: f32, w: f32, h: f32, r: f32) -> Self {
        Self { x0: x, y0: y, x1: x + w, y1: y + h, r: r.min(w / 2.0).min(h / 2.0).max(0.0), less: 0.0, rim: 0.0 }
    }
    #[inline(always)]
    fn rim(&self) -> f32 {
        if self.rim > 0.0 { self.rim } else { WIDE }
    }
    /// Distance to its outline, negative inside, and which way is out.
    #[inline(always)]
    pub fn field(&self, x: f32, y: f32) -> Field {
        let rim = self.rim();
        let (cx, cy) = ((self.x0 + self.x1) * 0.5, (self.y0 + self.y1) * 0.5);
        let (dx, dy) = (x - cx, y - cy);
        let (qx, qy) = (dx.abs() - (self.x1 - cx) + self.r, dy.abs() - (self.y1 - cy) + self.r);
        let (sx, sy) = (1f32.copysign(dx), 1f32.copysign(dy));
        if qx > 0.0 && qy > 0.0 {
            let len = (qx * qx + qy * qy).sqrt().max(1e-4);
            Field { d: len - self.r, nx: qx / len * sx, ny: qy / len * sy, rim }
        } else if qx > qy {
            Field { d: qx - self.r, nx: sx, ny: 0.0, rim }
        } else {
            Field { d: qy - self.r, nx: 0.0, ny: sy, rim }
        }
    }
}

/// Of a rim that is as wide as the pane says.
const WIDE: f32 = 1e4;

#[derive(Clone, Copy, Debug)]
pub struct Field {
    pub d: f32,
    pub nx: f32,
    pub ny: f32,
    /// How wide the rim can be there.
    pub rim: f32,
}
impl Field {
    const FAR: Self = Self { d: 1e6, nx: 0.0, ny: 1.0, rim: WIDE };
    /// The two as one body: where they are closer than `k` the surface between
    /// them is an arc of that radius, as between two drops. It is the joint of
    /// the bar, for anything that touches.
    ///
    /// `level`: two that look the same way are one edge, with nothing to fill
    /// between them, and the arc is for the angle they make.
    #[inline(always)]
    fn joined(self, o: Self, k: f32, level: bool) -> Self {
        let alike = (self.nx * o.nx + self.ny * o.ny).max(0.0);
        let k = if level { k * (1.0 - alike * alike * alike * alike) } else { k };
        let (u, v) = (k - self.d, k - o.d);
        if u > 0.0 && v > 0.0 {
            let len = (u * u + v * v).sqrt();
            Self { d: k - len, nx: (u * self.nx + v * o.nx) / len, ny: (u * self.ny + v * o.ny) / len, rim: (u * self.rim + v * o.rim) / (u + v) }
        } else if self.d < o.d {
            self
        } else {
            o
        }
    }
}

/// The edge something hangs from: the way from it, and where it is on each half
/// (`Outline::shelf`), `mid` between the two.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Wall {
    pub out: (f32, f32),
    pub at: [f32; 2],
    pub mid: f32,
    /// Where what hangs starts, at that edge or before it. Of what is there it
    /// covers one row, as ink does: the rest is somebody else's.
    pub start: f32,
}
impl Wall {
    /// Where it is, for what is there along it.
    #[inline(always)]
    fn at(&self, x: f32, y: f32) -> f32 {
        let along = if self.out.0 == 0.0 { x } else { y };
        self.at[usize::from(along >= self.mid)]
    }
    #[inline(always)]
    fn field(&self, x: f32, y: f32) -> Field {
        let at = self.at(x, y);
        Field { d: x * self.out.0 + y * self.out.1 - at * (self.out.0 + self.out.1), nx: self.out.0, ny: self.out.1, rim: WIDE }
    }
    /// How far that is from where what hangs starts. (An edge whose arcs end sooner is further
    /// back, `glass::held`, and what it hangs from is not: its shadow is still there.)
    #[inline(always)]
    fn past(&self, x: f32, y: f32) -> f32 {
        x * self.out.0 + y * self.out.1 - self.start * (self.out.0 + self.out.1)
    }
    /// What there is of that box from where what hangs starts, and a row before it.
    fn keeps(&self, [x0, y0, x1, y1]: [i32; 4]) -> [i32; 4] {
        let (from, to) = ((self.start - 1.5).ceil() as i32, (self.start + 0.5).floor() as i32 + 1);
        match self.out {
            (0.0, down) if down > 0.0 => [x0, y0.max(from), x1, y1],
            (0.0, _) => [x0, y0, x1, y1.min(to)],
            (right, _) if right > 0.0 => [x0.max(from), y0, x1, y1],
            _ => [x0, y0, x1.min(to), y1],
        }
    }
    /// How far the nearest of a tile is from it, whichever half it is of.
    fn near(&self, [x0, y0, x1, y1]: [f32; 4]) -> f32 {
        let far = |at: f32| {
            let d = |x: f32, y: f32| x * self.out.0 + y * self.out.1 - at * (self.out.0 + self.out.1);
            d(x0, y0).min(d(x1, y1))
        };
        far(self.at[0]).min(far(self.at[1]))
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Shape<'a> {
    pub slabs: &'a [Slab],
    pub wall: Option<Wall>,
    /// The radius of the arcs between its parts.
    pub joint: f32,
    /// Its parts are hills that run into each other (icons that grow), and not
    /// strips that end on one line.
    pub hills: bool,
}
impl Shape<'_> {
    /// The body, and the body without what it hangs from (which has a shadow
    /// of its own, or none).
    #[inline(always)]
    pub fn field(&self, x: f32, y: f32) -> (Field, f32) {
        let mut f = Field::FAR;
        for s in self.slabs {
            f = f.joined(s.field(x, y), self.arc(s), !self.hills);
        }
        match &self.wall {
            // It has no rim of its own there.
            Some(w) => (f.joined(Field { rim: f.rim, ..w.field(x, y) }, self.joint, false), f.d),
            None => (f, f.d),
        }
    }
    /// The radius of the arcs of that part with the ones before it.
    #[inline(always)]
    fn arc(&self, s: &Slab) -> f32 {
        let k = self.joint - s.less;
        if k > 0.0 { k } else { 0.0 }
    }
    pub fn bounds(&self, by: f32) -> [i32; 4] {
        let mut b = [f32::MAX, f32::MAX, f32::MIN, f32::MIN];
        for s in self.slabs {
            b = [b[0].min(s.x0), b[1].min(s.y0), b[2].max(s.x1), b[3].max(s.y1)];
        }
        [(b[0] - by).floor() as i32, (b[1] - by).floor() as i32, (b[2] + by).ceil() as i32, (b[3] + by).ceil() as i32]
    }
}

// ------------------------------------------------------------- its optics

/// How the rim is, px.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Optics {
    /// How wide it is, the widest there is in it.
    pub rim: f32,
    /// How far it pulls what it shows, in rims.
    pub reach: f32,
    /// How wide the hair of light in the outline is.
    pub line: f32,
    /// The light in it, 1 at rest.
    pub glow: f32,
    /// Where the light goes: away from what it hangs from.
    pub light: (f32, f32),
    pub shadow: f32,
    /// The sigma of the shadow, and where it ends.
    pub cast: (f32, f32),
    /// Next to what it hangs from there is a shadow already.
    pub shaded: bool,
    /// The color of the light, sRGB; None: white.
    pub tone: Option<[f32; 3]>,
    /// A lens: what is behind it is seen through it as it is.
    pub clear: bool,
}
impl Optics {
    /// Of a rim `rim` px wide at `scale` px for each logical one.
    pub fn of(rim: f32, scale: f32, light: (f32, f32)) -> Self {
        Self { rim, reach: 1.0, line: scale.max(1.0).sqrt(), glow: 1.0, light, shadow: 1.0, cast: shadow_of(rim), shaded: false, tone: None, clear: false }
    }
    /// Of a clear lens whose corners are `r` px round.
    pub fn lens(r: f32, scale: f32) -> Self {
        Self { clear: true, reach: 0.93, ..Self::of(r.min(20.0 * scale), scale, (0.0, 1.0)) }
    }
    /// How far its shadow goes.
    pub fn spread(&self) -> f32 {
        self.cast.1
    }
}
/// How much further than the green the red is pulled from, and how much less the blue is.
/// Where the outline looks down it is the other way round, and half of it.
const SPLIT: f32 = 0.17;
#[inline(always)]
fn parts(ny: f32) -> f32 {
    let down = if ny > 0.0 { ny } else { 0.0 };
    SPLIT * (1.0 - 1.45 * down * down)
}
/// The most that the parting puts of a color in a pixel of a pane, or takes, of 255 of what is
/// behind. Windows end along the edge of a pane, and there, for as many pixels as it parts,
/// the red of a white one was seen without its blue: an orange line as long as the pane, in
/// the dark and in light. What has little contrast parts as it did, and a lens, that is small
/// and moves, does with all of it.
const STRAY: f32 = 8.0;
/// A color from where it is parted to, `split`, where the green is over `own` of it.
#[inline(always)]
fn stray(own: f32, split: f32, most: f32) -> f32 {
    let d = split - own;
    if d > most { own + most } else if d < -most { own - most } else { split }
}
/// The hair of light: where the outline looks up, where it looks down and at its sides, in
/// the dark and in light. What there is of it one px further in.
const HAIR: [[f32; 3]; 2] = [[0.25, 0.31, 0.02], [0.72, 0.62, 0.10]];
const INNER: f32 = 0.33;
/// The dark one right out of it: everywhere, and what there is more of it at its sides.
const RING: [[f32; 2]; 2] = [[0.05, 0.17], [0.045, 0.13]];
/// How dark the shadow is.
const SHADOW: [f32; 2] = [0.21, 0.14];
/// The shadow under a rim: its sigma, and where it ends.
pub fn shadow_of(rim: f32) -> (f32, f32) {
    let sigma = rim * 0.34;
    (sigma, sigma * 2.9)
}

/// What each distance from the edge does, by its place in the rim (128ths).
struct Curves {
    /// How far from inside it is pulled, 1 the most: the square of what is left of the rim.
    bend: [f32; 129],
    /// How much of what is seen is in focus.
    mix: [f32; 129],
    /// Where the light gathers that there is over the one at rest.
    soft: [f32; 129],
}
fn curves() -> &'static Curves {
    static C: OnceLock<Curves> = OnceLock::new();
    C.get_or_init(|| {
        let of = |f: fn(f32) -> f32| std::array::from_fn(|i| f(i as f32 / 128.0));
        Curves {
            bend: of(|t| (1.0 - t) * (1.0 - t)),
            mix: of(|t| 0.84 * (1.0 - t / 0.85).max(0.0).powf(0.85)),
            soft: of(|t| (1.0 - t).powi(3)),
        }
    })
}

fn falloff(t: f32) -> f32 {
    let x = (0.5 - t / 4.8).clamp(0.0, 1.0);
    x * x * x * (x * (x * 6.0 - 15.0) + 10.0)
}

/// Pixels to paint in: `clip` ([x0, y0, x1, y1]) of a picture whose first one
/// is at `at` of the output and whose rows are `stride` long.
pub struct Canvas<'a> {
    pub px: &'a mut [u32],
    pub stride: usize,
    pub at: (i32, i32),
    pub clip: [i32; 4],
}
impl Canvas<'_> {
    #[inline(always)]
    fn to(&self, x: i32, y: i32) -> usize {
        (y - self.at.1) as usize * self.stride + (x - self.at.0) as usize
    }
}

const TILE: i32 = 16;
/// Rows of the output that are looked at together: painted in any other parts
/// it is the same picture, more slowly.
pub const BAND: i32 = TILE;

/// The glass on `out`, over the whole of its clip: clear where there is none.
pub fn paint(behind: &Behind, shape: &Shape, o: &Optics, out: &mut Canvas) {
    let clip = out.clip;
    if clip[2] <= clip[0] || clip[3] <= clip[1] {
        return;
    }
    let reach = o.spread().max(shape.joint);
    let b = shape.bounds(reach);
    // Nothing of it is past the edge it hangs from, but for one row (`Drawn::bounds`): what is there
    // is of who has that edge. Its arcs may end further back than it (`held`), and there they are cut:
    // what was painted there nobody took away again, a strip of a page over the bar it came out of.
    let b = shape.wall.as_ref().map_or(b, |w| w.keeps(b));
    let [x0, y0, x1, y1] = [clip[0].max(b[0]), clip[1].max(b[1]), clip[2].min(b[2]), clip[3].min(b[3])];
    let clear = |out: &mut Canvas, [x0, y0, x1, y1]: [i32; 4]| {
        for y in y0..if x1 > x0 { y1 } else { y0 } {
            let from = out.to(x0, y);
            out.px[from..from + (x1 - x0) as usize].fill(0);
        }
    };
    if x0 >= x1 || y0 >= y1 {
        return clear(out, clip);
    }
    clear(out, [clip[0], clip[1], clip[2], y0]);
    clear(out, [clip[0], y1, clip[2], clip[3]]);
    clear(out, [clip[0], y0, x0, y1]);
    clear(out, [x1, y0, clip[2], y1]);
    let half = TILE as f32 * 0.5;
    let diagonal = half * std::f32::consts::SQRT_2;
    let ink = Ink::new(behind, o);
    let mut all = Vec::with_capacity(shape.slabs.len());
    let mut sides: Vec<Side> = Vec::new();
    let mut ty = y0;
    while ty < y1 {
        // Tiles of the output, so that what is painted again gets the same ones.
        let ye = ((ty.div_euclid(TILE) + 1) * TILE).min(y1);
        let mut tx = x0;
        while tx < x1 {
            let xe = ((tx.div_euclid(TILE) + 1) * TILE).min(x1);
            let (cx, cy) = (tx.div_euclid(TILE) as f32 * TILE as f32 + half, ty.div_euclid(TILE) as f32 * TILE as f32 + half);
            let (f, bare) = shape.field(cx, cy);
            // Where it hangs, there is an edge that is none (`Wall::at`).
            let walled = shape.wall.as_ref().is_some_and(|w| w.near([tx as f32, ty as f32, xe as f32, ye as f32]) < 0.0);
            if !walled && f.d + diagonal < -(o.rim + 0.5) {
                // As far as it goes on being that.
                let mut xe = xe;
                while xe < x1 {
                    let next = (xe + TILE).min(x1);
                    let on = shape.field(cx + (xe - tx.div_euclid(TILE) * TILE) as f32, cy).0;
                    if on.d + diagonal >= -(o.rim + 0.5) || shape.wall.as_ref().is_some_and(|w| w.near([xe as f32, ty as f32, next as f32, ye as f32]) < 0.0) {
                        break;
                    }
                    xe = next;
                }
                for y in ty..ye {
                    let to = out.to(tx, y);
                    ink.body(tx, y, &mut out.px[to..to + (xe - tx) as usize]);
                }
                tx = xe;
                continue;
            }
            if !walled && bare - diagonal >= reach {
                clear(out, [tx, ty, xe, ye]);
                tx = xe;
                continue;
            }
            all.clear();
            all.extend(shape.slabs.iter().copied().filter(|s| s.field(cx, cy).d < diagonal + reach));
            if all.is_empty() {
                all.extend_from_slice(shape.slabs);
            }
            let near = Shape { slabs: &all, ..*shape };
            if let Some((slab, end)) = ink.straight(shape, &all, [tx, ty, x1, ye], reach) {
                // A lower or an upper edge with nothing else near: each row of
                // it is one distance.
                for y in ty..ye {
                    let to = out.to(tx, y);
                    ink.row(&slab, tx, y, &mut out.px[to..to + (end - tx) as usize]);
                }
                tx = end;
                continue;
            }
            if let Some(slab) = ink.upright(shape, &all, [tx, ty, xe, ye]) {
                // A side: each column of it is one distance, from end to end of it.
                let side = match sides.iter().position(|s| s.x == tx && s.n == (xe - tx) as usize && s.of == slab) {
                    Some(i) => &sides[i],
                    None => {
                        sides.push(ink.side_of(&slab, tx, (xe - tx) as usize, ty));
                        &sides[sides.len() - 1]
                    }
                };
                ink.across(side, ty..ye, out);
                tx = xe;
                continue;
            }
            for y in ty..ye {
                let to = out.to(tx, y);
                let row = &mut out.px[to..to + (xe - tx) as usize];
                ink.lane(&near, tx, y, row);
                let Some(w) = shape.wall.as_ref().filter(|_| walled) else { continue };
                for (x, px) in (tx..xe).zip(row) {
                    let deep = w.field(x as f32 + 0.5, y as f32 + 0.5).d;
                    if deep < 0.0 {
                        *px = ink.inside_the_wall(&near, w, x, y, deep);
                    }
                }
            }
            tx = xe;
        }
        ty = ye;
    }
}

/// Something that hangs and has arcs smaller than this hardly comes out of what it hangs from.
const FLUSH: f32 = 2.0;

/// So many pixels of a row at once.
const N: usize = TILE as usize;
type Lane = [f32; N];
/// `Field` of each of them.
#[derive(Clone, Copy)]
struct Fields {
    d: Lane,
    nx: Lane,
    ny: Lane,
    rim: Lane,
}
impl Fields {
    #[inline(always)]
    fn of(s: &Slab, x: &Lane, y: f32) -> Self {
        let mut f = Self { d: [0.0; N], nx: [0.0; N], ny: [0.0; N], rim: [s.rim(); N] };
        let (cx, cy) = ((s.x0 + s.x1) * 0.5, (s.y0 + s.y1) * 0.5);
        let (dy, wide) = (y - cy, s.x1 - cx);
        let (qy, sy) = (dy.abs() - (s.y1 - cy) + s.r, 1f32.copysign(dy));
        for i in 0..N {
            let dx = x[i] - cx;
            let (qx, sx) = (dx.abs() - wide + s.r, 1f32.copysign(dx));
            let len = (qx * qx + qy * qy).sqrt();
            let len = if len > 1e-4 { len } else { 1e-4 };
            let (corner, aside) = ((qx > 0.0) & (qy > 0.0), qx > qy);
            f.d[i] = if corner { len } else if aside { qx } else { qy } - s.r;
            f.nx[i] = if corner { qx / len * sx } else if aside { sx } else { 0.0 };
            f.ny[i] = if corner { qy / len * sy } else if aside { 0.0 } else { sy };
        }
        f
    }
    #[inline(always)]
    fn joined(&self, o: &Self, k: f32, level: bool) -> Self {
        let mut f = *self;
        for i in 0..N {
            let alike = self.nx[i] * o.nx[i] + self.ny[i] * o.ny[i];
            let alike = if alike > 0.0 { alike } else { 0.0 };
            let k = if level { k * (1.0 - alike * alike * alike * alike) } else { k };
            let (u, v) = (k - self.d[i], k - o.d[i]);
            let len = (u * u + v * v).sqrt();
            let (both, near) = ((u > 0.0) & (v > 0.0), self.d[i] < o.d[i]);
            let pick = |arc: f32, a: f32, b: f32| if both { arc } else if near { a } else { b };
            f.d[i] = pick(k - len, self.d[i], o.d[i]);
            f.nx[i] = pick((u * self.nx[i] + v * o.nx[i]) / len, self.nx[i], o.nx[i]);
            f.ny[i] = pick((u * self.ny[i] + v * o.ny[i]) / len, self.ny[i], o.ny[i]);
            f.rim[i] = pick((u * self.rim[i] + v * o.rim[i]) / (u + v), self.rim[i], o.rim[i]);
        }
        f
    }
    #[inline(always)]
    fn of_wall(w: &Wall, x: &Lane, y: f32, rim: Lane) -> Self {
        let far = |x: f32| w.field(x, y).d;
        Self { d: std::array::from_fn(|i| far(x[i])), nx: [w.out.0; N], ny: [w.out.1; N], rim }
    }
}

/// The ink of a veil at that much, premultiplied.
fn ink_at(v: Veil, a: f32) -> u32 {
    let q = |v: f32| (v * a + 0.5) as u32;
    let [r, g, b] = v.ink.map(f32::from);
    q(r) | q(g) << 8 | q(b) << 16 | q(255.0) << 24
}

/// Some columns of a side, up to `N` from `x` on: what does not change from row to row.
struct Side {
    of: Slab,
    x: i32,
    n: usize,
    /// The ones that are of one color from end to end, and if they all are.
    flat: [u32; N],
    plain: bool,
    /// From which to which they are only the picture, and the ones the outline goes through.
    deep: (usize, usize),
    edge: (usize, usize),
    /// Where each is in the picture.
    own: [u32; N],
    /// Of the ones in the rim: where the body is taken from in its row, and each color, how
    /// much of the next one, and the light there.
    from: [u32; N],
    at: [[u32; N]; 3],
    next: [[u32; N]; 3],
    part: [Lane; 3],
    mix: Lane,
    shine: Lane,
    /// From which to which they are.
    rims: (usize, usize),
}
struct Ink<'a> {
    b: &'a Behind,
    o: &'a Optics,
    sigma: f32,
    c: &'static Curves,
    /// What it does to what is in focus, how much of that there is, and the color of its light.
    through: Through,
    clears: f32,
    to: [f32; 3],
    /// `STRAY`.
    most: f32,
}
impl<'a> Ink<'a> {
    fn new(b: &'a Behind, o: &'a Optics) -> Self {
        let (through, clears) = if o.clear { (Through::lens(b.light), 1.0) } else { (b.through, b.clears) };
        Self { b, o, sigma: o.cast.0.max(0.1), c: curves(), through, clears, to: o.tone.unwrap_or([255.0; 3]), most: if o.clear { 255.0 } else { STRAY } }
    }

    /// Of the picture behind, the row and the column of a place of the output. One
    /// that has no pixels is asked too.
    #[inline(always)]
    fn row_of(&self, y: i32) -> usize {
        (y - self.b.at.1).clamp(0, (self.b.h as i32 - 1).max(0)) as usize * self.b.w
    }
    #[inline(always)]
    fn col_of(&self, x: i32) -> usize {
        (x - self.b.at.0).clamp(0, (self.b.w as i32 - 1).max(0)) as usize
    }

    /// Where the glass is flat: a copy.
    fn body(&self, x: i32, y: i32, out: &mut [u32]) {
        if let Some(v) = self.b.veil {
            return out.fill(ink_at(v, v.body));
        }
        let (row, from) = (self.row_of(y), x - self.b.at.0);
        if self.o.clear {
            return (x..).zip(out).for_each(|(x, px)| *px = self.through.px(self.b.clear[row + self.col_of(x)]));
        }
        if from >= 0 && from as usize + out.len() <= self.b.w {
            out.copy_from_slice(&self.b.deep[row + from as usize..][..out.len()]);
        } else {
            (x..).zip(out).for_each(|(x, px)| *px = self.b.deep[row + self.col_of(x)]);
        }
    }

    /// `out`, up to `N` pixels from `x` on, each as `pixel` says: all at once.
    fn lane(&self, near: &Shape, x: i32, y: i32, out: &mut [u32]) {
        #[cfg(target_arch = "x86_64")]
        {
            #[target_feature(enable = "avx2")]
            fn wide(ink: &Ink, near: &Shape, x: i32, y: i32, out: &mut [u32]) {
                ink.lane_with(near, x, y, out);
            }
            if std::is_x86_feature_detected!("avx2") {
                // SAFETY: it has it.
                return unsafe { wide(self, near, x, y, out) };
            }
        }
        self.lane_with(near, x, y, out);
    }

    #[inline(always)]
    fn lane_with(&self, near: &Shape, x: i32, y: i32, out: &mut [u32]) {
        let (xs, fy): (Lane, f32) = (std::array::from_fn(|i| (x + i as i32) as f32 + 0.5), y as f32 + 0.5);
        let Some((first, rest)) = near.slabs.split_first() else { return };
        let mut own = Fields::of(first, &xs, fy);
        for s in rest {
            own = own.joined(&Fields::of(s, &xs, fy), near.arc(s), !near.hills);
        }
        let mut shade = [1.0; N];
        let f = match &near.wall {
            Some(w) => {
                let wall = Fields::of_wall(w, &xs, fy, own.rim);
                if self.o.shaded {
                    for i in 0..N {
                        let v = (least(wall.d[i], w.past(xs[i], fy)) / near.joint.max(1.0)).clamp(0.0, 1.0);
                        shade[i] = v * (2.0 - v);
                    }
                }
                own.joined(&wall, near.joint, false)
            }
            None => own,
        };
        if self.b.veil.is_some() || self.b.sharp {
            // Nothing is bent in it.
            for (i, px) in out.iter_mut().enumerate().take(N) {
                *px = self.pixel(x + i as i32, y, Field { d: f.d[i], nx: f.nx[i], ny: f.ny[i], rim: f.rim[i] }, own.d[i], shade[i]);
            }
            return;
        }
        self.colors(x, y, &f, &own.d, &shade, out);
    }

    /// `pixel` of a lane, over a picture.
    #[inline(always)]
    fn colors(&self, x: i32, y: i32, f: &Fields, bare: &Lane, shade: &Lane, out: &mut [u32]) {
        let (b, o) = (self.b, self.o);
        let row = self.row_of(y);
        let own = if o.clear { &b.clear[..] } else { &b.deep[..] };
        let mut deep: [u32; N] = std::array::from_fn(|i| own[row + self.col_of(x + i as i32)]);
        if o.clear {
            deep = deep.map(|p| self.through.px(p));
        }
        let (mut cover, mut inside) = ([0.0f32; N], [0.0f32; N]);
        for i in 0..N {
            cover[i] = (0.5 - f.d[i]).clamp(0.0, 1.0);
            inside[i] = if f.d[i] < 0.0 { -f.d[i] } else { 0.0 };
        }
        let mut dark = [0u32; N];
        if cover.iter().any(|c| *c < 1.0) {
            let m = usize::from(b.light);
            let [ring, aside] = RING[m];
            for i in 0..N {
                let t = (bare[i] - (f.nx[i] * o.light.0 + f.ny[i] * o.light.1) * self.sigma * 0.5) / self.sigma;
                let near = (1.5 - f.d[i]).clamp(0.0, 1.0);
                let s = falloff(t) * SHADOW[m];
                let s = (s + near * (ring + aside * f.nx[i] * f.nx[i]) * (1.0 - s)) * o.shadow * shade[i];
                let a = (s * 255.0) as i32 as u32;
                let c = if b.light { 0x10 * a / 255 | (0x18 * a / 255) << 8 | (0x30 * a / 255) << 16 } else { 0 };
                dark[i] = if (cover[i] < 1.0) & (shade[i] > 0.0) { c | a << 24 } else { 0 };
            }
        }
        let mut body = deep;
        if (0..N).any(|i| cover[i] > 0.0 && inside[i] < least(o.rim, f.rim[i])) {
            self.rims(x, y, f, &inside, &deep, &mut body);
        }
        for (i, px) in out.iter_mut().enumerate().take(N) {
            let k = (cover[i] * 256.0) as i32 as u32;
            *px = match k {
                256 => body[i],
                _ if cover[i] <= 0.0 => dark[i],
                _ => over(dim(dark[i], 256 - k), dim(body[i], k)),
            };
        }
    }

    /// `rim` of a lane, where it is one.
    #[inline(always)]
    fn rims(&self, x: i32, y: i32, f: &Fields, inside: &Lane, deep: &[u32; N], out: &mut [u32; N]) {
        let (b, o, c) = (self.b, self.o, self.c);
        let (mut at, mut rim) = ([0usize; N], [0f32; N]);
        for i in 0..N {
            rim[i] = least(o.rim, f.rim[i]);
            let t = if inside[i] < rim[i] { inside[i] / rim[i] * 128.0 } else { 128.0 };
            at[i] = (t as i32 as usize).min(128);
        }
        let of = |table: &[f32; 129]| -> Lane { std::array::from_fn(|i| table[at[i]]) };
        let (bend, soft, mix) = (of(&c.bend), of(&c.soft), of(&c.mix));
        // Each color of the picture, between its pixels.
        let (px, py) = ((x - b.at.0) as f32, (y - b.at.1) as f32);
        let (wide, high) = (b.w as f32 - 1.0, b.h as f32 - 1.0);
        let mut bent = [[0f32; N]; 3];
        let mut own = *deep;
        // And the red and the blue where the green is.
        let mut there = [[0f32; N]; 3];
        for (c, side) in [(1, 0.0), (0, 1.0), (2, -1.0)] {
            let (mut u, mut v, mut ix, mut iy) = ([0f32; N], [0f32; N], [0i32; N], [0i32; N]);
            for i in 0..N {
                let k = bend[i] * rim[i] * o.reach * (1.0 + side * parts(f.ny[i]));
                let (x, y) = ((px + i as f32 - f.nx[i] * k).clamp(0.0, wide), (py - f.ny[i] * k).clamp(0.0, high));
                (ix[i], iy[i]) = (x as i32, y as i32);
                (u[i], v[i]) = (x - ix[i] as f32, y - iy[i] as f32);
            }
            let mut four = [[0u32; N]; 4];
            for i in 0..N {
                let (x, y) = (ix[i] as usize, iy[i] as usize);
                let (k, right, down) = (y * b.w + x, usize::from(x + 1 < b.w), if y + 1 < b.h { b.w } else { 0 });
                if c == 1 && !o.clear {
                    own[i] = b.deep[k];
                }
                for (to, k) in four.iter_mut().zip([k, k + right, k + down, k + right + down]) {
                    to[i] = b.clear[k];
                }
            }
            let seen = |c: usize| -> Lane {
                let mut out = [0f32; N];
                for i in 0..N {
                    let one = |v: u32| (v >> (8 * c) & 255) as i32 as f32;
                    let [p, q, r, s] = [one(four[0][i]), one(four[1][i]), one(four[2][i]), one(four[3][i])];
                    let (t, m) = (p + (q - p) * u[i], r + (s - r) * u[i]);
                    out[i] = t + (m - t) * v[i];
                }
                out
            };
            bent[c] = seen(c);
            if c == 1 {
                (there[0], there[2]) = (seen(0), seen(2));
            } else {
                for i in 0..N {
                    bent[c][i] = stray(there[c][i], bent[c][i], self.most);
                }
            }
        }
        // The light there (`lit`), and all of it together (`lay`).
        let (mut shine, mut gray, mut focus) = ([0f32; N], [0f32; N], [0f32; N]);
        for i in 0..N {
            shine[i] = self.shine(f.ny[i], inside[i], soft[i]);
            gray[i] = self.through.gray(0.2126 * bent[0][i] + 0.7152 * bent[1][i] + 0.0722 * bent[2][i]);
            focus[i] = self.focus(mix[i]);
        }
        let mut sum = [0xff00_0000u32; N];
        for (c, bent) in bent.iter().enumerate() {
            let same = [self.through.hue, self.through.add[c], self.to[c]];
            for i in 0..N {
                let own = (own[i] >> (8 * c) & 255) as i32 as f32;
                sum[i] |= byte(lay(same, own, bent[i], gray[i], focus[i], shine[i])) << (8 * c);
            }
        }
        for i in 0..N {
            if inside[i] < rim[i] {
                out[i] = sum[i];
            }
        }
    }
    /// How much of what is in focus is seen there.
    #[inline(always)]
    fn focus(&self, mix: f32) -> f32 {
        if self.o.clear { 1.0 } else { mix * self.clears }
    }
    /// How much light there is, so far into it.
    #[inline(always)]
    fn shine(&self, ny: f32, inside: f32, soft: f32) -> f32 {
        let [up, down, side] = HAIR[usize::from(self.b.light)];
        let line = self.o.line;
        let (near, next) = ((1.0 + 0.5 * line - inside).clamp(0.0, 1.0), (1.0 + 1.5 * line - inside).clamp(0.0, 1.0) * INNER);
        let hair = if near > next { near } else { next };
        let hair = hair * (side + ny * ny * (if ny > 0.0 { down } else { up } - side));
        let more = if self.o.glow > 1.0 { self.o.glow - 1.0 } else { 0.0 };
        let v = (hair * self.o.glow + soft * more * 0.42) * self.b.glow;
        if v < 1.0 { v } else { 1.0 }
    }

    /// How much of the shadow there is, by what it hangs from: what `lane` does of each.
    #[cfg(test)]
    fn shade(&self, shape: &Shape, x: f32, y: f32) -> f32 {
        match &shape.wall {
            Some(w) if self.o.shaded => {
                let v = (w.field(x, y).d.min(w.past(x, y)) / shape.joint.max(1.0)).clamp(0.0, 1.0);
                v * (2.0 - v)
            }
            _ => 1.0,
        }
    }

    /// Over the edge it hangs from. As far as the joint goes it is one body with
    /// what is there, whose rim is not there any more where the two meet.
    fn inside_the_wall(&self, near: &Shape, w: &Wall, x: i32, y: i32, deep: f32) -> u32 {
        let (fx, fy) = (x as f32 + 0.5, y as f32 + 0.5);
        let aside = near.slabs.iter().map(|s| if w.out.0 == 0.0 { (s.x0 - fx).max(fx - s.x1) } else { (s.y0 - fy).max(fy - s.y1) }).fold(f32::MAX, f32::min);
        let own = fx * w.out.0 + fy * w.out.1 - w.start * (w.out.0 + w.out.1);
        if aside >= near.joint || own < -1.0 {
            return 0;
        }
        // Back in what it came out of, that is as long as it: there are its round corners, and
        // the square ones of this one would be seen past them.
        if near.joint < FLUSH && near.slabs.iter().all(|s| s.field(fx, fy).d > 0.0) {
            return 0;
        }
        let (f, _) = near.field(fx, fy);
        let rim = least(self.o.rim, f.rim);
        if deep < -rim || f.d < -rim {
            let mut one = [0];
            self.body(x, y, &mut one);
            return one[0];
        }
        self.pixel(x, y, f, f.d, 0.0)
    }

    /// The box whose lower or upper edge runs straight from this tile on, and
    /// where it stops doing so.
    fn straight(&self, shape: &Shape, near: &[Slab], [tx, ty, x1, ye]: [i32; 4], reach: f32) -> Option<(Slab, i32)> {
        let [s] = near else { return None };
        let rim = least(self.o.rim, s.rim());
        let keep = s.r.max(rim) + 1.0;
        if (tx as f32) < s.x0 + keep || s.y1 - s.y0 < 2.0 * rim + 2.0 {
            return None;
        }
        let mut end = (s.x1 - keep).min(x1 as f32);
        for o in shape.slabs.iter().filter(|o| **o != *s) {
            let by = reach + TILE as f32;
            if o.y0 - by < ye as f32 && o.y1 + by > ty as f32 && o.x1 + by > tx as f32 {
                end = end.min(o.x0 - by);
            }
        }
        if let Some(w) = &shape.wall {
            // Of a side, it is where the row ends; of the top or below, it is
            // near the whole of it or not at all.
            if w.near([tx as f32, ty as f32, tx as f32 + 1.0, ye as f32]) < shape.joint {
                return None;
            }
            if w.out.0 < 0.0 {
                end = end.min(w.at[0].min(w.at[1]) - shape.joint - 1.0);
            }
        }
        let end = end as i32;
        (end >= tx + TILE).then_some((*s, end))
    }

    /// A row along that edge.
    fn row(&self, s: &Slab, x: i32, y: i32, out: &mut [u32]) {
        let (b, o) = (self.b, self.o);
        let (fy, mid) = (y as f32 + 0.5, (s.y0 + s.y1) * 0.5);
        let ny = 1f32.copysign(fy - mid);
        let rim = least(o.rim, s.rim());
        let f = Field { d: ((fy - mid).abs() - (s.y1 - mid) + s.r) - s.r, nx: 0.0, ny, rim };
        let inside = -f.d;
        if inside <= -0.5 || (b.veil.is_some() && inside >= 0.5) {
            // Only its shadow, or a veil: the same all along.
            return out.fill(self.pixel(x, y, f, f.d, 1.0));
        }
        // (With more contrast there is no rim.)
        if inside >= rim || b.sharp && inside >= 0.5 {
            return self.body(x, y, out);
        }
        let from = x - b.at.0;
        if inside < 0.5 || from < 0 || from as usize + out.len() > b.w {
            let one = [*s];
            let alone = Shape { slabs: &one, wall: None, joint: 0.0, hills: false };
            return (x..).step_by(N).zip(out.chunks_mut(N)).for_each(|(x, px)| self.lane(&alone, x, y, px));
        }
        let from = from as usize;
        let i = ((inside / rim * 128.0) as usize).min(128);
        let k = self.c.bend[i] * rim * o.reach;
        // Two rows of the picture for each color, and the body as it is where the green is.
        let place = |k: f32| ((y - b.at.1) as f32 - ny * k).clamp(0.0, b.h as f32 - 1.0);
        let at = |side: f32| {
            let v = place(k * (1.0 + side * parts(ny)));
            let iy = v as usize;
            (&b.clear[iy * b.w + from..][..out.len()], &b.clear[(iy + 1).min(b.h - 1) * b.w + from..][..out.len()], v.fract())
        };
        let rows = [at(1.0), at(0.0), at(-1.0)];
        let deep = if o.clear { rows[1].0 } else { &b.deep[place(k) as usize * b.w + from..][..out.len()] };
        let lit = Lit { through: self.through, to: self.to, focus: self.focus(self.c.mix[i]), shine: self.shine(ny, inside, self.c.soft[i]), most: self.most };
        along(out, deep, rows, lit);
    }

    /// The box whose left or right side is all there is in these rows.
    fn upright(&self, shape: &Shape, near: &[Slab], [tx, ty, xe, ye]: [i32; 4]) -> Option<Slab> {
        let [s] = near else { return None };
        let rim = least(self.o.rim, s.rim());
        let keep = s.r.max(rim) + 1.0;
        let wet = shape.wall.as_ref().is_some_and(|w| w.near([tx as f32, ty as f32, xe as f32, ye as f32]) < shape.joint);
        (!wet && ty as f32 > s.y0 + keep && (ye as f32) < s.y1 - keep && s.x1 - s.x0 > 2.0 * rim + 2.0).then_some(*s)
    }

    fn side(s: &Slab, x: i32) -> Field {
        let (fx, mid) = (x as f32 + 0.5, (s.x0 + s.x1) * 0.5);
        Field { d: ((fx - mid).abs() - (s.x1 - mid) + s.r) - s.r, nx: 1f32.copysign(fx - mid), ny: 0.0, rim: s.rim() }
    }

    /// The `n` columns of a side from `x` on; `y`: any row of it.
    fn side_of(&self, s: &Slab, x: i32, n: usize, y: i32) -> Side {
        let (b, o) = (self.b, self.o);
        let rim = least(o.rim, s.rim());
        let mut side = Side { of: *s, x, n, flat: [0; N], plain: false, deep: (N, 0), edge: (N, 0), own: [0; N], from: [0; N], at: [[0; N]; 3], next: [[0; N]; 3], part: [[0.0; N]; 3], mix: [0.0; N], shine: [0.0; N], rims: (N, 0) };
        let with = |(a, b): (usize, usize), i: usize| (a.min(i), b.max(i + 1));
        for i in 0..n {
            let x = x + i as i32;
            let f = Self::side(s, x);
            let inside = -f.d;
            side.own[i] = self.col_of(x) as u32;
            if inside <= -0.5 || (b.veil.is_some() && inside >= 0.5) {
                side.flat[i] = self.pixel(x, y, f, f.d, 1.0);
            } else if inside < 0.5 {
                side.edge = with(side.edge, i);
            } else if inside >= rim || b.sharp {
                side.deep = with(side.deep, i);
            } else {
                let j = ((inside / rim * 128.0) as usize).min(128);
                let k = self.c.bend[j] * rim * o.reach;
                let place = |k: f32| ((x - b.at.0) as f32 - f.nx * k).clamp(0.0, b.w as f32 - 1.0);
                side.from[i] = place(k) as u32;
                for (c, far) in [1.0, 0.0, -1.0].into_iter().enumerate() {
                    let v = place(k * (1.0 + far * parts(0.0)));
                    (side.at[c][i], side.next[c][i], side.part[c][i]) = (v as u32, (v as u32 + 1).min(b.w as u32 - 1), v.fract());
                }
                (side.mix[i], side.shine[i]) = (self.focus(self.c.mix[j]), self.shine(0.0, inside, self.c.soft[j]));
                side.rims = with(side.rims, i);
            }
        }
        side.plain = [side.deep, side.edge, side.rims].iter().all(|r| r.0 >= r.1);
        side
    }

    /// Those rows of it.
    fn across(&self, s: &Side, rows: std::ops::Range<i32>, out: &mut Canvas) {
        #[cfg(target_arch = "x86_64")]
        {
            #[target_feature(enable = "avx2")]
            fn wide(ink: &Ink, s: &Side, rows: std::ops::Range<i32>, out: &mut Canvas) {
                ink.across_with(s, rows, out);
            }
            if std::is_x86_feature_detected!("avx2") {
                // SAFETY: it has it.
                return unsafe { wide(self, s, rows, out) };
            }
        }
        self.across_with(s, rows, out);
    }
    #[inline(always)]
    fn across_with(&self, s: &Side, rows: std::ops::Range<i32>, out: &mut Canvas) {
        /// So many at once.
        const E: usize = 8;
        let b = self.b;
        let (first, last) = s.rims;
        for y in rows {
            let to = out.to(s.x, y);
            let px = &mut out.px[to..to + s.n];
            px.copy_from_slice(&s.flat[..s.n]);
            if s.plain {
                continue;
            }
            if b.veil.is_none() {
                let row = self.row_of(y);
                let clear = &b.clear[row..][..b.w];
                let own = if self.o.clear { clear } else { &b.deep[row..][..b.w] };
                let mut i = first;
                while i < last {
                    // Some past the last one are worked out too, and left.
                    let from = i.min(N - E);
                    let of = |l: &Lane| -> [f32; E] { std::array::from_fn(|k| l[from + k]) };
                    let deep: [u32; E] = std::array::from_fn(|k| own[s.from[from + k] as usize]);
                    let (mix, shine) = (of(&s.mix), of(&s.shine));
                    let mut bent = [[0f32; E]; 3];
                    // And the red and the blue where the green is.
                    let mut there = [[0f32; E]; 3];
                    for c in [1, 0, 2] {
                        let part = of(&s.part[c]);
                        let (p, q): ([u32; E], [u32; E]) = (std::array::from_fn(|k| clear[s.at[c][from + k] as usize]), std::array::from_fn(|k| clear[s.next[c][from + k] as usize]));
                        let seen = |c: usize| -> [f32; E] {
                            let mut out = [0f32; E];
                            for k in 0..E {
                                let one = |v: u32| (v >> (8 * c) & 255) as i32 as f32;
                                let (p, q) = (one(p[k]), one(q[k]));
                                out[k] = p + (q - p) * part[k];
                            }
                            out
                        };
                        bent[c] = seen(c);
                        if c == 1 {
                            (there[0], there[2]) = (seen(0), seen(2));
                        } else {
                            for k in 0..E {
                                bent[c][k] = stray(there[c][k], bent[c][k], self.most);
                            }
                        }
                    }
                    let mut sum = [0xff00_0000u32; E];
                    for c in 0..3 {
                        let same = [self.through.hue, self.through.add[c], self.to[c]];
                        for k in 0..E {
                            let own = (deep[k] >> (8 * c) & 255) as i32 as f32;
                            let gray = self.through.gray(0.2126 * bent[0][k] + 0.7152 * bent[1][k] + 0.0722 * bent[2][k]);
                            sum[k] |= byte(lay(same, own, bent[c][k], gray, mix[k], shine[k])) << (8 * c);
                        }
                    }
                    let end = last.min(from + E);
                    px[i..end].copy_from_slice(&sum[i - from..end - from]);
                    i = end;
                }
                // (After it: a narrow pane has both of its rims here, and this between them.)
                for i in s.deep.0..s.deep.1 {
                    px[i] = own[s.own[i] as usize];
                    if self.o.clear {
                        px[i] = self.through.px(px[i]);
                    }
                }
            }
            for i in s.edge.0..s.edge.1 {
                let x = s.x + i as i32;
                let f = Self::side(&s.of, x);
                px[i] = self.pixel(x, y, f, f.d, 1.0);
            }
        }
    }

    #[inline(always)]
    fn pixel(&self, x: i32, y: i32, f: Field, bare: f32, shade: f32) -> u32 {
        let o = self.o;
        let cover = (0.5 - f.d).clamp(0.0, 1.0);
        // Its shadow, a bit further from the light.
        let dark = if cover < 1.0 && shade > 0.0 {
            let m = usize::from(self.b.light);
            let t = (bare - (f.nx * o.light.0 + f.ny * o.light.1) * self.sigma * 0.5) / self.sigma;
            let near = (1.5 - f.d).clamp(0.0, 1.0);
            let s = falloff(t) * SHADOW[m];
            let s = (s + near * (RING[m][0] + RING[m][1] * f.nx * f.nx) * (1.0 - s)) * o.shadow * shade;
            let (a, c) = ((s * 255.0) as u32, if self.b.light { [0x10, 0x18, 0x30] } else { [0; 3] });
            c[0] * a / 255 | (c[1] * a / 255) << 8 | (c[2] * a / 255) << 16 | a << 24
        } else {
            0
        };
        if cover <= 0.0 {
            return dark;
        }
        let inside = (-f.d).max(0.0);
        let body = match self.b.veil {
            Some(v) => self.veiled(v, f, inside),
            None => {
                if inside >= least(o.rim, f.rim) || self.b.sharp {
                    let mut one = [0];
                    self.body(x, y, &mut one);
                    one[0]
                } else {
                    self.rim(x, y, f, inside)
                }
            }
        };
        if cover >= 1.0 { body } else { over(dim(dark, 256 - (cover * 256.0) as u32), dim(body, (cover * 256.0) as u32)) }
    }

    /// What is behind is the compositor's: less ink, and only light.
    fn veiled(&self, v: Veil, f: Field, inside: f32) -> u32 {
        let rim = least(self.o.rim, f.rim);
        if inside >= rim || self.b.sharp {
            return ink_at(v, v.body);
        }
        let i = ((inside / rim * 128.0) as usize).min(128);
        let base = ink_at(v, v.body + (v.rim - v.body) * self.c.mix[i]);
        let q = (self.shine(f.ny, inside, self.c.soft[i]).min(0.9) * 255.0) as u32;
        over(base, q * 0x0101_0101)
    }

    #[inline(always)]
    fn rim(&self, x: i32, y: i32, f: Field, inside: f32) -> u32 {
        let (b, o) = (self.b, self.o);
        let rim = least(o.rim, f.rim);
        let i = ((inside / rim * 128.0) as usize).min(128);
        let k = self.c.bend[i] * rim * o.reach;
        let (px, py) = ((x - b.at.0) as f32, (y - b.at.1) as f32);
        let place = |k: f32| ((px - f.nx * k).clamp(0.0, b.w as f32 - 1.0), (py - f.ny * k).clamp(0.0, b.h as f32 - 1.0));
        // One color of the picture, between its pixels.
        let at = |side: f32, s: u32| {
            let (x, y) = place(k * (1.0 + side * parts(f.ny)));
            let (ix, iy) = (x as usize, y as usize);
            let (u, v) = (x - ix as f32, y - iy as f32);
            let (i, right, down) = (iy * b.w + ix, usize::from(ix + 1 < b.w), if iy + 1 < b.h { b.w } else { 0 });
            let g = |k: usize| (b.clear[k] >> s & 255) as f32;
            let (a, c, d, e) = (g(i), g(i + right), g(i + down), g(i + right + down));
            let (t, m) = (a + (c - a) * u, d + (e - d) * u);
            t + (m - t) * v
        };
        let bent = [stray(at(0.0, 0), at(1.0, 0), self.most), at(0.0, 8), stray(at(0.0, 16), at(-1.0, 16), self.most)];
        let own = if o.clear {
            0
        } else {
            let (x, y) = place(k);
            b.deep[y as usize * b.w + x as usize]
        };
        let gray = self.through.gray(0.2126 * bent[0] + 0.7152 * bent[1] + 0.0722 * bent[2]);
        let (focus, shine) = (self.focus(self.c.mix[i]), self.shine(f.ny, inside, self.c.soft[i]));
        let one = |i: usize| byte(lay([self.through.hue, self.through.add[i], self.to[i]], (own >> (8 * i) & 255) as f32, bent[i], gray, focus, shine)) << (8 * i);
        one(0) | one(1) | one(2) | 0xff00_0000
    }
}

/// What is the same along an edge.
#[derive(Clone, Copy)]
struct Lit {
    through: Through,
    to: [f32; 3],
    focus: f32,
    shine: f32,
    most: f32,
}
/// A color of a pixel of the rim: what is in focus there, that the glass has done its own to
/// (`Through::of`), over the body, and the light.
#[inline(always)]
fn lay([hue, add, to]: [f32; 3], deep: f32, bent: f32, gray: f32, focus: f32, shine: f32) -> f32 {
    let v = bent * hue + gray + add;
    let v = if v > 0.0 { v } else { 0.0 };
    let v = least(v, 255.0);
    let c = deep + (v - deep) * focus;
    c + (to - c) * shine
}
/// (`f32::min` looks for what is not a number too, in each of them.)
#[inline(always)]
fn least(a: f32, b: f32) -> f32 {
    if a < b { a } else { b }
}
/// Of what is in 0.0..=255.0, whole.
#[inline(always)]
fn byte(v: f32) -> u32 {
    debug_assert!((0.0..=255.0).contains(&v));
    // SAFETY: `lay` gives nothing out of there: it mixes colors.
    unsafe { v.to_int_unchecked::<i32>() as u32 }
}

/// Two rows of a picture, and how much of the second one.
type Rows<'a> = (&'a [u32], &'a [u32], f32);
/// A row of a rim that runs along it: the same light, and three pairs of rows of
/// the picture.
#[inline(always)]
fn along_with(out: &mut [u32], deep: &[u32], [r, g, b]: [Rows; 3], lit: Lit) {
    let n = out.len();
    let (deep, r, g, b) = (&deep[..n], (&r.0[..n], &r.1[..n], r.2), (&g.0[..n], &g.1[..n], g.2), (&b.0[..n], &b.1[..n], b.2));
    let Lit { through, to, focus, shine, most } = lit;
    let same: [[f32; 3]; 3] = std::array::from_fn(|c| [through.hue, through.add[c], to[c]]);
    let bent = |(p, q, v): Rows, i: usize, s: u32| {
        let c = |p: u32| (p >> s & 255) as i32 as f32;
        let (a, z) = (c(p[i]), c(q[i]));
        a + (z - a) * v
    };
    for i in 0..n {
        let d = deep[i];
        let bent = [stray(bent(g, i, 0), bent(r, i, 0), most), bent(g, i, 8), stray(bent(g, i, 16), bent(b, i, 16), most)];
        let gray = through.gray(0.2126 * bent[0] + 0.7152 * bent[1] + 0.0722 * bent[2]);
        let one = |c: usize| byte(lay(same[c], (d >> (8 * c) & 255) as i32 as f32, bent[c], gray, focus, shine)) << (8 * c);
        out[i] = one(0) | one(1) | one(2) | 0xff00_0000;
    }
}
fn along(out: &mut [u32], deep: &[u32], rows: [Rows; 3], lit: Lit) {
    #[cfg(target_arch = "x86_64")]
    {
        /// Eight at a time.
        #[target_feature(enable = "avx2")]
        fn wide(out: &mut [u32], deep: &[u32], rows: [Rows; 3], lit: Lit) {
            along_with(out, deep, rows, lit);
        }
        if std::is_x86_feature_detected!("avx2") {
            // SAFETY: it has it.
            return unsafe { wide(out, deep, rows, lit) };
        }
    }
    along_with(out, deep, rows, lit);
}

// ------------------------------------------------------- what is cut into it

/// Something on the glass that is not another glass. Colors are straight, and
/// have an alpha (`[r, g, b, a]`).
#[derive(Clone, Copy, Debug)]
pub enum Cut {
    /// A card: a hollow, that the light catches on its far lip.
    Well([u8; 4]),
    /// The chosen one: the accent as a drop of colored gel.
    Gel([u8; 4]),
}

/// `s` cut into what is on `out`. `toward`: the light goes down (1) or up (-1).
pub fn cut(out: &mut Canvas, s: &Slab, what: Cut, light: bool, toward: f32) {
    let c = out.clip;
    let (x0, y0) = (((s.x0 - 1.0).floor() as i32).max(c[0]), ((s.y0 - 1.0).floor() as i32).max(c[1]));
    let (x1, y1) = (((s.x1 + 1.0).ceil() as i32).min(c[2]), ((s.y1 + 1.0).ceil() as i32).min(c[3]));
    let (rim, h) = (s.r.max(6.0) + 2.0, (s.y1 - s.y0).max(1.0));
    let flat = |[r, g, b, a]: [u8; 4], k: f32| {
        let q = |v: u8| ((f32::from(v) * k).min(255.0) * f32::from(a) / 255.0 + 0.5) as u32;
        q(r) | q(g) << 8 | q(b) << 16 | u32::from(a) << 24
    };
    // What a pixel has over it, by how far it is from the edge: the veil, a shade and a light.
    let laid = |f: &Field| {
        let cover = (0.5 - f.d).clamp(0.0, 1.0);
        if cover <= 0.0 {
            return None;
        }
        let k = (cover * 256.0) as u32;
        let inside = (-f.d).max(0.0);
        let lit = f.ny * toward;
        let line = (1.6 - inside).clamp(0.0, 1.0);
        let fade = (1.0 - inside / 7.0).max(0.0);
        let (white, black) = match what {
            Cut::Well(_) if light => (line * (0.22 + 0.68 * lit.max(0.0)), (0.09 * line + 0.07 * fade) * (0.35 - lit).max(0.0)),
            Cut::Well(_) => (line * (0.05 + 0.22 * lit.max(0.0)), 0.34 * fade * (-lit).max(0.0)),
            Cut::Gel(_) => (line * (0.18 + 0.42 * lit.max(0.0)) + 0.22 * fade * fade * lit.max(0.0), 0.0),
        };
        let part = |v: f32| (v > 0.0).then(|| (v * k as f32) as u32);
        Some((k, part(black), part(white)))
    };
    // One after the other, so that a row goes several pixels at a time.
    let lay = |row: &mut [u32], color: u32, (k, black, white): (u32, Option<u32>, Option<u32>)| {
        row.iter_mut().for_each(|p| *p = over_at(*p, color, k));
        if let Some(k) = black {
            row.iter_mut().for_each(|p| *p = over_at(*p, 0xff00_0000, k));
        }
        if let Some(k) = white {
            row.iter_mut().for_each(|p| *p = over_at(*p, 0xffff_ffff, k));
        }
    };
    for y in y0..y1 {
        let color = match what {
            Cut::Gel(c) => {
                // Lighter where the light leaves it.
                let t = ((y as f32 + 0.5 - s.y0) / h).clamp(0.0, 1.0);
                let k = if toward > 0.0 { t } else { 1.0 - t };
                flat(c, 0.90 + if light { 0.10 } else { 0.16 } * k * k)
            }
            Cut::Well(c) => flat(c, 1.0),
        };
        let far = (y as f32 + 0.5 - s.y0).min(s.y1 - y as f32 - 0.5) > rim;
        // Between its ends a row is the same veil. Near its upper or its lower edge, what is
        // past its corners is as far from it all along: worked out once.
        let ends = if far { 6.5 } else { rim + 1.0 };
        let (from, to) = (((s.x0 + ends).ceil() as i32).clamp(x0, x1.max(x0)), ((s.x1 - ends).floor() as i32).clamp(x0, x1.max(x0)));
        let whole = from < to;
        if whole {
            let row = out.to(from, y);
            let row = &mut out.px[row..row + (to - from) as usize];
            if !far {
                if let Some(l) = laid(&s.field((from + to) as f32 * 0.5, y as f32 + 0.5)) {
                    lay(row, color, l);
                }
            } else if color >> 24 == 255 {
                row.fill(color);
            } else {
                row.iter_mut().for_each(|p| *p = over(*p, color));
            }
        }
        for x in (x0..if whole { from } else { x1 }).chain(if whole { to..x1 } else { 0..0 }) {
            if let Some(l) = laid(&s.field(x as f32 + 0.5, y as f32 + 0.5)) {
                let i = out.to(x, y);
                lay(&mut out.px[i..=i], color, l);
            }
        }
    }
}

/// The lens that goes between the chosen ones of a strip, over what is already
/// drawn: it shows it bigger and bends it in its rim.
#[derive(Clone, Copy, Debug)]
pub struct Lens {
    pub at: Slab,
    /// The accent, and the ink that reads on it.
    pub gel: [u8; 3],
    pub on: [u8; 3],
    /// 1: at rest, all gel; 0: on its way, clear.
    pub still: f32,
    pub light: bool,
}

/// `lens` on `out`, whose pixels are what it is over. `scene` is a copy of them,
/// and `marks` only the glyphs of the strip (its alpha), which it draws in the
/// ink that reads on it: both are as big as `out`.
pub fn lens(out: &mut Canvas, scene: &[u32], marks: &[u32], l: &Lens) {
    let (s, clip, stride) = (&l.at, out.clip, out.stride);
    let h = out.px.len() / stride.max(1);
    let (bend, light) = (&curves().bend, l.light);
    let rim = ((s.y1 - s.y0) * 0.34).min(16.0);
    let (cx, cy) = ((s.x0 + s.x1) * 0.5, (s.y0 + s.y1) * 0.5);
    let zoom = 1.0 + 0.14 * (1.0 - l.still);
    let from = out.at;
    let take = |p: &[u32], x: f32, y: f32| -> [f32; 4] {
        let (x, y) = ((x - from.0 as f32 - 0.5).clamp(0.0, stride as f32 - 1.01), (y - from.1 as f32 - 0.5).clamp(0.0, h as f32 - 1.01));
        let (ix, iy) = (x as usize, y as usize);
        let (u, v) = (x - ix as f32, y - iy as f32);
        let g = |k: usize| p[k].to_le_bytes().map(f32::from);
        let i = iy * stride + ix;
        let (a, b, c, d) = (g(i), g(i + 1), g(i + stride), g(i + stride + 1));
        std::array::from_fn(|k| (a[k] + (b[k] - a[k]) * u) * (1.0 - v) + (c[k] + (d[k] - c[k]) * u) * v)
    };
    let around = |v: f32| v as i32;
    for y in (around(s.y0 - 10.0)).max(clip[1])..(around(s.y1 + 11.0)).min(clip[3]) {
        for x in (around(s.x0 - 10.0)).max(clip[0])..(around(s.x1 + 11.0)).min(clip[2]) {
            let (fx, fy) = (x as f32 + 0.5, y as f32 + 0.5);
            let f = s.field(fx, fy);
            let i = out.to(x, y);
            let px = &mut out.px[i];
            let cover = (0.5 - f.d).clamp(0.0, 1.0);
            if cover < 1.0 && l.still < 1.0 {
                // It is lifted while it goes.
                let sh = falloff((f.d - f.ny * 3.0) / 4.5) * 0.42 * (1.0 - l.still) * if light { 0.5 } else { 1.0 };
                *px = over(*px, ((sh * 255.0) as u32) << 24);
            }
            if cover <= 0.0 {
                continue;
            }
            let inside = (-f.d).max(0.0);
            let t = (inside / rim).min(1.0);
            let e = 1.0 - t;
            let k = bend[(t * 128.0) as usize] * rim * 1.5 * (1.0 - l.still);
            let (sx, sy) = (cx + (fx - cx) / zoom + f.nx * k, cy + (fy - cy) / zoom + f.ny * k);
            let under = take(scene, sx, sy);
            let mark = take(marks, sx, sy)[3] / 255.0;
            let g = 0.90 + if light { 0.10 } else { 0.16 } * ((fy - s.y0) / (s.y1 - s.y0)).clamp(0.0, 1.0).powi(2);
            let gel = l.gel.map(|v| (f32::from(v) * g).min(255.0));
            // On its way it keeps a tint, or it would be one more gray.
            let fill = 0.30 + 0.70 * l.still;
            let lum = |c: [f32; 3]| (0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2]) / 255.0;
            let toward = f.ny.max(0.0);
            let shine = (1.6 - inside).clamp(0.0, 1.0) * (0.25 + 0.5 * toward + 0.2 * (-f.ny).max(0.0)) + e.powi(4) * (0.10 + 0.30 * toward);
            let mut c: [f32; 3] = std::array::from_fn(|i| under[i] * 1.12 + (gel[i] - under[i] * 1.12) * fill);
            let ink = if lum(c) > 0.36 { l.on.map(f32::from) } else { [250.0; 3] };
            c = std::array::from_fn(|i| {
                let v = c[i] + (ink[i] - c[i]) * mark;
                v + (255.0 - v) * shine.min(1.0)
            });
            let q = |v: f32| (v + 0.5).clamp(0.0, 255.0) as u32;
            *px = lerp_px(*px, q(c[0]) | q(c[1]) << 8 | q(c[2]) << 16 | 0xff00_0000, (cover * 256.0) as u32);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::behind::Recipe;
    use super::*;

    /// Sixteen at once they are what each is by itself.
    #[test]
    fn a_lane_is_its_pixels() {
        const W: usize = 400;
        const H: usize = 300;
        let px: Vec<u32> = (0..W * H).map(|i| ((i as u32).wrapping_mul(2_654_435_761) >> 9 & 0x3f3f3f) + ((i % W) as u32 / 2 | ((i / W) as u32 / 2) << 8) | 0xff00_0000).collect();
        let slabs = [Slab::new(40.3, -200.0, 180.0, 350.5, 24.0), Slab::new(200.7, 20.0, 120.0, 90.0, 18.0)];
        let wall = Wall { out: (0.0, 1.0), at: [32.0, 36.0], mid: 150.0, start: 32.0 };
        for light in [false, true] {
            let b = Behind::of(&px, (W, H), (0, 0), 1.25, &Recipe { light, ..Recipe::default() }, None);
            for (slabs, wall, shaded) in [(&slabs[..1], None, false), (&slabs[..], None, false), (&slabs[..], Some(wall), true)] {
                let shape = Shape { slabs, wall, joint: 20.0, hills: false };
                let o = Optics { glow: 1.6, shaded, tone: shaded.then_some([250.0, 60.0, 40.0]), ..Optics::of(16.0, 1.25, (0.0, 1.0)) };
                let ink = Ink::new(&b, &o);
                let mut row = [0u32; N];
                for y in 0..H as i32 {
                    for x in (0..W as i32).step_by(N) {
                        ink.lane(&shape, x, y, &mut row);
                        for (x, px) in (x..).zip(&row) {
                            let (fx, fy) = (x as f32 + 0.5, y as f32 + 0.5);
                            let (f, bare) = shape.field(fx, fy);
                            let one = ink.pixel(x, y, f, bare, ink.shade(&shape, fx, fy));
                            assert_eq!(*px, one, "{x} {y}, light {light}, {f:?}");
                        }
                    }
                }
            }
        }
    }
}
