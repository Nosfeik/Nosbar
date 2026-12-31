//! GNOME and Hyprland: the panel of a hosted window (`ui::shape`) as three surfaces the
//! compositor stacks: the drawn box below the content, and over it a veil of
//! its color. While it moves only the box's edges are drawn again; the
//! content is cropped and moved with its viewport and covered by the veil.

use std::sync::atomic::Ordering;
use std::sync::mpsc::{channel, Sender};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use wayland_client::protocol::{wl_subsurface, wl_surface};
use wayland_protocols::wp::alpha_modifier::v1::client::wp_alpha_modifier_surface_v1::WpAlphaModifierSurfaceV1;
use wayland_protocols::wp::viewporter::client::wp_viewport;

use super::super::crew;
use super::super::element::{Color, Element, Key, Kind};
use super::super::glass::{self, Behind};
use super::super::layout::{child_at, element_at, node_at, LNode, RectF};
use super::super::morph::{Frame, Morph, Target};
use super::super::recolor::{self, Pace, Pair, Run};
use super::super::shape::{self, sideways, Drawn, Look, Outline, Px, Shape, Under};
use super::super::{transition, Rect, Side, WindowKind};
use super::wl::{cut, Area, Role, ShmBuffer, Surf, Wl, R};

/// A window's panel: its timeline, and its surfaces while it is mapped.
pub(super) struct Panel {
    /// What the view declared, taken out of the tree.
    shape: Box<Shape>,
    look: Look,
    joint: f32,
    path: Vec<u32>,
    pub target: Option<Target>,
    /// From its first frame on.
    pub morph: Option<Morph>,
    pub layers: Option<Layers>,
    /// Its last frame was the one it stays in.
    pub rests: bool,
    /// When its last frame went out.
    pub last: Option<Instant>,
    held: bool,
    /// The least its box leaves around what is in it (physical), if anything.
    pad: Option<f32>,
    glass: Through,
    /// Another theme or wallpaper comes in as it does in the other windows.
    run: Option<Run>,
    /// Its box is asked for in the colors it waits to go to, and it is not there yet.
    unboxed: bool,
    /// Nobody laid it out since it was told to go to other colors.
    anew: bool,
    /// The pieces of the bar at a side that it hangs from, on the output, and its last frame
    /// before it was held by them (`glass::held`).
    pub isles: Vec<Outline>,
    free: Option<Outline>,
}

/// What its box shows through, when it is of glass.
#[derive(Default)]
struct Through {
    /// With what the pane goes of its own for what is on it to read (`glass::ground`).
    now: Option<Arc<Behind>>,
    /// The last one that was made, and of what.
    deeper: Option<(Deeper, Arc<Behind>)>,
    /// The one that somebody else is at.
    coming: Option<(Deeper, Slot<Arc<Behind>>)>,
    /// `Scene::ink`, the last there was.
    ink: Option<(bool, u32)>,
    /// What it had, for as long as it goes to another look.
    was: Option<Arc<Behind>>,
    /// How wide its rim was the last time it had one.
    rim: f32,
    /// Where, px of the output.
    area: Option<Px>,
    /// `glass::turn` when it looked for it.
    turn: u64,
    wanted: Option<glass::Wanted>,
}
/// The picture, the outline of the pane, what of it is seen, and its ink.
type Deeper = (u64, [u32; 8], Px, bool, u32);
/// Empty until it is there.
type Slot<T> = Arc<Mutex<Option<T>>>;
fn taken<T>(slot: &Slot<T>) -> Option<T> {
    slot.lock().unwrap_or_else(|e| e.into_inner()).take()
}
impl Through {
    /// `b` with the ground of the pane that is to be there. `waits`: there is something to show
    /// until it is made, by somebody else if it is a big one. None: it is not there yet.
    fn grounded(&mut self, b: &Arc<Behind>, target: &Target, scene: &Scene, area: Px, waits: bool) -> Option<Arc<Behind>> {
        /// As far as its rim may look past it, and more.
        const FAR: i32 = 64;
        self.ink = scene.ink.or(self.ink);
        let Some((light, much)) = self.ink.filter(|(_, much)| *much > 0 && b.veil.is_none()) else {
            self.coming = None;
            return Some(b.clone());
        };
        let o = &target.outline;
        let far = FAR + if target.glides { (ROOM * scene.scale) as i32 } else { 0 };
        let area = Px { x0: area.x0 - far, y0: area.y0 - far, x1: area.x1 + far, y1: area.y1 + far };
        let made: Deeper = (b.id, o.array().map(f32::to_bits), area, light, much);
        if let Some((_, had)) = self.deeper.as_ref().filter(|(of, _)| *of == made) {
            self.coming = None;
            return Some(had.clone());
        }
        if let Some(new) = self.coming.as_ref().filter(|(of, _)| *of == made).and_then(|(_, slot)| taken(slot)) {
            (self.coming, self.deeper) = (None, Some((made, new.clone())));
            return Some(new);
        }
        let at = [o.x0, o.y0, o.x1, o.y1];
        let pane = glass::ground::Region { path: Vec::new(), key: 0, rect: RectF::new(o.x0, o.y0, o.x1 - o.x0, o.y1 - o.y0), r: o.r, out: at, apart: true, hangs: None };
        let (behind, scale) = (b.clone(), scene.scale);
        let make = move || {
            let own = glass::ground::Ground::of(&behind, at, &pane, scale, light).and_then(|g| g.on(&behind, much, [area.x0, area.y0, area.x1, area.y1]));
            own.map_or(behind, Arc::new)
        };
        if waits && (area.x1 - area.x0) as usize * (area.y1 - area.y0) as usize >= BIG {
            // One at a time: the last that was asked for comes after the one they are at.
            if self.coming.as_ref().is_some_and(|(_, slot)| Arc::strong_count(slot) > 1) {
                return None;
            }
            let slot = Slot::default();
            let to = slot.clone();
            if elsewhere(move || {
                let new = make();
                *to.lock().unwrap_or_else(|e| e.into_inner()) = Some(new);
                drop(to);
                crate::bus::wake_ui();
            }) {
                self.coming = Some((made, slot));
                return None;
            }
            // (Nobody to do it: the picture of before is what there is, and the next turn asks.)
            return None;
        }
        let new = make();
        (self.coming, self.deeper) = (None, Some((made, new.clone())));
        Some(new)
    }
    /// Somebody is at what it is over.
    fn waits(&self) -> bool {
        self.coming.is_some()
    }
    /// They were, and it is there.
    fn came(&self) -> bool {
        self.coming.as_ref().is_some_and(|(_, slot)| Arc::strong_count(slot) == 1)
    }

    /// `look` for a frame of `scene`. While another theme is on its way and nothing of it
    /// is painted what is behind the pane stays as it is, or it would be light under the
    /// words of the dark.
    /// `boxed`: there is a box of where it goes, that may be of the picture before.
    fn next(&mut self, target: &Target, scene: &Scene, share: Option<f32>, boxed: bool) {
        if scene.waits && share.is_none() {
            self.turn = glass::turn();
        } else {
            // (At rest it is made here: of something that moves behind, one picture after another,
            // the last would never be the one that was asked for.)
            let waits = self.now.is_some() && share.is_some_and(|k| k <= 0.0 || boxed);
            self.look(target, scene, share, waits);
        }
    }

    /// What is behind it now, for its next frame; `rim` 0: it is ink. `waits`: `grounded`.
    fn look(&mut self, target: &Target, scene: &Scene, share: Option<f32>, waits: bool) {
        let turn = glass::turn();
        let rim = target.look.rim;
        if rim > 0.0 {
            self.rim = rim;
            let of = |o: Outline| Drawn { outline: o, look: target.look, lift: 1.0, alpha: 1.0, hole: None, on_bar: false, through: Default::default() }.bounds();
            let screen = Px { x0: 0, y0: 0, x1: scene.monitor.w as i32, y1: scene.monitor.h as i32 };
            let area = of(target.outline).or(&of(target.home)).and(&screen);
            if self.wanted.as_ref().is_none_or(|w| !w.is(scene.output, scene.window)) {
                self.wanted = Some(glass::Wanted::new(scene.output, scene.window));
            }
            if let Some(w) = &self.wanted {
                w.area(area, scene.scale);
            }
            self.area = Some(area);
            // The theme is ink already, and this is what still shows: it goes with the
            // other windows, and not before.
            let leaves = share.is_none() && glass::Recipe::now().is_none();
            let new = match glass::behind(scene.output, scene.window, area) {
                // Until it is there it is over what it was.
                Some(b) => match self.grounded(&b, target, scene, area, waits) {
                    None => {
                        self.turn = turn;
                        return;
                    }
                    is => is,
                },
                None => None,
            };
            let new = new.or_else(|| self.now.clone().filter(|_| leaves));
            if share.is_none() {
                self.was.clone_from(&new);
            }
            self.now = new;
        } else {
            (self.wanted, self.area) = (None, None);
            (self.now, self.deeper, self.coming) = (None, None, None);
            if share.is_none() {
                self.was = None;
            }
        }
        self.turn = turn;
    }

    /// `d` with what shows through it `share` of the way.
    fn through(&self, mut d: Drawn, share: Option<f32>) -> Drawn {
        let id = |b: &Option<Arc<Behind>>| b.as_ref().map_or(0, |b| b.id);
        let (is, was) = (id(&self.now), id(&self.was));
        d.through.behind = is;
        if let Some(k) = share.filter(|_| is != was) {
            d.look.rim = self.rim;
            (d.through.behind, d.through.was) = if k > 0.0 { (is, Some((was, k))) } else { (was, None) };
        }
        d
    }

    fn under<'a>(&'a self, d: &Drawn, scale: f32, rgba: bool) -> Under<'a> {
        // Not on its way yet: it is as it was.
        let waits = d.through.was.is_none() && self.was.as_ref().is_some_and(|b| b.id == d.through.behind);
        let now = if waits { &self.was } else { &self.now };
        Under { now: now.as_deref(), was: self.was.as_deref().filter(|_| d.through.was.is_some()), scale, rgba, ..Under::default() }
    }
}

/// `d`, whatever the picture behind it is.
fn but_behind(d: &Drawn) -> Drawn {
    Drawn { through: shape::Through { behind: 0, ..d.through }, ..*d }
}

/// Around what and when to stage a frame.
pub(super) struct Scene<'a> {
    /// Its output and its name, for who knows what is behind it.
    pub output: &'a str,
    pub window: &'a str,
    /// The content, physical on the output `monitor`.
    pub geom: Rect,
    pub monitor: Rect,
    pub scale: f32,
    pub now: Instant,
    pub takes_input: bool,
    /// The content's new pixels wait for a commit.
    pub fresh: bool,
    /// Another theme is on its way and nothing of it shows yet.
    pub waits: bool,
    /// Whether what is written on its pane is light, and how much of it there is: `Inks::apart`.
    pub ink: Option<(bool, u32)>,
}

/// Take the box marked as a shape out of a tree: its look goes, its place in
/// the layout stays.
fn take<M>(el: &mut Element<M>, path: &mut Vec<u32>) -> Option<(Box<Shape>, Look, f32)> {
    if let Some(shape) = el.shape.take() {
        let look = Look::of(&el.style)?;
        el.style.background = None;
        el.style.border_color = None;
        el.style.shadows.clear();
        return Some((shape, look, std::mem::take(&mut el.style.joint)));
    }
    let (Kind::Box { children, .. } | Kind::Overlay { children }) = &mut el.kind else {
        return None;
    };
    children.iter_mut().enumerate().find_map(|(i, c)| {
        path.push(i as u32);
        let got = take(c, path);
        if got.is_none() {
            path.pop();
        }
        got
    })
}

fn keyed<'n, M>(el: &'n Element<M>, n: &'n LNode, key: &Key) -> Option<(&'n Element<M>, &'n LNode)> {
    if el.key.as_ref() == Some(key) {
        return Some((el, n));
    }
    n.children.iter().enumerate().find_map(|(i, cn)| keyed(child_at(el, i)?, cn, key))
}

/// What is at `path` in the old tree is still there in the new one: the tab
/// that was clicked, and not the row that took the place of another.
pub fn stays<M>(old: &Element<M>, new: &Element<M>, path: &[u32]) -> bool {
    let at = (1..=path.len()).rev().map(|n| &path[..n]);
    let key = at.filter_map(|p| Some((p, element_at(old, p)?.key.as_ref()?))).next();
    key.is_some_and(|(p, key)| element_at(new, p).is_some_and(|e| e.key.as_ref() == Some(key)))
}

impl Panel {
    /// A view was built: note the panel in `tree`, if it has one. True when
    /// it went to another page.
    pub fn declare<M>(slot: &mut Option<Panel>, tree: &mut Element<M>) -> bool {
        let mut path = Vec::new();
        let Some((shape, look, joint)) = take(tree, &mut path) else {
            return false;
        };
        let turned = slot.as_ref().is_some_and(|p| p.shape.page != shape.page);
        match slot {
            Some(p) => (p.shape, p.look, p.joint, p.path) = (shape, look, joint, path),
            None => {
                *slot = Some(Panel {
                    shape,
                    look,
                    joint,
                    path,
                    target: None,
                    morph: None,
                    layers: None,
                    rests: false,
                    last: None,
                    held: false,
                    pad: None,
                    glass: Through::default(),
                    run: None,
                    unboxed: false,
                    anew: false,
                    isles: Vec::new(),
                    free: None,
                })
            }
        }
        turned
    }

    /// Its whole box in the tree laid out.
    pub fn rect(&self, root: &LNode) -> Option<RectF> {
        node_at(root, &self.path).map(|n| n.rect)
    }

    /// The tree was laid out: head for its box. False while the content that
    /// shows has to be covered before the new one is painted.
    pub fn follow<M>(&mut self, tree: &Element<M>, root: &LNode, scale: f32, now: Instant) -> bool {
        let Some(target) = self.aim(tree, root, scale) else { return true };
        let ready = self.morph.as_mut().is_none_or(|m| {
            m.update(target, transition::motion(), now);
            m.ready(now)
        });
        self.held = !ready;
        ready
    }

    /// `follow` when all that changes are the colors (`Effect::Recolor`): the
    /// box waits for the other windows. False: it is another page too.
    pub fn recolor<M>(&mut self, tree: &Element<M>, root: &LNode, scale: f32, now: Instant) -> bool {
        // Where it was going, if it can't.
        let was = self.target.clone();
        let Some(target) = self.aim(tree, root, scale) else { return false };
        let done = self.morph.as_mut().is_some_and(|m| m.repaint(target, now));
        self.held &= !done;
        // Laid out again because something in it moves, it goes where it was going: its box is not
        // begun again. With music on, the one of the dashboard was in every frame, and was not
        // there when the others set off.
        let anew = std::mem::take(&mut self.anew) || self.target != was;
        if !done {
            self.target = was;
            self.anew |= anew;
        } else if let Some(l) = self.layers.as_mut().filter(|_| anew) {
            // In the middle of another one: from what shows.
            l.turns_no_more();
            self.run = None;
            self.unboxed = self.look.rim > 0.0;
        }
        done
    }

    /// Its colors are others from now on (`Win::repaint`).
    pub fn repaints(&mut self) {
        self.anew = true;
    }

    /// Its box in other colors is still painted, by somebody else.
    pub fn unboxed(&self) -> bool {
        self.unboxed
    }

    /// The box in the tree laid out, and what it comes out of.
    fn aim<M>(&mut self, tree: &Element<M>, root: &LNode, scale: f32) -> Option<Target> {
        let n = node_at(root, &self.path)?;
        let h = &self.shape.home;
        let joint = if h.merges { self.joint } else { 0.0 };
        let from = self.shape.from;
        let style = element_at(tree, &self.path).map(|e| &e.style);
        let radius = style.map_or(0.0, |s| s.radius.most());
        self.pad = style.map(|s| s.padding).map(|p| p.top.min(p.right).min(p.bottom).min(p.left)).filter(|p| *p > 0.0);
        let shelf = self.shape.shelf;
        let outline = Outline { shelf, ..Outline::of(n.rect, radius, self.joint, from) };
        let still = self.shape.still.as_ref().and_then(|k| {
            let r = keyed(tree, root, k)?.1.rect;
            Some((k.clone(), if sideways(from) { r.bottom() - n.rect.y } else { r.right() - n.rect.x }))
        });
        let target = Target {
            outline,
            look: self.look,
            // Its radius is for later when it has no height yet.
            home: Outline { r: h.radius, joint, shelf, ..Outline::of(RectF::new(h.x, h.y, h.w, h.h), 0.0, 0.0, from) },
            merges: h.merges,
            page: self.shape.page.clone(),
            still,
            on_bar: self.shape.on_bar,
            slide: (SLIDE * scale).round(),
            from,
            glides: self.shape.glides,
        };
        self.target = Some(target.clone());
        self.rests = false;
        Some(target)
    }

    /// A change in the content that shows plays over it (`Transition`).
    pub fn plays(&self, now: Instant) -> bool {
        !self.held && self.morph.as_ref().is_some_and(|m| m.shows(&self.shape.page, self.look.fill, now))
    }

    /// `follow` for one of those, `dur` long (None: it goes on): how far what
    /// shows is from where the same content is placed from now on.
    pub fn play<M>(&mut self, tree: &Element<M>, root: &LNode, scale: f32, dur: Option<Duration>, now: Instant) -> (i32, i32) {
        let (Some(target), Some(m)) = (self.aim(tree, root, scale), &mut self.morph) else { return (0, 0) };
        let was = m.frame(now).shift;
        m.play(target, transition::motion(), dur, now);
        let is = m.frame(now).shift;
        (was.0 - is.0, was.1 - is.1)
    }

    /// Its first picture is ready at `at` (`play` was at `was`).
    pub fn begin(&mut self, was: Instant, at: Instant) {
        if let Some(m) = &mut self.morph {
            m.begin(was, at);
        }
    }

    /// On its way back, to where its home is now if this window has it.
    pub fn land<M>(&mut self, tree: &Element<M>, root: &LNode) {
        if let (Some(key), Some(m)) = (&self.shape.lands, &mut self.morph) {
            if let Some((e, n)) = keyed(tree, root, key) {
                m.land(Outline::of(n.rect, e.style.radius.most(), e.style.joint, self.shape.from));
            }
        }
    }

    /// Where its box takes the pointer (logical, on its output).
    pub fn takes(&self) -> Option<Area> {
        let r = self.layers.as_ref()?.input?;
        Some((r.x0, r.y0, r.x1 - r.x0, r.y1 - r.y0))
    }

    /// Where the pointer at that point of its output, `wide` px, counts
    /// (`ui::reached`).
    pub fn reached(&self, at: (f32, f32), wide: f32, reach: f32) -> (f32, f32) {
        self.target.as_ref().map_or(at, |t| from_the_edge(&t.outline, at, wide, reach))
    }

    /// The colors of `recolor` go in from `now` on.
    pub fn color(&mut self, now: Instant, pace: Pace, run: Option<Run>) {
        if let Some(m) = &mut self.morph {
            m.color(now, pace);
            self.rests = false;
            self.run = run;
        }
    }

    /// From where to where its box goes (physical, on its output), and what it hangs from.
    pub fn reaches(&self) -> Option<((f32, f32), Option<Side>)> {
        let o = self.layers.as_ref()?.shown?.outline;
        Some(((o.y0, o.y1), (o.joint > 0.0).then_some(o.edge)))
    }

    /// What its glass is going to be over, asked for before there is a first frame of it: what
    /// is on it is painted for that.
    #[allow(clippy::too_many_arguments)]
    pub fn asks<M>(&mut self, tree: &Element<M>, root: &LNode, factor: f32, output: &str, window: &str, (geom, monitor): (Rect, Rect), scale: f32) {
        if self.glass.wanted.is_some() || self.look.rim <= 0.0 || glass::Recipe::now().is_none() {
            return;
        }
        let Some(target) = self.aim(tree, root, factor) else { return };
        let scene = Scene { output, window, geom, monitor, scale, now: Instant::now(), takes_input: false, fresh: false, waits: false, ink: None };
        self.glass.look(&target, &scene, None, false);
    }

    /// It is there, and so is what it says.
    pub fn is_still(&self) -> bool {
        self.rests && !self.held
    }

    /// What its content is over: what shows through its box, or its ink. `shown`: as it is on
    /// the screen, that may be of another theme than what was laid out.
    pub fn under(&self, shown: bool) -> recolor::Under {
        let shown = self.layers.as_ref().and_then(|l| l.shown).filter(|_| shown);
        match &self.glass.now {
            Some(b) => recolor::Under::Glass(b.clone()),
            None => recolor::Under::ink(shown.map_or(self.look, |d| d.look).fill),
        }
    }

    /// Where its glass is (px of its output), if it has any.
    pub fn area(&self) -> Option<Px> {
        self.glass.area
    }

    /// It is of glass from now on, and nobody looked for what it is over.
    pub fn unseen(&self) -> bool {
        self.layers.is_some() && self.target.as_ref().is_some_and(|t| t.look.rim > 0.0) && self.glass.wanted.is_none()
    }

    /// Its surfaces went away: it opens again with new ones.
    pub fn unmap(&mut self) {
        self.layers = None;
        self.morph = None;
        self.last = None;
        self.rests = false;
        self.held = false;
        self.free = None;
        self.glass = Through::default();
        self.run = None;
    }

    /// Something else is behind it, or was looked for.
    pub fn stirred(&self) -> bool {
        self.layers.as_ref().is_some_and(|l| l.brush.is_done()) || self.glass.came() || (self.look.rim > 0.0 || self.glass.now.is_some()) && self.glass.turn != glass::turn()
    }

    /// Its box, if it hangs from a bar and is of glass: the bar has no rim there. As
    /// it shows, or as its next frame has it if that is the one of `next`.
    pub fn hangs(&self, next: Option<Instant>) -> Option<Outline> {
        let d = self.layers.as_ref()?.shown.filter(|d| d.through.behind != 0)?;
        let next = next.and_then(|now| Some(corners(&self.morph.as_ref()?.frame(now).drawn, self.target.as_ref())));
        let o = next.or(self.free).or(Some(d.outline)).filter(|o| o.joint > 0.0)?;
        let from_the_bar = match o.edge {
            Side::Top => o.y0 > 0.5,
            Side::Left => o.x0 > 0.5,
            Side::Bottom | Side::Right => self.shape.on_bar,
        };
        from_the_bar.then_some(o)
    }

    /// It comes out of the free side of a bar at that side of the screen, and is of glass.
    pub fn is_held(&self, side: Side) -> bool {
        self.shape.on_bar && sideways(side) && self.shape.from == side && self.look.rim > 0.0
    }

    /// Where its tooltips go when they don't go below what they are about:
    /// the side it comes from and its other edge (physical, on the output).
    pub fn tips(&self) -> Option<(Side, f32)> {
        let o = self.target.as_ref().filter(|_| self.shape.tips)?.outline;
        Some((self.shape.from, if self.shape.from == Side::Left { o.x1 } else { o.x0 }))
    }

    /// Nothing painted now shows yet.
    pub fn covered(&self, now: Instant) -> bool {
        self.morph.as_ref().is_none_or(|m| m.covered(now))
    }

    /// The content still waits.
    pub fn holds(&self, now: Instant) -> bool {
        self.held && self.morph.as_ref().is_some_and(|m| !m.ready(now))
    }

    /// The same content needs another look at it.
    pub fn restyled(&self) -> bool {
        self.held || self.target.as_ref().is_some_and(|t| t.look != self.look)
    }

    /// The compositor should have asked for another frame long ago.
    pub fn late(&self, now: Instant) -> bool {
        self.last.is_some_and(|t| now >= t + super::FRAME_LATE)
    }

    pub fn deadline(&self) -> Option<Instant> {
        self.last.filter(|_| !self.rests).map(|t| t + super::FRAME_LATE)
    }
}

/// What comes out of a piece of a bar at a side, of glass, has its corners from the first
/// pixel on, and until the last: they are the ones of the two as one body. As round as it is
/// deep, that ended in a square corner, and then in the round one of the piece at once.
fn corners(d: &Drawn, t: Option<&Target>) -> Outline {
    let o = d.outline;
    match t.filter(|t| t.on_bar && sideways(t.from) && d.look.rim > 0.0 && o.joint > 0.0) {
        Some(t) => Outline { r: o.r.max(t.home.r.min((o.y1 - o.y0) / 2.0)), ..o },
        None => under(o, d.look.rim),
    }
}
/// What hangs from a bar at both sides has arcs there as big as it goes out of it. Whole until
/// the end they made it swell under the piece it goes back to, and left a square around it.
fn under(o: Outline, rim: f32) -> Outline {
    let bar = o.shelf[0].min(o.shelf[1]);
    let out = match o.edge {
        Side::Top | Side::Bottom => o.y1 - o.y0,
        Side::Left | Side::Right => o.x1 - o.x0,
    } - bar;
    // (Not none: it still hangs.)
    if rim > 0.0 && bar > 0.0 && o.joint > 0.0 { Outline { joint: o.joint.min(out.max(0.01)), ..o } } else { o }
}

/// The content of a window that is as big as what it shows, on the grid of
/// its output.
pub(super) fn on_grid(r: RectF, kind: &WindowKind, scale: f32) -> RectF {
    if !matches!(kind, WindowKind::Dialog { rect: None } | WindowKind::Overlay { rect: None, .. }) || r.w <= 1.0 {
        return r;
    }
    let p = snap(Px { x0: r.x as i32, y0: r.y as i32, x1: r.right() as i32, y1: r.bottom() as i32 }, scale);
    RectF::new(p.x0 as f32, p.y0 as f32, (p.x1 - p.x0) as f32, (p.y1 - p.y0) as f32)
}

/// Of a box that glides, for its next frames.
const ROOM: f32 = 80.0;

/// How far the content slides in, logical.
const SLIDE: f32 = 8.0;

struct Part {
    wl: wl_surface::WlSurface,
    sub: wl_subsurface::WlSubsurface,
    viewport: wp_viewport::WpViewport,
}

impl Drop for Part {
    fn drop(&mut self) {
        self.viewport.destroy();
        self.sub.destroy();
        self.wl.destroy();
    }
}

pub(super) struct Layers {
    back: Part,
    veil: Part,
    /// Buffers of the box and what each has painted.
    bufs: Vec<(ShmBuffer, Option<Drawn>)>,
    /// What the box's surface covers (physical, on the output).
    area: Px,
    shown: Option<Drawn>,
    /// On its way to another look, that is or was of glass.
    turning: Option<Turning>,
    /// Who paints it when it is still and something moves behind it.
    brush: Brush,
    /// A row of the fill at every opacity: the veil shows one of them.
    ramp: Option<(ShmBuffer, Color)>,
    /// None: it is gone.
    veiled: Option<Veil>,
    /// The veil of a pane of glass, where only a part of its content is covered.
    mist: Option<Mist>,
    /// All of it: how strong what is written on a pane is.
    fade: Option<Fade>,
    /// The compositor blurs what is behind it.
    blurred: Option<Outline>,
    crop: Option<Crop>,
    input: Option<Px>,
    /// The scale all of it is placed with.
    scale: f32,
}

/// A box on its way to another look, without moving: what showed and what it goes
/// to, as big as its surface, and how far it was in its last frame.
struct Turning {
    /// The one it showed: nobody paints in it until it is over.
    from: ShmBuffer,
    to: Option<(Drawn, Vec<u32>)>,
    at: f32,
}

/// The same pixels as bytes.
fn bytes_of(px: &[u32]) -> &[u8] {
    // SAFETY: any four bytes are a pixel, and the other way around.
    unsafe { std::slice::from_raw_parts(px.as_ptr().cast(), px.len() * 4) }
}

/// From this many pixels on a pane is not painted again on the UI's thread because
/// something moves behind it.
const BIG: usize = 300_000;

/// A box to be painted whole with what is behind it now.
struct Job {
    drawn: Drawn,
    area: Px,
    on: Arc<Behind>,
    scale: f32,
    rgba: bool,
}
/// It is painted, and where it is not as the one before.
struct Made {
    drawn: Drawn,
    px: Arc<Vec<u32>>,
    rows: Vec<recolor::Area>,
}
#[derive(Default)]
struct Brush {
    /// The last one that was shown.
    last: Option<Arc<Vec<u32>>>,
    /// The one it is at: None in it until it is done.
    at: Option<Arc<Mutex<Option<Made>>>>,
}
impl Brush {
    fn works(&self) -> bool {
        self.at.is_some()
    }
    fn is_done(&self) -> bool {
        self.at.as_ref().is_some_and(|m| m.lock().unwrap_or_else(|e| e.into_inner()).is_some())
    }
    fn done(&mut self) -> Option<Made> {
        let made = self.at.as_ref()?.lock().unwrap_or_else(|e| e.into_inner()).take()?;
        self.at = None;
        Some(made)
    }
    fn paint(&mut self, job: Job) {
        let answer = Arc::new(Mutex::new(None));
        let (last, to) = (self.last.clone(), Arc::downgrade(&answer));
        let paints = elsewhere(move || {
            // It may have closed meanwhile.
            let Some(to) = to.upgrade() else { return };
            *to.lock().unwrap_or_else(|e| e.into_inner()) = Some(painted(&job, last.as_deref()));
            crate::bus::wake_ui();
        });
        if paints {
            self.at = Some(answer);
        }
    }
}
/// `f` on a thread that sleeps when there is nothing to do, one after another. False: there is none.
fn elsewhere(f: impl FnOnce() + Send + 'static) -> bool {
    static TO: OnceLock<Option<Sender<Box<dyn FnOnce() + Send>>>> = OnceLock::new();
    let to = TO.get_or_init(|| {
        let (to, from) = channel::<Box<dyn FnOnce() + Send>>();
        let run = move || from.into_iter().for_each(|f| f());
        std::thread::Builder::new().name("glass-box".into()).spawn(run).is_ok().then_some(to)
    });
    to.as_ref().is_some_and(|to| to.send(Box::new(f)).is_ok())
}

/// What `job` asks for, and the rows of it that `last` does not have.
fn painted(job: &Job, last: Option<&Vec<u32>>) -> Made {
    let Job { drawn, area, on, scale, rgba } = job;
    let (w, h) = ((area.x1 - area.x0).max(1) as usize, (area.y1 - area.y0).max(1) as usize);
    let mut px = vec![0u32; w * h];
    let look = if *rgba { drawn.look.swapped() } else { drawn.look };
    fill_box(&mut px, *area, &[*area], &Drawn { look, ..*drawn }, &Under { now: Some(on), scale: *scale, rgba: *rgba, ..Under::default() }, false);
    let mut rows: Vec<recolor::Area> = Vec::new();
    match last.filter(|l| l.len() == px.len()) {
        Some(last) => {
            for y in (0..h).filter(|y| last[y * w..(y + 1) * w] != px[y * w..(y + 1) * w]) {
                match rows.last_mut() {
                    // A few rows that are the same between two that are not.
                    Some(r) if y - (r.1 + r.3) < 16 => r.3 = y + 1 - r.1,
                    _ => rows.push((0, y, w, 1)),
                }
            }
        }
        None => rows.push((0, 0, w, h)),
    }
    Made { drawn: *drawn, px: Arc::new(px), rows }
}

/// What is written on a pane of glass comes and goes by itself, and the pane under it
/// stays as it is, with its rim and its corners.
struct Fade {
    alpha: WpAlphaModifierSurfaceV1,
    level: u8,
}
impl Drop for Fade {
    fn drop(&mut self) {
        self.alpha.destroy();
    }
}

/// What covers the content of a pane of glass is the pane without it: the same
/// picture by place of the screen, as strong as the compositor is told.
struct Mist {
    buf: ShmBuffer,
    /// `Behind::id`, and the part of the output it has.
    of: (u64, Px),
    alpha: Option<WpAlphaModifierSurfaceV1>,
}
impl Drop for Mist {
    fn drop(&mut self) {
        if let Some(a) = &self.alpha {
            a.destroy();
        }
    }
}

/// The steps in which a physical pixel falls on a logical one: `(physical,
/// logical)` pixels, None when they don't meet soon.
pub(super) fn grid(scale: f32) -> Option<(i32, i32)> {
    (1..=16).find_map(|n| {
        let p = n as f32 * scale;
        ((p - p.round()).abs() < 0.001 * n as f32).then_some((p.round() as i32, n))
    })
}

/// `r` grown to that grid, so that what is drawn in it is not resampled.
pub(super) fn snap(r: Px, scale: f32) -> Px {
    let Some((p, _)) = grid(scale) else { return r };
    let up = |v: i32| -((-v).div_euclid(p)) * p;
    let down = |v: i32| v.div_euclid(p) * p;
    Px { x0: down(r.x0), y0: down(r.y0), x1: up(r.x1), y1: up(r.y1) }
}

/// Where the veil is, how big and how strong.
type Veil = ((i32, i32), (i32, i32), u8);

/// The part of a buffer that shows, and where (logical, whole).
#[derive(Clone, Copy, Debug, PartialEq)]
struct Crop {
    at: (i32, i32),
    size: (i32, i32),
    src: (f64, f64, f64, f64),
}

/// What shows of a `w`x`h` picture placed at physical `at`, inside `clip`.
/// Its pixels keep falling exactly on the screen's.
///
/// `whole`: it starts and ends where a logical pixel is on a physical one, and shows a bit more
/// for that. Between them the compositor makes it some part of a pixel longer or shorter, and
/// what is written trembled as the box went on.
fn crop(at: (i32, i32), (w, h): (u32, u32), clip: [f32; 4], scale: f32, whole: bool) -> Option<Crop> {
    let axis = |at: i32, len: u32, lo: f32, hi: f32| -> Option<(i32, i32, f64, f64)> {
        let s = f64::from(scale);
        let (start, end) = (f64::from(at), f64::from(at) + f64::from(len));
        let (lo, hi) = (f64::from(lo).max(start), f64::from(hi).min(end));
        let (mut a, mut b) = ((lo / s - 0.01).ceil(), (hi / s + 0.01).floor());
        if let Some((_, n)) = grid(scale).filter(|_| whole && b > a) {
            let n = f64::from(n);
            let (from, to) = (((a / n).floor() * n), ((b / n).ceil() * n));
            let from = if from * s < start - 0.01 { from + n } else { from };
            let to = if to * s > end + 0.01 { to - n } else { to };
            if to > from {
                (a, b) = (from, to);
            }
        }
        if b <= a {
            return None;
        }
        // The protocol takes 1/256ths, and never past the buffer.
        let q = |v: f64| (v * 256.0).floor() / 256.0;
        let from = q((a * s - f64::from(at) + 1.0 / 512.0).clamp(0.0, f64::from(len) - 1.0));
        let size = q((f64::from(len) - from).min((b - a) * s + 1.0 / 512.0));
        (size > 0.0).then_some((a as i32, (b - a) as i32, from, size))
    };
    let (x, cw, sx, sw) = axis(at.0, w, clip[0], clip[2])?;
    let (y, ch, sy, sh) = axis(at.1, h, clip[1], clip[3])?;
    Some(Crop { at: (x, y), size: (cw, ch), src: (sx, sy, sw, sh) })
}

/// The last `reach` px of the screen in a box that hangs from its edge are what
/// is right after them: throwing the pointer there is enough. Not from the bar,
/// which is on the way.
fn from_the_edge(o: &Outline, (x, y): (f32, f32), wide: f32, reach: f32) -> (f32, f32) {
    if o.joint <= 0.0 || !(o.x0..o.x1).contains(&x) || !(o.y0..o.y1).contains(&y) {
        return (x, y);
    }
    match o.edge {
        Side::Top if o.y0 <= 0.5 => (x, y.max(reach)),
        Side::Left if o.x0 <= 0.5 => (x.max(reach), y),
        Side::Right if o.x1 >= wide - 0.5 => (x.min(wide - reach), y),
        _ => (x, y),
    }
}

/// The room of the content: the box without its round corners. All of it in a
/// capsule, which leaves a `pad` smaller than them: what is at its end is round
/// too, and the mark of the keyboard goes around it.
///
/// Of a pane of glass it is what is inside the outer part of its rim, where nothing is written:
/// no more than `AIR`, for its cards start there.
fn room(o: &Outline, pad: Option<f32>, rim: f32) -> [f32; 4] {
    /// Of a rim that is `glass::BAND` wide.
    const AIR: f32 = 0.40;
    let corner = if pad.is_some_and(|p| p < o.r * 0.3) { 0.0 } else { o.r * 0.3 };
    let corner = if rim > 0.0 { (rim * AIR).min(pad.unwrap_or(f32::MAX)) } else { corner };
    let d = |side: Side| if o.joint > 0.0 && o.edge == side { 0.0 } else { corner };
    [o.x0 + d(Side::Left), o.y0 + d(Side::Top), o.x1 - d(Side::Right), o.y1 - d(Side::Bottom)]
}

/// What the surface of the box covers from now on, if it has to change: room
/// for the whole way at once; cut to size when it gets there.
fn makes_room(was: Px, m: &Morph, drawn: &Drawn, moving: bool, screen: Px, scale: f32, now: Instant) -> Option<Px> {
    let fit = |d: &Drawn| snap(d.bounds().and(&screen), scale);
    let now_at = fit(drawn);
    let size = |r: &Px| i64::from(r.x1 - r.x0) * i64::from(r.y1 - r.y0);
    let inside = was.and(&now_at) == now_at;
    if inside && (moving || size(&was) <= size(&now_at) * 5 / 4) {
        return None;
    }
    let mut area = now_at;
    if moving {
        for outline in m.reach(now) {
            area = area.or(&fit(&Drawn { outline, ..*drawn }));
        }
    }
    if m.glides() {
        // It does not say how far it goes: some room each time.
        let more = (ROOM * scale) as i32;
        area = snap(Px { y0: area.y0 - more, y1: area.y1 + more, ..area }.and(&screen), scale);
    }
    Some(area)
}

/// Paint `d` over those parts of the pixels of `area`; `hands`: by several if it is
/// much, for who is in a hurry.
fn fill_box(px: &mut [u32], area: Px, dirty: &[Px], d: &Drawn, on: &Under, hands: bool) {
    let w = (area.x1 - area.x0).max(1) as usize;
    let dirty: Vec<Px> = dirty.iter().map(|r| r.and(&area)).filter(|r| !r.is_empty()).collect();
    let at = |x: i32, y: i32| (y - area.y0) as usize * w + (x - area.x0) as usize;
    let size = |r: &Px| (r.x1 - r.x0) as usize * (r.y1 - r.y0) as usize;
    let apart = || dirty.iter().enumerate().all(|(i, a)| dirty[..i].iter().all(|b| a.and(b).is_empty()));
    if !hands || d.through.behind == 0 && d.through.was.is_none() || dirty.iter().map(size).sum::<usize>() < MANY || px.len() < w * (area.y1 - area.y0).max(1) as usize || !apart() {
        for r in &dirty {
            d.paint_over(*r, on, |y, x, row| px[at(x, y)..at(x, y) + row.len()].copy_from_slice(row));
        }
        return;
    }
    // Glass takes its time: in strips, by several at once.
    let mut parts: Vec<Px> = Vec::new();
    for r in &dirty {
        // As high as what is looked at together, on the same rows of the output.
        let high = (MANY as i32 / 4 / (r.x1 - r.x0) / glass::BAND).max(1) * glass::BAND;
        let mut y = r.y0;
        while y < r.y1 {
            let to = ((y.div_euclid(high) + 1) * high).min(r.y1);
            parts.push(Px { y0: y, y1: to, ..*r });
            y = to;
        }
    }
    struct All(*mut u32);
    // SAFETY: each part writes to pixels of its own.
    unsafe impl Sync for All {}
    let all = All(px.as_mut_ptr());
    glass::hands::all(parts.len(), |i| {
        let all = &all;
        d.paint_over(parts[i], on, |y, x, row| {
            // SAFETY: inside `area`, that `px` has all of (looked at above), and no two
            // parts have a pixel in common: nor do the ones they are cut from.
            unsafe { std::ptr::copy_nonoverlapping(row.as_ptr(), all.0.add(at(x, y)), row.len()) }
        });
    });
}
/// Pixels from which on it is worth to wake somebody up.
const MANY: usize = 48_000;

impl Wl {
    fn part(&self, s: &Surf, above: bool) -> R<Part> {
        let (Role::Hosted(h), Some(c), Some(subs), Some(v)) =
            (&s.role, &self.compositor, &self.subcompositor, &self.viewporter)
        else {
            return Err("no subsurfaces".into());
        };
        let wl = c.create_surface(&self.qh, ());
        let none = c.create_region(&self.qh, ());
        wl.set_input_region(Some(&none));
        none.destroy();
        let sub = subs.get_subsurface(&wl, &h.wl, &self.qh, ());
        if above {
            sub.place_above(&s.wl);
        } else {
            sub.place_below(&s.wl);
        }
        let viewport = v.get_viewport(&wl, &self.qh, ());
        Ok(Part { wl, sub, viewport })
    }

    /// Whether panels can be composed here (else windows paint them).
    pub fn has_panels(&self) -> bool {
        self.hosts() && self.viewporter.is_some() && self.subcompositor.is_some()
    }

    fn layers(&self, s: &mut Surf) -> R<Layers> {
        // The box takes the pointer for the whole panel: it does not move.
        self.set_input(s, Some(Vec::new()), 1.0);
        Ok(Layers {
            back: self.part(s, false)?,
            veil: self.part(s, true)?,
            bufs: Vec::new(),
            area: Px::default(),
            shown: None,
            turning: None,
            brush: Brush::default(),
            ramp: None,
            veiled: None,
            mist: None,
            fade: None,
            blurred: None,
            crop: None,
            input: None,
            scale: 0.0,
        })
    }

    /// Stage one frame of the panel around the content `s`. True when anything
    /// changed: the host has to be committed.
    pub fn stage(&self, p: &mut Panel, s: &mut Surf, scene: Scene) -> R<bool> {
        let Scene { geom, monitor, scale, now, takes_input, fresh, .. } = scene;
        let Some(morph) = &p.morph else { return Ok(false) };
        let mut f = morph.frame(now);
        f.drawn.outline = corners(&f.drawn, p.target.as_ref());
        p.free = Some(f.drawn.outline);
        if f.drawn.on_bar && f.drawn.look.rim > 0.0 && f.drawn.outline.joint > 0.0 {
            f.drawn.outline = glass::held(f.drawn.outline, &p.isles);
        }
        if let Some(t) = &p.target {
            let boxed = p.layers.as_ref().and_then(|l| l.turning.as_ref()).is_some_and(|t| t.to.is_some());
            p.glass.next(t, &scene, f.share, boxed);
        }
        f.drawn = p.glass.through(f.drawn, f.share);
        if f.share.is_none() {
            p.run = None;
        }
        let glazed = f.drawn.through.behind != 0;
        if p.layers.is_none() {
            p.layers = Some(self.layers(s)?);
        }
        let l = p.layers.as_mut().expect("layers");
        // Before it sets off there is nothing to paint until what it is going to be over is there.
        let early = f.share.is_some_and(|k| k <= 0.0) && p.glass.waits();
        let mut changed = if early { self.ready_box(l)?; false } else { self.draw_box(l, morph, &f, monitor, scale, now, &p.glass, p.run)? };
        p.unboxed &= l.brush.works() || early;
        let blurs = p.glass.now.as_ref().is_some_and(|b| b.veil.is_some_and(|v| v.body < 1.0)).then_some(f.drawn.outline);
        if l.blurred != blurs {
            let parts: Vec<Px> = blurs.iter().flat_map(|o| glass::body_of(o, scale)).collect();
            changed |= self.blur_under(s, &parts)?;
            l.blurred = blurs;
        }

        // The content: hidden, it waits as one clear pixel (a corner of its
        // margin), uploaded already.
        let clip = room(&f.drawn.outline, p.pad, if glazed { f.drawn.look.rim } else { 0.0 });
        let at = (geom.x + f.shift.0, geom.y + f.shift.1);
        let shows = if f.veil < 1.0 { crop(at, (geom.w, geom.h), clip, scale, glazed).filter(|c| s.up.has(c.src)) } else { None };
        let o = &f.drawn.outline;
        let mid = (((o.x0 + o.x1) / 2.0 / scale) as i32, ((o.y0 + o.y1) / 2.0 / scale) as i32);
        let c = shows.unwrap_or(Crop { at: mid, size: (1, 1), src: (0.0, 0.0, 1.0, 1.0) });
        let slid = l.crop != Some(c);
        let level = (f.veil * 255.0).round() as u8;
        // Not while a part of it stays (`veil_from`).
        let fades = glazed && f.veil_from == (0.0, 0.0) && self.alpha.is_some();
        let strong = if fades && shows.is_some() { 255 - level } else { 255 };
        let faded = l.fade.as_ref().map_or(255, |f| f.level) != strong;
        if let Some(alpha) = self.alpha.as_ref().filter(|_| faded) {
            let one = l.fade.get_or_insert_with(|| Fade { alpha: alpha.get_surface(&s.wl, &self.qh, ()), level: 255 });
            one.alpha.set_multiplier((u32::MAX / 255) * u32::from(strong));
            one.level = strong;
        }
        if fresh || slid || faded {
            if let (Role::Hosted(h), Some(v)) = (&s.role, &s.viewport) {
                h.place_content(c.at);
                s.up.cut(v, c.src, c.size);
            }
            if !fresh && s.on_layer() {
                s.attach_again();
            }
            s.wl.commit();
            l.crop = Some(c);
            changed = true;
        }

        let veil = shows.filter(|_| level > 0 && !fades).and_then(|c| {
            let from = |edge: f32, by: f32, at: i32| if by > 0.0 { (((edge + by) / scale).ceil() as i32).max(at) } else { at };
            let (x, y) = (from(o.x0, f.veil_from.0, c.at.0), from(o.y0, f.veil_from.1, c.at.1));
            let (w, h) = (c.at.0 + c.size.0 - x, c.at.1 + c.size.1 - y);
            (w > 0 && h > 0).then_some(((x, y), (w, h), level))
        });
        let recolored = l.ramp.as_ref().is_none_or(|(_, c)| *c != f.drawn.look.fill);
        if !glazed && l.mist.take().is_some() {
            l.veiled = None;
            l.veil.wl.attach(None, 0, 0);
            l.veil.wl.commit();
            changed = true;
        }
        match veil {
            Some((at, size, level)) if glazed => {
                changed |= self.cover(l, &p.glass, (at, size, level), scale)?;
            }
            Some((at, size, level)) if l.veiled != veil || recolored || slid => {
                if recolored {
                    l.ramp = Some((self.ramp(f.drawn.look.fill)?, f.drawn.look.fill));
                }
                // Damaged every time, although its pixels are the same: Mutter
                // draws nothing again for a crop that moves inside a picture
                // (this one, or the content's below it), only for a size that
                // changes. The veil stood still from when the content stopped
                // sliding, and went all at once at the end.
                l.veil.wl.attach(l.ramp.as_ref().map(|(b, _)| &b.buffer), 0, 0);
                l.veil.wl.damage_buffer(0, 0, 256, 1);
                cut(&l.veil.viewport, (256, 1), (f64::from(level) + 0.25, 0.0, 0.5, 1.0), size);
                l.veil.sub.set_position(at.0, at.1);
                l.veil.wl.commit();
                l.veiled = veil;
                changed = true;
            }
            None if l.veiled.is_some() => {
                l.veil.wl.attach(None, 0, 0);
                l.veil.wl.commit();
                l.veiled = None;
                changed = true;
            }
            _ => {}
        }

        let to = p.target.as_ref().map(|t| t.outline).filter(|_| takes_input).map(|o| Px {
            x0: (o.x0 / scale).floor() as i32,
            y0: (o.y0 / scale).floor() as i32,
            x1: (o.x1 / scale).ceil() as i32,
            y1: (o.y1 / scale).ceil() as i32,
        });
        if let (true, Some(c)) = (l.input != to, &self.compositor) {
            let region = c.create_region(&self.qh, ());
            if let Some(r) = to {
                let (x, y) = l.origin(scale);
                region.add(r.x0 - x, r.y0 - y, r.x1 - r.x0, r.y1 - r.y0);
            }
            l.back.wl.set_input_region(Some(&region));
            region.destroy();
            l.back.wl.commit();
            l.input = to;
            changed = true;
        }
        Ok(changed)
    }

    /// The veil over the content of a pane of glass, as strong as `level`.
    fn cover(&self, l: &mut Layers, g: &Through, (at, size, level): Veil, scale: f32) -> R<bool> {
        let Some(b) = g.now.as_ref().or(g.was.as_ref()) else { return Ok(false) };
        let of = (b.id, l.area);
        let fresh = l.mist.as_ref().is_none_or(|m| m.of != of);
        if !fresh && l.veiled == Some((at, size, level)) {
            return Ok(false);
        }
        if fresh {
            let size = |v: i32| (v / glass::COARSE).max(1) as u32;
            let (w, h) = (size(l.area.x1 - l.area.x0), size(l.area.y1 - l.area.y0));
            let mut buf = ShmBuffer::new(self, w, h)?;
            glass::body(b, l.area, buf.pixels(), self.rgba);
            // The surface has one of these for as long as it lives.
            let alpha = l.mist.as_mut().and_then(|m| m.alpha.take()).or_else(|| Some(self.alpha.as_ref()?.get_surface(&l.veil.wl, &self.qh, ())));
            l.mist = Some(Mist { buf, of, alpha });
        }
        let m = l.mist.as_ref().expect("mist");
        // Without that, it is there or it is not.
        let there = m.alpha.is_some() || level >= 128;
        l.veil.wl.attach(there.then_some(&m.buf.buffer), 0, 0);
        if there {
            if let Some(a) = &m.alpha {
                a.set_multiplier((u32::MAX / 255) * u32::from(level));
            }
            // Of its small picture, in 1/256ths and never past the end.
            let axis = |at: i32, long: i32, from: i32, to: i32| {
                let most = f64::from(((to - from) / glass::COARSE).max(1));
                let part = |v: f64| (v / f64::from(glass::COARSE) * 256.0).floor() / 256.0;
                let from = part(f64::from(at as f32 * scale) - f64::from(from)).clamp(0.0, (most - 1.0).max(0.0));
                (from, part(f64::from(long as f32 * scale)).min(most - from).max(1.0 / 256.0))
            };
            let (w, h) = (((l.area.x1 - l.area.x0) / glass::COARSE).max(1), ((l.area.y1 - l.area.y0) / glass::COARSE).max(1));
            l.veil.wl.damage_buffer(0, 0, w, h);
            let ((x, w), (y, h)) = (axis(at.0, size.0, l.area.x0, l.area.x1), axis(at.1, size.1, l.area.y0, l.area.y1));
            cut(&l.veil.viewport, (m.buf.w, m.buf.h), (x, y, w, h), size);
            l.veil.sub.set_position(at.0, at.1);
        }
        l.veil.wl.commit();
        l.veiled = Some((at, size, level));
        Ok(true)
    }

    /// Draw the box where it is now: only what changed.
    #[allow(clippy::too_many_arguments)]
    fn draw_box(&self, l: &mut Layers, m: &Morph, f: &Frame, monitor: Rect, scale: f32, now: Instant, glass: &Through, run: Option<Run>) -> R<bool> {
        let screen = Px { x0: 0, y0: 0, x1: monitor.w as i32, y1: monitor.h as i32 };
        let moving = m.glides() || m.moving(now);
        // At another scale the same pixels are another place, and another size.
        if std::mem::replace(&mut l.scale, scale) != scale {
            (l.area, l.veiled) = (Px::default(), None);
        }
        if let Some(area) = makes_room(l.area, m, &f.drawn, moving, screen, scale, now) {
            l.area = area;
            l.bufs.clear();
            (l.shown, l.turning) = (None, None);
            l.brush = Brush::default();
            l.input = None;
            l.back.sub.set_position((area.x0 as f32 / scale).round() as i32, (area.y0 as f32 / scale).round() as i32);
        }
        if let Some(done) = self.turn_box(l, f, scale, glass, run)? {
            return Ok(done);
        }
        if l.shown == Some(f.drawn) {
            // One that was on its way is late.
            l.brush.at = None;
            return Ok(false);
        }
        if let Some(done) = self.behind_box(l, f, moving, scale, glass)? {
            return Ok(done);
        }
        let area = l.area;
        let (w, h) = ((area.x1 - area.x0).max(1) as u32, (area.y1 - area.y0).max(1) as u32);
        let (i, fresh) = self.free_box(l)?;
        // Whole pictures were put in the others: what they miss of this one nobody notes.
        l.bufs.iter_mut().filter(|(_, had)| had.is_none()).for_each(|(b, _)| b.missed(None));
        let (buf, had) = &mut l.bufs[i];
        let swapped = Drawn { look: f.drawn.look.swapped(), ..f.drawn };
        // A new one is clear already: only what there is in it.
        let dirty = had.as_ref().map_or_else(|| vec![if fresh { f.drawn.bounds() } else { area }], |d| d.dirty(&f.drawn));
        fill_box(buf.pixels(), area, &dirty, if self.rgba { &swapped } else { &f.drawn }, &glass.under(&f.drawn, scale, self.rgba), true);
        *had = Some(f.drawn);
        buf.take_stale();
        buf.busy.store(true, Ordering::Release);
        l.back.wl.attach(Some(&buf.buffer), 0, 0);
        match &l.shown {
            Some(d) => {
                for r in d.dirty(&f.drawn).iter().map(|r| r.and(&area)).filter(|r| !r.is_empty()) {
                    l.back.wl.damage_buffer(r.x0 - area.x0, r.y0 - area.y0, r.x1 - r.x0, r.y1 - r.y0);
                }
            }
            None => {
                l.back.wl.damage_buffer(0, 0, w as i32, h as i32);
                let lg = |v: u32| ((v as f32 / scale).round() as i32).max(1);
                l.back.viewport.set_destination(lg(w), lg(h));
            }
        }
        l.back.wl.commit();
        l.shown = Some(f.drawn);
        if !moving {
            // Settled: one buffer is enough, the one it shows.
            let keep = l.bufs.swap_remove(i);
            l.bufs = vec![keep];
        }
        Ok(true)
    }

    /// A buffer of the box that the compositor is not reading, and if it is new.
    fn free_box(&self, l: &mut Layers) -> R<(usize, bool)> {
        if let Some(i) = l.bufs.iter().position(|(b, _)| !b.is_busy()) {
            return Ok((i, false));
        }
        let size = |a: i32, b: i32| (b - a).max(1) as u32;
        l.bufs.push((ShmBuffer::new(self, size(l.area.x0, l.area.x1), size(l.area.y0, l.area.y1))?, None));
        Ok((l.bufs.len() - 1, true))
    }

    /// One more buffer for a box that is about to turn, that goes frame after frame: the memory of
    /// each is as much as some frames, and it is found before the first of them.
    fn ready_box(&self, l: &mut Layers) -> R<()> {
        let Some(t) = l.turning.as_ref().filter(|_| l.bufs.iter().filter(|(b, _)| !b.is_busy()).count() < 2) else { return Ok(()) };
        let size = |a: i32, b: i32| (b - a).max(1) as u32;
        let b = ShmBuffer::new(self, size(l.area.x0, l.area.x1), size(l.area.y0, l.area.y1))?;
        if b.seen().len() == t.from.seen().len() {
            elsewhere(b.finds());
            l.bufs.push((b, None));
        }
        Ok(())
    }

    /// Show buffer `i` of the box, that is `d` and changed there (of its area).
    fn show_box(l: &mut Layers, i: usize, d: Drawn, rects: &[recolor::Area]) {
        let b = &l.bufs[i].0;
        b.busy.store(true, Ordering::Release);
        l.back.wl.attach(Some(&b.buffer), 0, 0);
        for (x, y, w, h) in rects {
            l.back.wl.damage_buffer(*x as i32, *y as i32, *w as i32, *h as i32);
        }
        l.back.wl.commit();
        l.shown = Some(d);
    }

    /// The box where it is, on its way to another look: a mix of two pictures that
    /// are painted once, or the ink of one that drains over the other. None: it is
    /// painted as always (it moves too, or it is ink all along).
    fn turn_box(&self, l: &mut Layers, f: &Frame, scale: f32, glass: &Through, run: Option<Run>) -> R<Option<bool>> {
        let whole = (0, 0, (l.area.x1 - l.area.x0).max(1) as usize, (l.area.y1 - l.area.y0).max(1) as usize);
        let Some(k) = f.share else {
            // It is there: the picture it went to is the one of now.
            let Some((d, px)) = l.turning.take().and_then(|t| t.to).filter(|(d, _)| but_behind(d) == but_behind(&f.drawn)) else { return Ok(None) };
            let i = self.free_box(l)?.0;
            l.bufs[i].0.pixels().copy_from_slice(&px);
            l.bufs[i].0.take_stale();
            l.bufs[i].1 = Some(d);
            Self::show_box(l, i, d, &[whole]);
            let keep = l.bufs.swap_remove(i);
            l.bufs = vec![keep];
            // The last picture behind it is still on its way (`behind_box`).
            if let Some(on) = glass.now.as_ref().filter(|b| d != f.drawn && b.id == f.drawn.through.behind && !l.brush.works()) {
                l.brush.paint(Job { drawn: f.drawn, area: l.area, on: on.clone(), scale, rgba: self.rgba });
            }
            return Ok(Some(true));
        };
        let still = |a: &Drawn, b: &Drawn| (a.outline, a.lift, a.alpha, a.hole, a.on_bar) == (b.outline, b.lift, b.alpha, b.hole, b.on_bar) && (a.through.swell, a.through.glow) == (b.through.swell, b.through.glow);
        if !l.shown.as_ref().is_some_and(|d| still(d, &f.drawn)) || (run.is_none() && glass.now.is_none() && glass.was.is_none()) {
            l.turns_no_more();
            return Ok(None);
        }
        if l.turning.is_none() {
            // From what shows, whatever that is.
            let shown = l.shown;
            let Some(i) = l.bufs.iter().position(|(_, had)| *had == shown) else { return Ok(None) };
            let from = l.bufs.swap_remove(i).0;
            for (b, had) in &mut l.bufs {
                *had = None;
                b.missed(None);
            }
            l.turning = Some(Turning { from, to: None, at: 0.0 });
            l.brush = Brush::default();
        }
        let id = glass.now.as_ref().map_or(0, |b| b.id);
        let end = Drawn { look: f.end, through: shape::Through { behind: id, was: None, ..f.drawn.through }, ..f.drawn };
        let t = l.turning.as_mut().expect("turning");
        // While it waits, a big one is painted by somebody else; and once it is on its way so is
        // another picture behind it, that comes in where the change already went over.
        let mut anew = false;
        let had = t.to.as_ref().map(|(d, _)| *d);
        let on = glass.now.as_ref().filter(|_| whole.2 * whole.3 >= BIG && had != Some(end) && (k <= 0.0 || had.is_some_and(|d| but_behind(&d) == but_behind(&end))));
        if let Some(on) = on {
            if let Some(Made { drawn, px, .. }) = l.brush.done().filter(|m| but_behind(&m.drawn) == but_behind(&end)) {
                t.to = Some((drawn, Arc::unwrap_or_clone(px)));
                anew = true;
            }
            if t.to.as_ref().is_none_or(|(d, _)| *d != end) && !l.brush.works() {
                l.brush.paint(Job { drawn: end, area: l.area, on: on.clone(), scale, rgba: self.rgba });
            }
        } else if t.to.as_ref().is_none_or(|(d, _)| *d != end) {
            anew = true;
            let mut px = vec![0u32; whole.2 * whole.3];
            let drawn = if self.rgba { Drawn { look: end.look.swapped(), ..end } } else { end };
            fill_box(&mut px, l.area, &[l.area], &drawn, &Under { now: glass.now.as_deref(), scale, rgba: self.rgba, ..Under::default() }, true);
            t.to = Some((end, px));
        }
        if k <= 0.0 {
            // Not yet: only what it is going to be is ready.
            if !anew {
                self.ready_box(l)?;
            }
            return Ok(Some(false));
        }
        let changed: Vec<recolor::Area> = match run.filter(|_| !anew || t.at <= 0.0) {
            Some(run) => run.changes(t.at, k, (l.area.x0, l.area.y0), whole).into_iter().collect(),
            None => vec![whole],
        };
        t.at = k;
        for (b, had) in &mut l.bufs {
            b.missed(Some(&changed));
            *had = None;
        }
        let i = self.free_box(l)?.0;
        let (b, had) = &mut l.bufs[i];
        // Only the one that shows: another change may start from it.
        *had = Some(f.drawn);
        let parts = b.take_stale().unwrap_or_else(|| vec![whole]);
        let t = l.turning.as_ref().expect("turning");
        let (old, new) = (t.from.seen(), bytes_of(&t.to.as_ref().expect("painted").1));
        for (x, y, w, h) in parts {
            match run {
                Some(run) => run.draw(k, &Pair { old, new, at: (l.area.x0, l.area.y0), wide: whole.2, over: false }, (x, y, w, h), b.bytes(), whole.2, (0, 0)),
                None => {
                    let line = whole.2 * 4;
                    let share = (k.clamp(0.0, 1.0) * f32::from(recolor::WHOLE)) as u16;
                    crew::each(crew::bands(&mut b.bytes()[y * line..(y + h) * line], line, whole.2 * h), |(from, some)| {
                        let at = (y + from) * line..(y + from) * line + some.len();
                        recolor::mix(some, &old[at.clone()], &new[at], share);
                    });
                }
            }
        }
        Self::show_box(l, i, f.drawn, &changed);
        Ok(Some(true))
    }

    /// The box is still and there is another picture behind it: a big one is
    /// painted by somebody else, and until it is there it shows the last one. None:
    /// it is painted here.
    fn behind_box(&self, l: &mut Layers, f: &Frame, moving: bool, scale: f32, glass: &Through) -> R<Option<bool>> {
        let whole = (0, 0, (l.area.x1 - l.area.x0).max(1) as usize, (l.area.y1 - l.area.y0).max(1) as usize);
        let same = but_behind;
        let only_behind = l.shown.as_ref().is_some_and(|d| same(d) == same(&f.drawn) && d.through.behind != 0);
        let Some(on) = glass.now.as_ref().filter(|b| !moving && only_behind && whole.2 * whole.3 >= BIG && b.id == f.drawn.through.behind) else {
            l.brush = Brush::default();
            return Ok(None);
        };
        let mut shows = false;
        if let Some(Made { drawn, px, rows }) = l.brush.done().filter(|m| same(&m.drawn) == same(&f.drawn)) {
            let shown = l.shown;
            for (b, had) in &mut l.bufs {
                if had.is_some() && *had != shown {
                    b.missed(None);
                }
                *had = None;
                b.missed(Some(&rows));
            }
            let i = self.free_box(l)?.0;
            let (b, had) = &mut l.bufs[i];
            for (_, y, w, h) in b.take_stale().unwrap_or_else(|| vec![whole]) {
                let at = y * whole.2..y * whole.2 + w * h;
                b.pixels()[at.clone()].copy_from_slice(&px[at]);
            }
            *had = Some(drawn);
            l.brush.last = Some(px);
            Self::show_box(l, i, drawn, &rows);
            shows = true;
        }
        if l.shown != Some(f.drawn) && !l.brush.works() {
            l.brush.paint(Job { drawn: f.drawn, area: l.area, on: on.clone(), scale, rgba: self.rgba });
        }
        Ok(Some(shows))
    }

    fn ramp(&self, c: Color) -> R<ShmBuffer> {
        let mut b = ShmBuffer::new(self, 256, 1)?;
        for (i, p) in b.pixels().iter_mut().enumerate() {
            let k = |v: u8| (u32::from(v) * i as u32 / 255) as u8;
            *p = u32::from_le_bytes(if self.rgba { [k(c.r), k(c.g), k(c.b), i as u8] } else { [k(c.b), k(c.g), k(c.r), i as u8] });
        }
        Ok(b)
    }
}

impl Layers {
    pub fn is(&self, id: &wayland_client::backend::ObjectId) -> bool {
        use wayland_client::Proxy;
        self.back.wl.id() == *id
    }

    /// It is not on its way any more: what it showed is a buffer as the others.
    fn turns_no_more(&mut self) {
        let Some(Turning { mut from, at, .. }) = self.turning.take() else { return };
        // On its way another one is the one that shows.
        let had = self.shown.filter(|_| at <= 0.0);
        if had.is_none() {
            from.missed(None);
        }
        self.bufs.push((from, had));
    }

    fn origin(&self, scale: f32) -> (i32, i32) {
        ((self.area.x0 as f32 / scale).round() as i32, (self.area.y0 as f32 / scale).round() as i32)
    }

    /// Where its surface starts, physical: pointer events come from there.
    pub fn at(&self) -> (i32, i32) {
        (self.area.x0, self.area.y0)
    }
}

/// A panel without a compositor (`views::notch::garbage`): a window of the app
/// goes through the steps of the engine, whatever it has in it and whenever it
/// changes, and what `stage` would show at each moment is checked.
#[cfg(test)]
#[derive(Default)]
pub(crate) struct Rehearsal {
    panel: Option<Panel>,
    geom: Rect,
    area: Px,
    px: Vec<u32>,
    had: Option<Drawn>,
    /// When its content came: nothing is shown before that.
    since: Option<Instant>,
    /// Its box is, though: it moves while the content of another page waits.
    pub box_first: bool,
}

#[cfg(test)]
impl Rehearsal {
    /// The window was viewed: `el` is laid out on `monitor`. False: it has no
    /// panel.
    pub fn view<M>(&mut self, cx: &mut super::super::layout::Ctx, mut el: Element<M>, monitor: Rect, scale: super::super::scale::Scale, now: Instant) -> bool {
        scale.element(&mut el);
        cx.scale = scale;
        Panel::declare(&mut self.panel, &mut el);
        let vs = super::super::state::ViewState::default();
        let node = super::super::layout::Layouter::new(cx, &vs).layout(&el, monitor.w as f32, monitor.h as f32);
        let Some(p) = self.panel.as_mut() else { return false };
        // A new page waits until the last one is covered.
        let mut at = now;
        while !p.follow(&el, &node, scale.factor(), at) {
            at += Duration::from_millis(20);
            assert!(at < now + Duration::from_secs(5), "its content never comes: {:?}", p.morph);
        }
        let kind = WindowKind::Overlay { rect: None, close_on_outside: true, click_through: false };
        let r = on_grid(super::super::x11::crop_rect(&kind, &el, &node, monitor.w, monitor.h), &kind, scale.factor());
        self.geom = Rect { x: r.x as i32, y: r.y as i32, w: r.w as u32, h: r.h as u32 };
        match &mut p.morph {
            Some(m) => m.painted(at),
            None => p.morph = p.target.clone().map(|t| Morph::open(t, transition::motion(), at)),
        }
        self.since = Some(if self.box_first && self.had.is_some() { now } else { at });
        cx.scale = Default::default();
        cx.end_frame();
        true
    }

    pub fn goes(&self) -> Option<Outline> {
        self.panel.as_ref()?.target.as_ref().map(|t| t.outline)
    }

    pub fn glides(&self) -> bool {
        self.panel.as_ref().and_then(|p| p.morph.as_ref()).is_some_and(Morph::glides)
    }

    pub fn close(&mut self, now: Instant) {
        if let Some(m) = self.panel.as_mut().and_then(|p| p.morph.as_mut()) {
            m.close(transition::motion(), now);
        }
    }

    /// What it shows at `now`. False: it is still.
    pub fn frame(&mut self, monitor: Rect, scale: f32, whole: bool, now: Instant) -> bool {
        let now = self.since.map_or(now, |t| now.max(t));
        let Some(p) = &mut self.panel else { return false };
        let Some(m) = &p.morph else { return false };
        let f = m.frame(now);
        let at = (self.geom.x + f.shift.0, self.geom.y + f.shift.1);
        let far = 4.0 * (monitor.w + monitor.h) as f32 + 4096.0;
        assert!(f.drawn.outline.array().iter().all(|v| v.is_finite() && v.abs() < far), "{f:?}");
        assert!([Some(f.drawn.outline), f.drawn.hole.map(|h| h.0)].into_iter().flatten().all(|o| o.x1 >= o.x0 && o.y1 >= o.y0), "{f:?} of {m:?}");
        assert!([f.veil, f.drawn.alpha, f.drawn.lift].iter().all(|v| (-0.01..=1.01).contains(v)), "{f:?}");
        if let Some(c) = crop(at, (self.geom.w, self.geom.h), room(&f.drawn.outline, p.pad, 0.0), scale, false) {
            let (x, y, w, h) = c.src;
            assert!(x >= 0.0 && y >= 0.0 && w > 0.0 && h > 0.0, "{c:?}");
            assert!(x + w <= f64::from(self.geom.w) && y + h <= f64::from(self.geom.h), "{c:?} of {:?}", self.geom);
        }
        let screen = Px { x0: 0, y0: 0, x1: monitor.w as i32, y1: monitor.h as i32 };
        let moving = m.glides() || m.moving(now);
        if let Some(area) = makes_room(self.area, m, &f.drawn, moving, screen, scale, now) {
            (self.area, self.had) = (area, None);
            self.px = vec![0; (area.x1 - area.x0).max(1) as usize * (area.y1 - area.y0).max(1) as usize];
        }
        let dirty = self.had.as_ref().map_or_else(|| vec![self.area], |d| d.dirty(&f.drawn));
        fill_box(&mut self.px, self.area, &dirty, &f.drawn, &Under::default(), false);
        self.had = Some(f.drawn);
        if whole {
            let mut all = vec![0; self.px.len()];
            fill_box(&mut all, self.area, &[self.area], &f.drawn, &Under::default(), false);
            assert!(all == self.px, "a part of the box was left as it was: {f:?}");
        }
        p.rests = !moving;
        moving
    }

    /// What its last frame has painted, and where (physical).
    pub fn shown(&self) -> Option<(Px, &[u32], Drawn)> {
        Some((self.area, &self.px, self.had?))
    }

    /// It does not move any more: it is where the tree has it.
    pub fn settled(&self) -> Result<(), String> {
        let Some((p, d)) = self.panel.as_ref().zip(self.had) else { return Ok(()) };
        let Some(t) = &p.target else { return Ok(()) };
        let (is, to) = (d.outline.array(), Outline::from_array(t.outline.array(), t.from).array());
        let same = is.iter().zip(to).all(|(a, b)| (a - b).abs() < 0.51);
        if same { Ok(()) } else { Err(format!("{} stays at {is:?}, not at {to:?}", p.shape.page)) }
    }
}

#[cfg(test)]
mod tests {
    use super::super::wl::within;
    use super::*;

    /// Where it goes back to a bar that is at both sides of it, its arcs end with it.
    #[test]
    fn its_arcs_are_as_big_as_it_is_out_of_the_bar() {
        let o = |deep: f32, shelf: f32| Outline { x0: 100.0, y0: 0.0, x1: 500.0, y1: deep, r: 25.0, joint: 20.0, edge: Side::Top, shelf: [shelf; 2] };
        assert_eq!(under(o(600.0, 50.0), 20.0), o(600.0, 50.0));
        assert_eq!(under(o(58.0, 50.0), 20.0).joint, 8.0);
        assert!((0.001..0.1).contains(&under(o(50.0, 50.0), 20.0).joint), "it hangs until the end");
        // Out of the edge of the screen, or of ink, as it was.
        assert_eq!(under(o(50.0, 0.0), 20.0), o(50.0, 0.0));
        assert_eq!(under(o(50.0, 50.0), 0.0), o(50.0, 50.0));
    }

    /// At a side it is as round as the notch until it is gone, and in ink as it was.
    #[test]
    fn it_ends_in_the_corner_of_the_notch() {
        let color = Color { r: 1, g: 2, b: 3, a: 255 };
        let look = |rim: f32| Look { fill: color, border: (0.0, color), ring: (0.0, color), shadow: None, rim };
        let out = |edge: Side, deep: f32| Outline { x0: 53.0, y0: 500.0, x1: 53.0 + deep, y1: 620.0, r: deep.min(30.0), joint: deep.min(20.0), edge, shelf: [0.0; 2] };
        let target = |edge: Side, rim: f32| Target {
            outline: out(edge, 800.0),
            look: look(rim),
            home: Outline { r: 30.0, ..out(edge, 0.0) },
            merges: true,
            page: "dash".into(),
            still: None,
            on_bar: true,
            slide: 0.0,
            from: edge,
            glides: false,
        };
        let r = |edge: Side, rim: f32, deep: f32| {
            let d = Drawn { outline: out(edge, deep), look: look(rim), lift: 1.0, alpha: 1.0, hole: None, on_bar: true, through: Default::default() };
            corners(&d, Some(&target(edge, rim))).r
        };
        assert_eq!([800.0, 40.0, 12.0, 1.0].map(|d| r(Side::Left, 11.0, d)), [30.0; 4]);
        assert_eq!([40.0, 12.0, 1.0].map(|d| r(Side::Left, 0.0, d)), [30.0, 12.0, 1.0]);
        assert_eq!(r(Side::Top, 11.0, 12.0), 12.0);
    }

    #[test]
    fn grids_of_the_usual_scales() {
        assert_eq!(grid(1.0), Some((1, 1)));
        assert_eq!(grid(1.25), Some((5, 4)));
        assert_eq!(grid(1.6), Some((8, 5)));
        assert_eq!(grid(1.5), Some((3, 2)));
        assert_eq!(grid(4.0 / 3.0), Some((4, 3)));
        assert_eq!(grid(1.234_567), None);
        let r = snap(Px { x0: 101, y0: 0, x1: 203, y1: 51 }, 1.25);
        assert_eq!(r, Px { x0: 100, y0: 0, x1: 205, y1: 55 });
    }

    #[test]
    fn a_still_content_is_shown_whole_and_exact() {
        let c = crop((100, 50), (500, 250), [0.0, 0.0, 9000.0, 9000.0], 1.25, false).unwrap();
        assert_eq!(c, Crop { at: (80, 40), size: (400, 200), src: (0.0, 0.0, 500.0, 250.0) });
    }

    #[test]
    fn a_cut_content_keeps_its_pixels_in_place() {
        for (scale, whole) in [1.0, 1.25, 1.6, 1.5, 1.234].into_iter().flat_map(|s| [(s, false), (s, true)]) {
            for i in 0..200 {
                let at = (i * 7 - 300, i % 40);
                let clip = [i as f32 * 1.37, 3.3, 900.0 - i as f32 * 2.1, 400.7];
                let Some(c) = crop(at, (700, 333), clip, scale, whole) else { continue };
                let s = f64::from(scale);
                assert!(c.src.0 >= 0.0 && c.src.0 + c.src.2 <= 700.0 && c.src.1 + c.src.3 <= 333.0, "{c:?}");
                assert!((f64::from(c.at.0) * s - f64::from(at.0) - c.src.0).abs() < 0.02, "{scale} {i} {c:?}");
                assert!((c.src.2 - f64::from(c.size.0) * s).abs() < 0.03, "{scale} {i} {c:?}");
                // On glass each is whole pixels of both: nothing of what is written is resampled.
                let more = grid(scale).filter(|_| whole).map_or(0.0, |(p, _)| f64::from(p));
                // (What is shorter than a step of the two is as it is.)
                if more > 0.0 && f64::from(c.size.0) * s > 2.0 * more {
                    assert!([c.src.0, c.src.1, c.src.2, c.src.3].iter().all(|v| (v - v.round()).abs() < 0.02), "{scale} {i} {c:?}");
                }
                assert!(f64::from(c.at.0) * s >= f64::from(clip[0]) - more - 0.02);
            }
        }
    }

    /// The output has another scale while a menu is open, or another page is painted and waits:
    /// its window has another size at once, and its pixels come later. A part that is past the
    /// end of the pixels there are ends the bar (`wp_viewport`: "Box doesn't fit"), so whatever
    /// is asked, that is not what is told.
    #[test]
    fn no_part_is_past_the_end_of_the_pixels_there_are() {
        let in_them = |(wide, high): (u32, u32), (x, y, w, h): (f64, f64, f64, f64)| x >= 0.0 && y >= 0.0 && w > 0.0 && h > 0.0 && x + w <= f64::from(wide) && y + h <= f64::from(high);
        let to = |v: i32, by: f32| (v as f32 * by) as i32;
        let (px, scales) = ((560u32, 700u32), [1.0, 1.25, 4.0 / 3.0, 1.5, 1.6, 2.0, 1.234]);
        let (mut past, mut same) = (0, 0);
        for (was, is) in scales.into_iter().flat_map(|a| scales.map(|b| (a, b))) {
            // As its window is at the new scale, some of it covered.
            let by = is / was;
            let (at, size) = ((to(1500, by), to(60, by)), (to(560, by) as u32, to(700, by) as u32));
            for (whole, more) in [(false, 0.0), (true, 0.0), (false, 300.0), (true, 300.0)] {
                let clip = [at.0 as f32 + 3.0 + more, at.1 as f32 + more, (at.0 + size.0 as i32) as f32 - 3.0, (at.1 + size.1 as i32) as f32 - 3.0];
                let Some(c) = crop(at, size, clip, is, whole) else { continue };
                let told = within(px, c.src);
                assert!(in_them(px, told), "{was} to {is}: {told:?}");
                // What is right is told as it is.
                assert_eq!(in_them(px, c.src), told == c.src, "{was} to {is}: {:?}, {told:?}", c.src);
                (past, same) = (past + i32::from(told != c.src), same + i32::from(told == c.src));
            }
        }
        assert!(past > 20 && same > 20, "{past} {same}");
        for odd in [f64::NAN, f64::INFINITY, -1.0, 0.0, 0.3, 1e9] {
            for px in [(1, 1), (256, 1), (3000, 2000), (0, 0)] {
                let told = within(px, (odd, 1.0, odd, odd));
                assert!(in_them((px.0.max(1), px.1.max(1)), told), "{odd} of {px:?}: {told:?}");
                // The protocol has 1/256ths, and rounds what has more.
                assert!([told.0, told.1, told.2, told.3].iter().all(|v| (v * 256.0).fract() == 0.0), "{told:?}");
            }
        }
        // Each step of the ramp of the veil is in it.
        assert!((0..=255u8).map(|l| (f64::from(l) + 0.25, 0.0, 0.5, 1.0)).all(|p| within((256, 1), p) == p));
    }

    /// Nobody tells a viewport what to show by itself: only `cut`, that knows the pixels.
    #[test]
    fn only_one_tells_a_viewport_what_to_show() {
        let all = [include_str!("panel.rs"), include_str!("wl.rs"), include_str!("normal.rs"), include_str!("../wayland.rs")];
        let found: usize = all.iter().map(|s| s.matches(concat!(".set_sou", "rce(")).count()).sum();
        assert_eq!(found, 1, "in `cut`");
    }

    /// Whoever throws the pointer at the edge of the screen gets to what is
    /// next to it: in what hangs from there, and not in its curves.
    #[test]
    fn the_edge_of_the_screen_is_the_first_row_of_a_panel() {
        let hung = |x: f32, y: f32, w: f32, h: f32, edge| Outline::of(RectF::new(x, y, w, h), 24.0, 16.0, edge);
        let at = |o: Outline, at| from_the_edge(&o, at, 1600.0, 12.0);
        let top = hung(400.0, 0.0, 800.0, 400.0, Side::Top);
        assert_eq!([at(top, (500.0, 0.0)), at(top, (500.0, 30.0)), at(top, (390.0, 0.0))], [(500.0, 12.0), (500.0, 30.0), (390.0, 0.0)]);
        let right = hung(1530.0, 300.0, 70.0, 360.0, Side::Right);
        assert_eq!([at(right, (1599.0, 400.0)), at(right, (1540.0, 400.0))], [(1588.0, 400.0), (1540.0, 400.0)]);
        assert_eq!(at(hung(0.0, 300.0, 70.0, 360.0, Side::Left), (0.0, 400.0)), (12.0, 400.0));
        // From the bar, or floating, the pointer is where it is.
        for o in [hung(400.0, 44.0, 300.0, 400.0, Side::Top), Outline { joint: 0.0, ..top }] {
            assert_eq!(at(o, (500.0, 45.0)), (500.0, 45.0));
            assert_eq!(at(o, (500.0, 1.0)), (500.0, 1.0));
        }
    }

    /// What a capsule has at 6 px of its edge is shown whole, with a ring of
    /// 4 px around it; a panel keeps its corners free.
    #[test]
    fn a_round_button_in_a_capsule_is_not_cut() {
        let o = Outline::of(RectF::new(100.0, 400.0, 348.0, 60.0), 30.0, 0.0, Side::Top);
        assert_eq!(room(&o, Some(6.0), 0.0), [100.0, 400.0, 448.0, 460.0]);
        assert_eq!(room(&o, None, 0.0), [109.0, 409.0, 439.0, 451.0]);
        assert_eq!(room(&o, Some(16.0), 0.0), room(&o, None, 0.0));
        // Of glass, inside its rim; and what is nearer than that is shown too.
        assert_eq!(room(&o, None, 10.0), [104.0, 404.0, 444.0, 456.0]);
        assert_eq!(room(&o, Some(3.0), 10.0), [103.0, 403.0, 445.0, 457.0]);
    }

    #[test]
    fn nothing_left_shows_nothing() {
        assert_eq!(crop((100, 0), (50, 50), [200.0, 0.0, 300.0, 50.0], 1.25, false), None);
    }

    #[test]
    fn a_tab_stays_from_page_to_page_and_a_row_does_not() {
        use crate::ui;
        let page = |tab: &str, row: &str| {
            let rows = ui::column(vec![ui::row(vec![ui::spacer()]).key(row.to_owned())]);
            ui::row(vec![ui::row(vec![ui::spacer()]).key(tab.to_owned()), rows])
        };
        let (a, b): (Element<()>, Element<()>) = (page("tab", "network"), page("tab", "device"));
        assert!(stays(&a, &b, &[0, 0]));
        assert!(!stays(&a, &b, &[1, 0, 0]) && !stays(&a, &b, &[1]) && !stays(&a, &b, &[]));
        // Another kind of page, with nothing there.
        assert!(!stays(&a, &ui::spacer(), &[0, 0]));
    }

    /// From the dark to the light with a page open: the pane does not turn light before what
    /// is written on it does.
    #[test]
    fn a_pane_is_of_the_theme_of_its_words() {
        use super::super::super::glass::Recipe;
        const OUT: &str = "words-1";
        let behind = |light: bool| Arc::new(Behind::flat(0xff80_8080, (64, 64), (0, 0), &Recipe { light, ..Recipe::default() }, None));
        let o = Outline { x0: 8.0, y0: 0.0, x1: 56.0, y1: 40.0, r: 8.0, joint: 0.0, edge: Side::Top, shelf: [0.0; 2] };
        let look = Look { fill: Color::hex(0), border: (0.0, Color::hex(0)), ring: (0.0, Color::hex(0)), shadow: None, rim: 10.0 };
        let target = Target { outline: o, look, home: o, merges: false, page: "a".into(), still: None, on_bar: false, slide: 0.0, from: Side::Top, glides: false };
        let all = Rect { x: 0, y: 0, w: 64, h: 64 };
        let scene = |waits: bool| Scene { output: OUT, window: "page", geom: all, monitor: all, scale: 1.0, now: Instant::now(), takes_input: false, fresh: false, waits, ink: None };
        let drawn = Drawn { outline: o, look, lift: 1.0, alpha: 1.0, hole: None, on_bar: false, through: Default::default() };
        let (dark, light) = (behind(false), behind(true));
        let mut g = Through::default();
        let mut shows = |waits: bool, share: Option<f32>| {
            g.next(&target, &scene(waits), share, false);
            let d = g.through(drawn, share);
            (d.through.behind, d.through.was)
        };
        glass::put(OUT, None, Some(dark.clone()));
        assert_eq!(shows(false, None), (dark.id, None));
        // The light one comes before the page is painted, and before it sets off.
        glass::put(OUT, None, Some(light.clone()));
        assert_eq!(shows(true, None), (dark.id, None));
        assert_eq!(shows(true, Some(0.0)), (dark.id, None));
        assert_eq!(shows(false, Some(0.3)), (light.id, Some((dark.id, 0.3))));
        assert_eq!(shows(false, None), (light.id, None));
        glass::put(OUT, None, None);
    }

    #[test]
    fn it_knows_when_it_turned_to_another_page() {
        use super::super::super::shape::Home;
        use crate::ui;
        let tree = |page: &str| {
            let mut e: Element<()> = ui::row(vec![]);
            let home = Home { x: 0.0, y: 0.0, w: 10.0, h: 10.0, radius: 0.0, merges: false };
            let shape = Shape { home, from: Side::Top, page: page.into(), still: None, lands: None, glides: false, on_bar: false, shelf: [0.0; 2], tips: false };
            // Only what has a background is a box to draw apart.
            (e.shape, e.style.background) = (Some(Box::new(shape)), Some(ui::Color::hex(0)));
            e
        };
        let mut slot = None;
        assert!(!Panel::declare(&mut slot, &mut tree("a")));
        assert!(!Panel::declare(&mut slot, &mut tree("a")));
        assert!(Panel::declare(&mut slot, &mut tree("b")));
        assert!(!Panel::declare(&mut slot, &mut ui::spacer::<()>()));
    }
}
