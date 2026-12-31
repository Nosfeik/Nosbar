//! One-piece panels: the notch (concave corners against the edge it hangs
//! from) and the popups. Drawn from their distance field straight into the pixels, so the
//! outline can sit at any fraction of a pixel and a frame of its animation
//! only touches the bands that changed.

use super::element::{Color, Key, Made, Radius, Shadow, Style};
use super::glass::{self, Behind};
use super::layout::RectF;
use super::transition::Side;

/// Marks the element a window hangs its motion from (`Element::shape`).
/// Where the engine composes the window itself (GNOME) that element's box is
/// drawn apart: it grows out of `home`, follows every change of size and goes
/// back. Everywhere else it is painted like any other box.
#[derive(Clone, Debug)]
pub struct Shape {
    /// What it comes out of, on the screen.
    pub home: Home,
    /// The side of the screen it comes from (not the bottom): its content
    /// keeps to that edge of the box and slides in from there.
    pub from: Side,
    /// Another value: another page, its content fades through. The same one:
    /// only the box changes size.
    pub page: Key,
    /// The element that stays put from page to page (a rail of tabs): at the
    /// left of a panel from the top, at the top of one from a side.
    pub still: Option<Key>,
    /// The element at `home`, of another window on the same output: it may
    /// change size while the panel goes back to it.
    pub lands: Option<Key>,
    /// Its size already glides in the tree (`ui::tween`): the box goes with it
    /// frame by frame, with no movement of its own.
    pub glides: bool,
    /// It hangs from the bar, which is black as far as it goes along it: on its
    /// way it never goes past that.
    pub on_bar: bool,
    /// How far below the edge of the screen its sides start (the left one and
    /// the right one of a panel from the top): where the bar is black up to it,
    /// it hangs from the bar there.
    pub shelf: [f32; 2],
    /// Its tooltips go beside it: what comes next to a control is another.
    pub tips: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Home {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub radius: f32,
    /// An identical box shows underneath (the closed notch): the panel starts
    /// on it, opaque, and what it says fades. Otherwise the panel fades in.
    pub merges: bool,
}

/// A box in physical pixels. With a `joint` it hangs from `edge`: only the
/// corners away from it are round, and concave ones of that radius widen it
/// there. What it hangs from is the edge of the screen or the bar, and of the
/// bar it covers one row: no seam shows between the two.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct Outline {
    pub x0: f32,
    pub y0: f32,
    pub x1: f32,
    pub y1: f32,
    pub r: f32,
    pub joint: f32,
    pub edge: Side,
    /// How deep the edge is at each side (`Shape::shelf`): what is over it is
    /// all fill.
    pub shelf: [f32; 2],
}

impl Outline {
    pub fn of(r: RectF, radius: f32, joint: f32, edge: Side) -> Self {
        let most = (r.w.min(r.h) / 2.0).max(0.0);
        let deep = if sideways(edge) { r.w } else { r.h };
        // One without room is a line, never inside out.
        Self { x0: r.x, y0: r.y, x1: r.right().max(r.x), y1: r.bottom().max(r.y), r: radius.clamp(0.0, most), joint: joint.min(deep.max(0.0)), edge, shelf: [0.0; 2] }
    }

    /// The box of a style: it hangs from the side whose corners are square.
    pub fn styled(r: RectF, radius: Radius, joint: f32, hug: Option<Side>) -> Self {
        let edge = match radius {
            Radius { tl, tr, .. } if tl == 0.0 && tr == 0.0 => Side::Top,
            Radius { tl, bl, .. } if tl == 0.0 && bl == 0.0 => Side::Left,
            Radius { tr, br, .. } if tr == 0.0 && br == 0.0 => Side::Right,
            Radius { bl, br, .. } if bl == 0.0 && br == 0.0 => Side::Bottom,
            _ => Side::Top,
        };
        let mut o = Self::of(r, radius.most(), joint, edge);
        // That end is out of sight, however far its shadow reaches.
        match hug.filter(|h| sideways(*h) != sideways(edge)) {
            Some(Side::Left) => o.x0 -= HUG,
            Some(Side::Right) => o.x1 += HUG,
            Some(Side::Top) => o.y0 -= HUG,
            Some(Side::Bottom) => o.y1 += HUG,
            None => {}
        }
        o
    }

    pub fn moved(self, (dx, dy): (f32, f32)) -> Self {
        Self { x0: self.x0 + dx, y0: self.y0 + dy, x1: self.x1 + dx, y1: self.y1 + dy, ..self }
    }

    /// That much further at both sides along its edge, and at its free end.
    pub fn past(self, (sides, end): (f32, f32)) -> Self {
        let Self { x0, y0, x1, y1, .. } = self;
        match self.edge {
            Side::Top => Self { x0: x0 - sides, x1: x1 + sides, y1: y1 + end, ..self },
            Side::Bottom => Self { x0: x0 - sides, x1: x1 + sides, y0: y0 - end, ..self },
            Side::Left => Self { y0: y0 - sides, y1: y1 + sides, x1: x1 + end, ..self },
            Side::Right => Self { y0: y0 - sides, y1: y1 + sides, x0: x0 - end, ..self },
        }
    }

    pub fn array(self) -> [f32; 8] {
        [self.x0, self.y0, self.x1, self.y1, self.r, self.joint, self.shelf[0], self.shelf[1]]
    }

    /// The other way round, with a radius that fits whatever size it has.
    pub fn from_array([x0, y0, x1, y1, r, joint, a, b]: [f32; 8], edge: Side) -> Self {
        let (x1, y1) = (x1.max(x0), y1.max(y0));
        let (long, deep) = if sideways(edge) { (y1 - y0, x1 - x0) } else { (x1 - x0, y1 - y0) };
        let most = (long / 2.0).min(if joint > 0.0 { deep } else { deep / 2.0 });
        Self { x0, y0, x1, y1, r: r.clamp(0.0, most), joint: joint.clamp(0.0, deep), edge, shelf: [a, b].map(|v| v.clamp(0.0, deep)) }
    }

    /// The same box seen with the side `to` of the screen on top.
    fn turned(self, to: Side) -> Self {
        let Self { x0, y0, x1, y1, .. } = self;
        match to {
            Side::Left => Self { x0: y0, y0: x0, x1: y1, y1: x1, edge: Side::Top, ..self },
            Side::Right => Self { x0: y0, y0: -x1, x1: y1, y1: -x0, edge: Side::Top, ..self },
            Side::Bottom => Self { y0: -y1, y1: -y0, edge: Side::Top, ..self },
            Side::Top => self,
        }
    }

    fn grown(self, d: f32) -> RectF {
        let x = self.x0 - self.joint - d;
        let y = self.y0 - if self.joint > 0.0 { d.min(OVER) } else { d };
        RectF::new(x, y, self.x1 + self.joint + d - x, self.y1 + d - y)
    }

    /// What of it matters to what it hangs from: where its sides are, to half a
    /// pixel, and not how far it goes once its lip is far from there. Until then it is that
    /// far: longer, the arcs beside it would hang in the air as two thorns.
    pub(super) fn as_a_mate(self) -> Self {
        let half = |v: f32| (v * 2.0).round() / 2.0;
        const DEEP: f32 = 400.0;
        const NEAR: f32 = 64.0;
        let o = Self { shelf: [0.0; 2], r: self.r.round(), ..self };
        let deep = |v: f32| if v < NEAR { half(v) } else { DEEP };
        match self.edge {
            Side::Top => Self { x0: half(o.x0), x1: half(o.x1), y1: o.y0 + deep(o.y1 - o.y0), ..o },
            Side::Bottom => Self { x0: half(o.x0), x1: half(o.x1), y0: o.y1 - deep(o.y1 - o.y0), ..o },
            Side::Left => Self { y0: half(o.y0), y1: half(o.y1), x1: o.x0 + deep(o.x1 - o.x0), ..o },
            Side::Right => Self { y0: half(o.y0), y1: half(o.y1), x0: o.x1 - deep(o.x1 - o.x0), ..o },
        }
    }
    /// It and `d` around it.
    pub(super) fn around(&self, d: f32) -> RectF {
        self.to_the_edge(RectF::new(self.x0 - d, self.y0 - d, self.x1 - self.x0 + 2.0 * d, self.y1 - self.y0 + 2.0 * d))
    }
    /// That, and all there is of what it hangs from: of glass, it goes on in it (`glass::slab`).
    fn to_the_edge(&self, r: RectF) -> RectF {
        const BAR: f32 = 512.0;
        match self.edge {
            _ if self.joint <= 0.0 => r,
            Side::Top => RectF::new(r.x, r.y - BAR, r.w, r.h + BAR),
            Side::Left => RectF::new(r.x - BAR, r.y, r.w + BAR, r.h),
            Side::Bottom => RectF::new(r.x, r.y, r.w, r.h + BAR),
            Side::Right => RectF::new(r.x, r.y, r.w + BAR, r.h),
        }
    }
    /// Where each of its sides went to be the ones of `to`, and `d` around: in
    /// between what it hangs from is as it was.
    pub(super) fn ends_from(&self, to: &Self, d: f32) -> Vec<RectF> {
        let (a, b) = (self, to);
        let lips = |o: &Self| if sideways(o.edge) { (o.x0, o.x1) } else { (o.y0, o.y1) };
        if a.edge != b.edge || (a.joint, a.r) != (b.joint, b.r) || lips(a) != lips(b) {
            return vec![a.around(d), b.around(d)];
        }
        let between = |x: [f32; 2], y: [f32; 2]| {
            let (x0, y0) = (x[0].min(x[1]) - d, y[0].min(y[1]) - d);
            RectF::new(x0, y0, x[0].max(x[1]) + d - x0, y[0].max(y[1]) + d - y0)
        };
        let (y, x) = ([a.y0.min(b.y0), a.y1.max(b.y1)], [a.x0.min(b.x0), a.x1.max(b.x1)]);
        let sides = if sideways(a.edge) { [between(x, [a.y0, b.y0]), between(x, [a.y1, b.y1])] } else { [between([a.x0, b.x0], y), between([a.x1, b.x1], y)] };
        sides.map(|r| self.to_the_edge(r)).into()
    }

    /// Both hang from an edge, and it is not the same one.
    pub(super) fn hangs_apart(&self, other: &Outline) -> bool {
        let at = |o: &Outline| match o.edge {
            Side::Top => o.y0,
            Side::Bottom => o.y1,
            Side::Left => o.x0,
            Side::Right => o.x1,
        };
        self.joint > 0.0 && other.joint > 0.0 && (self.edge != other.edge || (at(self) - at(other)).abs() > 0.5)
    }

    /// Where its edge is on that half.
    fn hangs_at(&self, left: bool) -> f32 {
        self.y0 + self.shelf[usize::from(!left)]
    }

    /// How the signed distance to the outline (negative inside) runs along
    /// the row at `y` of that half. The top edge of a hanging box does not
    /// count: it is the edge of the screen, or the bar.
    fn row(&self, y: f32, left: bool) -> Row {
        let mid = (self.y1 - self.y0) / 2.0;
        let (from, deep) = (self.hangs_at(left), (self.y1 - self.hangs_at(left)).max(0.0));
        let v = (y - from).max(0.0);
        let joint = self.joint.min(deep);
        if v < joint {
            Row::Joint { j: joint, v }
        } else if self.joint > 0.0 {
            let r = self.r.min(deep);
            Row::Side { qy: y - self.y1 + r, r }
        } else {
            Row::Side { qy: (y - self.y0 - mid).abs() - mid + self.r, r: self.r }
        }
    }
}

#[derive(Clone, Copy)]
enum Row {
    Joint { j: f32, v: f32 },
    Side { qy: f32, r: f32 },
}

impl Row {
    /// Distances of points `ax` outside the nearer side. Branchless on
    /// purpose: it is most of the work of a frame.
    fn distances(self, ax: &[f32], out: &mut [f32]) {
        match self {
            Row::Joint { j, v } => {
                let (over, under) = ((j - v) * (j - v), v * v);
                for (o, &ax) in out.iter_mut().zip(ax) {
                    let m = j - ax;
                    let (hollow, tip) = (j - (m * m + over).sqrt(), (m * m + under).sqrt());
                    *o = if m > 0.0 { hollow } else { tip };
                }
            }
            Row::Side { qy, r } if qy > 0.0 => {
                for (o, &ax) in out.iter_mut().zip(ax) {
                    let qx = (ax + r).max(0.0);
                    *o = (qx * qx + qy * qy).sqrt() - r;
                }
            }
            Row::Side { qy, r } => {
                for (o, &ax) in out.iter_mut().zip(ax) {
                    *o = (ax + r).max(qy) - r;
                }
            }
        }
    }
}

/// How far past the screen a box around its corner goes (`Style::hug`).
pub const HUG: f32 = 512.0;
/// What a hanging box covers of what it hangs from.
const OVER: f32 = 1.0;

pub(crate) fn sideways(edge: Side) -> bool {
    matches!(edge, Side::Left | Side::Right)
}

/// Colors and weights of a panel, physical.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Look {
    pub fill: Color,
    pub border: (f32, Color),
    /// A line around it, outside (a shadow without blur).
    pub ring: (f32, Color),
    pub shadow: Option<Shadow>,
    /// How wide its rim is when it is of glass (`ui::glass`); 0.0: it is ink.
    /// Of the rest a pane only has its fill, for when nothing is known of what
    /// is behind it: then it is painted as if it were ink.
    pub rim: f32,
}

impl Look {
    /// The box part of a style. None: it draws no box.
    pub fn of(s: &Style) -> Option<Self> {
        let fill = s.background?;
        // On the side it hangs from there is none, whichever that is.
        let sides = s.borders();
        let border = (sides.top.max(sides.right).max(sides.bottom).max(sides.left), s.border_color.unwrap_or(fill));
        let outer = |blurred: bool| s.shadows.iter().copied().find(|s| !s.inset && s.color.a > 0 && (s.blur > 0.0) == blurred);
        let ring = outer(false).map_or((0.0, fill), |s| (s.spread, s.color));
        Some(Self { fill, border, ring, shadow: outer(true), rim: if s.made == Made::Glass { s.rim } else { 0.0 } })
    }

    /// Pixels past the outline that the shadow reaches.
    pub fn reach(&self) -> f32 {
        self.shadow.map_or(1.0, |s| (s.blur * REACH / 2.0 + s.spread.max(0.0) + s.y.abs().max(s.x.abs()) + 1.0).ceil()).max(self.ring.0 + 1.0)
    }

    /// For RGBA pixels instead of BGRA.
    pub fn swapped(mut self) -> Self {
        let swap = |c: Color| Color { r: c.b, b: c.r, ..c };
        self.fill = swap(self.fill);
        self.border.1 = swap(self.border.1);
        self.ring.1 = swap(self.ring.1);
        self.shadow = self.shadow.map(|s| Shadow { color: swap(s.color), ..s });
        self
    }
}

/// A panel at one moment.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Drawn {
    pub outline: Outline,
    pub look: Look,
    /// Strength of the shadow, 0..=1.
    pub lift: f32,
    /// Of the whole panel.
    pub alpha: f32,
    /// The part over the box underneath, and how much it covers it.
    pub hole: Option<(Outline, f32)>,
    /// `Shape::on_bar`: the bar has a shadow of its own there.
    pub on_bar: bool,
    /// Of a pane of glass.
    pub through: Through,
}

/// What a pane of glass shows, and how thick it is while it moves.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Through {
    /// The picture (`Behind::id`); 0: none, it is ink.
    pub behind: u64,
    /// The one it comes from, and how much of the new one there is, 0..=1.
    pub was: Option<(u64, f32)>,
    /// A drop is thicker than a pane: 1 as it comes out, 0 at rest.
    pub swell: f32,
    /// The light in its rim over the one it has at rest.
    pub glow: f32,
    /// Its color, if it is not the one of the room.
    pub tone: Option<Color>,
}
impl Through {
    pub fn lit(glow: Option<super::element::Glow>) -> Self {
        glow.map_or(Self::default(), |g| Self { glow: g.more, tone: g.color, ..Self::default() })
    }
}

/// What there is to paint a pane with.
#[derive(Clone, Copy, Default)]
pub struct Under<'a> {
    pub now: Option<&'a Behind>,
    /// `Through::was`; its picture, if it had any.
    pub was: Option<&'a Behind>,
    /// Where (0, 0) of the outline is on the output.
    pub at: (i32, i32),
    pub scale: f32,
    /// The other panes of its window: they are one body where they touch.
    pub mates: &'a [Outline],
    /// The order of the bytes that go out: RGBA, or BGRA.
    pub rgba: bool,
}

/// Half-open pixel rectangle.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Px {
    pub x0: i32,
    pub y0: i32,
    pub x1: i32,
    pub y1: i32,
}

impl Px {
    pub fn is_empty(&self) -> bool {
        self.x1 <= self.x0 || self.y1 <= self.y0
    }
    pub fn and(&self, o: &Px) -> Px {
        Px { x0: self.x0.max(o.x0), y0: self.y0.max(o.y0), x1: self.x1.min(o.x1), y1: self.y1.min(o.y1) }
    }
    pub fn or(&self, o: &Px) -> Px {
        Px { x0: self.x0.min(o.x0), y0: self.y0.min(o.y0), x1: self.x1.max(o.x1), y1: self.y1.max(o.y1) }
    }
    /// As `Outline::turned`, and back.
    fn turned(self, to: Side) -> Px {
        let Px { x0, y0, x1, y1 } = self;
        match to {
            Side::Left => Px { x0: y0, y0: x0, x1: y1, y1: x1 },
            Side::Right => Px { x0: y0, y0: -x1, x1: y1, y1: -x0 },
            Side::Bottom => Px { x0, y0: -y1, x1, y1: -y0 },
            Side::Top => self,
        }
    }
    fn back(self, from: Side) -> Px {
        let Px { x0, y0, x1, y1 } = self;
        match from {
            Side::Left => Px { x0: y0, y0: x0, x1: y1, y1: x1 },
            Side::Right => Px { x0: -y1, y0: x0, x1: -y0, y1: x1 },
            Side::Bottom => Px { x0, y0: -y1, x1, y1: -y0 },
            Side::Top => self,
        }
    }
    fn around(r: RectF) -> Px {
        Px { x0: r.x.floor() as i32, y0: r.y.floor() as i32, x1: r.right().ceil() as i32, y1: r.bottom().ceil() as i32 }
    }
}

/// Strength of a shadow by the distance to its edge, in deviations: a quintic
/// that follows the Gaussian's within 2%.
fn falloff(t: f32) -> f32 {
    let x = (0.5 - t / REACH / 2.0).clamp(0.0, 1.0);
    x * x * x * (x * (x * 6.0 - 15.0) + 10.0)
}
/// Where it ends, in deviations.
const REACH: f32 = 2.4;

struct Ink {
    fill: [f32; 4],
    border: [f32; 4],
    bw: f32,
    ring: ([f32; 4], f32),
    shadow: [f32; 4],
    dx: f32,
    dy: f32,
    spread: f32,
    /// Deviations per pixel.
    per: f32,
}

/// Premultiplied, 0..=255, in the byte order of the color given.
fn premul(c: Color, k: f32) -> [f32; 4] {
    let a = c.a as f32 / 255.0 * k;
    [c.b as f32 * a, c.g as f32 * a, c.r as f32 * a, 255.0 * a]
}

fn pack(c: [f32; 4]) -> u32 {
    u32::from_le_bytes(c.map(|v| (v + 0.5) as u8))
}

impl Drawn {
    /// The edge of the screen that what is in it hangs from. All of the below
    /// is written for the top one: the others are drawn turned.
    fn edge(&self) -> Side {
        let hangs = |o: &Outline| (o.joint > 0.0).then_some(o.edge);
        hangs(&self.outline).or_else(|| hangs(&self.hole.as_ref()?.0)).unwrap_or(Side::Top)
    }

    fn turned(&self, to: Side) -> Drawn {
        let turn = |s: Shadow| match to {
            Side::Left => Shadow { x: s.y, y: s.x, ..s },
            Side::Right => Shadow { x: s.y, y: -s.x, ..s },
            Side::Bottom => Shadow { y: -s.y, ..s },
            Side::Top => s,
        };
        Drawn {
            outline: self.outline.turned(to),
            hole: self.hole.map(|(o, cover)| (o.turned(to), cover)),
            look: Look { shadow: self.look.shadow.map(turn), ..self.look },
            ..*self
        }
    }

    /// Everything it may paint.
    pub fn bounds(&self) -> Px {
        let edge = self.edge();
        if self.look.rim > 0.0 {
            // Its own shadow, or the one it would have as ink.
            let (_, spread) = glass::shadow_of(self.rim());
            return Px::around(self.outline.turned(edge).grown(spread.max(self.look.reach()) + 1.0)).back(edge);
        }
        Px::around(self.outline.turned(edge).grown(self.look.reach())).back(edge)
    }

    /// The rim of a pane as wide as it is now.
    fn rim(&self) -> f32 {
        self.look.rim * (1.0 + 0.55 * self.through.swell)
    }

    /// Where every pixel is plain fill, or a copy of what is behind.
    fn core(&self) -> Px {
        let o = &self.outline;
        let inset = self.look.border.0.max(self.rim()).max(0.0) + 1.0;
        Px {
            x0: (o.x0 + inset).ceil() as i32,
            x1: (o.x1 - inset).floor() as i32,
            y0: if o.joint > 0.0 { o.y0.floor() as i32 } else { (o.y0 + o.r.max(inset)).ceil() as i32 },
            y1: (o.y1 - o.r.max(inset)).floor() as i32,
        }
    }

    /// What changes from `self` to `new`: everything but the part that is
    /// plain fill in both.
    pub fn dirty(&self, new: &Drawn) -> Vec<Px> {
        if self == new {
            return Vec::new();
        }
        let all = self.bounds().or(&new.bounds());
        let edge = self.edge();
        if edge != new.edge() {
            return vec![all];
        }
        if edge != Side::Top {
            return self.turned(edge).dirty(&new.turned(edge)).into_iter().map(|r| r.back(edge)).collect();
        }
        let (was, is) = (self.through, new.through);
        if self.look != new.look || self.alpha != new.alpha || self.on_bar != new.on_bar || (was.behind, was.was) != (is.behind, is.was) {
            return vec![all];
        }
        let (a, b) = (&self.outline, &new.outline);
        let along = |o: &Outline| Outline { x0: 0.0, x1: 0.0, ..*o };
        if a.joint > 0.0 && along(a) == along(b) && self.lift == new.lift && self.hole == new.hole && was == is {
            // It only got longer or shorter: past its corners all is as it was
            // (`rows`).
            let end = a.r.max(self.look.border.0).max(self.rim()) + 1.0 + self.look.shadow.map_or(0.0, |s| s.x.abs());
            let (left, right) = ((a.x0.max(b.x0) + end).ceil() as i32, (a.x1.min(b.x1) - end).floor() as i32);
            if left < right {
                let ends = [(a.x0 != b.x0, Px { x1: left, ..all }), (a.x1 != b.x1, Px { x0: right, ..all })];
                return ends.into_iter().filter(|(moved, _)| *moved).map(|(_, r)| r).collect();
            }
        }
        let core = self.core().and(&new.core());
        if core.is_empty() {
            return vec![all];
        }
        let mut out = vec![
            Px { y1: core.y0, ..all },
            Px { x1: core.x0, y0: core.y0, y1: core.y1, ..all },
            Px { x0: core.x1, y0: core.y0, y1: core.y1, ..all },
            Px { y0: core.y1, ..all },
        ];
        if self.hole != new.hole {
            // What of them is not in the others: no pixel is in two of these.
            let holes = self.hole.iter().chain(&new.hole).map(|(o, _)| Px::around(o.grown(0.0)).and(&core)).filter(|r| !r.is_empty());
            out.extend(holes.reduce(|a, b| a.or(&b)));
        }
        out.retain(|r| !r.is_empty());
        out
    }

    fn ink(&self) -> Ink {
        let line = self.look.border.0;
        let shadow = self.look.shadow.filter(|_| self.lift > 0.0);
        let sigma = shadow.map_or(1.0, |s| (s.blur / 2.0).max(0.25));
        Ink {
            fill: premul(self.look.fill, self.alpha),
            border: premul(self.look.border.1, self.alpha),
            // What comes out of an edge gets its line as it does, and leaves it on
            // its way back: it is never a line on its own.
            bw: line * if self.outline.joint > 0.0 { self.lift } else { 1.0 },
            ring: (premul(self.look.ring.1, self.alpha), self.look.ring.0),
            shadow: shadow.map_or([0.0; 4], |s| premul(s.color, self.alpha * self.lift)),
            dx: shadow.map_or(0.0, |s| s.x),
            dy: shadow.map_or(0.0, |s| s.y),
            spread: shadow.map_or(0.0, |s| s.spread),
            per: 1.0 / sigma,
        }
    }

    /// The pixels of row `y` from `x`, all on the same half of the box.
    fn zone(&self, ink: &Ink, y: f32, x: i32, left: bool, out: &mut [u32]) {
        const N: usize = 64;
        let (o, fill) = (&self.outline, pack(ink.fill));
        if o.joint > 0.0 && y < o.hangs_at(left) {
            // Of what it hangs from: the fill as far as its joint goes, and no
            // shadow falls there.
            let joint = o.joint.min((o.y1 - o.hangs_at(left)).max(0.0));
            for (x, out) in (x..).map(|x| x as f32 + 0.5).zip(out) {
                let ax = if left { o.x0 - x } else { x - o.x1 };
                *out = if y >= o.y0 - OVER && ax < joint { fill } else { 0 };
            }
            return;
        }
        let (own, under) = (o.row(y, left), o.row(y - ink.dy, left));
        // Along the curve the line gets thinner until the bar, where there is
        // none; and next to the bar there is the shadow of the bar already.
        let near = match own {
            Row::Joint { j, v } => (v / j) * (2.0 - v / j),
            Row::Side { .. } => 1.0,
        };
        let shade = if self.on_bar && (o.shelf == [0.0; 2] || o.shelf[usize::from(!left)] > 0.0) { near } else { 1.0 };
        let line = (ink.bw * near, ink.ring.1 * shade);
        let (mut ax, mut d, mut s) = ([0.0f32; N], [0.0f32; N], [0.0f32; N]);
        for (k, out) in out.chunks_mut(N).enumerate() {
            let n = out.len();
            let first = (x + (k * N) as i32) as f32 + 0.5;
            for (i, ax) in ax.iter_mut().enumerate() {
                let x = first + i as f32;
                *ax = if left { o.x0 - x } else { x - o.x1 };
            }
            own.distances(&ax[..n], &mut d);
            if ink.shadow[3] > 0.0 {
                if ink.dx != 0.0 {
                    let dx = if left { ink.dx } else { -ink.dx };
                    ax.iter_mut().for_each(|ax| *ax += dx);
                }
                under.distances(&ax[..n], &mut s);
                for s in &mut s[..n] {
                    *s = falloff((*s - ink.spread) * ink.per) * shade;
                }
            }
            for ((out, &d), &s) in out.iter_mut().zip(&d).zip(&s) {
                *out = if d <= -0.5 - line.0 { fill } else { ink.edge(d, s, line) };
            }
        }
    }

    /// Paint the panel over the whole of `clip`: `put(y, x0, pixels)` gets
    /// each row (premultiplied, the byte order of the look's colors, B first),
    /// clear where there is nothing.
    pub fn paint(&self, clip: Px, mut put: impl FnMut(i32, i32, &[u32])) {
        if clip.is_empty() {
            return;
        }
        self.rows(clip, &mut put);
    }

    /// `paint` over what there is `on` that place: glass, if it is made of it.
    pub fn paint_over(&self, clip: Px, on: &Under, mut put: impl FnMut(i32, i32, &[u32])) {
        let t = &self.through;
        if clip.is_empty() || self.look.rim <= 0.0 || (on.now.is_none() && on.was.is_none()) {
            return self.paint(clip, put);
        }
        let clip = self.own(clip, on.mates);
        if clip.is_empty() {
            return;
        }
        let place = |o: &Outline| o.moved((on.at.0 as f32, on.at.1 as f32));
        let mates: Vec<Outline> = on.mates.iter().map(place).collect();
        let pane = glass::Pane::of(&place(&self.outline), self.rim(), self.look.rim, on.scale, &mates).lit(self.lift, 1.0 + t.glow, self.on_bar).toned(t.tone);
        let w = (clip.x1 - clip.x0) as usize;
        // As many rows as what is behind is looked at together.
        let mut now = vec![0u32; w * glass::BAND as usize];
        let mut was = if t.was.is_some() { now.clone() } else { Vec::new() };
        let band = |b: Option<&Behind>, part: Px, px: &mut [u32]| match b {
            Some(b) => {
                let (dx, dy) = on.at;
                pane.paint(b, &mut glass::Canvas { px, stride: w, at: (part.x0 + dx, part.y0 + dy), clip: [part.x0 + dx, part.y0 + dy, part.x1 + dx, part.y1 + dy] });
                if !on.rgba {
                    px.iter_mut().for_each(|p| *p = glass::swapped(*p));
                }
                if self.alpha < 1.0 {
                    let k = (self.alpha.max(0.0) * 256.0) as u32;
                    px.iter_mut().for_each(|p| *p = glass::dim(*p, k));
                }
            }
            None => self.solid().rows(part, &mut |y, x, row| px[(y - part.y0) as usize * w + (x - part.x0) as usize..][..row.len()].copy_from_slice(row)),
        };
        let mut y = clip.y0;
        while y < clip.y1 {
            let next = ((y + on.at.1).div_euclid(glass::BAND) + 1) * glass::BAND - on.at.1;
            let part = Px { y0: y, y1: next.min(clip.y1), ..clip };
            let n = (part.y1 - part.y0) as usize * w;
            band(on.now, part, &mut now[..n]);
            if let Some((_, k)) = t.was {
                band(on.was, part, &mut was[..n]);
                let k = (k.clamp(0.0, 1.0) * 256.0) as u32;
                now[..n].iter_mut().zip(&was).for_each(|(p, w)| *p = glass::lerp_px(*w, *p, k));
            }
            for (y, row) in (part.y0..).zip(now[..n].chunks_exact_mut(w)) {
                if let Some((h, cover)) = self.hole.filter(|h| h.1 < 1.0) {
                    // Its joints are over the same picture: no need to look for them.
                    let (hole, fy) = (glass::slab(&h), y as f32 + 0.5);
                    if fy > hole.y0 && fy < hole.y1 {
                        let within = |x: f32| (x as i32 - clip.x0).clamp(0, w as i32) as usize;
                        for x in within(hole.x0.floor())..within(hole.x1.ceil()) {
                            let d = hole.field((clip.x0 + x as i32) as f32 + 0.5, fy).d;
                            let k = 1.0 - (-0.5 - d).clamp(0.0, 1.0) * (1.0 - cover);
                            row[x] = glass::dim(row[x], (k * 256.0) as u32);
                        }
                    }
                }
                put(y, clip.x0, row);
            }
            y = part.y1;
        }
    }

    /// The part of `clip` that is this pane's to paint of the body it is one with:
    /// as far as half the way to the ones beside it. What is past that has been
    /// painted, with what is on it, or is going to be.
    fn own(&self, clip: Px, mates: &[Outline]) -> Px {
        let o = &self.outline;
        let aside = sideways(o.edge);
        let ends = |o: &Outline| if aside { (o.y0, o.y1) } else { (o.x0, o.x1) };
        // What hangs from this one starts somewhere else, and is over it.
        let root = |o: &Outline| match o.edge {
            Side::Top => o.y0,
            Side::Bottom => o.y1,
            Side::Left => o.x0,
            Side::Right => o.x1,
        };
        let (a, b) = ends(o);
        let beside = || mates.iter().filter(|m| m.edge == o.edge && m.joint > 0.0 && o.joint > 0.0 && (root(m) - root(o)).abs() < 0.5).map(ends);
        let from = beside().filter(|m| m.1 <= a).map(|m| ((m.1 + a) * 0.5).round() as i32).max().unwrap_or(i32::MIN);
        let to = beside().filter(|m| m.0 >= b).map(|m| ((m.0 + b) * 0.5).round() as i32).min().unwrap_or(i32::MAX);
        if aside { Px { y0: clip.y0.max(from), y1: clip.y1.min(to), ..clip } } else { Px { x0: clip.x0.max(from), x1: clip.x1.min(to), ..clip } }
    }

    /// The same as ink.
    fn solid(&self) -> Drawn {
        Drawn { look: Look { rim: 0.0, ..self.look }, through: Through::default(), hole: None, ..*self }
    }

    fn rows(&self, clip: Px, put: &mut dyn FnMut(i32, i32, &[u32])) {
        let edge = self.edge();
        if edge == Side::Bottom {
            // The same rows, from the last one.
            return self.turned(edge).rows(clip.turned(edge), &mut |v, x, row| put(-v - 1, x, row));
        }
        if edge != Side::Top {
            // Its rows are columns here.
            let (w, mut out) = ((clip.x1 - clip.x0) as usize, vec![0u32; ((clip.x1 - clip.x0) * (clip.y1 - clip.y0)) as usize]);
            self.turned(edge).rows(clip.turned(edge), &mut |v, _, row| {
                let x = if edge == Side::Left { v } else { -v - 1 };
                for (px, &c) in out[(x - clip.x0) as usize..].iter_mut().step_by(w).zip(row) {
                    *px = c;
                }
            });
            for (y, row) in (clip.y0..).zip(out.chunks_exact(w)) {
                put(y, clip.x0, row);
            }
            return;
        }
        let ink = self.ink();
        let o = &self.outline;
        let top = if o.joint > 0.0 { o.joint } else { o.r };
        // Rows between the corners are all the same one.
        let straight = ((o.y0 + o.shelf[0].max(o.shelf[1]) + top + ink.dy.max(0.0)).ceil() as i32, (o.y1 - o.r.max(ink.bw + 1.0) + ink.dy.min(0.0)).floor() as i32);
        // Between these the color only depends on the row.
        let half = ((o.x0 + o.x1) / 2.0).round() as i32;
        let edge = o.r.max(ink.bw) + 1.0 + ink.dx.abs();
        let bounds = self.bounds();
        let within = |x: i32| (x.clamp(clip.x0, clip.x1) - clip.x0) as usize;
        let [a, b, c, d] = [
            within(bounds.x0),
            within(((o.x0 + edge).ceil() as i32).min(half)),
            within(((o.x1 - edge).floor() as i32).max(half)),
            within(bounds.x1),
        ];
        let mut row = vec![0u32; (clip.x1 - clip.x0) as usize];
        let mut holed = Vec::new();
        let (mut kept, mut clear) = (false, true);
        for y in clip.y0..clip.y1 {
            let same = y >= straight.0 && y < straight.1;
            if y < bounds.y0 || y >= bounds.y1 {
                if !clear {
                    row.fill(0);
                }
                (kept, clear) = (false, true);
            } else if !(same && kept) {
                let cy = y as f32 + 0.5;
                self.zone(&ink, cy, clip.x0 + a as i32, true, &mut row[a..b]);
                if b < c {
                    let mut mid = [0];
                    self.zone(&ink, cy, half - 1, true, &mut mid);
                    row[b..c].fill(mid[0]);
                }
                self.zone(&ink, cy, clip.x0 + c as i32, false, &mut row[c..d]);
                (kept, clear) = (same, false);
            }
            match self.hole.filter(|(_, cover)| *cover < 1.0) {
                Some((h, cover)) if (y as f32) < h.y1 && (y + 1) as f32 > h.y0 => {
                    holed.clone_from(&row);
                    punch(&h, cover, y, clip.x0, &mut holed);
                    put(y, clip.x0, &holed);
                }
                _ => put(y, clip.x0, &row),
            }
        }
    }
}

impl Ink {
    /// A pixel at distance `d` of the outline, with the shadow as strong as
    /// `s` there, a line `bw` wide in it and another `ring` wide around it.
    fn edge(&self, d: f32, s: f32, (bw, ring): (f32, f32)) -> u32 {
        // Past the outline: only the shadow, if it gets there.
        if d >= 0.5 + ring.max(0.0) {
            return pack(self.shadow.map(|v| v * s));
        }
        let cover = (0.5 - d).clamp(0.0, 1.0);
        // 1 = inside the border.
        let inner = if bw > 0.0 { (0.5 - d - bw).clamp(0.0, 1.0) } else { 1.0 };
        let ring = if ring > 0.0 { (0.5 - d + ring).clamp(0.0, 1.0) * (1.0 - cover) } else { 0.0 };
        let (f, b) = (cover * inner, cover * (1.0 - inner));
        let mut out: [f32; 4] = std::array::from_fn(|i| self.fill[i] * f + self.border[i] * b + self.ring.0[i] * ring);
        let left = s * (1.0 - out[3] / 255.0);
        for (o, s) in out.iter_mut().zip(&self.shadow) {
            *o += s * left;
        }
        pack(out)
    }
}

/// Let the box underneath show through its own outline (a pixel inside).
fn punch(h: &Outline, cover: f32, y: i32, x0: i32, row: &mut [u32]) {
    const N: usize = 64;
    let r = h.grown(0.0);
    let within = |x: f32| (x as i32 - x0).clamp(0, row.len() as i32) as usize;
    let (from, to) = (within(r.x.floor()), within(r.right().ceil()));
    // The middle is all the same.
    let a = within((h.x0 + h.r + 2.0).ceil()).clamp(from, to);
    let b = within((h.x1 - h.r - 2.0).floor()).clamp(a, to);
    let along = [true, false].map(|left| h.row(y as f32 + 0.5, left));
    let dim = |px: u32, d: f32| {
        let k = 1.0 - (-0.5 - d).clamp(0.0, 1.0) * (1.0 - cover);
        u32::from_le_bytes(px.to_le_bytes().map(|v| (v as f32 * k + 0.5) as u8))
    };
    let (mut ax, mut d) = ([0.0f32; N], [0.0f32; N]);
    let mut distances = |at: usize, n: usize, left: bool| {
        for (i, ax) in ax[..n].iter_mut().enumerate() {
            let x = (x0 + (at + i) as i32) as f32 + 0.5;
            *ax = (h.x0 - x).max(x - h.x1);
        }
        along[usize::from(!left)].distances(&ax[..n], &mut d);
        d
    };
    if a < b {
        let (d, was) = (distances(a, 1, true)[0], row[a]);
        if row[a..b].iter().fold(0, |odd, px| odd | (px ^ was)) == 0 {
            row[a..b].fill(dim(was, d));
        } else {
            row[a..b].iter_mut().for_each(|px| *px = dim(*px, d));
        }
    }
    for (from, to, left) in [(from, a, true), (b, to, false)] {
        for (k, part) in row[from..to].chunks_mut(N).enumerate() {
            let d = distances(from + k * N, part.len(), left);
            for (px, &d) in part.iter_mut().zip(&d).filter(|(_, d)| **d < -0.5) {
                *px = dim(*px, d);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::element::Edges;
    use super::*;

    const LOOK: Look = Look {
        fill: Color { r: 255, g: 255, b: 255, a: 255 },
        border: (0.0, Color { r: 0, g: 0, b: 0, a: 255 }),
        ring: (0.0, Color { r: 0, g: 0, b: 0, a: 255 }),
        shadow: Some(Shadow { x: 0.0, y: 2.0, blur: 12.0, spread: 0.0, color: Color { r: 0, g: 0, b: 0, a: 80 }, inset: false }),
        rim: 0.0,
    };

    fn notch(x0: f32, x1: f32, y1: f32) -> Drawn {
        Drawn {
            outline: Outline { x0, y0: 0.0, x1, y1, r: 28.0, joint: 16.0, edge: Side::Top, shelf: [0.0; 2] },
            look: LOOK,
            lift: 1.0,
            alpha: 1.0,
            hole: None,
            on_bar: false,
            through: Through::default(),
        }
    }

    /// A menu that is gone at once (less motion) leaves nothing on the bar over it.
    #[test]
    fn what_hung_goes_with_all_of_the_bar_over_it() {
        for edge in [Side::Top, Side::Bottom, Side::Left, Side::Right] {
            let o = Outline { x0: 300.0, y0: 300.0, x1: 500.0, y1: 700.0, r: 20.0, joint: 20.0, edge, shelf: [0.0; 2] };
            let to = Outline { x0: 340.0, y0: 340.0, x1: 460.0, y1: 660.0, ..o };
            let over = match edge {
                Side::Top => (o.x0, 1.0),
                Side::Bottom => (o.x0, 999.0),
                Side::Left => (1.0, o.y0),
                Side::Right => (999.0, o.y0),
            };
            assert!(o.around(10.0).contains(over.0, over.1), "{edge:?}");
            assert!(o.ends_from(&to, 10.0).iter().any(|r| r.contains(over.0, over.1)), "{edge:?}");
            assert!(!Outline { joint: 0.0, ..o }.around(10.0).contains(over.0, over.1), "{edge:?}: on its own");
        }
    }

    #[test]
    fn joints_are_never_taller_than_the_box() {
        let joint = |h| Outline::of(RectF::new(0.0, 0.0, 300.0, h), 20.0, 16.0, Side::Top).joint;
        assert_eq!([joint(40.0), joint(6.0), joint(0.0)], [16.0, 6.0, 0.0]);
        let joint = |w| Outline::of(RectF::new(0.0, 0.0, w, 300.0), 20.0, 16.0, Side::Right).joint;
        assert_eq!([joint(40.0), joint(6.0), joint(0.0)], [16.0, 6.0, 0.0]);
    }

    #[test]
    fn a_box_without_room_is_a_line_and_can_be_a_hole() {
        let home = Outline::of(RectF::new(212.0, 0.0, -24.0, 70.0), 35.0, 26.0, Side::Top);
        assert_eq!([home.x0, home.x1, home.r], [212.0, 212.0, 0.0]);
        let open = notch(100.0, 300.0, 100.0);
        let p = picture(&Drawn { hole: Some((home, 0.0)), ..open }, 400, 120);
        assert!(alpha(&p, 400, 150, 80) == 255 && alpha(&p, 400, 212, 80) == 255);
    }

    fn picture(d: &Drawn, w: i32, h: i32) -> Vec<u32> {
        let mut out = vec![0; (w * h) as usize];
        draw(d, Px { x0: 0, y0: 0, x1: w, y1: h }, w, &mut out);
        out
    }

    fn draw(d: &Drawn, clip: Px, w: i32, out: &mut [u32]) {
        d.paint(clip, |y, x, row| out[(y * w + x) as usize..][..row.len()].copy_from_slice(row));
    }

    fn alpha(p: &[u32], w: i32, x: i32, y: i32) -> u8 {
        (p[(y * w + x) as usize] >> 24) as u8
    }

    #[test]
    fn repainting_only_what_changed_gives_the_whole_picture() {
        let (w, h) = (400, 260);
        for (a, b) in [
            (notch(150.0, 250.0, 50.0), notch(143.37, 256.63, 61.9)),
            (notch(60.0, 340.0, 200.0), notch(71.5, 328.5, 150.25)),
            (notch(60.0, 340.0, 200.0), Drawn { lift: 0.4, ..notch(60.0, 340.0, 200.0) }),
            (
                Drawn { hole: Some((notch(150.0, 250.0, 50.0).outline, 0.2)), ..notch(100.0, 300.0, 120.0) },
                Drawn { hole: Some((notch(150.0, 250.0, 50.0).outline, 0.7)), ..notch(90.0, 310.0, 130.0) },
            ),
        ] {
            let mut p = picture(&a, w, h);
            for r in a.dirty(&b) {
                draw(&b, r.and(&Px { x0: 0, y0: 0, x1: w, y1: h }), w, &mut p);
            }
            assert!(p == picture(&b, w, h), "{a:?} -> {b:?}");
        }
    }

    /// What only gets longer is painted again at the end that moved: the black
    /// of the bar goes along it in each frame, with the icons over it.
    #[test]
    fn a_box_that_gets_longer_changes_at_its_end() {
        let (a, b) = (notch(100.0, 900.0, 44.0), notch(100.0, 930.5, 44.0));
        let ends = a.dirty(&b);
        assert!(matches!(ends[..], [r] if r.x0 > 860 && r.x1 < 970), "{ends:?}");
        for (a, b) in [(a, b), (b, a), (a, notch(60.0, 700.25, 44.0)), (a, notch(100.0, 140.0, 44.0))] {
            let mut p = picture(&a, 1000, 80);
            for r in a.dirty(&b) {
                draw(&b, r.and(&Px { x0: 0, y0: 0, x1: 1000, y1: 80 }), 1000, &mut p);
            }
            assert!(p == picture(&b, 1000, 80), "{a:?} -> {b:?}");
        }
    }

    #[test]
    fn a_frame_of_a_big_panel_touches_little() {
        let (a, b) = (notch(100.0, 1225.0, 500.0), notch(97.0, 1228.0, 506.0));
        let area: i32 = a.dirty(&b).iter().map(|r| (r.x1 - r.x0) * (r.y1 - r.y0)).sum();
        assert!(area < 1131 * 506 / 4, "{area}");
    }

    #[test]
    fn the_joints_are_concave_and_nothing_splits_them_from_the_body() {
        let d = Drawn { lift: 0.0, ..notch(100.0, 300.0, 100.0) };
        let p = picture(&d, 400, 120);
        let a = |x, y| alpha(&p, 400, x, y);
        // Solid right at the seam, all along it.
        for y in 0..60 {
            assert_eq!(a(100, y), 255);
        }
        assert!(a(99, 1) == 255 && a(99, 15) < 40, "{} {}", a(99, 1), a(99, 15));
        assert!(a(86, 0) > 0 && a(86, 4) == 0);
        assert_eq!(a(83, 0), 0);
        // And round below.
        assert_eq!((a(100, 99), a(200, 99), a(200, 100)), (0, 255, 0));
    }

    #[test]
    fn edges_take_fractions_of_a_pixel() {
        let d = Drawn { lift: 0.0, ..notch(100.25, 300.0, 100.5) };
        let p = picture(&d, 400, 120);
        assert_eq!(alpha(&p, 400, 100, 50), 191);
        assert_eq!(alpha(&p, 400, 200, 100), 128);
    }

    #[test]
    fn the_shadow_follows_the_outline() {
        let p = picture(&notch(100.0, 300.0, 100.0), 400, 140);
        let a = |x, y| alpha(&p, 400, x, y);
        assert!(a(200, 101) > a(200, 106) && a(200, 106) > a(200, 116));
        assert!(a(98, 60) > 20 && a(80, 60) < 3);
        // In the hollow of the joint too.
        assert!(a(97, 14) > 20);
    }

    #[test]
    fn what_is_underneath_shows_through_the_hole() {
        let home = Outline { x0: 150.0, y0: 0.0, x1: 250.0, y1: 40.0, r: 20.0, joint: 16.0, edge: Side::Top, shelf: [0.0; 2] };
        let d = Drawn { hole: Some((home, 0.0)), ..notch(100.0, 300.0, 100.0) };
        let p = picture(&d, 400, 140);
        assert_eq!(alpha(&p, 400, 200, 20), 0);
        // Closed at its edge, so it never shows as a line.
        assert_eq!(alpha(&p, 400, 200, 40), 255);
        assert_eq!(alpha(&p, 400, 149, 20), 255);
    }

    #[test]
    fn a_radius_fits_any_size() {
        let o = Outline::from_array([0.0, 0.0, 40.0, 10.0, 28.0, 16.0, 0.0, 0.0], Side::Top);
        assert_eq!((o.r, o.joint), (10.0, 10.0));
        let o = Outline::from_array([0.0, 0.0, 10.0, 40.0, 28.0, 16.0, 0.0, 0.0], Side::Right);
        assert_eq!((o.r, o.joint), (10.0, 10.0));
        assert_eq!(Outline::from_array([0.0, 0.0, -5.0, 10.0, 28.0, 0.0, 0.0, 0.0], Side::Top).x1, 0.0);
    }

    #[test]
    fn a_style_hangs_from_its_square_corners() {
        let of = |tl, tr, br, bl| {
            let o = Outline::styled(RectF::new(0.0, 0.0, 80.0, 300.0), Radius { tl, tr, br, bl }, 16.0, None);
            (o.edge, o.r, o.joint)
        };
        assert_eq!(of(0.0, 0.0, 28.0, 28.0), (Side::Top, 28.0, 16.0));
        assert_eq!(of(0.0, 28.0, 28.0, 0.0), (Side::Left, 28.0, 16.0));
        assert_eq!(of(28.0, 0.0, 0.0, 28.0), (Side::Right, 28.0, 16.0));
    }

    /// Around a corner the box goes on past the screen on that side alone,
    /// and a side it already hangs from changes nothing.
    #[test]
    fn a_box_around_a_corner_ends_out_of_sight() {
        let r = RectF::new(0.0, 0.0, 200.0, 44.0);
        let top = Radius { tl: 0.0, tr: 0.0, br: 22.0, bl: 22.0 };
        let of = |hug| Outline::styled(r, top, 16.0, hug).array();
        let plain = of(None);
        let by = |x0: f32, x1: f32| [plain[0] + x0, plain[1], plain[2] + x1, plain[3], plain[4], plain[5], 0.0, 0.0];
        assert_eq!(of(Some(Side::Left)), by(-HUG, 0.0));
        assert_eq!(of(Some(Side::Right)), by(0.0, HUG));
        assert_eq!(of(Some(Side::Top)), plain);
        let left = Radius { tl: 0.0, tr: 22.0, br: 22.0, bl: 0.0 };
        let r = RectF::new(0.0, 0.0, 44.0, 200.0);
        let o = Outline::styled(r, left, 16.0, Some(Side::Bottom));
        assert_eq!((o.edge, o.y0, o.y1, o.x0, o.x1), (Side::Left, 0.0, 200.0 + HUG, 0.0, 44.0));
        assert_eq!(Outline::styled(r, left, 16.0, Some(Side::Left)), Outline::styled(r, left, 16.0, None));
        // The pixel at the corner of the screen is the box's, and so is the
        // one right under where its joint would have been.
        let look = Look { fill: Color { r: 1, g: 2, b: 3, a: 255 }, border: (0.0, Color::default()), ring: (0.0, Color::default()), shadow: None, rim: 0.0 };
        let drawn = Drawn { outline: Outline::styled(RectF::new(0.0, 0.0, 200.0, 44.0), top, 16.0, Some(Side::Left)), look, lift: 1.0, alpha: 1.0, hole: None, on_bar: false, through: Through::default() };
        let mut rows = Vec::new();
        drawn.paint(Px { x0: 0, y0: 0, x1: 240, y1: 44 }, |y, x, row| rows.push((y, x, row.to_vec())));
        let at = |x: usize, y: i32| rows.iter().find(|(ry, ..)| *ry == y).map(|(_, x0, row)| row[x - *x0 as usize].to_le_bytes()[3]).unwrap_or(0);
        assert_eq!([at(0, 0), at(0, 43), at(100, 20)], [255, 255, 255]);
        // Its other end is the notch's: the hollow of the joint, the round corner.
        assert_eq!([at(201, 0), at(215, 14), at(199, 43), at(230, 30)], [255, 0, 0, 0]);
    }

    /// The same panel from `edge` of a `w`x`h` screen: what `notch` is from
    /// the top one, along `at` and `deep`.
    fn aside(edge: Side, w: f32, at: (f32, f32), deep: f32) -> Drawn {
        let (x0, x1) = if edge == Side::Left { (0.0, deep) } else { (w - deep, w) };
        Drawn { outline: Outline { x0, y0: at.0, x1, y1: at.1, r: 28.0, joint: 16.0, edge, shelf: [0.0; 2] }, ..notch(0.0, 0.0, 0.0) }
    }

    #[test]
    fn from_a_side_it_is_the_same_shape_turned() {
        let still = Look { shadow: LOOK.shadow.map(|s| Shadow { y: 0.0, ..s }), ..LOOK };
        let top = picture(&Drawn { look: still, ..notch(100.25, 300.0, 100.5) }, 400, 140);
        for edge in [Side::Left, Side::Right] {
            let side = picture(&Drawn { look: still, ..aside(edge, 140.0, (100.25, 300.0), 100.5) }, 140, 400);
            for y in 0..140 {
                for x in 0..400 {
                    let deep = if edge == Side::Left { y } else { 139 - y };
                    assert_eq!(top[(y * 400 + x) as usize], side[(x * 140 + deep) as usize], "{edge:?} {x} {y}");
                }
            }
        }
    }

    /// The line of a box is on its free sides, whichever it hangs from.
    #[test]
    fn a_box_has_its_line_out_of_any_edge() {
        for edge in [Side::Top, Side::Bottom, Side::Left, Side::Right] {
            let of = |side| if side == edge { 0.0 } else { 2.0 };
            let sides = Edges { top: of(Side::Top), right: of(Side::Right), bottom: of(Side::Bottom), left: of(Side::Left) };
            let s = Style { background: Some(Color::hex(0)), border_sides: Some(sides), border_color: Some(Color::hex(0xffffff)), ..Style::new() };
            assert_eq!(Look::of(&s).unwrap().border, (2.0, Color::hex(0xffffff)), "{edge:?}");
        }
    }

    #[test]
    fn from_the_bottom_it_is_the_same_shape_upside_down() {
        let still = Look { shadow: LOOK.shadow.map(|s| Shadow { y: 0.0, ..s }), ..LOOK };
        let hung = |edge, (y0, y1), look| Drawn { look, outline: Outline { x0: 100.25, y0, x1: 300.0, y1, r: 28.0, joint: 16.0, edge, shelf: [0.0; 2] }, ..notch(0.0, 0.0, 0.0) };
        let top = picture(&hung(Side::Top, (0.0, 100.5), still), 400, 140);
        let low = picture(&hung(Side::Bottom, (39.5, 140.0), still), 400, 140);
        for y in 0..140 {
            assert_eq!(top[y * 400..][..400], low[(139 - y) * 400..][..400], "{y}");
        }
        // And its shadow still falls down: less of it over the box.
        let d = hung(Side::Bottom, (39.5, 140.0), LOOK);
        assert!(alpha(&picture(&d, 400, 140), 400, 200, 34) < alpha(&low, 400, 200, 34));
        // What changed is enough to repaint, wherever it is.
        let e = hung(Side::Bottom, (60.0, 160.0), LOOK);
        let mut now = picture(&d, 400, 140);
        for r in d.dirty(&e) {
            let r = r.and(&Px { x0: 0, y0: 0, x1: 400, y1: 140 });
            e.paint(r, |y, x, row| now[(y * 400 + x) as usize..][..row.len()].copy_from_slice(row));
        }
        assert_eq!(now, picture(&e, 400, 140));
        assert_eq!(Outline::styled(RectF::new(0.0, 0.0, 9.0, 9.0), Radius { tl: 4.0, tr: 4.0, br: 0.0, bl: 0.0 }, 2.0, None).edge, Side::Bottom);
    }

    #[test]
    fn from_a_side_its_shadow_still_falls_down() {
        for edge in [Side::Left, Side::Right] {
            let p = picture(&aside(edge, 140.0, (100.0, 300.0), 100.0), 140, 400);
            let a = |y| alpha(&p, 140, 70, y);
            assert!(a(304) > a(95) && a(95) > 0, "{edge:?} {} {}", a(304), a(95));
            // Every column between the corners is the same one.
            let x = if edge == Side::Left { 50 } else { 90 };
            assert_eq!(alpha(&p, 140, x, 200), 255);
        }
    }

    #[test]
    fn repainting_what_changed_from_a_side_gives_the_whole_picture() {
        let (w, h) = (260, 400);
        let home = Outline { x0: 44.0, y0: 150.0, x1: 60.0, y1: 250.0, r: 8.0, joint: 16.0, edge: Side::Left, shelf: [0.0; 2] };
        let lined = Look { border: (3.0, Color { r: 90, g: 90, b: 90, a: 255 }), ..LOOK };
        let loose = |y1| Drawn {
            outline: Outline { x0: 44.0, y0: 60.0, x1: 200.0, y1, r: 28.0, joint: 0.0, edge: Side::Left, shelf: [0.0; 2] },
            hole: Some((home, 0.0)),
            ..notch(0.0, 0.0, 0.0)
        };
        let on_bar = |y1, lift| Drawn { outline: Outline { joint: 16.0, ..loose(y1).outline }, look: lined, lift, hole: None, ..loose(y1) };
        for (a, b) in [
            (aside(Side::Right, 260.0, (150.0, 250.0), 50.0), aside(Side::Right, 260.0, (143.37, 256.63), 61.9)),
            (aside(Side::Left, 260.0, (60.0, 340.0), 200.0), aside(Side::Left, 260.0, (71.5, 328.5), 150.25)),
            (aside(Side::Right, 260.0, (150.0, 250.0), 0.0), aside(Side::Right, 260.0, (143.37, 256.63), 61.9)),
            (loose(300.0), loose(340.5)),
            (loose(300.0), Drawn { hole: None, ..loose(300.0) }),
            (on_bar(300.0, 1.0), on_bar(340.5, 1.0)),
            (on_bar(300.0, 0.3), on_bar(300.0, 0.6)),
            (Drawn { on_bar: true, ..on_bar(300.0, 1.0) }, Drawn { on_bar: true, ..on_bar(340.5, 1.0) }),
            (on_bar(180.0, 1.0), on_bar(110.25, 1.0)),
        ] {
            let mut p = picture(&a, w, h);
            for r in a.dirty(&b) {
                draw(&b, r.and(&Px { x0: 0, y0: 0, x1: w, y1: h }), w, &mut p);
            }
            assert!(p == picture(&b, w, h), "{a:?} -> {b:?}");
        }
    }

    /// The bar is under what hangs from it: a row of it is covered, as far as
    /// the joints go, and not a pixel of the rest, nor with the shadow.
    #[test]
    fn what_hangs_from_the_bar_leaves_it_alone() {
        for edge in [Side::Left, Side::Right] {
            let x = |x: i32| if edge == Side::Left { x } else { 259 - x };
            let (x0, x1) = if edge == Side::Left { (44.0, 200.0) } else { (60.0, 216.0) };
            let d = Drawn { outline: Outline { x0, y0: 60.0, x1, y1: 340.0, r: 28.0, joint: 16.0, edge, shelf: [0.0; 2] }, ..notch(0.0, 0.0, 0.0) };
            let p = picture(&d, 260, 400);
            let a = |at, y| alpha(&p, 260, x(at), y);
            assert!((0..43).all(|x| (0..400).all(|y| a(x, y) == 0)), "{edge:?}");
            assert!((44..356).all(|y| a(43, y) == 255) && a(43, 43) == 0 && a(43, 356) == 0, "{edge:?}");
            // The joints, concave, with the shadow in their hollow.
            assert!(a(44, 46) > 0 && a(46, 58) == 255 && a(58, 46) < 60 && a(70, 57) > 0, "{edge:?}");
        }
    }

    /// The bar has a shadow of its own: the two don't add up where they meet.
    #[test]
    fn by_the_bar_its_shadow_is_the_one_of_the_bar() {
        let on = |on_bar| Drawn { on_bar, outline: Outline { x0: 100.0, y0: 44.0, x1: 300.0, y1: 200.0, r: 28.0, joint: 16.0, edge: Side::Top, shelf: [0.0; 2] }, ..notch(0.0, 0.0, 0.0) };
        let (own, more) = (picture(&on(true), 400, 240), picture(&on(false), 400, 240));
        let a = |p: &[u32], x, y| alpha(p, 400, x, y);
        assert!(a(&own, 82, 44) < 8 && a(&more, 82, 44) > 30, "{} {}", a(&own, 82, 44), a(&more, 82, 44));
        assert!((60..240).all(|y| (0..400).all(|x| a(&own, x, y) == a(&more, x, y))), "past the joints it is the same");
    }

    /// The line is on the free sides alone. In a joint it gets thinner until
    /// the bar, where there is none.
    #[test]
    fn the_line_ends_in_the_joints() {
        let gray = Color { r: 100, g: 100, b: 100, a: 255 };
        let look = Look { border: (3.0, gray), shadow: None, ..LOOK };
        let d = Drawn { look, outline: Outline { x0: 100.0, y0: 44.0, x1: 300.0, y1: 200.0, r: 28.0, joint: 16.0, edge: Side::Top, shelf: [0.0; 2] }, ..notch(0.0, 0.0, 0.0) };
        // How much of the line there is in each row of the left side.
        let thick = |d: &Drawn| {
            let p = picture(d, 400, 240);
            let line = |y: usize| p[y * 400 + 60..y * 400 + 200].iter().filter(|c| **c >> 24 == 255).map(|c| 1.0 - (f32::from(c.to_le_bytes()[0]) - 100.0) / 155.0).sum::<f32>();
            (44..200).map(line).collect::<Vec<_>>()
        };
        let all = thick(&d);
        assert!(all[0] < 0.6, "none where it starts: {}", all[0]);
        assert_eq!(all[40], 3.0);
        // Straight across the curve it is always more than before.
        assert!(all[2..14].windows(2).all(|w| w[1] < w[0] + 1.0) && all[15] > 2.5, "{all:?}");
        let p = picture(&d, 400, 240);
        assert!((100..300).all(|x| p[44 * 400 + x] == u32::MAX), "none along the bar");
        // It comes with the box and goes with it.
        assert_eq!(thick(&Drawn { lift: 0.0, ..d })[40], 0.0);
        assert!((thick(&Drawn { lift: 0.5, ..d })[40] - 1.5).abs() < 0.02);
    }

    /// What comes out of the notch of the top bar: where that one is black up
    /// to its side it hangs from the bar there, and from the screen where not.
    #[test]
    fn each_side_hangs_from_where_its_edge_is() {
        let on = |shelf| Drawn { outline: Outline { shelf, ..notch(100.0, 300.0, 200.0).outline }, ..notch(0.0, 0.0, 0.0) };
        let p = picture(&on([44.0, 0.0]), 400, 240);
        let a = |x, y| alpha(&p, 400, x, y);
        // Over the shelf, fill as far as the joint goes and no shadow past it.
        assert!((0..44).all(|y| a(84, y) == 255 && a(83, y) == 0 && a(60, y) == 0));
        // Its joint is there, the same as at the edge of the screen.
        let other = picture(&on([0.0, 44.0]), 400, 240);
        for y in 0..150 {
            for x in 60..140 {
                let (low, top) = (p[((y + 44) * 400 + x) as usize], p[(y * 400 + 399 - x) as usize]);
                assert!(y > 60 || low == top, "{x} {y}");
                assert_eq!(p[(y * 400 + x) as usize], other[(y * 400 + 399 - x) as usize]);
            }
        }
        // And what changes is enough to paint it again.
        for (a, b) in [([44.0, 0.0], [44.0, 44.0]), ([0.0, 0.0], [21.3, 0.0]), ([30.0, 12.0], [44.0, 0.0])] {
            let (a, b) = (on(a), on(b));
            let mut now = picture(&a, 400, 240);
            for r in a.dirty(&b) {
                draw(&b, r.and(&Px { x0: 0, y0: 0, x1: 400, y1: 240 }), 400, &mut now);
            }
            assert!(now == picture(&b, 400, 240), "{a:?} -> {b:?}");
        }
        // As the closed notch, all of it is over the bar.
        let shut = picture(&Drawn { outline: Outline { y1: 44.0, shelf: [44.0; 2], ..notch(100.0, 300.0, 0.0).outline }, ..notch(0.0, 0.0, 0.0) }, 400, 240);
        assert!((0..44).all(|y| alpha(&shut, 400, 100, y) == 255) && alpha(&shut, 400, 200, 44) < 255);
    }
}
