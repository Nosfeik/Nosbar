//! Declarative UI description. Views build a tree of `Element<M>` every time
//! their state changes; the engine lays it out, paints it and maps input back
//! to messages. Everything here is plain data: no X11, no drawing.
//!
//! CONTRACT shared by the engine (ui/*) and the views (views/*). Changing a
//! public signature here breaks the other side: add, don't rename.

use std::path::PathBuf;
use std::sync::Arc;

use super::icon_motion::{News, Tells};
pub use super::textarea::{AreaColors, AreaRef};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub struct Color {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

impl Color {
    pub const TRANSPARENT: Color = Color::rgba(0, 0, 0, 0);

    pub const fn rgb(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b, a: 255 }
    }
    pub const fn rgba(r: u8, g: u8, b: u8, a: u8) -> Self {
        Self { r, g, b, a }
    }
    /// `0xRRGGBB`
    pub const fn hex(v: u32) -> Self {
        Self::rgb((v >> 16) as u8, (v >> 8) as u8, v as u8)
    }
    /// SCSS `transparentize(c, amount)`: alpha *= (1 - amount)
    pub fn transparentize(self, amount: f32) -> Self {
        let a = (self.a as f32 * (1.0 - amount)).round().clamp(0.0, 255.0) as u8;
        Self { a, ..self }
    }
    /// SCSS `rgba(c, alpha)`
    pub fn alpha(self, alpha: f32) -> Self {
        Self { a: (alpha.clamp(0.0, 1.0) * 255.0).round() as u8, ..self }
    }
    /// SCSS `mix(self, other, weight)` where weight is the share of `self`. Of two that
    /// let through different amounts, each says as much of the color as there is of it;
    /// one that is not there at all still says which color it goes to.
    pub fn mix(self, other: Color, weight: f32) -> Self {
        let w = weight.clamp(0.0, 1.0);
        let m = |a: u8, b: u8| (a as f32 * w + b as f32 * (1.0 - w)).round() as u8;
        let a = m(self.a, other.a);
        if self.a == other.a || self.a == 0 || other.a == 0 {
            return Self { r: m(self.r, other.r), g: m(self.g, other.g), b: m(self.b, other.b), a };
        }
        let (one, two) = (f32::from(self.a) * w, f32::from(other.a) * (1.0 - w));
        let m = |a: u8, b: u8| ((f32::from(a) * one + f32::from(b) * two) / (one + two)).round() as u8;
        Self { r: m(self.r, other.r), g: m(self.g, other.g), b: m(self.b, other.b), a }
    }
}

/// What a box is made of (`ui::glass`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Made {
    /// Its color.
    #[default]
    Ink,
    /// A pane: it shows what is behind the window, and its color only where
    /// nobody knows what that is. Never on another one.
    Glass,
    /// A card: a hollow in the pane it is on. Its color is a veil.
    Well,
    /// What is on: its color, all of it.
    Gel,
    /// A control (`glass::piece`): a veil, or its color as far as it has gone (`Fill::drop`).
    Drop,
    /// The chosen one of some that are in one box: a veil with a hair of light on its edge.
    Pill,
    /// The same of what has no box at rest, a row: how much of it is there.
    Film,
    /// What is written in, the track of a slider: a veil that does not answer to the pointer.
    Groove,
    /// A control that can't be used: half of a veil.
    Frost,
}

/// A color, and what is made of it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Fill {
    pub color: Color,
    pub made: Made,
    /// How wide the rim of a pane is, logical px. Of a drop, how much of its dye is there, and of
    /// a film how much of it: 0..=1.
    pub rim: f32,
}
impl From<Color> for Fill {
    fn from(color: Color) -> Self {
        Self { color, made: Made::Ink, rim: 0.0 }
    }
}
impl Fill {
    /// A pane, and what it is where there is no glass.
    pub const fn glass(color: Color) -> Self {
        Self { color, made: Made::Glass, rim: 24.0 }
    }
    /// One under 40 tall that floats (a tooltip).
    pub const fn thin(color: Color) -> Self {
        Self { color, made: Made::Glass, rim: 14.0 }
    }
    pub const fn well(veil: Color) -> Self {
        Self { color: veil, made: Made::Well, rim: 0.0 }
    }
    pub const fn gel(color: Color) -> Self {
        Self { color, made: Made::Gel, rim: 0.0 }
    }
    /// `spread` (0..=1) of its dye is there, from where it was pressed. An opaque one goes all
    /// through; one with an alpha is only that much of it. With none it is clear.
    pub const fn drop(dye: Color, spread: f32) -> Self {
        Self { color: dye, made: Made::Drop, rim: spread }
    }
    pub const fn pill(veil: Color) -> Self {
        Self { color: veil, made: Made::Pill, rim: 0.0 }
    }
    pub const fn film(dye: Color, there: f32) -> Self {
        Self { color: dye, made: Made::Film, rim: there }
    }
    pub const fn groove(over: Color) -> Self {
        Self { color: over, made: Made::Groove, rim: 0.0 }
    }
    pub const fn frost() -> Self {
        Self { color: Color::TRANSPARENT, made: Made::Frost, rim: 0.0 }
    }
}

/// More light in the rim of a pane than it has at rest, for as long as it calls.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Glow {
    /// Over the one it has: 1.0 is twice as much.
    pub more: f32,
    /// None: the one of the room.
    pub color: Option<Color>,
}

/// Top, right, bottom, left — like CSS.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct Edges {
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
    pub left: f32,
}

impl Edges {
    pub const ZERO: Edges = Edges { top: 0.0, right: 0.0, bottom: 0.0, left: 0.0 };
    pub const fn all(v: f32) -> Self {
        Self { top: v, right: v, bottom: v, left: v }
    }
    /// CSS `padding: v h`
    pub const fn vh(v: f32, h: f32) -> Self {
        Self { top: v, right: h, bottom: v, left: h }
    }
    pub const fn trbl(top: f32, right: f32, bottom: f32, left: f32) -> Self {
        Self { top, right, bottom, left }
    }
}

/// Per-corner radius: top-left, top-right, bottom-right, bottom-left.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct Radius {
    pub tl: f32,
    pub tr: f32,
    pub br: f32,
    pub bl: f32,
}

impl Radius {
    pub const fn all(v: f32) -> Self {
        Self { tl: v, tr: v, br: v, bl: v }
    }
    /// The one of its round corners, when they are all alike.
    pub fn most(self) -> f32 {
        self.tl.max(self.tr).max(self.br).max(self.bl)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shadow {
    pub x: f32,
    pub y: f32,
    pub blur: f32,
    pub spread: f32,
    pub color: Color,
    pub inset: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Align {
    #[default]
    Start,
    Center,
    End,
    /// Take all the space on that axis.
    Fill,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Direction {
    #[default]
    Row,
    Column,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum FontWeight {
    #[default]
    Normal,
    Bold,
    /// 500 (Ubuntu Medium).
    Medium,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Font {
    /// 'Ubuntu Nerd Font'
    #[default]
    Sans,
    /// 'Mononoki Nerd Font'
    Mono,
    /// 'Phosphor-Bold': the line icons Ambxst uses, in the weight that matches
    /// the bar's bold text.
    Icons,
    /// 'Ubuntu Nerd Font' in every style: Nerd Font glyphs that look the
    /// same under pildora (the workspace indicators).
    Nerd,
    /// 'Roboto Condensed': the notch and its bar.
    Condensed,
    /// 'Phosphor-Bold' in every style: the icons of the notch.
    Phosphor,
    /// 一 to 十 (`text::NUMERALS`).
    Numerals,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Ellipsize {
    #[default]
    None,
    End,
    Middle,
    /// Wrapped text cut at its second or its third line with "…".
    EndSecondLine,
    EndThirdLine,
}

/// Visual style of one element. Mirrors the subset of GTK CSS Aylur's SCSS
/// uses. Size fields are logical pixels; the engine converts to device pixels.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Style {
    pub background: Option<Color>,
    /// What that is, when it is more than its color (`Style::fill`).
    pub made: Made,
    /// The rim of a pane of glass, inside of its outline.
    pub rim: f32,
    /// A pane that floats over the page of its own window: it shows what is painted there, and
    /// not what is behind the window, that would be a hole in the page.
    pub on_page: bool,
    /// The light in it, if it is not the one of a pane at rest.
    pub lit: Option<Glow>,
    /// How far out of its box, that is on whole pixels, the outline of a pane that hangs is: at each
    /// side along its edge, and at its free end. One that goes slower than a pixel each frame moves
    /// at each of them all the same, and what is in it stays on whole pixels.
    pub past: (f32, f32),
    pub border_width: f32,
    /// Optional per-side widths; None uses border_width on every side.
    pub border_sides: Option<Edges>,
    pub border_color: Option<Color>,
    pub radius: Radius,
    /// A box that hangs from the top edge: concave corners of this radius
    /// join it there, outside its width (its bottom ones follow `radius`).
    pub joint: f32,
    /// A hanging box around a corner of the screen: it goes on past that
    /// side of it, which has no joint and no round corner to show.
    pub hug: Option<super::Side>,
    pub shadows: Vec<Shadow>,
    pub padding: Edges,
    pub margin: Edges,
    pub min_width: Option<f32>,
    pub min_height: Option<f32>,
    /// Hard size; overrides min/content size on that axis.
    pub width: Option<f32>,
    pub height: Option<f32>,
    pub max_width: Option<f32>,
    pub max_height: Option<f32>,
    pub opacity: f32,
    // text, inherited by descendants when None
    pub color: Option<Color>,
    /// `color` is what it says, without the light theme's contrast
    /// correction: what is under it changes along with it, and halfway to a
    /// pale ink it would go dark until the end.
    pub raw_color: bool,
    pub font: Option<Font>,
    pub font_size: Option<f32>,
    pub font_weight: Option<FontWeight>,
    pub text_shadow: Option<Shadow>,
    /// CSS `background-position` for Image elements, as fractions:
    /// (0,0) = left top, (1,1) = right bottom. None = center.
    pub image_position: Option<(f32, f32)>,
    /// A level painted over `background`, like CSS `linear-gradient(to
    /// right, color v, transparent v)`: `color` from the left edge to the
    /// fraction `v` (0..=1) of the width, inside the same rounded box.
    pub meter: Option<(f32, Color)>,
}

impl Style {
    pub fn borders(&self) -> Edges {
        self.border_sides.unwrap_or(Edges::all(self.border_width))
    }

    /// Its background, of whatever the theme has it made (`kit::surface()`).
    pub fn fill(&mut self, with: impl Into<Fill>) {
        let Fill { color, made, rim } = with.into();
        (self.background, self.made, self.rim) = (Some(color), made, rim);
    }

    pub fn new() -> Self {
        Self { opacity: 1.0, ..Default::default() }
    }
}

/// Stable identity for engine-side state (scroll offset, text cursor, hover
/// tracking) across rebuilds of the tree.
pub type Key = Arc<str>;

pub type MsgFn<M, T> = Arc<dyn Fn(T) -> M + Send + Sync>;

/// Where the glass of a canvas that magnifies is, in one so big, px.
pub type LensFn = Arc<dyn Fn(f32, f32) -> super::glass::piece::Glide + Send + Sync>;

/// Paints a `Canvas`: gets the content box size in device pixels and returns
/// that many premultiplied RGBA pixels (None = nothing to show).
pub type CanvasFn = Arc<dyn Fn(u32, u32) -> Option<tiny_skia::Pixmap> + Send + Sync>;

/// Raw pointer input over an element with `on_pointer` (an image editor's
/// canvas). Coordinates are device pixels from the content box's top-left
/// (the same units a `Canvas` draws in), `w`/`h` the content box size.
/// While a button is held the element keeps getting `Move`/`Up`, also
/// outside of it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pointer {
    pub phase: PointerPhase,
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    /// X button of `Down`/`Up` (1 left, 2 middle, 3 right); 0 otherwise.
    pub button: u8,
    /// Core modifier state (Shift = 1, Control = 4, Mod1 = 8).
    pub mods: u16,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PointerPhase {
    Down,
    Move,
    Up,
    Scroll(ScrollDir),
    /// Two fingers on a touchpad: the content moves by this many pixels
    /// (Wayland normal windows; elsewhere it comes as `Scroll`).
    Pan(f32, f32),
    /// A pinch: the size changes by this factor.
    Pinch(f32),
    /// The pointer left the element with no button held.
    Leave,
}

impl Pointer {
    pub const SHIFT: u16 = 1;
    pub const CONTROL: u16 = 4;
    pub fn shift(&self) -> bool {
        self.mods & Self::SHIFT != 0
    }
    pub fn control(&self) -> bool {
        self.mods & Self::CONTROL != 0
    }
}

/// Pointer shape an element asks for (`Element::cursor`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cursor {
    Default,
    Pointer,
    Text,
    Crosshair,
    Move,
    Grab,
    Grabbing,
    /// Resizing: up-down, left-right, and the diagonals `\` and `/`.
    Ns,
    Ew,
    Nwse,
    Nesw,
}

/// Repaints `[x, y, w, h]` (device pixels) of a `Canvas` of the given size.
pub type PartFn = Arc<dyn Fn((u32, u32), [u32; 4]) -> Option<tiny_skia::Pixmap> + Send + Sync>;

/// A `Canvas` that is opaque and paints only the pieces that changed
/// (`Element::live`), without a copy of the whole picture in between.
#[derive(Clone)]
pub struct Live {
    /// The generation `changed` is relative to.
    pub from: u64,
    /// `[x0, y0, x1, y1]` in device pixels; None = all of it.
    pub changed: Option<[f32; 4]>,
    pub draw: PartFn,
}

/// Left-button drag over an element with `on_drag` (monitor arrangement).
/// `x`/`y` are fractions of the element's content box (may go outside 0..1).
/// The handler of the press gets all of it, whatever the view becomes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Drag {
    pub phase: DragPhase,
    pub x: f32,
    pub y: f32,
    /// The pointer in the window's layout, logical: also right while the
    /// element moves.
    pub at: (f32, f32),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DragPhase {
    Start,
    Move,
    End,
}

/// Text shown by an Input: one bullet per character when masked.
pub fn shown_input(value: &str, masked: bool) -> std::borrow::Cow<'_, str> {
    if masked {
        std::borrow::Cow::Owned("\u{2022}".repeat(value.chars().count()))
    } else {
        std::borrow::Cow::Borrowed(value)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScrollDir {
    Up,
    Down,
}

/// A key going down or up in a window that holds the keyboard, as the
/// window manager would have seen it (`App::on_shortcut`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ShortcutKey {
    /// Keysym on the first level of the key.
    pub sym: u32,
    pub code: u8,
    /// Core modifier state of the event.
    pub mods: u16,
    pub release: bool,
    /// A text field of the window has the focus.
    pub typing: bool,
}

/// A key about to go to the focused field or the page (`App::on_chord`).
#[derive(Clone, Copy, Debug)]
pub struct Chord<'a> {
    pub key: &'a KeyPress,
    pub sym: u32,
    /// Core modifier state of the event.
    pub mods: u16,
    /// Key of the text field with the focus.
    pub field: Option<&'a str>,
    /// Its cursor is after the last letter (true without a field).
    pub end: bool,
}

impl Chord<'_> {
    pub const F2: u32 = 0xffbf;
    pub const DELETE: u32 = 0xffff;

    /// Ctrl and this letter, with nothing else held.
    pub fn ctrl(&self, letter: char) -> bool {
        self.mods & 0x4d == 0x04 && char::from_u32(self.sym).is_some_and(|c| c.eq_ignore_ascii_case(&letter))
    }
}

/// What the app did with a `ShortcutKey`.
#[derive(Debug, PartialEq)]
pub enum ShortcutStep<E> {
    /// Not a shortcut: the window gets the key as usual.
    Ignore,
    /// Part of a shortcut that runs later (the press of a `--release`
    /// binding): the window does not get the key.
    Pending,
    /// The shortcut ran: the engine lets go of the keyboard.
    Ran(Vec<E>),
    /// The window did something of its own with it and keeps the keyboard.
    Taken(Vec<E>),
}

/// Keyboard input routed to a window (managed windows only).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum KeyPress {
    Escape,
    Enter,
    Up,
    Down,
    Left,
    Right,
    Tab,
    /// Shift+Tab (ISO_Left_Tab).
    BackTab,
    Backspace,
    PageUp,
    PageDown,
    Home,
    End,
    /// With nothing after the cursor when a text field has the focus.
    Delete,
    /// Printable text already translated by xkb.
    Char(String),
    Other,
}

pub enum Kind<M> {
    /// Flex container.
    Box {
        dir: Direction,
        spacing: f32,
        /// eww/GTK `space-evenly`: children get equal share of the main axis.
        homogeneous: bool,
        children: Vec<Element<M>>,
    },
    /// GTK centerbox: start / center / end on the main axis, center stays centered.
    CenterBox {
        dir: Direction,
        start: Option<Box<Element<M>>>,
        center: Option<Box<Element<M>>>,
        end: Option<Box<Element<M>>>,
        /// See `Element::halfway`.
        halfway: Option<f32>,
    },
    /// Children painted on top of each other (first = bottom).
    Overlay { children: Vec<Element<M>> },
    Text {
        text: String,
        ellipsize: Ellipsize,
        wrap: bool,
        /// Clockwise degrees. 90 and 270 lay the text out vertically (vertical
        /// bar labels); any other angle turns it around its center without
        /// changing its box (a spinning icon).
        angle: f32,
        /// Max characters before ellipsizing (eww `:limit-width`).
        limit_chars: Option<usize>,
    },
    /// Raster or SVG file, scaled to the element size (`cover` crop when `cover`).
    Image { path: PathBuf, cover: bool },
    /// Freedesktop icon name or absolute path, resolved by the engine.
    Icon { name: String, size: f32 },
    /// Horizontal or vertical slider 0..=1.
    Slider {
        value: f32,
        dir: Direction,
        on_change: Option<MsgFn<M, f32>>,
        track: Color,
        fill: Color,
        knob: Option<Color>,
        /// The knob is a short bar across the track, with a gap at each
        /// side of it (the notch), instead of a circle over it.
        grip: bool,
        thickness: f32,
    },
    /// Circular progress (sysprogress): `value` 0..=1, drawn as an arc starting at 12 o'clock.
    Ring {
        value: f32,
        thickness: f32,
        track: Color,
        fill: Color,
        child: Option<Box<Element<M>>>,
    },
    /// Linear progress bar 0..=1.
    Progress {
        value: f32,
        dir: Direction,
        track: Color,
        fill: Color,
        thickness: f32,
    },
    /// Single-line text entry. The engine owns cursor/selection; `value` is
    /// the source of truth and is echoed back through `on_change`.
    Input {
        key: Key,
        value: String,
        placeholder: String,
        on_change: MsgFn<M, String>,
        on_submit: Option<M>,
        autofocus: bool,
        /// Password field: drawn as bullets (`shown_input`).
        masked: bool,
    },
    /// Multi-line text field with light Markdown (`textarea`). The engine
    /// edits the shared `area`; `on_change` says its text is another one.
    TextArea { key: Key, area: AreaRef, on_change: M, colors: AreaColors, autofocus: bool },
    /// Vertical scroll viewport; offset kept by the engine under `key`.
    /// `bar` (track, thumb): a thin indicator in the right padding while
    /// there is more to scroll to (`scroll_bar`).
    Scroll { key: Key, child: Box<Element<M>>, bar: Option<[Color; 2]> },
    /// Pixels painted by the app (`CanvasFn`), sized by the layout like an
    /// empty box. The engine keeps the last picture while `gen` and the size
    /// don't change: bump `gen` whenever what `draw` paints changes.
    Canvas { gen: u64, draw: CanvasFn },
    /// Takes space, draws nothing.
    Spacer,
}

/// What the keyboard makes of a box where its parts are not one control
/// each (`views::focus`). Nothing to paint.
#[derive(Clone, Debug, PartialEq)]
pub enum Nav {
    /// A row with its label: a control that is alone in it lights all of it up.
    Row,
    /// One choice out of a few, left and right: the one without a click is
    /// the one in use.
    Pick,
    /// Less and more, at its two ends (a stepper).
    Step,
    /// The same for a piece that is moved: with Shift, as the kanban's cards.
    Carry,
    /// A slider drawn by the app, with a drag, at this value.
    Level(f32),
    /// Many of the same: Tab stops once, on the element with this key (or
    /// the first), and the arrows walk them.
    Grid(Key),
    /// A picture with a border in the accent while it is the one in use.
    Picture,
}

/// When an element is painted (`Element::shows`): the parts of a selection
/// that slides look one way at rest and another while it moves.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Shows {
    #[default]
    Always,
    /// Not while a transition plays.
    AtRest,
    /// Only while a transition plays.
    Moving,
}

pub struct Element<M> {
    pub kind: Kind<M>,
    pub style: Style,
    /// Style merged on top while the pointer is over this element
    /// (GTK `:hover`). Only fields that are Some/non-default override.
    pub hover: Option<Box<Style>>,
    /// Style merged on top while the left button is held (`:active`).
    pub pressed: Option<Box<Style>>,
    /// Its background while the pointer is over the element this many levels
    /// out of it (`Element::lifts`).
    pub lifted: Option<(u32, Color)>,
    pub halign: Align,
    pub valign: Align,
    /// Grow on the parent's main axis (GTK hexpand/vexpand).
    pub expand: bool,
    pub visible: bool,
    pub on_click: Option<M>,
    pub on_right_click: Option<M>,
    pub on_middle_click: Option<M>,
    pub on_scroll: Option<MsgFn<M, ScrollDir>>,
    pub on_hover: Option<MsgFn<M, bool>>,
    /// Left-button drag (press, motion, release) inside this element.
    pub on_drag: Option<MsgFn<M, Drag>>,
    /// Every press, motion, release and wheel step (`Pointer`). Takes
    /// precedence over the other handlers of this element and its children.
    pub on_pointer: Option<MsgFn<M, Pointer>>,
    /// Hover/press styles and events need identity; also used for tooltips later.
    pub key: Option<Key>,
    pub tooltip: Option<String>,
    /// View-transition name (the web's `view-transition-name`): during a
    /// transition the element gets its own layer and moves from its old box
    /// to its new one. See `ui::transition`.
    pub transition: Option<Key>,
    /// While it moves, the named element stays where the tree paints it
    /// instead of going over everything (`transition_under`).
    pub transition_under: bool,
    /// See the builders of the same names.
    pub transition_lens: Option<Key>,
    pub shows: Shows,
    pub clips: bool,
    pub untouched: bool,
    pub steady: bool,
    pub rows: bool,
    /// The panel the window's motion follows (`ui::shape`).
    pub shape: Option<Box<super::shape::Shape>>,
    /// Pointer shape over it (None: a hand over what takes clicks).
    pub cursor: Option<Cursor>,
    /// Part of a decorated window's title bar: dragging it moves the window.
    pub titlebar: bool,
    pub live: Option<Live>,
    pub nav: Option<Nav>,
    /// See `on_release` (None: `ui::press` says).
    pub acts: Option<super::press::Acts>,
    /// See the builder.
    pub moves: Option<&'static str>,
    pub magnifies: Option<LensFn>,
    /// See the builder.
    pub lens: Option<super::glass::lens::Has>,
    pub hints: bool,
    pub tells: Option<Tells>,
}

impl<M> Element<M> {
    pub fn new(kind: Kind<M>) -> Self {
        Self {
            kind,
            style: Style::new(),
            hover: None,
            pressed: None,
            lifted: None,
            halign: Align::Fill,
            valign: Align::Fill,
            expand: false,
            visible: true,
            on_click: None,
            on_right_click: None,
            on_middle_click: None,
            on_scroll: None,
            on_hover: None,
            on_drag: None,
            on_pointer: None,
            key: None,
            tooltip: None,
            transition: None,
            transition_under: false,
            transition_lens: None,
            shows: Shows::Always,
            clips: false,
            untouched: false,
            steady: false,
            rows: false,
            shape: None,
            cursor: None,
            titlebar: false,
            live: None,
            nav: None,
            acts: None,
            moves: None,
            magnifies: None,
            lens: None,
            hints: false,
            tells: None,
        }
    }

    /// What marks the chosen one of this overlay, or its knob, can be taken (`glass::lens`): its
    /// last child is what is seen through it, and the one before what is seen beside it. The
    /// engine moves it, and nothing is viewed again on the way.
    pub fn lens(mut self, has: super::glass::lens::Has) -> Self {
        self.lens = Some(has);
        self
    }

    /// This box is the window's panel (`ui::shape`).
    pub fn shape(mut self, s: super::shape::Shape) -> Self {
        self.shape = Some(Box::new(s));
        self
    }

    pub fn style(mut self, s: Style) -> Self {
        self.style = s;
        self
    }
    /// Edit the style in place: `.with(|s| s.padding = Edges::all(4.0))`
    pub fn with(mut self, f: impl FnOnce(&mut Style)) -> Self {
        f(&mut self.style);
        self
    }
    pub fn hover(mut self, s: Style) -> Self {
        self.hover = Some(Box::new(s));
        self
    }
    pub fn pressed(mut self, s: Style) -> Self {
        self.pressed = Some(Box::new(s));
        self
    }
    pub fn halign(mut self, a: Align) -> Self {
        self.halign = a;
        self
    }
    pub fn valign(mut self, a: Align) -> Self {
        self.valign = a;
        self
    }
    /// The center of a `center_box` halfway between the other two, not in the
    /// middle of the whole: the room left at each side of it is the same
    /// however long those are. `off`: how far from there it is for now.
    pub fn halfway(mut self, off: f32) -> Self {
        if let Kind::CenterBox { halfway, .. } = &mut self.kind {
            *halfway = Some(off);
        }
        self
    }
    pub fn expand(mut self, e: bool) -> Self {
        self.expand = e;
        self
    }
    pub fn visible(mut self, v: bool) -> Self {
        self.visible = v;
        self
    }
    pub fn on_click(mut self, m: M) -> Self {
        self.on_click = Some(m);
        self
    }
    pub fn on_right_click(mut self, m: M) -> Self {
        self.on_right_click = Some(m);
        self
    }
    pub fn on_middle_click(mut self, m: M) -> Self {
        self.on_middle_click = Some(m);
        self
    }
    /// Its clicks, and the ones of what is in it, wait until the button comes
    /// up, and can be let go of somewhere else: what cannot be undone and
    /// does not ask, or gives the pointer to somebody else. The rest act on
    /// the press, except what is dragged (`ui::press`).
    pub fn on_release(mut self) -> Self {
        self.acts = Some(super::press::Acts::Release);
        self
    }
    /// They act on the press, also inside of something that is dragged.
    pub fn on_press(mut self) -> Self {
        self.acts = Some(super::press::Acts::Press);
        self
    }
    pub fn on_scroll(mut self, f: impl Fn(ScrollDir) -> M + Send + Sync + 'static) -> Self {
        self.on_scroll = Some(Arc::new(f));
        self
    }
    /// While the pointer is over it, what is in it with the background `from`
    /// has `to` (the buttons of a row stand out of it once it lights up), below
    /// what each does under the pointer itself. Only painted: nothing is viewed
    /// again. Of what is already in it.
    pub fn lifts(mut self, from: Color, to: Color) -> Self {
        fn walk<M>(el: &mut Element<M>, deep: u32, from: Color, to: Color) {
            if deep > 0 && el.style.background == Some(from) {
                el.lifted = Some((deep, to));
            }
            let each = |c: &mut Element<M>| walk(c, deep + 1, from, to);
            match &mut el.kind {
                Kind::Box { children, .. } | Kind::Overlay { children } => children.iter_mut().for_each(each),
                Kind::CenterBox { start, center, end, .. } => [start, center, end].into_iter().flatten().for_each(|c| each(c)),
                Kind::Ring { child: Some(c), .. } => each(c),
                Kind::Scroll { child, .. } => each(child),
                _ => {}
            }
        }
        walk(&mut self, 0, from, to);
        self
    }
    pub fn on_hover(mut self, f: impl Fn(bool) -> M + Send + Sync + 'static) -> Self {
        self.on_hover = Some(Arc::new(f));
        self
    }
    pub fn on_drag(mut self, f: impl Fn(Drag) -> M + Send + Sync + 'static) -> Self {
        self.on_drag = Some(Arc::new(f));
        self
    }
    pub fn on_pointer(mut self, f: impl Fn(Pointer) -> M + Send + Sync + 'static) -> Self {
        self.on_pointer = Some(Arc::new(f));
        self
    }
    /// Input only: draw the value as bullets.
    pub fn masked(mut self, on: bool) -> Self {
        if let Kind::Input { masked, .. } = &mut self.kind {
            *masked = on;
        }
        self
    }
    pub fn cursor(mut self, c: Cursor) -> Self {
        self.cursor = Some(c);
        self
    }
    pub fn nav(mut self, n: Nav) -> Self {
        self.nav = Some(n);
        self
    }
    /// Where a decorated window is dragged from (see `App::decorated`).
    pub fn titlebar(mut self) -> Self {
        self.titlebar = true;
        self
    }
    /// Canvas only: paint it by pieces.
    pub fn live(mut self, live: Live) -> Self {
        self.live = Some(live);
        self
    }
    pub fn key(mut self, k: impl Into<Key>) -> Self {
        self.key = Some(k.into());
        self
    }
    pub fn tooltip(mut self, t: impl Into<String>) -> Self {
        self.tooltip = Some(t.into());
        self
    }
    /// Name it for view transitions (`ui::transition`): unique per window.
    pub fn transition(mut self, name: impl Into<Key>) -> Self {
        self.transition = Some(name.into());
        self
    }
    /// `transition`, for a box painted behind what comes after it in the
    /// tree (a selection under its rows): while it slides it stays behind
    /// them instead of flying over them and covering them.
    pub fn transition_under(mut self, name: impl Into<Key>) -> Self {
        self.transition = Some(name.into());
        self.transition_under = true;
        self
    }
    /// Its children are the rows of a list: the scroll around them goes from
    /// one to the next and rests on whole ones (`ui::rows`). One of them may
    /// have its own.
    pub fn rows(mut self) -> Self {
        self.rows = true;
        self
    }
    /// What is in it shows only inside of it (`scroll` without the scroll).
    pub fn clipped(mut self) -> Self {
        self.clips = true;
        self
    }
    /// The pointer goes through it, painted or not: to what is under, or out
    /// of a click-through window.
    pub fn untouched(mut self) -> Self {
        self.untouched = true;
        self
    }
    /// The wheel and two fingers over it are not for its `on_pointer`: they go to the page it
    /// is on, that scrolls. With the keyboard it still goes in steps.
    pub fn steady(mut self) -> Self {
        self.steady = true;
        self
    }
    /// `transition`, for how something looks on the box named `on` (labels
    /// in the ink of a selection): only transitions paint it, over the rest
    /// and just the part of it inside that box, wherever the box goes. Laid
    /// out like what it goes over, and before it in the tree, so that the
    /// pointer finds what is under.
    pub fn transition_lens(mut self, name: impl Into<Key>, on: impl Into<Key>) -> Self {
        self.transition = Some(name.into());
        self.transition_lens = Some(on.into());
        self.shows(Shows::Moving)
    }
    /// What the glyph of the font in it (a button, or the glyph itself) does
    /// when the control is used: one of `ui::icon_motion` (`NUDGE_RIGHT`…) or
    /// written like them. The shell's own icons bring theirs in their file.
    pub fn moves(mut self, how: &'static str) -> Self {
        self.moves = Some(how);
        self
    }
    /// Canvas only: it paints nothing of its own. It is a piece of glass over what is under it
    /// in the tree, which is bigger and bent there (`glass::piece::magnify`); `gen` says when it
    /// is another one.
    pub fn magnifies(mut self, f: impl Fn(f32, f32) -> super::glass::piece::Glide + Send + Sync + 'static) -> Self {
        self.magnifies = Some(Arc::new(f));
        self
    }
    /// Its icon moves also when the pointer comes over it: only for the few
    /// where that shows what the click will do (the trash opens its lid), and
    /// never where the pointer goes by all the time.
    pub fn hints(mut self) -> Self {
        self.hints = true;
        self
    }
    /// The icon in it says how `key` is: when that is something else, without
    /// anybody touching it, it moves once.
    pub fn tells(self, key: impl Into<Key>, is: impl Into<i64>) -> Self {
        self.says(key, is, News::Other)
    }
    /// The same of how many there are: only when there are more.
    pub fn counts(self, key: impl Into<Key>, many: impl Into<i64>) -> Self {
        self.says(key, many, News::More)
    }
    /// The same of what opens a window to say it: also as it opens.
    pub fn arrives(self, key: impl Into<Key>, is: impl Into<i64>) -> Self {
        self.says(key, is, News::There)
    }
    fn says(mut self, key: impl Into<Key>, is: impl Into<i64>, news: News) -> Self {
        self.tells = Some(Tells { key: key.into(), is: is.into(), news });
        self
    }
    /// When it is painted; it takes its place in any case.
    pub fn shows(mut self, when: Shows) -> Self {
        self.shows = when;
        self
    }
}

// ---------------------------------------------------------------- builders

pub fn row<M>(children: Vec<Element<M>>) -> Element<M> {
    Element::new(Kind::Box { dir: Direction::Row, spacing: 0.0, homogeneous: false, children })
}

pub fn column<M>(children: Vec<Element<M>>) -> Element<M> {
    Element::new(Kind::Box { dir: Direction::Column, spacing: 0.0, homogeneous: false, children })
}

/// Box with explicit options.
pub fn flex<M>(dir: Direction, spacing: f32, homogeneous: bool, children: Vec<Element<M>>) -> Element<M> {
    Element::new(Kind::Box { dir, spacing, homogeneous, children })
}

pub fn center_box<M>(
    dir: Direction,
    start: Option<Element<M>>,
    center: Option<Element<M>>,
    end: Option<Element<M>>,
) -> Element<M> {
    Element::new(Kind::CenterBox {
        dir,
        start: start.map(Box::new),
        center: center.map(Box::new),
        end: end.map(Box::new),
        halfway: None,
    })
}

pub fn overlay<M>(children: Vec<Element<M>>) -> Element<M> {
    Element::new(Kind::Overlay { children })
}

/// Text sized to its content, centered in its box (GTK label default).
pub fn text<M>(t: impl Into<String>) -> Element<M> {
    Element::new(Kind::Text { text: t.into(), ellipsize: Ellipsize::None, wrap: false, angle: 0.0, limit_chars: None })
        .halign(Align::Center)
        .valign(Align::Center)
}

pub fn text_with<M>(t: impl Into<String>, ellipsize: Ellipsize, wrap: bool, limit_chars: Option<usize>) -> Element<M> {
    Element::new(Kind::Text { text: t.into(), ellipsize, wrap, angle: 0.0, limit_chars })
        .halign(Align::Center)
        .valign(Align::Center)
}

pub fn rotated_text<M>(t: impl Into<String>, angle: f32) -> Element<M> {
    Element::new(Kind::Text { text: t.into(), ellipsize: Ellipsize::None, wrap: false, angle, limit_chars: None })
        .halign(Align::Center)
        .valign(Align::Center)
}

pub fn image<M>(path: impl Into<PathBuf>, cover: bool) -> Element<M> {
    Element::new(Kind::Image { path: path.into(), cover })
}

pub fn icon<M>(name: impl Into<String>, size: f32) -> Element<M> {
    Element::new(Kind::Icon { name: name.into(), size }).halign(Align::Center).valign(Align::Center)
}

/// App-painted pixels that take the space they are given (see `Kind::Canvas`).
pub fn canvas<M>(
    gen: u64,
    draw: impl Fn(u32, u32) -> Option<tiny_skia::Pixmap> + Send + Sync + 'static,
) -> Element<M> {
    Element::new(Kind::Canvas { gen, draw: Arc::new(draw) }).expand(true)
}

pub fn spacer<M>() -> Element<M> {
    Element::new(Kind::Spacer).expand(true)
}

pub fn scroll<M>(key: impl Into<Key>, child: Element<M>) -> Element<M> {
    Element::new(Kind::Scroll { key: key.into(), child: Box::new(child), bar: None })
}

/// `scroll` with an indicator while the content overflows: a 3 px `track`
/// at the right edge of the scroll's right padding (the caller leaves
/// room), with a `thumb` as long as the share in view and where the
/// offset is.
pub fn scroll_bar<M>(key: impl Into<Key>, child: Element<M>, track: Color, thumb: Color) -> Element<M> {
    Element::new(Kind::Scroll { key: key.into(), child: Box::new(child), bar: Some([track, thumb]) })
}

pub fn input<M>(
    key: impl Into<Key>,
    value: impl Into<String>,
    placeholder: impl Into<String>,
    on_change: impl Fn(String) -> M + Send + Sync + 'static,
    on_submit: Option<M>,
) -> Element<M> {
    Element::new(Kind::Input {
        key: key.into(),
        value: value.into(),
        placeholder: placeholder.into(),
        on_change: Arc::new(on_change),
        on_submit,
        autofocus: true,
        masked: false,
    })
}

pub fn text_area<M>(key: impl Into<Key>, area: &AreaRef, colors: AreaColors, on_change: M) -> Element<M> {
    Element::new(Kind::TextArea { key: key.into(), area: area.clone(), on_change, colors, autofocus: false }).expand(true)
}

pub fn progress<M>(value: f32, dir: Direction, track: Color, fill: Color, thickness: f32) -> Element<M> {
    Element::new(Kind::Progress { value, dir, track, fill, thickness })
}

pub fn ring<M>(value: f32, thickness: f32, track: Color, fill: Color, child: Option<Element<M>>) -> Element<M> {
    Element::new(Kind::Ring { value, thickness, track, fill, child: child.map(Box::new) })
}

pub fn slider<M>(
    value: f32,
    dir: Direction,
    track: Color,
    fill: Color,
    thickness: f32,
    on_change: impl Fn(f32) -> M + Send + Sync + 'static,
) -> Element<M> {
    Element::new(Kind::Slider { value, dir, on_change: Some(Arc::new(on_change)), track, fill, knob: None, grip: false, thickness })
}

impl<M> Element<M> {
    /// Spacing for Box elements; no-op on other kinds.
    pub fn spacing(mut self, v: f32) -> Self {
        if let Kind::Box { spacing, .. } = &mut self.kind {
            *spacing = v;
        }
        self
    }
    /// `space-evenly` for Box elements; no-op on other kinds.
    pub fn homogeneous(mut self, v: bool) -> Self {
        if let Kind::Box { homogeneous, .. } = &mut self.kind {
            *homogeneous = v;
        }
        self
    }
}
