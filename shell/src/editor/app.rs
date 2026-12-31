//! The editor window: state, messages and keys. The pointer, the zoom and
//! the crop are in `canvas.rs`.

use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Instant, SystemTime};

use tiny_skia::Pixmap;

use super::annot::{Annot, Shape, P};
use super::canvas::{Camera, CropEdit, SelDrag, StopDrag};
use super::export::{self, Export, Format};
use super::frame::{self, Balance, BgMode, FrameCfg, Geom, GradKind, Gradient, Pill, Rgba, R};
use super::history::{History, Scene, Turn};
use super::overlay::Overlay;
use super::picker::{Area, Picker, Target};
use super::portal::{self, Ask};
use super::render::{self, Cache, Job};
use super::tools::{self, FontKind, Opts, Tool, ToolOpts};
use super::{ocr, store, text};
use crate::services::screenshot;
use crate::settings::{self, tr, Settings};
use crate::theme::Theme;
use crate::ui::{
    transition, tween, App, ClipData, Effect, Element, Incoming, KeyPress, Pointer, Screen, ShortcutKey,
    ShortcutStep, WindowAction, WindowKind, WindowSpec, WindowState,
};
use crate::views::notch::kit;

pub const WINDOW: &str = "editor";
/// Logical size the window asks for (the window manager may change it).
pub const SIZE: (u32, u32) = (1200, 780);
const TOAST_MS: u64 = 2500;
const WATCH_MS: u64 = 1500;
const REMEMBER_MS: u64 = 400;
/// Gradients the user can keep.
const KEPT_MAX: usize = 12;

// Keysyms (first level) and modifier bits.
pub const SHIFT: u16 = 0x01;
pub const CONTROL: u16 = 0x04;
const ALT: u16 = 0x08;
const SUPER: u16 = 0x40;

/// Which color of a tool.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Slot {
    Color,
    Fill,
    Outline,
}

#[derive(Clone, Debug)]
pub enum Msg {
    Canvas(Pointer),
    Tool(Tool),
    Undo,
    Redo,
    Color(Slot, Rgba),
    /// Stroke, font or block size.
    Size(f32),
    Font(FontKind),
    /// The censor blurs (true) or makes blocks.
    Soft(bool),
    /// Delete the selected annotation, or make another one like it.
    Delete,
    Duplicate,
    /// Crop mode on (or apply it when on).
    Crop,
    CropApply,
    /// Leave crop mode without changes.
    CropBack,
    /// No crop at all.
    CropReset,
    /// Width over height; 0 = free.
    CropAspect(f32),
    /// Delete every annotation.
    Clear,
    Turn(Turn),
    Balance(bool),
    /// The colors of a target (again: closed).
    PickOpen(Target),
    PickArea(Area, Pointer),
    PickAlpha(f32),
    PickHex(String),
    PickClose,
    /// The keyboard shortcuts window, and the "more" menu.
    Shortcuts,
    Menu,
    Mode(BgMode),
    Solid(Rgba),
    Gradient(Gradient),
    /// Keep the current gradient, or forget a kept one.
    Keep,
    Forget(usize),
    GradKind(GradKind),
    GradAngle(f32),
    /// The strip with the gradient's colors.
    Strip(Pointer),
    StopRemove(usize),
    Picture(PathBuf),
    PickPicture,
    Padding(f32),
    Radius(f32),
    Shadow(f32),
    Aspect(Option<(f32, f32)>),
    Watermark(bool),
    /// Multiply the zoom (around the middle of the canvas).
    Zoom(f32),
    ZoomFit,
    /// One pixel of the picture per pixel of the screen.
    ZoomReal,
    Copy,
    Save,
    SaveAs,
    Format(Format),
    /// The text in the picture, to the clipboard.
    CopyText,
    Open,
    OpenFile(PathBuf),
    Paste,
    OpenFolder,
    Sidebar,
    Minimize,
    Maximize,
    Fullscreen,
    Close,
    /// The answers of the "save changes?" dialog.
    Discard,
    KeepEditing,
    SaveFirst,
}

/// Text being typed on the canvas (text tool).
#[derive(Clone, Debug, PartialEq)]
pub struct TextEdit {
    pub at: P,
    pub text: String,
    /// Where the next letter goes, in bytes.
    pub caret: usize,
    /// The annotation being edited again, if any.
    pub index: Option<usize>,
    pub opts: Opts,
}

impl TextEdit {
    fn insert(&mut self, s: &str) {
        self.text.insert_str(self.caret, s);
        self.caret += s.len();
    }

    fn step(&self, back: bool) -> usize {
        if back {
            self.text[..self.caret].chars().next_back().map_or(self.caret, |c| self.caret - c.len_utf8())
        } else {
            self.text[self.caret..].chars().next().map_or(self.caret, |c| self.caret + c.len_utf8())
        }
    }

    /// Start and end of the line the caret is on.
    fn line(&self) -> (usize, usize) {
        let from = self.text[..self.caret].rfind('\n').map_or(0, |i| i + 1);
        (from, self.text[self.caret..].find('\n').map_or(self.text.len(), |i| self.caret + i))
    }

    /// The same column one line up or down.
    fn vertical(&self, up: bool) -> usize {
        let (from, to) = self.line();
        let column = self.text[from..self.caret].chars().count();
        let line = if up {
            if from == 0 {
                return 0;
            }
            let end = from - 1;
            (self.text[..end].rfind('\n').map_or(0, |i| i + 1), end)
        } else {
            if to == self.text.len() {
                return to;
            }
            (to + 1, self.text[to + 1..].find('\n').map_or(self.text.len(), |i| to + 1 + i))
        };
        let l = &self.text[line.0..line.1];
        line.0 + l.char_indices().nth(column).map_or(l.len(), |(i, _)| i)
    }
}

/// A picture to edit and where it belongs.
#[derive(Clone)]
pub struct Picture {
    pub path: PathBuf,
    pub img: Arc<Pixmap>,
}

/// What waits for the answer about the changes.
#[derive(Clone)]
pub enum Next {
    Quit,
    Show(Picture),
}

/// What the worker threads bring back.
pub enum Reply {
    /// A picture to edit; None when nothing was chosen.
    Picture(Result<Option<Picture>, String>),
    /// A background picture, decoded.
    Background(Option<PathBuf>),
    Saved(Result<Option<PathBuf>, String>),
    Copied(Result<(), String>),
    Text(Result<String, String>),
    Recent(Vec<PathBuf>),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Toast {
    pub text: String,
    pub error: bool,
}

/// What the options of a selected annotation are being changed by: all the
/// changes of one kind are one undo step.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Step {
    Options,
    Nudge,
}

pub struct Editor {
    pub path: PathBuf,
    /// Nothing open yet.
    pub empty: bool,
    pub original: Arc<Pixmap>,
    /// `original` turned like the scene says, and its number.
    pub src: Arc<Pixmap>,
    src_id: u64,
    /// The turn and flip `src` has.
    turned: (u8, bool),
    pub bal: Option<Balance>,
    pub wm_name: String,
    pub pill: Option<Arc<Pill>>,
    /// (block size, name) the pill was measured for.
    pill_for: Option<(u32, u32, String)>,
    pub frame: FrameCfg,
    pub geom: Geom,
    pub tools: ToolOpts,
    pub gradients: Vec<Gradient>,
    pub format: Format,
    pub scene: Scene,
    pub hist: History,
    /// The annotation being drawn (button held).
    pub drawing: Option<Annot>,
    pub(super) drag_start: P,
    pub text: Option<TextEdit>,
    /// The pen or highlighter stroke as drawn (Shift straightens it).
    pub(super) stroke: Vec<P>,
    /// The annotation picked with the select tool.
    pub selected: Option<usize>,
    pub(super) sel_drag: Option<SelDrag>,
    pub(super) step: Option<(usize, Step)>,
    /// Last left click (time, canvas point): double clicks.
    pub(super) last_click: Option<(Instant, P)>,
    pub crop: Option<CropEdit>,
    /// The ratio last used for cropping.
    pub(super) crop_aspect: f32,
    pub picker: Option<Picker>,
    pub(super) stop_drag: Option<StopDrag>,
    pub shortcuts: bool,
    pub menu: bool,
    /// Modifiers of the last key press.
    mods: u16,
    /// The space bar is held: the pointer moves the picture.
    pub(super) space: bool,
    /// The picture is being moved: the last pointer position.
    pub(super) pan_from: Option<P>,
    pub cam: Camera,
    /// Where the pointer is on the canvas (its cursor).
    pub(super) hover: Option<P>,
    /// Bumped on every change of the canvas picture.
    pub gen: u64,
    /// `gen` of the last change that wasn't only `touched`.
    pub(super) whole: u64,
    /// What changed since it was last viewed (image pixels).
    pub(super) touched: Cell<Option<R>>,
    /// Canvas hash, `gen` and everything else of the last view.
    pub(super) seen: Cell<(u64, u64, u64)>,
    pub cache: Arc<Mutex<Cache>>,
    pub sidebar: bool,
    /// The panel, over the canvas of a narrow window; is it one?
    pub sheet: bool,
    pub narrow: Cell<bool>,
    pub toast: Option<Toast>,
    /// A copy or save is running.
    pub busy: bool,
    /// Changed since the last copy or save.
    pub dirty: bool,
    /// The scene when it was last clean: undoing back to it is clean again.
    /// `None` once the frame changed, which undo doesn't cover.
    clean: Option<Scene>,
    /// The "save changes?" dialog, and what comes after it.
    pub confirm: Option<Next>,
    after_save: Option<Next>,
    settings_stamp: Option<SystemTime>,
    /// The file it was saved to, or the folder where it will be.
    pub saved_to: Option<PathBuf>,
    save_dir: PathBuf,
    /// Device pixels per logical pixel, as last viewed.
    pub ui: Cell<f32>,
    /// It is drawn at a scale of its own (a picture of the editor).
    pub fixed_scale: bool,
    pub win: WindowState,
    /// A file is being dragged over the window.
    pub dropping: bool,
    pub wallpapers: Vec<PathBuf>,
    /// The last captures, to start from.
    pub recent: Vec<PathBuf>,
    inbox: Arc<Mutex<Vec<Reply>>>,
    unsaved: Cell<bool>,
    effects: RefCell<Vec<Effect>>,
    /// Follow GNOME's light or dark style.
    follow: bool,
}

fn stamp(p: &Path) -> Option<SystemTime> {
    std::fs::metadata(p).and_then(|m| m.modified()).ok()
}

/// The watermark name, like Super+S: `WATERMARK_TEXT`, else Ajustes, else
/// the default.
pub fn watermark_name(s: &Settings) -> String {
    let clean = |v: &str| v.chars().map(|c| if c.is_control() { ' ' } else { c }).take(64).collect::<String>().trim().to_string();
    std::env::var("WATERMARK_TEXT")
        .ok()
        .map(|v| clean(&v))
        .filter(|n| !n.is_empty())
        .or_else(|| Some(clean(s.get("other.screenshot_watermark").as_str().unwrap_or(""))).filter(|n| !n.is_empty()))
        .unwrap_or_else(|| screenshot::edit::default_name().to_string())
}

/// Ajustes → Otros → Marca de agua (off by default).
pub fn watermark_on(s: &Settings) -> bool {
    s.get("other.screenshot_watermark_on").as_bool().unwrap_or(false)
}

/// The pictures in `dir`.
fn pictures(dir: &Path) -> Vec<PathBuf> {
    let found = std::fs::read_dir(dir).map(|rd| rd.flatten().map(|e| e.path()).filter(|p| Format::of(p).is_some()).collect());
    found.unwrap_or_default()
}

pub fn wallpapers(s: &Settings) -> Vec<PathBuf> {
    let dir = crate::services::prefs::folder(s.get("wallpaper.folder").as_str().unwrap_or(""))
        .unwrap_or_else(|| crate::services::util::home().join(".config/wallpapers"));
    let mut v = pictures(&dir);
    v.sort();
    v.truncate(23);
    v
}

/// The last captures, newest first.
fn recent() -> Vec<PathBuf> {
    let mut v: Vec<_> = pictures(&screenshot::output_dir()).into_iter().map(|p| (stamp(&p), p)).collect();
    v.sort();
    v.into_iter().rev().take(6).map(|(_, p)| p).collect()
}

impl Editor {
    pub fn new(path: PathBuf, img: Pixmap, s: &Settings) -> Self {
        let saved = store::load();
        let mut frame = saved.frame;
        frame.watermark = watermark_on(s);
        let original = Arc::new(img);
        let mut ed = Editor {
            save_dir: export::folder(&path, &screenshot::output_dir()),
            path,
            empty: false,
            src: original.clone(),
            original,
            src_id: render::new_id(),
            turned: (0, false),
            bal: None,
            wm_name: watermark_name(s),
            pill: None,
            pill_for: None,
            frame,
            geom: Geom::default(),
            tools: saved.tools,
            gradients: saved.gradients,
            format: saved.format,
            scene: Scene::default(),
            hist: History::default(),
            drawing: None,
            drag_start: (0.0, 0.0),
            text: None,
            stroke: Vec::new(),
            selected: None,
            sel_drag: None,
            step: None,
            last_click: None,
            crop: None,
            crop_aspect: 0.0,
            picker: None,
            stop_drag: None,
            shortcuts: false,
            menu: false,
            mods: 0,
            space: false,
            pan_from: None,
            cam: Camera::default(),
            hover: None,
            gen: 1,
            whole: 1,
            touched: Cell::new(None),
            seen: Cell::new((0, 0, 0)),
            cache: Arc::new(Mutex::new(Cache::default())),
            sidebar: !saved.hide_sidebar,
            sheet: false,
            narrow: Cell::new(false),
            toast: None,
            busy: false,
            dirty: false,
            clean: Some(Scene::default()),
            confirm: None,
            after_save: None,
            settings_stamp: stamp(&settings::path()),
            saved_to: None,
            ui: Cell::new(1.0),
            fixed_scale: cfg!(test),
            win: WindowState { active: true, ..Default::default() },
            dropping: false,
            wallpapers: wallpapers(s),
            recent: Vec::new(),
            inbox: Default::default(),
            unsaved: Cell::new(false),
            effects: Default::default(),
            follow: crate::session::full() && !cfg!(test),
        };
        ed.bal = frame::balance(&ed.src);
        ed.relayout();
        ed
    }

    /// The window without a picture: open or paste one.
    pub fn nothing(s: &Settings) -> Self {
        let mut ed = Self::new(PathBuf::new(), Pixmap::new(1, 1).expect("size"), s);
        ed.empty = true;
        ed.work(|| Reply::Recent(recent()));
        ed
    }

    /// The window of a picture that could not be read.
    pub fn failed(s: &Settings) -> Self {
        let ed = Self::nothing(s);
        ed.work(|| Reply::Picture(Err("it could not be read".into())));
        ed
    }

    /// Edit another picture in this window. The frame and tools stay.
    fn show(&mut self, p: Picture) {
        self.path = p.path;
        self.save_dir = export::folder(&self.path, &screenshot::output_dir());
        self.empty = false;
        self.original = p.img;
        self.src = self.original.clone();
        self.src_id = render::new_id();
        self.turned = (0, false);
        self.scene = Scene::default();
        self.hist = History::default();
        self.drawing = None;
        self.text = None;
        self.selected = None;
        self.sel_drag = None;
        self.crop = None;
        self.saved_to = None;
        self.mark_clean();
        self.cam = Camera::default();
        self.bal = frame::balance(&self.src);
        self.relayout();
    }

    /// Run `f` on its own thread; its reply comes with the next wake.
    fn work(&self, f: impl FnOnce() -> Reply + Send + 'static) {
        if cfg!(test) {
            return;
        }
        let inbox = self.inbox.clone();
        std::thread::spawn(move || {
            let r = f();
            inbox.lock().unwrap_or_else(|e| e.into_inner()).push(r);
            super::wake();
        });
    }

    /// The whole canvas changed.
    pub(super) fn redraw(&mut self) {
        self.gen += 1;
        self.whole = self.gen;
    }

    /// Only `r` (image pixels) and the aids around it changed.
    pub(super) fn touch(&mut self, r: R) {
        self.gen += 1;
        let t = self.touched.take().map_or(r, |t| t.union(&r));
        self.touched.set(Some(t));
    }

    /// Recompute the frame layout after a change of the frame or image.
    pub fn relayout(&mut self) {
        let (l, t, r, b) = match (self.frame.balance, &self.bal) {
            (true, Some(b)) => (b.left, b.top, b.right, b.bottom),
            _ => (0, 0, 0, 0),
        };
        let (bw, bh) = (self.src.width() + l + r, self.src.height() + t + b);
        if self.frame.watermark && self.frame.framed() {
            let key = (bw, bh, self.wm_name.clone());
            if self.pill_for.as_ref() != Some(&key) {
                self.pill = frame::pill(bw, bh, &self.wm_name).map(Arc::new);
                self.pill_for = Some(key);
            }
        }
        let pill = self.pill.as_deref().filter(|_| self.frame.watermark);
        self.geom = frame::geom(self.src.width(), self.src.height(), &self.frame, self.bal.as_ref(), pill);
        self.redraw();
    }

    fn remember(&self) {
        self.unsaved.set(true);
    }

    fn write_down(&self) {
        if self.unsaved.replace(false) {
            store::save(&store::Saved {
                frame: self.frame.clone(),
                hide_sidebar: !self.sidebar,
                tools: self.tools.clone(),
                gradients: self.gradients.clone(),
                format: self.format,
            });
        }
    }

    /// Frame pixels shown on the canvas.
    pub fn shown(&self) -> R {
        match (&self.crop, self.scene.crop) {
            (None, Some(c)) => {
                let (x, y, w, h) = export::crop_px(c, self.geom.w, self.geom.h);
                R::new(x as f32, y as f32, w as f32, h as f32)
            }
            _ => R::new(0.0, 0.0, self.geom.w, self.geom.h),
        }
    }

    /// Full-resolution pixels per Gradia size unit.
    pub fn unit(&self) -> f32 {
        frame::unit(self.src.width() as f32, self.src.height() as f32)
    }

    fn text_layout(&self, te: &TextEdit, s: &str) -> Arc<text::Layout> {
        text::layout(s, te.opts.font, false, te.opts.size * super::annot::PT * self.unit())
    }

    /// Where the caret of `te` goes: its top (image pixels) and height.
    fn caret(&self, te: &TextEdit) -> Option<(P, f32)> {
        let l = self.text_layout(te, &te.text);
        let (from, _) = te.line();
        let row = te.text[..from].matches('\n').count();
        let (x, y, _, h) = *text::line_boxes(&l, te.at.0, te.at.1).get(row)?;
        let w = self.text_layout(te, &te.text[from..te.caret]).w;
        Some(((x + w, y), h))
    }

    /// The caret nearest to `p` (image pixels).
    pub(super) fn caret_at(&self, te: &TextEdit, p: P) -> usize {
        let l = self.text_layout(te, &te.text);
        let boxes = text::line_boxes(&l, te.at.0, te.at.1);
        let row = boxes.iter().position(|b| p.1 < b.1 + b.3).unwrap_or(boxes.len().saturating_sub(1));
        let line = te.text.split('\n').nth(row).unwrap_or("");
        let from = te.text.split('\n').take(row).map(|l| l.len() + 1).sum::<usize>();
        let x = p.0 - boxes.get(row).map_or(0.0, |b| b.0);
        let ends = line.char_indices().map(|(i, _)| i).chain([line.len()]);
        let near = ends.min_by(|a, b| {
            let d = |i: usize| (self.text_layout(te, &line[..i]).w - x).abs();
            d(*a).total_cmp(&d(*b))
        });
        from + near.unwrap_or(0)
    }

    /// What the canvas shows: the scene, the shape being drawn and the text
    /// being typed.
    fn shown_annots(&self) -> (Vec<Annot>, Overlay) {
        let mut annots = self.scene.annots.clone();
        let mut ov = Overlay::default();
        if let Some(te) = &self.text {
            if let Some(i) = te.index.filter(|i| *i < annots.len()) {
                annots.remove(i);
            }
            ov.caret = self.caret(te);
            let l = self.text_layout(te, &te.text);
            let w = l.w.max(2.0 * self.unit());
            ov.text_box = Some(R::new(te.at.0 - w / 2.0, te.at.1 - l.h, w, l.h));
            if !te.text.is_empty() {
                annots.push(Annot { shape: Shape::Text { at: te.at, text: te.text.clone() }, opts: te.opts });
            }
        }
        annots.extend(self.drawing.clone());
        if let Some(a) = self.selected.and_then(|i| self.scene.annots.get(i)) {
            if self.text.is_none() {
                let handles = a.handles().into_iter().map(|(_, p)| p).collect();
                ov.selection = Some((a.bounds(self.unit()), handles));
            }
        }
        ov.crop = self.crop.as_ref().map(|c| c.rect);
        (annots, ov)
    }

    /// The canvas picture on `w`x`h` device pixels.
    pub fn job(&self, w: f32, h: f32) -> Job {
        let (annots, overlay) = self.shown_annots();
        let rgba = |c: crate::ui::Color| [c.r, c.g, c.b, 255];
        Job {
            src: self.src.clone(),
            src_id: self.src_id,
            frame: self.frame.clone(),
            bal: self.bal,
            pill: self.pill.clone().filter(|_| self.frame.watermark),
            geom: self.geom,
            shown: self.shown(),
            view: self.view_at(w, h),
            ui_scale: self.ui.get(),
            annots: Arc::new(annots),
            overlay,
            backdrop: rgba(crate::theme::laid(kit::pane(), super::view::ground())),
            accent: rgba(kit::accent()),
            // (On glass the window goes on in its corners, whatever is behind it.)
            round: (kit::RADIUS * self.ui.get(), if super::view::sees() { [0; 4] } else { rgba(super::view::ground()) }),
        }
    }

    pub fn export_job(&self) -> Export {
        Export {
            src: self.src.clone(),
            frame: self.frame.clone(),
            bal: self.bal,
            pill: self.pill.clone().filter(|_| self.frame.watermark),
            geom: self.geom,
            annots: Arc::new(self.scene.annots.clone()),
            crop: self.scene.crop,
        }
    }

    /// Size of the result in pixels.
    pub fn result_size(&self) -> (u32, u32) {
        match self.scene.crop {
            Some(c) => {
                let (_, _, w, h) = export::crop_px(c, self.geom.w.round(), self.geom.h.round());
                (w, h)
            }
            None => (self.geom.w.round() as u32, self.geom.h.round() as u32),
        }
    }

    /// The folder where Save writes.
    pub fn folder_shown(&self) -> &Path {
        self.saved_to.as_deref().and_then(Path::parent).unwrap_or(&self.save_dir)
    }

    /// Where Save writes.
    fn destination(&self) -> PathBuf {
        match &self.saved_to {
            Some(p) => p.with_extension(self.format.ext()),
            None => export::target(&self.path, &screenshot::output_dir(), self.format),
        }
    }

    /// Record the scene before a change (undo).
    pub(super) fn checkpoint(&mut self) {
        self.step = None;
        self.hist.push(self.scene.clone());
        self.dirty = true;
    }

    /// The tool and options the options bar shows.
    pub fn option_target(&self) -> (Tool, Opts) {
        if let Some(te) = &self.text {
            return (Tool::Text, te.opts);
        }
        if let Some(a) = self.selected.and_then(|i| self.scene.annots.get(i)) {
            return (a.tool(), a.opts);
        }
        let t = self.tools.tool;
        (t, self.tools.get(t))
    }

    /// The selected annotation, about to change by `step`.
    fn edit_selected(&mut self, step: Step) -> Option<usize> {
        let i = self.selected.filter(|i| *i < self.scene.annots.len())?;
        if self.step != Some((i, step)) {
            self.checkpoint();
            self.step = Some((i, step));
        }
        Some(i)
    }

    pub(super) fn set_option(&mut self, f: impl Fn(&mut Opts)) {
        if let Some(te) = &mut self.text {
            f(&mut te.opts);
            f(self.tools.get_mut(Tool::Text));
        } else if let Some(a) = self.selected.and_then(|i| self.scene.annots.get(i)) {
            let mut o = a.opts;
            f(&mut o);
            if o != a.opts {
                // The next ones of that tool look the same.
                *self.tools.get_mut(a.tool()) = o;
                if let Some(i) = self.edit_selected(Step::Options) {
                    self.scene.annots[i].opts = o;
                }
            }
        } else {
            f(self.tools.get_mut(self.tools.tool));
        }
        self.redraw();
        self.remember();
    }

    /// Turn the picture like the scene says.
    fn sync_turn(&mut self) {
        let want = (self.scene.rotation % 4, self.scene.flip);
        if self.turned != want {
            self.turned = want;
            self.src = Arc::new(frame::orient(&self.original, want.1, want.0));
            self.src_id = render::new_id();
            self.bal = frame::balance(&self.src);
            self.relayout();
        }
    }

    fn turn(&mut self, t: Turn) {
        self.commit_text();
        self.crop_back();
        self.select(None);
        self.checkpoint();
        self.scene.turn(t);
        let unit = self.unit();
        for a in &mut self.scene.annots {
            a.turn(t, unit);
        }
        // The crop goes around with the picture.
        let (g, crop) = (self.geom, self.scene.crop.take());
        self.sync_turn();
        self.scene.crop = crop.map(|c| {
            let (cx, cy) = (g.content.cx(), g.content.cy());
            let a = t.point((c.x * g.w - cx, c.y * g.h - cy));
            let b = t.point(((c.x + c.w) * g.w - cx, (c.y + c.h) * g.h - cy));
            let n = self.geom;
            let fit = |v: f32, mid: f32, len: f32| ((v + mid) / len).clamp(0.0, 1.0);
            let (x0, x1) = (fit(a.0.min(b.0), n.content.cx(), n.w), fit(a.0.max(b.0), n.content.cx(), n.w));
            let (y0, y1) = (fit(a.1.min(b.1), n.content.cy(), n.h), fit(a.1.max(b.1), n.content.cy(), n.h));
            R::new(x0, y0, x1 - x0, y1 - y0)
        });
        self.cam = Camera::default();
        self.redraw();
    }

    pub(super) fn open_picker(&mut self, t: Target) {
        self.menu = false;
        if self.picker.as_ref().is_some_and(|p| p.target == t) {
            self.picker = None;
            return;
        }
        let (c, alpha) = match t {
            Target::Tool(slot) => {
                let (tool, o) = self.option_target();
                let c = match slot {
                    Slot::Color => o.color,
                    Slot::Fill => o.fill,
                    Slot::Outline => o.outline,
                };
                (c, slot != Slot::Color || tool == Tool::Highlighter)
            }
            Target::Solid => (self.frame.solid, false),
            Target::Stop(i) => (self.frame.gradient.stops.get(i).map_or(tools::WHITE, |s| s.1), false),
        };
        self.picker = Some(Picker::new(t, c, alpha));
        coming("picker");
    }

    /// Use the picked color.
    fn apply_pick(&mut self) {
        let Some(pk) = &self.picker else { return };
        let c = pk.color();
        match pk.target {
            Target::Tool(slot) => self.set_color(slot, c),
            Target::Solid => {
                self.frame.solid = c;
                self.frame.mode = BgMode::Solid;
                self.frame_changed();
            }
            Target::Stop(i) => {
                if let Some(stop) = self.frame.gradient.stops.get_mut(i) {
                    stop.1 = c;
                }
                self.frame.mode = BgMode::Gradient;
                self.frame_changed();
            }
        }
    }

    fn set_color(&mut self, slot: Slot, c: Rgba) {
        self.set_option(|o| match slot {
            Slot::Color => o.color = c,
            Slot::Fill => o.fill = c,
            Slot::Outline => o.outline = c,
        });
    }

    pub(super) fn select(&mut self, i: Option<usize>) {
        if self.selected != i {
            let unit = self.unit();
            for a in [self.selected, i].into_iter().flatten() {
                if let Some(r) = self.scene.annots.get(a).map(|a| a.bounds(unit)) {
                    self.touch(r);
                }
            }
            self.selected = i;
            self.step = None;
            self.picker = None;
        }
    }

    fn delete_selected(&mut self) {
        if let Some(i) = self.selected.take().filter(|i| *i < self.scene.annots.len()) {
            self.checkpoint();
            self.scene.annots.remove(i);
            self.redraw();
        }
    }

    fn duplicate(&mut self) {
        let Some(mut a) = self.selected.and_then(|i| self.scene.annots.get(i)).cloned() else { return };
        let by = 16.0 * self.unit();
        a.translate(by, by);
        self.checkpoint();
        self.scene.annots.push(a);
        self.selected = Some(self.scene.annots.len() - 1);
        self.redraw();
    }

    fn nudge(&mut self, dx: f32, dy: f32) {
        if let Some(i) = self.edit_selected(Step::Nudge) {
            let unit = self.unit();
            let before = self.scene.annots[i].painted(unit);
            self.scene.annots[i].translate(dx * unit, dy * unit);
            let r = self.scene.annots[i].painted(unit).union(&before);
            self.touch(r);
        }
    }

    pub(super) fn set_tool(&mut self, t: Tool) {
        self.commit_text();
        self.picker = None;
        self.menu = false;
        self.crop_back();
        self.drawing = None;
        if t != Tool::Select {
            self.select(None);
        }
        self.tools.tool = t;
        self.redraw();
        self.remember();
    }

    pub(super) fn commit_text(&mut self) {
        let Some(te) = self.text.take() else { return };
        let empty = te.text.trim().is_empty();
        let a = Annot { shape: Shape::Text { at: te.at, text: te.text }, opts: te.opts };
        match te.index {
            Some(i) if i < self.scene.annots.len() => {
                if empty {
                    self.checkpoint();
                    self.scene.annots.remove(i);
                } else if self.scene.annots[i] != a {
                    self.checkpoint();
                    self.scene.annots[i] = a;
                }
            }
            _ if !empty => {
                self.checkpoint();
                self.scene.annots.push(a);
            }
            _ => {}
        }
        self.redraw();
    }

    fn undo(&mut self, redo: bool) {
        self.commit_text();
        self.crop_back();
        self.drawing = None;
        self.select(None);
        self.sel_drag = None;
        self.picker = None;
        self.step = None;
        let done = if redo { self.hist.redo(&mut self.scene) } else { self.hist.undo(&mut self.scene) };
        if done {
            self.sync_turn();
            self.dirty = self.clean.as_ref() != Some(&self.scene);
            self.redraw();
        }
    }

    fn mark_clean(&mut self) {
        self.dirty = false;
        self.clean = Some(self.scene.clone());
    }

    fn mark_dirty(&mut self) {
        self.dirty = true;
        self.clean = None;
    }

    pub(super) fn frame_changed(&mut self) {
        self.mark_dirty();
        self.relayout();
        self.remember();
    }

    fn toast(&mut self, text: impl Into<String>, error: bool) -> Vec<Effect> {
        self.toast = Some(Toast { text: text.into(), error });
        coming("toast");
        vec![Effect::Timer { id: "toast", ms: TOAST_MS }]
    }

    /// What is on the canvas is what goes out.
    fn settle(&mut self) {
        self.commit_text();
        self.crop_apply();
        self.menu = false;
    }

    fn save(&mut self, to: Option<PathBuf>) -> Vec<Effect> {
        if self.busy || self.empty {
            return Vec::new();
        }
        self.settle();
        self.busy = true;
        let (job, format) = (self.export_job(), self.format);
        let ask = to.is_none().then(|| (self.destination(), tr("Guardar como", "Save as"), crate::ui::window_handle()));
        self.work(move || {
            let go = || {
                let path = match (to, ask) {
                    (Some(p), _) => p,
                    (None, Some((from, title, parent))) => match portal::ask(Ask::Save(from), title, &parent)? {
                        Some(p) if Format::of(&p).is_some() => p,
                        // A name without a known ending gets one.
                        Some(p) => {
                            let mut name = p.into_os_string();
                            name.push(".");
                            name.push(format.ext());
                            name.into()
                        }
                        None => return Ok(None),
                    },
                    _ => return Ok(None),
                };
                let pm = export::render(&job).ok_or("render failed")?;
                export::save(&path, &export::encode(&pm, Format::of(&path).unwrap_or(format), false)?)?;
                Ok(Some(path))
            };
            Reply::Saved(go())
        });
        Vec::new()
    }

    /// The clipboard is taken right away, while the key or click that asked
    /// for it still counts; the picture gets there when it's ready.
    fn copy(&mut self) -> Vec<Effect> {
        if self.busy || self.empty {
            return Vec::new();
        }
        self.settle();
        self.busy = true;
        // Closing doesn't ask about it, nor lose it.
        self.mark_clean();
        let job = self.export_job();
        let clip = (crate::session::backend() == crate::session::Backend::Wayland).then(|| ClipData::new("image/png"));
        let slot = clip.clone();
        self.work(move || {
            let png = export::render(&job).ok_or_else(|| "render failed".to_string()).and_then(|pm| export::encode(&pm, Format::Png, true));
            Reply::Copied(match (png, slot) {
                (Ok(png), Some(slot)) => {
                    slot.set(png);
                    Ok(())
                }
                (Ok(png), None) => export::copy(&png),
                (Err(e), slot) => {
                    if let Some(slot) = slot {
                        slot.set(Vec::new());
                    }
                    Err(e)
                }
            })
        });
        clip.map(Effect::Copy).into_iter().collect()
    }

    fn copy_text(&mut self) -> Vec<Effect> {
        if self.busy || self.empty {
            return Vec::new();
        }
        self.settle();
        self.busy = true;
        // The picture without its frame, and with nothing that was hidden.
        let mut job = self.export_job();
        job.frame.mode = BgMode::None;
        job.geom = frame::geom(job.src.width(), job.src.height(), &job.frame, job.bal.as_ref(), None);
        job.crop = None;
        self.work(move || {
            let pm = export::render(&job).ok_or_else(|| "render failed".to_string());
            Reply::Text(pm.and_then(|pm| ocr::read(&pm)))
        });
        Vec::new()
    }

    /// Load `path` and edit it.
    fn load(&self, path: PathBuf) {
        self.work(move || Reply::Picture(frame::load(&path).map(|img| Some(Picture { path, img: Arc::new(img) }))));
    }

    /// Choose a file with the desktop's dialog, then `then` with it.
    fn choose(&mut self, from: PathBuf, then: impl FnOnce(Option<PathBuf>) -> Reply + Send + 'static) {
        self.menu = false;
        let parent = crate::ui::window_handle();
        // The language is this thread's.
        let (title, kind) = (tr("Abrir imagen", "Open image"), tr("Imágenes", "Images"));
        self.work(move || match portal::ask(Ask::Open(from, kind), title, &parent) {
            Ok(p) => then(p),
            Err(e) => Reply::Picture(Err(e)),
        });
    }

    /// Where the dialog to open starts.
    fn folder(&self) -> PathBuf {
        let at = self.saved_to.as_deref().unwrap_or(&self.path).parent().filter(|p| p.is_dir());
        at.map_or_else(screenshot::output_dir, Path::to_path_buf)
    }

    /// Go on with `next`, asking about the changes first.
    fn go(&mut self, next: Next) -> Vec<Effect> {
        self.menu = false;
        self.shortcuts = false;
        if self.dirty && !self.empty {
            self.confirm = Some(next);
            coming("confirm");
            return Vec::new();
        }
        self.finish(next)
    }

    fn finish(&mut self, next: Next) -> Vec<Effect> {
        self.confirm = None;
        match next {
            Next::Quit => {
                self.write_down();
                vec![Effect::Quit]
            }
            Next::Show(p) => {
                self.show(p);
                Vec::new()
            }
        }
    }

    fn arrived(&mut self, r: Reply) -> Vec<Effect> {
        match r {
            Reply::Picture(Ok(Some(p))) => self.go(Next::Show(p)),
            Reply::Picture(Ok(None)) | Reply::Background(None) => Vec::new(),
            Reply::Picture(Err(e)) => {
                eprintln!("nosbar: editor: {e}");
                self.toast(tr("No se pudo abrir", "Couldn't open it"), true)
            }
            Reply::Background(Some(p)) => {
                self.frame.image = Some(p);
                self.frame.mode = BgMode::Image;
                self.frame_changed();
                Vec::new()
            }
            Reply::Saved(Ok(path)) => {
                self.busy = false;
                let Some(path) = path else {
                    self.after_save = None;
                    return Vec::new();
                };
                self.mark_clean();
                if let Some(next) = self.after_save.take() {
                    return self.finish(next);
                }
                let dir = path.parent().map(|d| screenshot::tilde(d, &crate::services::util::home())).unwrap_or_default();
                self.saved_to = Some(path);
                self.toast(crate::i18n::with(tr("Guardada en {}", "Saved to {}"), &dir), false)
            }
            Reply::Copied(Ok(())) => {
                self.busy = false;
                self.toast(tr("Copiada", "Copied"), false)
            }
            Reply::Saved(Err(e)) => {
                self.busy = false;
                self.after_save = None;
                self.toast(format!("{}: {e}", tr("No se pudo guardar", "Couldn't save")), true)
            }
            Reply::Copied(Err(e)) => {
                self.busy = false;
                self.mark_dirty();
                self.toast(format!("{}: {e}", tr("No se pudo copiar", "Couldn't copy")), true)
            }
            Reply::Text(Ok(t)) if t.is_empty() => {
                self.busy = false;
                self.toast(tr("No hay texto en la imagen", "No text in the image"), true)
            }
            Reply::Text(Ok(t)) => {
                self.busy = false;
                let clip = ClipData::new("text/plain;charset=utf-8");
                clip.set(t.into_bytes());
                let mut fx = vec![Effect::Copy(clip)];
                fx.extend(self.toast(tr("Texto copiado", "Text copied"), false));
                fx
            }
            Reply::Text(Err(e)) => {
                self.busy = false;
                self.toast(format!("{}: {e}", tr("No se pudo leer el texto", "Couldn't read the text")), true)
            }
            Reply::Recent(v) => {
                self.recent = v;
                Vec::new()
            }
        }
    }

    fn reload_settings(&mut self) -> Vec<Effect> {
        let s = super::load_settings(self.follow);
        crate::services::behind::own::look();
        let name = watermark_name(&s);
        if name != self.wm_name {
            self.wm_name = name;
            self.pill_for = None;
            self.relayout();
        }
        self.wallpapers = wallpapers(&s);
        self.redraw();
        vec![Effect::Repaint]
    }

    /// The settings may have changed since they were read.
    fn check_settings(&mut self) -> Vec<Effect> {
        let now = stamp(&settings::path());
        if now == self.settings_stamp {
            return Vec::new();
        }
        self.settings_stamp = now;
        self.reload_settings()
    }

    fn type_key(&mut self, key: KeyPress) {
        let shift = self.mods & SHIFT != 0;
        let Some(te) = &mut self.text else { return };
        match key {
            KeyPress::Char(c) => te.insert(&c),
            KeyPress::Backspace => {
                let from = te.step(true);
                te.text.drain(from..te.caret);
                te.caret = from;
            }
            KeyPress::Left => te.caret = te.step(true),
            KeyPress::Right => te.caret = te.step(false),
            KeyPress::Up => te.caret = te.vertical(true),
            KeyPress::Down => te.caret = te.vertical(false),
            KeyPress::Enter if shift => te.insert("\n"),
            KeyPress::Enter => return self.commit_text(),
            // Editing one: back as it was. A new one stays: no undo would
            // bring back what was typed.
            KeyPress::Escape if te.index.is_none() => return self.commit_text(),
            KeyPress::Escape => self.text = None,
            _ => {}
        }
        self.redraw();
    }
}

impl App for Editor {
    type Msg = Msg;

    fn windows(&self) -> Vec<WindowSpec> {
        let name = self.path.file_name().map(|n| n.to_string_lossy().into_owned());
        let title = name.unwrap_or_else(|| tr("Editor de imágenes", "Image editor").to_string());
        vec![WindowSpec { name: WINDOW.into(), kind: WindowKind::Normal { size: SIZE, class: super::CLASS, title } }]
    }

    fn decorated(&self, _window: &str) -> bool {
        crate::session::is_gnome()
    }

    fn window_state(&mut self, _window: &str, state: WindowState) {
        let back = state.active && !self.win.active;
        self.win = state;
        if back && self.follow {
            let fx = self.check_settings();
            self.effects.borrow_mut().extend(fx);
        }
    }

    fn view(&self, _window: &str, screen: Screen) -> Element<Msg> {
        super::view::view(self, screen)
    }

    fn animating(&self, window: &str) -> bool {
        self.cam.moving() || tween::moving(window)
    }

    fn accepts(&self, _window: &str) -> &'static [&'static str] {
        if self.text.is_some() {
            &["text/plain;charset=utf-8", "UTF8_STRING", "text/plain"]
        } else {
            &["image/png", "image/jpeg", "image/webp", "text/uri-list", "text/plain;charset=utf-8", "text/plain"]
        }
    }

    fn on_drag_over(&mut self, _window: &str, over: bool) {
        self.dropping = over;
    }

    fn on_data(&mut self, _window: &str, data: Option<Incoming>) -> Vec<Effect> {
        self.dropping = false;
        let none = tr("No hay una imagen que pegar", "There's no image to paste");
        let Some(d) = data else { return self.toast(none, true) };
        if d.mime.starts_with("image/") {
            let base = screenshot::file_base(&crate::services::prefs::get().shot_name, &chrono::Local::now());
            let path = screenshot::free_paths(&screenshot::output_dir(), &base).0;
            self.work(move || Reply::Picture(frame::decode(&d.bytes).map(|img| Some(Picture { path, img: Arc::new(img) }))));
            return Vec::new();
        }
        let said = String::from_utf8_lossy(&d.bytes).replace('\r', "");
        if let Some(te) = &mut self.text {
            let said: String = said.chars().filter(|c| *c == '\n' || !c.is_control()).collect();
            te.insert(said.trim_end_matches('\n'));
            self.redraw();
            return Vec::new();
        }
        let line = said.lines().map(str::trim).find(|l| !l.is_empty() && !l.starts_with('#')).unwrap_or("");
        let path = portal::path_of(line).or_else(|| line.starts_with('/').then(|| PathBuf::from(line)));
        match path.filter(|p| p.is_file()) {
            Some(p) => {
                self.load(p);
                Vec::new()
            }
            None => self.toast(none, true),
        }
    }

    fn update(&mut self, msg: Msg) -> Vec<Effect> {
        let fx = self.handle(msg);
        self.with_timers(fx)
    }

    fn on_topic(&mut self, topic: &str, value: &serde_json::Value) -> Vec<String> {
        if topic != "color_scheme" || !self.follow {
            return Vec::new();
        }
        let theme = if value["scheme"] == "dark" { Theme::Dark } else { Theme::Light };
        if theme == crate::theme::current() {
            return Vec::new();
        }
        crate::theme::set(theme);
        crate::services::behind::own::look();
        self.redraw();
        self.effects.borrow_mut().push(Effect::Repaint);
        vec![WINDOW.into()]
    }

    fn take_effects(&mut self) -> Vec<Effect> {
        self.effects.take()
    }

    fn on_command(&mut self, args: &[String]) -> (Result<(), String>, Vec<Effect>) {
        match args.first().map(String::as_str) {
            Some("editor-start") if !self.follow => (Ok(()), vec![Effect::Timer { id: "watch", ms: WATCH_MS }]),
            Some("editor-start") => (Ok(()), Vec::new()),
            Some("editor-wake") => {
                let got = std::mem::take(&mut *self.inbox.lock().unwrap_or_else(|e| e.into_inner()));
                self.redraw();
                let mut fx = Vec::new();
                for r in got {
                    let title = self.path.clone();
                    fx.extend(self.arrived(r));
                    if title != self.path {
                        fx.push(Effect::WindowsChanged);
                    }
                }
                (Ok(()), self.with_timers(fx))
            }
            _ => (Err("unknown editor command".into()), Vec::new()),
        }
    }

    fn on_outside_click(&mut self, _window: &str) -> Vec<Effect> {
        self.go(Next::Quit)
    }

    fn on_escape(&mut self, window: &str) -> Vec<Effect> {
        self.on_key(window, KeyPress::Escape)
    }

    fn on_key(&mut self, _window: &str, key: KeyPress) -> Vec<Effect> {
        if self.confirm.is_some() {
            return match key {
                KeyPress::Escape => self.update(Msg::KeepEditing),
                KeyPress::Enter => self.update(Msg::SaveFirst),
                _ => Vec::new(),
            };
        }
        let closes = matches!(key, KeyPress::Escape | KeyPress::Enter);
        if closes && (self.shortcuts || self.menu || self.picker.is_some()) {
            (self.shortcuts, self.menu, self.picker) = (false, false, None);
            return Vec::new();
        }
        if closes && self.narrow.get() && self.sheet {
            self.sheet = false;
            return Vec::new();
        }
        if self.text.is_some() {
            self.type_key(key);
            return Vec::new();
        }
        if self.crop.is_some() {
            match key {
                KeyPress::Escape => self.crop_back(),
                KeyPress::Enter => self.crop_apply(),
                _ => {}
            }
            return Vec::new();
        }
        let by = if self.mods & SHIFT != 0 { 10.0 } else { 1.0 };
        match key {
            KeyPress::Escape => {
                if self.drawing.take().is_some() {
                    self.redraw();
                } else {
                    self.select(None);
                }
            }
            KeyPress::Backspace => self.delete_selected(),
            KeyPress::Left => self.nudge(-by, 0.0),
            KeyPress::Right => self.nudge(by, 0.0),
            KeyPress::Up => self.nudge(0.0, -by),
            KeyPress::Down => self.nudge(0.0, by),
            _ => {}
        }
        Vec::new()
    }

    fn on_shortcut(&mut self, _window: &str, key: ShortcutKey) -> ShortcutStep<Effect> {
        let ran = |s: ShortcutStep<Effect>, ed: &Self| match s {
            ShortcutStep::Ran(fx) => ShortcutStep::Ran(ed.with_timers(fx)),
            s => s,
        };
        let step = self.shortcut(key);
        ran(step, self)
    }

    fn on_timer(&mut self, id: &'static str) -> Vec<Effect> {
        match id {
            "toast" => self.toast = None,
            "remember" => self.write_down(),
            "watch" => {
                let mut fx = vec![Effect::Timer { id: "watch", ms: WATCH_MS }];
                fx.extend(self.check_settings());
                return fx;
            }
            _ => {}
        }
        Vec::new()
    }
}

impl Editor {
    /// What was chosen is written a moment after the last change.
    fn with_timers(&self, mut fx: Vec<Effect>) -> Vec<Effect> {
        if self.unsaved.get() && !fx.iter().any(|e| matches!(e, Effect::Quit)) {
            fx.push(Effect::Timer { id: "remember", ms: REMEMBER_MS });
        }
        fx
    }

    fn handle(&mut self, msg: Msg) -> Vec<Effect> {
        match msg {
            Msg::Canvas(p) => return self.pointer(p),
            Msg::Tool(t) => self.set_tool(t),
            Msg::Undo => self.undo(false),
            Msg::Redo => self.undo(true),
            Msg::Color(slot, c) => {
                self.set_color(slot, c);
                if let Some(pk) = self.picker.as_mut().filter(|p| p.target == Target::Tool(slot)) {
                    *pk = Picker::new(pk.target, c, pk.alpha);
                }
            }
            Msg::Size(v) => {
                let v = self.option_target().0.snap(v);
                self.set_option(|o| o.size = v);
            }
            Msg::Font(f) => self.set_option(|o| o.font = f),
            Msg::Soft(on) => self.set_option(|o| o.soft = on),
            Msg::Delete => self.delete_selected(),
            Msg::Duplicate => self.duplicate(),
            Msg::Crop if self.crop.is_some() => self.crop_apply(),
            Msg::Crop => self.crop_start(),
            Msg::CropApply => self.crop_apply(),
            Msg::CropBack => self.crop_back(),
            Msg::CropReset => {
                self.crop = None;
                if self.scene.crop.is_some() {
                    self.checkpoint();
                    self.scene.crop = None;
                }
                self.redraw();
            }
            Msg::CropAspect(a) => self.crop_set_aspect(a),
            Msg::Clear => {
                self.commit_text();
                self.select(None);
                self.menu = false;
                if !self.scene.annots.is_empty() {
                    self.checkpoint();
                    self.scene.annots.clear();
                    self.redraw();
                }
            }
            Msg::Turn(t) => self.turn(t),
            Msg::Balance(on) => {
                self.frame.balance = on;
                self.frame_changed();
            }
            Msg::PickOpen(t) => self.open_picker(t),
            Msg::PickArea(area, p) => {
                let Some(pk) = &mut self.picker else { return Vec::new() };
                // The handle stays whole inside.
                if pk.pointer(area, &p, super::view_tools::PICK_EDGE * self.ui.get()) {
                    self.apply_pick();
                }
            }
            Msg::PickAlpha(a) => {
                if let Some(pk) = &mut self.picker {
                    pk.set_alpha(a);
                    self.apply_pick();
                }
            }
            Msg::PickHex(text) => {
                if self.picker.as_mut().is_some_and(|pk| pk.set_hex(text)) {
                    self.apply_pick();
                }
            }
            Msg::PickClose => self.picker = None,
            Msg::Shortcuts => {
                self.shortcuts = !self.shortcuts;
                self.menu = false;
                coming("keys");
            }
            Msg::Menu => {
                self.menu = !self.menu;
                self.picker = None;
                coming("menu");
            }
            Msg::Mode(m) => {
                self.picker = None;
                self.frame.mode = m;
                self.frame_changed();
            }
            Msg::Solid(c) => {
                self.frame.solid = c;
                self.frame.mode = BgMode::Solid;
                if let Some(pk) = self.picker.as_mut().filter(|p| p.target == Target::Solid) {
                    *pk = Picker::new(pk.target, c, pk.alpha);
                }
                self.frame_changed();
            }
            Msg::Gradient(g) => {
                self.picker = None;
                self.frame.gradient = g;
                self.frame.mode = BgMode::Gradient;
                self.frame_changed();
            }
            Msg::Keep => {
                let g = self.frame.gradient.clone();
                if self.gradients.len() < KEPT_MAX && !self.gradients.contains(&g) {
                    self.gradients.push(g);
                    self.remember();
                }
            }
            Msg::Forget(i) => {
                if i < self.gradients.len() {
                    self.gradients.remove(i);
                    self.remember();
                }
            }
            Msg::GradKind(k) => {
                self.frame.gradient.kind = k;
                self.frame_changed();
            }
            Msg::GradAngle(a) => {
                self.frame.gradient.angle = a.clamp(0.0, 360.0).round();
                self.frame_changed();
            }
            Msg::Strip(p) => self.strip(p),
            Msg::StopRemove(i) => {
                self.picker = None;
                if self.frame.gradient.stops.len() > 2 && i < self.frame.gradient.stops.len() {
                    self.frame.gradient.stops.remove(i);
                    self.frame_changed();
                }
            }
            // Decoded before it's used: big ones take a moment.
            Msg::Picture(p) => self.work(move || Reply::Background(frame::picture(&p).map(|_| p))),
            Msg::PickPicture => {
                let from = self.frame.image.as_deref().and_then(Path::parent).map_or_else(crate::services::util::home, Path::to_path_buf);
                self.choose(from, |p| Reply::Background(p.filter(|p| frame::picture(p).is_some())));
            }
            Msg::Padding(v) => {
                self.frame.padding = v.round().clamp(0.0, 75.0);
                self.frame_changed();
            }
            Msg::Radius(v) => {
                self.frame.radius = v.round().clamp(0.0, 50.0);
                self.frame_changed();
            }
            Msg::Shadow(v) => {
                self.frame.shadow = v.round().clamp(0.0, 10.0);
                self.frame_changed();
            }
            Msg::Aspect(a) => {
                self.frame.aspect = a;
                self.frame_changed();
            }
            Msg::Watermark(on) => {
                self.frame.watermark = on;
                self.frame_changed();
            }
            Msg::Zoom(f) => self.zoom_middle(f),
            Msg::ZoomFit => self.zoom_to(1.0, true),
            Msg::ZoomReal => {
                let fit = self.room().fit(self.shown());
                self.zoom_to(1.0 / fit, true);
            }
            Msg::Copy => return self.copy(),
            Msg::Save => {
                let to = self.destination();
                return self.save(Some(to));
            }
            Msg::SaveAs => return self.save(None),
            Msg::Format(f) => {
                self.format = f;
                self.remember();
            }
            Msg::CopyText => return self.copy_text(),
            Msg::Open => {
                let from = self.folder();
                self.choose(from, |p| match p {
                    Some(path) => Reply::Picture(frame::load(&path).map(|img| Some(Picture { path, img: Arc::new(img) }))),
                    None => Reply::Picture(Ok(None)),
                });
            }
            Msg::OpenFile(p) => self.load(p),
            Msg::Paste => {
                self.menu = false;
                return vec![Effect::Paste { window: WINDOW }];
            }
            Msg::OpenFolder => {
                self.menu = false;
                let dir = self.folder_shown().to_path_buf();
                if !crate::services::guard::side_effects_allowed(&format!("xdg-open {}", dir.display())) {
                    return Vec::new();
                }
                let child = crate::services::util::command("xdg-open")
                    .arg(dir)
                    .stdin(std::process::Stdio::null())
                    .stdout(std::process::Stdio::null())
                    .stderr(std::process::Stdio::null())
                    .spawn();
                if let Ok(mut child) = child {
                    std::thread::spawn(move || {
                        let _ = child.wait();
                    });
                }
            }
            Msg::Sidebar if self.narrow.get() => {
                self.sheet = !self.sheet;
                self.picker = None;
            }
            Msg::Sidebar => {
                self.sidebar = !self.sidebar;
                self.picker = None;
                self.redraw();
                self.remember();
            }
            Msg::Minimize => return vec![Effect::Window { window: WINDOW, action: WindowAction::Minimize }],
            Msg::Maximize => return vec![Effect::Window { window: WINDOW, action: WindowAction::Maximize }],
            Msg::Fullscreen => return vec![Effect::Window { window: WINDOW, action: WindowAction::Fullscreen }],
            Msg::Close => return self.go(Next::Quit),
            Msg::Discard => {
                if let Some(next) = self.confirm.take() {
                    return self.finish(next);
                }
            }
            Msg::KeepEditing => self.confirm = None,
            Msg::SaveFirst => {
                self.after_save = self.confirm.take();
                let to = self.destination();
                return self.save(Some(to));
            }
        }
        Vec::new()
    }

    fn shortcut(&mut self, key: ShortcutKey) -> ShortcutStep<Effect> {
        if key.sym == 0x20 && self.text.is_none() && !key.typing {
            self.space = !key.release;
            return ShortcutStep::Pending;
        }
        if key.release || key.typing {
            return ShortcutStep::Ignore;
        }
        self.mods = key.mods;
        let ctrl = key.mods & CONTROL != 0;
        let shift = key.mods & SHIFT != 0;
        if key.mods & (ALT | SUPER) != 0 || self.confirm.is_some() {
            return ShortcutStep::Ignore;
        }
        let msg = match (ctrl, shift, key.sym) {
            (true, false, 0x6f) => Msg::Open,
            (true, false, 0x76) => Msg::Paste,
            (true, false, 0x71 | 0x77) => Msg::Close,
            // Ctrl+? (Shift+/ on most layouts) and F1.
            (true, true, 0x2f | 0x3f) | (false, false, 0xffbe) => Msg::Shortcuts,
            (false, false, 0xffc8) => Msg::Fullscreen,
            _ if self.empty => return ShortcutStep::Ignore,
            // Typing on the canvas: keys are text (its Home, End and Delete
            // too), Ctrl shortcuts end the text.
            (false, _, sym) if self.text.is_some() => {
                let Some(te) = &mut self.text else { return ShortcutStep::Ignore };
                match sym {
                    0xff50 => te.caret = te.line().0,
                    0xff57 => te.caret = te.line().1,
                    0xffff => {
                        let to = te.step(false);
                        te.text.drain(te.caret..to);
                    }
                    _ => return ShortcutStep::Ignore,
                }
                self.redraw();
                return ShortcutStep::Ran(Vec::new());
            }
            (true, false, 0x72) => Msg::Crop,
            (true, true, 0x72) => Msg::CropReset,
            (false, false, 0xffff) | (true, false, 0x78) if self.selected.is_some() => Msg::Delete,
            (true, false, 0x64) => Msg::Duplicate,
            (true, false, 0x7a) => Msg::Undo,
            (true, true, 0x7a) | (true, false, 0x79) => Msg::Redo,
            (true, false, 0x73) => Msg::Save,
            (true, true, 0x73) => Msg::SaveAs,
            (true, false, 0x63) => Msg::Copy,
            (true, true, 0x63) if ocr::available() => Msg::CopyText,
            (true, _, 0x2b | 0x3d | 0xffab) => Msg::Zoom(1.25),
            (true, false, 0x2d | 0xffad) => Msg::Zoom(0.8),
            (true, false, 0x30 | 0xffb0 | 0xff9e) => Msg::ZoomFit,
            (true, false, 0x31 | 0xffb1 | 0xff9c) => Msg::ZoomReal,
            (false, false, 0xffc6) => Msg::Sidebar,
            (true, false, 0xff51..=0xff54) => {
                let step = 50.0 * self.ui.get();
                let (dx, dy) = match key.sym {
                    0xff51 => (step, 0.0),
                    0xff53 => (-step, 0.0),
                    0xff52 => (0.0, step),
                    _ => (0.0, -step),
                };
                self.pan_by(dx, dy, true);
                return ShortcutStep::Ran(Vec::new());
            }
            (false, false, sym) => match Tool::from_key(sym) {
                Some(t) => Msg::Tool(t),
                None => return ShortcutStep::Ignore,
            },
            _ => return ShortcutStep::Ignore,
        };
        // Pasting goes into the text; anything else ends it.
        if self.text.is_some() && !matches!(msg, Msg::Paste) {
            self.commit_text();
        }
        ShortcutStep::Ran(self.handle(msg))
    }
}

/// Something shows up: its way in starts (`view::coming`).
fn coming(name: &str) {
    tween::glide(&format!("editor/{name}"), 0.0, 1.0, super::view::COME);
}

/// The clock of what moves on the canvas.
pub(super) fn now() -> Instant {
    transition::now()
}
