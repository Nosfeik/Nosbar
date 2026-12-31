//! Wayland backend and event loop (wlr-layer-shell, wl_shm).
//!
//! The same engine as `x11.rs` (layout, paint, damage, transitions, input
//! paths), on Wayland surfaces: docks are layer surfaces anchored to their
//! edge with an exclusive zone, popups and dialogs overlay layer surfaces,
//! normal windows xdg toplevels. Coordinates stay physical and relative to
//! the bar's output; a surface is placed with layer-shell margins.
//!
//! One thread: `poll()` on the Wayland socket and on the bus wake pipe.
//! Each window keeps a copy of its pixels as the compositor takes them; a frame diffs the damaged
//! region into it and commits once per frame callback with `damage_buffer`.

mod blur;
mod data;
mod normal;
mod panel;
mod rings;
mod shown;
mod wl;

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use tiny_skia::Pixmap;
use wayland_client::backend::ObjectId;
use wayland_client::EventQueue;

use super::element::{
    Chord, Element, KeyPress, Kind, Pointer, PointerPhase, ScrollDir, ShortcutKey, ShortcutStep,
};
use super::glass;
use super::hash::{frame_hash_with_path, layout_hash};
use super::field::{self, Done, Fields};
use super::frames::{self, Drawn};
use super::keys::{Key, Keyboard};
use super::layout::{
    content_rects, element_at, hit_test, knob_len, node_at, Ctx, LNode, Layouter,
};
use super::paint::Painter;
use super::state::{Path, ViewState};
use super::transition::{self, Anim, FrameClock, Snapshot, Transition};
use super::x11::{
    crop_rect, drain_pipe, dump_keys, find_input, first_autofocus, grabs_keyboard, is_normal, keys_dir, log_end,
    log_start, path_has_style, reusable, spawn, step_note, step_time, timings, upload_regions, wake_pipe, Held, IRect,
    BLINK, REBUILD_MARGIN, REGRAB_FIRST, SCROLL_STEP,
};
use super::morph::Morph;
use super::recolor::{self, Pace, Recolor, Way};
use super::scale::Scale;
use super::press::{self, Press};
use super::{App, ClipData, Edge, Effect, Rect, Screen, WindowKind, WindowSpec};
use panel::{on_grid, Panel, Scene};
#[cfg(test)]
pub(crate) use panel::Rehearsal;
use wl::{e, layer_spec, CursorShape, Ev, Fade, Surf, Wl, R};

pub(super) use wl::output_scale;

/// Cursor over a hit path: a text cursor over text fields, a hand over what
/// takes clicks (the deepest element decides), the arrow elsewhere.
fn cursor_for<M>(tree: &Element<M>, path: &[u32]) -> CursorShape {
    (0..=path.len())
        .rev()
        .find_map(|n| {
            let el = element_at(tree, &path[..n])?;
            if el.cursor.is_some() {
                return el.cursor;
            }
            match &el.kind {
                Kind::Input { .. } | Kind::TextArea { .. } => return Some(CursorShape::Text),
                Kind::Slider { on_change: Some(_), .. } => return Some(CursorShape::Pointer),
                _ => {}
            }
            let clicks = el.on_click.is_some()
                || el.on_right_click.is_some()
                || el.on_middle_click.is_some()
                || el.on_drag.is_some();
            clicks.then_some(CursorShape::Pointer)
        })
        .unwrap_or(CursorShape::Default)
}

/// The pointer in the compositor's global logical space: the output's
/// position plus the pointer on it, in output pixels.
fn global_point(out_pos: (i32, i32), factor: f32, ptr: (f32, f32)) -> (i32, i32) {
    let f = if factor > 0.0 { factor } else { 1.0 };
    (out_pos.0 + (ptr.0 / f).round() as i32, out_pos.1 + (ptr.1 / f).round() as i32)
}

/// A popup that lost the keyboard closes this long after, unless it gets
/// it back first (the compositor moving focus around, a keyboard going away).
const FOCUS_GRACE: Duration = Duration::from_millis(250);
/// How long after the outputs changed a lost keyboard may be theirs.
const MOVES_FOCUS: Duration = Duration::from_secs(3);

/// A held keyboard (Effect::HoldKeyboard) goes back to the popup after this
/// even if nobody says so.
const KEYBOARD_HOLD_MAX: Duration = Duration::from_secs(300);

/// With nothing but the bars open for this long, the memory goes back.
const REST: Duration = Duration::from_secs(3);

/// A frame the compositor doesn't ask for goes on after this long.
const FRAME_LATE: Duration = Duration::from_millis(100);

/// The caret stops blinking (and waking everyone) about ten seconds after
/// the last key, like GTK's.
const STILL_AFTER: u8 = 20;

/// The button did not come up: the pointer left with it down. With no window that has the focus
/// Hyprland gives the pointer to whatever it gets to, and first says to the one that had it that
/// the button is up, where it last was: an entry one slid off to let go of it was chosen.
fn slips(ev: &Ev, next: Option<&Ev>) -> bool {
    matches!((ev, next), (Ev::Button { pressed: false, .. }, Some(Ev::PointerLeave { .. })))
}

fn trace() -> bool {
    static TRACE: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *TRACE.get_or_init(|| std::env::var_os("NOSBAR_WL_TRACE").is_some())
}

static NEXT_ID: AtomicU32 = AtomicU32::new(1);

/// The new colors are painted this much at a time, a `PIECE` of a window at
/// the least: what moves meanwhile goes on, however dear a window is.
const PAINTS: Duration = Duration::from_micros(2500);
/// This long before the next frame of what moves nothing is begun.
const SPARE: Duration = Duration::from_micros(500);
/// And never less than this, or it would not end.
const LITTLE: Duration = Duration::from_micros(700);
/// A frame that took this much of a refresh fits in it, with what is left of its turn.
const FITS: f32 = 0.85;
/// A transition waits this long for the pictures it needs.
const DECODES: Duration = Duration::from_millis(120);
/// Another theme waits this long at the most, from the order on, for the wallpaper as
/// its glass has it (`glass_wall`), while the rest is painted. When the theme turns every
/// app paints itself too, and it takes several times longer: with 40 ms the shell set off
/// without it, with white letters on dark blocks that jumped to theirs at the end. And with
/// 160, on a machine with a lot to do, it set off without it and went from there to the right
/// one in the middle of its way, in gray letters on gray.
const READS: Duration = Duration::from_millis(300);
/// And this long after that for the windows. It starts with what there is by then
/// (`Engine::enough`), and what comes later comes in with the rest of the change.
const SEES: Duration = Duration::from_millis(16);
/// Once all is painted, this long for the boxes of the panels.
const BOXES: Duration = Duration::from_millis(60);
/// Once all is painted, this long for the wallpaper that comes to begin.
const WAVES: Duration = Duration::from_millis(250);
/// And of that, this for the pictures that are only of one window.
const OWN: Duration = Duration::from_millis(80);
/// For this long after another wallpaper, what comes behind a window is of it.
const COMES: Duration = Duration::from_millis(600);
/// What is behind a panel is another picture: this long after it (it comes in by steps) what
/// is on the panel is painted for it, or this long later if it is on its way.
const SETTLES: Duration = Duration::from_millis(70);
const AGAIN: Duration = Duration::from_millis(40);
/// The news of a turn that took this long leave it no time to view what opens.
const NEWS: Duration = Duration::from_micros(1500);
/// What already shows waits this long at the most for what opens.
const PUT_OFF: Duration = Duration::from_millis(40);
/// The pictures of a page wait this long for somebody to go to another one.
const KEEPS: Duration = Duration::from_secs(20);
/// With nothing of the shell's for this long the screen may be asleep: from the commit to the
/// eyes a frame took 22 ms then (a panel at 240 Hz), and 8 when there had been others.
const ASLEEP: Duration = Duration::from_millis(30);
/// Between two pictures of an ink that goes to the opposite one.
const STEP: Duration = Duration::from_millis(16);
/// And this long for the picture of what is behind its glass.
const LOOKS: Duration = Duration::from_millis(80);
pub(super) const BAND: u32 = 128;
/// Of `BAND` rows, a piece as wide as takes about this. (All of a bar of glass is in one band,
/// and it took as long as three frames.)
const PIECE: Duration = Duration::from_micros(900);
/// How wide the first one is, and its steps, px. (In another theme what is on the first ones is
/// worked out for all of them, and what it takes is not known yet: a small one.)
const WIDE: u32 = 128;
const WIDER: u32 = 64;
/// What only the time or some news changes in a window that costs more than
/// this to view waits until its colors are there.
const DEAR: Duration = Duration::from_micros(700);

/// Rebuilding a page for what moves by itself in it takes at most one part in
/// this many of the time it slides in (`Win::settle`).
const CALM: u32 = 20;

struct Catcher {
    surf: Surf,
    /// Global name of its output.
    out: u32,
    /// The size it shows its pixel at.
    shown: Option<(u32, u32)>,
}

struct Win<M> {
    spec: WindowSpec,
    /// Engine id (stable while the window lives, surfaces come and go).
    id: u32,
    geom: Rect,
    /// Physical monitor the window is laid out on (its output's size).
    monitor: Rect,
    /// Global name of its output.
    out: u32,
    /// HiDPI scale it draws at: its output's (or what the compositor prefers
    /// for its surface), with the size of the text in it (`Scale::reading`)
    /// and nothing else (`view_scale` comes on top).
    scale: Scale,
    tree: Option<Element<M>>,
    node: Option<LNode>,
    vs: ViewState,
    need_view: bool,
    /// It has to be viewed for something that nobody did: news of the bus, a
    /// value on its way (`Win::settle`).
    stirred: bool,
    /// Nothing but the time `stirred` it (`tween::ticking`).
    ticked: bool,
    /// Only what moves by itself in it has to be (`App::moving_part`).
    need_part: bool,
    need_paint: bool,
    reuse_layout: bool,
    full_upload: bool,
    last_hash: Option<u64>,
    /// The same, when it is painted again only for what hangs from it
    /// (`Engine::join_glass`).
    joined: Option<u64>,
    /// What there was behind when what is on its panel was painted, and when it is looked at
    /// again, for that is another one now or some ink is on its way (`Engine::look_again`).
    content: Option<Arc<glass::ink::Cells>>,
    looks: Option<Instant>,
    /// What `node` was laid out from.
    laid: Option<u64>,
    hash_path: Vec<u32>,
    canvas: Option<Pixmap>,
    /// Copy of what the surface shows (or is about to), as its buffers have it.
    buf: Option<Vec<u8>>,
    /// Changed rectangles of `buf` since the last commit.
    damage_px: Vec<(usize, usize, usize, usize)>,
    full_damage: bool,
    dirty: bool,
    /// Input region wanted (physical, surface-relative); None = whole surface.
    input_shape: Option<Vec<(i32, i32, i32, i32)>>,
    pending_input: Option<(super::element::Key, String)>,
    /// Button held.
    press: Option<Press>,
    /// The press is over and still shows, until then.
    seen: Option<Instant>,
    drag: Option<Held<M>>,
    has_focus: bool,
    damage: super::damage::Damage,
    damage_mask: Option<tiny_skia::Mask>,
    origin: (f32, f32),
    surf: Option<Surf>,
    /// Outside-click catcher (and a dialog's dimmer), under the popups.
    /// None where the popup's host does it (`Wl::hosts`).
    catcher: Option<Surf>,
    /// Transparent catchers on the other outputs (clicks there close the
    /// popup too, like X11's catcher over the whole root).
    other_catchers: Vec<Catcher>,
    /// Layer-shell: what keeps the windows off a bar (`Wl::room`).
    room: Option<Surf>,
    /// Color of the catcher (premultiplied ARGB), and what it shows now.
    backdrop_pixel: Option<u32>,
    catcher_shown: Option<(u32, (u32, u32))>,
    mapped: bool,
    anim: Option<Anim>,
    /// GNOME and Hyprland: the box the window's motion follows, composed apart from its
    /// content (then `geom` and `canvas` are the content's alone).
    panel: Option<Panel>,
    /// Where there is glass in its own tree (px of the output), and what says that
    /// it is open, for who knows what is behind it. Those of a panel are its own.
    pane: Option<super::shape::Px>,
    wanted: Option<glass::Wanted>,
    prev: Option<(Element<M>, LNode)>,
    /// A transition whose pictures are being painted, some each turn.
    making: Option<Making<M>>,
    /// The pictures of the last page it went to, what they are of and until when they are kept:
    /// the next one is most of it the same window.
    kept: Option<(Snapshot, transition::Says, Instant)>,
    /// The content of its panel was viewed, nothing of it shows yet, and it is laid out in turns
    /// of its own.
    split: bool,
    /// What its content is painted over, in as many turns as it takes.
    over: Option<glass::On>,
    /// Where what it has in `buf` is meanwhile: `geom` is already the one of what is painted.
    was_at: Option<Rect>,
    /// Where the pixels that its panel has are: what is painted may be of another size, and wait.
    shows: Option<Rect>,
    /// It was viewed for its first frame, and is laid out in the next turn: for this transition.
    opens: Option<Transition>,
    released: bool,
    /// GNOME and Hyprland: a popup opened with the mouse leaves the keyboard
    /// to the app until it has a text field to type in (Escape comes by the
    /// extension, or by a shortcut of ours that Hyprland has meanwhile).
    /// On Hyprland one that opens under a drag too, at least until it ends.
    quiet: bool,
    /// Hyprland: a popup that opened under something that is being dragged, whose window was there
    /// before: it goes below that one.
    under: bool,
    pointer: Option<(u8, Path)>,
    pointer_hover: Option<Path>,
    frame_due: bool,
    /// What a change costs while it moves, and when the last one went in.
    rebuild: Duration,
    rebuilt: Option<Instant>,
    /// On its way to other colors.
    recolor: Option<Recolor>,
    /// It was moving when its colors changed: it goes on in the ones it had while the others are
    /// painted, as if nothing had been said (`Engine::brings`).
    stays: Option<Stays>,
    /// It comes from there: it is painted as it moves, all of it at once, until its colors are
    /// the new ones.
    came_on: bool,
    /// An icon or a list of it moved while it waited for the others: it is painted so once it sets
    /// off. One frame after another, all of it began to be painted again and nobody set off.
    put_by: bool,
    /// An icon of it goes on moving in the colors it had, until it sets off.
    rings: Option<rings::Rings<M>>,
    /// It opens over what is known of the windows behind it (`services::behind`), and all of it is
    /// painted for that until what they look like is in its pictures (`Engine::truths`).
    stood: Option<glass::On>,
    /// Those, on their way: of what it shows, and of what is behind it.
    truth: Option<(transition::Sketch, Option<u64>, u64)>,
    /// The rows it has painted in them so far, and the columns of the next `BAND` of them;
    /// None: they are not begun, or done.
    painted: Option<(u32, u32)>,
    /// How wide the next piece is (`PIECE`).
    wide: u32,
    /// What was behind it when they were begun, and how many times they were begun again
    /// because it was another.
    painted_on: (u64, u8),
    /// `ViewState::glass` when it was told to go to other colors.
    was_over: u64,
    /// Of a bar with a room of its own: a window is over that.
    shared: bool,
    /// All of it is ready but what is behind its glass (`Engine::not_yet`).
    unseen: bool,
    /// A transition has just ended, and it shows what is to be painted.
    ended: bool,
    /// Its transition is the one it comes with, and the pointer is over it meanwhile: what is under
    /// it is lit once it is there (`Win::arrives`).
    comes_in: bool,
    pointed: bool,
    /// Where the app thinks the pointer is, when it is not what is lit: it is told as the pointer
    /// moves. One that is still over the next page looks at nothing in it (the first run would put
    /// the wallpaper it is over on the desktop, for a key).
    told: Option<Option<Path>>,
    /// What its last view took.
    viewing: Duration,
    /// A normal window's size, state and frame (`normal.rs`).
    frame: Option<normal::Frame>,
}

/// How a window goes on as it was: what was worn, and what was behind it then.
struct Stays {
    wore: crate::theme::Wore,
    on: Option<glass::On>,
}

/// A transition about to start: what shows stays until its pictures are there.
struct Making<M> {
    transition: Transition,
    /// From when, what it goes to and how its layout is placed on the output.
    since: Instant,
    hash: u64,
    to: Rect,
    offset: (f32, f32),
    new: transition::Sketch,
    /// What it goes from, if it is not what the window shows.
    old: Option<(transition::Sketch, Element<M>, LNode)>,
    /// The work so far.
    took: Duration,
}

impl<M> Win<M> {
    /// Whether what `stirred` it is taken in now. A page that slides in is
    /// made again whole for any change, over several frames of the slide:
    /// there it only is once in a while, and at the end.
    fn settle(&mut self, now: Instant) {
        let slides = self.anim.as_ref().is_some_and(|a| a.turns_page() && !a.closing && !a.done(now));
        if slides && !self.need_view && self.rebuilt.is_some_and(|t| now < t + self.rebuild * CALM) {
            return;
        }
        if !self.need_view && self.viewing > DEAR && self.recolor.as_ref().is_some_and(|r| !r.waits()) {
            return;
        }
        self.need_view |= std::mem::take(&mut self.stirred);
    }

    fn has_surface(&self, id: &ObjectId) -> bool {
        self.surf.as_ref().is_some_and(|s| s.id() == *id)
            || self.panel.as_ref().and_then(|p| p.layers.as_ref()).is_some_and(|l| l.is(id))
    }

    /// Screen position (physical) where the pointer's coordinates start.
    fn pointer_from(&self) -> (f32, f32) {
        if let Some(l) = self.panel.as_ref().and_then(|p| p.layers.as_ref()) {
            let (x, y) = l.at();
            return (x as f32, y as f32);
        }
        // `geom` may be a frame ahead of what the compositor shows.
        let k = self.scale.surface();
        match self.surf.as_ref().filter(|s| s.frame.is_some()).and_then(|s| Some((s.placed?, s.pad))) {
            Some(((x, y, ..), pad)) => ((x as f32 * k).round() + pad.0 as f32, (y as f32 * k).round() + pad.1 as f32),
            None => (self.geom.x as f32, self.geom.y as f32),
        }
    }

    /// A point of the screen (physical) in the window's layout. On a bar, and
    /// on a panel that hangs from there, the edge of the screen counts as what
    /// is next to it (`reached`).
    fn in_layout(&self, at: (f32, f32)) -> (f32, f32) {
        let size = (self.geom.w as f32, self.geom.h as f32);
        let reach = self.scale.px(super::EDGE_REACH);
        let (x, y) = self.panel.as_ref().map_or(at, |p| p.reached(at, self.monitor.w as f32, reach));
        let at = (x - self.geom.x as f32, y - self.geom.y as f32);
        let (x, y) = super::reached(&self.spec.kind, size, at, reach);
        (x + self.origin.0, y + self.origin.1)
    }

    /// Its transition is over: the normal path paints the final state from
    /// scratch and puts the window back to its own size.
    fn stop(&mut self) {
        self.unmake();
        let Some(a) = self.anim.take() else { return };
        self.ended = !a.closing && a.done(Instant::now());
        log_end(&self.spec.name, &a);
        if self.ended && self.panel.is_none() {
            let (pictures, says) = a.arrived();
            self.kept = Some((pictures, says, Instant::now() + KEEPS));
        }
        self.frame_due = false;
        self.full_upload = true;
        self.last_hash = None;
        self.reuse_layout = false;
        self.damage = Default::default();
    }

    /// It opens, and is on its way: something that is lit in it is all of it laid out and its
    /// pictures taken again, in the turn of one of its frames.
    fn arrives(&self) -> bool {
        self.comes_in && self.panel.is_none() && self.pointer.is_none() && self.anim.as_ref().is_some_and(|a| !a.closing && !a.done(Instant::now()))
    }

    /// It was asked for and nothing of it was made yet.
    fn comes(&self) -> bool {
        !self.mapped && self.need_view && !is_dock(&self.spec.kind)
    }

    /// What it is going to show is being made, a part each turn.
    fn opening(&self) -> bool {
        self.split || self.opens.is_some() || self.making.is_some() || self.painted.is_some() && self.recolor.is_none()
    }

    /// Its tree is laid out in another turn: until then there is no layout of it.
    fn unlaid(&mut self) {
        if self.prev.is_some() {
            self.node = None;
        }
    }

    /// The transition that was about to start is not going to.
    fn unmake(&mut self) {
        if self.making.take().is_some() {
            self.prev = None;
            (self.need_paint, self.last_hash) = (true, None);
        }
    }

    /// Its colors are others from now on (`Effect::Recolor`): what shows
    /// stays until every window has its new ones.
    fn repaint(&mut self, now: Instant, pace: Pace) {
        (self.need_view, self.need_paint, self.full_upload) = (true, true, true);
        (self.painted, self.kept) = (None, None);
        (self.stood, self.truth) = (None, None);
        (self.came_on, self.put_by) = (false, false);
        if is_normal(&self.spec.kind) || !self.mapped {
            return;
        }
        let owes = self.dirty || self.recolor.as_ref().is_some_and(|r| !r.waits() || r.owes());
        let shows = match self.recolor.take() {
            Some(r) => Some(r.shown(self.buf.as_deref(), self.geom, now)),
            None => self.buf.take().map(|b| (b, self.was_at.unwrap_or(self.geom))),
        };
        (self.over, self.was_at) = (None, None);
        self.stop();
        self.prev = None;
        self.was_over = self.vs.glass;
        let under = self.panel.as_ref().map_or_else(Default::default, |p| p.under(true));
        self.panel.iter_mut().for_each(Panel::repaints);
        self.recolor = shows.map(|(old, at)| Recolor::new(old, at, pace).owing(owes).over(under));
    }

    /// It closes before its new colors came: it goes away in its own.
    fn keep_colors(&mut self, rgba: bool) {
        self.painted = None;
        if let Some(r) = self.recolor.take_if(|r| r.waits()) {
            let (old, at) = r.undone();
            if at == self.geom {
                // Its picture too, which may be half painted: it leaves with it.
                if let Some(c) = self.canvas.as_mut().filter(|c| c.data().len() == old.len()) {
                    c.data_mut().copy_from_slice(&old);
                    if !rgba {
                        c.data_mut().as_chunks_mut::<4>().0.iter_mut().for_each(|p| p.swap(0, 2));
                    }
                }
                self.buf = Some(old);
                (self.full_upload, self.full_damage, self.dirty) = (false, true, true);
            }
        }
    }

    /// Where the box that hangs in it is, px of the output.
    fn hung(&self) -> Option<super::shape::Outline> {
        let o = super::paint::hung(self.tree.as_ref()?, self.node.as_ref()?)?;
        Some(o.moved((self.geom.x as f32 - self.origin.0, self.geom.y as f32 - self.origin.1)))
    }

    /// It keeps what it showed: other windows are being painted.
    fn waits(&self) -> bool {
        self.recolor.as_ref().is_some_and(Recolor::waits)
    }

    /// Where its colors are at `now`; there, only its own picture is left.
    fn recoloring(&mut self, now: Instant) -> Option<u16> {
        let is = self.came_on.then(|| self.hung()).flatten();
        let r = self.recolor.as_mut()?;
        if r.waits() {
            return None;
        }
        r.follow(self.geom);
        if self.came_on {
            r.rides(is);
        }
        self.damage_px.iter().for_each(|a| r.include(*a));
        self.dirty = true;
        let share = r.share(now);
        if share.is_none() {
            self.damage_px.push(r.area());
            self.recolor = None;
        }
        share
    }

    /// The panel has frames to show.
    fn panel_moving(&self, now: Instant) -> bool {
        self.panel.as_ref().and_then(|p| p.morph.as_ref()).is_some_and(|m| m.moving(now))
    }

    /// Input region of the content's surface. With a panel its box takes
    /// the pointer.
    fn input(&self) -> Option<Vec<(i32, i32, i32, i32)>> {
        if self.panel.is_some() {
            return Some(Vec::new());
        }
        self.input_shape.clone()
    }

    fn has_catcher(&self, id: &ObjectId) -> bool {
        self.catcher.as_ref().is_some_and(|s| s.id() == *id)
            || self.other_catchers.iter().any(|c| c.surf.id() == *id)
            || self.room.as_ref().is_some_and(|s| s.id() == *id)
            || self.surf.as_ref().and_then(Surf::host_id).is_some_and(|h| h == *id)
    }

    fn drop_catchers(&mut self) {
        if let Some(c) = self.catcher.take() {
            c.destroy();
        }
        for c in self.other_catchers.drain(..) {
            c.surf.destroy();
        }
        self.catcher_shown = None;
    }

    /// Where it takes the pointer by itself (logical, on its output): what
    /// the catchers of a popup leave alone (`Wl::set_holes`).
    fn takes(&self) -> Vec<wl::Area> {
        if !self.mapped || self.released || is_normal(&self.spec.kind) {
            return Vec::new();
        }
        if let Some(p) = &self.panel {
            return p.takes().into_iter().collect();
        }
        let whole = || vec![(0, 0, self.geom.w as i32, self.geom.h as i32)];
        let k = self.scale.surface();
        let (low, high) = (|v: i32| (v as f32 / k).floor() as i32, |v: i32| (v as f32 / k).ceil() as i32);
        let on_output = |(x, y, w, h): wl::Area| {
            let (x, y) = (x + self.geom.x, y + self.geom.y);
            (low(x), low(y), high(x + w) - low(x), high(y + h) - low(y))
        };
        self.input_shape.clone().unwrap_or_else(whole).into_iter().map(on_output).collect()
    }
}

/// The side of the screen a bar or a dock is at.
fn side_of<M>(w: &Win<M>) -> super::Side {
    match w.spec.kind {
        WindowKind::Dock { edge: Edge::Bottom, .. } => super::Side::Bottom,
        WindowKind::Dock { edge: Edge::Left, .. } => super::Side::Left,
        WindowKind::Dock { edge: Edge::Right, .. } => super::Side::Right,
        _ => super::Side::Top,
    }
}

/// A bar: one per output.
fn is_dock(kind: &WindowKind) -> bool {
    matches!(kind, WindowKind::Dock { .. })
}

/// `to` is the bar `is` and only takes another room from the windows.
fn rezoned(is: &WindowSpec, to: &WindowSpec) -> bool {
    let (WindowKind::Dock { edge: a, thickness: b, start: c, zone }, WindowKind::Dock { edge, thickness, start, zone: new }) = (&is.kind, &to.kind) else {
        return false;
    };
    !crate::session::is_gnome() && is.name == to.name && (a, b, c) == (edge, thickness, start) && zone != new
}

/// Opens where the user is (the output of the click or of the focus), not
/// on the primary one: popups, dialogs and normal windows.
fn follows_user(kind: &WindowKind) -> bool {
    grabs_keyboard(kind) || is_normal(kind) || matches!(kind, WindowKind::Overlay { close_on_outside: true, .. })
}

impl Wl {
    /// Scale an output draws at: `NOSBAR_SCALE` for all when set,
    /// else the output's own (physical over logical size).
    fn scale_of(&self, out: u32) -> Scale {
        if std::env::var_os("NOSBAR_SCALE").is_some() {
            return super::scale::global();
        }
        self.output_scale_of(out).map_or_else(super::scale::global, Scale::output)
    }

    /// The same for what is read there.
    fn scale_for(&self, spec: &WindowSpec, out: u32) -> Scale {
        let own = self.scale_of(out);
        if super::scale::PICTURES.contains(&spec.name.as_str()) { own } else { own.reading(self.output_rect(out)) }
    }

    fn screen_of(scale: Scale, monitor: Rect) -> Screen {
        scale.screen(Screen { width: monitor.w, height: monitor.h })
    }

    fn create<M>(&self, spec: &WindowSpec, out: u32) -> R<Win<M>> {
        let mut geom = self.scale_for(spec, out).geometry(&spec.kind, self.output_rect(out));
        if matches!(spec.kind, WindowKind::Dialog { rect: None } | WindowKind::Overlay { rect: None, .. }) {
            geom.w = 1;
            geom.h = 1;
        }
        self.create_at(spec, geom, out)
    }

    fn create_at<M>(&self, spec: &WindowSpec, geom: Rect, out: u32) -> R<Win<M>> {
        Ok(Win {
            spec: spec.clone(),
            id: NEXT_ID.fetch_add(1, Ordering::Relaxed),
            geom,
            monitor: self.output_rect(out),
            out,
            scale: self.scale_for(spec, out),
            tree: None,
            node: None,
            vs: ViewState { blink_on: true, ..Default::default() },
            need_view: true,
            stirred: false,
            ticked: false,
            need_part: false,
            need_paint: true,
            reuse_layout: false,
            full_upload: true,
            last_hash: None,
            joined: None,
            content: None,
            looks: None,
            laid: None,
            hash_path: Vec::new(),
            canvas: None,
            buf: None,
            damage_px: Vec::new(),
            full_damage: true,
            dirty: false,
            input_shape: None,
            pending_input: None,
            press: None,
            seen: None,
            drag: None,
            has_focus: false,
            damage: Default::default(),
            damage_mask: None,
            origin: (0.0, 0.0),
            surf: None,
            catcher: None,
            other_catchers: Vec::new(),
            room: None,
            backdrop_pixel: None,
            catcher_shown: None,
            mapped: false,
            anim: None,
            panel: None,
            pane: None,
            wanted: None,
            prev: None,
            making: None,
            split: false,
            over: None,
            was_at: None,
            shows: None,
            opens: None,
            kept: None,
            released: false,
            quiet: false,
            under: false,
            pointer: None,
            pointer_hover: None,
            frame_due: false,
            rebuild: Duration::ZERO,
            rebuilt: None,
            recolor: None,
            stays: None,
            came_on: false,
            put_by: false,
            rings: None,
            stood: None,
            truth: None,
            painted: None,
            wide: WIDE,
            painted_on: (0, 0),
            was_over: 0,
            shared: false,
            unseen: false,
            ended: false,
            comes_in: false,
            pointed: false,
            told: None,
            viewing: Duration::ZERO,
            frame: None,
        })
    }

    /// Lay `w` out on output `out`, at that output's size and scale. Its
    /// surfaces belong to one output: they are made again there on the next
    /// paint. Nothing happens when nothing changed.
    fn place_on<M>(&self, w: &mut Win<M>, out: u32) -> R<()> {
        let monitor = self.output_rect(out);
        let scale = if is_normal(&w.spec.kind) && w.out == out { w.scale } else { self.scale_for(&w.spec, out) };
        if w.out == out && w.monitor == monitor && w.scale == scale {
            return Ok(());
        }
        if w.out != out && w.surf.is_some() && !is_normal(&w.spec.kind) {
            self.unmap(w);
        }
        w.out = out;
        w.monitor = monitor;
        w.scale = scale;
        if !is_normal(&w.spec.kind) {
            w.geom = scale.geometry(&w.spec.kind, monitor);
        }
        w.full_upload = true;
        w.need_view = true;
        w.need_paint = true;
        w.last_hash = None;
        Ok(())
    }

    /// Create the surfaces (the first commit asks for a configure; the
    /// pixels go out with `commit` once it came).
    fn map<M>(&self, w: &mut Win<M>) -> R<()> {
        // Without any output a layer surface is closed at once: map, closed,
        // map again would spin. It is made when an output comes.
        if w.mapped || (self.outputs.is_empty() && !is_normal(&w.spec.kind)) {
            return Ok(());
        }
        if trace() {
            eprintln!("wl map {} {:?} out={}", w.spec.name, w.geom, w.out);
        }
        let scale = w.scale.surface();
        let mut s = match &w.spec.kind {
            WindowKind::Normal { class, title, .. } => {
                let title = title.clone();
                return self.map_normal(w, class, &title);
            }
            kind if crate::session::is_gnome() => {
                let mut s = self.gnome_surface(w.out, kind, &w.spec.name, layer_spec(kind).keyboard && !w.quiet)?;
                self.place(&mut s, kind, w.geom, w.scale);
                s.commit_state();
                s
            }
            kind if self.hosts() && !is_dock(kind) && w.spec.name != wl::TOOLTIP => {
                let mut s = self.hosted_layer(w.out, kind, w.under, &w.spec.name, layer_spec(kind).keyboard && !w.quiet)?;
                self.place(&mut s, kind, w.geom, w.scale);
                s.commit_state();
                s
            }
            kind => {
                let ls = layer_spec(kind);
                let mut s = self.layer_surface(w.out, ls.layer, wl::namespace::of(&w.spec.name, kind), ls.keyboard)?;
                self.place(&mut s, kind, w.geom, w.scale);
                self.set_input(&mut s, w.input_shape.clone(), scale);
                s.wl.commit();
                s
            }
        };
        self.set_input(&mut s, w.input(), scale);
        w.surf = Some(s);
        if grabs_keyboard(&w.spec.kind) {
            self.make_catchers(w)?;
        }
        self.make_room(w)?;
        w.mapped = true;
        w.dirty = true;
        w.full_damage = true;
        Ok(())
    }

    /// Show the transition frame at `now` (see `x11::X::present`).
    fn present<M>(&mut self, w: &mut Win<M>, layout: (i32, i32), now: Instant) -> R<()> {
        let Some(a) = w.anim.as_mut() else {
            return Ok(());
        };
        let started = Instant::now();
        let area = a.area();
        let Some((frame, fresh)) = a.compose_into(now, w.canvas.take()) else {
            return Ok(());
        };
        let progress = a.progress(now);
        let painted = Instant::now();
        if area != w.geom {
            w.geom = area;
            w.full_upload = true;
        }
        w.origin = ((area.x - layout.0) as f32, (area.y - layout.1) as f32);
        w.canvas = Some(frame);
        self.upload_with(w, Some(IRect::of(fresh, area)), true)?;
        if frames::on() {
            let changed = self.upload_rects.iter().map(IRect::pixels).sum();
            let (paint, upload) = (frames::us(painted - started), frames::us(painted.elapsed()));
            frames::drawn(&w.spec.name, Drawn { kind: "anim", paint, upload, asked: IRect::of(fresh, area).pixels(), changed, size: (area.w, area.h), ..Drawn::default() });
        }
        self.map(w)?;
        if let Some(a) = &w.anim {
            transition::log_line(|| {
                format!(
                    r#"{{"ev":"frame","window":"{}","transition":"{}","t":{:.3},"p":{:.4},"paint_us":{},"present_us":{},"w":{},"h":{}}}"#,
                    w.spec.name,
                    a.label,
                    transition::log_ms(started),
                    progress,
                    (painted - started).as_micros(),
                    painted.elapsed().as_micros(),
                    area.w,
                    area.h
                )
            });
        }
        Ok(())
    }

    fn free_buf(&self, buf: Vec<u8>) {
        drop(buf);
    }

    /// The catcher on the window's output and a transparent one on each other.
    fn make_catchers<M>(&self, w: &mut Win<M>) -> R<()> {
        w.drop_catchers();
        // GNOME: the extension tells of a click outside, on any output.
        if crate::session::is_gnome() {
            return Ok(());
        }
        if !self.hosts() {
            w.catcher = Some(self.catcher(w.out)?);
        }
        for out in self.active_outputs() {
            if out != w.out && self.has_output(out) {
                w.other_catchers.push(Catcher { surf: self.catcher(out)?, out, shown: None });
            }
        }
        Ok(())
    }

    /// The room of a bar, as its zone has it now.
    fn make_room<M>(&self, w: &mut Win<M>) -> R<()> {
        let WindowKind::Dock { edge, zone, .. } = w.spec.kind else { return Ok(()) };
        if crate::session::is_gnome() {
            return Ok(());
        }
        let zone = w.scale.told(zone);
        match w.room.take() {
            Some(s) if zone == 0 => s.destroy(),
            Some(s) => {
                self.set_room(&s, zone);
                w.room = Some(s);
            }
            None if zone > 0 => w.room = Some(self.room(w.out, edge, zone)?),
            None => {}
        }
        Ok(())
    }

    /// Give back keyboard, catcher and clicks while a closing transition shows.
    fn release<M>(&self, w: &mut Win<M>) {
        if !w.mapped || w.released {
            return;
        }
        w.drop_catchers();
        let scale = w.scale.surface();
        if let Some(s) = w.surf.as_mut() {
            self.set_keyboard(s, false);
            self.set_input(s, Some(Vec::new()), scale);
            self.set_catching(s, false);
            s.commit_state();
        }
        w.released = true;
    }

    /// Take a released window back (it reopened during its closing transition).
    fn unrelease<M>(&self, w: &mut Win<M>) -> R<()> {
        if !w.released {
            return Ok(());
        }
        w.released = false;
        let scale = w.scale.surface();
        let input = w.input();
        if let Some(s) = w.surf.as_mut() {
            self.set_input(s, input, scale);
            self.set_catching(s, true);
            self.set_keyboard(s, layer_spec(&w.spec.kind).keyboard && !w.quiet);
            s.commit_state();
        }
        if grabs_keyboard(&w.spec.kind) && w.catcher.is_none() && w.surf.is_some() {
            self.make_catchers(w)?;
        }
        Ok(())
    }

    fn unmap<M>(&self, w: &mut Win<M>) {
        if let Some(s) = w.surf.take() {
            s.destroy();
        }
        if let Some(p) = w.panel.as_mut() {
            p.unmap();
        }
        w.drop_catchers();
        if let Some(s) = w.room.take() {
            s.destroy();
        }
        w.mapped = false;
        w.released = false;
        (w.making, w.opens, w.kept) = (None, None, None);
        (w.recolor, w.painted) = (None, None);
        (w.stays, w.stood, w.truth) = (None, None, None);
        (w.split, w.over, w.was_at, w.shows) = (false, None, None, None);
    }

    fn destroy<M>(&self, mut w: Win<M>) {
        self.unmap(&mut w);
    }

    fn reopen<M>(&self, w: &mut Win<M>, spec: WindowSpec, out: u32) -> R<()> {
        w.spec = spec;
        self.place_on(w, out)?;
        w.vs = ViewState { blink_on: true, ..Default::default() };
        w.need_view = true;
        w.need_paint = true;
        w.full_upload = true;
        w.last_hash = None;
        w.press = None;
        w.seen = None;
        w.drag = None;
        w.pointer = None;
        w.pending_input = None;
        w.has_focus = false;
        w.input_shape = None;
        Ok(())
    }

    fn upload<M>(&mut self, w: &mut Win<M>, region: Option<IRect>) -> R<()> {
        self.upload_with(w, region, false)
    }

    /// Bring the canvas into the window's copy and note what
    /// changed inside `region` for the next commit.
    fn upload_with<M>(&mut self, w: &mut Win<M>, region: Option<IRect>, bbox: bool) -> R<()> {
        let (ww, wh) = (w.geom.w as usize, w.geom.h as usize);
        if w.buf.as_ref().is_none_or(|b| b.len() != ww * wh * 4) {
            w.buf = Some(vec![0; ww * wh * 4]);
            w.full_upload = true;
        }
        let Some(canvas) = w.canvas.as_ref() else {
            return Ok(());
        };
        if (canvas.width(), canvas.height()) != (w.geom.w, w.geom.h) {
            return Ok(());
        }
        let dst = w.buf.as_mut().expect("buffer");
        let full = w.full_upload;
        let scan = if full { Some(IRect { x0: 0, y0: 0, x1: ww, y1: wh }) } else { region };
        let scan = scan.unwrap_or(IRect { x0: 0, y0: 0, x1: 0, y1: 0 });
        upload_regions(canvas.data(), dst, ww, scan, full, bbox, self.rgba, &mut self.upload_row, &mut self.upload_rects);
        w.full_upload = false;
        // What was read of it for its change of colors is not of these.
        if let Some(r) = &mut w.recolor {
            match full {
                true if r.waits() => {}
                true => r.unread(None),
                false => self.upload_rects.iter().for_each(|a| r.unread(Some((a.x0, a.y0, a.x1 - a.x0, a.y1 - a.y0)))),
            }
        }
        if full {
            w.full_damage = true;
            w.damage_px.clear();
            w.dirty = true;
        } else if !self.upload_rects.is_empty() {
            for r in &self.upload_rects {
                w.damage_px.push((r.x0, r.y0, r.x1 - r.x0, r.y1 - r.y0));
            }
            w.dirty = true;
        }
        if trace() {
            eprintln!("wl upload {} full={full} rects={}", w.spec.name, self.upload_rects.len());
        }
        Ok(())
    }

    /// Hand a window's pending pixels to the compositor: once configured,
    /// and at most once per frame callback.
    fn commit<M>(&self, w: &mut Win<M>, now: Instant) -> R<()> {
        if w.frame.is_some() {
            return self.commit_normal(w);
        }
        let share = w.recoloring(now);
        let scale = w.scale.surface();
        if let (Some(c), false) = (w.catcher.as_mut(), w.released) {
            let color = w.backdrop_pixel.unwrap_or(0);
            if c.configured && w.catcher_shown != Some((color, c.conf_size)) {
                self.present_fill(c, color)?;
                w.catcher_shown = Some((color, c.conf_size));
            }
        }
        for c in w.other_catchers.iter_mut() {
            if c.surf.configured && c.shown != Some(c.surf.conf_size) {
                self.present_fill(&mut c.surf, 0)?;
                c.shown = Some(c.surf.conf_size);
            }
        }
        if let Some(s) = w.room.as_mut().filter(|s| s.configured && s.buffers.is_empty()) {
            self.present_fill(s, 0)?;
        }
        if w.panel.is_some() {
            return self.commit_panel(w, share, now);
        }
        if w.waits() {
            return Ok(());
        }
        let Some(s) = w.surf.as_mut() else {
            return Ok(());
        };
        if !s.configured || s.frame_pending || !w.dirty {
            return Ok(());
        }
        let Some(buf) = w.buf.as_ref() else {
            return Ok(());
        };
        if buf.len() != w.geom.w as usize * w.geom.h as usize * 4 {
            return Ok(());
        }
        self.place(s, &w.spec.kind, w.geom, w.scale);
        let input = if w.released { Some(Vec::new()) } else { w.input_shape.clone() };
        self.set_input(s, input, scale);
        self.host_fill(s, if w.released { 0 } else { w.backdrop_pixel.unwrap_or(0) })?;
        let began = Instant::now();
        let damage = (!w.full_damage).then_some(w.damage_px.as_slice());
        let fade = w.recolor.as_ref().zip(share).map(|(of, share)| Fade { of, share, now, over: false });
        self.attach(s, buf, w.geom.w, w.geom.h, damage, fade, scale)?;
        frames::committed(&w.spec.name);
        log_recolor(&w.spec.name, share, began, w.geom);
        w.damage_px.clear();
        w.full_damage = false;
        w.dirty = false;
        Ok(())
    }

    /// The same for a window with a panel: its next frame, while it moves,
    /// and whatever changed in its content.
    fn commit_panel<M>(&self, w: &mut Win<M>, share: Option<u16>, now: Instant) -> R<()> {
        let began = Instant::now();
        let scale = w.scale.surface();
        let (Some(p), Some(s)) = (w.panel.as_mut(), w.surf.as_mut()) else {
            return Ok(());
        };
        if s.frame_pending && p.late(now) {
            // Nobody sees it (another workspace, a locked screen).
            s.frame_pending = false;
        }
        let len = w.geom.w as usize * w.geom.h as usize * 4;
        let (waits, geom) = Recolor::shows_at(w.recolor.as_ref(), w.geom);
        let pixels = w.buf.as_ref().filter(|b| w.dirty && !waits && b.len() == len);
        if !s.configured || s.frame_pending || (p.morph.is_none() && pixels.is_none()) {
            return Ok(());
        }
        if p.morph.is_none() {
            p.morph = p.target.clone().map(|t| Morph::open(t, transition::motion(), now));
        }
        let moving = p.morph.as_ref().is_some_and(|m| m.moving(now));
        if !moving && p.rests && pixels.is_none() && !p.stirred() {
            return Ok(());
        }
        let fresh = pixels.is_some();
        // (Also while it waits for other colors: the last ones it painted may not have gone out.)
        let geom = if fresh { geom } else { w.shows.unwrap_or(geom) };
        if let Some(buf) = pixels {
            // `stage` places the content, whatever its last size was.
            (s.pad, s.frame) = ((0, 0), None);
            let fade = w.recolor.as_ref().zip(share).map(|(of, share)| Fade { of, share, now, over: true });
            self.pixels(s, buf, w.geom.w, w.geom.h, (!w.full_damage).then_some(w.damage_px.as_slice()), fade)?;
            w.shows = Some(w.geom);
            w.damage_px.clear();
            w.full_damage = false;
            w.dirty = false;
        }
        self.host_fill(s, if w.released { 0 } else { w.backdrop_pixel.unwrap_or(0) })?;
        let output = self.output_name(w.out).unwrap_or("");
        let ink = w.vs.inks.borrow().apart(now);
        let scene = Scene { output, window: &w.spec.name, geom, monitor: w.monitor, scale, now, takes_input: !w.released, fresh, waits, ink };
        let changed = self.stage(p, s, scene)?;
        if changed || moving {
            self.commit_host(s);
            frames::committed(&w.spec.name);
            p.last = Some(now);
        }
        if frames::on() {
            frames::drawn(&w.spec.name, Drawn { kind: "panel", paint: frames::us(began.elapsed()), changed: u64::from(changed), size: (w.geom.w, w.geom.h), ..Drawn::default() });
        }
        p.rests = !moving;
        transition::log_line(|| {
            format!(
                r#"{{"ev":"frame","window":"{}","transition":"panel","t":{:.3},"p":{},"paint_us":{},"present_us":0,"w":{},"h":{}}}"#,
                w.spec.name,
                transition::log_ms(now),
                i32::from(!moving),
                began.elapsed().as_micros(),
                w.geom.w,
                w.geom.h
            )
        });
        Ok(())
    }

    /// Where there is glass in a tree of `w` laid out like that (px of its output),
    /// if somebody has to say what is behind it: a bar that has its own room has the
    /// wallpaper, but where a window was left over it, and a panel sees to its own. One
    /// that grows asks once in a while, and never for less while it is open.
    fn glass_in<M>(&self, w: &Win<M>, tree: &Element<M>, node: &LNode) -> Option<super::shape::Px> {
        let roomy = matches!(w.spec.kind, WindowKind::Dock { zone, .. } if zone > 0);
        if w.panel.is_some() || roomy && !w.shared || w.released || glass::Recipe::now().is_none() {
            return None;
        }
        if is_normal(&w.spec.kind) {
            super::paint::glass_area(tree, node)?;
            return normal::spot(w)?.area(w.pane);
        }
        let from = w.scale.geometry(&w.spec.kind, w.monitor);
        let r = super::paint::glass_area(tree, node)?;
        let screen = super::shape::Px { x0: 0, y0: 0, x1: w.monitor.w as i32, y1: w.monitor.h as i32 };
        let there = super::shape::Px { x0: r.x0 + from.x, y0: r.y0 + from.y, x1: r.x1 + from.x, y1: r.y1 + from.y }.and(&screen);
        (!there.is_empty()).then(|| Self::steps(there, w.pane, w.monitor))
    }
    /// A place by steps, with what it `had`: it is asked for once in a while.
    fn steps(there: super::shape::Px, had: Option<super::shape::Px>, monitor: Rect) -> super::shape::Px {
        const STEP: i32 = 256;
        let screen = super::shape::Px { x0: 0, y0: 0, x1: monitor.w as i32, y1: monitor.h as i32 };
        let (down, up) = (|v: i32| v.div_euclid(STEP) * STEP, |v: i32| (v + STEP - 1).div_euclid(STEP) * STEP);
        let all = super::shape::Px { x0: down(there.x0), y0: down(there.y0), x1: up(there.x1), y1: up(there.y1) };
        had.map_or(all, |had| had.or(&all)).and(&screen)
    }
    /// The same window, with its glass there from now on: before it is painted.
    fn wants(&self, output: Option<&str>, name: &str, had: Option<glass::Wanted>, pane: Option<super::shape::Px>, scale: Scale) -> Option<glass::Wanted> {
        let (area, output) = pane.zip(output)?;
        let one = had.filter(|w| w.is(output, name)).unwrap_or_else(|| glass::Wanted::new(output, name));
        one.area(area, scale.surface());
        Some(one)
    }

    /// What `w` is over, for the panes in its own tree: with a panel, what floats
    /// over its page. What a window of the compositor is over is known where the
    /// compositor says its place (`services::behind::own`).
    fn on<M>(&self, w: &Win<M>) -> Option<glass::On> {
        if let Some(s) = &w.stays {
            return s.on.clone();
        }
        w.stood.clone().or_else(|| self.over(w))
    }
    /// The same, whatever it was painted for.
    fn over<M>(&self, w: &Win<M>) -> Option<glass::On> {
        if is_normal(&w.spec.kind) {
            return normal::on(w);
        }
        let pane = w.panel.as_ref().map_or(w.pane, Panel::area);
        self.on_at(w.out, &w.spec.name, w.scale.geometry(&w.spec.kind, w.monitor), pane, w.scale)
    }
    /// `on`, as what its window is painted again for (`ViewState::glass`): a page is
    /// not because something moves behind its panel.
    fn seen<M>(w: &Win<M>, on: &Option<glass::On>) -> u64 {
        on.as_ref().filter(|_| w.panel.is_none()).map_or(0, |on| if is_normal(&w.spec.kind) { normal::seen(on) } else { on.behind.id })
    }
    /// The output that `w` is on, for what is behind it.
    fn output_under<M>(&self, w: &Win<M>) -> Option<String> {
        if is_normal(&w.spec.kind) { normal::spot(w).map(|s| s.output) } else { self.output_name(w.out).map(str::to_owned) }
    }
    /// `pane`: where there is glass in it, if it is known.
    fn on_at(&self, out: u32, window: &str, at: Rect, pane: Option<super::shape::Px>, scale: Scale) -> Option<glass::On> {
        let area = pane.unwrap_or(super::shape::Px { x0: at.x, y0: at.y, x1: at.x + at.w as i32, y1: at.y + at.h as i32 });
        let behind = glass::behind(self.output_name(out)?, window, area)?;
        Some(glass::On { behind, at: (at.x, at.y), scale: scale.surface(), clear: false, ground: None })
    }

    fn xkb_names(&self) -> Vec<String> {
        Vec::new()
    }
}

/// The change of colors that some windows are in: since when, and what they go to.
#[derive(Clone, Copy)]
struct Went {
    since: Instant,
    to: (bool, bool),
    dress: crate::theme::Palette,
}

/// Whether the theme is of glass, and light.
fn worn() -> (bool, bool) {
    (glass::Recipe::now().is_some(), crate::theme::is_light())
}

/// A frame of a change of colors, for `NOSBAR_FRAMETIMES`.
fn log_recolor(window: &str, share: Option<u16>, began: Instant, at: Rect) {
    let Some(share) = share else { return };
    if frames::on() {
        let all = u64::from(at.w) * u64::from(at.h);
        frames::drawn(window, Drawn { kind: "recolor", paint: frames::us(began.elapsed()), asked: all, changed: all, size: (at.w, at.h), ..Drawn::default() });
    }
    transition::log_line(|| {
        format!(
            r#"{{"ev":"frame","window":"{window}","transition":"recolor","t":{:.3},"p":{:.4},"paint_us":{},"present_us":0,"w":{},"h":{}}}"#,
            transition::log_ms(began),
            f32::from(share) / f32::from(recolor::WHOLE),
            began.elapsed().as_micros(),
            at.w,
            at.h
        )
    });
}

struct Engine<A: App> {
    app: A,
    wl: Wl,
    queue: EventQueue<Wl>,
    cx: Ctx,
    kb: Keyboard,
    wins: Vec<Win<A::Msg>>,
    cached: Vec<Win<A::Msg>>,
    msgs: Vec<A::Msg>,
    windows_changed: bool,
    /// `glass::news` as it was looked at last.
    glass: (u64, u64),
    /// Whether the theme that shows is of glass, and light.
    worn: (bool, bool),
    /// And of which palette.
    dress: crate::theme::Palette,
    /// The change that is on its way, while some window has still to join it (`Engine::go`).
    went: Option<Went>,
    /// When the last one was asked for, and when the ones that are painted go without the rest.
    asked: Instant,
    starts: Option<Instant>,
    /// When the next frame of the ones that are on their way is to be handed over: the others are
    /// painted between two of them (`Engine::between`).
    beat: Option<Instant>,
    /// Some of the others was painted since the last of those frames; or nothing was from that
    /// one to the one before, with no time left between them: now it is, whatever it costs.
    fed: bool,
    starved: bool,
    /// The colors of the turn before this one.
    wore: crate::theme::Wore,
    /// Until when what is painted waits for the wallpaper to set off, that was told to.
    held: Option<Instant>,
    told: bool,
    /// A change of colors came in this turn.
    came: bool,
    /// When all the windows were painted, if they wait for something else.
    ready: Option<Instant>,
    /// Some window waits to be shown in its new colors and has not all its buffers.
    lacks: bool,
    /// The one that this turn's frames are of, if a bar was painted for it.
    moment: Option<Instant>,
    /// Until when the new colors wait for what is behind the glass in them.
    sees: Option<Instant>,
    /// It waited long enough: it goes with what there is.
    stands: bool,
    /// When another wallpaper was last behind the glass (`Engine::see_through`).
    walled: Option<Instant>,
    /// When the frames of this turn began, and what it takes at the end of one to
    /// hand them over: the box of a panel is painted there.
    began: Instant,
    commits: Duration,
    /// A bar has to be painted again for what hangs from it.
    joins: bool,
    quit: bool,
    next_blink: Option<Instant>,
    /// Times the caret changed since the last key or click.
    blinks: u8,
    fields: Fields,
    timers: Vec<(&'static str, Instant)>,
    /// Keyboard given back for a shortcut (`App::on_shortcut`): the window
    /// and when to try to grab it again.
    regrab: Option<(u32, Instant)>,
    /// A popup that lost the keyboard, and when it closes for that.
    focus_lost: Option<(u32, Instant)>,
    hovered_window: Option<u32>,
    tooltip: super::tooltip::Hover,
    /// Its state when the pointer left the window (id, place, state).
    tooltip_left: Option<(u32, (f32, f32), super::tooltip::Hover)>,
    tooltip_win: Option<Win<()>>,
    tooltip_cached: Option<Win<()>>,
    /// Transitions asked for in this turn of the loop, by window.
    transitions: std::collections::HashMap<String, Transition>,
    /// Windows the app closed that still play their closing transition.
    closing: Vec<Win<A::Msg>>,
    /// Only the bars are left: when to give back the memory of what closed.
    rest_at: Option<Instant>,
    /// Where the glass of each window that opens was the last time: its name, its output and scale.
    spots: Vec<((String, u32, u32), super::shape::Px)>,
    /// Something opens, and since when what already shows waits to be viewed.
    later: Option<Instant>,
    /// There is more to do for what opens: the next turn comes at once.
    again: bool,
    /// All that goes on a panel that opens was painted in this turn.
    fresh: bool,
    /// The outputs, or the main one of them, were others.
    settled: Option<Instant>,
    /// When the next transition frame is due (None in idle).
    next_frame: Option<Instant>,
    /// It also waits for the compositor to ask for it.
    awaiting: bool,
    /// A fixed rate instead (`NOSBAR_FPS`).
    clock: Option<FrameClock>,
    /// `next_frame` is only that late because nothing changes until then
    /// (`App::still_for`).
    dozing: bool,
    /// Window under the pointer, and whether it is that window's catcher.
    ptr: Option<(u32, bool)>,
    /// Pointer position on that window's output, physical. On the output and
    /// not on the surface: nothing tells of a surface that moves (a popup
    /// sliding in) under a pointer that doesn't.
    ptr_pos: (f32, f32),
    /// The last button press did something by itself.
    press_acted: bool,
    /// Output of the window the pointer last entered.
    pointer_out: u32,
    /// Output of the last click on one of our surfaces, until an IPC
    /// command comes (a shortcut opens popups where the focus is).
    click_out: Option<u32>,
    /// The pointer's output that came with the command being handled.
    cmd_out: Option<String>,
    /// Window with the keyboard focus.
    kb_focus: Option<u32>,
    /// The surface the compositor gives the keys to, as it last said.
    kb_surface: Option<ObjectId>,
    /// Keys per second and delay in ms (`wl_keyboard.repeat_info`).
    repeat_info: (i32, i32),
    /// Key held that repeats: window, keycode, next repeat.
    repeat: Option<(u32, u8, Instant)>,
}

/// Where a surface belongs: an open window (true = its catcher), a
/// closing one, or the tooltip.
enum WinRef {
    Open(usize, bool),
    Closing(usize),
    Tooltip,
}

fn field_win<M>(w: &mut Win<M>) -> field::Win<'_, M> {
    field::Win { id: w.id, tree: w.tree.as_ref(), node: w.node.as_ref(), vs: &mut w.vs, pending: &mut w.pending_input }
}

impl<A: App> Engine<A> {
    fn hide_tooltip(&mut self) {
        if let Some(mut w) = self.tooltip_win.take() {
            self.wl.unmap(&mut w);
            if let Some(b) = w.buf.take() {
                self.wl.free_buf(b);
            }
            w.canvas = None;
            self.tooltip_cached = Some(w);
        }
    }

    fn refresh_tooltip(&mut self) -> R<()> {
        if self.wins.iter().any(|w| w.press.is_some()) {
            self.tooltip.dismiss();
            return Ok(());
        }
        // Resolve the nearest tooltip ancestor after view rebuilds as well as
        // pointer events, so removed or changed content cannot leave stale tips.
        let target = self.wins.iter().find_map(|w| {
            if self.hovered_window != Some(w.id) {
                return None;
            }
            let (px, py) = self.tooltip.pointer;
            let (x, y) = w.in_layout((px as f32, py as f32));
            let path = hit_test(
                w.node.as_ref()?,
                x,
                y,
            )?;
            let tree = w.tree.as_ref()?;
            (0..=path.len()).rev().find_map(|n| {
                let el = element_at(tree, &path[..n])?;
                let text = el.tooltip.as_ref().filter(|t| !t.is_empty())?;
                Some(super::tooltip::Target {
                    window: w.id,
                    path: path[..n].to_vec(),
                    text: text.clone(),
                })
            })
        });
        if self.tooltip.update(target, Instant::now()) {
            self.hide_tooltip();
        }
        let Some(target) = self.tooltip.take_due(Instant::now()).cloned() else {
            return Ok(());
        };
        // On the hovered window's output, at its scale.
        let (out, scale, mon) = self
            .wins
            .iter()
            .find(|w| w.id == target.window)
            .map_or((self.wl.output, self.cx.scale, self.wl.monitor), |w| (w.out, w.scale, w.monitor));
        self.cx.scale = scale;
        let inside = self.wins.iter().position(|w| w.id == target.window && w.frame.is_some());
        let mut tree = super::tooltip::element(&target.text);
        // The notch and its bar, like the normal windows, have a font of their own.
        let condensed = self.wins.iter().find(|w| w.id == target.window).and_then(|w| w.tree.as_ref()).is_some_and(|t| {
            (0..target.path.len()).any(|n| element_at(t, &target.path[..n]).is_some_and(|e| e.style.font == Some(super::element::Font::Condensed)))
        });
        if inside.is_some() || condensed {
            normal::dress_tip(&mut tree);
        }
        self.cx.scale.element(&mut tree);
        let vs = ViewState::default();
        let inherit = self.cx.inherit();
        let max_width = mon.w.min(self.cx.scale.px(480.0) as u32) as f32;
        let (width, height) =
            Layouter::new(&mut self.cx, &vs).measure(&tree, &inherit, max_width, mon.h as f32);
        let (width, height) = (width.ceil().max(1.0) as u32, height.ceil().max(1.0) as u32);
        // Over a normal window they stay inside it, on a surface of its own.
        let mon = inside.map_or(mon, |i| self.wins[i].geom);
        // Centered on their element: outside the dock, so they never cover
        // the bar, or around a control. Over anything bigger, by the pointer.
        let anchor = self.wins.iter().find(|w| w.id == target.window).and_then(|w| {
            let node = w.node.as_ref()?;
            let WindowKind::Dock { edge, zone, .. } = w.spec.kind else {
                // Of a column of icons: on the side of the windows.
                if let Some((side, x)) = w.panel.as_ref().and_then(|p| p.tips()) {
                    let n = node_at(node, &target.path)?;
                    let (gap, cy) = (scale.px(4.0), w.geom.y as f32 + n.rect.y - w.origin.1 + n.rect.h / 2.0);
                    let x = if side == super::Side::Left { x + gap } else { x - gap - width as f32 };
                    return Some((w.monitor.x + x.round() as i32, (cy - height as f32 / 2.0).round() as i32));
                }
                let shift = (w.geom.x as f32 - w.origin.0, w.geom.y as f32 - w.origin.1);
                return super::tooltip::place(w.tree.as_ref()?, node, &target.path, shift, (width, height), mon);
            };
            let n = node_at(node, &target.path)?;
            let cx = w.geom.x as f32 + n.rect.x - w.origin.0 + n.rect.w / 2.0;
            let cy = w.geom.y as f32 + n.rect.y - w.origin.1 + n.rect.h / 2.0;
            Some(match edge {
                Edge::Left => (
                    w.geom.x + w.geom.w as i32,
                    (cy - height as f32 / 2.0).round() as i32,
                ),
                Edge::Top => (
                    (cx - width as f32 / 2.0).round() as i32,
                    w.geom.y + scale.px(zone as f32) as i32,
                ),
                Edge::Right => (
                    w.geom.x - width as i32,
                    (cy - height as f32 / 2.0).round() as i32,
                ),
                Edge::Bottom => (
                    (cx - width as f32 / 2.0).round() as i32,
                    w.geom.y - height as i32,
                ),
            })
        });
        let (x, y) = anchor.unwrap_or_else(|| {
            let (px, py) = self.tooltip.pointer;
            let below = py + self.cx.scale.px(20.0) as i32;
            let y = if below + height as i32 <= mon.y + mon.h as i32 {
                below
            } else {
                py - height as i32 - self.cx.scale.px(8.0) as i32
            };
            (px + self.cx.scale.px(12.0) as i32, y)
        });
        let x = x.clamp(mon.x, mon.x + mon.w.saturating_sub(width) as i32);
        let y = y.clamp(mon.y, mon.y + mon.h.saturating_sub(height) as i32);
        let spec = WindowSpec {
            name: wl::TOOLTIP.into(),
            kind: WindowKind::Overlay {
                rect: Some(Rect {
                    x: x - mon.x,
                    y: y - mon.y,
                    w: width,
                    h: height,
                }),
                close_on_outside: false,
                click_through: true,
            },
        };
        let geom = Rect {
            x,
            y,
            w: width,
            h: height,
        };
        let mut w = if let Some(mut w) = self.tooltip_cached.take() {
            self.wl.reopen(&mut w, spec, out)?;
            w.geom = geom;
            w
        } else {
            self.wl.create_at::<()>(&spec, geom, out)?
        };
        // A tooltip never takes clicks.
        w.input_shape = Some(Vec::new());
        let node = Layouter::new(&mut self.cx, &vs).layout(&tree, width as f32, height as f32);
        let mut canvas = Pixmap::new(width, height).ok_or("tooltip canvas")?;
        // Over a window it has the light of the room, that is there at once: it goes
        // before any picture of what is under it could come.
        let place = super::shape::Px { x0: geom.x, y0: geom.y, x1: geom.x + geom.w as i32, y1: geom.y + geom.h as i32 };
        let asks = inside.is_none() && glass::Recipe::now().is_some();
        let wanted = self.wl.wants(self.wl.output_name(out), wl::TOOLTIP, None, Some(place).filter(|_| asks), scale);
        self.cx.on = if inside.is_some() { None } else { self.wl.on_at(out, wl::TOOLTIP, geom, None, scale) };
        Painter::new(&mut self.cx, &vs)
            .paint_root(&tree, &node, &mut canvas);
        drop(wanted);
        w.canvas = Some(canvas);
        self.wl.upload(&mut w, None)?;
        if let Some(on) = inside.and_then(|i| self.wins[i].surf.as_ref()) {
            let k = scale.surface();
            w.surf = Some(self.wl.tip(on, ((x as f32 / k).round() as i32, (y as f32 / k).round() as i32))?);
            w.mapped = true;
            w.dirty = true;
            w.full_damage = true;
        } else {
            self.wl.map(&mut w)?;
        }
        self.tooltip_win = Some(w);
        Ok(())
    }

    fn effects(&mut self, fx: Vec<Effect>) {
        for f in fx {
            match f {
                Effect::Spawn(cmd) => spawn(&cmd),
                Effect::WindowsChanged => {
                    self.windows_changed = true;
                    // Something opens: until its first frame there are 20 to 40 ms with none, and
                    // memory going back meanwhile would hold it (`services::memory`).
                    super::moved();
                }
                Effect::Repaint => {
                    self.hide_tooltip();
                    self.resize_text();
                    for w in &mut self.wins {
                        w.need_view = true;
                        w.need_paint = true;
                        w.full_upload = true;
                    }
                }
                Effect::Recolor => {
                    self.hide_tooltip();
                    let (now, pace) = (Instant::now(), Pace::new(self.wins.iter().any(|w| w.recolor.as_ref().is_some_and(Recolor::hurries))));
                    for w in &mut self.wins {
                        if w.stays.is_none() {
                            w.stays = Self::stays(&self.wl, w, self.wore);
                        }
                        if w.stays.is_none() {
                            let rings = rings::Rings::of(&self.wl, w, self.wore);
                            w.repaint(now, pace);
                            w.rings = rings.filter(|_| w.waits());
                        }
                    }
                    // This turn has enough with what it was told.
                    (self.came, self.asked, self.starts) = (true, now, None);
                    if let Some(went) = self.went.take() {
                        (self.worn, self.dress) = (went.to, went.dress);
                    }
                    if worn().0 {
                        // With what is behind it as this theme has it, or it would be
                        // another change in the middle of this one.
                        self.sees = self.sees.filter(|until| *until > now).or(Some(now + READS));
                        self.stands = false;
                    }
                    self.transitions.retain(|name, _| !self.wins.iter().any(|w| w.spec.name == *name && w.waits()));
                }
                Effect::Timer { id, ms } => {
                    self.timers.retain(|(t, _)| *t != id);
                    self.timers
                        .push((id, Instant::now() + std::time::Duration::from_millis(ms)));
                }
                Effect::Focus { window, field, all } => self.fields.wanted.push((window, field, all)),
                Effect::Reveal { ref window, .. } if self.windows_changed && !self.wins.iter().any(|w| w.spec.name == *window) => self.fields.reveals.push(f),
                Effect::Reveal { window, scroll, from, to, view } => {
                    for w in self.wins.iter_mut().filter(|w| w.spec.name == window) {
                        let px = |v| w.scale.px(v);
                        w.vs.reveal(scroll.clone(), px(from), px(to), px(view));
                        w.need_paint = true;
                    }
                }
                Effect::CancelTimer(id) => self.timers.retain(|(t, _)| *t != id),
                Effect::ReleaseKeyboard => {
                    for i in 0..self.wins.len() {
                        self.release_keyboard(i);
                    }
                }
                Effect::HoldKeyboard(true) => {
                    for i in 0..self.wins.len() {
                        self.release_keyboard(i);
                    }
                    // Still marked as ours (a keyboard leave doesn't close
                    // it), but only taken back on HoldKeyboard(false).
                    if let Some((_, at)) = self.regrab.as_mut() {
                        *at = Instant::now() + KEYBOARD_HOLD_MAX;
                    }
                }
                Effect::HoldKeyboard(false) => {
                    if let Some((_, at)) = self.regrab.as_mut() {
                        *at = Instant::now();
                    }
                }
                Effect::Window { window, action } => {
                    if let Some(i) = self.normal_named(window) {
                        self.window_action(i, action);
                    }
                }
                Effect::Copy(data) => self.wl.copy(data),
                Effect::Paste { window } => {
                    if let Some(id) = self.normal_named(window).and_then(|i| self.wins[i].surf.as_ref()).map(Surf::id) {
                        self.wl.paste(id, self.app.accepts(window));
                    }
                }
                Effect::Quit => self.quit = true,
                // Popups and overlays only: a normal window (the editor)
                // changes at once.
                Effect::Transition { window, transition } => {
                    let normal = self
                        .wins
                        .iter()
                        .any(|w| w.spec.name == window && is_normal(&w.spec.kind));
                    // Its colors go first, and take the rest with them.
                    let waits = self.wins.iter().any(|w| w.spec.name == window && w.waits());
                    if transition::motion() != transition::Motion::Off && !normal && !waits {
                        transition::ask(&mut self.transitions, window, transition);
                    }
                }
            }
        }
    }

    fn sync_windows(&mut self) -> R<()> {
        self.windows_changed = false;
        self.settle_outputs();
        let specs = self.app.windows();
        let docks: Vec<(u32, String)> =
            self.wl.dock_outputs().into_iter().map(|o| (o, self.wl.output_name(o).unwrap_or_default().to_owned())).collect();
        for w in &mut self.wins {
            if let Some((s, title)) = specs.iter().find_map(|s| Some((s, w.spec.retitled(s)?))) {
                if let Some(surf) = &w.surf {
                    surf.set_title(title);
                }
                w.spec = s.clone();
            }
            // The same bar with another room (a dock that starts to hide).
            if let Some(s) = specs.iter().find(|s| rezoned(&w.spec, s)) {
                w.spec = s.clone();
                w.input_shape = None;
                w.need_paint = true;
                w.last_hash = None;
                if w.mapped {
                    self.wl.make_room(w)?;
                }
            }
        }
        let mut i = 0;
        let mut closed = false;
        while i < self.wins.len() {
            let w = &self.wins[i];
            // A bar stays while its output does, and is one that has it.
            let there = || docks.iter().any(|(o, name)| *o == w.out && self.app.on_monitor(&w.spec.name, name));
            let keep = specs.iter().any(|s| *s == w.spec) && (!is_dock(&w.spec.kind) || there());
            if keep {
                i += 1;
            } else {
                let w = self.wins.remove(i);
                if self.hovered_window == Some(w.id) {
                    self.hovered_window = None;
                }
                if self.kb_focus == Some(w.id) {
                    self.kb_focus = None;
                }
                self.hide_tooltip();
                self.tooltip.dismiss();
                let t = self.transitions.remove(&w.spec.name);
                if w.mapped && transition::motion() != transition::Motion::Off && w.panel.as_ref().is_some_and(|p| p.morph.is_some()) {
                    self.close_panel(w);
                    closed = true;
                    continue;
                }
                match t {
                    Some(t) if w.mapped && w.canvas.is_some() && !is_normal(&w.spec.kind) => {
                        self.start_closing(w, t)
                    }
                    _ => self.retire(w),
                }
                closed = true;
            }
        }
        if closed {
            self.cx.trim();
        }
        let bars = specs.iter().all(|s| is_dock(&s.kind));
        if !bars {
            self.rest_at = None;
        } else if closed {
            self.rest_at = Some(Instant::now() + REST);
        }
        for s in specs {
            if is_dock(&s.kind) {
                for (o, name) in &docks {
                    let o = *o;
                    if self.app.on_monitor(&s.name, name) && !self.wins.iter().any(|w| w.spec == s && w.out == o) {
                        self.open_window(&s, o)?;
                    }
                }
            } else if !self.wins.iter().any(|w| w.spec == s) {
                // Hyprland lets go of every button when a layer that takes
                // the keyboard shows: what is being dragged would fall.
                let clicked = self.click_out.is_some() && matches!(s.kind, WindowKind::Overlay { .. });
                let dragged = self.wl.hosts() && !crate::session::is_gnome() && self.dragging();
                let quiet = if crate::session::is_gnome() { clicked } else { self.wl.hosts() && clicked || dragged };
                // (Not what goes with the pointer.)
                let under = dragged && grabs_keyboard(&s.kind);
                let o = if follows_user(&s.kind) || self.app.on_pointer_monitor(&s.name) {
                    self.user_output()
                } else {
                    let named = self.app.belongs_on(&s.name).or_else(|| self.app.opens_on(&s.name));
                    named.and_then(|n| self.wl.output_named(&n)).unwrap_or(self.wl.output)
                };
                self.open_window(&s, o)?;
                if let Some(w) = self.wins.last_mut() {
                    (w.quiet, w.under) = (quiet, under);
                }
                if let Some(name) = self.wl.output_name(o) {
                    self.app.opened_on(&s.name, name);
                }
            }
        }
        let reveals = std::mem::take(&mut self.fields.reveals);
        self.effects(reveals);
        Ok(())
    }

    /// Open `s` on output `out`: the same window if it is still closing
    /// there, a cached one, or a new one.
    fn open_window(&mut self, s: &WindowSpec, out: u32) -> R<()> {
        // Opened again while its closing transition plays: carry on from
        // the frame on screen.
        if let Some(i) = self.closing.iter().position(|w| w.spec == *s && w.out == out) {
            let mut w = self.closing.remove(i);
            self.wl.unrelease(&mut w)?;
            w.vs = ViewState {
                blink_on: true,
                ..Default::default()
            };
            w.prev = None;
            w.pending_input = None;
            w.has_focus = false;
            w.need_view = true;
            w.need_paint = true;
            w.last_hash = None;
            // Closed and opened again at once: the keyboard never left, so
            // no enter comes.
            if self.kb_surface.as_ref().is_some_and(|id| w.has_surface(id) || w.has_catcher(id)) {
                w.has_focus = true;
                self.kb_focus = Some(w.id);
            }
            self.wins.push(w);
            return Ok(());
        }
        let cached = self
            .cached
            .iter()
            .position(|w| reusable(&w.spec, s) && w.out == out)
            .or_else(|| self.cached.iter().position(|w| reusable(&w.spec, s)));
        let w = if let Some(i) = cached {
            let mut w = self.cached.remove(i);
            self.wl.reopen(&mut w, s.clone(), out)?;
            w
        } else {
            self.wl.create(s, out)?
        };
        let mut w = w;
        if let WindowKind::Normal { size, .. } = s.kind {
            // As much of the app as it asks for, in letters of the size they have,
            // and with bigger ones no more than the screen has beside its bar.
            let most = |all: u32| (all as f32 * 0.86 / w.scale.surface()) as u32;
            let told = |v: u32, all: u32| if w.scale.text() > 1.0 { w.scale.told(v).min(most(all)).max(v.min(most(all))) } else { v };
            let size = [told(size.0, w.monitor.w), told(size.1, w.monitor.h)];
            w.frame = Some(normal::Frame::new(self.app.decorated(&s.name), self.app.large(&s.name), size.into()));
            self.wl.map(&mut w)?;
        }
        // What is behind it takes longer to come than it takes to be laid out: it is asked for
        // now, where it was the last time.
        let at = (s.name.clone(), out, w.scale.surface().to_bits());
        let spot = || {
            let r = self.app.spot(&s.name, Wl::screen_of(w.scale, w.monitor))?;
            let (from, px) = (w.scale.geometry(&s.kind, w.monitor), |v: i32| w.scale.px(v as f32) as i32);
            let there = super::shape::Px { x0: from.x + px(r.x), y0: from.y + px(r.y), x1: from.x + px(r.x + r.w as i32), y1: from.y + px(r.y + r.h as i32) };
            Some(Wl::steps(there, None, w.monitor))
        };
        let glass = glass::Recipe::now().is_some() && !is_normal(&s.kind);
        if let Some(pane) = self.spots.iter().find(|(k, _)| *k == at).map(|(_, pane)| *pane).or_else(spot).filter(|_| glass) {
            (w.pane, w.wanted) = (Some(pane), self.wl.wants(self.wl.output_name(out), &s.name, None, Some(pane), w.scale));
        }
        self.wins.push(w);
        Ok(())
    }

    /// Where the user is: the output of their last click on one of our
    /// surfaces; for a shortcut, the output its command carries (the one
    /// it names; else Hyprland's or GNOME's monitor under the pointer, sway's
    /// focused output; read when the command came); else the compositor's
    /// focused output (Hyprland and GNOME, as their events last said);
    /// else the one the pointer last entered; else the primary. Nothing
    /// here asks the compositor.
    fn user_output(&mut self) -> u32 {
        if let Some(o) = self.click_out.filter(|o| self.wl.has_output(*o)) {
            return o;
        }
        let named = |n: Option<&str>| n.and_then(|n| self.wl.output_named(n));
        if let Some(o) = named(self.cmd_out.as_deref()).or_else(|| named(crate::services::wm::focused_monitor().as_deref())) {
            return o;
        }
        if self.wl.has_output(self.pointer_out) {
            return self.pointer_out;
        }
        self.wl.output
    }

    /// Unmap a closed window and keep its server surfaces for reuse.
    fn retire(&mut self, mut w: Win<A::Msg>) {
        self.wl.unmap(&mut w);
        // Retain only server surfaces, not view trees, raster buffers or SHM.
        if let Some(b) = w.buf.take() {
            self.wl.free_buf(b);
        }
        w.canvas = None;
        w.panel = None;
        (w.pane, w.wanted) = (None, None);
        (w.recolor, w.painted) = (None, None);
        w.damage_mask = None;
        w.tree = None;
        w.node = None;
        w.prev = None;
        w.anim = None;
        w.damage = Default::default();
        w.vs.list.take();
        self.cached.push(w);
        while self.cached.len() > 12
            || self
                .cached
                .iter()
                .map(|w| u64::from(w.geom.w) * u64::from(w.geom.h) * 4)
                .sum::<u64>()
                > 32 * 1024 * 1024
        {
            self.wl.destroy(self.cached.remove(0));
        }
    }

    /// The app closed a window with a transition: it gives back keyboard
    /// and clicks right away and animates its last frame out.
    fn start_closing(&mut self, mut w: Win<A::Msg>, t: Transition) {
        let now = Instant::now();
        w.keep_colors(self.wl.rgba);
        (w.making, w.opens, w.kept) = (None, None, None);
        let old = w
            .canvas
            .take()
            .map(|pm| Snapshot::of(transition::Layer { pm, x: w.geom.x, y: w.geom.y }))
            .unwrap_or_default();
        let scale = w.scale.times(self.app.view_scale(&w.spec.name));
        let mut a = Anim::new(
            &t,
            |d| scale.px(d),
            now,
            old,
            Snapshot::default(),
            w.geom,
            w.geom,
            true,
            transition::motion(),
        );
        a.closing = true;
        log_start(&w.spec.name, &a, now);
        // It goes away in what it was painted in.
        (w.pane, w.wanted) = (None, None);
        w.anim = Some(a);
        w.prev = None;
        w.press = None;
        w.drag = None;
        w.pointer = None;
        self.wl.release(&mut w);
        w.need_paint = true;
        self.closing.push(w);
    }

    /// The same for a window with a panel: back into what it came out of.
    fn close_panel(&mut self, mut w: Win<A::Msg>) {
        // The frame it left stays under the veil.
        w.keep_colors(self.wl.rgba);
        w.stop();
        if let Some(p) = w.panel.as_mut() {
            p.rests = false;
            if let Some(m) = p.morph.as_mut() {
                m.close(transition::motion(), Instant::now());
            }
        }
        w.press = None;
        w.drag = None;
        w.pointer = None;
        self.wl.release(&mut w);
        self.closing.push(w);
    }

    /// The transition frames that are due, in every window and with what
    /// each transition already has, before anything else this turn: a
    /// change of a view, a transition that starts or ends (painted from
    /// scratch) and a closing window that goes away come after them, so
    /// they don't make a frame late. The changes show in the next frame.
    fn present_due(&mut self) {
        let now = Instant::now();
        for i in 0..self.wins.len() {
            let starting = self.transitions.contains_key(&self.wins[i].spec.name);
            let w = &mut self.wins[i];
            let playing = w.anim.as_ref().is_some_and(|a| !a.closing && !a.done(now));
            // A transition that starts or ends: `render` does it.
            if starting || !playing || !std::mem::take(&mut w.frame_due) {
                continue;
            }
            let layout_geom = w.scale.geometry(&w.spec.kind, w.monitor);
            let p0 = Instant::now();
            if let Err(err) = self.wl.present(w, (layout_geom.x, layout_geom.y), now) {
                eprintln!("nosbar: frame {}: {err}", w.spec.name);
            }
            step_time("present(due)", &w.spec.name, p0);
        }
        for w in &mut self.closing {
            if w.anim.as_ref().is_some_and(|a| !a.done(now)) && std::mem::take(&mut w.need_paint) {
                let origin = (w.geom.x, w.geom.y);
                if let Err(err) = self.wl.present(w, origin, now) {
                    eprintln!("nosbar: closing {}: {err}", w.spec.name);
                }
            }
        }
    }

    /// Frames of the windows that are closing; the finished ones go away.
    fn render_closing(&mut self) {
        let now = Instant::now();
        let mut k = 0;
        while k < self.closing.len() {
            let w = &mut self.closing[k];
            if w.panel_moving(now) {
                k += 1;
                continue;
            }
            if w.anim.as_ref().is_none_or(|a| a.done(now)) {
                let w = self.closing.remove(k);
                if let Some(a) = &w.anim {
                    log_end(&w.spec.name, a);
                }
                self.retire(w);
                continue;
            }
            if std::mem::take(&mut w.need_paint) {
                let origin = (w.geom.x, w.geom.y);
                if let Err(err) = self.wl.present(w, origin, now) {
                    eprintln!("nosbar: closing {}: {err}", w.spec.name);
                }
            }
            k += 1;
        }
    }

    /// Paint the window's transition frame at this moment, starting the
    /// pending transition if there is one. False: nothing to animate (or it
    /// just ended), the normal path paints.
    fn render_anim(&mut self, i: usize, pending: Option<Transition>) -> R<bool> {
        let now = Instant::now();
        let until = self.until().max(now + LITTLE);
        self.cx.scale = self.wins[i].scale;
        self.cx.on = self.wl.on(&self.wins[i]);
        let there = self.pointer_win().filter(|p| p.0 == i).map(|(_, x, y)| (x, y));
        let w = &mut self.wins[i];
        w.vs.glass = Wl::seen(w, &self.cx.on);
        let Some(tree) = w.tree.as_ref() else {
            return Ok(false);
        };
        // Each step of a list on its way would paint the page that moves again.
        w.vs.arrive();
        let layout_geom = w.scale.geometry(&w.spec.kind, w.monitor);
        let (ww, wh) = (layout_geom.w, layout_geom.h);
        let p0 = Instant::now();
        let hash = frame_hash_with_path(tree, &w.vs, ww, wh, &mut w.hash_path);
        step_time("hash", &w.spec.name, p0);
        let changed = w.last_hash != Some(hash);
        let opening = !w.mapped;
        let pending = pending.filter(|t| !w.anim.as_ref().is_some_and(|a| a.outlasts(t, now)));
        if pending.is_some() && !changed && !opening && w.anim.is_none() {
            // Nothing visible changed: no transition. (It stays for
            // the other windows of the same name, a bar on each output;
            // the map is cleared once every window rendered.)
            let was = w.prev.take();
            w.node = w.node.take().or(was.map(|(_, node)| node));
            return Ok(false);
        }
        // A closing transition with nothing new to go to (the window opened
        // again without one) just stops.
        if pending.is_none() && w.anim.as_ref().is_some_and(|a| a.closing || a.done(now)) {
            w.stop();
            return Ok(false);
        }
        if changed || pending.is_some() {
            let work = Instant::now();
            let p0 = Instant::now();
            // Before it sets off nobody sees it: the words that are new in it take the turns they need.
            let node = match &pending {
                Some(t) if w.anim.is_none() => Layouter::new(&mut self.cx, &w.vs).layout_by(tree, ww as f32, wh as f32, until).ok_or(t),
                _ => Ok(Layouter::new(&mut self.cx, &w.vs).layout(tree, ww as f32, wh as f32)),
            };
            step_time("layout", &w.spec.name, p0);
            let node = match node {
                Ok(node) => node,
                Err(t) => {
                    (w.opens, w.need_paint) = (Some(t.clone()), true);
                    w.unlaid();
                    return Ok(true);
                }
            };
            let mut hash = hash;
            Self::ask_behind(&self.wl, w, &node);
            if w.panel.is_some() {
                self.cx.on = self.wl.on(w);
            }
            let Some(tree) = w.tree.as_ref() else { return Ok(false) };
            // It goes to another page under a pointer that is still: what was pointed at is a place in
            // the tree of the one before, and in this one something else has it, that nobody points at.
            // (With a panel nothing is, until the pointer moves: `Panel::declare`.)
            if let Some((x, y)) = there.filter(|_| pending.is_some() && w.panel.is_none() && w.drag.is_none()) {
                let hit = hit_test(&node, x, y);
                if hit != w.vs.hover {
                    let was = std::mem::replace(&mut w.vs.hover, hit);
                    w.vs.look_at_icons(tree);
                    w.vs.icons.drops.arrive();
                    w.told.get_or_insert(was);
                    hash = frame_hash_with_path(tree, &w.vs, ww, wh, &mut w.hash_path);
                }
            }
            let pane = self.wl.glass_in(w, tree, &node);
            if pane != w.pane {
                w.pane = pane;
                (w.stood, w.truth) = (None, None);
                w.wanted = self.wl.wants(self.wl.output_under(w).as_deref(), &w.spec.name, w.wanted.take(), pane, w.scale);
                self.cx.on = self.wl.on(w);
                w.vs.glass = Wl::seen(w, &self.cx.on);
                hash = frame_hash_with_path(tree, &w.vs, ww, wh, &mut w.hash_path);
            }
            // (Its own place, without what it was asked for with: it would only grow.)
            let had = w.pane.take();
            let own = had.filter(|_| pending.is_some() && !is_normal(&w.spec.kind)).and_then(|_| self.wl.glass_in(w, tree, &node));
            w.pane = had;
            if let Some(pane) = own {
                let at = (w.spec.name.clone(), w.out, w.scale.surface().to_bits());
                self.spots.retain(|(k, _)| *k != at);
                self.spots.push((at, pane));
                if self.spots.len() > 12 {
                    self.spots.remove(0);
                }
            }
            let p0 = Instant::now();
            let crop = on_grid(crop_rect(&w.spec.kind, tree, &node, ww, wh), &w.spec.kind, w.scale.surface());
            let to = Rect {
                x: layout_geom.x + crop.x as i32,
                y: layout_geom.y + crop.y as i32,
                w: crop.w as u32,
                h: crop.h as u32,
            };
            let offset = (layout_geom.x as f32, layout_geom.y as f32);
            if let Some(transition) = pending {
                let mut new = transition::Sketch::new(&self.cx, &w.vs, tree, &node, offset, to, None);
                // The way back from where it is, or out of a frozen frame, has
                // no old pictures.
                let mut old = w.prev.take().filter(|_| w.anim.is_none()).map(|(pt, pn)| {
                    (transition::Sketch::new(&self.cx, &w.vs, &pt, &pn, offset, w.geom, w.canvas.as_ref()), pt, pn)
                });
                if let (Some((mut had, says, _)), Some((old, ..))) = (w.kept.take(), &mut old) {
                    new.take_from(&mut had, &says, true);
                    old.take_from(&mut had, &says, false);
                }
                if w.anim.is_none() {
                    new.ask(&mut self.cx, tree, &node);
                }
                w.making = Some(Making { transition, since: now, hash, to, offset, new, old, took: work.elapsed() });
                w.node = Some(node);
                w.laid = None;
                // What it was laid out with is most of what a turn has: its pictures start in the
                // next one.
                if w.anim.is_none() && now.elapsed() > LITTLE {
                    return Ok(true);
                }
                return self.make_on(i, now).map(|_| true);
            }
            // The box heads for its new size at the pace of its content.
            let factor = w.scale.factor();
            let carried = w.panel.as_mut().map_or((0, 0), |p| p.play(tree, &node, factor, None, now));
            let new = w.anim.as_mut().map(|a| a.renew(&mut self.cx, &w.vs, tree, &node, offset, to)).unwrap_or_default();
            Self::looked(w, self.cx.on.as_ref(), true);
            step_time("snap(change)", &w.spec.name, p0);
            let p0 = Instant::now();
            if let Some(a) = w.anim.as_mut() {
                a.shift_old(carried);
                a.set_new(new, to);
            }
            step_time("set_new", &w.spec.name, p0);
            // Goes up at once, down slowly.
            w.rebuild = work.elapsed().max(w.rebuild.mul_f32(0.75));
            w.rebuilt = Some(Instant::now());
            w.node = Some(node);
            w.laid = None;
            w.last_hash = Some(hash);
            self.cx.end_frame();
        }
        // The first frame of a transition goes out at once; the others when
        // the clock says. A change in between waits for the next one, so
        // frames keep their pace and nothing is drawn twice.
        if std::mem::take(&mut w.frame_due) {
            let p0 = Instant::now();
            self.wl.present(w, (layout_geom.x, layout_geom.y), now)?;
            step_time("present", &w.spec.name, p0);
        }
        Ok(true)
    }

    /// Go on with the pictures of a transition that is about to start
    /// (`Win::making`) until this turn, which began at `since`, has done its
    /// part. With the last one it starts.
    fn make_on(&mut self, i: usize, since: Instant) -> R<()> {
        let scale = self.wins[i].scale.times(self.app.view_scale(&self.wins[i].spec.name));
        let until = self.until();
        let w = &mut self.wins[i];
        let (Some(mut m), Some(tree), Some(node)) = (w.making.take(), &w.tree, &w.node) else { return Ok(()) };
        self.cx.scale = w.scale;
        let p0 = Instant::now();
        // One on its way already would stand still.
        let whole = w.anim.is_some();
        if !whole && self.cx.images.waiting() && m.since.elapsed() < DECODES {
            w.making = Some(m);
            return Ok(());
        }
        // What is behind its glass is on its way: it opens with it.
        let mut on = self.wl.on(w);
        if !whole && w.panel.is_none() && on.as_ref().is_some_and(|on| on.behind.soon) {
            if on.as_ref().is_some_and(|on| on.behind.veil.is_none()) {
                // With the light of each window where it is: that, and the windows as it opens.
                w.stood.clone_from(&on);
            } else if m.since.elapsed() < LOOKS {
                w.making = Some(m);
                return Ok(());
            } else if self.wl.output_name(w.out).is_some_and(|o| crate::services::behind::late(o, &w.spec.name)) {
                on = self.wl.on(w);
            }
        }
        let glass = Wl::seen(w, &on);
        self.cx.on = on;
        if glass != w.vs.glass {
            w.vs.glass = glass;
            let at = w.scale.geometry(&w.spec.kind, w.monitor);
            m.hash = frame_hash_with_path(tree, &w.vs, at.w, at.h, &mut w.hash_path);
        }
        let (cx, vs) = (&mut self.cx, &w.vs);
        // One each turn at the least.
        let mut first = true;
        while (whole || std::mem::take(&mut first) || Instant::now() < until)
            && (m.new.piece(cx, vs, tree, node) || m.old.as_mut().is_some_and(|(old, tree, node)| {
                old.like(&m.new);
                old.piece(cx, vs, tree, node)
            }))
        {}
        m.took += p0.elapsed();
        let ready = m.new.ready() && m.old.as_ref().is_none_or(|o| o.0.ready());
        step_time(if ready { "snap(start)" } else { "snap(part)" }, &w.spec.name, p0);
        // It starts in a turn of its own: the next frame waits for how long this
        // one took (`schedule`).
        if !ready || !whole && p0.elapsed() > LITTLE && Instant::now() > until {
            w.making = Some(m);
            return Ok(());
        }
        let Making { transition: t, hash, to, offset, new, old, took, .. } = m;
        // A change to come costs about the same: layout and pictures.
        (w.rebuild, w.rebuilt) = (took, Some(Instant::now()));
        let p0 = Instant::now();
        // The box heads for its new size at the pace of its content.
        let factor = w.scale.factor();
        let carried = w.panel.as_mut().map_or((0, 0), |p| p.play(tree, node, factor, Some(t.lasts()), since));
        // Not taken out of the map: every window of this name (the bar on each
        // output) starts it this turn.
        let interrupted = w.anim.is_some();
        w.comes_in = !w.mapped && !interrupted;
        let mut back = Duration::ZERO;
        let mut shown = false;
        let (mut old, mut from) = if let Some(a) = w.anim.take() {
            log_end(&w.spec.name, &a);
            if a.closing {
                // Opened again while it closed: the opening from the point that
                // matches what shows (the closing in reverse), not a second
                // picture.
                back = a.reverse(since, t.ms);
                (Snapshot::default(), to)
            } else {
                // Interrupted: start from what is on screen, named elements
                // where they are now.
                (a.freeze(since), w.geom)
            }
        } else if let Some((old, was, _)) = old {
            // What the window has is that, with the pointer where it is.
            let at = w.scale.geometry(&w.spec.kind, w.monitor);
            shown = w.panel.is_none() && w.last_hash == Some(frame_hash_with_path(&was, &w.vs, at.w, at.h, &mut w.hash_path));
            (old.done(), w.geom)
        } else if !w.mapped {
            (Snapshot::default(), to)
        } else {
            // The first frame is made out of nothing: it has no use for this one.
            let was = w.canvas.take().map(|pm| Snapshot::of(transition::Layer { pm, x: w.geom.x, y: w.geom.y }));
            (was.unwrap_or_default(), w.geom)
        };
        old.shift(carried);
        from = Rect { x: from.x + carried.0, y: from.y + carried.1, ..from };
        // The clock starts once the pictures are ready: a slow first frame (a big
        // popup) still shows the whole way instead of landing near the end.
        let start = Instant::now() - back;
        let says = new.says();
        let mut a = Anim::new(&t, |d| scale.px(d), start, old, new.done(), from, to, true, transition::motion());
        a.still_root = interrupted && back.is_zero();
        a.says = says;
        if let Some(canvas) = w.canvas.as_ref().filter(|_| shown) {
            a.from_shown(canvas);
        }
        if let Some(p) = w.panel.as_mut() {
            a.boxed();
            p.begin(since, a.start);
        }
        step_time(if interrupted { "old+plan(interrupted)" } else { "old+plan" }, &w.spec.name, p0);
        log_start(&w.spec.name, &a, since);
        w.anim = Some(a);
        w.last_hash = Some(hash);
        w.frame_due = false;
        Self::looked(w, self.cx.on.as_ref(), true);
        self.cx.end_frame();
        let p0 = Instant::now();
        self.wl.present(w, (offset.0 as i32, offset.1 as i32), since)?;
        step_time("present", &w.spec.name, p0);
        Ok(())
    }

    /// It opened over what was known of what is behind it, and that is there now.
    fn shows(&self, w: &Win<A::Msg>) -> Option<glass::On> {
        let waits = w.stood.is_none() || !w.mapped || w.making.is_some() || w.painted.is_some() || w.need_paint || w.need_view || w.recolor.is_some();
        self.wl.over(w).filter(|on| !waits && !on.behind.soon)
    }
    /// From when there is time for a piece of something, with a transition that plays: now, or
    /// once its next frame is out.
    fn gap(&self) -> Instant {
        let now = Instant::now();
        self.next_frame.filter(|t| *t > now && now + LITTLE * 2 > *t).unwrap_or(now)
    }

    /// The pictures of the windows behind what opens are there: it is painted over them, a piece
    /// at a time between its frames, and that takes the place of what it opened with over the way
    /// that is left (`Anim::turns`). Once it is open, as it goes to other colors.
    fn truths(&mut self) {
        for i in 0..self.wins.len() {
            let Some(on) = self.shows(&self.wins[i]) else { continue };
            if self.gap() > Instant::now() {
                continue;
            }
            let until = self.until();
            let w = &mut self.wins[i];
            let now = Instant::now();
            let to = w.anim.as_ref().filter(|a| a.opens() && !a.done(now)).map(|a| a.to);
            let (Some(to), Some(tree), Some(node)) = (to, &w.tree, &w.node) else {
                if w.anim.is_none() {
                    w.repaint(now, Pace::new(false));
                    self.again = true;
                }
                continue;
            };
            let at = w.scale.geometry(&w.spec.kind, w.monitor);
            let id = on.behind.id;
            self.cx.scale = w.scale;
            self.cx.on = Some(on);
            let had = std::mem::replace(&mut w.vs.glass, id);
            let begun = w.truth.take().filter(|(_, of, over)| (*of, *over) == (w.last_hash, id));
            let mut sketch = begun.map_or_else(|| transition::Sketch::new(&self.cx, &w.vs, tree, node, (at.x as f32, at.y as f32), to, None), |t| t.0);
            // One, and another if there is time for as much again: two of a big window were a frame.
            let mut last = now;
            while sketch.piece(&mut self.cx, &w.vs, tree, node) {
                let began = std::mem::replace(&mut last, Instant::now());
                if last + (last - began) > until {
                    break;
                }
            }
            if !sketch.ready() {
                w.vs.glass = had;
                w.truth = Some((sketch, w.last_hash, id));
                step_time("truth(part)", &w.spec.name, now);
                continue;
            }
            w.last_hash = Some(frame_hash_with_path(tree, &w.vs, at.w, at.h, &mut w.hash_path));
            w.stood = None;
            if let Some(a) = w.anim.as_mut() {
                a.says = sketch.says();
                a.turns(sketch.done(), Instant::now());
            }
            Self::looked(w, self.cx.on.as_ref(), true);
            self.cx.end_frame();
            step_time("truth(last)", &w.spec.name, now);
        }
    }

    /// A transition frame is due: windows that animate paint again, the
    /// ones whose app view moves (`App::animating`) are viewed again.
    fn tick(&mut self) -> Option<Instant> {
        let due = self.next_frame.filter(|_| self.frame_deadline().is_some_and(|t| t <= Instant::now()))?;
        self.next_frame = None;
        self.awaiting = false;
        let now = Instant::now();
        for w in self.wins.iter_mut() {
            if let Some(a) = &w.anim {
                // Its next frame is of its pictures (`present_due`): only when it ends, or
                // another one begins, is there something else to look at.
                w.need_paint |= a.closing || a.done(now) || self.transitions.contains_key(&w.spec.name);
                w.frame_due = true;
                if !a.done(now) {
                    w.vs.icons.drops.hold(super::transition::now());
                }
            }
            // A list on its way to a row, an icon under the pointer.
            if w.vs.roll_on(now) | w.vs.icons.step() {
                let waits = w.waits() && !w.need_paint && w.painted.is_none();
                (w.need_paint, w.put_by) = (!waits, waits);
                w.rings.iter_mut().for_each(|r| r.due = true);
            }
            // Normal windows go at the pace of their frame callbacks.
            if w.frame.is_some() {
                continue;
            }
            // Also once right after it stops: the last value.
            let moves = self.app.animating(&w.spec.name);
            if transition::track_view(&w.spec.name, moves, now) {
                let part = moves && w.anim.is_none() && (self.app.still_for(&w.spec.name).is_some() || !w.waits() && self.app.glided(&w.spec.name).is_some());
                w.need_part |= part;
                w.ticked |= !part && !w.stirred && !w.need_view;
                w.stirred |= !part;
            }
        }
        for w in &mut self.closing {
            w.need_paint = true;
        }
        Some(due)
    }

    /// Schedule the next frame while something moves; nothing in idle.
    fn schedule(&mut self, due: Option<Instant>, frame_start: Instant) {
        // Panels move on their own frame callbacks (`Wl::commit_panel`).
        let moves = |w: &Win<A::Msg>| {
            w.anim.is_some()
                || (w.mapped && (w.vs.moving.rolling() || w.vs.icons.moving()))
                || (w.mapped && w.frame.is_none() && (self.app.animating(&w.spec.name) || transition::view_tracked(&w.spec.name)))
        };
        let shown = |w: &Win<A::Msg>| w.surf.as_ref().is_some_and(|s| s.frame_pending);
        let closing = self.closing.iter().filter(|w| w.panel.is_none());
        let moving: Vec<&Win<A::Msg>> = self.wins.iter().filter(|w| moves(w)).chain(closing).collect();
        // Parts that only change now and then: until the first one does. It
        // is worked out again each time, for something else may move by then.
        let still = |w: &&Win<A::Msg>| self.app.still_for(&w.spec.name).filter(|_| w.anim.is_none() && !w.vs.moving.rolling() && !w.vs.icons.moving()).unwrap_or_default();
        let wait = moving.iter().map(still).min().filter(|d| !d.is_zero());
        let dozed = self.next_frame.take_if(|_| std::mem::replace(&mut self.dozing, wait.is_some()));
        if let Some(wait) = wait {
            let next = Instant::now() + wait;
            self.next_frame = Some(dozed.map_or(next, |t| t.min(next)));
            self.awaiting = false;
        } else if moving.is_empty() {
            self.next_frame = None;
            self.awaiting = false;
        } else if self.next_frame.is_none() {
            if let Some(clock) = self.clock {
                // Keep a steady cadence from the frame that was due, without
                // trying to catch up after a slow one.
                self.next_frame = clock.next(due.unwrap_or(frame_start), true).map(|t| t.max(frame_start));
                return;
            }
            // When the compositor asks for the next one; nothing new to
            // show, a refresh later. What does not fit in one skips some:
            // a third of the time is left for everything else. (Of what
            // does fit, one of 2.8 ms or more skipped the next one too.)
            self.awaiting = moving.iter().any(|w| shown(w));
            let refresh = moving.iter().map(|w| self.wl.refresh_of(w.out)).min().unwrap_or(Duration::from_millis(16));
            let took = frame_start.elapsed();
            let rest = if took < refresh.mul_f32(FITS) { took } else { took.mul_f32(1.5) };
            self.next_frame = Some(frame_start + if self.awaiting { rest } else { refresh.max(rest) });
        }
    }

    /// When the next transition frame is drawn at the latest.
    fn frame_deadline(&self) -> Option<Instant> {
        self.next_frame.map(|t| if self.awaiting { t + FRAME_LATE } else { t })
    }

    /// The compositor is ready for the next frame of window `r`.
    fn frame_ready(&mut self, r: &WinRef) {
        if matches!(r, WinRef::Open(..) | WinRef::Closing(_)) {
            self.awaiting = false;
        }
    }

    fn win_index(&self, id: u32) -> Option<usize> {
        self.wins.iter().position(|w| w.id == id)
    }

    fn mark_all_views(&mut self) {
        for w in &mut self.wins {
            w.need_view = true;
        }
    }

    fn outside(&mut self, i: usize) {
        let name = self.wins[i].spec.name.clone();
        let fx = self.app.on_outside_click(&name);
        self.effects(fx);
        self.mark_all_views();
    }

    fn update_cursor(&mut self, i: usize) {
        let w = &self.wins[i];
        // What is dragged keeps its own, wherever it goes.
        let on = w.drag.as_ref().map(|d| &d.0).or(w.vs.hover.as_ref());
        let shape = match (w.tree.as_ref(), on) {
            (Some(tree), Some(path)) => cursor_for(tree, path),
            _ => CursorShape::Default,
        };
        let shape = self.frame_cursor(i).unwrap_or(shape);
        self.wl.smooth = is_normal(&w.spec.kind) && w.vs.hover.as_ref().is_some_and(|p| self.wheel_target(i, p).is_some());
        if trace() && self.wl.cursor_shown != Some(shape) {
            eprintln!("wl cursor {shape:?} {}", w.spec.name);
        }
        self.wl.set_cursor(shape);
    }

    /// Where the pointer is now, that moved.
    fn set_hover(&mut self, i: usize, new: Option<Path>) {
        self.lights(i, new, true);
    }
    /// `moved`: or it is still, and what is under it is another thing. Where the app thinks that
    /// the pointer is somewhere else (`Win::told`) that is as it was.
    fn lights(&mut self, i: usize, new: Option<Path>, moved: bool) {
        let w = &mut self.wins[i];
        let told = w.told.take();
        let still = told.is_some() && !moved;
        if w.vs.hover == new && (still || told.as_ref().is_none_or(|t| *t == new)) {
            w.told = told.filter(|t| still && *t != new);
            return;
        }
        let old = w.vs.hover.take();
        w.vs.hover = new.clone();
        let Some(tree) = w.tree.as_ref() else { return };
        w.vs.look_at_icons(tree);
        let common = match (&old, &new) {
            (Some(a), Some(b)) => Some(a.iter().zip(b).take_while(|(x, y)| x == y).count()),
            _ => None,
        };
        let mut visual = false;
        for p in [&old, &new].into_iter().flatten() {
            // prefixes not shared with the other path (lengths common+1 ..= len)
            visual |= path_has_style(tree, p, common.map_or(0, |c| c + 1), false);
        }
        let events = match told {
            Some(t) if still => {
                w.told = (t != new).then_some(t);
                Vec::new()
            }
            told => super::layout::pointed(tree, told.unwrap_or(old).as_deref(), new.as_deref()),
        };
        if visual {
            w.need_paint = true;
            // All of it as it is now, and not one row each way.
            w.painted = w.painted.map(|_| (0, 0));
        }
        self.msgs.extend(events);
    }

    fn slider_value(
        scale: super::scale::Scale,
        n: &LNode,
        el: &Element<A::Msg>,
        px: f32,
        py: f32,
    ) -> Option<f32> {
        let Kind::Slider {
            dir,
            knob,
            grip,
            thickness,
            ..
        } = &el.kind
        else {
            return None;
        };
        let c = n.content;
        let kd = knob_len(knob.is_some(), *grip, *thickness, scale);
        let v = match dir {
            super::element::Direction::Row => (px - (c.x + kd / 2.0)) / (c.w - kd).max(1.0),
            super::element::Direction::Column => {
                ((c.bottom() - kd / 2.0) - py) / (c.h - kd).max(1.0)
            }
        };
        Some(v.clamp(0.0, 1.0))
    }

    /// Pointer position over an `on_drag` element, as fractions of its content box.
    fn drag_at(&self, i: usize, path: &Path, px: f32, py: f32, phase: super::element::DragPhase) -> super::element::Drag {
        let c = self.wins[i].node.as_ref().and_then(|n| node_at(n, path)).map(|n| n.content).unwrap_or_default();
        let k = self.wins[i].scale.factor();
        super::element::Drag { phase, x: (px - c.x) / c.w.max(1.0), y: (py - c.y) / c.h.max(1.0), at: (px / k, py / k) }
    }

    fn drag_to(&mut self, i: usize, (path, held): &Held<A::Msg>, px: f32, py: f32) {
        match held {
            Some(f) => {
                let d = self.drag_at(i, path, px, py, super::element::DragPhase::Move);
                self.msgs.push(f(d));
            }
            None => self.drag_slider(i, path, px, py),
        }
    }

    /// The button went up, or the pointer went where its release won't be heard.
    fn drag_end(&mut self, i: usize, px: f32, py: f32) {
        if let Some((path, Some(f))) = self.wins[i].drag.take() {
            let d = self.drag_at(i, &path, px, py, super::element::DragPhase::End);
            self.msgs.push(f(d));
        }
    }

    fn drag_slider(&mut self, i: usize, path: &Path, px: f32, py: f32) {
        let w = &self.wins[i];
        let (Some(tree), Some(node)) = (w.tree.as_ref(), w.node.as_ref()) else {
            return;
        };
        let (Some(el), Some(n)) = (element_at(tree, path), node_at(node, path)) else {
            return;
        };
        let Some(v) = Self::slider_value(self.wins[i].scale, n, el, px, py) else {
            return;
        };
        if let Kind::Slider {
            on_change: Some(f),
            value,
            ..
        } = &el.kind
        {
            if (v - value).abs() > 0.001 {
                self.msgs.push(f(v));
            }
        }
    }

    /// What a text field left to do after a key, a click or a paste.
    fn field_done(&mut self, i: usize, done: Done<A::Msg>) {
        self.msgs.extend(done.msgs);
        if let Some(text) = done.copy {
            self.wl.copy(ClipData::text(&text));
        }
        let w = &mut self.wins[i];
        w.vs.blink_on = true;
        w.need_paint = true;
        self.next_blink = Some(Instant::now() + BLINK);
        self.blinks = 0;
        if let Some(field) = done.paste {
            let id = w.id;
            self.wl.paste_text(id, &field);
        }
    }

    fn paste_into(&mut self, i: usize, field: &super::element::Key, text: &str) {
        if let Some(done) = field::paste(&mut self.cx.text, field_win(&mut self.wins[i]), field, text) {
            self.field_done(i, done);
        }
    }

    /// Clipboard text that threads finished reading.
    fn take_pasted(&mut self) {
        for (id, field, text) in field::delivered() {
            if let Some(i) = self.win_index(id) {
                self.paste_into(i, &field, &text);
            }
        }
    }

    /// The pointer moved (`Some`), or it is time to scroll again, with the
    /// button down in a text field.
    fn field_drag(&mut self, i: usize, at: Option<(f32, f32)>) {
        self.cx.scale = self.wins[i].scale;
        if self.fields.drag(&mut self.cx, field_win(&mut self.wins[i]), at) {
            self.wins[i].need_paint = true;
        }
    }

    fn scroll_held(&mut self) {
        if self.fields.next_scroll.is_some_and(|t| t <= Instant::now()) {
            match self.fields.held_window().and_then(|id| self.win_index(id)) {
                Some(i) => self.field_drag(i, None),
                None => self.fields.next_scroll = None,
            }
        }
    }

    /// Innermost prefix of `path` whose element has `on_pointer`.
    fn pointer_target(&self, i: usize, path: &Path) -> Option<Path> {
        let tree = self.wins[i].tree.as_ref()?;
        (0..=path.len())
            .rev()
            .find(|&n| element_at(tree, &path[..n]).is_some_and(|el| el.on_pointer.is_some()))
            .map(|n| path[..n].to_vec())
    }
    /// The same for the wheel: some leave it to the page they are on (`Element::steady`).
    fn wheel_target(&self, i: usize, path: &Path) -> Option<Path> {
        let tree = self.wins[i].tree.as_ref()?;
        self.pointer_target(i, path).filter(|p| element_at(tree, p).is_some_and(|el| !el.steady))
    }

    /// Two fingers over a list of rows: it goes with them, as far as it would
    /// in steps, until they let go. False: what is there goes in steps.
    fn follow(&mut self, dy: f64) -> bool {
        let Some((i, px, py)) = self.pointer_win() else { return false };
        let w = &self.wins[i];
        // A page that slides in is painted again for each bit they move.
        if w.anim.as_ref().is_some_and(Anim::pushes) {
            return false;
        }
        let (Some(tree), Some(node)) = (w.tree.as_ref(), w.node.as_ref()) else { return false };
        let Some(path) = hit_test(node, px, py).filter(|p| self.wheel_target(i, p).is_none()) else { return false };
        // What the wheel would go to.
        let Some((el, n)) = (0..=path.len()).rev().find_map(|n| {
            let (el, node) = (element_at(tree, &path[..n])?, node_at(node, &path[..n])?);
            let scrolls = el.on_scroll.is_some()
                || matches!(el.kind, Kind::TextArea { .. })
                || matches!(el.kind, Kind::Scroll { .. }) && node.scroll_max > 0.0;
            scrolls.then_some((el, node))
        }) else {
            return false;
        };
        let Kind::Scroll { key, .. } = &el.kind else { return false };
        let step = w.scale.px(SCROLL_STEP);
        let Some(stops) = super::rows::stops(el, n, step).filter(|_| el.on_scroll.is_none()) else { return false };
        let (key, off) = (key.clone(), n.scroll_off);
        self.hide_tooltip();
        self.tooltip.dismiss();
        let pressed = self.app.on_press(&self.wins[i].spec.name);
        let w = &mut self.wins[i];
        w.need_view |= pressed;
        w.vs.follow(key, off, &stops, dy as f32 / 10.0 * step);
        w.need_paint = true;
        true
    }

    /// The fingers let go of the lists they had.
    fn let_go(&mut self, which: impl Fn(&Win<A::Msg>) -> bool) {
        for w in self.wins.iter_mut().filter(|w| which(w)) {
            w.need_paint |= w.vs.let_go();
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn pointer_send(
        &mut self,
        i: usize,
        target: &Path,
        phase: PointerPhase,
        button: u8,
        px: f32,
        py: f32,
        mods: u16,
    ) {
        let w = &self.wins[i];
        let (Some(tree), Some(node)) = (w.tree.as_ref(), w.node.as_ref()) else {
            return;
        };
        let (Some(el), Some(n)) = (element_at(tree, target), node_at(node, target)) else {
            return;
        };
        let Some(f) = el.on_pointer.as_ref() else {
            return;
        };
        let c = n.content;
        self.msgs.push(f(Pointer {
            phase,
            x: px - c.x,
            y: py - c.y,
            w: c.w,
            h: c.h,
            button,
            mods,
        }));
    }

    fn pointer_motion(&mut self, i: usize, hit: Option<&Path>, px: f32, py: f32, mods: u16) {
        if let Some((_, target)) = self.wins[i].pointer.clone() {
            self.pointer_send(i, &target, PointerPhase::Move, 0, px, py, mods);
            return;
        }
        let target = hit.and_then(|p| self.pointer_target(i, p));
        let old = self.wins[i].pointer_hover.clone();
        if old.is_some() && old != target {
            self.pointer_leave(i);
        }
        if let Some(t) = target {
            self.pointer_send(i, &t, PointerPhase::Move, 0, px, py, mods);
            self.wins[i].pointer_hover = Some(t);
        }
    }

    fn pointer_leave(&mut self, i: usize) {
        if let Some(t) = self.wins[i].pointer_hover.take() {
            self.pointer_send(i, &t, PointerPhase::Leave, 0, 0.0, 0.0, 0);
        }
    }

    /// A press over an `on_pointer` element: true if it took it.
    fn pointer_press(&mut self, i: usize, button: u8, px: f32, py: f32, mods: u16) -> bool {
        if self.wins[i].pointer.is_some() {
            // Another button while one is held: the holder decides.
            let (_, target) = self.wins[i].pointer.clone().expect("held");
            if let 1..=3 = button {
                self.pointer_send(i, &target, PointerPhase::Down, button, px, py, mods);
            }
            return true;
        }
        let Some(path) = self.wins[i].node.as_ref().and_then(|n| hit_test(n, px, py)) else {
            return false;
        };
        let target = if let 4 | 5 = button { self.wheel_target(i, &path) } else { self.pointer_target(i, &path) };
        let Some(target) = target else {
            return false;
        };
        if is_normal(&self.wins[i].spec.kind) {
            self.wins[i].vs.focus = None;
            self.wins[i].need_paint = true;
        }
        match button {
            4 | 5 => {
                let dir = if button == 4 { ScrollDir::Up } else { ScrollDir::Down };
                self.pointer_send(i, &target, PointerPhase::Scroll(dir), 0, px, py, mods);
            }
            1..=3 => {
                self.pointer_send(i, &target, PointerPhase::Down, button, px, py, mods);
                self.wins[i].pointer = Some((button, target));
            }
            _ => {}
        }
        true
    }

    /// Release of the button an `on_pointer` element holds: true if taken.
    fn pointer_release(&mut self, i: usize, button: u8, px: f32, py: f32, mods: u16) -> bool {
        let Some((held, target)) = self.wins[i].pointer.clone() else {
            return false;
        };
        if held == button {
            self.wins[i].pointer = None;
        }
        if let 1..=3 = button {
            self.pointer_send(i, &target, PointerPhase::Up, button, px, py, mods);
        }
        true
    }

    fn button_press(&mut self, i: usize, button: u8, px: f32, py: f32) {
        let w = &self.wins[i];
        let (Some(tree), Some(node)) = (w.tree.as_ref(), w.node.as_ref()) else {
            return;
        };
        if let WindowKind::Overlay {
            close_on_outside: true,
            ..
        } = w.spec.kind
        {
            let mut rects = Vec::new();
            content_rects(tree, node, &mut rects);
            // A panel's background is not in the tree.
            rects.extend(w.panel.as_ref().and_then(|p| p.rect(node)));
            if !rects.iter().any(|r| r.contains(px, py)) {
                self.outside(i);
                return;
            }
        }
        super::PRESSED.set((px, py));
        super::PRESSED_MODS.set(self.kb.mask());
        if self.app.on_press(&self.wins[i].spec.name) {
            self.wins[i].need_view = true;
        }
        let w = &self.wins[i];
        let (Some(tree), Some(node)) = (w.tree.as_ref(), w.node.as_ref()) else {
            return;
        };
        let on_input = |path: &Path| {
            (0..=path.len()).any(|n| {
                element_at(tree, &path[..n]).is_some_and(|el| matches!(el.kind, Kind::Input { .. } | Kind::TextArea { .. }))
            })
        };
        // A managed window keeps no text focus once something else is clicked.
        let hit = hit_test(node, px, py);
        if is_normal(&w.spec.kind) && button == 1 && !hit.as_ref().is_some_and(on_input) {
            let w = &mut self.wins[i];
            if w.vs.focus.take().is_some() {
                w.need_paint = true;
            }
        }
        let w = &self.wins[i];
        let (Some(tree), Some(node)) = (w.tree.as_ref(), w.node.as_ref()) else {
            return;
        };
        let Some(path) = hit else {
            return;
        };
        if button == 4 || button == 5 {
            let dir = if button == 4 {
                ScrollDir::Up
            } else {
                ScrollDir::Down
            };
            for n in (0..=path.len()).rev() {
                let p = &path[..n];
                let Some(el) = element_at(tree, p) else {
                    continue;
                };
                if let Some(f) = &el.on_scroll {
                    self.msgs.push(f(dir));
                    return;
                }
                if let Kind::TextArea { area, .. } = &el.kind {
                    let step = if dir == ScrollDir::Up { -SCROLL_STEP } else { SCROLL_STEP };
                    area.lock().wheel(&mut self.cx.text, self.wins[i].scale.px(step));
                    self.wins[i].need_paint = true;
                    return;
                }
                if let Kind::Scroll { key, .. } = &el.kind {
                    let Some(n) = node_at(node, p).filter(|n| n.scroll_max > 0.0) else {
                        continue;
                    };
                    let (key, max, now) = (key.clone(), n.scroll_max, n.scroll_off);
                    let stops = super::rows::stops(el, n, self.wins[i].scale.px(SCROLL_STEP));
                    let w = &mut self.wins[i];
                    if let Some(stops) = stops {
                        w.vs.turn(key, now, &stops, dir == ScrollDir::Down);
                        w.need_paint = true;
                        return;
                    }
                    let cur = w.vs.scroll_offset(&key);
                    let step = if dir == ScrollDir::Up {
                        -SCROLL_STEP
                    } else {
                        SCROLL_STEP
                    };
                    w.vs.scroll
                        .insert(key, (cur + w.scale.px(step)).clamp(0.0, max));
                    w.need_paint = true;
                    return;
                }
            }
            return;
        }
        // Nothing else while something is dragged.
        if w.drag.is_some() && w.press.as_ref().is_some_and(|p| p.button != button) {
            return;
        }
        // Innermost element that reacts to this button.
        for n in (0..=path.len()).rev() {
            let p: Path = path[..n].to_vec();
            let Some(el) = element_at(tree, &p) else {
                continue;
            };
            let handles = match button {
                1 => {
                    el.on_click.is_some()
                        || el.on_drag.is_some()
                        || matches!(el.kind, Kind::Slider { .. } | Kind::Input { .. } | Kind::TextArea { .. })
                }
                2 => el.on_middle_click.is_some(),
                3 => el.on_right_click.is_some(),
                _ => false,
            };
            if !handles {
                continue;
            }
            let is_slider = matches!(el.kind, Kind::Slider { .. }) || el.on_drag.is_some();
            let drag_start = el.on_drag.clone();
            let field = match &el.kind {
                Kind::Input { key, .. } | Kind::TextArea { key, .. } => Some(key.clone()),
                _ => None,
            };
            let styled = el.pressed.is_some();
            let (press, does) = Press::down(tree, p.clone(), button, Instant::now());
            if does.is_some() {
                let w = &mut self.wins[i];
                w.vs.icons.used(w.tree.as_ref().expect("the tree"), &p);
            }
            self.msgs.extend(does);
            let w = &mut self.wins[i];
            w.press = Some(press);
            if button == 1 {
                w.vs.pressed = Some(p.clone());
                w.vs.icons.drops.press(&p, (px, py));
                w.seen = None;
                if styled {
                    w.need_paint = true;
                }
                if is_slider {
                    w.drag = Some((p.clone(), drag_start.clone()));
                    if let Some(f) = drag_start {
                        let d = self.drag_at(i, &p, px, py, super::element::DragPhase::Start);
                        self.msgs.push(f(d));
                    } else {
                        self.drag_slider(i, &p, px, py);
                    }
                }
                if let Some(k) = field {
                    self.cx.scale = self.wins[i].scale;
                    let shift = self.kb.mask() & 1 != 0;
                    let w = field_win(&mut self.wins[i]);
                    if let Some(done) = self.fields.press(&mut self.cx, w, &k, (px, py), shift) {
                        self.field_done(i, done);
                    }
                }
            }
            return;
        }
    }

    fn button_release(&mut self, i: usize, button: u8, px: f32, py: f32) {
        if button == 1 && self.fields.release(field_win(&mut self.wins[i])) {
            self.wins[i].need_paint = true;
        }
        let w = &mut self.wins[i];
        let Some(press) = w.press.take_if(|p| p.button == button) else {
            return;
        };
        self.drag_end(i, px, py);
        let w = &mut self.wins[i];
        w.seen = press.seen(Instant::now());
        if w.seen.is_none() {
            w.need_paint |= press::look_up(w.tree.as_ref(), &mut w.vs);
        }
        let (Some(tree), Some(node)) = (w.tree.as_ref(), w.node.as_ref()) else {
            return;
        };
        let does = press.up(tree, node, px, py);
        if does.is_some() {
            w.vs.icons.used(tree, &press.path);
        }
        self.msgs.extend(does);
    }

    /// What is pressed under the pointer is not to do its thing as the button comes up (`slips`).
    fn slipped(&mut self) {
        let Some((i, ..)) = self.pointer_win() else { return };
        let w = &mut self.wins[i];
        if w.press.take_if(|p| !p.spent).is_some() {
            w.need_paint |= press::look_up(w.tree.as_ref(), &mut w.vs);
        }
    }

    /// The presses that were seen long enough.
    fn end_presses(&mut self) {
        let now = Instant::now();
        for w in self.wins.iter_mut().filter(|w| w.seen.is_some_and(|t| t <= now)) {
            w.seen = None;
            w.need_paint |= press::look_up(w.tree.as_ref(), &mut w.vs);
        }
    }

    /// The key as a window-manager shortcut: true if the window must not get
    /// it. Once one ran, the keyboard goes back until its program is done.
    fn shortcut(&mut self, i: usize, keycode: u8, mask: u16, release: bool) -> bool {
        let w = &self.wins[i];
        let typing = w
            .vs
            .focus
            .as_ref()
            .is_some_and(|k| w.tree.as_ref().and_then(|t| find_input(t, k)).is_some());
        let key = ShortcutKey {
            sym: self.kb.base_sym(keycode, mask),
            code: keycode,
            mods: mask,
            release,
            typing,
        };
        let name = w.spec.name.clone();
        match self.app.on_shortcut(&name, key) {
            ShortcutStep::Ignore => false,
            ShortcutStep::Pending => true,
            ShortcutStep::Taken(fx) => {
                self.effects(fx);
                self.mark_all_views();
                true
            }
            ShortcutStep::Ran(fx) => {
                self.effects(fx);
                self.mark_all_views();
                self.release_keyboard(i);
                true
            }
        }
    }

    /// Let go of the keyboard of a grabbing popup and try to take it back
    /// later: a screenshot started by the shortcut needs it meanwhile.
    fn release_keyboard(&mut self, i: usize) {
        let w = &mut self.wins[i];
        if !w.mapped || !grabs_keyboard(&w.spec.kind) || w.quiet {
            return;
        }
        if let Some(s) = w.surf.as_mut() {
            self.wl.set_keyboard(s, false);
        }
        self.regrab = Some((w.id, Instant::now() + REGRAB_FIRST));
    }

    /// Close the popup that lost the keyboard once its grace is over.
    fn close_unfocused(&mut self) {
        let Some((id, at)) = self.focus_lost else { return };
        if at > Instant::now() {
            return;
        }
        self.focus_lost = None;
        if let Some(i) = self.win_index(id).filter(|&i| !self.wins[i].has_focus) {
            // The workspaces went each to its monitor, and the focus with
            // them: nobody took it from what was changing that.
            let moved = self.settled.is_some_and(|t| t.elapsed() < MOVES_FOCUS);
            if moved && self.app.outlives_monitor(&self.wins[i].spec.name) {
                return self.release_keyboard(i);
            }
            if trace() {
                eprintln!("wl keyboard lost: close {}", self.wins[i].spec.name);
            }
            self.outside(i);
        }
    }

    /// Ask for the keyboard again (layer-shell exclusive interactivity: the
    /// compositor gives it as soon as nothing else holds it).
    fn try_regrab(&mut self) {
        let Some((id, at)) = self.regrab else { return };
        if at > Instant::now() {
            return;
        }
        self.regrab = None;
        let Some(w) = self.wins.iter_mut().find(|w| w.id == id && w.mapped) else {
            return;
        };
        if !grabs_keyboard(&w.spec.kind) || w.released {
            return;
        }
        if let Some(s) = w.surf.as_mut() {
            self.wl.set_keyboard(s, true);
        }
    }

    fn key_release(&mut self, i: usize, keycode: u8, mask: u16) {
        if self.kb.is_loaded() {
            self.shortcut(i, keycode, mask, true);
        }
    }

    fn key_press(&mut self, i: usize, keycode: u8, mask: u16) {
        // Before the key does anything: Mutter keeps on screen a tooltip
        // that goes away while its window goes full screen.
        if is_normal(&self.wins[i].spec.kind) {
            self.hide_tooltip();
            self.tooltip.dismiss();
        }
        if !self.kb.is_loaded() {
            let names = self.wl.xkb_names();
            self.kb.load(&names);
        }
        let key = self.kb.translate(keycode, mask);
        let escape = key.press == KeyPress::Escape && !is_normal(&self.wins[i].spec.kind);
        if !escape && self.shortcut(i, keycode, mask, false) {
            return;
        }
        self.key(i, key, mask);
    }

    /// A key the page takes before the focused field (`App::on_chord`).
    fn chord(&mut self, i: usize, key: &Key, mask: u16) -> bool {
        // What was typed before this key goes first.
        if !matches!(key.press, KeyPress::Char(_)) {
            self.process_msgs();
        }
        let w = &self.wins[i];
        let name = w.spec.name.clone();
        let end = field::at_end(w.tree.as_ref(), &w.vs, &w.pending_input);
        let chord = Chord { key: &key.press, sym: key.sym, mods: mask, field: w.vs.focus.as_deref(), end };
        let Some(fx) = self.app.on_chord(&name, chord) else { return false };
        self.effects(fx);
        self.mark_all_views();
        true
    }

    fn key(&mut self, i: usize, key: Key, mask: u16) {
        // A normal window (the editor) gets Escape as a key like any other.
        if key.press == KeyPress::Escape && !is_normal(&self.wins[i].spec.kind) {
            if self.chord(i, &key, mask) {
                return;
            }
            let name = self.wins[i].spec.name.clone();
            let fx = self.app.on_escape(&name);
            self.effects(fx);
            self.mark_all_views();
            return;
        }
        if self.chord(i, &key, mask) {
            return;
        }
        let Some(key) = self.fields.compose(key) else { return };
        let w = &mut self.wins[i];
        let typing = || w.vs.focus.as_ref().zip(w.tree.as_ref()).is_some_and(|(k, t)| find_input(t, k).is_some());
        if key.press == KeyPress::Escape && typing() {
            w.vs.focus = None;
            w.need_paint = true;
            return;
        }
        if let Some(done) = field::key(&mut self.cx.text, field_win(w), &key, mask) {
            self.field_done(i, done);
            return;
        }
        if key.press != KeyPress::Other || key.sym != 0 {
            let name = self.wins[i].spec.name.clone();
            let fx = self.app.on_key(&name, key.press);
            self.effects(fx);
            self.mark_all_views();
        }
    }

    /// Which outputs there are and which one is the main one, for the views
    /// too. True: they are others.
    fn settle_outputs(&mut self) -> bool {
        self.wl.pick_output();
        let name = |o: u32| self.wl.output_name(o).unwrap_or_default();
        let all = self.wl.dock_outputs().into_iter().map(|o| name(o).to_owned()).collect();
        let new = crate::services::places::tell(all, name(self.wl.output));
        if new {
            self.settled = Some(Instant::now());
        }
        new
    }

    /// What was open on an output that went away closes there, without a word:
    /// it was not asked for on another one.
    fn close_gone(&mut self) {
        for w in std::mem::take(&mut self.closing) {
            if self.wl.has_output(w.out) {
                self.closing.push(w);
            } else {
                self.retire(w);
            }
        }
        let gone = |w: &&Win<A::Msg>| grabs_keyboard(&w.spec.kind) && !w.released && !self.wl.has_output(w.out) && !self.app.outlives_monitor(&w.spec.name);
        let ids: Vec<u32> = self.wins.iter().filter(gone).map(|w| w.id).collect();
        for id in ids {
            if let Some(i) = self.win_index(id) {
                self.wl.unmap(&mut self.wins[i]);
                self.outside(i);
            }
        }
    }

    /// Outputs came, went or changed size or scale: every window follows its
    /// output (to the primary if it went away), bars come and go with theirs.
    fn screen_changed(&mut self) {
        if self.settle_outputs() {
            self.windows_changed = true;
        }
        self.close_gone();
        let primary = self.wl.output;
        for w in &mut self.wins {
            if is_normal(&w.spec.kind) {
                continue;
            }
            let out = if self.wl.has_output(w.out) || is_dock(&w.spec.kind) { w.out } else { primary };
            let before = (w.out, w.monitor, w.scale);
            let _ = self.wl.place_on(w, out);
            if (w.out, w.monitor, w.scale) != before && grabs_keyboard(&w.spec.kind) && w.mapped && !w.released {
                // Catchers cover every output: make them again for the new set.
                let _ = self.wl.make_catchers(w);
            }
        }
        let have: std::collections::BTreeSet<u32> =
            self.wins.iter().filter(|w| is_dock(&w.spec.kind)).map(|w| w.out).collect();
        let want: std::collections::BTreeSet<u32> = self.wl.dock_outputs().into_iter().collect();
        if (!have.is_empty() || crate::session::is_gnome()) && have != want {
            self.windows_changed = true;
        }
        // Popups with catchers get one on a new output too.
        if self.wins.iter().any(|w| grabs_keyboard(&w.spec.kind) && w.mapped && !w.released) {
            let outputs = self.wl.active_outputs().len();
            for w in &mut self.wins {
                if grabs_keyboard(&w.spec.kind) && w.mapped && !w.released && w.other_catchers.len() + 1 != outputs {
                    let _ = self.wl.make_catchers(w);
                }
            }
        }
        self.hide_tooltip();
    }

    /// The size of the text is another one: every window is laid out again, and
    /// a bar takes another room from the windows.
    fn resize_text(&mut self) {
        for i in 0..self.wins.len() {
            let w = &mut self.wins[i];
            let before = w.scale;
            if w.frame.is_some() {
                let now = before.again(w.monitor);
                if now != before {
                    self.normal_scale(i, now);
                }
                continue;
            }
            let _ = self.wl.place_on(w, w.out);
            if w.scale != before && w.mapped {
                w.input_shape = None;
                let _ = self.wl.make_room(w);
            }
        }
    }

    /// The window (open, closing or the tooltip) a surface belongs to.
    fn find_surface(&mut self, id: &ObjectId) -> Option<WinRef> {
        if let Some(i) = self.wins.iter().position(|w| w.has_surface(id)) {
            return Some(WinRef::Open(i, false));
        }
        if let Some(i) = self.wins.iter().position(|w| w.has_catcher(id)) {
            return Some(WinRef::Open(i, true));
        }
        if let Some(i) = self.closing.iter().position(|w| w.has_surface(id) || w.has_catcher(id)) {
            return Some(WinRef::Closing(i));
        }
        if self.tooltip_win.as_ref().is_some_and(|w| w.has_surface(id)) {
            return Some(WinRef::Tooltip);
        }
        None
    }

    fn surf_of(&mut self, r: &WinRef, id: &ObjectId) -> Option<&mut Surf> {
        fn pick<'a, M>(w: &'a mut Win<M>, id: &ObjectId) -> Option<&'a mut Surf> {
            if w.has_surface(id) {
                w.surf.as_mut()
            } else if w.catcher.as_ref().is_some_and(|c| c.id() == *id) {
                w.catcher.as_mut()
            } else {
                w.other_catchers.iter_mut().map(|c| &mut c.surf).chain(&mut w.room).find(|c| c.id() == *id)
            }
        }
        match *r {
            WinRef::Open(i, _) => pick(&mut self.wins[i], id),
            WinRef::Closing(i) => pick(&mut self.closing[i], id),
            WinRef::Tooltip => self.tooltip_win.as_mut().and_then(|w| pick(w, id)),
        }
    }

    /// The pointer's window index and position in its layout (physical).
    fn pointer_win(&self) -> Option<(usize, f32, f32)> {
        let (id, catcher) = self.ptr?;
        if catcher {
            return None;
        }
        let i = self.win_index(id)?;
        let (px, py) = self.wins[i].in_layout(self.ptr_pos);
        Some((i, px, py))
    }

    /// A position on a surface (logical) on its output (`ptr_pos`).
    fn on_output(&mut self, r: Option<&WinRef>, id: Option<&ObjectId>, x: f64, y: f64) -> (f32, f32) {
        let scale = r.map_or(1.0, |r| self.scale_of_ref(r));
        let pad = match (r, id) {
            // The pointer is over a panel's own surfaces (`pointer_from`).
            (Some(WinRef::Open(i, _)), _) if self.wins[*i].panel.is_some() => (0, 0),
            (Some(r), Some(id)) => self.surf_of(r, id).map_or((0, 0), |s| s.pad),
            _ => (0, 0),
        };
        let from = match r {
            Some(WinRef::Open(i, false)) => self.wins[*i].pointer_from(),
            _ => (0.0, 0.0),
        };
        (x as f32 * scale - pad.0 as f32 + from.0, y as f32 * scale - pad.1 as f32 + from.1)
    }

    /// What the extension says about our windows (GNOME).
    fn shell_said(&mut self, say: wl::shell::Say) {
        use wl::shell::{Say, What};
        match say {
            Say::Primary => self.screen_changed(),
            Say::Outside => self.close_popups(),
            Say::Key { sym, text, mods } => {
                // With no popup it is the Escape of what the pointer carries.
                let i = self.wins.iter().rposition(|w| grabs_keyboard(&w.spec.kind) && !w.released);
                let i = i.or_else(|| self.wins.iter().rposition(|w| matches!(w.spec.kind, WindowKind::Overlay { click_through: true, .. })));
                let Some(i) = i else { return };
                self.key(i, Key::typed(sym, text, mods), mods);
            }
            Say::Pointer { name, out, at, what } => {
                let Some(o) = self.wl.output_named(&out) else { return };
                let Some(w) = self.wins.iter().find(|w| w.spec.name == name && w.out == o) else { return };
                let Some((surface, placed)) = w.surf.as_ref().map(|s| (s.id(), s.placed)) else { return };
                if what == What::Leave {
                    return self.event(Ev::PointerLeave { surface });
                }
                let (Some((x, y)), Some((left, top, ..))) = (at, placed) else { return };
                let (x, y) = (x - left as f64, y - top as f64);
                // It may have been there since before.
                let inside = self.ptr == Some((w.id, false));
                self.event(if inside { Ev::PointerMotion { x, y } } else { Ev::PointerEnter { surface, x, y } });
                match what {
                    What::Button { button, pressed } => self.event(Ev::Button { button, pressed }),
                    What::Scroll(steps) => self.event(Ev::Scroll { steps }),
                    What::Motion | What::Leave => {}
                }
            }
        }
    }

    /// A bar takes the clicks while a popup is open: the extension or
    /// `set_holes` see to it.
    fn on_bar(&self, i: usize) -> bool {
        is_dock(&self.wins[i].spec.kind)
    }

    /// The catchers of what is open leave alone what takes the pointer by
    /// itself: the bars (a click on another pill opens its popup at once),
    /// a notification, the tabs of the page.
    fn leave_holes(&mut self) {
        if crate::session::is_gnome() {
            return;
        }
        for i in 0..self.wins.len() {
            let w = &self.wins[i];
            if !w.mapped || w.released || !grabs_keyboard(&w.spec.kind) {
                continue;
            }
            let holes = |out: u32| -> Vec<wl::Area> {
                // Under a full screen window there is no bar to click.
                let covered = self.wl.hosts() && self.wl.output_name(out).is_some_and(crate::services::hyprland::covered_now);
                let others = self.wins.iter().enumerate().filter(|(j, o)| *j != i && o.out == out && !(covered && is_dock(&o.spec.kind)));
                others.flat_map(|(_, o)| o.takes()).collect()
            };
            let own = holes(w.out);
            let there: Vec<_> = w.other_catchers.iter().map(|c| holes(c.out)).collect();
            let w = &mut self.wins[i];
            if let Some(s) = w.catcher.as_mut().or(w.surf.as_mut().filter(|s| s.host_id().is_some())) {
                self.wl.set_holes(s, &own);
            }
            for (c, holes) in w.other_catchers.iter_mut().zip(there) {
                self.wl.set_holes(&mut c.surf, &holes);
            }
        }
        if self.wl.hosts() {
            let mut open = self.wins.iter().filter(|w| w.mapped && !w.released && grabs_keyboard(&w.spec.kind)).peekable();
            crate::services::hypr::espacios::quiet(open.peek().is_some() && open.all(|w| w.quiet));
        }
    }

    /// A click outside: every open popup closes.
    fn close_popups(&mut self) {
        let ids: Vec<u32> = self.wins.iter().filter(|w| grabs_keyboard(&w.spec.kind)).map(|w| w.id).collect();
        for id in ids {
            if let Some(i) = self.win_index(id) {
                self.outside(i);
            }
        }
    }

    /// A shortcut used on another monitor than the open popup's opens its own
    /// there, as a click on that monitor's bar does.
    fn leave_other_output(&mut self, at: Option<&str>) {
        let Some(out) = at.and_then(|n| self.wl.output_named(n)) else { return };
        if self.wins.iter().any(|w| grabs_keyboard(&w.spec.kind) && w.mapped && w.out != out) {
            self.close_popups();
            if let Err(e) = self.sync_windows() {
                // The main loop tries again and reports it.
                eprintln!("nosbar: windows: {e}");
                self.windows_changed = true;
            }
        }
    }

    /// Something is held and goes where the pointer does.
    fn dragging(&self) -> bool {
        self.wins.iter().any(|w| w.drag.is_some() || w.pointer.is_some())
    }

    /// A quiet popup takes the keyboard once one of its fields has the focus,
    /// but on Hyprland not under a drag, which would end there.
    fn wake_keyboard(&mut self) {
        let held = !crate::session::is_gnome() && self.dragging();
        for w in self.wins.iter_mut().filter(|w| w.quiet && w.mapped && w.vs.focus.is_some() && !held) {
            w.quiet = false;
            if let Some(s) = w.surf.as_mut().filter(|_| !w.released) {
                self.wl.set_keyboard(s, true);
            }
        }
    }

    /// What has to be on another output now goes there (`App::belongs_on`).
    fn move_to_theirs(&mut self) {
        for w in self.wins.iter_mut().filter(|w| !is_dock(&w.spec.kind) && !is_normal(&w.spec.kind)) {
            let to = self.app.belongs_on(&w.spec.name).and_then(|n| self.wl.output_named(&n));
            if let Some(out) = to.filter(|o| *o != w.out) {
                let _ = self.wl.place_on(w, out);
            }
        }
    }

    fn key_focus(&self) -> Option<usize> {
        self.kb_focus.and_then(|id| self.win_index(id))
    }

    /// Repeat the held key while it is down.
    fn key_repeat(&mut self) {
        let Some((id, code, at)) = self.repeat else { return };
        let now = Instant::now();
        if at > now {
            return;
        }
        let Some(i) = self.win_index(id) else {
            self.repeat = None;
            return;
        };
        let mask = self.kb.mask();
        self.key_press(i, code, mask);
        let rate = self.repeat_info.0.max(1) as u64;
        self.repeat = self.repeat.map(|(id, code, _)| (id, code, now + Duration::from_micros(1_000_000 / rate)));
    }

    /// Scale of the window a surface belongs to.
    fn scale_of_ref(&self, r: &WinRef) -> f32 {
        match *r {
            WinRef::Open(i, _) => self.wins[i].scale.surface(),
            WinRef::Closing(i) => self.closing[i].scale.surface(),
            WinRef::Tooltip => self.tooltip_win.as_ref().map_or(1.0, |w| w.scale.surface()),
        }
    }

    fn event(&mut self, ev: Ev) {
        match ev {
            Ev::Configure { surface, w: cw, h: ch } => {
                let Some(r) = self.find_surface(&surface) else { return };
                if let WinRef::Open(i, false) = r {
                    if self.wins[i].frame.is_some() {
                        return self.normal_configure(i, cw, ch);
                    }
                }
                // Compositors configure every layer surface again when any
                // of them changes: only a first or a new size needs pixels.
                let fresh = self
                    .surf_of(&r, &surface)
                    .map(|s| {
                        let fresh = !s.configured || s.conf_size != (cw, ch);
                        s.configured = true;
                        s.conf_size = (cw, ch);
                        fresh
                    })
                    .unwrap_or(false);
                if !fresh {
                    return;
                }
                match r {
                    WinRef::Open(i, false) => {
                        self.wins[i].dirty = true;
                        self.wins[i].full_damage = true;
                    }
                    WinRef::Closing(i) => self.closing[i].dirty = true,
                    WinRef::Tooltip => {
                        if let Some(w) = self.tooltip_win.as_mut() {
                            w.dirty = true;
                            w.full_damage = true;
                        }
                    }
                    WinRef::Open(_, true) => {}
                }
            }
            Ev::Closed { surface } => match self.find_surface(&surface) {
                Some(WinRef::Open(i, false)) if is_normal(&self.wins[i].spec.kind) => self.outside(i),
                Some(WinRef::Open(i, _)) => {
                    // The compositor took it away (its output went): made
                    // again on the next paint, on the primary if its output
                    // is gone (a bar there goes with `screen_changed`) and it
                    // does not go with it.
                    self.close_gone();
                    let w = &mut self.wins[i];
                    self.wl.unmap(w);
                    if !self.wl.has_output(w.out) && !is_dock(&w.spec.kind) {
                        let primary = self.wl.output;
                        let _ = self.wl.place_on(w, primary);
                    }
                    w.need_paint = true;
                    w.full_upload = true;
                    w.last_hash = None;
                }
                Some(WinRef::Closing(i)) => {
                    let w = &mut self.closing[i];
                    self.wl.unmap(w);
                }
                Some(WinRef::Tooltip) => self.hide_tooltip(),
                None => {}
            },
            Ev::Frame { surface } => {
                if let Some(r) = self.find_surface(&surface) {
                    if let Some(s) = self.surf_of(&r, &surface) {
                        s.frame_pending = false;
                    }
                    self.frame_ready(&r);
                    if let WinRef::Open(i, false) = r {
                        let w = &mut self.wins[i];
                        w.need_view |= w.frame.as_ref().is_some_and(|f| f.moving);
                    }
                }
            }
            Ev::PointerEnter { surface, x, y } => {
                let r = self.find_surface(&surface);
                self.ptr_pos = self.on_output(r.as_ref(), Some(&surface), x, y);
                if trace() {
                    let what = match &r {
                        Some(WinRef::Open(i, c)) => format!("{} catcher={c}", self.wins[*i].spec.name),
                        Some(_) => "other".into(),
                        None => "none".into(),
                    };
                    eprintln!("wl pointer enter {what} at {x:.1},{y:.1}");
                }
                match r {
                    Some(WinRef::Open(i, catcher)) => {
                        let id = self.wins[i].id;
                        self.ptr = Some((id, catcher));
                        let there = self.wins[i].other_catchers.iter().find(|c| c.surf.id() == surface);
                        self.pointer_out = there.map_or(self.wins[i].out, |c| c.out);
                        if catcher {
                            return;
                        }
                        self.hovered_window = Some(id);
                        // Hyprland takes the pointer from everyone when a popup
                        // gets the keyboard, and gives it back: it has not
                        // moved, and the tooltip a click sent away stays so.
                        let left = self.tooltip_left.take();
                        if let Some((_, _, had)) = left.filter(|(w, at, _)| *w == id && *at == self.ptr_pos && !crate::session::is_gnome()) {
                            self.tooltip = had;
                        }
                        self.tooltip.pointer = (self.ptr_pos.0 as i32, self.ptr_pos.1 as i32);
                        let (px, py) = self.wins[i].in_layout(self.ptr_pos);
                        // It comes in with no button down: one still held was
                        // let go in another window (its press opened a popup).
                        if let Some((button, _)) = self.wins[i].pointer {
                            self.pointer_release(i, button, px, py, self.kb.mask());
                        }
                        let hit = self.under(i, px, py);
                        self.wins[i].vs.icons.drops.goes((px, py));
                        self.wins[i].vs.icons.lenses.let_go();
                        self.point(i, hit);
                        self.update_cursor(i);
                    }
                    _ => self.ptr = None,
                }
            }
            Ev::PointerMotion { x, y } => {
                let r = self.ptr.and_then(|(id, _)| self.win_index(id)).map(|i| WinRef::Open(i, false));
                let id = match r {
                    Some(WinRef::Open(i, _)) => self.wins[i].surf.as_ref().map(Surf::id),
                    _ => None,
                };
                self.ptr_pos = self.on_output(r.as_ref(), id.as_ref(), x, y);
                if let Some((i, px, py)) = self.pointer_win() {
                    self.hovered_window = Some(self.wins[i].id);
                    self.tooltip.pointer = (self.ptr_pos.0 as i32, self.ptr_pos.1 as i32);
                    let hit = self.under(i, px, py);
                    let mods = self.kb.mask();
                    self.frame_motion(i, px, py);
                    self.wins[i].need_paint |= self.wins[i].vs.icons.drops.goes((px, py));
                    self.wins[i].need_paint |= self.wins[i].vs.icons.lenses.goes(px);
                    self.pointer_motion(i, hit.as_ref(), px, py, mods);
                    self.point(i, hit);
                    self.update_cursor(i);
                    if let Some(held) = self.wins[i].drag.clone() {
                        self.drag_to(i, &held, px, py);
                    }
                    if self.fields.held(self.wins[i].id).is_some() {
                        self.field_drag(i, Some((px, py)));
                    }
                }
            }
            Ev::PointerLeave { surface } => {
                let r = self.find_surface(&surface);
                if let Some(WinRef::Open(i, false)) = r {
                    let id = self.wins[i].id;
                    if self.hovered_window == Some(id) {
                        self.hovered_window = None;
                        self.hide_tooltip();
                        self.tooltip_left = Some((id, self.ptr_pos, std::mem::take(&mut self.tooltip)));
                    }
                    // Only with the button up; GNOME's overview takes the
                    // pointer away before, and then the release is not heard.
                    let (px, py) = self.wins[i].in_layout(self.ptr_pos);
                    self.drag_end(i, px, py);
                    self.set_hover(i, None);
                    let w = &mut self.wins[i];
                    if w.press.take_if(|p| p.spent).is_some() {
                        w.need_paint |= press::look_up(w.tree.as_ref(), &mut w.vs);
                    }
                    if self.wins[i].pointer.is_none() {
                        self.pointer_leave(i);
                    }
                    // GNOME tells it on its own channel: the pointer may
                    // already be in another window.
                    if self.ptr.is_some_and(|(p, _)| p != id) {
                        return;
                    }
                }
                self.ptr = None;
            }
            Ev::Button { button, pressed } => {
                let mods = self.kb.mask();
                if pressed {
                    self.hide_tooltip();
                    self.tooltip.dismiss();
                    if let Some(i) = self.ptr.and_then(|(id, _)| self.win_index(id)) {
                        self.click_out = Some(if self.ptr.is_some_and(|(_, catcher)| catcher) { self.pointer_out } else { self.wins[i].out });
                        // Tray items that draw their own menu get this point.
                        let w = &self.wins[i];
                        let at = global_point(self.wl.output_pos(w.out), w.scale.surface(), self.ptr_pos);
                        if trace() {
                            eprintln!("wl press at {at:?} {}", w.spec.name);
                        }
                        crate::services::tray::set_pointer(at);
                    }
                    if let Some((id, true)) = self.ptr {
                        if let Some(i) = self.win_index(id) {
                            self.outside(i);
                        }
                        return;
                    }
                    if let Some((mut i, mut px, mut py)) = self.pointer_win() {
                        // The popup of another monitor. The click on this one
                        // opens its own, here.
                        let (out, open) = (self.wins[i].out, |w: &Win<A::Msg>| grabs_keyboard(&w.spec.kind) && w.mapped);
                        if self.on_bar(i) && self.wins.iter().any(|w| open(w) && w.out != out) {
                            self.close_popups();
                            // Before the release: a tap brings both at once
                            // and would find it still there.
                            if let Err(e) = self.sync_windows() {
                                eprintln!("nosbar: windows: {e}");
                                self.windows_changed = true;
                            }
                            // The windows that went away moved the others.
                            let Some(now) = self.pointer_win() else { return };
                            (i, px, py) = now;
                        }
                        if button == 1 {
                            let w = &mut self.wins[i];
                            if let (Some(tree), Some(node)) = (w.tree.as_ref(), w.node.as_ref()) {
                                w.need_paint |= w.vs.icons.lenses.press(tree, node, (px, py), w.scale.factor());
                            }
                        }
                        let before = self.msgs.len();
                        if !self.frame_press(i, button, px, py) && !self.pointer_press(i, button, px, py, mods) {
                            self.button_press(i, button, px, py);
                        }
                        self.press_acted = self.msgs.len() > before;
                        // A popup leaves the bars clickable, so a pill goes
                        // straight to its own. The rest of a bar is outside
                        // the popup.
                        let w = &self.wins[i];
                        if !self.press_acted && w.press.is_none() && w.pointer.is_none() && self.on_bar(i) {
                            self.close_popups();
                            self.press_acted = true;
                        }
                    }
                } else if let Some((i, px, py)) = self.pointer_win() {
                    let before = self.msgs.len();
                    self.frame_release(i);
                    if !self.pointer_release(i, button, px, py, mods) {
                        self.button_release(i, button, px, py);
                    }
                    // What marks the chosen one was taken to another: that one is chosen.
                    // (Its press may have opened something, and it is let go over that.)
                    for (j, w) in self.wins.iter_mut().enumerate().filter(|(_, w)| button == 1 && w.vs.icons.lenses.holds()) {
                        w.need_paint = true;
                        let left = w.vs.icons.lenses.let_go().filter(|_| i == j);
                        let to = left.and_then(|p| element_at(w.tree.as_ref()?, &p)?.on_click.clone());
                        self.msgs.extend(to);
                    }
                    // What waits for the release and was left without one.
                    if self.on_bar(i) && !self.press_acted && self.msgs.len() == before {
                        self.close_popups();
                    }
                }
            }
            Ev::Scroll { steps } => {
                let mods = self.kb.mask();
                let button = if steps < 0 { 4 } else { 5 };
                for _ in 0..steps.unsigned_abs().min(10) {
                    self.hide_tooltip();
                    self.tooltip.dismiss();
                    let Some((i, px, py)) = self.pointer_win() else { break };
                    if !self.pointer_press(i, button, px, py, mods) {
                        self.button_press(i, button, px, py);
                    }
                }
            }
            Ev::Fingers { dy, steps } => {
                if !self.follow(dy) && steps != 0 {
                    self.event(Ev::Scroll { steps });
                }
            }
            Ev::Lifted => self.let_go(|_| true),
            Ev::Pan { .. } | Ev::Pinch { .. } => {
                let Some((i, px, py)) = self.pointer_win() else { return };
                let Some(target) = self.wins[i].vs.hover.as_ref().and_then(|p| self.pointer_target(i, p)) else { return };
                let k = self.wins[i].scale.surface();
                let phase = match ev {
                    Ev::Pan { dx, dy } => PointerPhase::Pan(-dx as f32 * k, -dy as f32 * k),
                    Ev::Pinch { factor } => PointerPhase::Pinch(factor as f32),
                    _ => return,
                };
                let mods = self.kb.mask();
                self.pointer_send(i, &target, phase, 0, px, py, mods);
            }
            Ev::State { surface, state } => {
                if let Some(WinRef::Open(i, false)) = self.find_surface(&surface) {
                    self.normal_state(i, state);
                }
            }
            Ev::Bounds { surface, w, h } => {
                if let Some(WinRef::Open(i, false)) = self.find_surface(&surface) {
                    self.normal_bounds(i, w, h);
                }
            }
            Ev::DragOver { surface, over } => {
                if let Some(WinRef::Open(i, false)) = self.find_surface(&surface) {
                    self.drag_over(i, over);
                }
            }
            Ev::Dropped { surface } => {
                self.wl.drag_take();
                if let Some(WinRef::Open(i, false)) = self.find_surface(&surface) {
                    self.drag_over(i, false);
                }
            }
            Ev::KeyEnter { surface } => {
                self.kb_surface = Some(surface.clone());
                if let Some(WinRef::Open(i, _)) = self.find_surface(&surface) {
                    self.kb_focus = Some(self.wins[i].id);
                    self.wins[i].has_focus = true;
                    if self.focus_lost.is_some_and(|(id, _)| id == self.wins[i].id) {
                        self.focus_lost = None;
                    }
                }
            }
            Ev::KeyboardGone => {
                self.repeat = None;
                self.kb_surface = None;
                self.focus_lost = None;
            }
            Ev::KeyLeave { surface } => {
                self.repeat = None;
                if self.kb_surface.as_ref() == Some(&surface) {
                    self.kb_surface = None;
                }
                if let Some(WinRef::Open(i, _)) = self.find_surface(&surface) {
                    if self.kb_focus == Some(self.wins[i].id) {
                        self.kb_focus = None;
                    }
                    // As X11's FocusOut: a popup that had the keyboard and
                    // lost it to someone else (another exclusive layer, a
                    // lock screen) closes, after FOCUS_GRACE. Not when we let
                    // it go (ReleaseKeyboard) nor for normal windows.
                    let w = &mut self.wins[i];
                    let ours = self.regrab.is_some_and(|(id, _)| id == w.id);
                    if w.has_focus && !ours && !is_normal(&w.spec.kind) {
                        self.focus_lost = Some((w.id, Instant::now() + FOCUS_GRACE));
                    }
                    w.has_focus = false;
                }
            }
            Ev::Key { code, pressed } => {
                let Ok(code) = u8::try_from(code) else { return };
                let Some(i) = self.key_focus() else { return };
                let mask = self.kb.mask();
                if pressed {
                    step_note(format_args!("input=key"));
                    let id = self.wins[i].id;
                    self.key_press(i, code, mask);
                    self.repeat = (self.repeat_info.0 > 0 && self.kb.repeats(code)).then(|| {
                        (id, code, Instant::now() + Duration::from_millis(self.repeat_info.1.max(0) as u64))
                    });
                } else {
                    if self.repeat.is_some_and(|(_, c, _)| c == code) {
                        self.repeat = None;
                    }
                    self.key_release(i, code, mask);
                }
            }
            Ev::Keymap(text) => {
                if !self.kb.load_string(text) {
                    eprintln!("nosbar: the compositor's keymap did not compile");
                }
            }
            Ev::Mods { depressed, latched, locked, group } => self.kb.set_mods(depressed, latched, locked, group),
            Ev::Repeat { rate, delay } => self.repeat_info = (rate, delay),
            Ev::OutputsChanged => {
                self.screen_changed();
                // Any compositor (Sway has no outputs service): an output
                // that came may take gamma, so night light probes again.
                crate::services::nightlight::outputs_changed();
            }
            Ev::PreferredScale { surface, scale } => {
                let Some(WinRef::Open(i, false)) = self.find_surface(&surface) else { return };
                let w = &mut self.wins[i];
                let new = Scale::output(scale);
                if (new.factor() - w.scale.surface()).abs() < 0.01 || std::env::var_os("NOSBAR_SCALE").is_some() {
                    return;
                }
                if trace() {
                    eprintln!("wl scale {} {} -> {}", w.spec.name, w.scale.factor(), new.factor());
                }
                let new = if super::scale::PICTURES.contains(&w.spec.name.as_str()) { new } else { new.reading(w.monitor) };
                if w.frame.is_some() {
                    return self.normal_scale(i, new);
                }
                w.geom = new.geometry(&w.spec.kind, w.monitor);
                w.scale = new;
                w.need_view = true;
                w.need_paint = true;
                w.full_upload = true;
                w.last_hash = None;
            }
        }
    }

    /// A window that floats was left over the room of a bar, or went from there: from then on it
    /// is behind the bar, that is painted again for it.
    fn share_rooms(&mut self) {
        let worn = glass::Recipe::now().is_some();
        for w in &mut self.wins {
            let WindowKind::Dock { edge, zone, .. } = w.spec.kind else { continue };
            let shared = worn && zone > 0 && w.mapped && self.wl.output_name(w.out).is_some_and(|on| crate::services::behind::over_a_bar(on, edge, w.scale.told(zone) as f32));
            if w.shared != shared {
                w.shared = shared;
                (w.need_paint, w.last_hash) = (true, None);
            }
        }
    }

    /// Other pictures of what is behind the glass came.
    fn see_through(&mut self) {
        let news = glass::news();
        let was = std::mem::replace(&mut self.glass, news);
        if was == news {
            return;
        }
        let worn = glass::Recipe::now().is_some();
        // An ordinary window is in a process of its own, and has no change of colors.
        for i in 0..self.wins.len() {
            let glass = Wl::seen(&self.wins[i], &self.wl.on(&self.wins[i]));
            let w = &mut self.wins[i];
            if w.frame.as_mut().is_some_and(normal::Frame::moved_on) || w.frame.is_some() && glass != w.vs.glass {
                (w.need_view, w.need_paint) = (true, true);
            }
        }
        if self.wins.iter().all(|w| w.frame.is_some()) {
            return;
        }
        // In the middle of a change it comes in with the rest of it.
        let turns = worn && self.wins.iter().any(|w| w.recolor.is_some());
        // One that set off without it goes on from where it is to the right one.
        let gone = self.wins.iter().any(|w| w.recolor.as_ref().is_some_and(|r| !r.waits()));
        self.walled = if was.1 != news.1 { Some(Instant::now()) } else { self.walled };
        if was.1 != news.1 && worn && (!turns || gone) && !crate::services::glass_wall::moves() {
            return self.effects(vec![Effect::Recolor]);
        }
        for i in 0..self.wins.len() {
            let w = &self.wins[i];
            // Painted, and not shown yet: what is on it, for what it is over now.
            let for_another = || self.wl.on(w).is_some_and(|on| !w.content.as_ref().is_some_and(|had| Arc::ptr_eq(had, on.behind.cells())));
            if w.waits() && w.panel.is_some() && !w.need_view && !w.need_paint && for_another() {
                let w = &mut self.wins[i];
                (w.need_paint, w.painted, w.full_upload, w.last_hash) = (true, None, true, None);
                continue;
            }
            // The panel looks for its own (`Panel::stirred`).
            if (w.vs.glass != 0 || turns && w.panel.is_none()) && Wl::seen(w, &self.wl.on(w)) != w.vs.glass {
                // The picture of its own that a window has (Ajustes) comes a moment after the
                // wallpaper: the change of the others had nothing to show in it, and all of it
                // was another one in a single frame.
                let own = w.panel.is_none() && !is_dock(&w.spec.kind) && w.recolor.is_none() && w.anim.is_none() && w.making.is_none();
                if own && worn && w.mapped && self.walled.is_some_and(|t| t.elapsed() < COMES) {
                    self.wins[i].repaint(Instant::now(), Pace::new(false));
                    continue;
                }
                (self.wins[i].need_paint, self.wins[i].painted) = (true, None);
            } else if worn && w.panel.is_some() && w.content.is_some() {
                // What is on it, once the new one is there whole.
                let w = &mut self.wins[i];
                let now = Instant::now();
                w.looks = if w.panel.as_ref().is_some_and(|p| p.covered(now)) { Some(now) } else { w.looks.or(Some(now + SETTLES)) };
            }
        }
    }

    /// What is on a panel is painted for what is behind it (its pieces of glass, the shades
    /// and the inks of what is written): it is painted again where that is another thing,
    /// and nowhere else, and where an ink goes to the opposite one.
    fn look_again(&mut self) {
        let now = Instant::now();
        for i in 0..self.wins.len() {
            if self.wins[i].stays.is_some() || self.wins[i].looks.is_none_or(|t| t > now) {
                continue;
            }
            let on = self.wl.on(&self.wins[i]);
            let w = &mut self.wins[i];
            w.looks = None;
            let (Some(on), Some(tree), Some(node)) = (on, &w.tree, &w.node) else { continue };
            // On its way it is a picture: once it is there.
            let moves = w.anim.is_some() || w.making.is_some() || w.recolor.is_some() || w.need_view || w.panel.as_ref().is_some_and(|p| !p.is_still());
            if moves {
                // What is on it is not seen yet: it comes in the ink of what is behind it now.
                let covered = w.panel.as_ref().is_some_and(|p| p.covered(now)) && w.anim.is_none() && w.making.is_none() && w.recolor.is_none();
                w.looks = Some(now + if covered { STEP } else { AGAIN });
                let inks = w.vs.inks.get_mut();
                if covered && !w.need_paint && w.painted.is_none() && on.behind.veil.is_none() && inks.settle(&on, crate::theme::is_light()) {
                    w.vs.spoiled.extend(inks.panes.iter().map(|p| p.rect));
                    (w.joined, w.last_hash) = (w.last_hash.or(w.joined), None);
                    (w.need_paint, w.reuse_layout) = (true, true);
                } else {
                    inks.put_off(now);
                }
                continue;
            }
            let mut spoiled = w.vs.inks.get_mut().fading(now);
            if let Some(had) = w.content.as_ref().filter(|had| w.panel.is_some() && !on.behind.soon && on.behind.veil.is_none() && !Arc::ptr_eq(had, on.behind.cells())) {
                let at = w.scale.geometry(&w.spec.kind, w.monitor);
                let area = [on.at.0, on.at.1, on.at.0 + at.w as i32, on.at.1 + at.h as i32];
                let news: Vec<_> = had.changes(on.behind.cells(), area).into_iter().map(|[x0, y0, x1, y1]| super::layout::RectF::new((x0 - on.at.0) as f32, (y0 - on.at.1) as f32, (x1 - x0) as f32, (y1 - y0) as f32)).collect();
                if !news.is_empty() {
                    let mut looks = Vec::new();
                    super::paint::looks_behind(tree, node, &mut looks);
                    spoiled.extend(looks.into_iter().filter(|r| news.iter().any(|n| r.intersect(n).is_some())));
                    spoiled.extend(w.vs.inks.get_mut().relit(&on));
                    // (Little by little it would never be another one.)
                    w.content = Some(on.behind.cells().clone());
                }
            }
            if spoiled.is_empty() {
                continue;
            }
            w.vs.spoiled.extend(spoiled);
            (w.joined, w.last_hash) = (w.last_hash.or(w.joined), None);
            (w.need_paint, w.reuse_layout) = (true, true);
        }
    }
    /// What `w` has was painted for that, and when it has to be looked at again.
    fn looked(w: &mut Win<A::Msg>, on: Option<&glass::On>, whole: bool) {
        if whole {
            w.content = on.filter(|on| w.panel.is_some() && on.behind.veil.is_none()).map(|on| on.behind.cells().clone());
        }
        if w.vs.inks.get_mut().fades() {
            w.looks = Some(Instant::now() + STEP);
        }
    }
    /// What is behind its panel is asked for before what is on it is painted.
    fn ask_behind(wl: &Wl, w: &mut Win<A::Msg>, node: &LNode) {
        let (Some(p), Some(tree), Some(output)) = (&mut w.panel, &w.tree, wl.output_name(w.out)) else { return };
        let at = w.scale.geometry(&w.spec.kind, w.monitor);
        p.asks(tree, node, w.scale.factor(), output, &w.spec.name, (at, w.monitor), w.scale.surface());
    }

    /// The bars and docks of glass.
    fn docks(&self) -> Vec<usize> {
        (0..self.wins.len()).filter(|&i| is_dock(&self.wins[i].spec.kind) && self.wins[i].vs.glass != 0).collect()
    }
    /// What comes out of the free side of a bar knows where the pieces of the bar end: as they are
    /// in the frame of this turn, that is painted by now. With the ones of the frame before (a piece
    /// goes back to its size as the menu does) its arc did not end where the bar did, and there was a
    /// tick of some pixels where the two meet.
    fn know_the_bar(&mut self) {
        for i in self.docks() {
            let w = &self.wins[i];
            // (The dock may be at the other side.)
            let (side, out) = (side_of(w), w.out);
            let held = self.wins.iter().chain(&self.closing).any(|o| o.out == out && o.panel.as_ref().is_some_and(|p| p.is_held(side)));
            let (true, Some(tree), Some(node)) = (held, &w.tree, &w.node) else { continue };
            let from = w.scale.geometry(&w.spec.kind, w.monitor);
            let mut isles = Vec::new();
            super::paint::panes(tree, node, &mut isles);
            let isles: Vec<_> = isles.into_iter().filter(|o| o.edge == side).map(|o| o.moved((from.x as f32, from.y as f32))).collect();
            for p in self.wins.iter_mut().chain(&mut self.closing).filter(|o| o.out == out).filter_map(|o| o.panel.as_mut()).filter(|p| p.is_held(side)) {
                p.isles.clone_from(&isles);
            }
        }
    }

    /// What hangs from a bar of glass is one body with it: the bar has no rim
    /// there, wherever it goes.
    ///
    /// `next`: before the bar is painted, as the frame of that moment has it, or it
    /// would be one frame behind.
    fn join_glass(&mut self, next: Option<Instant>) {
        for i in self.docks() {
            let w = &self.wins[i];
            let from = w.scale.geometry(&w.spec.kind, w.monitor);
            let hung = self.wins.iter().chain(&self.closing).filter(|o| o.out == w.out && o.mapped);
            let next = |o: &Win<A::Msg>| next.filter(|_| o.surf.as_ref().is_some_and(|s| s.configured && !s.frame_pending));
            // Of the bar and of the dock, each its own: nothing changes in the other.
            let side = side_of(w);
            let hung = hung.filter_map(|o| o.panel.as_ref()?.hangs(next(o))).filter(|o| o.edge == side);
            let hung: Vec<_> = hung.map(|o| o.moved((-from.x as f32, -from.y as f32)).as_a_mate()).collect();
            let w = &self.wins[i];
            if hung == w.vs.mates {
                continue;
            }
            let w = &mut self.wins[i];
            let old = std::mem::replace(&mut w.vs.mates, hung);
            // As far as their arcs and the rim they are in go.
            let d = w.scale.px(18.0);
            if let ([a], [b]) = (&old[..], &w.vs.mates[..]) {
                w.vs.spoiled.extend(a.ends_from(b, d + a.joint.max(b.joint)));
            } else {
                w.vs.spoiled.extend(old.iter().chain(&w.vs.mates).map(|o| o.around(d + o.joint)));
            }
            (w.joined, w.last_hash) = (w.last_hash.or(w.joined), None);
            (w.need_paint, w.reuse_layout) = (true, true);
            self.joins = true;
        }
    }

    /// Until when there is time in this turn for what is made by pieces: what moves
    /// meanwhile has to be handed over before the next frame, and that takes some too.
    fn until(&self) -> Instant {
        let until = self.began + self.refresh().mul_f32(0.75).saturating_sub(self.commits).clamp(LITTLE, PAINTS);
        self.beat.map_or(until, |beat| until.min(beat - SPARE))
    }
    fn refresh(&self) -> Duration {
        self.wins.iter().filter(|w| w.mapped).map(|w| self.wl.refresh_of(w.out)).min().unwrap_or(Duration::from_millis(16))
    }
    /// Some windows are on their way and others are still painted: from when there is time for some
    /// of it. None: now. A piece that began right before their next frame was one that they lost.
    /// (If nobody asks for that frame, it is not waited for.)
    fn between(&self) -> Option<Instant> {
        let (beat, now) = (self.beat.filter(|_| !self.starved)?, Instant::now());
        let late = beat + self.refresh();
        (now + LITTLE + SPARE > beat && now < late).then_some(late)
    }

    /// The wallpaper as the glass of the new theme has it is not there yet, and it
    /// is waited for: nothing is painted before.
    fn blind(&self) -> bool {
        self.sees.is_some_and(|until| Instant::now() < until) && crate::services::glass_wall::pending()
    }
    /// What `w` has behind its glass is of the theme before, or it is only for a moment,
    /// and there is time: all but the painting is done meanwhile.
    fn not_yet(&self, w: &Win<A::Msg>) -> bool {
        if !w.waits() || self.sees.is_none_or(|until| Instant::now() >= until) {
            return false;
        }
        let Some(recipe) = glass::Recipe::now() else { return false };
        crate::services::glass_wall::pending() || self.wl.on(w).is_some_and(|on| on.behind.soon || !on.behind.is_of(&recipe))
    }
    /// It has something to paint, and what it needs for it.
    fn to_paint(&self, w: &Win<A::Msg>) -> bool {
        w.waits() && (w.need_view || w.need_paint || w.painted.is_some()) && !(w.unseen && !w.need_view && !w.stirred && self.not_yet(w))
    }
    /// It waited all it could: nothing of the theme before is left behind the glass of
    /// this one, or a light page would be read over a dark pane.
    fn enough(&mut self) {
        if self.stands || self.sees.is_none_or(|until| Instant::now() < until) || !self.wins.iter().any(Win::waits) {
            return;
        }
        self.stands = true;
        glass::forget();
        crate::services::behind::stand();
    }
    /// The wallpaper is there: what else there is behind takes no more than `SEES`.
    fn sees_soon(&mut self) {
        if self.sees.is_some() && !self.blind() {
            let most = Instant::now() + SEES;
            if self.sees.is_some_and(|t| t > most) {
                crate::services::behind::stands_by();
            }
            self.sees = self.sees.map(|t| t.min(most));
        }
    }

    /// Everything is painted, but not all that is behind it is there (the windows
    /// that some pane is over): until when it waits.
    fn half_blind(&self) -> Option<Instant> {
        let until = self.sees.filter(|until| Instant::now() < *until)?;
        (glass::stale() || self.wins.iter().any(|w| w.waits() && w.panel.as_ref().is_some_and(Panel::unseen))).then_some(until)
    }
    /// All is painted but the box of some panel, or what is written in some of them is still
    /// looked for: until when it is waited for.
    fn reading(&self) -> Option<Instant> {
        let waits = || self.wins.iter().filter(|w| w.waits());
        let boxes = self.ready.map(|t| t + BOXES).filter(|t| Instant::now() < *t && waits().any(|w| w.panel.as_ref().is_some_and(Panel::unboxed)));
        waits().filter_map(|w| w.recolor.as_ref()?.reading()).chain(boxes).max()
    }
    /// All is painted for a wallpaper that has not set off yet: it is told, and they go with it.
    /// Until when they wait for it.
    fn holds(&mut self) -> Option<Instant> {
        let (ready, now) = (self.ready?, Instant::now());
        let glass = self.worn == worn() && self.worn.0;
        let until = ready + WAVES;
        if !glass || now >= until || !self.wins.iter().any(|w| w.waits() && self.wave_of(w, now).is_some_and(|w| w.1.is_none())) {
            return None;
        }
        // A window that has a picture of its own behind it gets it a moment after the others.
        let old = |w: &Win<A::Msg>| w.waits() && w.panel.is_none() && !is_dock(&w.spec.kind) && w.vs.glass != 0 && w.vs.glass == w.was_over;
        let own = ready + OWN;
        if now < own && self.wins.iter().any(old) {
            return Some(own);
        }
        if !std::mem::replace(&mut self.told, true) {
            crate::services::glass_wall::ready();
        }
        Some(until)
    }
    fn unpainted(&self) -> bool {
        self.wins.iter().any(|w| w.waits() && (w.need_view || w.need_paint || w.painted.is_some()))
    }

    /// What `w` is for the ink that drains out of it.
    fn body(w: &Win<A::Msg>) -> recolor::Body {
        let (rows, hangs) = match w.panel.as_ref().and_then(Panel::reaches) {
            Some((rows, side)) => (rows, side.map(|s| match s {
                transition::Side::Top => Edge::Top,
                transition::Side::Bottom => Edge::Bottom,
                transition::Side::Left => Edge::Left,
                transition::Side::Right => Edge::Right,
            })),
            None => {
                // Around what is another thing in it: no shadow makes it deeper.
                let (_, y, _, h) = w.recolor.as_ref().map_or((0, 0, 0, w.geom.h as usize), Recolor::area);
                let edge = if let WindowKind::Dock { edge, .. } = w.spec.kind { Some(edge) } else { None };
                (((w.geom.y + y as i32) as f32, (w.geom.y + (y + h) as i32) as f32), edge)
            }
        };
        recolor::Body { out: w.out, size: (w.monitor.w as f32, w.monitor.h as f32), scale: w.scale.surface(), rows, hangs, bar: is_dock(&w.spec.kind) }
    }

    /// The windows that have their new colors painted go to them: all at once if all are there soon,
    /// and if not the ones that are, and each of the others as it comes.
    fn set_off(&mut self) {
        if !self.wins.iter().any(Win::waits) && !self.brings() {
            self.over();
            return;
        }
        for w in self.wins.iter_mut().filter(|w| w.waits()) {
            // Another page too, that waits until its panel is covered; or one
            // that has nothing to paint any more.
            if w.panel.as_ref().is_some_and(|p| p.holds(Instant::now())) || w.surf.is_none() {
                w.recolor = None;
            }
        }
        // The ones that are painted, while the others are; and what they are shown from, that
        // costs as much as painting some of it, in what is left of the turn.
        let until = self.until();
        self.lacks = false;
        let mut there = Vec::new();
        // (A buffer is a copy of all of it: not right before a frame of the others.)
        let tight = self.between().is_some() || self.went.is_some() && self.began.elapsed() > LITTLE;
        for (i, w) in self.wins.iter_mut().enumerate().filter(|(_, w)| w.waits() && !w.need_view && !w.need_paint && w.painted.is_none()) {
            w.recolor.iter_mut().for_each(Recolor::read);
            if tight {
                self.lacks = true;
                continue;
            }
            if let (Some(s), Some(buf), false) = (w.surf.as_mut(), &w.buf, self.lacks) {
                while !self.lacks && s.get_ready(&self.wl, buf, w.geom.w, w.geom.h).unwrap_or(false) {
                    self.lacks = Instant::now() > until;
                }
            }
            if !self.lacks {
                there.push(i);
            }
        }
        if self.blind() || self.unpainted() || self.half_blind().is_some() || self.lacks {
            self.ready = None;
            return self.some_go(&there);
        }
        self.ready = self.ready.or_else(|| Some(Instant::now()));
        self.held = None;
        if self.reading().is_some() {
            return self.some_go(&there);
        }
        self.held = self.holds();
        if self.held.is_some() {
            return;
        }
        if self.brings() || self.just_came() {
            return;
        }
        let all: Vec<usize> = (0..self.wins.len()).filter(|i| self.wins[*i].waits()).collect();
        self.go(&all);
    }

    /// Of the ones that are `there`, painted, the ones that need nothing else go without the rest.
    /// (Not to a wallpaper, that has a wave of its own to go with; nor when it takes no time, that
    /// is one frame for all; nor after a color that is being chosen, that is there in a moment.)
    fn some_go(&mut self, there: &[usize]) {
        let now = Instant::now();
        let alone = |w: &Win<A::Msg>| w.recolor.as_ref().is_some_and(|r| r.pace().waits_for_none()) && self.wave_of(w, now).is_none();
        // (Between two inks there is no picture behind to make, and they are all painted in a moment.)
        let glass = self.worn.0 || worn().0;
        if !glass || self.blind() || !self.wins.iter().filter(|w| w.waits()).all(alone) {
            return;
        }
        let ready = |i: &usize| {
            let w = &self.wins[*i];
            // (Some news for it, the hour or a meter, goes in once it is on its way.)
            !self.not_yet(w) && w.recolor.as_ref().is_some_and(|r| r.reading().is_none()) && !w.panel.as_ref().is_some_and(|p| p.unboxed() || p.unseen())
        };
        let ready: Vec<usize> = there.iter().copied().filter(ready).collect();
        // A bar and what hangs from it are one body, of one color.
        let side = |w: &Win<A::Msg>| Self::body(w).hangs.map(|edge| (w.out, edge));
        let whole = |i: &usize| {
            let own = side(&self.wins[*i]);
            own.is_none() || self.wins.iter().enumerate().all(|(j, o)| !o.waits() || ready.contains(&j) || side(o) != own)
        };
        let go: Vec<usize> = ready.iter().copied().filter(whole).collect();
        self.starts = None;
        if go.is_empty() {
            return;
        }
        if self.went.is_none() {
            let left = |w: &&Win<A::Msg>| w.waits() && (w.need_view || w.need_paint || w.painted.is_some());
            let there = |w: &Win<A::Msg>| w.painted.map_or(0.0, |(y, _)| y as f32 / w.geom.h.max(1) as f32);
            let left: Vec<_> = self.wins.iter().filter(left).map(|w| (!w.need_view).then(|| there(w))).collect();
            let read = self.wins.iter().filter(|w| w.waits()).count() == ready.len() + left.len();
            let Some(starts) = recolor::first_go(self.asked, &left, read) else { return };
            if now < starts {
                self.starts = Some(starts);
                return;
            }
        }
        if !self.brings() && !self.just_came() {
            self.go(&go);
        }
    }

    /// Its colors are about to change, and it moves by itself: it goes on as it is. (What a panel
    /// does goes on anyway.)
    fn stays(wl: &Wl, w: &Win<A::Msg>, wore: crate::theme::Wore) -> Option<Stays> {
        let alone = w.mapped && w.panel.is_none() && !is_dock(&w.spec.kind) && !is_normal(&w.spec.kind) && w.recolor.is_none() && w.anim.is_none() && w.making.is_none() && w.painted.is_none();
        if !alone || !super::tween::moving(&w.spec.name) || wore == crate::theme::Wore::now() {
            return None;
        }
        // With what it was over. (It may be another one since its last frame, that of a menu comes
        // in by steps; and it may be of the new theme already.)
        let on = wl.on(w).filter(|_| w.vs.glass != 0);
        let old = |on: &glass::On| wore.on(glass::Recipe::now).is_some_and(|r| on.behind.is_of(&r));
        on.as_ref().is_none_or(old).then_some(Stays { wore, on })
    }

    /// One that went on was painted in this turn, and has what a turn has: they set off in the next.
    fn just_came(&self) -> bool {
        self.wins.iter().any(|w| w.came_on && w.waits()) && self.began.elapsed() > LITTLE * 2
    }

    /// All the others are painted: now the ones that went on as they were are, where they are on
    /// their way, and all of them set off. False: there is none.
    fn brings(&mut self) -> bool {
        let pace = self.wins.iter().filter_map(|w| w.recolor.as_ref().filter(|r| r.waits())).map(Recolor::pace).next();
        let (now, pace) = (Instant::now(), pace.unwrap_or_else(|| Pace::new(false)));
        let mut any = false;
        for w in self.wins.iter_mut().filter(|w| w.stays.is_some()) {
            w.stays = None;
            let was = w.hung();
            w.repaint(now, pace);
            w.recolor = w.recolor.take().map(|r| r.moving(was, worn().0));
            (w.came_on, any) = (true, true);
        }
        any
    }

    /// No window has any more to join a change.
    fn over(&mut self) {
        if let Some(went) = self.went.take() {
            (self.worn, self.dress) = (went.to, went.dress);
            (self.ready, self.told, self.sees, self.starts) = (None, false, None, None);
        }
    }

    /// These go to their new colors from here. The first ones say since when, and the ones that
    /// come after them end with them (`Pace::after`).
    fn go(&mut self, who: &[usize]) {
        let p0 = Instant::now();
        // Glass comes or goes, or it is another light: its ink drains, in all of
        // them at the same height of the screen.
        let (to, from_worn) = (worn(), self.worn);
        let down = recolor::runs(from_worn, to).filter(|_| transition::motion() == transition::Motion::Full);
        let hurries = who.iter().filter_map(|i| self.wins[*i].recolor.as_ref()).any(|r| r.pace().ease == super::morph::Ease::OutQuad);
        // One frame along: the first one shows something.
        let now = Instant::now();
        let step = who.iter().map(|i| self.wl.refresh_of(self.wins[*i].out)).min().unwrap_or_default();
        let from = now.checked_sub(step).unwrap_or(now);
        let since = self.went.map_or(from, |w| w.since);
        let mut go: Vec<(usize, Instant, Pace)> = Vec::new();
        for &i in who {
            let w = &mut self.wins[i];
            if w.came_on {
                // It goes on moving on its way, whatever its first view took.
                w.viewing = Duration::ZERO;
            }
            w.need_paint |= std::mem::take(&mut w.put_by);
            let Some((start, pace)) = w.recolor.as_ref().map(|r| r.pace().after(since, from)) else { continue };
            go.push((i, start, pace));
            let way = w.buf.as_ref().zip(w.recolor.as_mut()).map_or(Way::At(None), |(buf, r)| {
                r.set_off(buf, w.geom, start)
            });
            if !matches!(way, Way::Goes { .. }) {
                w.recolor = None;
            }
            // Around what changes the two pictures are the same.
            if !matches!(way, Way::At(None) | Way::Goes { moved: true }) {
                (w.full_damage, w.dirty) = (false, way != Way::Same);
                w.damage_px.clear();
            }
            if let Way::At(Some(area)) = way {
                w.damage_px.push(area);
            }
        }
        let tides = down.filter(|_| !hurries).map(|down| recolor::tides(&go.iter().map(|(i, ..)| Self::body(&self.wins[*i])).collect::<Vec<_>>(), down));
        for (n, (i, mut start, mut pace)) in go.into_iter().enumerate() {
            let mut run = tides.as_ref().map(|t| recolor::Run::Ink(t[n]));
            // Of the same glass, over a wallpaper that is coming in.
            if from_worn == to && to.0 && !hurries && !pace.dur.is_zero() {
                if let Some((wave, Some(began))) = self.wave_of(&self.wins[i], now) {
                    let (passing, left) = recolor::wave::Passing::new(wave, began, from);
                    (start, pace) = (from, Pace { dur: left, ease: super::morph::Ease::Linear });
                    run = Some(recolor::Run::Wall(passing));
                }
            }
            let w = &mut self.wins[i];
            if let Some(r) = w.recolor.as_mut() {
                r.paced(pace);
                run.into_iter().for_each(|run| r.runs(run));
            }
            if let Some(p) = w.panel.as_mut() {
                p.color(start, pace, run);
            }
        }
        self.went = Some(Went { since, to, dress: crate::theme::palette() });
        if !self.wins.iter().any(Win::waits) {
            self.over();
        }
        step_time("recolor", "-", p0);
    }

    /// The wave of another wallpaper where `w` is, and since when it goes.
    fn wave_of(&self, w: &Win<A::Msg>, now: Instant) -> Option<(recolor::wave::Wave, Option<Instant>)> {
        recolor::wave::at(self.wl.output_name(w.out)?, now)
    }

    /// Commit what every window has pending.
    fn commit_all(&mut self) {
        self.set_off();
        self.know_the_bar();
        // One moment for all of them: they are always as far along, and the bar is
        // painted for it (`join_glass`).
        let now = self.moment.take().unwrap_or_else(Instant::now);
        let asks = |w: &Win<A::Msg>| w.surf.as_ref().is_some_and(|s| s.frame_pending);
        self.ring();
        let mut beats = false;
        for w in &mut self.wins {
            let had = asks(w);
            if let Err(err) = self.wl.commit(w, now) {
                eprintln!("nosbar: commit {}: {err}", w.spec.name);
            }
            beats |= !had && asks(w) && !w.waits();
        }
        for w in &mut self.closing {
            if let Some(p) = w.panel.as_mut() {
                for o in self.wins.iter().filter(|o| o.out == w.out) {
                    if let (Some(tree), Some(root)) = (&o.tree, &o.node) {
                        p.land(tree, root);
                    }
                }
            }
            let _ = self.wl.commit(w, now);
        }
        if let Some(w) = self.tooltip_win.as_mut() {
            let _ = self.wl.commit(w, now);
        }
        match self.went.is_some() || self.wins.iter().any(|w| w.stays.is_some()) {
            false => (self.beat, self.starved) = (None, false),
            // (Since they were asked for, that is what this turn began with, and not since they
            // are handed over: what is painted for the others went on past the next time they
            // were asked for by as long as they had taken, and they lost every other refresh.)
            true if beats => {
                self.beat = Some(self.began + self.refresh());
                self.starved = !std::mem::take(&mut self.fed) && self.wins.iter().any(|w| self.to_paint(w));
            }
            true => {}
        }
        self.leave_holes();
        self.join_glass(None);
    }

    /// Puts what moves by itself (`App::moving_part`) in the last view of
    /// `w`. False: it is not there.
    fn swap_part(app: &A, w: &mut Win<A::Msg>) -> bool {
        let scale = w.scale.times(app.view_scale(&w.spec.name));
        if let Some(at) = super::scale::viewing(w.scale, || app.glided(&w.spec.name)).filter(|_| !w.waits()) {
            let (Some(tree), Some(node), None) = (&mut w.tree, &mut w.node, &w.anim) else { return false };
            let Some(moved) = super::layout::glide(tree, node, scale, &at) else { return false };
            w.reuse_layout |= moved;
            w.need_paint |= moved;
            w.laid = w.laid.filter(|_| !moved);
            return true;
        }
        // Something else of it is on its way too: the part alone would leave that where it was.
        if app.still_for(&w.spec.name).is_none() {
            return false;
        }
        let Some(mut part) = super::scale::viewing(w.scale, || app.moving_part(&w.spec.name)) else { return false };
        w.scale.times(app.view_scale(&w.spec.name)).element(&mut part);
        let place = w.tree.as_mut().zip(part.key.clone()).and_then(|(tree, key)| super::layout::keyed_mut(tree, &key));
        let Some(place) = place else { return false };
        *place = part;
        w.reuse_layout = false;
        w.need_paint = true;
        true
    }

    fn render(&mut self, i: usize) -> R<()> {
        let started = (timings() || frames::on()).then(Instant::now);
        let not_yet = self.not_yet(&self.wins[i]);
        let now = Instant::now();
        let until = self.until().max(now + LITTLE);
        let w = &mut self.wins[i];
        if w.painted.is_some() {
            // Whatever is new in it comes after.
            return self.paint_on(i, now);
        }
        let starting = self.transitions.contains_key(&w.spec.name);
        if w.making.is_some() && !starting {
            return self.make_on(i, now);
        }
        // Another one before it started: from what still shows.
        let shows = w.making.take().and_then(|m| m.old).map(|(_, tree, node)| (tree, node));
        let playing = !starting && w.anim.as_ref().is_some_and(|a| !a.closing && !a.done(now));
        // A change while the transition plays (hover, a caret, text typed, a
        // list that arrived) that would not be taken in before the next
        // frame waits until right after it (`present_due`). In the turn of a
        // frame `next_frame` is None: it goes in then.
        if playing
            && (w.need_view || w.stirred || w.need_paint)
            && self.next_frame.is_some_and(|t| now + w.rebuild + REBUILD_MARGIN > t)
        {
            return Ok(());
        }
        // Something else asked for it too.
        w.ticked &= !w.need_view;
        w.settle(now);
        let normal = is_normal(&w.spec.kind);
        // Before its first configure there is no size to paint at, and a
        // frame the compositor has not taken yet would be painted over.
        if normal && w.surf.as_ref().is_some_and(|s| !s.configured || s.frame_pending) {
            return Ok(());
        }
        let screen = w.frame.as_ref().map_or_else(|| Wl::screen_of(w.scale, w.monitor), |f| f.screen(w.scale));
        // Layout and paint at this window's scale (its output's).
        self.cx.scale = w.scale;
        let pv = Instant::now();
        let part = std::mem::take(&mut w.need_part) && !w.need_view;
        // Without it in the last view: all of it again.
        w.need_view |= part && !Self::swap_part(&self.app, w);
        let viewed = w.need_view || part;
        if w.need_view {
            w.reuse_layout = false;
            let app = &self.app;
            let output = self.wl.output_name(w.out).unwrap_or("");
            // (Of one that goes on as it was, nothing else: the bar it comes out of is of the other
            // theme by now, and was measured again for each frame.)
            let ticked = std::mem::take(&mut w.ticked) || w.stays.is_some();
            let (viewing, waits) = (Instant::now(), w.waits());
            super::lend_words(&mut self.cx.text, true);
            let mut tree = super::tween::landed(waits && !w.came_on, || super::tween::only_time(ticked, || super::scale::viewing(w.scale, || app.view_on(&w.spec.name, screen, output))));
            super::lend_words(&mut self.cx.text, false);
            w.viewing = viewing.elapsed();
            if let Some(f) = &mut w.frame {
                f.moving = app.animating(&w.spec.name);
                tree = f.dress(tree, w.scale);
            }
            self.cx
                .scale
                .times(self.app.view_scale(&w.spec.name))
                .element(&mut tree);
            // A uniform fullscreen dimmer is the catcher's color: the
            // dialog itself is cropped to its panel.
            if matches!(w.spec.kind, WindowKind::Dialog { rect: None }) {
                w.backdrop_pixel = tree.style.background.take().map(|color| {
                    let a = color.a as u32;
                    (a << 24) | ((color.r as u32 * a / 255) << 16) | ((color.g as u32 * a / 255) << 8) | (color.b as u32 * a / 255)
                });
            }
            if !normal && !is_dock(&w.spec.kind) && self.wl.has_panels() {
                let turned = Panel::declare(&mut w.panel, &mut tree);
                // Nothing lights up on the new page until the pointer moves.
                if turned && !w.tree.as_ref().zip(w.vs.hover.as_ref()).is_some_and(|(old, p)| panel::stays(old, &tree, p)) {
                    w.vs.hover = None;
                }
                if w.panel.is_some() && !w.mapped {
                    // The compositor gets its window ready meanwhile.
                    self.wl.map(w)?;
                    let _ = self.wl.flush();
                }
            }
            let old = w.tree.replace(tree);
            press::look_again(old.as_ref(), w.tree.as_ref().expect("tree"), w.press.as_ref(), &mut w.vs);
            if w.mapped
                && !w.released
                && w.anim.is_none()
                // (It was viewed and not laid out yet: what shows is still the one before.)
                && !(w.opens.is_some() && w.prev.is_some())
                && !is_normal(&w.spec.kind)
                && self.transitions.contains_key(&w.spec.name)
            {
                w.prev = shows.or_else(|| old.zip(w.node.clone()));
            } else if let Some(r) = w.rings.as_mut().filter(|r| r.tree.is_none()) {
                r.tree = old;
            }
            w.pending_input = None;
            w.need_view = false;
            w.need_paint = true;
            // Windows that hold the keyboard: dialogs and closable overlays
            // (an Input there takes the keys without a click first).
            if matches!(
                w.spec.kind,
                WindowKind::Dialog { .. }
                    | WindowKind::Overlay {
                        close_on_outside: true,
                        ..
                    }
            ) {
                let tree = w.tree.as_ref().expect("tree");
                self.fields.give_focus(&w.spec.name, tree, &mut w.vs);
                let valid =
                    w.vs.focus
                        .as_ref()
                        .is_some_and(|k| find_input(tree, k).is_some());
                if !valid {
                    w.vs.focus = first_autofocus(tree);
                }
            } else if is_normal(&w.spec.kind) {
                // Only what it asks for.
                self.fields.give_focus(&w.spec.name, w.tree.as_ref().expect("tree"), &mut w.vs);
            }
        }
        if let Some(tree) = w.tree.as_ref().filter(|_| viewed) {
            w.vs.icons.lenses.scale = w.scale.factor();
            w.vs.view_icons(tree);
            if w.recolor.as_ref().is_some_and(Recolor::waits) {
                w.vs.icons.lenses.rest();
            }
        }
        if viewed && (w.anim.is_some() || self.transitions.contains_key(&w.spec.name)) {
            step_time("view", &w.spec.name, pv);
        }
        // It opens, and nobody sees it yet: a big one is laid out in a turn of its own.
        // (Another page of one that shows too: what shows goes on meanwhile, `Win::prev`.)
        let first = !normal && w.anim.is_none() && (!w.mapped && w.panel.is_none() || w.prev.is_some());
        if first && viewed && w.opens.is_none() && pv.elapsed() > LITTLE {
            w.opens = self.transitions.get(&w.spec.name).cloned();
            if w.opens.is_some() {
                w.unlaid();
                return Ok(());
            }
        }
        // The same for what is on a panel that opens: the box waits for it.
        let hidden = w.anim.is_none() && w.recolor.is_none() && w.panel.as_ref().is_some_and(|p| p.covered(now));
        if hidden && viewed && !w.split && pv.elapsed() > LITTLE {
            (w.split, w.need_paint, self.again) = (true, true, true);
            return Ok(());
        }
        let opens = w.opens.take().filter(|_| !normal && w.anim.is_none());
        if !w.need_paint {
            return Ok(());
        }
        w.need_paint = false;
        if !viewed && w.panel.as_ref().is_some_and(|p| p.holds(now)) {
            w.need_paint = true;
            return Ok(());
        }
        let mut pending = if normal { None } else { self.transitions.get(&w.spec.name).cloned().or(opens) };
        if w.panel.as_ref().is_some_and(|p| !p.plays(now)) {
            // Opening, closing and going to another page are the panel's.
            pending = None;
            let was = w.prev.take();
            w.node = w.node.take().or(was.map(|(_, node)| node));
            w.stop();
        }
        if (w.anim.is_some() || pending.is_some()) && self.render_anim(i, pending)? {
            return Ok(());
        }
        self.cx.on = self.wl.on(&self.wins[i]);
        let w = &mut self.wins[i];
        w.vs.glass = Wl::seen(w, &self.cx.on);
        let Some(tree) = w.tree.as_ref() else {
            return Ok(());
        };
        let layout_geom = if normal {
            w.geom
        } else {
            w.scale.geometry(&w.spec.kind, w.monitor)
        };
        let (ww, wh) = (layout_geom.w, layout_geom.h);
        let hash = frame_hash_with_path(tree, &w.vs, ww, wh, &mut w.hash_path);
        if w.last_hash == Some(hash) && !w.full_upload && !w.panel.as_ref().is_some_and(Panel::restyled) {
            w.split = false;
            if let Some(s) = started {
                frames::drawn(&w.spec.name, Drawn { kind: "same", view: frames::us(s.elapsed()), size: (w.geom.w, w.geom.h), ..Drawn::default() });
            }
            return Ok(());
        }
        let layout_started = started.map(|_| Instant::now());
        // A color that fades leaves everything where it is.
        let laid = if w.reuse_layout { w.laid } else { layout_hash(tree, &w.vs, ww, wh, w.scale.factor(), &mut w.hash_path) };
        let waits = w.waits();
        let same = std::mem::take(&mut w.reuse_layout)
            || laid.is_some() && laid == w.laid && (waits || w.last_hash.is_some() && !w.full_upload);
        let node = w.node.take().filter(|_| same).or_else(|| {
            let mut words = Layouter::new(&mut self.cx, &w.vs);
            if hidden { words.layout_by(tree, ww as f32, wh as f32, until) } else { Some(words.layout(tree, ww as f32, wh as f32)) }
        });
        let Some(node) = node else {
            // Words that are new in it: it goes on with them.
            (w.split, w.need_paint, self.again) = (true, true, true);
            return Ok(());
        };
        (w.laid, w.split) = (laid, false);
        let mut hash = hash;
        if !waits {
            Self::ask_behind(&self.wl, w, &node);
            if w.panel.is_some() {
                self.cx.on = self.wl.on(w);
            }
        }
        let Some(tree) = w.tree.as_ref() else {
            return Ok(());
        };
        let pane = self.wl.glass_in(w, tree, &node);
        // (One that goes on as it was has what it was over: nobody makes more of that any more.)
        if pane != w.pane && w.stays.is_none() {
            w.pane = pane;
            w.wanted = self.wl.wants(self.wl.output_under(w).as_deref(), &w.spec.name, w.wanted.take(), pane, w.scale);
            self.cx.on = self.wl.on(w);
            let glass = Wl::seen(w, &self.cx.on);
            if glass != w.vs.glass {
                w.vs.glass = glass;
                hash = frame_hash_with_path(tree, &w.vs, ww, wh, &mut w.hash_path);
            }
        }
        if let Some(p) = w.panel.as_mut() {
            // Its box heads there right away; the content waits until the
            // one of the last page is covered.
            let only_colors = waits && p.recolor(tree, &node, w.scale.factor(), now);
            if !only_colors && !p.follow(tree, &node, w.scale.factor(), now) {
                w.node = Some(node);
                w.reuse_layout = true;
                w.need_paint = true;
                return Ok(());
            }
        }
        w.unseen = not_yet && super::paint::glass_area(tree, &node).is_some();
        if w.unseen {
            (w.node, w.reuse_layout, w.need_paint) = (Some(node), true, true);
            return Ok(());
        }
        let crop = on_grid(crop_rect(&w.spec.kind, tree, &node, ww, wh), &w.spec.kind, w.scale.surface());
        if viewed && is_dock(&w.spec.kind) {
            transition::ask_ahead(&mut self.cx, tree, &node, crop);
        }
        let geom = Rect {
            x: layout_geom.x + crop.x as i32,
            y: layout_geom.y + crop.y as i32,
            w: crop.w as u32,
            h: crop.h as u32,
        };
        let was = w.geom;
        if !normal && (geom != w.geom || w.origin != (crop.x, crop.y)) {
            if trace() {
                eprintln!("wl place {} {:?} -> {:?}", w.spec.name, w.geom, geom);
            }
            // The surface moves with the next commit (`Wl::place`).
            w.geom = geom;
            w.origin = (crop.x, crop.y);
            w.full_upload = true;
        }
        // Clicks pass through everything but the laid-out content (the X
        // Shape input region on X11). A dock that takes no room floats over
        // the windows too.
        if let WindowKind::Overlay { click_through: true, .. } | WindowKind::Dock { zone: 0, .. } = w.spec.kind {
            let mut rects = Vec::new();
            content_rects(tree, &node, &mut rects);
            let rects: Vec<(i32, i32, i32, i32)> = rects
                .iter()
                .filter_map(|r| r.intersect(&crop))
                .map(|r| {
                    ((r.x.floor() - crop.x) as i32, (r.y.floor() - crop.y) as i32, r.w.ceil() as i32, r.h.ceil() as i32)
                })
                .collect();
            if w.input_shape.as_ref() != Some(&rects) {
                w.input_shape = Some(rects);
                w.dirty = true;
            }
        }
        // What a bar draws past its zone (shadows) lets the pointer through.
        if let WindowKind::Dock { edge, thickness, zone, .. } = w.spec.kind {
            let (deep, gw, gh) = (w.scale.px(zone as f32) as i32, geom.w as i32, geom.h as i32);
            let own = match edge {
                Edge::Top => Some((0, 0, gw, deep)),
                _ if crate::session::is_gnome() => None,
                Edge::Bottom => Some((0, gh - deep, gw, deep)),
                Edge::Left => Some((0, 0, deep, gh)),
                Edge::Right => Some((gw - deep, 0, deep, gh)),
            };
            if thickness > zone && zone > 0 && w.input_shape.is_none() {
                w.input_shape = own.map(|r| vec![r]);
                w.dirty |= own.is_some();
            }
        }
        let resized = w
            .canvas
            .as_ref()
            .is_none_or(|c| c.width() != geom.w || c.height() != geom.h);
        if resized {
            w.canvas = Some(Pixmap::new(geom.w, geom.h).ok_or("canvas")?);
            w.full_upload = true;
        }
        if w.joined.take() == Some(hash) && same && !w.full_upload {
            // Nothing of it is another: only the ends of what hangs from it moved.
            w.damage.only(&w.vs.spoiled, crop);
        } else {
            w.damage.update(tree, &node, &w.vs, crop, w.full_upload);
        }
        w.vs.spoiled.clear();
        if trace() {
            eprintln!(
                "wl frame {} full={} blink={} count={} damage={:?} pixels={}",
                w.spec.name,
                w.full_upload,
                w.vs.blink_on,
                w.damage.rects.len(),
                w.damage.rects,
                w.damage.rects.iter().map(|r| r.w * r.h).sum::<f32>()
            );
        }
        if w.damage_mask
            .as_ref()
            .is_none_or(|m| m.width() != geom.w || m.height() != geom.h)
        {
            w.damage_mask = Some(tiny_skia::Mask::new(geom.w, geom.h).ok_or("damage mask")?);
        }
        let paint_started = started.map(|_| Instant::now());
        // What is still covered doesn't wait for its pictures.
        self.cx.images.lazy =
            w.panel.as_ref().is_some_and(|p| p.covered(now) || self.cx.images.waiting());
        w.came_on &= w.recolor.is_some();
        let flows = w.came_on && !w.waits();
        let mask = w.damage_mask.as_mut().expect("mask");
        let canvas = w.canvas.as_mut().expect("canvas");
        // Masking large vector backgrounds costs more than an unmasked paint.
        // This only chooses the client raster path: upload still diffs the tight
        // damage bounds and sends changed pixels, never the shadow margins.
        // Not so in a normal window: its shadow costs more than the rest.
        // Nor with glass: it is cut by itself, and it is what costs.
        // One that is on its way to other colors goes by pieces. (Not if it moves: each frame of it
        // is another one, and it would come in every third.)
        let turns = w.recolor.is_some() && !flows;
        // Nor is a list that moves, that is laid and not painted.
        let most = if normal || w.vs.glass != 0 && !turns || w.vs.list.borrow().moves() { 0.9 } else { 0.4 };
        let unmasked =
            w.damage.rects.iter().map(|r| r.w * r.h).sum::<f32>() > crop.w * crop.h * most;
        let ended = std::mem::take(&mut w.ended) && !resized && !normal && w.panel.is_none();
        if unmasked && (turns || ended || hidden) {
            // Nobody sees it until all of it is there (or it is what they see): by pieces, over as
            // many turns as it takes.
            self.cx.images.lazy = false;
            if hidden && !turns {
                w.vs.inks.get_mut().forget();
                (w.over, w.was_at) = (self.cx.on.clone(), Some(was));
            }
            w.node = Some(node);
            w.last_hash = Some(hash);
            w.painted = Some((0, 0));
            return self.paint_on(i, now);
        }
        // Nobody sees it yet: its inks are of what is behind it now, and not the ones it had.
        let covered = !w.mapped || w.panel.as_ref().is_some_and(|p| p.covered(now));
        if unmasked && covered {
            w.vs.inks.get_mut().forget();
        }
        if unmasked {
            canvas.data_mut().fill(0);
            Painter::new(&mut self.cx, &w.vs)
                .paint_region(tree, &node, canvas, w.origin.0, w.origin.1);
        }
        for r in w.damage.rects.iter().filter(|_| !unmasked) {
            let (x, y) = ((r.x - crop.x) as usize, (r.y - crop.y) as usize);
            let (rw, rh) = (r.w as usize, r.h as usize);
            let stride = geom.w as usize;
            // All of it is laid again, with what is behind.
            let laid = w.vs.list.borrow().over(*r).is_some();
            for row in y..y + rh {
                if !laid {
                    canvas.data_mut()[(row * stride + x) * 4..(row * stride + x + rw) * 4].fill(0);
                }
                mask.data_mut()[row * stride + x..row * stride + x + rw].fill(255);
            }
            Painter::new(&mut self.cx, &w.vs)
                .paint_damage(tree, &node, canvas, w.origin, mask, *r);
            for row in y..y + rh {
                mask.data_mut()[row * stride + x..row * stride + x + rw].fill(0);
            }
        }
        self.cx.images.lazy = false;
        // All of a list that moved is another: it goes in one box, by pieces of many rows.
        let slid = w.vs.list.get_mut().rest();
        let whole = unmasked || w.content.is_none();
        w.node = Some(node);
        w.last_hash = Some(hash);
        Self::looked(w, self.cx.on.as_ref(), whole);
        if covered && w.content.is_some() {
            w.looks = Some(Instant::now());
        }
        if let (Some(dir), Some(tree), Some(node)) = (keys_dir(), w.tree.as_ref(), w.node.as_ref()) {
            dump_keys(dir, &w.spec.name, tree, node, (layout_geom.x, layout_geom.y));
        }
        self.cx.end_frame();
        let upload_started = started.map(|_| Instant::now());
        // Convert/diff the frame before issuing SHM requests. Upload only the
        // changed tiles, then synchronize once for the entire frame.
        let mut scan = None;
        for r in &w.damage.rects {
            scan = IRect::union(
                scan,
                Some(IRect {
                    x0: (r.x - crop.x) as usize,
                    y0: (r.y - crop.y) as usize,
                    x1: (r.right() - crop.x) as usize,
                    y1: (r.bottom() - crop.y) as usize,
                }),
            );
        }
        if normal {
            // Its pixels go to the buffer when it is committed.
            w.full_damage |= std::mem::take(&mut w.full_upload);
            w.damage_px.extend(w.damage.rects.iter().map(|r| (r.x as usize, r.y as usize, r.w as usize, r.h as usize)));
            w.dirty = true;
            self.hover_again(i);
        } else {
            self.wl.upload_with(w, scan, slid)?;
            if let Some(m) = w.panel.as_mut().and_then(|p| p.morph.as_mut()) {
                m.painted(Instant::now());
            }
            // The pieces of a bar move on their own (the notch grows).
            if is_dock(&w.spec.kind) && w.drag.is_none() {
                self.hover_again(i);
            }
        }
        let w = &mut self.wins[i];
        self.wl.map(w)?;
        if let (Some(a), Some(b), Some(c), Some(d)) =
            (started, layout_started, paint_started, upload_started)
        {
            let pixels: f32 = w.damage.rects.iter().map(|r| r.w * r.h).sum();
            if frames::on() {
                let changed = if resized || normal { pixels as u64 } else { self.wl.upload_rects.iter().map(IRect::pixels).sum() };
                let (view, layout, paint, upload) = (frames::us(b - a), frames::us(c - b), frames::us(d - c), frames::us(d.elapsed()));
                frames::drawn(&w.spec.name, Drawn { kind: "view", view, layout, paint, upload, asked: pixels as u64, changed, size: (w.geom.w, w.geom.h) });
            }
            if timings() {
                eprintln!("render {} view_hash_us={} layout_damage_us={} paint_us={} upload_us={} rects={} pixels={}/{}",
                    w.spec.name,(b-a).as_micros(),(c-b).as_micros(),(d-c).as_micros(),d.elapsed().as_micros(),
                    w.damage.rects.len(),pixels as u64,w.geom.w as u64*w.geom.h as u64);
            }
        }
        Ok(())
    }

    /// Go on with the new colors of a window (`Win::painted`), until this turn
    /// that began at `since` has done its part.
    fn paint_on(&mut self, i: usize, since: Instant) -> R<()> {
        // (What is on a panel is all over the same: another one is looked at once it is there.)
        self.cx.on = self.wins[i].over.clone().or_else(|| self.wl.on(&self.wins[i]));
        // One each turn at the least.
        let until = self.until().max(since + if self.starved { PAINTS } else { LITTLE });
        // Others are on their way already, and this one goes after them.
        let moves = self.went.is_some();
        let w = &mut self.wins[i];
        // What moves stands still meanwhile: all of it in one.
        let until = if w.came_on && w.waits() { since + PAINTS * 4 } else { until };
        let (Some((mut y, mut x)), Some(tree), Some(node), Some(canvas)) = (w.painted.take(), &w.tree, &w.node, &mut w.canvas) else { return Ok(()) };
        self.cx.scale = w.scale;
        let began = Instant::now();
        let (wide, tall) = (canvas.width(), canvas.height());
        // The wallpaper of the new theme may come half way: what was painted over the one of
        // before would stay in its inks, and nobody would look at it again. (Something that
        // moves behind it brings one after another: it has to end.)
        let behind = self.cx.on.as_ref().map_or(0, |on| on.behind.id);
        if (y, x) == (0, 0) {
            // (Its last ones may be of nothing, and the first are of what has most in it.)
            w.wide = w.wide.min(WIDE);
            w.painted_on = (behind, 0);
        } else if w.painted_on.0 != behind && w.painted_on.1 < 4 {
            (y, x, w.painted_on) = (0, 0, (behind, w.painted_on.1 + 1));
        }
        w.vs.inks.get_mut().at_once = true;
        // What the last piece took: one that would not fit is for the next turn.
        let mut last = Duration::ZERO;
        // What is still covered doesn't wait for its pictures.
        let covered = w.recolor.is_none() && w.panel.as_ref().is_some_and(|p| p.covered(since));
        self.cx.images.lazy = covered || w.recolor.is_none() && w.panel.is_some() && self.cx.images.waiting();
        while y < tall {
            let t = Instant::now();
            if t + last > until {
                w.painted = Some((y, x));
                w.vs.inks.get_mut().at_once = false;
                self.cx.images.lazy = false;
                step_time("paint(part)", &w.spec.name, began);
                return Ok(());
            }
            if let Some(r) = w.recolor.as_mut().filter(|_| (y, x) == (0, 0)) {
                let (to, scale) = (worn(), w.scale.surface());
                // Between two inks of the same light what is chosen may turn, and what was.
                let turns = (self.worn.0, !self.worn.1) == to || !to.0 && self.worn == to && self.dress != crate::theme::palette();
                // (What is written in one that moves is somewhere else in the next frame.)
                let turns = turns && !w.came_on;
                let now = || match (&w.panel, &self.cx.on) {
                    (Some(_), Some(on)) => recolor::Under::Glass(on.behind.clone()),
                    (Some(p), None) => p.under(false),
                    (None, _) => recolor::Under::Nothing,
                };
                r.paints(w.geom, turns.then(|| recolor::Reads { scale, rgba: (self.wl.rgba, true), now: now(), ..Default::default() }));
            }
            let rows = BAND.min(tall - y);
            // (What would be left is not a piece of its own.)
            let cols = if x + w.wide + WIDER > wide { wide - x } else { w.wide };
            let mut part = Pixmap::new(cols, rows).ok_or("canvas")?;
            Painter::new(&mut self.cx, &w.vs).paint_region(tree, node, &mut part, w.origin.0 + x as f32, w.origin.1 + y as f32);
            let row = |y: u32| y as usize * wide as usize * 4;
            for (i, from) in part.data().chunks_exact(cols as usize * 4).enumerate() {
                let at = row(y + i as u32) + x as usize * 4;
                canvas.data_mut()[at..at + from.len()].copy_from_slice(from);
            }
            last = t.elapsed();
            let fits = (cols as f32 * PIECE.as_secs_f32() / last.as_secs_f32().max(1e-6)) as u32;
            w.wide = (fits / WIDER * WIDER).clamp(2 * WIDER, 2 * cols.max(WIDER));
            x += cols;
            if x < wide {
                continue;
            }
            if let Some(r) = &mut w.recolor {
                r.painted(&canvas.data()[row(y)..row(y + rows)], y + rows >= tall);
            }
            (x, y) = (0, y + rows);
        }
        w.vs.inks.get_mut().at_once = false;
        self.cx.images.lazy = false;
        // All of it goes to the window's own picture now, that is as much as two pieces.
        if moves && !last.is_zero() && Instant::now() + PIECE > until {
            w.painted = Some((tall, 0));
            step_time("paint(part)", &w.spec.name, began);
            return Ok(());
        }
        (w.over, w.was_at) = (None, None);
        Self::looked(w, self.cx.on.as_ref(), true);
        if covered && w.content.is_some() {
            w.looks = Some(Instant::now());
        }
        self.fresh |= covered;
        self.cx.end_frame();
        w.full_upload = true;
        self.wl.upload(w, None)?;
        if let Some(m) = w.panel.as_mut().and_then(|p| p.morph.as_mut()) {
            m.painted(Instant::now());
        }
        step_time("paint(last)", &w.spec.name, began);
        if is_dock(&self.wins[i].spec.kind) && self.wins[i].drag.is_none() {
            self.hover_again(i);
        }
        self.wl.map(&mut self.wins[i])
    }

    /// A list came to rest and is painted: another row may be under the
    /// pointer.
    fn rested(w: &Win<A::Msg>) -> bool {
        w.vs.moving.settled() && !w.need_paint && !w.need_view && w.anim.is_none()
    }
    fn hover_rested(&mut self) {
        for i in 0..self.wins.len() {
            if Self::rested(&self.wins[i]) {
                self.wins[i].vs.moving.saw();
                self.hover_again(i);
            }
            let w = &mut self.wins[i];
            if w.pointed && !w.arrives() && !w.need_paint && !w.need_view && w.anim.is_none() && w.painted.is_none() {
                w.pointed = false;
                self.hover_again(i);
            }
        }
    }

    /// What is there of window `i`. One that is not laid out yet (`Win::unlaid`): what was.
    fn under(&self, i: usize, px: f32, py: f32) -> Option<Path> {
        let w = &self.wins[i];
        match &w.node {
            None if w.opens.is_some() => w.vs.hover.clone(),
            node => node.as_ref().and_then(|n| hit_test(n, px, py)),
        }
    }

    /// Something is about to move, and what it goes with takes some turns to paint: the screen is
    /// told meanwhile, with a pixel of a bar that is the one that was there.
    fn wakes(&mut self) {
        if !crate::session::is_hyprland() || self.wl.sent.get().elapsed() < ASLEEP {
            return;
        }
        let opens = |w: &&Win<A::Msg>| w.comes() || self.transitions.contains_key(&w.spec.name);
        let Some(out) = self.wins.iter().chain(&self.closing).find(opens).map(|w| w.out) else { return };
        let bar = |w: &&Win<A::Msg>| w.out == out && is_dock(&w.spec.kind) && w.mapped && w.panel.is_none();
        let Some(s) = self.wins.iter().filter(bar).find_map(|w| w.surf.as_ref().filter(|s| s.configured && !s.frame_pending)) else { return };
        s.wl.damage_buffer(0, 0, 1, 1);
        s.commit_state();
        self.wl.sent.set(Instant::now());
        let _ = self.wl.flush();
    }

    /// The pointer is over that of window `i`.
    fn point(&mut self, i: usize, hit: Option<Path>) {
        let w = &mut self.wins[i];
        w.pointed = w.arrives();
        if !w.pointed {
            return self.set_hover(i, hit);
        }
        let was = w.told.take().unwrap_or_else(|| w.vs.hover.clone());
        if let Some(tree) = &w.tree {
            self.msgs.extend(super::layout::pointed(tree, was.as_deref(), hit.as_deref()));
        }
        w.told = Some(hit);
    }

    /// What is under a still pointer once the content changed.
    fn hover_again(&mut self, i: usize) {
        if let Some((_, px, py)) = self.pointer_win().filter(|p| p.0 == i) {
            let hit = self.under(i, px, py);
            self.lights(i, hit, false);
            self.update_cursor(i);
        }
    }

    /// What the app measures in `f` stays for its views and their layout.
    fn with_words(&mut self, f: impl FnOnce(&mut Self)) {
        super::lend_words(&mut self.cx.text, true);
        f(self);
        super::lend_words(&mut self.cx.text, false);
    }

    fn process_msgs(&mut self) {
        while !self.msgs.is_empty() {
            let msgs = std::mem::take(&mut self.msgs);
            for m in msgs {
                let only = self.app.only(&m);
                let fx = self.app.update(m);
                // What stays in a window is no news for the others.
                match only.filter(|_| fx.is_empty()) {
                    // Nor for it: what its view gets out of the rest is as it was.
                    Some(name) => {
                        for w in self.wins.iter_mut().filter(|w| w.spec.name == name) {
                            // Asked, it is on its way: the next frame takes it there.
                            if w.anim.is_none() && !w.stirred && !w.waits() && self.app.glided(name).is_some() {
                                w.need_part |= !self.app.animating(name);
                                continue;
                            }
                            w.ticked |= !w.stirred && !w.need_view;
                            w.stirred = true;
                        }
                    }
                    None => self.mark_all_views(),
                }
                self.effects(fx);
            }
        }
    }

    /// Paint again with the pictures that arrived.
    fn take_pictures(&mut self) {
        if !self.cx.images.arrived() {
            return;
        }
        for w in self.wins.iter_mut().filter(|w| w.panel.is_some() && w.making.is_none()) {
            w.damage = Default::default();
            w.last_hash = None;
            w.need_paint = true;
        }
    }

    fn process_bus(&mut self) {
        self.take_pasted();
        for item in crate::bus::drain() {
            match item {
                crate::bus::Inbound::Topic(t, v) => {
                    step_note(format_args!("topic={t}"));
                    for name in self.app.on_topic(t, &v) {
                        for w in self.wins.iter_mut().filter(|w| w.spec.name == name) {
                            w.stirred = true;
                            w.ticked = false;
                        }
                    }
                }
                crate::bus::Inbound::Alive => crate::services::gnome::send("vivo", serde_json::json!({})),
                crate::bus::Inbound::Command(args, at, reply) => {
                    // A shortcut or a script: popups open where the pointer
                    // was when it came, else where the focus is.
                    self.click_out = None;
                    self.leave_other_output(at.as_deref());
                    let (res, fx) = self.app.on_command(&args);
                    let _ = reply.send(res);
                    self.effects(fx);
                    if at.is_some() && self.windows_changed {
                        // Open its windows now, with its output, before the
                        // next command (maybe on another monitor) is taken.
                        self.cmd_out = at;
                        if let Err(e) = self.sync_windows() {
                            // The main loop tries again and reports it.
                            eprintln!("nosbar: windows: {e}");
                            self.windows_changed = true;
                        }
                        self.cmd_out = None;
                    }
                    self.mark_all_views();
                }
            }
        }
        let fx = self.app.take_effects();
        self.effects(fx);
    }

    fn fire_timers(&mut self) {
        if self.rest_at.is_some_and(|t| t <= Instant::now()) {
            self.rest_at = None;
            self.cx.rest();
        }
        let now = Instant::now();
        let due: Vec<&'static str> = self
            .timers
            .iter()
            .filter(|(_, t)| *t <= now)
            .map(|(id, _)| *id)
            .collect();
        if due.is_empty() {
            return;
        }
        self.timers.retain(|(_, t)| *t > now);
        for id in due {
            let fx = self.app.on_timer(id);
            self.effects(fx);
        }
        self.mark_all_views();
    }

    fn next_deadline(&self) -> Option<Instant> {
        self.timers
            .iter()
            .map(|(_, t)| *t)
            .chain(self.next_blink)
            .chain(self.fields.next_scroll)
            .chain(self.wins.iter().filter_map(|w| w.seen))
            .chain(self.wins.iter().filter_map(|w| w.looks))
            .chain(self.wins.iter().filter_map(|w| w.kept.as_ref().map(|k| k.2)))
            .chain(self.wins.iter().filter_map(|w| w.vs.moving.deadline()))
            .chain(self.wins.iter().any(|w| Self::rested(w) || !w.waits() && w.painted.is_some()).then(Instant::now))
            .chain((self.joins || self.again || self.later.is_some()).then(Instant::now))
            .chain(self.starts)
            .chain(recolor::has_after().then(Instant::now))
            .chain(self.wins.iter().any(|w| w.opens.is_some()).then(Instant::now))
            .chain(self.regrab.map(|(_, t)| t))
            .chain(self.focus_lost.map(|(_, t)| t))
            .chain(self.repeat.map(|(_, _, t)| t))
            .chain(self.tooltip.deadline)
            .chain(self.frame_deadline())
            .chain(self.rest_at)
            .chain(self.wins.iter().chain(&self.closing).filter_map(|w| w.recolor.as_ref()?.deadline()))
            .chain(self.wins.iter().any(Win::waits).then(|| match () {
                _ if self.wins.iter().any(|w| self.to_paint(w)) => self.between(),
                _ if self.unpainted() => self.sees,
                _ if self.lacks => self.between(),
                _ => self.half_blind().or_else(|| self.reading()).or(self.held),
            }.unwrap_or_else(Instant::now)))
            .chain(self.wins.iter().filter_map(|w| Some((w, w.making.as_ref()?))).map(|(w, m)| match () {
                _ if self.cx.images.waiting() => m.since + DECODES,
                _ if w.anim.is_none() && w.panel.is_none() && self.wl.on(w).is_some_and(|on| on.behind.soon && on.behind.veil.is_some()) => m.since + LOOKS,
                _ => m.since,
            }))
            .chain(self.wins.iter().chain(&self.closing).filter_map(|w| w.panel.as_ref()?.deadline()))
            .chain(self.wins.iter().filter(|w| self.shows(w).is_some()).map(|_| self.gap()))
            .min()
    }

    fn blink(&mut self) {
        let now = Instant::now();
        let any_focus = self
            .wins
            .iter()
            .any(|w| w.vs.focus.is_some() && w.has_focus);
        if !any_focus {
            self.next_blink = None;
            self.blinks = 0;
            return;
        }
        match self.next_blink {
            Some(t) if now >= t => {
                self.blinks += 1;
                let rests = self.blinks >= STILL_AFTER;
                // A window in a transition keeps its caret as it is until
                // the transition ends: a blink would take the whole view
                // into the transition again for one caret.
                for w in self
                    .wins
                    .iter_mut()
                    .filter(|w| w.vs.focus.is_some() && w.has_focus && w.anim.is_none() && w.making.is_none())
                {
                    w.reuse_layout = !w.need_paint && !w.need_view;
                    w.vs.blink_on = rests || !w.vs.blink_on;
                    w.need_paint = true;
                }
                self.next_blink = (!rests).then(|| now + BLINK);
            }
            None if self.blinks < STILL_AFTER => self.next_blink = Some(now + BLINK),
            _ => {}
        }
    }
}

pub fn run<A: App>(app: A) -> R<()> {
    let (wl, queue) = Wl::connect_ui()?;
    let (wake_r, wake_w) = wake_pipe()?;
    crate::bus::set_wake_fd(wake_w);
    let output = wl.output;
    let mut en = Engine {
        app,
        wl,
        queue,
        cx: Ctx { scale: super::scale::global(), ..Ctx::default() },
        kb: Keyboard::new(),
        wins: Vec::new(),
        cached: Vec::new(),
        msgs: Vec::new(),
        windows_changed: false,
        glass: glass::news(),
        worn: worn(),
        dress: crate::theme::palette(),
        went: None,
        asked: Instant::now(),
        starts: None,
        beat: None,
        fed: false,
        starved: false,
        wore: crate::theme::Wore::now(),
        held: None,
        told: false,
        came: false,
        ready: None,
        lacks: false,
        moment: None,
        sees: None,
        stands: false,
        walled: None,
        began: Instant::now(),
        commits: Duration::ZERO,
        joins: false,
        quit: false,
        next_blink: None,
        blinks: 0,
        fields: Fields::default(),
        timers: Vec::new(),
        regrab: None,
        focus_lost: None,
        hovered_window: None,
        tooltip: super::tooltip::Hover::default(),
        tooltip_left: None,
        tooltip_win: None,
        tooltip_cached: None,
        transitions: Default::default(),
        closing: Vec::new(),
        rest_at: None,
        spots: Vec::new(),
        later: None,
        again: false,
        fresh: false,
        settled: None,
        next_frame: None,
        awaiting: false,
        clock: std::env::var_os("NOSBAR_FPS").map(|_| FrameClock::from_env()),
        dozing: false,
        ptr: None,
        ptr_pos: (0.0, 0.0),
        press_acted: false,
        pointer_out: output,
        click_out: None,
        cmd_out: None,
        kb_focus: None,
        kb_surface: None,
        repeat_info: (25, 600),
        repeat: None,
    };
    en.wl.watch_data();
    en.sync_windows()?;
    wl::shell::listen();
    recolor::comes_back(true);
    let (mut skipped, mut held) = (false, false);
    loop {
        let turn = Instant::now();
        let p0 = turn;
        en.queue.dispatch_pending(&mut en.wl).map_err(e)?;
        let mut events = std::mem::take(&mut en.wl.events).into_iter().peekable();
        while let Some(ev) = events.next() {
            if trace() {
                // Never the key codes: they would log what is typed (passwords).
                match &ev {
                    Ev::Key { pressed, .. } => eprintln!("wl event Key {{ pressed: {pressed} }}"),
                    _ => eprintln!("wl event {ev:?}"),
                }
            }
            if timings() || frames::on() {
                let kind = match &ev {
                    Ev::PointerMotion { .. } => "motion",
                    Ev::Button { pressed: true, .. } => "press",
                    Ev::Button { .. } => "release",
                    Ev::PointerEnter { .. } => "enter",
                    Ev::PointerLeave { .. } => "leave",
                    Ev::Key { pressed: true, .. } => "key",
                    Ev::Key { .. } => "keyup",
                    _ => "other",
                };
                step_note(format_args!("input={kind}"));
            }
            if crate::session::is_hyprland() && slips(&ev, events.peek()) {
                en.slipped();
            }
            en.event(ev);
        }
        step_time("events", "-", p0);
        let p0 = Instant::now();
        en.take_pictures();
        en.with_words(Engine::process_bus);
        for say in wl::shell::drain() {
            en.shell_said(say);
        }
        en.deliver_data();
        step_time("bus", "-", p0);
        let p0 = Instant::now();
        en.with_words(Engine::fire_timers);
        en.try_regrab();
        en.close_unfocused();
        en.key_repeat();
        step_time("timers", "-", p0);
        let p0 = Instant::now();
        en.with_words(Engine::process_msgs);
        step_time("msgs", "-", p0);
        if en.quit {
            break;
        }
        if en.windows_changed {
            let mut synced = Ok(());
            en.with_words(|en| synced = en.sync_windows());
            synced?;
        }
        en.wakes();
        en.enough();
        en.share_rooms();
        en.see_through();
        en.look_again();
        en.joins = false;
        en.blink();
        en.scroll_held();
        en.end_presses();
        en.hover_rested();
        let now = Instant::now();
        en.let_go(|w| w.vs.moving.deadline().is_some_and(|t| t <= now));
        en.wins.iter_mut().for_each(|w| drop(w.kept.take_if(|k| k.2 <= now)));
        let frame_start = Instant::now();
        en.began = frame_start;
        let due = en.tick();
        if due.is_some() {
            en.present_due();
        }
        en.move_to_theirs();
        if en.wins.iter().chain(&en.closing).any(|w| w.panel_moving(frame_start) && w.panel.as_ref().is_some_and(|p| p.hangs(None).is_some())) {
            en.join_glass(Some(frame_start));
            en.moment = Some(frame_start);
        }
        // What opens goes before the rest; and of the ones that wait for their new colors the small
        // ones, that are there sooner and set off (`Engine::some_go`). All of them are laid out
        // before: that is one piece, and too long a one between two frames.
        let mut order: Vec<usize> = (0..en.wins.len()).collect();
        // (Also the turn that ends it: its first frame goes out before.)
        let opened = en.wins.iter().any(|w| w.comes() || w.opening()) || !en.transitions.is_empty();
        order.sort_by_key(|&i| {
            let w = &en.wins[i];
            let big = u64::from(w.geom.w) * u64::from(w.geom.h);
            // (What moves stands still until it is painted, and they all wait for it.)
            (w.mapped && !w.opening() && !en.transitions.contains_key(&w.spec.name), w.waits().then_some((!w.came_on, !w.need_view, big)))
        });
        let put_off = en.later.take();
        // What something that opens is asked with (the services it wakes) had this turn.
        skipped = !skipped && due.is_none() && frame_start.duration_since(turn) > NEWS && (!en.transitions.is_empty() || en.wins.iter().any(Win::comes));
        en.again = skipped;
        if skipped {
            order.clear();
        }
        // One of them each turn, whatever the rest took.
        let (mut colored, mut half, came) = (false, false, std::mem::take(&mut en.came));
        // One that goes on as it was had its frame in this turn: the others have the next one. And once
        // it is painted it stands still until they set off, that is what this turn is for.
        let mut went = en.wins.iter().any(|w| w.came_on && w.waits() && !en.to_paint(w));
        en.sees_soon();
        for i in order {
            let w = &en.wins[i];
            let alone = (w.need_view || w.stirred || w.need_part) && w.anim.is_none();
            // (And one after another: by halves they would all be there at the end.)
            if w.waits() && (came || went || half || !en.to_paint(w) || en.between().is_some()) {
                continue;
            }
            // (What it was told was as much as a turn has.)
            if came && w.stays.is_some() {
                continue;
            }
            // The new colors wait for their turn, and nobody sees it. (With what its last view took:
            // each news after the order views all of them, and Ajustes, that is the longest, began
            // where a turn ends.)
            if w.waits() && std::mem::replace(&mut colored, true) && Instant::now() + w.viewing > en.until() {
                continue;
            }
            // Something opens and it took the turn: what shows and only may have changed (a bar
            // after any message) is viewed in one that has time.
            if w.mapped && w.need_view && !w.opening() && !en.transitions.contains_key(&w.spec.name) && w.anim.is_none() && !w.waits() && put_off.is_none_or(|t| t.elapsed() < PUT_OFF) && (held || Instant::now() > en.until() && opened) {
                en.later = put_off.or(en.later).or(Some(Instant::now()));
                continue;
            }
            let started = Instant::now();
            let due_now = due.is_some();
            let done = match en.wins[i].stays.as_ref().map(|s| s.wore) {
                Some(wore) => wore.on(|| en.render(i)),
                None => en.render(i),
            };
            if let Err(err) = done {
                eprintln!("nosbar: render {}: {err}", en.wins[i].spec.name);
            }
            let w = &en.wins[i];
            if w.waits() {
                (en.fed, en.starved) = (true, false);
            }
            half |= w.waits() && w.painted.is_some();
            went |= w.stays.is_some() && started.elapsed() > LITTLE;
            step_time(if due_now { "render(due)" } else { "render" }, &w.spec.name, started);
            if alone && w.anim.is_none() {
                transition::view_frame(&w.spec.name, started, w.geom.w, w.geom.h);
            }
        }
        let p0 = Instant::now();
        en.truths();
        en.wake_keyboard();
        en.render_closing();
        if !skipped {
            en.transitions.clear();
        }
        en.refresh_tooltip()?;
        // What was painted last had this turn: its box, that is painted as it is handed over, has the
        // next one, before anything else.
        held = std::mem::take(&mut en.fresh) && Instant::now() > en.until();
        en.again |= held;
        if !held {
            let p1 = Instant::now();
            en.commit_all();
            // Up at once, and down little by little.
            en.commits = p1.elapsed().max(en.commits.mul_f32(0.8));
        }
        en.wore = crate::theme::Wore::now();
        en.schedule(due, frame_start);
        // A full socket: wait until it takes the rest (POLLOUT), or the
        // queued commits would only go out with the next event.
        let mut writable = false;
        if let Err(err) = en.wl.flush() {
            if !err.contains("Resource temporarily unavailable") {
                return Err(format!("wayland: {err}"));
            }
            writable = true;
        }
        if recolor::has_after() && !came && turn.elapsed() < LITTLE {
            let p1 = Instant::now();
            recolor::next_after();
            step_time("after", "-", p1);
        }
        step_time("post", "-", p0);
        en.turn_over(turn);
        // Events read while rendering wait in the queue: dispatch them first.
        let Some(guard) = en.queue.prepare_read() else {
            continue;
        };
        // (Not by whole milliseconds: the frame after one with nothing new in it came up to one late,
        // and a refresh went by without it.)
        let timeout = en.next_deadline().map(|t| {
            let left = t.saturating_duration_since(Instant::now());
            libc::timespec { tv_sec: left.as_secs() as libc::time_t, tv_nsec: left.subsec_nanos() as libc::c_long }
        });
        let mut fds = [
            libc::pollfd {
                fd: en.wl.fd(),
                events: libc::POLLIN | if writable { libc::POLLOUT } else { 0 },
                revents: 0,
            },
            libc::pollfd { fd: wake_r, events: libc::POLLIN, revents: 0 },
        ];
        // SAFETY: fds is a valid array of pollfd, and the time is a valid one or none.
        let r = unsafe { libc::ppoll(fds.as_mut_ptr(), 2, timeout.as_ref().map_or(std::ptr::null(), std::ptr::from_ref), std::ptr::null()) };
        if r < 0 {
            let err = std::io::Error::last_os_error();
            if err.kind() != std::io::ErrorKind::Interrupted {
                return Err(err.to_string());
            }
        }
        if fds[0].revents & libc::POLLIN != 0 {
            if let Err(err) = guard.read() {
                if !matches!(&err, wayland_client::backend::WaylandError::Io(io) if io.kind() == std::io::ErrorKind::WouldBlock) {
                    return Err(format!("wayland: {err}"));
                }
            }
        } else {
            drop(guard);
        }
        if fds[1].revents != 0 {
            drain_pipe(wake_r);
        }
        if fds[0].revents & (libc::POLLHUP | libc::POLLERR) != 0 {
            return Err("Wayland connection closed".into());
        }
    }
    recolor::comes_back(false);
    en.hide_tooltip();
    if let Some(w) = en.tooltip_cached.take() {
        en.wl.destroy(w);
    }
    let bar = en.wins.iter().any(|w| is_dock(&w.spec.kind));
    for w in std::mem::take(&mut en.wins).into_iter().chain(std::mem::take(&mut en.cached)) {
        en.wl.destroy(w);
    }
    // The bar may be starting again: it doesn't wait.
    if !bar {
        en.serve_clipboard();
    }
    let _ = en.wl.flush();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::element::{column, input, row, text};

    #[test]
    fn cursor_follows_what_the_pointer_is_over() {
        let tree: Element<u8> = column(vec![
            text("plain"),
            row(vec![text("label")]).on_click(1),
            row(vec![input("q", "", "", |_| 2, None)]).on_click(3),
        ]);
        assert_eq!(cursor_for(&tree, &[0]), CursorShape::Default);
        assert_eq!(cursor_for(&tree, &[]), CursorShape::Default);
        // The label inside a clickable row: the row decides.
        assert_eq!(cursor_for(&tree, &[1, 0]), CursorShape::Pointer);
        // A text field inside a clickable row: the field decides.
        assert_eq!(cursor_for(&tree, &[2, 0]), CursorShape::Text);
        assert_eq!(cursor_for(&tree, &[2]), CursorShape::Pointer);
        // A stale path (the view changed) falls back to the arrow.
        assert_eq!(cursor_for(&tree, &[7, 3]), CursorShape::Default);
    }

    /// With nothing focused Hyprland says that the button is up as the pointer leaves with it down.
    #[test]
    fn what_the_pointer_leaves_with_the_button_down_is_let_go_of() {
        let button = |pressed| Ev::Button { button: 1, pressed };
        let leave = Ev::PointerLeave { surface: ObjectId::null() };
        assert!(slips(&button(false), Some(&leave)));
        assert!(!slips(&button(true), Some(&leave)) && !slips(&button(false), None));
        assert!(!slips(&button(false), Some(&Ev::PointerMotion { x: 0.0, y: 0.0 })));
    }

    #[test]
    fn a_bar_stays_when_only_its_room_changes() {
        let bar = |name: &str, thickness, zone| WindowSpec { name: name.into(), kind: WindowKind::Dock { edge: Edge::Bottom, thickness, zone, start: 0 } };
        assert!(rezoned(&bar("dock", 72, 60), &bar("dock", 72, 0)));
        assert!(!rezoned(&bar("dock", 72, 60), &bar("dock", 72, 60)));
        assert!(!rezoned(&bar("dock", 72, 60), &bar("dock", 80, 0)));
        assert!(!rezoned(&bar("dock", 72, 60), &bar("bar_bottom", 72, 0)));
        let popup = WindowSpec { name: "dock".into(), kind: WindowKind::Dialog { rect: None } };
        assert!(!rezoned(&bar("dock", 72, 60), &popup));
    }

    #[test]
    fn press_point_is_global_and_logical() {
        assert_eq!(global_point((0, 0), 1.0, (30.0, 400.0)), (30, 400));
        // Second output at 1280,0 with scale 1.25: pixels back to logical.
        assert_eq!(global_point((1280, 0), 1.25, (50.0, 500.0)), (1320, 400));
        // A bar on the right edge of a 2x output.
        assert_eq!(global_point((2560, 0), 2.0, (1860.0, 100.0)), (2560 + 930, 50));
    }
}
