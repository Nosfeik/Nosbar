//! The little desktop of the examples: a pen that draws in units of a screen
//! of 160×100, and its pieces (windows, the bar where the user has it, the
//! notch, the pointer).

use std::cell::OnceCell;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::ops::Range;
use std::rc::Rc;

use tiny_skia::{FillRule, FilterQuality, LineCap, LineJoin, Mask, Paint, Path, PathBuilder, Pixmap, PixmapPaint, Stroke, Transform};

use super::super::super::BarPos;
use super::super::kit as k;
use super::data::Spot;
use crate::theme;
use crate::ui::{self, Color};

pub const W: f32 = 160.0;
pub const H: f32 = 100.0;
/// From a workspace to the next one.
pub const PAGE: f32 = W + 8.0;

/// The colors of the drawing and where the bar is: with the time, all a
/// picture depends on.
#[derive(Clone, Copy, Debug, Hash, PartialEq)]
pub struct Look {
    pub light: bool,
    pub bar: BarPos,
    /// Its other place (`bar toggle`).
    pub other: BarPos,
    pub bg: Color,
    pub pane: Color,
    pub common: Color,
    pub line: Color,
    pub text: Color,
    pub text2: Color,
    pub text3: Color,
    pub accent: Color,
    pub on_accent: Color,
    pub red: Color,
    pub wall: [Color; 3],
    pub win: Color,
    pub term: Color,
    /// The text inside of a window.
    pub ink: Color,
    /// Sky, green, peach, violet, pink and yellow.
    pub hues: [Color; 6],
}
impl Look {
    pub fn now(bar: BarPos) -> Self {
        let light = theme::is_light();
        let win = if light { Color::hex(0xffffff) } else { Color::hex(0x2e3137) };
        let mix = |a: f32| k::accent().mix(if light { Color::hex(0xdfe4ec) } else { Color::hex(0x23262c) }, a);
        // It is a picture, with nothing behind it: a veil of glass is what it looks like.
        let solid = |veil: Color, look: fn(&theme::Tones) -> theme::Pair| if veil.a == 255 { veil } else { theme::tone(look) };
        Self {
            light,
            bar,
            other: bar.other(),
            bg: k::bg(),
            pane: solid(k::pane(), |t| t.pane),
            common: solid(k::common(), |t| t.common),
            line: solid(k::line(), |t| t.line),
            text: k::text(),
            text2: k::text2(),
            text3: k::text3(),
            accent: k::accent(),
            on_accent: k::on_accent(),
            red: k::red(),
            wall: [mix(0.14), mix(0.22), mix(0.32)],
            win,
            term: if light { Color::hex(0x2a2d34) } else { Color::hex(0x111214) },
            ink: if light { Color::hex(0xd5d9e1) } else { Color::hex(0xffffff).mix(win, 0.24) },
            // The light ones of the kit are for text: too dark to fill with.
            hues: if light {
                [0x46a6dc, 0x3dac70, 0xf2994a, 0x9775e6, 0xe5648c, 0xf0bf45].map(Color::hex)
            } else {
                [k::sky(), k::green(), k::peach(), k::violet(), k::pink(), k::yellow()]
            },
        }
    }
}

/// `x`, `y`, `w`, `h`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct R(pub f32, pub f32, pub f32, pub f32);
impl R {
    pub fn to(self, o: R, p: f32) -> R {
        let m = |a: f32, b: f32| a + (b - a) * p;
        R(m(self.0, o.0), m(self.1, o.1), m(self.2, o.2), m(self.3, o.3))
    }
    pub fn center(self) -> (f32, f32) {
        (self.0 + self.2 / 2.0, self.1 + self.3 / 2.0)
    }
    /// The part of it at these fractions.
    pub fn part(self, x: f32, y: f32, w: f32, h: f32) -> R {
        R(self.0 + x * self.2, self.1 + y * self.3, w * self.2, h * self.3)
    }
    pub fn inset(self, by: f32) -> R {
        R(self.0 + by, self.1 + by, (self.2 - 2.0 * by).max(0.0), (self.3 - 2.0 * by).max(0.0))
    }
    pub fn moved(self, x: f32, y: f32) -> R {
        R(self.0 + x, self.1 + y, self.2, self.3)
    }
    /// Around its center.
    pub fn scaled(self, s: f32) -> R {
        let (cx, cy) = self.center();
        R(cx - self.2 * s / 2.0, cy - self.3 * s / 2.0, self.2 * s, self.3 * s)
    }
}

/// What a window has in it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum App {
    Web,
    Term,
    Files,
    Chat,
    Notes,
    /// Anything else.
    Other,
}

/// Pixels of a picture: `x0`, `y0`, `x1`, `y1`.
type Area = [i32; 4];

/// What is drawn on a picture, thing by thing and in order: what tells each
/// one from any other. The same things are the same picture.
#[derive(Debug, Default)]
struct Told {
    all: Vec<u64>,
    /// What it is inside of now.
    clip: (u64, Area),
}

/// What `Pen::thing` is told instead of the width of a stroke.
const FILL: f32 = 0.0;
const SHADOW: f32 = -1.0;

pub struct Pen {
    pm: Pixmap,
    /// Nothing is painted: only told here (`Pen::dry`).
    told: Option<Told>,
    /// The things that are painted, by their place, and how many there were.
    only: Range<usize>,
    n: usize,
    at: Transform,
    alpha: f32,
    clip: Option<Rc<Clip>>,
    pub look: Look,
}

/// What things are inside of. Its mask is made for the first one painted.
struct Clip {
    shape: Path,
    at: Transform,
    of: Option<Rc<Clip>>,
    mask: OnceCell<Option<Mask>>,
}
impl Clip {
    fn of<'a>(clip: &'a Option<Rc<Clip>>, pm: &Pixmap) -> Option<&'a Mask> {
        clip.as_ref()?.mask(pm.width(), pm.height())
    }
    fn mask(&self, w: u32, h: u32) -> Option<&Mask> {
        let make = || match self.of.as_ref().and_then(|c| c.mask(w, h)) {
            Some(old) => {
                let mut m = old.clone();
                m.intersect_path(&self.shape, FillRule::Winding, true, self.at);
                Some(m)
            }
            None => {
                let mut m = Mask::new(w, h)?;
                m.fill_path(&self.shape, FillRule::Winding, true, self.at);
                Some(m)
            }
        };
        self.mask.get_or_init(make).as_ref()
    }
}

impl Pen {
    pub fn new(w: u32, h: u32, look: Look) -> Option<Self> {
        let pm = Pixmap::new(w, h)?;
        Some(Self::on(pm, look, 0..usize::MAX))
    }
    /// Over what `pm` has, only the things in those places.
    pub fn on(pm: Pixmap, look: Look, only: Range<usize>) -> Self {
        let at = Transform::from_scale(pm.width() as f32 / W, pm.height() as f32 / H);
        Self { pm, told: None, only, n: 0, at, alpha: 1.0, clip: None, look }
    }
    /// One that paints nothing, only says what there is to draw (`told`) on a
    /// picture of `w`x`h`.
    pub fn dry(w: u32, h: u32, look: Look) -> Option<Self> {
        let told = Told { all: Vec::new(), clip: (0, [0, 0, w as i32, h as i32]) };
        Some(Self { told: Some(told), at: Transform::from_scale(w as f32 / W, h as f32 / H), ..Self::new(1, 1, look)? })
    }
    pub fn told(self) -> Vec<u64> {
        self.told.unwrap_or_default().all
    }

    /// What tells `p` from another one, and where it is seen: nowhere, it is
    /// the same whatever it is. `how`: the width of a stroke, or what else is
    /// done with it.
    fn thing(p: &Path, at: Transform, how: f32, c: Color, (id, [x0, y0, x1, y1]): (u64, Area)) -> (u64, Area) {
        let mut points = p.points().to_vec();
        at.map_points(&mut points);
        let mut h = DefaultHasher::new();
        let mut on = [f32::MAX, f32::MAX, f32::MIN, f32::MIN];
        for p in points {
            (p.x.to_bits(), p.y.to_bits()).hash(&mut h);
            on = [on[0].min(p.x), on[1].min(p.y), on[2].max(p.x), on[3].max(p.y)];
        }
        p.verbs().iter().for_each(|v| (*v as u8).hash(&mut h));
        ((how * at.sx).to_bits(), c, id).hash(&mut h);
        let more = how.max(0.0) * at.sx.max(at.sy) / 2.0 + 1.0;
        let area = [x0.max((on[0] - more) as i32), y0.max((on[1] - more) as i32), x1.min((on[2] + more) as i32), y1.min((on[3] + more) as i32)];
        if area[0] >= area[2] || area[1] >= area[3] { (0, [0; 4]) } else { (h.finish(), area) }
    }
    /// One more thing: whether it is painted.
    fn paints(&mut self, p: &Path, at: Transform, how: f32, c: Color) -> bool {
        self.n += 1;
        if let Some(told) = &mut self.told {
            told.all.push(Self::thing(p, at, how, c, told.clip).0);
            return false;
        }
        self.only.contains(&(self.n - 1))
    }

    /// The picture with its corners rounded, `r` device px.
    pub fn done(mut self, r: f32) -> Pixmap {
        let (w, h) = (self.pm.width() as usize, self.pm.height() as usize);
        let r = r.min(w as f32 / 2.0).min(h as f32 / 2.0);
        let n = r.ceil() as usize;
        let data = self.pm.data_mut();
        // Only the corners: a mask of all of it takes as long as a scene.
        for y in 0..n {
            for x in 0..n {
                let (dx, dy) = (r - x as f32 - 0.5, r - y as f32 - 0.5);
                let cover = (r + 0.5 - dx.hypot(dy)).clamp(0.0, 1.0);
                if cover >= 1.0 {
                    continue;
                }
                for (x, y) in [(x, y), (w - 1 - x, y), (x, h - 1 - y), (w - 1 - x, h - 1 - y)] {
                    let at = (y * w + x) * 4;
                    for c in &mut data[at..at + 4] {
                        *c = (f32::from(*c) * cover) as u8;
                    }
                }
            }
        }
        self.pm
    }

    /// `other` over it, faded.
    pub fn over(&mut self, other: &Pixmap, alpha: f32) {
        let paint = PixmapPaint { opacity: alpha, quality: FilterQuality::Nearest, ..Default::default() };
        self.pm.draw_pixmap(0, 0, other.as_ref(), &paint, Transform::identity(), None);
    }
    pub fn picture(self) -> Pixmap {
        self.pm
    }

    // -------------------------------------------------------- strokes

    fn ink(&self, c: Color) -> Option<Paint<'static>> {
        let c = self.seen(c);
        let mut p = Paint { anti_alias: true, ..Default::default() };
        p.set_color_rgba8(c.r, c.g, c.b, c.a);
        (c.a > 0).then_some(p)
    }
    /// `c` as `ink` paints it.
    fn seen(&self, c: Color) -> Color {
        c.alpha(f32::from(c.a) / 255.0 * self.alpha.clamp(0.0, 1.0))
    }
    fn fill(&mut self, p: Option<Path>, at: Transform, c: Color) {
        if let (Some(p), Some(ink)) = (p, self.ink(c)) {
            if self.paints(&p, at, FILL, self.seen(c)) {
                let mask = Clip::of(&self.clip, &self.pm);
                self.pm.fill_path(&p, &ink, FillRule::Winding, at, mask);
            }
        }
    }
    fn stroke(&mut self, p: Option<Path>, at: Transform, width: f32, c: Color) {
        if let (Some(p), Some(ink)) = (p, self.ink(c)) {
            if self.paints(&p, at, width, self.seen(c)) {
                let s = Stroke { width, line_cap: LineCap::Round, line_join: LineJoin::Round, ..Default::default() };
                let mask = Clip::of(&self.clip, &self.pm);
                self.pm.stroke_path(&p, &ink, &s, at, mask);
            }
        }
    }
    pub fn rect(&mut self, r: R, radius: f32, c: Color) {
        if r.2 > 0.0 && r.3 > 0.0 {
            self.fill(ui::rrect(r.2, r.3, radius.min(r.2 / 2.0).min(r.3 / 2.0)), self.at.pre_translate(r.0, r.1), c);
        }
    }
    /// The shadow of what is going to be on `r`: `side` and `low` out of it.
    /// Nothing is painted under it, which would not be seen.
    fn shadow(&mut self, r: R, radius: f32, side: f32, low: f32, alpha: f32) {
        if r.2 <= 2.0 || r.3 <= 2.0 {
            return;
        }
        let mut path = PathBuilder::new();
        let mut add = |b: R, radius: f32| {
            if let Some(p) = ui::rrect(b.2, b.3, radius.min(b.2 / 2.0).min(b.3 / 2.0)).and_then(|p| p.transform(Transform::from_translate(b.0, b.1))) {
                path.push_path(&p);
            }
        };
        add(R(r.0 - side, r.1, r.2 + 2.0 * side, r.3 + low), radius + side);
        add(r.inset(0.6), radius);
        let c = Color::hex(0x101420).alpha(alpha);
        if let (Some(p), Some(ink)) = (path.finish(), self.ink(c)) {
            if self.paints(&p, self.at, SHADOW, self.seen(c)) {
                let mask = Clip::of(&self.clip, &self.pm);
                self.pm.fill_path(&p, &ink, FillRule::EvenOdd, self.at, mask);
            }
        }
    }
    pub fn ring(&mut self, r: R, radius: f32, width: f32, c: Color) {
        if r.2 > 0.0 && r.3 > 0.0 {
            self.stroke(ui::rrect(r.2, r.3, radius.min(r.2 / 2.0).min(r.3 / 2.0)), self.at.pre_translate(r.0, r.1), width, c);
        }
    }
    pub fn dot(&mut self, (x, y): (f32, f32), r: f32, c: Color) {
        self.rect(R(x - r, y - r, 2.0 * r, 2.0 * r), r, c);
    }
    pub fn circle(&mut self, (x, y): (f32, f32), r: f32, width: f32, c: Color) {
        self.ring(R(x - r, y - r, 2.0 * r, 2.0 * r), r, width, c);
    }
    fn path(points: &[(f32, f32)], close: bool) -> Option<Path> {
        let mut p = PathBuilder::new();
        for (i, (x, y)) in points.iter().enumerate() {
            if i == 0 { p.move_to(*x, *y) } else { p.line_to(*x, *y) }
        }
        if close {
            p.close();
        }
        p.finish()
    }
    pub fn line(&mut self, points: &[(f32, f32)], width: f32, c: Color) {
        self.stroke(Self::path(points, false), self.at, width, c);
    }
    pub fn shape(&mut self, points: &[(f32, f32)], c: Color) {
        self.fill(Self::path(points, true), self.at, c);
    }
    /// Part of a circle, in turns from 3 o'clock.
    pub fn arc(&mut self, (x, y): (f32, f32), r: f32, from: f32, to: f32, width: f32, c: Color) {
        const N: usize = 14;
        let at = |i: usize| (from + (to - from) * i as f32 / N as f32) * std::f32::consts::TAU;
        let points: Vec<_> = (0..=N).map(|i| (x + r * at(i).cos(), y + r * at(i).sin())).collect();
        self.line(&points, width, c);
    }

    // -------------------------------------------------------- groups

    /// What `draw` does, moved and `scale`d around `(x, y)`.
    pub fn moved(&mut self, by: (f32, f32), scale: f32, (x, y): (f32, f32), draw: impl FnOnce(&mut Self)) {
        let old = self.at;
        self.at = old.pre_translate(by.0 + x, by.1 + y).pre_scale(scale, scale).pre_translate(-x, -y);
        draw(self);
        self.at = old;
    }
    pub fn faded(&mut self, alpha: f32, draw: impl FnOnce(&mut Self)) {
        if alpha <= 0.0 {
            return;
        }
        let old = self.alpha;
        self.alpha *= alpha.min(1.0);
        draw(self);
        self.alpha = old;
    }
    /// Only inside of `r`, and of what it already was in.
    pub fn inside(&mut self, r: R, radius: f32, draw: impl FnOnce(&mut Self)) {
        let at = self.at.pre_translate(r.0, r.1);
        let Some(shape) = ui::rrect(r.2.max(0.1), r.3.max(0.1), radius) else { return draw(self) };
        let told = self.told.as_mut().map(|t| {
            let inside = Self::thing(&shape, at, FILL, Color::TRANSPARENT, t.clip);
            std::mem::replace(&mut t.clip, inside)
        });
        let old = self.clip.take();
        self.clip = Some(Rc::new(Clip { shape, at, of: old.clone(), mask: OnceCell::new() }));
        draw(self);
        self.clip = old;
        if let (Some(t), Some(old)) = (&mut self.told, told) {
            t.clip = old;
        }
    }

    // -------------------------------------------------------- the desktop

    pub fn wall(&mut self) {
        self.hills(R(0.0, 0.0, W, H), 0.0);
    }
    pub fn wall_in(&mut self, r: R, radius: f32) {
        self.inside(r, radius, |p| p.hills(r, radius));
    }
    fn hills(&mut self, r: R, radius: f32) {
        let w = self.look.wall;
        let s = r.2 / W;
        self.rect(r, radius, w[0]);
        self.dot((r.0 + 128.0 * s, r.1 + 96.0 * s), 62.0 * s, w[1]);
        self.dot((r.0 + 146.0 * s, r.1 + 112.0 * s), 48.0 * s, w[2]);
    }

    /// Where windows go: the screen without the bar.
    pub fn work(&self) -> R {
        Self::work_of(self.look.bar)
    }
    pub fn work_of(bar: BarPos) -> R {
        match bar {
            BarPos::Left => R(11.0, 4.0, 145.0, 92.0),
            BarPos::Right => R(4.0, 4.0, 145.0, 92.0),
            BarPos::Top => R(4.0, 11.0, 152.0, 85.0),
            BarPos::Bottom => R(4.0, 4.0, 152.0, 85.0),
        }
    }
    pub fn upright(&self) -> bool {
        matches!(self.look.bar, BarPos::Left | BarPos::Right)
    }
    /// A box of the bar: `from` along it, `long`, `thick`.
    fn on_bar(&self, from: f32, long: f32, thick: f32) -> R {
        let gap = (8.0 - thick) / 2.0;
        match self.look.bar {
            BarPos::Left => R(gap, from, thick, long),
            BarPos::Right => R(W - 8.0 + gap, from, thick, long),
            BarPos::Top => R(from, gap, long, thick),
            BarPos::Bottom => R(from, H - 8.0 + gap, long, thick),
        }
    }
    /// The middle of a part of the bar.
    pub fn spot(&self, s: Spot) -> (f32, f32) {
        let at = |along: f32| self.on_bar(along, 0.0, 6.0).center();
        let up = self.upright();
        match s {
            Spot::Workspaces => at(if up { 24.0 } else { 20.0 }),
            Spot::Notch if self.look.bar == BarPos::Top => (W / 2.0, 3.6),
            Spot::Notch => at(if up { 47.0 } else { 76.0 }),
            Spot::Bell if self.look.bar == BarPos::Top => (W / 2.0 + 13.0, 3.6),
            Spot::Bell => at(if up { 56.0 } else { 90.0 }),
            Spot::Tray => at(if up { 74.0 } else { 128.0 }),
            Spot::Controls => at(if up { 89.0 } else { 148.0 }),
            Spot::App | Spot::Edge => (W / 2.0, H / 2.0),
        }
    }

    /// The bar, with the workspace `active` (from 0) lit. `lit`: the part the
    /// pointer uses.
    pub fn bar(&mut self, active: f32, lit: Option<Spot>) {
        let l = self.look;
        let up = self.upright();
        let mark = |p: &mut Self, r: R, on: bool| {
            p.rect(r, 3.0, l.bg);
            if on {
                p.ring(r, 3.0, 0.8, l.accent);
            }
        };
        let pill = self.on_bar(if up { 10.0 } else { 6.0 }, 28.0, 6.0);
        mark(self, pill, lit == Some(Spot::Workspaces));
        let mut at = if up { pill.1 } else { pill.0 } + 3.0;
        for i in 0..5 {
            let near = (1.0 - (active - i as f32).abs()).clamp(0.0, 1.0);
            let long = 2.4 + 4.4 * near;
            let c = l.accent.mix(l.text3, near);
            self.rect(self.on_bar(at, long, 2.4), 1.2, c);
            at += long + 1.6;
        }
        let tray = self.on_bar(if up { 70.0 } else { 122.0 }, if up { 8.0 } else { 12.0 }, 6.0);
        mark(self, tray, lit == Some(Spot::Tray));
        let (x, y) = tray.center();
        for i in [-1.0, 1.0] {
            let d = if up { (x, y + i * 1.7) } else { (x + i * 2.4, y) };
            self.dot(d, 1.1, l.text2);
        }
        let end = self.on_bar(if up { 82.0 } else { 140.0 }, 14.0, 6.0);
        mark(self, end, lit == Some(Spot::Controls));
        let (x, y) = end.center();
        for i in [-1.0, 0.0, 1.0] {
            let d = if up { (x, y + i * 4.0) } else { (x + i * 4.0, y) };
            self.dot(d, 1.2, l.text2);
        }
        // The notch, or the piece that stands for it on a side.
        let face = match l.bar {
            BarPos::Top => R(W / 2.0 - 18.0, -4.0, 36.0, 11.2),
            _ => self.on_bar(if up { 41.0 } else { 66.0 }, if up { 20.0 } else { 30.0 }, 6.0),
        };
        self.rect(face, 3.2, l.bg);
        if matches!(lit, Some(Spot::Notch | Spot::Bell)) {
            self.ring(face, 3.2, 0.8, l.accent);
        }
        self.dot(self.spot(Spot::Notch), 1.5, l.text2);
        self.dot(self.spot(Spot::Bell), 1.1, if lit == Some(Spot::Bell) { l.accent } else { l.text3 });
    }

    /// The dock on the edge across from the bar, with the icon `on` raised `up`.
    pub fn dock(&mut self, on: usize, up: f32) -> R {
        const N: usize = 5;
        let l = self.look;
        let icon = |pen: &mut Self, i: usize, r: R, (x, y): (f32, f32)| {
            let up = if i == on { up * 3.0 } else { 0.0 };
            pen.rect(r.moved(x * up, y * up), 2.4, l.hues[i]);
            r
        };
        if self.upright() {
            let mut at = R(0.0, 0.0, 8.0, 8.0);
            let to = if l.bar == BarPos::Right { 1.0 } else { -1.0 };
            self.column(56.0, 1.0, |pen, r| {
                for i in 0..N {
                    let b = icon(pen, i, R(r.0 + 1.0, r.1 + i as f32 * 10.0, 8.0, 8.0), (to, 0.0));
                    if i == on {
                        at = b;
                    }
                }
            });
            return at;
        }
        let r = if l.bar == BarPos::Bottom { R(W / 2.0 - 27.0, H - 23.0, 54.0, 12.0) } else { R(W / 2.0 - 27.0, H - 12.5, 54.0, 18.0) };
        self.rect(r, 4.0, l.bg);
        for i in 0..N {
            icon(self, i, R(r.0 + 3.0 + i as f32 * 10.0, r.1 + 2.0, 8.0, 8.0), (0.0, -1.0));
        }
        R(r.0 + 3.0 + on as f32 * 10.0, r.1 + 2.0, 8.0, 8.0)
    }

    /// A window. `focus`: 0..=1 of a line around it in the accent.
    pub fn window(&mut self, r: R, app: App, focus: f32) {
        let l = self.look;
        let radius = 2.6;
        self.shadow(r, radius, 0.7, 2.0, if l.light { 0.10 } else { 0.30 });
        let dark = app == App::Term;
        self.rect(r, radius, if dark { l.term } else { l.win });
        self.body(r, app);
        if focus > 0.0 {
            self.faded(focus, |p| p.ring(r, radius, 1.3, l.accent));
        } else if !l.light {
            self.ring(r, radius, 0.4, l.line);
        }
    }

    /// The color an application is known by.
    pub fn hue(&self, app: App) -> Color {
        let h = self.look.hues;
        match app {
            App::Web => h[0],
            App::Term => h[1],
            App::Files => h[2],
            App::Chat => h[3],
            App::Notes => h[5],
            App::Other => h[4],
        }
    }

    fn body(&mut self, r: R, app: App) {
        let l = self.look;
        let hue = self.hue(app);
        let soft = |a: f32| hue.mix(if app == App::Term { l.term } else { l.win }, a);
        // Its title bar: the same color wherever it goes.
        self.rect(R(r.0 + 2.0, r.1 + 2.0, r.2 - 4.0, 3.2), 1.6, soft(0.30));
        self.dot((r.0 + 4.0, r.1 + 3.6), 1.0, hue);
        let c = R(r.0 + 2.0, r.1 + 7.4, r.2 - 4.0, r.3 - 9.4);
        if c.2 < 6.0 || c.3 < 5.0 {
            return;
        }
        let bar = l.ink;
        match app {
            App::Web | App::Other => {
                let top = c.3 * 0.42;
                self.rect(R(c.0, c.1, c.2, top), 1.6, soft(0.42));
                self.lines(R(c.0, c.1 + top + 3.0, c.2 * 0.62, c.3 - top - 3.0), bar, &[1.0, 0.86, 0.94, 0.6]);
                self.rect(R(c.0 + c.2 * 0.7, c.1 + top + 3.0, c.2 * 0.3, (c.3 - top - 3.0).max(0.0)), 1.6, soft(0.16));
            }
            App::Term => {
                let ink = l.text3.mix(Color::hex(0xffffff), 0.55);
                let mut y = c.1;
                for (i, w) in [0.5, 0.78, 0.66, 0.4, 0.72, 0.3, 0.6].iter().enumerate() {
                    if y > c.1 + c.3 - 1.6 {
                        break;
                    }
                    if i % 3 == 0 {
                        self.rect(R(c.0, y, 4.0, 1.5), 0.7, hue);
                    }
                    self.rect(R(c.0 + 6.0, y, (c.2 - 6.0) * w, 1.5), 0.7, ink);
                    y += 4.6;
                }
            }
            App::Files => {
                self.rect(R(c.0, c.1, c.2 * 0.22, c.3), 1.6, soft(0.14));
                let (left, wide) = (c.0 + c.2 * 0.28, c.2 * 0.72);
                let cols = (wide / 15.0).floor().clamp(1.0, 6.0);
                let cell = wide / cols;
                let rows = (c.3 / 13.0).floor().clamp(1.0, 5.0);
                for i in 0..(cols * rows) as usize {
                    let (x, y) = (left + (i as f32 % cols) * cell, c.1 + (i as f32 / cols).floor() * (c.3 / rows));
                    self.rect(R(x + 0.4, y, 4.4, 2.6), 0.8, soft(0.9));
                    self.rect(R(x + 0.4, y + 1.2, cell.min(11.0) - 1.0, 6.4), 1.0, soft(0.7));
                }
            }
            App::Chat => {
                let mut y = c.1;
                for (i, w) in [0.5, 0.42, 0.62, 0.36, 0.54, 0.4].iter().enumerate() {
                    if y + 6.0 > c.1 + c.3 {
                        break;
                    }
                    let mine = i % 2 == 1;
                    let wide = c.2 * w;
                    let x = if mine { c.0 + c.2 - wide } else { c.0 };
                    self.rect(R(x, y, wide, 6.0), 2.6, if mine { soft(0.62) } else { bar });
                    y += 8.6;
                }
            }
            App::Notes => {
                self.rect(R(c.0, c.1, c.2 * 0.5, 2.6), 1.2, soft(0.8));
                self.lines(R(c.0, c.1 + 6.0, c.2, c.3 - 6.0), bar, &[0.9, 1.0, 0.7, 0.86, 0.5]);
            }
        }
    }

    /// Lines of text in `r`, as many as fit.
    pub fn lines(&mut self, r: R, c: Color, widths: &[f32]) {
        for (i, w) in widths.iter().enumerate() {
            let y = r.1 + i as f32 * 4.4;
            if y + 1.6 > r.1 + r.3 {
                break;
            }
            self.rect(R(r.0, y, r.2 * w, 1.6), 0.8, c);
        }
    }

    /// The notch open to `w`×`h`: `p` of the way there.
    pub fn notch(&mut self, w: f32, h: f32, p: f32, content: impl FnOnce(&mut Self, R)) {
        if p <= 0.0 {
            return;
        }
        let closed = if self.look.bar == BarPos::Top { R(W / 2.0 - 18.0, -4.0, 36.0, 11.2) } else { R(W / 2.0 - 18.0, -8.0, 36.0, 7.0) };
        let r = closed.to(R(W / 2.0 - w / 2.0, -4.0, w, h + 4.0), p);
        let l = self.look;
        self.shadow(r, 5.4, 0.7, 1.6, if l.light { 0.12 } else { 0.35 });
        self.rect(r, 5.4, l.bg);
        // Its joints with the edge of the screen.
        for (x, s) in [(r.0, -1.0), (r.0 + r.2, 1.0)] {
            let points: Vec<_> = (0..=6)
                .map(|i| {
                    let a = i as f32 / 6.0 * std::f32::consts::FRAC_PI_2;
                    (x + s * 3.0 * (1.0 - a.sin()), 3.0 * (1.0 - a.cos()))
                })
                // A little inside of it, so no line shows where they meet.
                .chain([(x - s, 3.0), (x - s, 0.0)])
                .collect();
            self.shape(&points, l.bg);
        }
        let full = R(W / 2.0 - w / 2.0 + 4.0, 4.0, w - 8.0, h - 8.0);
        self.grown(r, p, full, content);
    }

    /// What comes out of the edge across from a side bar, `long` tall: `p` of
    /// the way there.
    pub fn column(&mut self, long: f32, p: f32, content: impl FnOnce(&mut Self, R)) {
        const THICK: f32 = 15.0;
        if p <= 0.0 {
            return;
        }
        let l = self.look;
        let out = THICK * p;
        // The edge, and which way is in.
        let (edge, to) = if l.bar == BarPos::Right { (0.0, 1.0) } else { (W, -1.0) };
        let top = (H - long) / 2.0;
        let r = R(if to < 0.0 { W - out } else { -4.0 }, top, out + 4.0, long);
        self.shadow(r, 5.0, 0.7, 1.6, if l.light { 0.12 } else { 0.35 });
        self.rect(r, 5.0, l.bg);
        let joint = out.min(3.0);
        for (y, s) in [(top, -1.0), (top + long, 1.0)] {
            let points: Vec<_> = (0..=6)
                .map(|i| {
                    let a = i as f32 / 6.0 * std::f32::consts::FRAC_PI_2;
                    (edge + to * joint * (1.0 - a.cos()), y + s * joint * (1.0 - a.sin()))
                })
                .chain([(edge + to * joint, y - s), (edge, y - s)])
                .collect();
            self.shape(&points, l.bg);
        }
        let full = R(if to < 0.0 { W - THICK + 2.5 } else { 2.5 }, top + 4.0, THICK - 5.0, long - 8.0);
        self.grown(r, p, full, content);
    }

    /// The dashboard beside a side bar, `p` of the way there: the island of
    /// the bar reaches it.
    pub fn beside(&mut self, p: f32, content: impl FnOnce(&mut Self, R)) {
        const SIZE: (f32, f32) = (56.0, 86.0);
        if p <= 0.0 {
            return;
        }
        let l = self.look;
        let right = l.bar == BarPos::Right;
        let top = (H - SIZE.1) / 2.0;
        let r = R(if right { W - 9.0 - SIZE.0 * p } else { 9.0 }, top, SIZE.0 * p, SIZE.1);
        self.shadow(r, 5.0, 0.7, 1.6, if l.light { 0.12 } else { 0.35 });
        self.rect(r, 5.0, l.bg);
        let face = self.on_bar(41.0, 20.0, 6.0);
        self.rect(R(if right { face.0 - 6.0 } else { face.0 + 2.0 }, face.1, 10.0, face.3), 2.0, l.bg);
        let full = R(if right { W - 5.0 - SIZE.0 } else { 13.0 }, top + 4.0, SIZE.0 - 8.0, SIZE.1 - 8.0);
        self.grown(r, p, full, content);
    }

    /// The content of a box that is `p` of its way, over the last half of it.
    fn grown(&mut self, r: R, p: f32, full: R, content: impl FnOnce(&mut Self, R)) {
        let show = ((p - 0.45) / 0.55).clamp(0.0, 1.0);
        if p < 1.0 {
            self.inside(r, 5.0, |pen| pen.faded(show, |pen| content(pen, full)));
        } else {
            content(self, full);
        }
    }

    /// A box that floats: a menu, a panel in the middle.
    pub fn panel(&mut self, r: R, radius: f32) {
        let l = self.look;
        self.shadow(r, radius, 0.8, 2.2, if l.light { 0.14 } else { 0.4 });
        self.rect(r, radius, l.bg);
        self.ring(r, radius, 0.5, l.line);
    }

    /// The pointer with its tip there; `press`ed, 0..=1.
    pub fn pointer(&mut self, (x, y): (f32, f32), press: f32) {
        let l = self.look;
        if press > 0.0 {
            self.circle((x, y), 2.0 + 5.0 * press, 1.2, l.accent.alpha(1.0 - press * 0.75));
        }
        const TIP: [(f32, f32); 7] = [(0.0, 0.0), (0.0, 10.6), (2.7, 8.2), (4.5, 12.2), (6.5, 11.3), (4.7, 7.5), (8.2, 7.3)];
        let points: Vec<_> = TIP.iter().chain([&TIP[0]]).map(|(a, b)| (x + a, y + b)).collect();
        self.shape(&points, Color::hex(0xffffff));
        self.line(&points, 0.9, Color::hex(0x17191d));
    }

    /// A level as the bar shows it, `p` of the way there: in the notch, or
    /// across from a side bar.
    pub fn osd(&mut self, p: f32, level: f32, c: Color, icon: impl FnOnce(&mut Self, (f32, f32))) {
        let l = self.look;
        let level = level.clamp(0.0, 1.0);
        if self.upright() {
            return self.column(58.0, p, |pen, r| {
                let x = r.0 + r.2 / 2.0;
                icon(pen, (x, r.1 + 5.0));
                let t = R(x - 1.5, r.1 + 13.5, 3.0, r.3 - 14.5);
                let y = t.1 + t.3 * (1.0 - level);
                pen.rect(t, 1.5, l.line);
                pen.rect(R(t.0, y, t.2, t.1 + t.3 - y), 1.5, c);
                pen.rect(R(x - 3.5, y - 0.9, 7.0, 1.8), 0.9, l.text);
            });
        }
        self.notch(88.0, 20.0, p, |pen, r| {
            icon(pen, (r.0 + 7.0, r.1 + 5.6));
            let t = R(r.0 + 18.0, r.1 + 4.1, r.2 - 21.0, 3.0);
            pen.rect(t, 1.5, l.line);
            pen.rect(R(t.0, t.1, t.2 * level, t.3), 1.5, c);
            pen.rect(R(t.0 + t.2 * level - 0.9, t.1 - 2.0, 1.8, 7.0), 0.9, l.text);
        });
    }
    /// An icon alone, in the same place.
    pub fn sign(&mut self, p: f32, icon: impl FnOnce(&mut Self, (f32, f32))) {
        if self.upright() {
            self.column(26.0, p, |pen, r| icon(pen, r.center()));
        } else {
            self.notch(40.0, 24.0, p, |pen, r| icon(pen, r.center()));
        }
    }

    // -------------------------------------------------------- icons

    /// `s` is half of its size. `waves` 0..=1, `off` the line across it.
    pub fn speaker(&mut self, (x, y): (f32, f32), s: f32, waves: f32, off: f32, c: Color) {
        let p = |a: f32, b: f32| (x + a * s, y + b * s);
        self.shape(&[p(-1.0, -0.34), p(-0.55, -0.34), p(0.0, -0.85), p(0.0, 0.85), p(-0.55, 0.34), p(-1.0, 0.34)], c);
        for (i, r) in [0.42, 0.8].iter().enumerate() {
            let on = (waves * 2.0 - i as f32).clamp(0.0, 1.0) * (1.0 - off);
            self.faded(on, |q| q.arc(p(0.12, 0.0), r * s, -0.14, 0.14, s * 0.2, c));
        }
        self.across((x, y), s, off, c);
    }
    pub fn mic(&mut self, (x, y): (f32, f32), s: f32, off: f32, c: Color) {
        self.rect(R(x - 0.34 * s, y - s, 0.68 * s, 1.15 * s), 0.34 * s, c);
        self.arc((x, y - 0.2 * s), 0.62 * s, 0.03, 0.47, s * 0.18, c);
        self.line(&[(x, y + 0.45 * s), (x, y + 0.92 * s)], s * 0.18, c);
        self.across((x, y), s, off, c);
    }
    pub fn bell(&mut self, (x, y): (f32, f32), s: f32, off: f32, c: Color) {
        let p = |a: f32, b: f32| (x + a * s, y + b * s);
        self.rect(R(x - 0.62 * s, y - 0.9 * s, 1.24 * s, 1.3 * s), 0.6 * s, c);
        self.shape(&[p(-0.62, 0.0), p(0.62, 0.0), p(0.9, 0.5), p(-0.9, 0.5)], c);
        self.arc((x, y + 0.62 * s), 0.24 * s, 0.0, 0.5, s * 0.18, c);
        self.across((x, y), s, off, c);
    }
    fn across(&mut self, (x, y): (f32, f32), s: f32, off: f32, c: Color) {
        if off > 0.0 {
            let end = -s + 2.0 * s * off;
            let halo = self.look.bg;
            self.line(&[(x - s, y - s), (x + end, y + end)], s * 0.5, halo);
            self.line(&[(x - s, y - s), (x + end, y + end)], s * 0.2, c);
        }
    }
    pub fn sun(&mut self, (x, y): (f32, f32), s: f32, on: f32, c: Color) {
        self.dot((x, y), s * 0.42, c);
        for i in 0..8 {
            let a = i as f32 / 8.0 * std::f32::consts::TAU;
            let far = 0.68 + 0.32 * on;
            self.line(&[(x + a.cos() * s * 0.68, y + a.sin() * s * 0.68), (x + a.cos() * s * far, y + a.sin() * s * far)], s * 0.18, c);
        }
    }
    /// Play, and two bars at `paused` 1.
    pub fn play(&mut self, (x, y): (f32, f32), s: f32, paused: f32, c: Color) {
        self.faded(1.0 - paused, |p| p.shape(&[(x - 0.55 * s, y - 0.8 * s), (x + 0.8 * s, y), (x - 0.55 * s, y + 0.8 * s)], c));
        self.faded(paused, |p| {
            for i in [-0.62, 0.18] {
                p.rect(R(x + i * s, y - 0.75 * s, 0.44 * s, 1.5 * s), 0.14 * s, c);
            }
        });
    }
    /// A padlock; `shut` 0..=1.
    pub fn lock(&mut self, (x, y): (f32, f32), s: f32, shut: f32, c: Color) {
        let lift = (1.0 - shut) * 0.45 * s;
        self.arc((x, y - 0.35 * s - lift), 0.5 * s, 0.5, 1.0, s * 0.24, c);
        for i in [-0.5, 0.5] {
            let end = if i < 0.0 { y - lift } else { y };
            self.line(&[(x + i * s, y - 0.35 * s - lift), (x + i * s, end)], s * 0.24, c);
        }
        self.rect(R(x - 0.85 * s, y - 0.1 * s, 1.7 * s, 1.15 * s), 0.3 * s, c);
    }
}
