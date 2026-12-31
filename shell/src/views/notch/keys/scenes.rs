//! The examples: what each shortcut does, on the little desktop of `desk`.
//!
//! A `Scene` is drawn from the time alone, so any moment of it can be shown
//! (the frame it stays on without animations, the review captures). Adding
//! one: a variant, its times in `script` and its drawing in `draw`.

use std::cell::RefCell;

use tiny_skia::Pixmap;

use super::data::{Group, Spot, Way};
use super::desk::{App, Look, Pen, H, PAGE, R, W};
use crate::ui::Color;
use crate::views::BarPos;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Scene {
    /// To a workspace; `take`: with the window.
    Go { to: u8, take: bool },
    Side { take: bool },
    Overview,
    /// The overview and then the applications.
    Apps,
    /// The strip of workspaces while Super is held.
    Spaces,
    /// The notch opens with this.
    Notch(Kind),
    Settings,
    /// The bar goes to its other place, and back.
    Turn,
    Switch(Switch),
    Close,
    Minimize,
    Maximize,
    Restore,
    /// Maximize, and back with the same keys.
    Maximized,
    Full,
    Half,
    Monitor,
    Menu,
    Move { mouse: bool },
    Size { mouse: bool },
    Dock { new: bool },
    // Tiling
    Tile,
    Focus,
    Swap,
    Stretch,
    Float,
    Shot(Shot),
    Level(Level),
    Lock,
    Logout,
    Layout,
    Open(Kind),
    Run,
    Displays,
    Console,
    Zoom,
    // The mouse
    Wheel(Spot),
    WheelTrack,
    Click(Spot),
    TrayMiddle,
    TrayDrag,
    Corner,
    Edge,
    Swipe { up: bool },
    /// The one of the group, for what has none of its own.
    Some(Group),
}

/// What opens: a page of the notch or an application.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    Launcher,
    Dash,
    Alerts,
    Clipboard,
    Emoji,
    Notes,
    Tools,
    Wallpapers,
    Keys,
    Power,
    Files,
    Web,
    Term,
    Chat,
    Other,
}
impl Kind {
    /// The kind of application of a custom shortcut, by its name or command.
    pub fn of(name: &str, command: &str) -> Self {
        let text = format!("{name} {command}").to_lowercase();
        let has = |words: &[&str]| words.iter().any(|w| text.contains(w));
        if has(&["term", "kitty", "alacritty", "foot", "ghostty", "wezterm", "konsole", "ptyxis"]) {
            Self::Term
        } else if has(&["zen", "firefox", "chrom", "brave", "browser", "navegador", "vivaldi", "librewolf"]) {
            Self::Web
        } else if has(&["nautilus", "files", "archivos", "thunar", "dolphin", "nemo", "yazi"]) {
            Self::Files
        } else if has(&["telegram", "discord", "whatsapp", "slack", "signal", "teams"]) {
            Self::Chat
        } else {
            Self::Other
        }
    }
    fn app(self) -> App {
        match self {
            Self::Files => App::Files,
            Self::Web => App::Web,
            Self::Term => App::Term,
            Self::Chat => App::Chat,
            Self::Notes => App::Notes,
            _ => App::Other,
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Switch {
    Apps,
    Windows,
    Same,
    /// With nothing in the middle.
    Direct,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Shot {
    Bar,
    Region,
    Window,
    Screen,
    Record,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Level {
    Volume,
    Fine,
    Mute,
    Mic,
    Light,
    Keys,
    Play,
    Track,
}

// ---------------------------------------------------------------- time

/// When things happen, in ms.
#[derive(Clone, Debug, PartialEq)]
pub struct Script {
    /// What is done (`Combo::at`) and when.
    pub acts: Vec<(usize, u32)>,
    /// The modifiers are let go.
    pub up: u32,
    /// The key stays down until then (a drag).
    pub hold: bool,
    /// Nothing moves from here on.
    pub ms: u32,
    /// The moment that says it without moving.
    pub still: u32,
}

/// Between a key and the next one.
const BEAT: u32 = 130;
/// The end stays this long before it starts again.
pub const REST: u32 = 1100;
/// The end turns into the start.
pub const FADE: u32 = 200;

pub fn script(scene: Scene, way: &Way) -> Script {
    use Scene as S;
    let mods = way.mods.count_ones();
    let first = 260 + BEAT * mods;
    let mut has: Vec<usize> = way.keys.iter().map(|(at, _)| *at).filter(|at| *at != Way::ASIDE).collect();
    has.sort_unstable();
    let one = has.first().copied().unwrap_or(0);
    // There and back: right and then left, or whichever of them have a key.
    let both = || match has.as_slice() {
        [] => vec![0],
        [.., _] if has.contains(&1) && has.contains(&0) => vec![1, 0],
        [.., _] if has.contains(&3) && has.contains(&2) => vec![3, 2],
        _ => vec![one],
    };
    let each = |acts: Vec<usize>, gap: u32| acts.into_iter().enumerate().map(|(i, at)| (at, first + gap * i as u32)).collect::<Vec<_>>();
    let (acts, tail, still) = match scene {
        S::Go { to, .. } => {
            let at = usize::from(to) - 1;
            (vec![(if has.contains(&at) { at } else { one }, first)], 1000, 330)
        }
        S::Side { .. } => (each(both(), 1050), 750, 300),
        S::Apps if has.contains(&1) => {
            let mut acts = each(vec![1, 1], 800);
            if has.contains(&0) {
                acts.push((0, first + 1700));
            }
            (acts, 800, 1400)
        }
        S::Apps => (vec![(one, first)], 1100, 900),
        S::Spaces | S::Switch(Switch::Apps | Switch::Windows | Switch::Direct) => (each(vec![one, one], 480), 1500, 560),
        S::Switch(Switch::Same) => (vec![(one, first)], 1500, 360),
        S::Maximized | S::Tile | S::Float | S::Layout | S::Turn => (each(vec![one, one], 1100), 900, 900),
        S::Level(Level::Mute | Level::Mic | Level::Play) => (each(vec![one, one], 1150), 800, 700),
        S::Level(Level::Fine) => (each(both().into_iter().flat_map(|a| [a, a]).collect(), 420), 800, 700),
        S::Half | S::Monitor | S::Focus | S::Swap | S::Stretch | S::Level(_) | S::Zoom => (each(both(), 1050), 800, 700),
        S::Move { mouse: true } | S::Size { mouse: true } | S::Edge => (vec![(one, first + 250)], 2000, 900),
        S::Shot(Shot::Region | Shot::Bar) => (vec![(one, first)], 2700, 1250),
        S::Shot(Shot::Record) => (vec![(one, first)], 2500, 1500),
        S::Shot(Shot::Window) => (vec![(one, first)], 2200, 640),
        S::Shot(Shot::Screen) => (vec![(one, first)], 1700, 900),
        S::Wheel(_) | S::WheelTrack => (each(vec![one, one], 900).into_iter().map(|(a, t)| (a, t + 350)).collect(), 900, 700),
        S::Click(_) | S::TrayMiddle | S::Corner => (vec![(one, first + 350)], 1300, 900),
        S::Swipe { .. } => (vec![(one, first)], 1300, 420),
        S::Notch(_) | S::Settings | S::Overview | S::Menu => (vec![(one, first)], 1500, 1100),
        _ => (vec![(one, first)], 1400, 900),
    };
    let start = acts[0].1;
    let last = acts.last().map_or(start, |a| a.1);
    let hold = matches!(scene, S::Move { mouse: true } | S::Size { mouse: true } | S::Edge | S::TrayDrag);
    let up = match scene {
        S::Spaces | S::Switch(_) => last + 560,
        _ if hold => last + 1250,
        _ => last + 420,
    };
    Script { acts, up, hold, ms: last + tail, still: start + still }
}

/// Where you are in a list: the soft box, and the ghost at its start.
fn here(pen: &mut Pen, r: R) {
    let l = pen.look;
    pen.rect(r, 2.6, l.common);
    pen.rect(R(r.0 + 2.2, r.1 + r.3 / 2.0 - 2.2, 4.0, 4.4), 1.7, l.accent);
}

/// The buttons of the power menu or of the tools, in a row or in a column.
fn strip(pen: &mut Pen, r: R, kind: Kind, step: f32) {
    let l = pen.look;
    let (long, size) = (r.2.max(r.3), r.2.min(r.3));
    for i in 0..5 {
        let at = i as f32 * (long - size) / 4.0;
        let b = if r.2 > r.3 { R(r.0 + at, r.1, size, size) } else { R(r.0, r.1 + at, size, size) };
        let on = (1.0 - (step - i as f32).abs()).clamp(0.0, 1.0);
        pen.rect(b, size * 0.34, l.accent.mix(l.pane, on));
        let ink = l.on_accent.mix(if kind == Kind::Power { [l.hues[0], l.hues[3], l.hues[1], l.hues[2], l.red][i] } else { l.text2 }, on);
        let c = b.center();
        let s = size * 0.22;
        if kind == Kind::Tools {
            match i {
                0 => pen.ring(b.inset(size * 0.28), 1.0, 1.0, ink),
                1 => pen.dot(c, s, l.red),
                2 => pen.lines(b.inset(size * 0.28), ink, &[1.0, 0.7]),
                3 => pen.shape(&[(c.0, c.1 - s), (c.0 + s, c.1), (c.0, c.1 + s), (c.0 - s, c.1)], ink),
                _ => pen.circle(c, s, 1.0, ink),
            }
            continue;
        }
        match i {
            0 => pen.lock(c, s, 1.0, ink),
            1 => {
                pen.dot(c, s, ink);
                pen.dot((c.0 + s * 0.6, c.1 - s * 0.5), s * 0.9, l.accent.mix(l.pane, on));
            }
            2 => {
                pen.line(&[(c.0 - s, c.1), (c.0 + s, c.1)], 1.1, ink);
                pen.line(&[(c.0 + s * 0.3, c.1 - s * 0.7), (c.0 + s, c.1), (c.0 + s * 0.3, c.1 + s * 0.7)], 1.1, ink);
            }
            3 => {
                pen.arc(c, s, 0.0, 0.8, 1.1, ink);
                pen.dot((c.0 + s * 0.3, c.1 - s), 0.9, ink);
            }
            _ => {
                pen.arc(c, s, -0.16, 0.66, 1.1, ink);
                pen.line(&[(c.0, c.1 - s * 1.15), (c.0, c.1)], 1.1, ink);
            }
        }
    }
}

/// 0..=1, slow at both ends: `t` ms, from `at` for `ms`.
fn ease(t: f32, at: f32, ms: f32) -> f32 {
    let x = ((t - at) / ms).clamp(0.0, 1.0);
    if x < 0.5 { 4.0 * x * x * x } else { 1.0 - (2.0 - 2.0 * x).powi(3) / 2.0 }
}
/// The same, fast at first.
fn out(t: f32, at: f32, ms: f32) -> f32 {
    1.0 - (1.0 - ((t - at) / ms).clamp(0.0, 1.0)).powi(3)
}
/// Up and down again.
fn blink(t: f32, at: f32, ms: f32) -> f32 {
    let x = ((t - at) / ms).clamp(0.0, 1.0);
    (x * std::f32::consts::PI).sin()
}

impl Script {
    /// How sunk the modifier or the key at place `n` of `way` is.
    pub fn down(&self, way: &Way, modifier: bool, n: usize, t: u32) -> f32 {
        let t = t as f32;
        let let_go = 1.0 - out(t, self.up as f32, 140.0);
        if modifier {
            return out(t, 140.0 + (BEAT * n as u32) as f32, 110.0) * let_go;
        }
        let Some((at, _)) = way.keys.get(n) else { return 0.0 };
        self.acts
            .iter()
            .filter(|(a, _)| a == at)
            .map(|(_, ms)| {
                let on = out(t, *ms as f32 - 80.0, 90.0);
                on * if self.hold { let_go } else { 1.0 - out(t, *ms as f32 + 130.0, 160.0) }
            })
            .fold(0.0, f32::max)
    }
}

// ---------------------------------------------------------------- drawing

struct Film<'a> {
    pen: Pen,
    t: f32,
    s: &'a Script,
}

/// The picture of `scene` at `t` ms. `again`: it was going, and starts over
/// from its end. `r` device px round its corners.
pub fn film(scene: Scene, look: Look, s: &Script, t: u32, again: bool, (w, h): (u32, u32), r: f32) -> Option<Pixmap> {
    let shot = |t: u32| {
        let mut f = Film { pen: Pen::new(w, h, look)?, t: t.min(s.ms) as f32, s };
        f.draw(scene);
        Some(f.pen)
    };
    let mut pen = shot(t)?;
    if again && t < FADE {
        let old = shot(s.ms)?.picture();
        pen.over(&old, 1.0 - t as f32 / FADE as f32);
    }
    Some(pen.done(r))
}

/// What there is to draw at `t`, thing by thing: most of the time nothing
/// moves, and it doesn't have to be painted to know it.
fn told(scene: Scene, look: Look, s: &Script, t: u32, (w, h): (u32, u32)) -> Option<Vec<u64>> {
    let mut f = Film { pen: Pen::dry(w, h, look)?, t: t.min(s.ms) as f32, s };
    f.draw(scene);
    Some(f.pen.told())
}

/// What tells the `film` at `t` from another one.
pub fn mark(scene: Scene, look: Look, s: &Script, t: u32, again: bool, size: (u32, u32)) -> u64 {
    let fades = (again && t < FADE).then_some(t);
    super::gen((told(scene, look, s, t, size), fades, scene, look, &s.acts))
}

/// An example that goes, as it was last painted.
struct Kept {
    of: u64,
    told: Vec<u64>,
    /// Its picture up to the first thing that moved, and what is in it.
    under: Pixmap,
    has: Vec<u64>,
    /// The picture it starts over from, while it fades.
    end: Option<Pixmap>,
}
impl Kept {
    /// Paints over what `under` has what comes after it, and first in
    /// `under` what stays the same since the last picture.
    fn picture(&mut self, scene: Scene, look: Look, s: &Script, t: u32) -> Option<Pixmap> {
        let paint = |pm: Pixmap, only| {
            let mut f = Film { pen: Pen::on(pm, look, only), t: t.min(s.ms) as f32, s };
            f.draw(scene);
            f.pen.picture()
        };
        let new = told(scene, look, s, t, (self.under.width(), self.under.height()))?;
        if !new.starts_with(&self.has) {
            self.has.clear();
            self.under.data_mut().fill(0);
        }
        let stays = new.iter().zip(&self.told).take_while(|(a, b)| a == b).count();
        if stays > self.has.len() {
            let under = std::mem::replace(&mut self.under, Pixmap::new(1, 1)?);
            self.under = paint(under, self.has.len()..stays);
            self.has = new[..stays].to_vec();
        }
        self.told = new;
        Some(paint(self.under.clone(), self.has.len()..usize::MAX))
    }
}
thread_local! {
    /// The ones on screen: three at most beside each other.
    static KEPT: RefCell<Vec<Kept>> = const { RefCell::new(Vec::new()) };
}
const KEPT_MOST: usize = 4;

/// Nothing goes any more.
pub fn forget() {
    KEPT.take();
}

/// `film` for one that goes: from a picture to the next one, only what moves
/// and what is over it is painted.
pub fn going(scene: Scene, look: Look, s: &Script, t: u32, again: bool, size: (u32, u32), r: f32) -> Option<Pixmap> {
    let of = super::gen((scene, look, &s.acts, size));
    let i = KEPT.with_borrow(|all| all.iter().position(|k| k.of == of));
    let mut kept = match i {
        Some(i) => KEPT.with_borrow_mut(|all| all.remove(i)),
        None => Kept { of, told: Vec::new(), under: Pixmap::new(size.0, size.1)?, has: Vec::new(), end: None },
    };
    let fades = again && t < FADE;
    kept.end = if fades { kept.end.take().or_else(|| kept.picture(scene, look, s, s.ms)) } else { None };
    let mut pen = Pen::on(kept.picture(scene, look, s, t)?, look, 0..0);
    if let Some(end) = &kept.end {
        pen.over(end, 1.0 - t as f32 / FADE as f32);
    }
    KEPT.with_borrow_mut(|all| {
        all.push(kept);
        if all.len() > KEPT_MOST {
            all.remove(0);
        }
    });
    Some(pen.done(r))
}

const FULL: R = R(0.0, 0.0, W, H);

impl Film<'_> {
    /// When the first thing is done, a moment after the key.
    fn at(&self) -> f32 {
        self.s.acts[0].1 as f32 + 40.0
    }
    /// Where a thing that goes to a side and back is, from -1 to 1: `at` 0 and
    /// 2 are less, 1 and 3 more.
    fn side(&self, ms: f32) -> f32 {
        self.s.acts.iter().map(|(a, t)| ease(self.t, *t as f32 + 40.0, ms) * if a % 2 == 1 { 1.0 } else { -1.0 }).sum()
    }
    /// 0..=1: what one key turns on and off.
    fn toggle(&self, ms: f32) -> f32 {
        self.s.acts.iter().enumerate().map(|(i, (_, t))| ease(self.t, *t as f32 + 40.0, ms) * if i % 2 == 0 { 1.0 } else { -1.0 }).sum()
    }
    /// The keys are up and down, not to the sides.
    fn upright(&self) -> bool {
        self.s.acts[0].0 > 1
    }

    /// The windows of a workspace, `x` to a side. The last one is in front.
    fn set(&mut self, ws: usize, x: f32) {
        if x.abs() >= PAGE {
            return;
        }
        let w = self.pen.work();
        let one = |s: &mut Self, at: (f32, f32, f32, f32), app| s.pen.window(w.part(at.0, at.1, at.2, at.3).moved(x, 0.0), app, 0.0);
        match ws {
            0 => {
                one(self, (0.0, 0.0, 0.56, 1.0), App::Web);
                one(self, SECOND, App::Term);
            }
            1 => one(self, FIRST, App::Files),
            2 => one(self, FIRST, App::Chat),
            3 => one(self, FIRST, App::Notes),
            4 => one(self, FIRST, App::Other),
            _ => {}
        }
    }

    fn draw(&mut self, scene: Scene) {
        use Scene as S;
        match scene {
            S::Go { to, take } => {
                let to = usize::from(to.clamp(1, 5)) - 1;
                let from = if to == 0 { 2 } else { 0 };
                let p = ease(self.t, self.at(), 460.0);
                self.travel(from, to, p, take);
            }
            S::Side { take } => {
                let x = self.side(420.0);
                // Left first when that is the only one: from the second.
                let from = if x < 0.0 || self.s.acts[0].0 == 0 { 1 } else { 0 };
                if from == 1 { self.travel(1, 0, -x, take) } else { self.travel(0, 1, x, take) }
            }
            S::Swipe { up: false } => {
                let p = ease(self.t, self.at(), 700.0);
                self.travel(0, 1, p, false);
                self.fingers((W / 2.0 + 22.0 - 44.0 * p, H - 26.0), self.s.acts[0].1 as f32 - 200.0, self.at() + 760.0);
            }
            S::Swipe { up: true } => {
                let p = ease(self.t, self.at(), 700.0);
                self.overview(p, 0.0);
                self.fingers((W / 2.0, H - 18.0 - 30.0 * p), self.s.acts[0].1 as f32 - 200.0, self.at() + 760.0);
            }
            S::Overview => {
                let p = ease(self.t, self.at(), 420.0);
                self.overview(p, 0.0);
            }
            S::Corner => {
                let click = self.at();
                self.overview(ease(self.t, click, 420.0), 0.0);
                let l = self.pen.look;
                for i in 0..3 {
                    let r = out(self.t, click - 60.0 + 70.0 * i as f32, 520.0);
                    if r > 0.0 && r < 1.0 {
                        self.pen.circle((0.0, 0.0), 22.0 * r, 1.6, l.accent.alpha(1.0 - r));
                    }
                }
                let tip = self.reach((70.0, 52.0), (0.6, 0.6), click);
                self.pen.pointer(tip, 0.0);
            }
            S::Apps => {
                // Up once and it is the overview, twice and it is the apps.
                let one = self.s.acts.len() == 1;
                let x = self.side(420.0).abs() * if one { 2.0 } else { 1.0 };
                self.overview(x.min(1.0), (x - 1.0).max(0.0));
            }
            S::Spaces => self.spaces(),
            S::Notch(kind) => {
                self.desk(0.0, None);
                self.page(kind, out(self.t, self.at(), 420.0));
            }
            S::Settings => {
                self.desk(0.0, None);
                self.settings(out(self.t, self.at(), 260.0));
            }
            S::Turn => self.other_side(),
            S::Switch(kind) => self.switch(kind),
            S::Close | S::Minimize => self.leave(scene == S::Minimize),
            S::Maximize | S::Restore | S::Maximized | S::Full => {
                let p = if scene == S::Maximized { self.toggle(360.0) } else { ease(self.t, self.at(), 360.0) };
                let p = if scene == S::Restore { 1.0 - p } else { p };
                let w = self.pen.work();
                let (small, big) = (w.part(0.2, 0.16, 0.56, 0.64), if scene == S::Full { FULL } else { w });
                self.pen.wall();
                self.pen.window(small.to(big, p), App::Web, 0.0);
                self.pen.faded(if scene == S::Full { 1.0 - p } else { 1.0 }, |pen| pen.bar(0.0, None));
            }
            S::Half => {
                let x = self.side(360.0);
                let w = self.pen.work();
                let free = w.part(0.2, 0.16, 0.56, 0.64);
                self.pen.wall();
                let r = if x >= 0.0 { free.to(w.part(0.505, 0.0, 0.495, 1.0), x) } else { free.to(w.part(0.0, 0.0, 0.495, 1.0), -x) };
                // Straight from one side to the other.
                let r = match self.s.acts.as_slice() {
                    [_, (_, second)] if self.t > *second as f32 => {
                        let back = ease(self.t, *second as f32 + 40.0, 360.0);
                        w.part(0.505, 0.0, 0.495, 1.0).to(w.part(0.0, 0.0, 0.495, 1.0), back)
                    }
                    _ => r,
                };
                self.pen.window(r, App::Web, 0.0);
                self.pen.bar(0.0, None);
            }
            S::Monitor => self.monitors(),
            S::Menu => {
                self.pen.wall();
                let w = self.pen.work().part(0.14, 0.1, 0.72, 0.8);
                self.pen.window(w, App::Web, 0.0);
                self.pen.bar(0.0, None);
                let on = 1 + (ease(self.t, self.at() + 420.0, 160.0) + ease(self.t, self.at() + 780.0, 160.0)).round() as usize;
                self.menu((w.0 + 3.0, w.1 + 6.5), 5, on, out(self.t, self.at(), 180.0));
            }
            S::Move { mouse } => self.carry(mouse),
            S::Size { mouse } => self.grow(mouse),
            S::Dock { new } => self.dock(new),
            S::Tile | S::Focus | S::Swap | S::Stretch | S::Float => self.tiled(scene),
            S::Shot(shot) => self.shot(shot),
            S::Level(level) => self.level(level),
            S::Lock => {
                self.desk(0.0, None);
                let p = out(self.t, self.at(), 300.0);
                let l = self.pen.look;
                self.pen.rect(FULL, 0.0, l.bg.alpha(0.95 * p));
                self.pen.faded(p, |pen| {
                    pen.rect(R(W / 2.0 - 19.0, 20.0, 38.0, 5.0), 2.5, l.text);
                    pen.rect(R(W / 2.0 - 11.0, 28.0, 22.0, 2.4), 1.2, l.text3);
                });
                let shut = ease(self.t, self.at() + 260.0, 200.0);
                self.pen.faded(p, |pen| pen.lock((W / 2.0, 60.0), 13.0, shut, l.accent));
            }
            S::Logout => self.logout(),
            S::Layout => {
                self.desk(0.0, None);
                self.layout();
            }
            S::Open(kind) => {
                self.pen.wall();
                let w = self.pen.work();
                self.pen.window(w.part(0.0, 0.0, 0.56, 1.0), if kind == Kind::Web { App::Chat } else { App::Web }, 0.0);
                self.pen.bar(0.0, None);
                let at = self.at() + 60.0;
                self.arrive(w.part(0.3, 0.14, 0.64, 0.74), kind.app(), at);
            }
            S::Run => self.run(),
            S::Displays => self.displays(),
            S::Console => {
                self.desk(0.0, None);
                let l = self.pen.look;
                if self.t >= self.at() {
                    self.pen.rect(FULL, 0.0, Color::hex(0x07080a));
                    let n = (((self.t - self.at()) / 110.0) as usize).min(7);
                    for (i, w) in [0.34, 0.5, 0.0, 0.2, 0.42, 0.28, 0.12].iter().take(n).enumerate() {
                        self.pen.rect(R(10.0, 12.0 + 10.0 * i as f32, 130.0 * w, 2.6), 1.0, if i == 6 { l.hues[1] } else { Color::hex(0xb8bec9) });
                    }
                }
            }
            S::Zoom => {
                self.desk(0.0, None);
                let x = self.side(420.0);
                let one = self.s.acts[0].0 == 0 && self.s.acts.len() == 1 && self.s.acts[0].1 > 0;
                let p = if x < 0.0 { 1.0 + x } else if one { ease(self.t, self.at(), 420.0) } else { x };
                self.lens(p);
            }
            S::Wheel(Spot::Workspaces) => {
                let p = ease(self.t, self.at(), 420.0) + ease(self.t, self.s.acts[1].1 as f32 + 40.0, 420.0);
                let from = if p > 1.0 { 1 } else { 0 };
                self.travel(from, from + 1, p - from as f32, false);
                self.pen.bar(p, Some(Spot::Workspaces));
                self.roll(Spot::Workspaces);
            }
            S::Wheel(spot) => {
                self.desk(0.0, Some(spot));
                let v = 0.4 + 0.18 * self.acts_done(260.0);
                self.volume(v, 0.0, 1.0);
                self.roll(spot);
            }
            S::WheelTrack => {
                self.desk(0.0, Some(Spot::Notch));
                let x = self.acts_done(320.0);
                self.track(x, 0.0);
                self.roll(Spot::Notch);
            }
            S::Click(spot) => self.click(spot),
            S::TrayMiddle => {
                self.desk(0.0, Some(Spot::Tray));
                let w = self.pen.work();
                let at = self.at() + 80.0;
                self.arrive(w.part(0.34, 0.2, 0.56, 0.62), App::Chat, at);
                self.tap(Spot::Tray, self.at());
            }
            S::TrayDrag => self.tray_drag(),
            S::Edge => self.edge(),
            S::Some(group) => self.any(group),
        }
    }

    /// How many of the acts are done, each eased.
    fn acts_done(&self, ms: f32) -> f32 {
        self.s.acts.iter().map(|(_, t)| ease(self.t, *t as f32 + 40.0, ms)).sum()
    }

    /// One bar leaves by its side while the other comes in, and the windows
    /// take the room there is.
    fn other_side(&mut self) {
        let p = self.toggle(420.0);
        let (here, there) = (self.pen.look.bar, self.pen.look.other);
        let w = Pen::work_of(here).to(Pen::work_of(there), p);
        self.pen.wall();
        for (at, app) in [((0.0, 0.0, 0.56, 1.0), App::Web), (SECOND, App::Term)] {
            self.pen.window(w.part(at.0, at.1, at.2, at.3), app, 0.0);
        }
        for (bar, away) in [(here, p), (there, 1.0 - p)] {
            if away >= 1.0 {
                continue;
            }
            let by = match bar {
                BarPos::Left => (-12.0 * away, 0.0),
                BarPos::Right => (12.0 * away, 0.0),
                BarPos::Top => (0.0, -12.0 * away),
                BarPos::Bottom => (0.0, 12.0 * away),
            };
            self.pen.look.bar = bar;
            self.pen.moved(by, 1.0, (0.0, 0.0), |pen| pen.bar(0.0, None));
        }
        self.pen.look.bar = here;
    }

    /// The desktop as it is before anything.
    fn desk(&mut self, active: f32, lit: Option<Spot>) {
        self.pen.wall();
        self.set(active as usize, 0.0);
        self.pen.bar(active, lit);
    }

    // -------------------------------------------------------- workspaces

    /// `p` of the way from a workspace to another; `take`: the window in front
    /// stays on screen while the rest goes by.
    fn travel(&mut self, from: usize, to: usize, p: f32, take: bool) {
        let ahead = if to > from { 1.0 } else { -1.0 };
        self.pen.wall();
        let w = self.pen.work();
        let mine = w.part(SECOND.0, SECOND.1, SECOND.2, SECOND.3);
        if take {
            // Without it, what is left of its workspace.
            let left = if from == 0 { App::Web } else { [App::Web, App::Files, App::Chat, App::Notes, App::Other][from] };
            let stays = |x: f32| w.part(0.0, 0.0, 0.56, 1.0).moved(x, 0.0);
            self.pen.window(stays(-ahead * p * PAGE), left, 0.0);
            let there = [App::Web, App::Files, App::Chat, App::Notes, App::Other][to];
            self.pen.window(stays(ahead * (1.0 - p) * PAGE), there, 0.0);
            let lift = (p * std::f32::consts::PI).sin();
            self.pen.window(mine.scaled(1.0 + 0.07 * lift), App::Term, 1.0);
        } else {
            self.set(from, -ahead * p * PAGE);
            self.set(to, ahead * (1.0 - p) * PAGE);
        }
        self.pen.bar(from as f32 + (to as f32 - from as f32) * p, None);
    }

    /// The overview, `p` open, and the applications over it.
    fn overview(&mut self, p: f32, apps: f32) {
        let l = self.pen.look;
        self.pen.rect(FULL, 0.0, l.pane.mix(l.bg, 0.5));
        let open = R(29.0, 21.0, 102.0, 63.75);
        let small = R(62.0, 14.0, 36.0, 22.5);
        let r = FULL.to(open, p).to(small, apps);
        let k = r.2 / W;
        for i in [-1.0, 1.0] {
            self.pen.faded(p * (1.0 - apps), |pen| pen.wall_in(r.moved(i * (r.2 + 6.0), 0.0), 4.0 * p));
        }
        self.pen.wall_in(r, 4.0 * p);
        let w = self.pen.work();
        // Apart from each other, so all of them are seen.
        let spread = |a: (f32, f32, f32, f32), b: (f32, f32, f32, f32)| {
            let from = w.part(a.0, a.1, a.2, a.3);
            from.to(R(b.0, b.1, b.2, b.3), p)
        };
        for (r1, app) in [
            (spread((0.0, 0.0, 0.56, 1.0), (14.0, 14.0, 74.0, 72.0)), App::Web),
            (spread(SECOND, (98.0, 22.0, 48.0, 56.0)), App::Term),
        ] {
            self.pen.window(R(r.0 + r1.0 * k, r.1 + r1.1 * k, r1.2 * k, r1.3 * k), app, 0.0);
        }
        self.pen.faded(1.0 - p, |pen| pen.bar(0.0, None));
        self.pen.faded(p, |pen| {
            pen.rect(R(W / 2.0 - 22.0, 5.0, 44.0, 6.4), 3.2, l.common);
            pen.circle((W / 2.0 - 17.0, 8.0), 1.4, 0.7, l.text2);
        });
        for i in 0..18 {
            let (col, row) = ((i % 6) as f32, (i / 6) as f32);
            let q = (apps * 1.5 - 0.06 * (col + row)).clamp(0.0, 1.0);
            let (x, y) = (27.0 + col * 19.0, 46.0 + row * 16.0 + (1.0 - q) * 26.0);
            let c = l.hues[(i * 5 + i / 6) % 6];
            self.pen.faded(q, |pen| pen.rect(R(x, y, 11.0, 11.0), 3.2, c));
        }
    }

    fn spaces(&mut self) {
        let (first, second) = (self.at(), self.s.acts[1].1 as f32 + 40.0);
        let leave = self.s.up as f32;
        let p = ease(self.t, leave + 40.0, 420.0);
        self.travel(0, 2, p, false);
        let show = out(self.t, first, 180.0) * (1.0 - out(self.t, leave, 160.0));
        let on = ease(self.t, first + 90.0, 160.0) + ease(self.t, second, 200.0);
        let l = self.pen.look;
        let r = R(W / 2.0 - 65.5, 29.0, 131.0, 42.0);
        self.pen.faded(show, |pen| {
            pen.panel(r, 7.0);
            let box_of = |i: f32| R(r.0 + 3.5 + i * 41.5, r.1 + 3.5, 41.0, 35.0);
            pen.rect(box_of(on), 5.0, l.accent);
            for i in 0..3 {
                let b = box_of(i as f32);
                let c = R(b.0 + 2.5, b.1 + 2.5, 36.0, 22.5);
                pen.wall_in(c, 3.0);
                let sets: [&[(f32, f32, f32, f32, App)]; 3] =
                    [&[(0.05, 0.1, 0.5, 0.8, App::Web), (0.6, 0.1, 0.35, 0.8, App::Term)], &[(0.05, 0.1, 0.56, 0.8, App::Files)], &[(0.05, 0.1, 0.56, 0.8, App::Chat)]];
                for (x, y, w, h, app) in sets[i] {
                    pen.window(c.part(*x, *y, *w, *h), *app, 0.0);
                }
                // Its number and the applications in it.
                let near = (1.0 - (on - i as f32).abs()).clamp(0.0, 1.0);
                let left = b.0 + b.2 / 2.0 - (4.0 + 5.4 * sets[i].len() as f32) / 2.0;
                pen.dot((left + 1.2, b.1 + 30.0), 1.3, l.on_accent.mix(l.text2, near));
                for (n, (.., app)) in sets[i].iter().enumerate() {
                    let c = pen.hue(*app).mix(l.on_accent, 1.0 - 0.15 * near);
                    pen.rect(R(left + 5.0 + 5.4 * n as f32, b.1 + 28.0, 4.2, 4.2), 1.3, c);
                }
            }
        });
    }

    // -------------------------------------------------------- the notch

    fn page(&mut self, kind: Kind, p: f32) {
        let l = self.pen.look;
        // Something else a moment later, so it is alive.
        let then = ease(self.t, self.at() + 640.0, 220.0);
        let step = then + ease(self.t, self.at() + 1000.0, 220.0);
        let (w, h) = match kind {
            Kind::Launcher => (66.0, 58.0),
            Kind::Emoji => (68.0, 54.0),
            Kind::Tools => (86.0, 21.0),
            Kind::Power => (96.0, 22.0),
            Kind::Dash | Kind::Alerts | Kind::Wallpapers | Kind::Keys => (118.0, 66.0),
            Kind::Clipboard | Kind::Notes => (112.0, 58.0),
            _ => (92.0, 50.0),
        };
        let lit = |on: f32, off: Color| l.accent.mix(off, on);
        let near = |i: usize| (1.0 - (step - i as f32).abs()).clamp(0.0, 1.0);
        if self.pen.upright() {
            match kind {
                Kind::Dash | Kind::Alerts => return self.beside(kind, p, then, step),
                Kind::Power | Kind::Tools => return self.pen.column(68.0, p, |pen, r| strip(pen, r, kind, step)),
                _ => {}
            }
        }
        self.pen.notch(w, h, p, |pen, r| match kind {
            Kind::Launcher => {
                pen.rect(R(r.0, r.1, r.2, 9.0), 3.4, l.pane);
                pen.circle((r.0 + 5.0, r.1 + 4.2), 1.6, 0.8, l.text2);
                pen.line(&[(r.0 + 6.2, r.1 + 5.4), (r.0 + 7.4, r.1 + 6.6)], 0.8, l.text2);
                pen.rect(R(r.0 + 11.0, r.1 + 3.7, 15.0 * then, 1.8), 0.9, l.text);
                pen.rect(R(r.0, r.1 + 10.4, r.2, r.3 - 10.4), 3.4, l.pane);
                here(pen, R(r.0 + 1.2, r.1 + 11.6 + step * 9.5, r.2 - 2.4, 9.0));
                for i in 0..4 {
                    let y = r.1 + 11.6 + i as f32 * 9.5;
                    pen.rect(R(r.0 + 9.4, y + 1.5, 6.0, 6.0), 1.8, l.hues[(i + 2) % 6]);
                    pen.rect(R(r.0 + 18.6, y + 3.6, [22.0, 15.0, 26.0, 18.0][i], 1.9), 0.9, l.text.mix(l.text2, near(i)));
                }
            }
            Kind::Clipboard | Kind::Notes => {
                let list = R(r.0, r.1, r.2 * 0.38, r.3);
                pen.rect(R(list.0, list.1, list.2, 8.0), 3.0, l.pane);
                pen.rect(R(list.0, list.1 + 9.6, list.2, list.3 - 9.6), 3.0, l.pane);
                here(pen, R(list.0 + 1.0, list.1 + 10.6 + step * 9.0, list.2 - 2.0, 8.4));
                for i in 0..4 {
                    let y = list.1 + 10.6 + i as f32 * 9.0;
                    let ink = l.text.mix(l.text2, near(i));
                    if kind == Kind::Clipboard {
                        pen.rect(R(list.0 + 8.8, y + 2.2, 4.0, 4.0), 1.0, l.hues[i]);
                    }
                    let x = if kind == Kind::Clipboard { 15.0 } else { 9.0 };
                    pen.rect(R(list.0 + x, y + 3.3, [18.0, 13.0, 20.0, 15.0][i], 1.8), 0.9, ink);
                }
                let side = R(r.0 + r.2 * 0.43, r.1, r.2 * 0.57, r.3);
                match (kind, step.round() as usize) {
                    // A text, a picture, and a color.
                    (Kind::Clipboard, 1) => {
                        let c = [l.hues[0], l.hues[2]];
                        pen.rect(side, 3.0, c[0].mix(l.pane, 0.4));
                        pen.dot((side.0 + side.2 * 0.72, side.1 + 13.0), 5.0, l.hues[5]);
                        pen.shape(&[(side.0 + 6.0, side.1 + side.3 - 4.0), (side.0 + 22.0, side.1 + 18.0), (side.0 + 36.0, side.1 + side.3 - 4.0)], c[1]);
                        pen.shape(&[(side.0 + 26.0, side.1 + side.3 - 4.0), (side.0 + 40.0, side.1 + 27.0), (side.0 + 53.0, side.1 + side.3 - 4.0)], c[1].mix(l.pane, 0.7));
                    }
                    (Kind::Clipboard, 2) => pen.rect(side, 3.0, l.hues[2]),
                    _ => {
                        pen.rect(side, 3.0, l.pane);
                        if kind == Kind::Notes {
                            pen.rect(R(side.0 + 5.0, side.1 + 5.0, 24.0, 2.6), 1.2, l.text);
                        }
                        let widths: &[f32] = &[1.0, 0.8, 0.92, 0.6, 0.86, 0.7, 0.4];
                        pen.lines(R(side.0 + 5.0, side.1 + 12.0, side.2 - 10.0, side.3 - 15.0), l.text3, widths);
                    }
                }
            }
            Kind::Emoji => {
                pen.rect(R(r.0, r.1, r.2, 8.0), 3.0, l.pane);
                let now = R(r.0 + step * 10.0, r.1 + 11.0, 10.0, 10.0);
                pen.rect(now, 3.0, l.common);
                pen.rect(R(now.0 + 6.8, now.1 + 6.6, 3.0, 3.2), 1.3, l.accent);
                for i in 0..18 {
                    let c = (r.0 + 5.0 + (i % 6) as f32 * 10.0, r.1 + 16.0 + (i / 6) as f32 * 11.0);
                    pen.dot(c, 3.4, l.hues[5].mix(l.hues[2], 1.0 - 0.18 * (i % 3) as f32));
                    let ink = Color::hex(0x3a2a00);
                    pen.dot((c.0 - 1.2, c.1 - 0.8), 0.5, ink);
                    pen.dot((c.0 + 1.2, c.1 - 0.8), 0.5, ink);
                    let smile = [(0.08, 0.42), (0.0, 0.5), (0.14, 0.36)][i % 3];
                    pen.arc((c.0, c.1 + 0.2), 1.7, smile.0, smile.1, 0.6, ink);
                }
            }
            Kind::Dash | Kind::Alerts => {
                for i in 0..4 {
                    let b = R(r.0, r.1 + i as f32 * 11.0, 9.0, 9.0);
                    pen.rect(b, 3.0, if i == 0 { l.accent } else { l.pane });
                }
                let x = r.0 + 14.0;
                pen.rect(R(x, r.1, 28.0, r.3), 3.4, l.pane);
                pen.circle((x + 14.0, r.1 + 17.0), 9.0, 1.6, l.line);
                pen.arc((x + 14.0, r.1 + 17.0), 9.0, -0.25, -0.25 + 0.3 + 0.3 * step, 1.6, l.hues[4]);
                pen.dot((x + 14.0, r.1 + 17.0), 6.0, l.hues[3]);
                pen.rect(R(x + 6.0, r.1 + 34.0, 16.0, 2.0), 1.0, l.text);
                pen.rect(R(x + 9.0, r.1 + 39.0, 10.0, 1.6), 0.8, l.text3);
                for i in 0..4 {
                    let b = R(x + 31.0 + (i % 2) as f32 * 14.0, r.1 + (i / 2) as f32 * 14.0, 12.4, 12.4);
                    let on = if i == 2 && kind == Kind::Dash { then } else { f32::from(u8::from(i == 0)) };
                    pen.rect(b, 3.6, lit(on, l.common));
                }
                pen.rect(R(x + 31.0, r.1 + 29.0, 26.4, r.3 - 29.0), 3.4, l.pane);
                for i in 0..12 {
                    let c = (x + 35.0 + (i % 4) as f32 * 6.0, r.1 + 35.0 + (i / 4) as f32 * 6.6);
                    pen.dot(c, 1.3, if i == 6 { l.accent } else { l.text3 });
                }
                // The notifications: the one that matters comes in.
                let (nx, nw) = (x + 60.4, r.0 + r.2 - x - 60.4);
                for i in 0..3 {
                    let q = if kind == Kind::Alerts { out(self.t, self.s.acts[0].1 as f32 + 380.0 + 130.0 * i as f32, 280.0) } else { 1.0 };
                    let b = R(nx + (1.0 - q) * 18.0, r.1 + i as f32 * 19.6, nw, 18.0);
                    pen.faded(q, |pen| {
                        let on = kind == Kind::Alerts;
                        pen.rect(b, 3.4, if on { l.accent.mix(l.pane, 0.2) } else { l.pane });
                        pen.dot((b.0 + 5.4, b.1 + 6.0), 2.4, l.hues[[1, 3, 0][i]]);
                        pen.lines(R(b.0 + 10.0, b.1 + 4.6, b.2 - 13.0, 12.0), if on { l.text2 } else { l.text3 }, &[0.8, 1.0, 0.6]);
                    });
                }
            }
            Kind::Wallpapers => {
                for i in 0..6 {
                    let b = R(r.0 + (i % 3) as f32 * 37.3, r.1 + (i / 3) as f32 * 30.0, 35.3, 28.0);
                    let c = [l.hues[0], l.hues[2], l.hues[3], l.hues[1], l.hues[4], l.hues[5]][i];
                    pen.rect(b, 3.0, c.mix(l.bg, 0.45));
                    pen.inside(b, 3.0, |pen| {
                        pen.dot((b.0 + 25.0, b.1 + 9.0), 4.0, c.mix(l.win, 0.6));
                        pen.shape(&[(b.0 - 2.0, b.1 + 29.0), (b.0 + 13.0, b.1 + 12.0), (b.0 + 30.0, b.1 + 29.0)], c);
                    });
                    let on = near(i);
                    if on > 0.0 {
                        pen.faded(on, |pen| pen.ring(b.inset(0.6), 2.8, 1.6, l.accent));
                    }
                }
            }
            Kind::Keys => {
                pen.rect(R(r.0, r.1, r.2 * 0.56, 8.0), 3.0, l.pane);
                for i in 0..8 {
                    let (x, y) = (r.0 + (i % 2) as f32 * 32.0, r.1 + 12.0 + (i / 2) as f32 * 11.4);
                    pen.rect(R(x, y + 3.2, 10.0, 1.7), 0.8, l.text3);
                    let on = f32::from(u8::from(i == step.round() as usize * 2));
                    for j in 0..2 {
                        let b = R(x + 13.0 + j as f32 * 8.0, y, 7.0, 7.4);
                        pen.rect(b.moved(0.0, 1.0), 1.8, l.line);
                        pen.rect(b, 1.8, lit(on, l.common));
                    }
                }
                let side = R(r.0 + r.2 * 0.6, r.1, r.2 * 0.4, r.3 * 0.62);
                pen.wall_in(side, 3.0);
                pen.window(side.part(0.12, 0.16, 0.44 + 0.3 * then, 0.66), App::Web, 0.0);
                pen.rect(side.part(0.0, 1.1, 1.0, 0.51), 3.0, l.pane);
            }
            Kind::Power | Kind::Tools => strip(pen, r, kind, step),
            // Any page: two boxes over a list, with something picked in it.
            _ => {
                for i in 0..2 {
                    let b = r.part(0.52 * i as f32, 0.0, 0.48, 0.42);
                    pen.rect(b, 3.4, l.pane);
                    pen.dot((b.0 + 7.0, b.1 + b.3 / 2.0), 3.4, l.hues[3 * i]);
                    pen.lines(R(b.0 + 14.0, b.1 + b.3 / 2.0 - 3.0, b.2 - 18.0, 8.0), l.text3, &[1.0, 0.6]);
                }
                here(pen, R(r.0, r.1 + r.3 * 0.5 + step * 7.4, r.2, 7.0));
                for i in 0..3 {
                    let y = r.1 + r.3 * 0.5 + i as f32 * 7.4;
                    pen.rect(R(r.0 + 9.0, y + 2.6, [34.0, 24.0, 40.0][i], 1.8), 0.9, l.text.mix(l.text2, near(i)));
                }
            }
        });
    }

    /// The dashboard beside a side bar.
    fn beside(&mut self, kind: Kind, p: f32, then: f32, step: f32) {
        let l = self.pen.look;
        let (now, at) = (self.t, self.at());
        let alerts = kind == Kind::Alerts;
        self.pen.beside(p, |pen, r| {
            for i in 0..5 {
                let x = if i == 4 { r.0 + r.2 - 7.0 } else { r.0 + i as f32 * 8.6 };
                pen.rect(R(x, r.1, 7.0, 7.0), 2.4, if i == 0 { l.accent } else { l.pane });
            }
            for i in 0..4 {
                let on = if i == 2 && !alerts { then } else { f32::from(u8::from(i == 0)) };
                pen.rect(R(r.0 + i as f32 * 12.2, r.1 + 10.0, 11.4, 9.0), 2.8, l.accent.mix(l.common, on));
            }
            let play = R(r.0, r.1 + 22.0, r.2, 20.0);
            pen.rect(play, 3.4, l.pane);
            pen.circle((play.0 + 11.0, play.1 + 10.0), 7.4, 1.4, l.line);
            pen.arc((play.0 + 11.0, play.1 + 10.0), 7.4, -0.25, 0.05 + 0.3 * step, 1.4, l.hues[4]);
            pen.dot((play.0 + 11.0, play.1 + 10.0), 5.0, l.hues[3]);
            pen.rect(R(play.0 + 23.0, play.1 + 6.0, 18.0, 2.2), 1.1, l.text);
            pen.rect(R(play.0 + 23.0, play.1 + 11.4, 12.0, 1.7), 0.8, l.text3);
            let y = r.1 + 45.0;
            let month = R(r.0, y, 23.0, r.1 + r.3 - y);
            pen.rect(month, 3.4, l.pane);
            pen.rect(R(month.0 + 3.4, month.1 + 3.4, 11.0, 1.8), 0.9, l.text2);
            for i in 0..16 {
                let c = (month.0 + 4.6 + (i % 4) as f32 * 4.6, month.1 + 10.4 + (i / 4) as f32 * 5.6);
                pen.dot(c, 1.1, if i == 9 { l.accent } else { l.text3 });
            }
            // The notifications: the one that matters comes in.
            for i in 0..3 {
                let q = if alerts { out(now, at + 380.0 + 130.0 * i as f32, 280.0) } else { 1.0 };
                let b = R(r.0 + 25.0 + (1.0 - q) * 10.0, y + i as f32 * 11.4, 23.0, 10.2);
                pen.faded(q, |pen| {
                    pen.rect(b, 2.8, if alerts { l.accent.mix(l.pane, 0.2) } else { l.pane });
                    pen.dot((b.0 + 4.2, b.1 + 5.1), 1.9, l.hues[[1, 3, 0][i]]);
                    pen.lines(R(b.0 + 8.4, b.1 + 2.6, b.2 - 11.0, 6.0), if alerts { l.text2 } else { l.text3 }, &[1.0, 0.7]);
                });
            }
        });
    }

    fn settings(&mut self, p: f32) {
        if p <= 0.0 {
            return;
        }
        let l = self.pen.look;
        let then = ease(self.t, self.at() + 640.0, 220.0);
        let r = R(28.0, 15.0, 104.0, 72.0);
        self.pen.faded(p, |pen| {
            pen.moved((0.0, (1.0 - p) * 5.0), 0.94 + 0.06 * p, r.center(), |pen| {
                pen.panel(r, 5.0);
                pen.rect(R(r.0 + 3.0, r.1 + 3.0, 28.0, r.3 - 6.0), 3.4, l.pane);
                for i in 0..6 {
                    let y = r.1 + 6.0 + i as f32 * 10.0;
                    if i == 1 {
                        pen.rect(R(r.0 + 5.0, y, 24.0, 8.0), 2.8, l.accent);
                    }
                    let ink = if i == 1 { l.on_accent } else { l.text3 };
                    pen.dot((r.0 + 9.4, y + 4.0), 1.5, ink);
                    pen.rect(R(r.0 + 13.4, y + 3.2, [11.0, 9.0, 12.0, 8.0, 11.0, 7.0][i], 1.7), 0.8, ink);
                }
                for i in 0..4 {
                    let b = R(r.0 + 35.0, r.1 + 4.0 + i as f32 * 16.4, 65.0, 14.4);
                    pen.rect(b, 3.4, l.pane);
                    pen.rect(R(b.0 + 5.0, b.1 + 6.2, [22.0, 28.0, 18.0, 25.0][i], 2.0), 1.0, l.text2);
                    let on = [1.0, then, 0.0, 1.0][i];
                    let s = R(b.0 + b.2 - 16.0, b.1 + 4.0, 11.0, 6.4);
                    pen.rect(s, 3.2, l.accent.mix(l.line, on));
                    pen.dot((s.0 + 3.2 + on * 4.6, s.1 + 3.2), 2.1, l.on_accent.mix(l.text2, on));
                }
            });
        });
    }

    // -------------------------------------------------------- windows

    /// A window that opens.
    fn arrive(&mut self, r: R, app: App, at: f32) {
        let p = out(self.t, at, 260.0);
        self.pen.faded(p, |pen| pen.window(r.scaled(0.9 + 0.1 * p), app, 0.0));
    }

    fn switch(&mut self, kind: Switch) {
        let apps = if kind == Switch::Same { [App::Web, App::Web, App::Term] } else { [App::Web, App::Term, App::Files] };
        let taps: Vec<f32> = self.s.acts.iter().map(|a| a.1 as f32 + 40.0).collect();
        let leave = self.s.up as f32;
        let chosen = taps.len();
        let on: f32 = taps.iter().map(|at| ease(self.t, *at + if *at == taps[0] { 80.0 } else { 0.0 }, 170.0)).sum();
        let w = self.pen.work();
        let place = |i: usize| w.part([0.0, 0.2, 0.4][i], [0.0, 0.14, 0.28][i], 0.6, 0.72);
        self.pen.wall();
        // Which one is in front, from the back.
        let front = if kind == Switch::Direct { on.round() as usize } else if self.t >= leave { chosen } else { 0 };
        let since = if kind == Switch::Direct { taps[(front.max(1) - 1).min(taps.len() - 1)] } else { leave };
        let mut order: Vec<usize> = (0..3).rev().filter(|i| *i != front).collect();
        order.push(front);
        for i in order {
            let up = i == front && front > 0;
            let s = if up { 1.0 + 0.05 * blink(self.t, since, 260.0) } else { 1.0 };
            let (r, app) = (place(i).scaled(s), apps[i]);
            // The other window of the same application has something else.
            let ring = if up { 1.0 } else { 0.0 };
            self.pen.window(r, app, ring);
            if kind == Switch::Same && i == 1 {
                let l = self.pen.look;
                self.pen.rect(R(r.0 + 2.0, r.1 + 7.4, r.2 - 4.0, (r.3 - 9.4) * 0.42), 1.6, l.hues[4].mix(l.win, 0.5));
            }
        }
        self.pen.bar(0.0, None);
        if kind == Switch::Direct {
            return;
        }
        let l = self.pen.look;
        let show = out(self.t, taps[0], 150.0) * (1.0 - out(self.t, leave, 150.0));
        self.pen.faded(show, |pen| {
            if kind == Switch::Apps {
                let r = R(W / 2.0 - 36.0, 38.0, 72.0, 26.0);
                pen.panel(r, 6.0);
                let cell = |i: f32| R(r.0 + 4.0 + i * 22.0, r.1 + 3.0, 20.0, 20.0);
                pen.rect(cell(on), 4.6, l.accent);
                for (i, app) in apps.iter().enumerate() {
                    let c = pen.hue(*app);
                    pen.rect(cell(i as f32).inset(4.0), 3.4, c.mix(l.win, 0.85));
                    pen.ring(cell(i as f32).inset(4.0), 3.4, 0.8, l.win);
                }
                return;
            }
            let n = if kind == Switch::Same { 2 } else { 3 };
            let wide = 8.0 + n as f32 * 35.0;
            let r = R(W / 2.0 - wide / 2.0, 35.0, wide, 32.0);
            pen.panel(r, 6.0);
            let cell = |i: f32| R(r.0 + 5.0 + i * 35.0, r.1 + 4.0, 33.0, 24.0);
            pen.rect(cell(on), 3.8, l.accent);
            for (i, app) in apps.iter().take(n).enumerate() {
                let c = cell(i as f32).inset(2.6);
                pen.window(c, *app, 0.0);
                if kind == Switch::Same && i == 1 {
                    pen.rect(R(c.0 + 2.0, c.1 + 7.4, c.2 - 4.0, (c.3 - 9.4) * 0.42), 1.0, l.hues[4].mix(l.win, 0.5));
                }
            }
        });
    }

    fn leave(&mut self, minimize: bool) {
        let p = ease(self.t, self.at(), if minimize { 480.0 } else { 240.0 });
        self.pen.wall();
        let w = self.pen.work();
        let r = w.part(0.3, 0.1, 0.62, 0.7);
        if minimize {
            let back = w.part(0.0, 0.0, 0.5, 0.8);
            self.pen.window(back, App::Web, 0.0);
            let up = blink(self.t, self.at() + 380.0, 420.0);
            let icon = self.pen.dock(1, up);
            if p < 1.0 {
                self.pen.faded(1.0 - (p - 0.7).max(0.0) / 0.3, |pen| pen.window(r.to(icon, p), App::Term, 0.0));
            }
        } else {
            self.pen.window(w.part(0.0, 0.0, 0.5, 0.8), App::Web, 0.0);
            self.pen.dock(9, 0.0);
            self.pen.faded(1.0 - p, |pen| pen.window(r.scaled(1.0 - 0.14 * p), App::Term, 0.0));
        }
        self.pen.bar(0.0, None);
    }

    fn monitors(&mut self) {
        let x = self.side(520.0);
        let l = self.pen.look;
        self.pen.rect(FULL, 0.0, l.pane);
        let up = self.upright();
        let screens = if up { [R(46.0, 4.0, 68.0, 42.5), R(46.0, 53.0, 68.0, 42.5)] } else { [R(5.0, 22.0, 72.0, 45.0), R(83.0, 22.0, 72.0, 45.0)] };
        for s in screens {
            self.pen.rect(s.inset(-1.6), 4.0, l.text3);
            self.pen.wall_in(s, 2.6);
            if !up {
                self.pen.rect(R(s.0 + s.2 / 2.0 - 5.0, s.1 + s.3 + 1.6, 10.0, 7.0), 0.0, l.text3);
                self.pen.rect(R(s.0 + s.2 / 2.0 - 12.0, s.1 + s.3 + 7.6, 24.0, 2.4), 1.2, l.text3);
            }
        }
        // It starts on the one it leaves.
        let first = if self.s.acts[0].0 % 2 == 1 { 0.0 } else { 1.0 };
        let p = (first + x).clamp(0.0, 1.0);
        let r = |s: R| s.part(0.16, 0.16, 0.62, 0.68);
        self.pen.window(r(screens[0]).to(r(screens[1]), p), App::Web, 0.0);
    }

    fn menu(&mut self, (x, y): (f32, f32), n: usize, on: usize, p: f32) {
        let l = self.pen.look;
        self.pen.faded(p, |pen| {
            let r = R(x, y - (1.0 - p) * 3.0, 42.0, 5.0 + n as f32 * 7.4);
            pen.panel(r, 3.6);
            for i in 0..n {
                let b = R(r.0 + 2.0, r.1 + 2.4 + i as f32 * 7.4, r.2 - 4.0, 7.0);
                if i == on {
                    pen.rect(b, 2.4, l.accent);
                }
                let ink = if i == on { l.on_accent } else { l.text2 };
                pen.dot((b.0 + 4.4, b.1 + 3.5), 1.2, ink);
                pen.rect(R(b.0 + 9.0, b.1 + 2.6, [16.0, 22.0, 13.0, 19.0, 15.0][i % 5], 1.8), 0.9, ink);
            }
        });
    }

    /// The four arrows of a window moved with the keyboard.
    fn cross(&mut self, (x, y): (f32, f32), on: f32) {
        let l = self.pen.look;
        self.pen.faded(on, |pen| {
            pen.dot((x, y), 9.0, l.accent);
            for (dx, dy) in [(1.0, 0.0), (-1.0, 0.0), (0.0, 1.0), (0.0, -1.0)] {
                let tip = (x + dx * 6.4, y + dy * 6.4);
                let (sx, sy) = (dy, dx);
                pen.line(&[(tip.0 - dx * 2.4 + sx * 2.2, tip.1 - dy * 2.4 + sy * 2.2), tip, (tip.0 - dx * 2.4 - sx * 2.2, tip.1 - dy * 2.4 - sy * 2.2)], 1.2, l.on_accent);
                pen.line(&[(x + dx * 1.6, y + dy * 1.6), tip], 1.2, l.on_accent);
            }
        });
    }

    fn carry(&mut self, mouse: bool) {
        self.pen.wall();
        let w = self.pen.work();
        let at = self.s.acts[0].1 as f32;
        let p = ease(self.t, at + 160.0, 480.0) + ease(self.t, at + 760.0, 480.0);
        let (a, b, c) = (w.part(0.04, 0.08, 0.5, 0.6), w.part(0.46, 0.06, 0.5, 0.6), w.part(0.36, 0.36, 0.5, 0.6));
        let r = if p < 1.0 { a.to(b, p) } else { b.to(c, p - 1.0) };
        self.pen.window(r, App::Web, 0.0);
        self.pen.bar(0.0, None);
        let hold = out(self.t, at - 60.0, 120.0) * (1.0 - out(self.t, self.s.up as f32, 160.0));
        if mouse {
            let grip = r.part(0.42, 0.46, 0.0, 0.0);
            let tip = self.reach((w.0 + w.2 * 0.8, w.1 + w.3 * 0.86), (grip.0, grip.1), at - 60.0);
            self.pen.pointer(if self.t >= at - 60.0 { (grip.0, grip.1) } else { tip }, 0.55 * hold);
        } else {
            let on = out(self.t, at + 40.0, 160.0) * (1.0 - out(self.t, at + 1260.0, 160.0));
            self.cross(r.center(), on);
        }
    }

    fn grow(&mut self, mouse: bool) {
        self.pen.wall();
        let w = self.pen.work();
        let at = self.s.acts[0].1 as f32;
        let p = ease(self.t, at + 160.0, 520.0) - 0.45 * ease(self.t, at + 800.0, 420.0);
        let r = w.part(0.08, 0.1, 0.42, 0.44).to(w.part(0.08, 0.1, 0.86, 0.84), p);
        self.pen.window(r, App::Web, 0.0);
        self.pen.bar(0.0, None);
        let hold = out(self.t, at - 60.0, 120.0) * (1.0 - out(self.t, self.s.up as f32, 160.0));
        let grip = r.part(0.9, 0.88, 0.0, 0.0);
        if mouse {
            let tip = self.reach((w.0 + w.2 * 0.8, w.1 + w.3 * 0.86), (grip.0, grip.1), at - 60.0);
            self.pen.pointer(if self.t >= at - 60.0 { (grip.0, grip.1) } else { tip }, 0.55 * hold);
        } else {
            let on = out(self.t, at + 40.0, 160.0) * (1.0 - out(self.t, at + 1240.0, 160.0));
            self.cross((r.0 + r.2, r.1 + r.3), on);
        }
    }

    fn dock(&mut self, new: bool) {
        self.pen.wall();
        let w = self.pen.work();
        let at = self.at();
        self.pen.window(w.part(0.0, 0.0, 0.52, 0.78), App::Web, 0.0);
        if new {
            self.pen.window(w.part(0.3, 0.06, 0.52, 0.66), App::Files, 0.0);
        }
        self.arrive(if new { w.part(0.42, 0.2, 0.52, 0.62) } else { w.part(0.34, 0.1, 0.56, 0.7) }, App::Files, at + 160.0);
        self.pen.dock(2, blink(self.t, at, 420.0));
        self.pen.bar(0.0, None);
    }

    fn tiled(&mut self, scene: Scene) {
        self.pen.wall();
        let w = self.pen.work();
        const GAP: f32 = 0.02;
        let half = 0.5 - GAP / 2.0;
        let slots = |cut: f32, low: f32| {
            [
                w.part(0.0, 0.0, cut - GAP / 2.0, 1.0),
                w.part(cut + GAP / 2.0, 0.0, 1.0 - cut - GAP / 2.0, low - GAP),
                w.part(cut + GAP / 2.0, low + GAP, 1.0 - cut - GAP / 2.0, 1.0 - low - GAP),
            ]
        };
        let _ = half;
        let s = slots(0.5, 0.5);
        let apps = [App::Web, App::Term, App::Files];
        let up = self.upright();
        match scene {
            Scene::Focus => {
                // To the right and back; or down and up on the right half.
                let x = self.side(200.0);
                let (a, b) = if up { (1, 2) } else { (0, 1) };
                let start = if self.s.acts[0].0 % 2 == 1 { 0.0 } else { 1.0 };
                let p = (start + x).clamp(0.0, 1.0);
                for i in 0..3 {
                    self.pen.window(s[i], apps[i], 0.0);
                }
                let l = self.pen.look;
                self.pen.ring(s[a].to(s[b], p), 2.6, 1.6, l.accent);
            }
            Scene::Swap => {
                let x = self.side(420.0);
                let (a, b) = if up { (1, 2) } else { (0, 1) };
                let start = if self.s.acts[0].0 % 2 == 1 { 0.0 } else { 1.0 };
                let p = (start + x).clamp(0.0, 1.0);
                self.pen.window(s[3 - a - b], apps[3 - a - b], 0.0);
                self.pen.window(s[b].to(s[a], p), apps[b], 0.0);
                self.pen.window(s[a].to(s[b], p), apps[a], 1.0);
            }
            Scene::Stretch => {
                let x = self.side(360.0) * 0.17;
                let s = if up { slots(0.5, 0.5 + x) } else { slots(0.5 + x, 0.5) };
                for i in 0..3 {
                    self.pen.window(s[i], apps[i], f32::from(u8::from(i == usize::from(up))));
                }
            }
            _ => {
                let p = self.toggle(460.0);
                // Loose windows; the last one is the one that floats.
                let loose = [w.part(0.03, 0.04, 0.56, 0.62), w.part(0.36, 0.1, 0.58, 0.56), w.part(0.2, 0.36, 0.52, 0.6)];
                if scene == Scene::Tile {
                    for i in 0..3 {
                        self.pen.window(loose[i].to(s[i], p), apps[i], 0.0);
                    }
                } else {
                    // The other two take its place.
                    let two = [w.part(0.0, 0.0, 0.49, 1.0), w.part(0.51, 0.0, 0.49, 1.0)];
                    self.pen.window(s[0].to(two[0], p), apps[0], 0.0);
                    self.pen.window(s[2].to(two[1], p), apps[2], 0.0);
                    self.pen.window(s[1].to(w.part(0.26, 0.22, 0.5, 0.56), p), apps[1], 1.0);
                }
            }
        }
        self.pen.bar(0.0, None);
    }

    // -------------------------------------------------------- the pointer

    /// The pointer on its way: there at `at`.
    fn reach(&self, from: (f32, f32), to: (f32, f32), at: f32) -> (f32, f32) {
        let p = ease(self.t, at - 420.0, 400.0);
        (from.0 + (to.0 - from.0) * p, from.1 + (to.1 - from.1) * p)
    }
    fn tap(&mut self, spot: Spot, at: f32) {
        let to = self.pen.spot(spot);
        let tip = self.reach((W * 0.56, H * 0.62), to, at - 40.0);
        let press = out(self.t, at - 40.0, 420.0);
        self.pen.pointer(tip, if press < 1.0 { press } else { 0.0 });
    }
    /// The pointer on a part of the bar with the wheel turning.
    fn roll(&mut self, spot: Spot) {
        let to = self.pen.spot(spot);
        let tip = self.reach((W * 0.56, H * 0.62), to, self.at() - 60.0);
        self.pen.pointer(tip, 0.0);
        let l = self.pen.look;
        let moving: f32 = self.s.acts.iter().map(|(_, t)| blink(self.t, *t as f32 - 40.0, 420.0)).fold(0.0, f32::max);
        // The wheel beside it, turning.
        let (x, y) = (tip.0.clamp(6.0, W - 26.0) + 13.0, (tip.1 + 4.0).clamp(6.0, H - 24.0));
        let here = ease(self.t, self.at() - 160.0, 160.0);
        self.pen.faded(here, |pen| {
            pen.panel(R(x, y, 10.0, 17.0), 5.0);
            let c = l.accent.mix(l.text3, 0.35 + 0.65 * moving);
            for i in [-1.0, 1.0] {
                let (cx, cy) = (x + 5.0, y + 8.5 + i * (3.4 + 1.2 * moving));
                pen.line(&[(cx - 1.8, cy - i * 1.6), (cx, cy), (cx + 1.8, cy - i * 1.6)], 1.2, c);
            }
        });
    }
    fn fingers(&mut self, (x, y): (f32, f32), from: f32, to: f32) {
        let l = self.pen.look;
        let on = out(self.t, from, 160.0) * (1.0 - out(self.t, to, 200.0));
        self.pen.faded(on, |pen| {
            for i in [-1.0, 0.0, 1.0] {
                let c = (x + i * 9.0, y - if i == 0.0 { 3.0 } else { 0.0 });
                pen.dot(c, 4.2, l.accent.alpha(0.35));
                pen.dot(c, 2.6, l.accent);
            }
        });
    }

    fn click(&mut self, spot: Spot) {
        let at = self.at();
        let l = self.pen.look;
        match spot {
            Spot::Notch => {
                self.desk(0.0, Some(Spot::Notch));
                self.page(Kind::Dash, out(self.t, at + 60.0, 420.0));
                self.tap(spot, at);
            }
            Spot::Bell => {
                self.desk(0.0, Some(Spot::Bell));
                let off = ease(self.t, at + 60.0, 260.0);
                let r = R(W / 2.0 - 17.0, H / 2.0 - 17.0, 34.0, 34.0);
                self.pen.panel(r, 9.0);
                self.pen.bell(r.center(), 9.0, off, l.accent.mix(l.text3, 1.0 - off));
                self.tap(spot, at);
            }
            Spot::App => {
                self.desk(0.0, None);
                let p = out(self.t, at + 40.0, 260.0);
                self.pen.notch(74.0, 40.0 + 20.0 * p, 1.0, |pen, r| {
                    pen.rect(R(r.0, r.1, r.2, 9.0), 3.4, l.pane);
                    pen.rect(R(r.0, r.1 + 12.0, r.2, 9.0), 3.4, l.accent);
                    for i in 0..2 {
                        let y = r.1 + 12.0 + i as f32 * (9.5 + 20.0 * p);
                        pen.rect(R(r.0 + 3.0, y + 1.5, 6.0, 6.0), 1.8, l.hues[i * 2]);
                        pen.rect(R(r.0 + 13.0, y + 3.6, [22.0, 15.0][i], 1.9), 0.9, if i == 0 { l.on_accent } else { l.text2 });
                    }
                    pen.faded(p, |pen| {
                        for i in 0..2 {
                            let y = r.1 + 23.0 + i as f32 * 9.0;
                            pen.rect(R(r.0 + 10.0, y, r.2 - 10.0, 8.0), 3.0, l.pane);
                            pen.dot((r.0 + 15.0, y + 4.0), 1.3, l.accent);
                            pen.rect(R(r.0 + 20.0, y + 3.1, [24.0, 17.0][i], 1.8), 0.9, l.text2);
                        }
                    });
                });
                let tip = self.reach((W * 0.62, H * 0.8), (W / 2.0 + 14.0, 22.0), at - 40.0);
                let press = out(self.t, at - 40.0, 420.0);
                self.pen.pointer(tip, if press < 1.0 { press } else { 0.0 });
            }
            _ => {
                self.desk(0.0, Some(spot));
                let (x, y) = self.pen.spot(spot);
                let (w, h) = (42.0, 5.0 + 4.0 * 7.4);
                let to = (if x < W / 2.0 { x + 6.0 } else { (x - w - 2.0).min(W - w - 4.0) }, if y < H / 2.0 { y + 6.0 } else { (y - h / 2.0).min(H - h - 3.0) });
                let p = out(self.t, at + 60.0, 200.0);
                self.menu(to, 4, 0, p);
                self.tap(spot, at);
            }
        }
    }

    /// The last icon of the tray goes first, on the pill seen up close.
    fn tray_drag(&mut self) {
        const SLOT: f32 = 15.0;
        const LONG: f32 = 4.0 * SLOT + 4.0;
        self.desk(0.0, Some(Spot::Tray));
        let l = self.pen.look;
        let (x, y) = self.pen.spot(Spot::Tray);
        let at = self.s.acts[0].1 as f32;
        let gone = 3.0 - 3.0 * ease(self.t, at + 160.0, 760.0);
        let held = out(self.t, at - 60.0, 140.0) * (1.0 - out(self.t, self.s.up as f32, 160.0));
        let upright = matches!(l.bar, BarPos::Left | BarPos::Right);
        let (left, top) = ((x - LONG / 2.0).min(W - LONG - 5.0), (y - LONG / 2.0).min(H - LONG - 5.0));
        let pill = match l.bar {
            BarPos::Left => R(x + 12.0, top, 19.0, LONG),
            BarPos::Right => R(x - 31.0, top, 19.0, LONG),
            BarPos::Top => R(left, y + 10.0, LONG, 19.0),
            BarPos::Bottom => R(left, y - 29.0, LONG, 19.0),
        };
        self.pen.panel(pill, 9.5);
        let center = |slot: f32| {
            let along = 2.0 + SLOT * (slot + 0.5);
            if upright { (pill.0 + pill.2 / 2.0, pill.1 + along) } else { (pill.0 + along, pill.1 + pill.3 / 2.0) }
        };
        let icon = |pen: &mut Pen, (x, y): (f32, f32), size: f32, c: Color| pen.rect(R(x - size / 2.0, y - size / 2.0, size, size), size * 0.3, c);
        for (i, hue) in [4, 1, 3].into_iter().enumerate() {
            // Each one leaves its place as the other passes over it.
            icon(&mut self.pen, center(i as f32 + (i as f32 + 1.0 - gone).clamp(0.0, 1.0)), 9.0, l.hues[hue]);
        }
        let to = center(gone);
        icon(&mut self.pen, to, 9.0 + 3.0 * held, l.hues[2]);
        let tip = self.reach((W * 0.56, H * 0.62), to, at - 40.0);
        self.pen.pointer(tip, 0.55 * held);
    }

    fn edge(&mut self) {
        self.pen.wall();
        let w = self.pen.work();
        let l = self.pen.look;
        let at = self.s.acts[0].1 as f32;
        let up = self.s.up as f32;
        let p = ease(self.t, at + 120.0, 620.0);
        let half = w.part(0.505, 0.0, 0.495, 1.0);
        let free = w.part(0.08, 0.14, 0.46, 0.56);
        let r = free.moved(p * 74.0, p * 6.0).to(half, ease(self.t, up, 260.0));
        // Where it is going to be.
        let show = out(self.t, at + 660.0, 180.0) * (1.0 - out(self.t, up + 120.0, 160.0));
        self.pen.faded(show, |pen| {
            pen.rect(half, 3.0, l.accent.alpha(0.3));
            pen.ring(half, 3.0, 1.2, l.accent);
        });
        self.pen.window(r, App::Web, 0.0);
        self.pen.bar(0.0, None);
        let grip = (free.0 + free.2 * 0.5 + p * 74.0, free.1 + 3.4 + p * 6.0);
        let tip = if self.t < at { self.reach((60.0, 80.0), grip, at - 40.0) } else { (grip.0.min(W - 3.0), grip.1) };
        let hold = out(self.t, at - 60.0, 120.0) * (1.0 - out(self.t, up, 160.0));
        self.pen.pointer(tip, 0.55 * hold);
    }

    // -------------------------------------------------------- screenshots

    fn shot(&mut self, shot: Shot) {
        let l = self.pen.look;
        let at = self.at();
        self.desk(0.0, None);
        let w = self.pen.work();
        let term = w.part(SECOND.0, SECOND.1, SECOND.2, SECOND.3);
        let region = R(w.0 + 34.0, 22.0, 64.0, 46.0);
        let (picked, when) = match shot {
            Shot::Region => (region, at + 1250.0),
            Shot::Bar => (region, at + 1250.0),
            Shot::Window => (term, at + 760.0),
            _ => (FULL, at + 60.0),
        };
        if shot == Shot::Record {
            return self.record(at);
        }
        let veil = out(self.t, at, 160.0) * (1.0 - out(self.t, when, 160.0));
        if shot != Shot::Screen {
            // Everything goes dark but what is being chosen.
            let hole = match shot {
                Shot::Window => out(self.t, at + 420.0, 140.0),
                _ => ease(self.t, at + 420.0, 640.0),
            };
            let r = if shot == Shot::Window {
                picked.scaled(1.0).to(picked, hole)
            } else {
                R(picked.0, picked.1, picked.2 * hole, picked.3 * hole)
            };
            let dark = Color::hex(0x05070a).alpha(0.5 * veil);
            let (x1, y1) = (r.0 + r.2, r.1 + r.3);
            if hole <= 0.0 {
                self.pen.rect(FULL, 0.0, dark);
            } else {
                for part in [R(0.0, 0.0, W, r.1), R(0.0, y1, W, H - y1), R(0.0, r.1, r.0, r.3), R(x1, r.1, W - x1, r.3)] {
                    self.pen.rect(part, 0.0, dark);
                }
                self.pen.faded(veil * hole.min(1.0).max(0.2), |pen| {
                    pen.ring(r, if shot == Shot::Window { 2.6 } else { 0.6 }, 1.4, l.accent);
                    if shot != Shot::Window {
                        for c in [(r.0, r.1), (x1, r.1), (r.0, y1), (x1, y1)] {
                            pen.dot(c, 1.7, l.accent);
                        }
                    }
                });
            }
            let tip = if shot == Shot::Window {
                self.reach((60.0, 84.0), (picked.0 + picked.2 * 0.5, picked.1 + picked.3 * 0.55), at + 440.0)
            } else if hole > 0.0 {
                (x1, y1)
            } else {
                self.reach((92.0, 84.0), (picked.0, picked.1), at + 420.0)
            };
            self.pen.faded(veil, |pen| pen.pointer(tip, 0.0));
        }
        if shot == Shot::Bar {
            // What to capture is chosen in its bar.
            self.pen.faded(veil, |pen| {
                let b = R(W / 2.0 - 33.0, -4.0, 66.0, 18.0);
                pen.rect(b, 5.4, l.bg);
                for i in 0..5 {
                    let c = R(b.0 + 5.0 + i as f32 * 11.6, 2.4, 9.4, 9.4);
                    pen.rect(c, 3.2, if i == 0 { l.accent } else { l.common });
                    let ink = if i == 0 { l.on_accent } else { l.text2 };
                    match i {
                        0 => pen.ring(c.inset(2.8), 0.6, 0.9, ink),
                        1 => pen.window(c.inset(2.6), App::Web, 0.0),
                        2 => pen.rect(c.inset(2.8), 0.6, ink),
                        3 => pen.dot(c.center(), 2.0, l.red),
                        _ => pen.lines(c.inset(2.8), ink, &[1.0]),
                    }
                }
            });
        }
        // The flash, and the picture goes to its notification.
        let flash = 1.0 - out(self.t, when, 320.0);
        if self.t >= when {
            self.pen.rect(picked, if shot == Shot::Window { 2.6 } else { 0.0 }, Color::hex(0xffffff).alpha(0.9 * flash));
            let p = ease(self.t, when + 120.0, 460.0);
            let k = (30.0 / picked.2).min(19.0 / picked.3);
            let small = R(W / 2.0 - 25.0 + (30.0 - picked.2 * k) / 2.0, 6.0 + (19.0 - picked.3 * k) / 2.0, picked.2 * k, picked.3 * k);
            let note = out(self.t, when + 160.0, 300.0);
            self.pen.notch(66.0, 31.0, note, |pen, r| pen.lines(R(r.0 + 38.0, r.1 + 6.0, 18.0, 14.0), l.text3, &[1.0, 0.7, 0.86]));
            let r = picked.to(small, p);
            self.pen.faded(ease(self.t, when + 60.0, 120.0), |pen| {
                pen.wall_in(r, 2.0);
                pen.inside(r, 2.0, |pen| {
                    let k = r.2 / picked.2;
                    let inside = |b: R| R(r.0 + (b.0 - picked.0) * k, r.1 + (b.1 - picked.1) * k, b.2 * k, b.3 * k);
                    pen.window(inside(w.part(0.0, 0.0, 0.56, 1.0)), App::Web, 0.0);
                    pen.window(inside(term), App::Term, 0.0);
                });
                pen.ring(r, 2.0, 1.2, Color::hex(0xffffff));
            });
        }
    }

    fn record(&mut self, at: f32) {
        let l = self.pen.look;
        let p = out(self.t, at, 260.0);
        let go = at + 620.0;
        let on = out(self.t, go, 200.0);
        self.pen.faded(on, |pen| pen.ring(FULL.inset(1.2), 2.0, 2.0, l.red));
        let time = ((self.t - go).max(0.0) / 1000.0).min(1.9);
        self.pen.notch(58.0, 20.0, p, |pen, r| {
            let c = (r.0 + 6.0, r.1 + 6.0);
            // First its button, then how long it has been going.
            pen.circle(c, 4.6, 1.2, l.red);
            pen.dot(c, 3.0 - 0.8 * on * (0.5 + 0.5 * (time * std::f32::consts::TAU).cos()), l.red);
            pen.rect(R(r.0 + 15.0, r.1 + 4.6, 33.0, 2.8), 1.4, l.line);
            pen.rect(R(r.0 + 15.0, r.1 + 4.6, 33.0 * time / 1.9 * on, 2.8), 1.4, l.red);
        });
    }

    // -------------------------------------------------------- sound and light

    fn volume(&mut self, v: f32, off: f32, show: f32) {
        let l = self.pen.look;
        let c = l.accent.mix(l.text3, 1.0 - off);
        self.pen.osd(show, v, c, |pen, at| pen.speaker(at, 4.4, 0.35 + v * 0.65, off, l.text));
    }

    fn track(&mut self, x: f32, paused: f32) {
        let l = self.pen.look;
        let r = R(W / 2.0 - 40.0, 27.0, 80.0, 48.0);
        self.pen.panel(r, 7.0);
        let cover = R(r.0 + 5.0, r.1 + 5.0, 26.0, 26.0);
        self.pen.inside(cover, 4.0, |pen| {
            for i in 0..4 {
                let c = R(cover.0 + (i as f32 - 1.0 - x) * 26.0, cover.1, 26.0, 26.0);
                pen.rect(c, 0.0, l.hues[[2, 3, 1, 4][i]]);
                pen.circle(c.center(), 7.4, 2.4, l.win.alpha(0.8));
            }
        });
        let near = (x - x.round()).abs() * 2.0;
        let name = [20.0, 30.0, 24.0, 27.0][(x + 1.0).round().clamp(0.0, 3.0) as usize];
        self.pen.faded(1.0 - near, |pen| {
            pen.rect(R(r.0 + 36.0, r.1 + 9.0, name, 2.8), 1.3, l.text);
            pen.rect(R(r.0 + 36.0, r.1 + 15.0, name * 0.6, 2.0), 1.0, l.text3);
        });
        let y = r.1 + 26.0;
        for (i, s) in [(-1.0, -1.0), (1.0, 1.0)] {
            let c = r.0 + 55.0 + i * 12.0;
            self.pen.shape(&[(c - 2.0 * s, y - 2.6), (c + 2.0 * s, y), (c - 2.0 * s, y + 2.6)], l.text2);
            self.pen.line(&[(c + 2.6 * s, y - 2.4), (c + 2.6 * s, y + 2.4)], 1.0, l.text2);
        }
        self.pen.dot((r.0 + 55.0, y), 5.4, l.accent);
        self.pen.play((r.0 + 55.0, y), 2.8, 1.0 - paused, l.on_accent);
        // It goes on while it plays.
        let at = 0.22 + (self.t / 26000.0) * (1.0 - paused);
        let t = R(r.0 + 5.0, r.1 + 38.0, r.2 - 10.0, 2.8);
        self.pen.rect(t, 1.4, l.line);
        self.pen.rect(R(t.0, t.1, t.2 * at, t.3), 1.4, l.accent);
    }

    fn level(&mut self, level: Level) {
        let l = self.pen.look;
        let show = out(self.t, self.at(), 160.0);
        match level {
            Level::Volume | Level::Fine => {
                self.desk(0.0, None);
                let v = 0.46 + self.side(220.0) * if level == Level::Fine { 0.045 } else { 0.2 };
                self.volume(v, 0.0, show);
            }
            Level::Mute => {
                self.desk(0.0, None);
                let off = self.toggle(240.0);
                self.volume(0.6, off, show);
            }
            Level::Mic => {
                self.desk(0.0, None);
                let off = self.toggle(240.0);
                self.pen.sign(show, |pen, at| pen.mic(at, 5.0, off, l.accent.mix(l.text3, 1.0 - off)));
            }
            Level::Light => {
                self.desk(0.0, None);
                let v = 0.55 + self.side(320.0) * 0.38;
                let dark = (0.55 - v).max(0.0) * 1.3;
                let more = (v - 0.55).max(0.0) * if l.light { 0.7 } else { 0.34 };
                self.pen.rect(FULL, 0.0, Color::hex(0x000000).alpha(dark));
                self.pen.rect(FULL, 0.0, Color::hex(0xffffff).alpha(more));
                self.pen.osd(show, v, l.accent, |pen, at| pen.sun(at, 4.6, v, l.text));
            }
            Level::Keys => {
                let x = self.side(360.0);
                let v = if self.s.acts.len() == 1 && self.s.acts[0].0 == 0 { 1.0 + x } else { x };
                self.keyboard(v.clamp(0.0, 1.0));
            }
            Level::Play => {
                self.desk(0.0, None);
                let paused = self.toggle(200.0);
                self.track(0.0, paused);
            }
            Level::Track => {
                self.desk(0.0, None);
                let x = self.side(360.0);
                self.track(x, 0.0);
            }
        }
    }

    /// A laptop's keyboard, lit `v`.
    fn keyboard(&mut self, v: f32) {
        let l = self.pen.look;
        self.pen.rect(FULL, 0.0, l.pane);
        let b = R(14.0, 20.0, 132.0, 60.0);
        self.pen.rect(b, 5.0, Color::hex(0x1c1e22));
        let rows: [&[f32]; 5] = [&[1.0; 13], &[1.5, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.5], &[1.8, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 2.2], &[2.3, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 2.7], &[1.3, 1.3, 1.3, 5.2, 1.3, 1.3, 1.3]];
        for (i, row) in rows.iter().enumerate() {
            let mut x = b.0 + 4.0;
            let one = (b.2 - 8.0) / row.iter().sum::<f32>();
            for w in *row {
                let key = R(x + 0.6, b.1 + 5.0 + i as f32 * 10.2, one * w - 1.2, 8.8);
                if v > 0.0 {
                    self.pen.rect(key.inset(-0.9), 2.2, l.accent.alpha(0.55 * v));
                }
                self.pen.rect(key, 1.6, Color::hex(0x34383f));
                self.pen.rect(R(key.0 + key.2 / 2.0 - 1.0, key.1 + 3.6, 2.0, 1.6), 0.6, l.accent.mix(Color::hex(0x6d7480), v));
                x += one * w;
            }
        }
    }

    // -------------------------------------------------------- the system

    fn logout(&mut self) {
        let l = self.pen.look;
        let at = self.at();
        self.pen.wall();
        let p = ease(self.t, at, 300.0);
        self.pen.faded(1.0 - p, |pen| {
            let w = pen.work();
            pen.window(w.part(0.0, 0.0, 0.56, 1.0).scaled(1.0 - 0.1 * p), App::Web, 0.0);
            pen.window(w.part(SECOND.0, SECOND.1, SECOND.2, SECOND.3).scaled(1.0 - 0.1 * p), App::Term, 0.0);
            pen.bar(0.0, None);
        });
        // The people who can come in.
        let q = out(self.t, at + 300.0, 320.0);
        self.pen.rect(FULL, 0.0, l.bg.alpha(0.6 * q));
        self.pen.faded(q, |pen| {
            let c = (W / 2.0, 42.0 + (1.0 - q) * 6.0);
            pen.dot(c, 14.0, l.accent);
            pen.dot((c.0, c.1 - 3.6), 4.4, l.on_accent);
            pen.inside(R(c.0 - 14.0, c.1 - 14.0, 28.0, 28.0), 14.0, |pen| pen.dot((c.0, c.1 + 12.4), 9.4, l.on_accent));
            pen.rect(R(c.0 - 12.0, c.1 + 20.0, 24.0, 2.8), 1.4, l.text);
            pen.rect(R(c.0 - 24.0, c.1 + 28.0, 48.0, 9.0), 4.5, l.common);
            for i in 0..5 {
                pen.dot((c.0 - 18.0 + i as f32 * 4.6, c.1 + 32.5), 1.1, l.text2);
            }
        });
    }

    /// Two layouts and the one that writes now, with a key of each.
    fn layout(&mut self) {
        let l = self.pen.look;
        let p = self.toggle(260.0);
        let r = R(W / 2.0 - 36.0, 30.0, 72.0, 40.0);
        self.pen.panel(r, 7.0);
        let cell = |i: f32| R(r.0 + 4.0 + i * 33.0, r.1 + 4.0, 31.0, 32.0);
        self.pen.rect(cell(p), 5.0, l.accent);
        for i in 0..2 {
            let on = if i == 0 { 1.0 - p } else { p };
            let ink = l.on_accent.mix(l.text2, on);
            let c = cell(i as f32).center();
            let at = |x: f32, y: f32| (c.0 + x, c.1 + y);
            // An N, and an Ñ.
            self.pen.line(&[at(-5.0, 8.0), at(-5.0, -6.0), at(5.0, 8.0), at(5.0, -6.0)], 2.4, ink);
            if i == 1 {
                self.pen.line(&[at(-4.4, -10.0), at(-1.6, -11.6), at(1.6, -9.8), at(4.4, -11.4)], 1.8, ink);
            }
        }
    }

    fn run(&mut self) {
        let l = self.pen.look;
        self.desk(0.0, None);
        let at = self.at();
        let done = at + 860.0;
        let p = out(self.t, at, 200.0) * (1.0 - out(self.t, done, 160.0));
        let r = R(W / 2.0 - 44.0, 36.0, 88.0, 25.0);
        self.pen.faded(p, |pen| {
            pen.panel(r, 6.0);
            let f = R(r.0 + 5.0, r.1 + 6.0, r.2 - 10.0, 13.0);
            pen.rect(f, 4.0, l.pane);
            pen.line(&[(f.0 + 5.0, f.1 + 3.8), (f.0 + 7.8, f.1 + 6.5), (f.0 + 5.0, f.1 + 9.2)], 1.3, l.accent);
        });
        let n = ((self.t - at - 240.0) / 90.0).clamp(0.0, 6.0) as usize;
        for i in 0..n {
            self.pen.faded(p, |pen| pen.rect(R(r.0 + 17.0 + i as f32 * 5.0, r.1 + 11.4, 3.6, 2.4), 1.0, l.text));
        }
        let w = self.pen.work();
        self.arrive(w.part(0.24, 0.14, 0.56, 0.7), App::Other, done + 60.0);
    }

    /// A laptop and a monitor: joined, the same on both, only one.
    fn displays(&mut self) {
        let l = self.pen.look;
        self.pen.rect(FULL, 0.0, l.pane);
        let at = self.at();
        let same = ease(self.t, at, 360.0);
        let (lap, mon) = (R(12.0, 40.0, 56.0, 35.0), R(80.0, 16.0, 70.0, 44.0));
        for (r, big) in [(lap, false), (mon, true)] {
            self.pen.rect(r.inset(-2.0), 3.6, l.text3);
            self.pen.wall_in(r, 2.0);
            if big {
                self.pen.rect(R(r.0 + r.2 / 2.0 - 5.0, r.1 + r.3 + 2.0, 10.0, 11.0), 0.0, l.text3);
                self.pen.rect(R(r.0 + r.2 / 2.0 - 14.0, r.1 + r.3 + 12.0, 28.0, 2.6), 1.3, l.text3);
            } else {
                self.pen.rect(R(r.0 - 7.0, r.1 + r.3 + 2.0, r.2 + 14.0, 3.6), 1.8, l.text3);
            }
        }
        self.pen.window(lap.part(0.12, 0.16, 0.66, 0.68), App::Web, 0.0);
        self.pen.inside(mon, 2.0, |pen| {
            pen.faded(1.0 - same, |pen| pen.window(mon.part(0.3, 0.2, 0.56, 0.6), App::Term, 0.0));
            pen.faded(same, |pen| pen.window(mon.part(0.12, 0.16, 0.66, 0.68), App::Web, 0.0));
        });
    }

    fn lens(&mut self, p: f32) {
        if p <= 0.0 {
            return;
        }
        let l = self.pen.look;
        let c = (W * 0.7, H * 0.36);
        let r = 24.0;
        let round = R(c.0 - r, c.1 - r, 2.0 * r, 2.0 * r);
        self.pen.faded(p, |pen| {
            pen.inside(round, r, |pen| {
                pen.moved((0.0, 0.0), 1.0 + 0.9 * p, c, |pen| {
                    pen.wall();
                    let w = pen.work();
                    pen.window(w.part(0.0, 0.0, 0.56, 1.0), App::Web, 0.0);
                    pen.window(w.part(SECOND.0, SECOND.1, SECOND.2, SECOND.3), App::Term, 0.0);
                });
            });
            pen.circle(c, r, 2.6, l.accent);
            let (dx, dy) = (r * 0.74, r * 0.74);
            pen.line(&[(c.0 + dx, c.1 + dy), (c.0 + dx + 11.0, c.1 + dy + 11.0)], 4.6, l.accent);
        });
    }

    /// A video and its timeline, which goes on playing.
    fn film(&mut self, at: f32) {
        self.pen.wall();
        let w = self.pen.work();
        self.pen.bar(0.0, None);
        let l = self.pen.look;
        let r = w.part(0.16, 0.1, 0.68, 0.8);
        self.pen.panel(r, 7.0);
        let shown = r.part(0.24, 0.1, 0.52, 0.46);
        self.pen.rect(shown, 4.0, l.wall[1]);
        self.pen.window(shown.part(0.14, 0.16, 0.72, 0.68), App::Web, 0.0);
        let lane = r.part(0.07, 0.68, 0.86, 0.18);
        let (gap, first) = (1.6, lane.2 * 0.42);
        self.pen.rect(R(lane.0, lane.1, first - gap, lane.3), 3.0, l.accent);
        self.pen.rect(R(lane.0 + first, lane.1, lane.2 - first, lane.3), 3.0, l.accent.alpha(0.55));
        let x = lane.0 + lane.2 * (0.2 + 0.55 * ease(self.t, at, 1500.0));
        self.pen.line(&[(x, lane.1 - 4.0), (x, lane.1 + lane.3 + 4.0)], 1.8, l.text);
    }

    fn any(&mut self, group: Group) {
        let at = self.at();
        match group {
            Group::Bar => {
                self.desk(0.0, None);
                self.page(Kind::Other, out(self.t, at, 420.0));
            }
            Group::Workspaces => {
                let p = ease(self.t, at, 460.0);
                self.travel(0, 1, p, false);
            }
            Group::Windows => {
                self.pen.wall();
                let w = self.pen.work();
                self.pen.window(w.part(0.0, 0.0, 0.56, 1.0), App::Web, 0.0);
                let s = 1.0 + 0.06 * blink(self.t, at, 420.0);
                self.pen.window(w.part(SECOND.0, SECOND.1, SECOND.2, SECOND.3).scaled(s), App::Term, out(self.t, at, 160.0));
                self.pen.bar(0.0, None);
            }
            Group::Shots => self.shot(Shot::Screen),
            Group::Recorder => self.film(at),
            Group::Levels => {
                self.desk(0.0, None);
                let v = 0.4 + 0.3 * ease(self.t, at, 300.0);
                self.volume(v, 0.0, out(self.t, at, 160.0));
            }
            Group::Own => {
                self.pen.wall();
                let w = self.pen.work();
                self.pen.bar(0.0, None);
                self.arrive(w.part(0.18, 0.12, 0.64, 0.76), App::Other, at);
            }
            Group::Mouse => {
                self.desk(0.0, None);
                self.tap(Spot::App, at);
            }
            Group::System => {
                // A cog that turns.
                self.desk(0.0, None);
                let l = self.pen.look;
                let r = R(W / 2.0 - 18.0, H / 2.0 - 18.0, 36.0, 36.0);
                let turn = ease(self.t, at + 60.0, 900.0) * 0.25;
                self.pen.faded(out(self.t, at, 180.0), |pen| {
                    pen.panel(r, 9.0);
                    let c = r.center();
                    for i in 0..8 {
                        let a = (i as f32 / 8.0 + turn) * std::f32::consts::TAU;
                        pen.line(&[(c.0 + a.cos() * 7.0, c.1 + a.sin() * 7.0), (c.0 + a.cos() * 10.6, c.1 + a.sin() * 10.6)], 3.6, l.accent);
                    }
                    pen.circle(c, 6.4, 3.4, l.accent);
                });
            }
        }
    }
}

/// Where the first and the second windows of a workspace are.
const FIRST: (f32, f32, f32, f32) = (0.0, 0.0, 0.56, 1.0);
const SECOND: (f32, f32, f32, f32) = (0.58, 0.0, 0.42, 1.0);

/// Every scene there is, for the tests and the review captures.
#[cfg(test)]
pub fn all() -> Vec<Scene> {
    use Scene as S;
    let mut out = vec![
        S::Go { to: 3, take: false }, S::Go { to: 3, take: true }, S::Go { to: 1, take: false }, S::Side { take: false }, S::Side { take: true },
        S::Overview, S::Apps, S::Spaces, S::Settings, S::Turn, S::Close, S::Minimize, S::Maximize, S::Restore, S::Maximized, S::Full, S::Half, S::Monitor, S::Menu,
        S::Move { mouse: false }, S::Move { mouse: true }, S::Size { mouse: false }, S::Size { mouse: true }, S::Dock { new: false }, S::Dock { new: true },
        S::Tile, S::Focus, S::Swap, S::Stretch, S::Float, S::Lock, S::Logout, S::Layout, S::Open(Kind::Term), S::Run, S::Displays, S::Console, S::Zoom,
        S::Wheel(Spot::Workspaces), S::Wheel(Spot::Notch), S::Wheel(Spot::Controls), S::WheelTrack, S::Click(Spot::Notch), S::Click(Spot::Bell),
        S::Click(Spot::Tray), S::Click(Spot::App), S::TrayMiddle, S::TrayDrag, S::Corner, S::Edge, S::Swipe { up: false }, S::Swipe { up: true },
    ];
    use Kind as K;
    out.extend([K::Launcher, K::Dash, K::Alerts, K::Clipboard, K::Emoji, K::Notes, K::Tools, K::Wallpapers, K::Keys, K::Power].map(S::Notch));
    out.extend([Switch::Apps, Switch::Windows, Switch::Same, Switch::Direct].map(S::Switch));
    out.extend([Shot::Bar, Shot::Region, Shot::Window, Shot::Screen, Shot::Record].map(S::Shot));
    out.extend([Level::Volume, Level::Fine, Level::Mute, Level::Mic, Level::Light, Level::Keys, Level::Play, Level::Track].map(S::Level));
    out.extend(Group::ALL.map(S::Some));
    out
}

/// A way with the keys a scene is usually on.
#[cfg(test)]
pub fn usual(scene: Scene) -> Way {
    use Scene as S;
    let key = |at: usize, k: &str| (at, super::data::Press::Key(k.into()));
    let (mods, keys) = match scene {
        S::Go { to, .. } => (1, vec![key(usize::from(to) - 1, &to.to_string())]),
        S::Side { .. } | S::Half | S::Monitor | S::Focus | S::Swap | S::Stretch | S::Apps | S::Zoom => (9, vec![key(0, "Left"), key(1, "Right")]),
        S::Level(Level::Volume | Level::Fine | Level::Light | Level::Keys | Level::Track) => (0, vec![key(0, "Left"), key(1, "Right")]),
        _ => (1, vec![key(0, "Tab")]),
    };
    Way { mods, keys, ..Way::default() }
}
