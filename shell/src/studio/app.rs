//! The recorder's window: what is open, what is picked, and what each action
//! does to it. The timeline is in `lanes.rs`, the preview in `stage.rs`, the
//! recordings in `shelf.rs`.

use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Instant, SystemTime};

use super::ask;
use super::crop::Cropping;
use super::cut::{self, Part};
use super::focus::{Focus, Over};
use super::history::History;
use super::keys::{Action, Chord as Keyed, Group, Keys, ALT, SUPER};
use super::lanes::{Held, Lane, Line, Plan};
use super::preview::{Preview, Shot};
use super::shelf::Shelf;
use super::silences::{self, Silences};
use super::stage::Grip;
use super::outgoing::{self, Weight};
use super::{fonts, geo, media, unmatted};
use crate::editor::app::{Toast, WINDOW};
use crate::editor::picker::{self, Picker};
use crate::editor::portal::{self, Ask};
use crate::services::recorder::{library, looks, matte, spoken};
use crate::services::recorder::project::{Annot, AnnotKind, Captions, Clip, Line as Caption, Piece, Project, Sound, Zoom};
use crate::services::recorder::render::hush::Life;
use crate::services::recorder::render::{clean, layout, probe, Quality, MARK};
use crate::services::recorder::subs::{self, Cue};
use crate::settings::{self, tr};
use crate::theme::Theme;
use crate::ui::icons as ic;
use crate::ui::{
    transition, tween, App, Chord, Effect, Element, Incoming, KeyPress, Pointer, Screen, ShortcutKey, ShortcutStep, WindowAction, WindowKind,
    WindowSpec, WindowState,
};

pub const SIZE: (u32, u32) = (1280, 820);
/// After the last change it is written down, and at most this late.
const SAVE_MS: u64 = 400;
const SAVE_LATEST_MS: u128 = 2000;
const TOAST_MS: u64 = 3200;
/// What an annotation takes to come in (ms of the video): a new one starts this
/// much before the playhead, so that it is seen where it was asked for.
const ENTERS: f64 = 260.0;
/// How far, in ms, from where a zoom is put it looks for what was done.
const DONE: f64 = 2000.0;
/// Settings that may change outside of GNOME, where nothing says so.
const WATCH_MS: u64 = 1500;

/// Changes the project; the name is what a slider being dragged shares.
pub type Change = Arc<dyn Fn(&mut Project) + Send + Sync>;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Tab {
    Background,
    Pointer,
    Camera,
    Captions,
    Export,
}

/// What is picked.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Sel {
    None,
    Piece(usize),
    Zoom(usize),
    /// A moment of the webcam.
    Moment(usize),
    Annot(usize),
    Line(usize),
    Sound(usize),
    /// What was pressed at `at` ms of `clip`.
    Key { clip: u32, at: u64 },
}

impl Sel {
    /// The lane it is on.
    pub fn lane(self) -> Option<Lane> {
        match self {
            Sel::None => None,
            Sel::Piece(_) => Some(Lane::Video),
            Sel::Zoom(_) => Some(Lane::Zooms),
            Sel::Moment(_) => Some(Lane::Webcam),
            Sel::Annot(_) => Some(Lane::Annots),
            Sel::Line(_) => Some(Lane::Captions),
            Sel::Sound(_) => Some(Lane::Sounds),
            Sel::Key { .. } => Some(Lane::Keys),
        }
    }
}

/// What a color is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Ink {
    Solid,
    Stop(usize),
    Click,
    Annot,
    Caption,
    Mark,
    /// What is seen behind who is in front of the webcam.
    Room,
}

/// What a file is chosen for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum For {
    Background,
    BackgroundVideo,
    Camera,
    Image,
    Sound,
    Import,
    Out,
    /// Captions that were made elsewhere.
    Captions,
    /// The video of a clip that is not where it was.
    Clip(u32),
}

/// What a menu is of.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Of {
    Picked,
    Tile,
    More,
    /// The folders of the library, to see the ones of one and to put some there.
    Groups,
    MoveTo,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Menu {
    pub of: Of,
    pub at: (f32, f32),
}

/// The list of letters of an annotation or of the captions.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Letters {
    pub captions: bool,
    pub query: String,
    pub getting: bool,
}

/// Something being made on another thread.
#[derive(Clone, Debug)]
pub struct Job {
    pub done: f32,
    pub since: Instant,
    pub stop: Arc<AtomicBool>,
}

/// What is missing to put something else behind who is in the webcam.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct RoomNeeds {
    /// The model is in the computer.
    pub model: bool,
    /// Some webcam on the timeline is shown as it is meanwhile.
    pub missing: bool,
    failed: bool,
}

#[derive(Clone)]
pub enum Msg {
    Do(Action),
    Edit(&'static str, Change),
    Tab(Tab),
    Lanes(Pointer),
    Stage(Pointer),
    Scale(f32),
    ZoomIn(bool),
    MenuAt(Of, (f32, f32)),
    MenuClose,
    // Colors.
    Pick(Ink),
    PickArea(picker::Area, Pointer),
    PickAlpha(f32),
    PickHex(String),
    PickClose,
    Paint(Ink, [u8; 4]),
    // Letters.
    Letters(bool),
    LettersQuery(String),
    LettersClose,
    /// The languages of the captions.
    Tongues,
    /// The models that listen, and one of them.
    Models,
    Model(String),
    TonguesQuery(String),
    TonguesClose,
    Tongue(&'static str),
    Font(String),
    GetFont(String),
    // Files.
    Choose(For),
    /// Do without a clip.
    Without(u32),
    OutFolder,
    OpenOut,
    CopyOut,
    /// Leave it on the clipboard whenever one ends.
    Copies(bool),
    /// Another format it goes out in, or not any more.
    Also(&'static str),
    // Crop.
    Crop(bool),
    CropDone(bool),
    Silences(silences::Set),
    // Work.
    Export,
    ExportStop,
    /// The answer to `Studio::asks`.
    Asked(bool),
    /// The captions of a file go with the ones there are.
    BringToo,
    Generate,
    GenerateStop,
    /// What is behind who is in front of the webcam.
    Room(&'static str),
    /// What that takes, the model too.
    RoomMake,
    RoomStop,
    Sides,
    SetSize(bool, String),
    Cropping(super::crop::Set),
    Quality(Quality),
    // Shortcuts.
    Rebind(Action),
    Unbind(Action),
    KeysReset,
    // The library.
    Shelf(ShelfMsg),
    Look(super::looks::LookMsg),
    // The window.
    Minimize,
    Maximize,
    Nothing,
}

#[derive(Clone, Debug)]
pub enum ShelfMsg {
    Query(String),
    Sort(library::Sort),
    Name(String),
    NameDone,
    Open(PathBuf),
    Add(PathBuf),
    MenuOf(PathBuf),
    Delete,
    Keep,
    Hover(PathBuf, bool),
    /// Choose one, or not any more; and none.
    Mark(PathBuf),
    Unmark,
    Since(library::Since),
    Out(Option<bool>),
    /// Which folders there are, and the one that is seen.
    Groups,
    Group(Option<String>),
    /// Where the chosen ones go: a new one, whose name is being written.
    Folder(String),
    MoveNew,
    MoveTo(String),
}

/// What threads come back with.
pub enum Reply {
    Opened(PathBuf, Box<Result<Project, String>>),
    Items(Vec<library::Item>),
    Cover(PathBuf, PathBuf),
    Chosen(For, Result<Option<PathBuf>, String>),
    Clips(Result<Vec<Clip>, String>),
    Camera(Result<PathBuf, String>),
    SoundIn(PathBuf, Result<u64, String>),
    SoundLen(String, u64),
    CameraShape(PathBuf, f32),
    Imported(Result<PathBuf, String>),
    Suggested(u32, Vec<Zoom>),
    Exporting(f32),
    Exported(Result<PathBuf, String>),
    /// What it takes, and the MP4 it could be.
    Weighed(Arc<Project>, Result<(u64, Option<u64>), String>),
    /// There is no bar to put them on the clipboard.
    Copy(Vec<PathBuf>),
    /// Which one of several is next, and how it all ended: the files, and what
    /// went wrong.
    Batch(outgoing::Batch),
    Batched(Vec<PathBuf>, Vec<String>),
    /// The project file.
    Written,
    /// Of the job that stops like this.
    Matting(Arc<AtomicBool>, f32),
    Matted(Arc<AtomicBool>, Result<(), String>),
    Captioning(f32),
    Captioned(u32, Result<Vec<Caption>, String>),
    /// How far it is listened to for silences, and what was heard in a clip.
    Listening(f32),
    Life(u32, Result<Life, String>),
    /// The ones of a file.
    Brought(Result<Vec<Cue>, String>),
    Models(Vec<(String, u64, bool)>),
    Fonts(Vec<String>),
    Font(Result<String, String>),
    Renamed(PathBuf, Result<PathBuf, String>),
    /// True with what went wrong: it was for good.
    Deleted(PathBuf, Result<(), (bool, String)>),
    /// The capture bar is up.
    Recording(Result<(), String>),
    Found(u32, PathBuf, Result<Clip, String>),
    /// A recording has another look: which.
    Look(Result<String, String>),
    /// The video with one of the looks.
    Looked(usize, String, Box<tiny_skia::Pixmap>),
    Failed(String),
}

pub struct Studio {
    pub win: WindowState,
    /// Device pixels per logical one of the last view, and what of the
    /// window is what.
    pub ui: Cell<f32>,
    pub lane_w: Cell<f32>,
    pub lanes_at: Cell<(f32, f32)>,
    pub stage_at: Cell<(f32, f32)>,
    pub screen: Cell<Screen>,
    pub plan: RefCell<Plan>,
    /// The recordings are in front; false: the project.
    pub library: bool,
    pub shelf: Shelf,
    pub looks: super::looks::Looks,
    /// The clips whose video is not there.
    pub missing: Vec<u32>,
    /// What went to a thread of its own.
    #[cfg(test)]
    pub sent: std::cell::Cell<usize>,

    pub dir: Option<PathBuf>,
    _lock: Option<std::fs::File>,
    pub p: Arc<Project>,
    pub hist: History,
    /// First change that is not on disk, and what is there: the project as
    /// it was last read or written.
    dirty: Option<Instant>,
    on_disk: (Arc<Project>, library::Stamp),
    watch: Option<library::Watch>,
    /// The bar's settings, whose colors and keys are followed.
    _settings: Option<library::Watch>,
    pub sel: Sel,
    pub tab: Tab,
    pub panel: bool,
    pub at: f64,
    pub playing: bool,
    preview: RefCell<Preview>,
    /// The keys in the logs of its recordings.
    pub typed: RefCell<super::pressed::Read>,
    pub shot: Option<Shot>,
    pub line: Line,
    pub fitted: bool,
    pub held: Option<Held>,
    pub lane_x: f32,
    pub over: Option<(Sel, Part, Lane)>,
    pub over_ruler: bool,
    /// Over nothing on the lane of the zooms: at what time.
    pub over_free: Option<f64>,
    /// The same on the lane of the captions.
    pub over_line: Option<f64>,
    /// The same on the one of the webcam.
    pub over_bare: Option<f64>,
    /// The last press on the preview, for the second of a double click.
    pub pressed: Option<(Instant, (f32, f32))>,
    /// Where what is being moved sticks to something.
    pub mark: Cell<Option<f64>>,
    pub grip: Option<Grip>,
    pub over_grip: Option<super::stage::Part>,
    /// The crop being changed.
    pub crop: Option<[f32; 4]>,
    pub cropping: Cropping,
    pub quality: Quality,
    /// The silences being looked for.
    pub silences: Option<Silences>,
    /// What is around the recording was changed, so it is seen, whatever zoom
    /// there is at the playhead: until the playhead moves.
    around: bool,

    pub menu: Option<Menu>,
    /// The control the keyboard is on, if it is on one.
    pub focus: Focus,
    pub asks: Option<ask::Ask>,
    pub keys: Keys,
    pub shortcuts: bool,
    pub rebind: Option<Action>,
    pub picker: Option<Picker<Ink>>,
    pub letters: Option<Letters>,
    /// What is looked for in the languages, while they are open.
    pub tongues: Option<String>,
    pub fonts: Vec<String>,
    pub models: Vec<(String, u64, bool)>,
    pub models_open: bool,
    /// Four margins instead of one.
    pub sides: bool,
    pub exporting: Option<Job>,
    pub exported: Option<PathBuf>,
    /// Where to, if it was said.
    pub out: Option<PathBuf>,
    pub weighed: Option<Weight>,
    pub(super) weighing: Option<(Arc<Project>, Arc<AtomicBool>)>,
    /// As it was just said here, which the settings do not have yet.
    pub(super) copy: Option<bool>,
    /// Which one of several goes out now.
    pub batch: Option<outgoing::Batch>,
    /// The other formats it goes out in.
    pub also: Vec<&'static str>,
    pub captioning: Option<Job>,
    /// The captions of a file, while it is asked what to do with the others.
    pub(super) brought: Vec<Cue>,
    /// Who is in front of the webcam is being told apart.
    pub matting: Option<Job>,
    pub room: RoomNeeds,
    pub toast: Option<Toast>,
    sounds: RefCell<std::collections::HashMap<String, u64>>,
    /// The caption that is picked, before anything was typed in it.
    line_was: RefCell<Option<(usize, Caption)>>,
    /// The video of the camera and how wide it is for its height.
    pub camera_shape: (PathBuf, f32),
    pub wallpapers: Vec<PathBuf>,

    inbox: Arc<Mutex<Vec<Reply>>>,
    effects: Vec<Effect>,
    follow: bool,
    settings_stamp: Option<SystemTime>,
}

/// What a new caption says until it is written.
pub(super) fn unwritten() -> &'static str {
    tr("Texto", "Text")
}

/// There are captions now: they are seen, and with a look if they had none.
pub(super) fn dress(c: &mut Captions) {
    c.on = true;
    if c.size <= 0.0 {
        c.size = 0.05;
    }
    if c.color.is_empty() {
        c.color = "#ffffffff".into();
    }
    if c.entrance.is_empty() {
        c.entrance = "fade".into();
    }
}

fn stamp() -> Option<SystemTime> {
    std::fs::metadata(settings::path()).and_then(|m| m.modified()).ok()
}

/// How much the preview is worth.
const QUALITY: &str = "recorder.editor.preview";

fn own_quality() -> Quality {
    Quality::of(settings::current().s(QUALITY).as_str())
}

fn own_keys() -> Keys {
    Keys::read(settings::current().s(super::keys::SETTING).as_str())
}

/// As the export will be, at the size of the recording: a small export is not
/// seen small.
fn whole_size(mut p: Project) -> Arc<Project> {
    let (w, h) = (p.export.width, p.export.height);
    if w > 0 && h > 0 {
        p.frame.aspect = w as f32 / h as f32;
    }
    (p.export.width, p.export.height) = (0, 0);
    // A GIF is made small on its own.
    p.export.format = "mp4".into();
    Arc::new(p)
}

/// Something shows up: its way in starts (`editor::view::coming`).
pub fn coming(name: &str) {
    tween::glide(&format!("editor/{name}"), 0.0, 1.0, crate::editor::view::COME);
}

/// With whatever the desktop opens it.
fn show_file(p: &Path) {
    if !crate::services::guard::side_effects_allowed(&format!("xdg-open {}", p.display())) {
        return;
    }
    let child = crate::services::util::command("xdg-open").arg(p).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).spawn();
    if let Ok(mut c) = child {
        std::thread::spawn(move || c.wait());
    }
}

/// Only one window works on a project: two would write over each other.
fn alone(dir: &Path) -> Result<std::fs::File, String> {
    use std::os::fd::AsRawFd;
    let f = std::fs::File::open(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    match unsafe { libc::flock(f.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } {
        0 => Ok(f),
        _ => Err(tr("Ya está abierto", "It's already open").into()),
    }
}

impl Studio {
    pub fn new(follow: bool) -> Self {
        Studio {
            win: WindowState { active: true, ..Default::default() },
            ui: Cell::new(1.0),
            lane_w: Cell::new(900.0),
            lanes_at: Cell::default(),
            stage_at: Cell::default(),
            screen: Cell::new(Screen { width: SIZE.0, height: SIZE.1 }),
            plan: RefCell::default(),
            library: true,
            shelf: Shelf::default(),
            looks: Default::default(),
            missing: Vec::new(),
            #[cfg(test)]
            sent: Default::default(),
            dir: None,
            _lock: None,
            p: Arc::default(),
            hist: History::default(),
            dirty: None,
            on_disk: Default::default(),
            watch: None,
            // Unit tests never look at the user's files.
            _settings: if settings::live() { library::Watch::of(&settings::path(), super::wake) } else { None },
            sel: Sel::None,
            tab: Tab::Background,
            panel: true,
            at: 0.0,
            playing: false,
            preview: RefCell::default(),
            typed: RefCell::default(),
            shot: None,
            line: Line::default(),
            fitted: false,
            held: None,
            lane_x: 0.0,
            over: None,
            over_ruler: false,
            over_free: None,
            over_line: None,
            over_bare: None,
            pressed: None,
            mark: Cell::new(None),
            grip: None,
            over_grip: None,
            crop: None,
            cropping: Cropping::default(),
            quality: own_quality(),
            silences: None,
            around: false,
            menu: None,
            focus: Focus::default(),
            asks: None,
            keys: own_keys(),
            shortcuts: false,
            rebind: None,
            picker: None,
            letters: None,
            tongues: None,
            fonts: Vec::new(),
            models: Vec::new(),
            models_open: false,
            sides: false,
            exporting: None,
            exported: None,
            out: None,
            weighed: None,
            weighing: None,
            copy: None,
            batch: None,
            also: Vec::new(),
            captioning: None,
            brought: Vec::new(),
            matting: None,
            room: RoomNeeds::default(),
            toast: None,
            sounds: RefCell::default(),
            line_was: RefCell::default(),
            camera_shape: (PathBuf::new(), 16.0 / 9.0),
            wallpapers: crate::editor::app::wallpapers(&settings::current()),
            inbox: Arc::default(),
            effects: Vec::new(),
            follow,
            settings_stamp: stamp(),
        }
    }

    /// Work on `dir`, with the project it has.
    pub fn open(&mut self, dir: PathBuf, p: Project) -> Result<(), String> {
        let lock = if cfg!(test) { None } else { Some(alone(&dir)?) };
        self.close_project();
        media::forget();
        self.shelf.note(&dir);
        self.watch = self.watched(&dir);
        let first = p.fresh;
        self.p = Arc::new(Project { fresh: false, ..p.clone() });
        self.on_disk = (Arc::new(p), library::stamp(&dir));
        (self.dir, self._lock) = (Some(dir), lock);
        self.hist = History::default();
        (self.sel, self.at, self.playing, self.crop) = (Sel::None, 0.0, false, None);
        self.weighed = None;
        (self.line, self.held, self.grip) = (Line::default(), None, None);
        (self.out, self.exported) = (None, None);
        self.library = false;
        self.forget_deleted();
        self.look_for_clips();
        self.looks.open = false;
        self.looks.read();
        self.show_changes();
        self.preview.borrow_mut().seek(0.0);
        if first {
            self.first_look();
        }
        self.want_weight();
        if let Some(d) = self.dir.as_ref().filter(|d| library::was_broken(d)) {
            let text = tr("El proyecto “{}” estaba dañado: empieza de nuevo", "The project “{}” was damaged and starts over");
            self.say(text.replace("{}", &library::name(d)), true);
        }
        let files: std::collections::BTreeSet<String> = self.p.sounds.iter().map(|s| s.file.clone()).collect();
        if !files.is_empty() {
            // How far their ends can go.
            self.work(move |tell| {
                for f in files {
                    if let Ok(len) = library::sound_len(Path::new(&f)) {
                        tell(Reply::SoundLen(f, len));
                    }
                }
            });
        }
        Ok(())
    }

    /// A recording nobody has opened yet: the zooms of its clicks are put, as
    /// one step there is a way back from. It is never done again.
    fn first_look(&mut self) {
        // Recorded before there was a choice, but nobody has seen it move.
        if self.p.motion.is_empty() {
            self.p = Arc::new(Project { motion: super::motion(), ..(*self.p).clone() });
        }
        if settings::current().b("recorder.zoom.auto") {
            let mut p = (*self.p).clone();
            for c in self.p.clips.iter().filter(|c| c.cursor) {
                let found = super::suggest(&p, c.id, super::close());
                cut::suggest(&mut p, c.id, found);
            }
            self.put("suggest", p);
        }
        // Even if there were none, it is written down that it was looked at.
        self.changed();
    }

    /// The recordings, to begin with.
    pub fn look(&mut self) {
        self.library = true;
        self.look_at_shelf();
    }

    pub fn failed(&mut self, e: String) {
        self.look();
        self.say(e, true);
    }

    /// What is open is written down and let go of.
    fn close_project(&mut self) {
        if let Some(j) = self.captioning.take() {
            j.stop.store(true, Ordering::Relaxed);
        }
        self.close_silences();
        if let Some(j) = self.matting.take() {
            j.stop.store(true, Ordering::Relaxed);
        }
        self.room = RoomNeeds::default();
        self.let_go();
        (self.preview, self.typed) = Default::default();
        (self.shot, self.dir, self._lock, self.playing) = (None, None, None, false);
        self.watch = None;
    }

    /// The last time it is written: what was deleted is gone for good.
    fn let_go(&mut self) {
        let was = self.p.clone();
        self.forget_deleted();
        if was != self.p {
            self.dirty.get_or_insert_with(Instant::now);
        }
        self.write();
    }

    pub fn title(&self) -> String {
        match &self.dir {
            Some(d) if !self.library => library::name(d),
            Some(d) if self.shelf.adding => tr("Agregar a “{}”", "Add to “{}”").replace("{}", &library::name(d)),
            _ => tr("Grabaciones", "Recordings").into(),
        }
    }

    // ------------------------------------------------------------ work

    /// Do something slow on a thread; its replies come to `arrived`.
    pub(super) fn work(&self, f: impl FnOnce(&dyn Fn(Reply)) + Send + 'static) {
        let inbox = self.inbox.clone();
        #[cfg(test)]
        self.sent.set(self.sent.get() + 1);
        if cfg!(test) {
            return;
        }
        std::thread::spawn(move || {
            f(&|r| {
                inbox.lock().unwrap_or_else(|e| e.into_inner()).push(r);
                super::wake();
            })
        });
    }

    pub(super) fn say(&mut self, text: impl Into<String>, error: bool) {
        self.toast = Some(Toast { text: text.into(), error });
        coming("toast");
        self.effects.push(Effect::Timer { id: "toast", ms: TOAST_MS });
    }

    pub(super) fn effects_push(&mut self, e: Effect) {
        self.effects.push(e);
    }

    pub(super) fn focus(&mut self, field: &str, all: bool) {
        self.effects.push(Effect::Focus { window: WINDOW.into(), field: field.into(), all });
    }

    // ------------------------------------------------------------ the project

    /// The project is `p` now, by `step` (undo goes back from it).
    pub(super) fn put(&mut self, step: &str, p: Project) {
        if p == *self.p {
            return;
        }
        self.hist.note(&self.p, step, Instant::now());
        self.around |= !self.playing && p.frame != self.p.frame;
        self.p = Arc::new(p);
        self.changed();
    }

    pub fn edit(&mut self, step: &str, f: impl FnOnce(&mut Project)) {
        let mut p = (*self.p).clone();
        f(&mut p);
        self.put(step, p);
    }

    fn changed(&mut self) {
        self.fix_sel();
        self.at = self.at.clamp(0.0, cut::length(&self.p));
        let first = *self.dirty.get_or_insert_with(Instant::now);
        if first.elapsed().as_millis() > SAVE_LATEST_MS {
            self.write();
        } else {
            self.effects.push(Effect::Timer { id: "save", ms: SAVE_MS });
        }
        self.look_for_clips();
        self.show_changes();
        self.want_weight();
    }

    /// To disk, if there is something new.
    pub fn write(&mut self) {
        if self.dirty.take().is_none() {
            return;
        }
        self.take_in();
        let Some(dir) = &self.dir else { return };
        match library::write(dir, &self.p) {
            Ok(()) => {
                self.on_disk = (self.p.clone(), library::stamp(dir));
                // The next recording starts like it.
                if let Some(s) = looks::Store::own() {
                    s.remember(&self.p);
                }
            }
            Err(e) => {
                self.dirty = Some(Instant::now());
                self.say(e, true);
            }
        }
    }

    fn watched(&self, dir: &Path) -> Option<library::Watch> {
        if cfg!(test) {
            return None;
        }
        let inbox = self.inbox.clone();
        library::Watch::new(dir, move || {
            inbox.lock().unwrap_or_else(|e| e.into_inner()).push(Reply::Written);
            super::wake();
        })
    }

    /// Somebody else wrote the file (`nosbar rec captions` does): what they
    /// changed comes in, as one more step.
    pub(super) fn take_in(&mut self) {
        let Some(dir) = &self.dir else { return };
        let now = library::stamp(dir);
        if now.is_none() || now == self.on_disk.1 {
            return;
        }
        // Half a file, or one of another program: ours stays.
        let theirs = std::fs::read(dir.join(crate::services::recorder::project::FILE)).ok().and_then(|b| serde_json::from_slice::<Project>(&b).ok());
        let Some(theirs) = theirs.filter(|p| !p.clips.is_empty()) else {
            self.on_disk.1 = now;
            return;
        };
        // A recording with another name is not a step: going back would point
        // at where it was.
        for (old, new) in library::moves(&self.on_disk.0, &theirs) {
            self.follow_name(&old, &new);
        }
        let p = library::merged(&self.on_disk.0, &self.p, &theirs);
        self.on_disk = (Arc::new(theirs), now);
        if p == *self.p {
            return;
        }
        self.hist.note(&self.p, "outside", Instant::now());
        self.p = Arc::new(p);
        // What was being dragged was of the project as it was.
        (self.held, self.grip) = (None, None);
        self.hist.hold(false);
        self.fix_sel();
        self.at = self.at.clamp(0.0, cut::length(&self.p));
        if self.p != self.on_disk.0 {
            self.dirty = Some(Instant::now());
            self.effects.push(Effect::Timer { id: "save", ms: SAVE_MS });
        }
        self.look_for_clips();
        self.show_changes();
    }

    /// Which videos are not where the project says. The preview is told: it
    /// may have found nothing before.
    pub(super) fn look_for_clips(&mut self) {
        let gone: Vec<u32> = self.p.clips.iter().filter(|c| !library::video(c).is_file()).map(|c| c.id).collect();
        if gone != self.missing {
            self.missing = gone;
            self.preview = RefCell::default();
            media::forget();
            self.show_changes();
            self.preview.borrow_mut().play(self.playing, self.at);
        }
    }

    /// The logs changed: the preview has them too.
    pub(super) fn read_keys_again(&mut self) {
        (self.preview, self.typed) = Default::default();
        self.show_changes();
        self.preview.borrow_mut().play(self.playing, self.at);
    }

    /// The clip that should be seen now, if its video is not there.
    pub fn hole(&self) -> Option<&Clip> {
        let id = self.p.timeline[cut::at(&self.p, self.at)?.0].clip;
        self.p.clips.iter().find(|c| c.id == id && self.missing.contains(&id))
    }

    /// The clip `id` is this file now: in every step there is to go back to,
    /// because the other one is nowhere.
    pub(super) fn found(&mut self, id: u32, file: &Path, new: &Clip) {
        let set = |p: &mut Project| cut::refit(p, id, file, new);
        self.hist.rewrite(set);
        let mut p = (*self.p).clone();
        if set(&mut p) {
            self.p = Arc::new(p);
            self.look_for_clips();
            self.changed();
        }
    }

    /// A recording that is used here is called `new`, now and in every step
    /// there is to go back to.
    fn follow_name(&mut self, old: &str, new: &str) {
        self.hist.rewrite(|p| library::moved(p, old, new));
        for p in [&mut self.on_disk.0, &mut self.p] {
            let mut q = (**p).clone();
            if library::moved(&mut q, old, new) {
                *p = Arc::new(q);
            }
        }
        self.look_for_clips();
        self.show_changes();
    }

    pub(super) fn renamed(&mut self, old: &Path, new: &Path) {
        self.follow_name(&old.to_string_lossy(), &new.to_string_lossy());
        if self.dir.as_deref() == Some(old) {
            // Its file came along, with the names already right.
            self.dir = Some(new.to_path_buf());
            self.on_disk.1 = library::stamp(new);
        }
    }

    /// What the preview draws: without the zoom that is being aimed, and
    /// whole while it is cropped.
    pub fn seen(&self) -> Arc<Project> {
        if self.crop.is_some() {
            let mut p = (*self.p).clone();
            p.frame.crop = [0.0, 0.0, 1.0, 1.0];
            p.frame.pad = [0.0; 4];
            (p.frame.radius, p.frame.shadow, p.frame.aspect) = (0.0, 0.0, 0.0);
            // The recording, in its own shape.
            (p.export.width, p.export.height) = (0, 0);
            p.zooms.clear();
            p.annots.clear();
            p.camera.show = false;
            return whole_size(p);
        }
        if self.around {
            let mut p = (*self.p).clone();
            p.zooms.clear();
            p.moments.clear();
            return whole_size(p);
        }
        match self.aimed() {
            Some(i) => {
                let mut p = (*self.p).clone();
                p.zooms.remove(i);
                // Nor the webcam over all of it.
                p.moments.clear();
                if p.frame.layout == layout::FILL {
                    // All of it is there to be aimed at.
                    p.frame.layout = layout::FIT.into();
                }
                whole_size(p)
            }
            None if self.p.export.width == 0 && self.p.export.height == 0 && !self.p.export.is_gif() => self.p.clone(),
            None => whole_size((*self.p).clone()),
        }
    }

    /// The zoom whose place is shown over the whole picture.
    pub fn aimed(&self) -> Option<usize> {
        match self.sel {
            Sel::Zoom(i) if !self.playing && self.p.zooms.get(i).is_some_and(|z| !z.follow) => {
                let z = &self.p.zooms[i];
                let (n, c) = cut::at(&self.p, self.at)?;
                let on = self.p.timeline[n].clip == z.clip && c >= z.at as f64 && c <= (z.at + z.len) as f64;
                on.then_some(i)
            }
            _ => None,
        }
    }

    fn show_changes(&mut self) {
        let seen = self.seen();
        self.preview.borrow_mut().set(seen, self.p.clone());
        // Ready by the time it plays.
        if !cfg!(test) {
            clean::want(&self.p.clips);
        }
        self.look_at_camera();
        self.look_at_room(false);
    }

    /// What the background of the webcam needs is made next to the rest,
    /// which goes on. The model is only downloaded if somebody asked: `get`.
    fn look_at_room(&mut self, get: bool) {
        self.room.model = matte::MODEL.here();
        if !matte::wanted(&self.p) {
            self.room.missing = false;
            self.matting.iter().for_each(|j| j.stop.store(true, Ordering::Relaxed));
            return;
        }
        let all = unmatted(&self.p);
        self.room.missing = !all.is_empty();
        if all.is_empty() || self.matting.is_some() || !(get || self.room.model && !self.room.failed) {
            return;
        }
        self.room.failed = false;
        let job = Job { done: 0.0, since: Instant::now(), stop: Arc::default() };
        let stop = job.stop.clone();
        self.matting = Some(job);
        self.work(move |tell| {
            let last = std::cell::Cell::new(-1.0f32);
            let progress = |v: f32| {
                if v - last.get() >= 0.004 || v >= 1.0 {
                    last.set(v);
                    tell(Reply::Matting(stop.clone(), v));
                }
            };
            let made = matte::prepare(&all, get, &progress, &stop);
            tell(Reply::Matted(stop.clone(), made));
        });
    }

    fn set_room(&mut self, v: &'static str) {
        // By hand it is tried again, and the model may be downloaded: it is
        // said how big it is where it is picked.
        self.edit("st_cam_room", |p| p.camera.room = v.into());
        self.look_at_room(true);
    }

    /// The bubble that is no circle has the shape of its video.
    fn look_at_camera(&mut self) {
        let of = |c: &Clip| Path::new(&c.dir).join("camera.mkv");
        let own = || self.p.clips.iter().find(|c| c.camera).map(of);
        let file = match self.p.camera.file.as_str() {
            "" => own(),
            f => Some(f.into()),
        };
        let Some(file) = file.filter(|f| *f != self.camera_shape.0) else { return };
        self.camera_shape.0.clone_from(&file);
        self.work(move |tell| {
            if let Ok(c) = probe(&file) {
                tell(Reply::CameraShape(file, c.width.max(1) as f32 / c.height.max(1) as f32));
            }
        });
    }

    fn fix_sel(&mut self) {
        let p = &self.p;
        let ok = match self.sel {
            Sel::None => true,
            Sel::Piece(i) => i < p.timeline.len(),
            Sel::Zoom(i) => i < p.zooms.len(),
            Sel::Moment(i) => i < p.moments.len() && super::moments::any(p),
            Sel::Annot(i) => i < p.annots.len(),
            Sel::Line(i) => i < p.captions.lines.len(),
            Sel::Sound(i) => i < p.sounds.len(),
            Sel::Key { .. } => self.stroke(self.sel).is_some(),
        };
        if !ok {
            self.sel = Sel::None;
        }
    }

    pub(super) fn select(&mut self, s: Sel) {
        if s != Sel::None {
            self.close_silences();
        }
        if self.sel == s {
            return;
        }
        let aimed = (self.aimed(), std::mem::take(&mut self.around));
        self.sel = s;
        self.want_weight();
        (self.picker, self.letters) = (None, None);
        self.line_was.take();
        self.tongues = None;
        if aimed != (self.aimed(), false) {
            self.show_changes();
        }
    }

    /// Caption `i` before anything was typed in it, since it was picked or its
    /// time was changed.
    pub(super) fn line_was(&self, i: usize) -> Caption {
        let l = &self.p.captions.lines[i];
        let mut was = self.line_was.borrow_mut();
        match &*was {
            Some((n, w)) if *n == i && (w.clip, w.at, w.len) == (l.clip, l.at, l.len) => w.clone(),
            _ => was.insert((i, l.clone())).1.clone(),
        }
    }

    /// The playhead to `t`, playing on if it was.
    pub(super) fn go_to(&mut self, t: f64) {
        let aimed = (self.aimed(), std::mem::take(&mut self.around));
        self.at = t.clamp(0.0, cut::length(&self.p));
        if aimed != (self.aimed(), false) {
            self.show_changes();
        }
        self.preview.borrow_mut().seek(self.at);
    }

    /// A bit of what sounds where the playhead was taken to.
    pub(super) fn hear(&self) {
        if let Some(dir) = self.dir.as_ref().filter(|_| !self.playing) {
            super::sound::scrub(&self.p, dir, self.at);
        }
    }

    /// Only look at `t`: the playhead goes there with it.
    pub(super) fn show(&mut self, t: f64) {
        self.at = t.clamp(0.0, cut::length(&self.p));
        self.preview.borrow_mut().seek(self.at);
    }

    pub(super) fn play(&mut self, on: bool) {
        let on = on && !self.p.timeline.is_empty() && self.crop.is_none();
        let aimed = (self.aimed(), std::mem::take(&mut self.around));
        self.playing = on;
        // Another model may have been picked since the last change.
        if on && !cfg!(test) {
            clean::want(&self.p.clips);
        }
        if on && self.at >= cut::length(&self.p) - 20.0 {
            self.at = 0.0;
        }
        if aimed != (self.aimed(), false) {
            self.show_changes();
        }
        self.preview.borrow_mut().play(on, self.at);
    }

    /// The preview is made no larger than it is seen.
    pub fn fit_preview(&self, size: (u32, u32)) {
        let mut preview = self.preview.borrow_mut();
        preview.quality(self.quality);
        preview.fit(size);
    }

    fn set_quality(&mut self, q: Quality) {
        self.quality = q;
        self.write_setting(QUALITY, q.id().into());
    }

    /// How many there are of what is picked, that go all at once.
    pub fn on_lane(&self) -> usize {
        let p = &self.p;
        match self.sel {
            Sel::Zoom(_) => p.zooms.len(),
            Sel::Moment(_) => p.moments.len(),
            Sel::Annot(_) => p.annots.len(),
            Sel::Line(_) => p.captions.lines.len(),
            Sel::Sound(_) => p.sounds.len(),
            _ => 0,
        }
    }

    /// What takes all of them, if there are more than one.
    fn rest(&self) -> Option<Action> {
        (self.on_lane() > 1).then_some(Action::Empty)
    }

    fn empty_lane(&mut self) {
        let sel = self.sel;
        self.edit("empty", |p| match sel {
            Sel::Zoom(_) => p.zooms.clear(),
            Sel::Moment(_) => p.moments.clear(),
            Sel::Annot(_) => p.annots.clear(),
            Sel::Line(_) => p.captions.lines.clear(),
            Sel::Sound(_) => p.sounds.clear(),
            _ => {}
        });
    }

    /// Something that was held is let go of.
    pub(super) fn settle(&mut self) {
        self.show_changes();
    }

    fn undo(&mut self, back: bool) {
        let to = if back { self.hist.undo(&self.p) } else { self.hist.redo(&self.p) };
        if let Some(p) = to {
            self.p = p;
            (self.picker, self.letters) = (None, None);
            self.line_was.take();
            self.tongues = None;
            self.changed();
            self.follow();
        }
    }

    pub fn fps(&self) -> f64 {
        let id = cut::at(&self.p, self.at).map(|(i, _)| self.p.timeline[i].clip);
        let fps = self.p.clips.iter().find(|c| Some(c.id) == id).map_or(60.0, |c| f64::from(c.fps));
        fps.clamp(10.0, 60.0)
    }

    pub(super) fn sound_len(&self, file: &str) -> u64 {
        self.sounds.borrow().get(file).copied().unwrap_or(u64::MAX / 4)
    }

    // ------------------------------------------------------------ actions

    /// What can be done with what is picked, for its menu.
    pub fn offers(&self) -> Vec<Action> {
        use Action::*;
        match self.sel {
            Sel::None => {
                let mut all = vec![Split, Freeze, Silences, Zoom, Text, Arrow, Image, Blur, Write, Sound, Clip];
                if super::moments::any(&self.p) {
                    all.insert(4, Webcam);
                }
                all
            }
            Sel::Piece(i) if cut::is_still(&self.p, i) => vec![Split, Duplicate, MoveBack, MoveOn, Delete],
            Sel::Piece(_) => vec![Split, Freeze, Duplicate, Slower, Faster, Normal, MoveBack, MoveOn, Mute, Delete],
            Sel::Zoom(i) => {
                let mut v = vec![Duplicate, Delete];
                if self.p.zooms[i].auto {
                    v.insert(0, Keep);
                }
                if self.p.zooms.iter().any(|z| z.auto) {
                    v.extend([KeepAll, DropAll]);
                }
                v.extend(self.rest());
                v
            }
            Sel::Annot(_) | Sel::Line(_) | Sel::Moment(_) => [Duplicate, MoveBack, MoveOn, Delete].into_iter().chain(self.rest()).collect(),
            Sel::Sound(_) => [Duplicate, Mute, MoveBack, MoveOn, Delete].into_iter().chain(self.rest()).collect(),
            Sel::Key { .. } => vec![HideKey, Delete, DropKeys],
        }
    }

    /// It would do something now.
    pub fn can(&self, a: Action) -> bool {
        use Action::*;
        if a.group() == Group::Library {
            return match a {
                New | Import | Search | MarkAll => self.library,
                MoveTo => !self.shelf.chosen().is_empty(),
                AddOpen => self.dir.is_some() && self.shelf.picked().is_some(),
                _ => self.shelf.picked().is_some(),
            };
        }
        let line = !self.p.timeline.is_empty() && !self.library;
        match a {
            Export if self.library => self.exporting.is_none() && !self.shelf.chosen().is_empty(),
            Export => line && !self.holed(),
            Undo => !self.library && self.hist.can_undo(),
            Redo => !self.library && self.hist.can_redo(),
            Duplicate if self.library => self.shelf.picked().is_some(),
            Delete if self.library => !self.shelf.chosen().is_empty(),
            Looks if self.library => self.shelf.picked().is_some() && !self.looks.none(),
            Delete => match self.sel {
                Sel::None => false,
                // The last one stays: there would be nothing to see.
                Sel::Piece(_) => self.p.timeline.len() > 1,
                _ => true,
            },
            MoveBack if matches!(self.sel, Sel::Piece(0)) => false,
            MoveOn if matches!(self.sel, Sel::Piece(i) if i + 1 == self.p.timeline.len()) => false,
            // They are when they were pressed.
            Duplicate | MoveBack | MoveOn if matches!(self.sel, Sel::Key { .. }) => false,
            HideKey => matches!(self.sel, Sel::Key { .. }),
            DropKeys => line && !self.strokes().is_empty(),
            Duplicate | MoveBack | MoveOn => self.sel != Sel::None && line,
            Freeze => line && cut::at(&self.p, self.at).is_some_and(|x| !cut::is_still(&self.p, x.0)),
            // It neither moves nor sounds.
            Slower | Faster | Normal | Mute if self.piece().is_some_and(|i| cut::is_still(&self.p, i)) && !matches!(self.sel, Sel::Sound(_)) => false,
            Mute => matches!(self.sel, Sel::Piece(_) | Sel::Sound(_)),
            Keep => matches!(self.sel, Sel::Zoom(i) if self.p.zooms.get(i).is_some_and(|z| z.auto)),
            KeepAll | DropAll => self.p.zooms.iter().any(|z| z.auto),
            Webcam => line && super::moments::any(&self.p),
            Empty => line && self.on_lane() > 0,
            MarkNone => line && self.marks().is_some(),
            Suggest => line && self.p.clips.iter().any(|c| c.cursor),
            Silences => line && self.has_silences(),
            CameraRoom => line && self.p.camera.show && (!self.p.camera.file.is_empty() || self.p.clips.iter().any(|c| c.camera)),
            Library | Close | Full | Sharpness | Keys | Menu | Settings => true,
            _ => line,
        }
    }

    /// Some of the video cannot be made: its clip is not there.
    pub fn holed(&self) -> bool {
        self.p.timeline.iter().any(|x| self.missing.contains(&x.clip))
    }

    /// What is picked is not heard: `Mute` gives it back.
    pub fn muted(&self) -> bool {
        match self.sel {
            Sel::Piece(i) => self.p.timeline.get(i).is_some_and(|x| x.system_volume <= 0.0 && x.mic_volume <= 0.0),
            Sel::Sound(i) => self.p.sounds.get(i).is_some_and(|s| s.volume <= 0.0),
            _ => false,
        }
    }

    /// What is picked is a key that is not seen.
    pub fn hidden(&self) -> bool {
        self.stroke(self.sel).is_some_and(|s| s.hidden)
    }

    /// The icon of `a` now: what goes both ways says what it would do, and
    /// the panel, if it is there.
    pub fn icon(&self, a: Action) -> &'static str {
        match a {
            Action::Play if self.playing => super::PAUSE,
            Action::Mute if self.muted() => ic::VOLUME,
            Action::Panel if !self.panel => ic::PANEL_CLOSED,
            Action::Full if self.win.fullscreen => ic::FULLSCREEN_EXIT,
            Action::HideKey if self.hidden() => super::EYE,
            a => a.icon(),
        }
    }

    pub fn name(&self, a: Action) -> &'static str {
        match a {
            Action::Mute if self.muted() => tr("Activar sonido", "Unmute"),
            Action::HideKey if self.hidden() => tr("Mostrar", "Show"),
            a => a.name(),
        }
    }

    /// The piece that speed and the like are for.
    fn piece(&self) -> Option<usize> {
        match self.sel {
            Sel::Piece(i) => Some(i),
            _ => cut::at(&self.p, self.at).map(|x| x.0),
        }
    }

    pub(super) fn act(&mut self, a: Action) {
        use Action::*;
        self.menu = None;
        if !self.can(a) {
            return;
        }
        if self.crop.is_some() && !matches!(a, Close | Full | Keys) {
            self.end_crop(true);
        }
        let frame = 1000.0 / self.fps();
        match a {
            Play => {
                self.play(!self.playing);
                if !self.playing {
                    self.follow();
                }
            }
            FrameBack | FrameOn => {
                self.play(false);
                self.go_to(((self.at / frame).round() + if a == FrameOn { 1.0 } else { -1.0 }) * frame);
                self.hear();
                self.follow();
                self.keep_up();
            }
            Back | On | Home | End => {
                self.go_to(match a {
                    Back => self.at - 1000.0,
                    On => self.at + 1000.0,
                    Home => 0.0,
                    _ => cut::length(&self.p),
                });
                self.follow();
                self.keep_up();
            }
            Here => self.pick_here(),
            Before | After => self.pick_beside(a == After),
            LaneUp | LaneDown => self.pick_lane(a == LaneDown),
            Split => {
                let mut p = (*self.p).clone();
                if let Some(i) = cut::split(&mut p, self.at) {
                    self.put("split", p);
                    self.select(Sel::Piece(i));
                }
            }
            Freeze => {
                self.play(false);
                let mut p = (*self.p).clone();
                if let Some(i) = cut::freeze(&mut p, self.at, cut::FREEZE) {
                    self.put("freeze", p);
                    // On it, for what is put next to be there.
                    self.go_to(cut::spans(&self.p)[i].0);
                    self.select(Sel::Piece(i));
                }
            }
            TrimStart | TrimEnd => {
                let Some((i, c)) = cut::at(&self.p, self.at) else { return };
                let start = cut::spans(&self.p)[i].0;
                self.edit("trim to", |p| cut::trim(p, i, a == TrimStart, c));
                self.go_to(if a == TrimStart { start } else { self.at });
            }
            MarkIn | MarkOut => self.put_mark(a == MarkOut, self.at, a.id()),
            MarkNone => self.edit("mark", |p| p.export.range = None),
            Delete if self.library => self.shelf.ask_delete(),
            Delete => {
                if self.playing {
                    self.follow();
                }
                self.delete();
            }
            Duplicate if self.library => self.copy_picked(),
            Duplicate => self.duplicate(),
            Undo | Redo => self.undo(a == Undo),
            Slower | Faster | Normal => {
                const STEPS: [f32; 11] = [0.25, 0.5, 0.75, 1.0, 1.25, 1.5, 2.0, 3.0, 4.0, 6.0, 8.0];
                let Some(i) = self.piece() else { return };
                let now = self.p.timeline[i].speed;
                let to = match a {
                    Normal => Some(1.0),
                    Faster => STEPS.iter().copied().find(|s| *s > now + 0.01),
                    _ => STEPS.iter().rev().copied().find(|s| *s < now - 0.01),
                };
                if let Some(to) = to {
                    self.edit("speed", |p| cut::set_speed(p, i, to));
                }
            }
            MoveBack | MoveOn => self.nudge(a == MoveOn),
            Mute => match self.sel {
                Sel::Piece(i) => self.edit("mute", |p| {
                    let x = &mut p.timeline[i];
                    let on = x.system_volume > 0.0 || x.mic_volume > 0.0;
                    (x.system_volume, x.mic_volume) = if on { (0.0, 0.0) } else { (1.0, 1.0) };
                }),
                Sel::Sound(i) => self.edit("mute", |p| {
                    let s = &mut p.sounds[i];
                    s.volume = if s.volume > 0.0 { 0.0 } else { 1.0 };
                }),
                _ => {}
            },
            Keep => {
                if let Sel::Zoom(i) = self.sel {
                    self.edit("keep", |p| p.zooms[i].auto = false);
                }
            }
            KeepAll => self.edit("keep", |p| p.zooms.iter_mut().for_each(|z| z.auto = false)),
            DropAll => self.edit("drop", |p| p.zooms.retain(|z| !z.auto)),
            CameraRoom => {
                self.to_tab(Tab::Camera);
                self.set_room(match self.p.camera.room.as_str() {
                    "blur" => "none",
                    "none" => "",
                    _ => "blur",
                });
            }
            HideKey => self.hide_key(),
            DropKeys => self.ask(ask::Ask::DropKeys),
            Empty => self.empty_lane(),
            Zoom => self.zoom_here(self.at, None),
            Webcam => self.moment_here(self.at),
            Suggest => {
                let (p, scale) = (self.p.clone(), super::close());
                self.work(move |tell| {
                    for c in p.clips.iter().filter(|c| c.cursor) {
                        tell(Reply::Suggested(c.id, super::suggest(&p, c.id, scale)));
                    }
                });
            }
            Silences => self.show_silences(),
            Text => self.annotate(AnnotKind::Text, String::new()),
            Arrow => self.annotate(AnnotKind::Arrow, String::new()),
            Blur => self.annotate(AnnotKind::Blur, String::new()),
            Image => self.choose(For::Image),
            Sound => self.choose(For::Sound),
            Clip => {
                self.play(false);
                self.shelve_to_add();
            }
            Captions => self.to_tab(Tab::Captions),
            Looks => self.show_looks(),
            Write => self.write_here(self.at),
            CaptionsFile => self.choose(For::Captions),
            Export if self.tab == Tab::Export && self.sel == Sel::None && self.panel => self.export(),
            Export if self.library => self.export_chosen(),
            Export => self.to_tab(Tab::Export),
            Closer | Further => {
                let x = self.middle();
                self.zoom_line(if a == Closer { 1.5 } else { 1.0 / 1.5 }, x, true);
            }
            Fit => self.fit_line(),
            Panel => self.panel = !self.panel,
            Sharpness => {
                let n = Quality::ALL.iter().position(|q| *q == self.quality).unwrap_or(0);
                self.set_quality(Quality::ALL[(n + 1) % Quality::ALL.len()]);
                self.say(format!("{}: {}", tr("Vista previa", "Preview"), super::view::quality_name(self.quality)), false);
            }
            Full => self.effects.push(Effect::Window { window: WINDOW, action: WindowAction::Fullscreen }),
            Library if self.library => {
                if self.dir.is_some() {
                    self.library = false;
                }
            }
            Library => {
                self.play(false);
                self.shelve();
            }
            Menu => {
                let at = self.menu_place();
                self.open_menu(at);
            }
            Keys => {
                self.shortcuts = !self.shortcuts;
                self.rebind = None;
                coming("keys");
            }
            // The bar has them: it opens its window on the recorder's page.
            Settings => {
                if let Err(e) = super::launch(&["settings", "open", "recorder"]) {
                    eprintln!("nosbar: rec: {e}");
                }
            }
            Close => self.quit(),
            Open => self.open_picked(),
            AddOpen => self.add_picked(),
            New => self.record(),
            Import => self.choose(For::Import),
            Rename => self.shelf.start_name().into_iter().for_each(|f| self.focus(&f, true)),
            Search => self.focus("st_search", true),
            Mark => self.shelf.mark_picked(),
            MarkAll => self.shelf.mark_all(),
            MoveTo => {
                self.ask_where();
                self.focus("st_folder", true);
            }
        }
    }

    /// Close the window, unless there is something to lose.
    pub(super) fn quit(&mut self) {
        if self.exporting.is_some() {
            self.ask(ask::Ask::Close);
        } else {
            self.leave();
        }
    }

    pub(super) fn leave(&mut self) {
        self.let_go();
        if let Some(j) = &self.exporting {
            // Not half a video under its name.
            j.stop.store(true, Ordering::Relaxed);
            for _ in 0..40 {
                let done = self.inbox.lock().unwrap_or_else(|e| e.into_inner()).iter().any(|r| matches!(r, Reply::Exported(_)));
                if done {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(25));
            }
        }
        for j in [&self.captioning, &self.matting].into_iter().flatten() {
            j.stop.store(true, Ordering::Relaxed);
        }
        self.effects.push(Effect::Quit);
    }

    pub(super) fn to_tab(&mut self, t: Tab) {
        self.close_silences();
        self.end_crop(true);
        self.select(Sel::None);
        (self.tab, self.panel, self.picker, self.letters) = (t, true, None, None);
        self.looks.open = false;
        (self.tongues, self.models_open) = (None, false);
        self.want_weight();
        if t == Tab::Captions {
            self.want_models();
        }
    }

    pub(super) fn want_models(&self) {
        if self.models.is_empty() {
            self.work(|tell| tell(Reply::Models(super::models())));
        }
    }

    fn delete(&mut self) {
        // Never something that is not there to be seen.
        if self.brought_up() {
            return;
        }
        let s = self.sel;
        self.edit("delete", |p| match s {
            Sel::Piece(i) => cut::remove_piece(p, i),
            Sel::Zoom(i) => drop(p.zooms.remove(i)),
            Sel::Moment(i) => drop(p.moments.remove(i)),
            Sel::Annot(i) => drop(p.annots.remove(i)),
            Sel::Line(i) => drop(p.captions.lines.remove(i)),
            Sel::Sound(i) => drop(p.sounds.remove(i)),
            Sel::Key { clip, at } => {
                p.keys.out.retain(|o| (o.clip, o.at) != (clip, at));
                p.keys.out.push(crate::services::recorder::project::KeyOut { clip, at, gone: true });
            }
            Sel::None => {}
        });
        // Not the next one, that was not asked for.
        self.select(Sel::None);
    }

    fn duplicate(&mut self) {
        let mut p = (*self.p).clone();
        let new = match self.sel {
            Sel::Piece(i) => {
                let x = p.timeline[i].clone();
                p.timeline.insert(i + 1, x);
                Sel::Piece(i + 1)
            }
            Sel::Zoom(i) => {
                // Right after it, as long as there is room for.
                let z = p.zooms[i].clone();
                let end = z.at + z.len;
                let clip = p.clips.iter().find(|c| c.id == z.clip).map_or(0, |c| c.len);
                let next = p.zooms.iter().filter(|o| o.clip == z.clip && o.at >= end).map(|o| o.at).min().unwrap_or(clip).min(clip);
                if next < end + cut::LEAST as u64 {
                    return;
                }
                p.zooms.push(crate::services::recorder::project::Zoom { at: end, len: z.len.min(next - end), auto: false, ..z });
                Sel::Zoom(p.zooms.len() - 1)
            }
            Sel::Moment(i) => match Studio::moment_again(&mut p, i) {
                Some(s) => s,
                None => return,
            },
            Sel::Annot(i) => {
                let a = p.annots[i].clone();
                let off = |v: f32| (v + 0.03).min(0.95);
                p.annots.push(Annot { x: off(a.x), y: off(a.y), ..a });
                Sel::Annot(p.annots.len() - 1)
            }
            Sel::Line(i) => {
                let l = p.captions.lines[i].clone();
                let clip = p.clips.iter().find(|c| c.id == l.clip).map_or(0, |c| c.len);
                let at = l.at + l.len;
                if at + cut::LEAST as u64 > clip {
                    return;
                }
                p.captions.lines.insert(i + 1, Caption { at, len: l.len.min(clip - at), own: true, ..l });
                Sel::Line(i + 1)
            }
            Sel::Sound(i) => {
                let s = p.sounds[i].clone();
                p.sounds.push(Sound { at: s.at + s.to - s.from, ..s });
                Sel::Sound(p.sounds.len() - 1)
            }
            Sel::None | Sel::Key { .. } => return,
        };
        self.put("duplicate", p);
        self.select(new);
    }

    fn nudge(&mut self, on: bool) {
        let by = if on { 100.0 } else { -100.0 };
        let mut p = (*self.p).clone();
        let len = |clip| self.p.clips.iter().find(|c| c.id == clip).map_or(0, |c| c.len);
        let mut sel = self.sel;
        match self.sel {
            Sel::Piece(i) if on => sel = Sel::Piece(cut::reorder(&mut p, i, i + 2)),
            Sel::Piece(i) => sel = Sel::Piece(cut::reorder(&mut p, i, i.saturating_sub(1))),
            Sel::Zoom(i) => {
                let (at, clip) = (p.zooms[i].at as f64, p.zooms[i].clip);
                cut::shift(&mut p.zooms, i, Part::Whole, at + by, len(clip), true);
            }
            Sel::Moment(i) => {
                let (at, clip) = (p.moments[i].at as f64, p.moments[i].clip);
                cut::shift(&mut p.moments, i, Part::Whole, at + by, len(clip), true);
            }
            Sel::Annot(i) if p.annots[i].all => return,
            Sel::Annot(i) => {
                let (at, clip) = (p.annots[i].at as f64, p.annots[i].clip);
                cut::shift(&mut p.annots, i, Part::Whole, at + by, len(clip), false);
            }
            Sel::Line(i) => {
                let (at, clip) = (p.captions.lines[i].at as f64, p.captions.lines[i].clip);
                cut::shift(&mut p.captions.lines, i, Part::Whole, at + by, len(clip), true);
            }
            Sel::Sound(i) => p.sounds[i].at = p.sounds[i].at.saturating_add_signed(by as i64),
            Sel::None | Sel::Key { .. } => return,
        }
        self.put("nudge", p);
        self.sel = sel;
    }

    /// A zoom at `t` of the video, picked and with its page open: a new one,
    /// or the one there is. `on`: what it is to look at, if that was said; if
    /// not, a new one looks at what was being done there, and where nothing
    /// was, it follows the pointer.
    pub(super) fn zoom_here(&mut self, t: f64, on: Option<[f32; 2]>) {
        let mut p = (*self.p).clone();
        let under = cut::zoom_under(&p, t);
        let Some(i) = under.or_else(|| cut::zoom_at(&mut p, t, self.new_zoom_len(), super::close())) else { return };
        let done = || cut::at(&p, t).and_then(|(n, c)| super::nearest(&p, p.timeline[n].clip, c, DONE));
        let on = on.or_else(|| if under.is_none() { done() } else { None });
        if let Some([x, y]) = on {
            let z = &mut p.zooms[i];
            (z.x, z.y, z.follow, z.auto) = (x, y, false, false);
        }
        // Two in a row are two steps.
        self.put(&format!("zoom {i}"), p);
        self.new_zoom(i);
    }

    /// A caption from `t` of the video on, picked and ready to be written: a
    /// new one, or the one there is.
    pub(super) fn write_here(&mut self, t: f64) {
        let mut p = (*self.p).clone();
        let under = cut::line_under(&p, t);
        let Some(i) = under.or_else(|| cut::add_line(&mut p, t, t + self.new_line_len(), unwritten())) else { return };
        if under.is_none() {
            dress(&mut p.captions);
        }
        self.put(&format!("line {i}"), p);
        self.new_line(i);
    }

    /// Caption `i` was just put: it is picked, seen with all its words, and
    /// what is typed goes in it.
    pub(super) fn new_line(&mut self, i: usize) {
        self.play(false);
        self.select(Sel::Line(i));
        self.panel = true;
        let l = &self.p.captions.lines[i];
        let (at, len) = (l.at as f64, l.len as f64);
        let from = if self.p.captions.spoken == "build" { len * 0.88 } else { ENTERS.min(len / 2.0) };
        let seen = |(i, c): (usize, f64)| self.p.timeline[i].clip == l.clip && c >= at + from - 1.0 && c < at + len;
        if !cut::at(&self.p, self.at).is_some_and(seen) {
            let on = |x: &Piece| x.clip == l.clip && at + from >= x.from as f64 && at + from < x.to as f64;
            if let Some(n) = self.p.timeline.iter().position(on) {
                self.go_to(cut::on_line(&self.p, n, at + from));
            }
        }
        self.focus("st_line", true);
    }

    /// Zoom `i` was just put: it is picked, seen, and its page is there.
    pub(super) fn new_zoom(&mut self, i: usize) {
        self.select(Sel::Zoom(i));
        self.panel = true;
        self.see_zoom();
    }

    /// The playhead to where the picked zoom is all in, if it is not there.
    pub(super) fn see_zoom(&mut self) {
        let Sel::Zoom(n) = self.sel else { return };
        let z = &self.p.zooms[n];
        self.see_stretch(z.clip, z.at, z.len, geo::motion(&self.p, z).home());
    }

    /// The same for anything that comes and goes as a zoom does, in `takes`.
    pub(super) fn see_stretch(&mut self, clip: u32, at: u64, len: u64, takes: f64) {
        let (at, end, mid) = (at as f64, (at + len) as f64, at as f64 + len as f64 / 2.0);
        let near = (len as f64 / 2.0).min(takes);
        let on = |(i, c): (usize, f64)| self.p.timeline[i].clip == clip && c >= at + near - 1.0 && c <= end - near + 1.0;
        if self.playing || cut::at(&self.p, self.at).is_some_and(on) {
            return;
        }
        let of = |x: &Piece| x.clip == clip && mid >= x.from as f64 && mid < x.to as f64;
        if let Some(i) = self.p.timeline.iter().position(of) {
            self.go_to(cut::on_line(&self.p, i, mid));
        }
    }

    /// A new annotation, already there at the playhead, in the middle of what is seen.
    fn annotate(&mut self, kind: AnnotKind, file: String) {
        let Some((i, c)) = cut::at(&self.p, self.at) else { return };
        let clip = self.p.timeline[i].clip;
        let Some(of) = self.p.clips.iter().find(|x| x.id == clip) else { return };
        let len = of.len;
        let first = self.p.timeline[i].from as f64;
        let enters = ENTERS * cut::speed(&self.p.timeline[i]);
        let at = ((c - enters).max(first) as u64).min(len.saturating_sub(cut::LEAST as u64));
        let (w, h) = match kind {
            AnnotKind::Text => (0.4, 0.14),
            AnnotKind::Arrow => (0.16, -0.14),
            AnnotKind::Image => {
                // As it is, a third of the height.
                let size = crate::editor::frame::load(Path::new(&file)).map(|p| (p.width() as f32, p.height() as f32)).unwrap_or((1.0, 1.0));
                let h: f32 = 0.33;
                ((h * size.0 / size.1 * of.height.max(1) as f32 / of.width.max(1) as f32).min(0.9), h)
            }
            AnnotKind::Blur => (0.24, 0.16),
        };
        // The middle of what is seen, wherever the zoom has it.
        let (r, c) = match geo::laid(&self.p, Some(clip)) {
            Some(_) => {
                let c = geo::content(&self.p);
                (self.laid(), [c[0] + c[2] / 2.0, c[1] + c[3] / 2.0])
            }
            None => (geo::placed(&self.p, self.at as u64), [0.5; 2]),
        };
        let mid = |c: f32, o: f32, l: f32| ((c - o) / l).clamp(0.1, 0.9);
        let (x, y) = (mid(c[0], r[0], r[2]) - w / 2.0, mid(c[1], r[1], r[3]) - h / 2.0);
        let look = self.p.annots.iter().rev().find(|a| a.kind == kind);
        let a = Annot {
            clip,
            at,
            len: cut::NEW.min(len - at),
            kind,
            x,
            y,
            w,
            h,
            text: if kind == AnnotKind::Text { tr("Texto", "Text").into() } else { String::new() },
            font: look.map(|a| a.font.clone()).unwrap_or_default(),
            size: look.map_or(0.07, |a| a.size),
            color: look.map_or("#ffffffff".into(), |a| a.color.clone()),
            file,
            strength: look.map_or(0.6, |a| a.strength),
            all: false,
        };
        self.edit("annotate", |p| p.annots.push(a));
        self.play(false);
        let there = cut::on_line(&self.p, i, at as f64 + enters);
        if self.at < there {
            self.go_to(there);
        }
        self.select(Sel::Annot(self.p.annots.len() - 1));
        if kind == AnnotKind::Text {
            self.focus("st_text", true);
        }
    }

    // ------------------------------------------------------------ menus

    pub(super) fn open_menu(&mut self, at: (f32, f32)) {
        let of = if self.library { Of::Tile } else { Of::Picked };
        self.menu = Some(Menu { of, at });
        coming("menu");
    }

    /// Where the menu of what is picked goes when it is asked for by key.
    fn menu_place(&self) -> (f32, f32) {
        if self.library {
            return self.shelf.place(self.lane_w.get());
        }
        let (ox, oy) = self.lanes_at.get();
        let eye = self.eye();
        let found = self.plan.borrow().blocks.iter().find(|b| b.sel == self.sel).map(|b| (eye.x(b.from.max(eye.left)) + 12.0, b.y + b.h));
        let (x, y) = found.unwrap_or((eye.x(self.at), 60.0));
        (ox + x.clamp(0.0, self.lane_w.get()), oy + y)
    }

    // ------------------------------------------------------------ colors and letters

    pub fn ink(&self, i: Ink) -> [u8; 4] {
        let p = &self.p;
        let hex = |s: &str, or: [u8; 4]| picker::parse_hex(s).unwrap_or(or);
        match i {
            Ink::Solid => hex(p.frame.colors.first().map_or("", String::as_str), [24, 25, 28, 255]),
            Ink::Stop(n) => hex(p.frame.colors.get(n).map_or("", String::as_str), [255; 4]),
            Ink::Click => hex(&p.cursor.click_color, [255; 4]),
            Ink::Annot => match self.sel {
                Sel::Annot(n) => hex(&p.annots[n].color, [255; 4]),
                _ => [255; 4],
            },
            Ink::Caption => hex(&p.captions.color, [255; 4]),
            Ink::Mark => hex(&p.captions.mark, MARK),
            Ink::Room => hex(&p.camera.room_color, [24, 25, 28, 255]),
        }
    }

    fn paint(&mut self, i: Ink, c: [u8; 4]) {
        let s = format!("#{:02x}{:02x}{:02x}{:02x}", c[0], c[1], c[2], c[3]);
        let sel = self.sel;
        self.edit("color", move |p| match i {
            Ink::Solid if p.frame.colors.is_empty() => p.frame.colors.push(s),
            Ink::Solid => p.frame.colors[0] = s,
            Ink::Stop(n) => {
                if let Some(c) = p.frame.colors.get_mut(n) {
                    *c = s;
                }
            }
            Ink::Click => p.cursor.click_color = s,
            Ink::Annot => {
                if let Sel::Annot(n) = sel {
                    p.annots[n].color = s;
                }
            }
            Ink::Caption => p.captions.color = s,
            Ink::Mark => p.captions.mark = s,
            Ink::Room => p.camera.room_color = s,
        });
    }

    fn picked_color(&mut self) {
        if let Some((i, c)) = self.picker.as_ref().map(|p| (p.target, p.color())) {
            self.paint(i, c);
        }
    }

    // ------------------------------------------------------------ files

    pub(super) fn choose(&mut self, what: For) {
        const PICTURES: &[&str] = &["image/png", "image/jpeg", "image/webp"];
        const VIDEOS: &[&str] = &["video/*", "image/gif"];
        const SOUNDS: &[&str] = &["audio/*"];
        self.menu = None;
        if self.playing {
            self.play(false);
        }
        let parent = crate::ui::window_handle();
        let home = crate::services::util::home();
        let videos = crate::services::screenshot::record::video_dir();
        let ask = match what {
            For::Background | For::Image => Ask::File(home, tr("Imágenes", "Images"), PICTURES),
            For::BackgroundVideo | For::Camera | For::Import | For::Clip(_) => Ask::File(videos, tr("Videos", "Videos"), VIDEOS),
            For::Sound => Ask::File(home, tr("Sonidos", "Sounds"), SOUNDS),
            For::Captions => Ask::File(library::folder(), tr("Subtítulos", "Captions"), &["application/x-subrip", "text/vtt"]),
            For::Out => Ask::Save(self.target()),
        };
        let title = match what {
            For::Background | For::Image => tr("Abrir imagen", "Open image"),
            For::Sound => tr("Abrir sonido", "Open sound"),
            For::Out => tr("Exportar a", "Export to"),
            For::Captions => tr("Importar subtítulos", "Import captions"),
            _ => tr("Abrir video", "Open video"),
        };
        self.work(move |tell| tell(Reply::Chosen(what, portal::ask(ask, title, &parent))));
    }

    /// A file that was chosen, or dropped here.
    pub(super) fn take(&mut self, what: For, path: PathBuf) {
        let file = path.to_string_lossy().into_owned();
        match what {
            For::Background => self.edit("background", |p| (p.frame.background, p.frame.file) = ("image".into(), file)),
            For::BackgroundVideo => self.edit("background", |p| (p.frame.background, p.frame.file) = ("video".into(), file)),
            For::Camera => self.work(move |tell| tell(Reply::Camera(probe(&path).map(|_| path)))),
            For::Clip(id) => self.work(move |tell| {
                let new = probe(&path);
                tell(Reply::Found(id, path, new));
            }),
            For::Image => self.annotate(AnnotKind::Image, file),
            For::Sound => self.work(move |tell| tell(Reply::SoundIn(path.clone(), library::sound_len(&path)))),
            For::Import => {
                let folder = library::folder();
                // It starts like a recording does.
                let set = crate::services::prefs::Prefs::from_settings(&settings::current()).recorder;
                self.work(move |tell| tell(Reply::Imported(library::import(&path, &folder, |p| _ = looks::start(p, &set)))));
            }
            For::Captions => self.work(move |tell| tell(Reply::Brought(subs::open(&path)))),
            For::Out => {
                let ext = path.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
                if super::side::KINDS.iter().any(|k| k.1 == ext) {
                    self.edit("format", |p| p.export.format = ext);
                }
                self.out = Some(path);
            }
        }
    }

    /// The file an export makes: where it was said, or next to the others
    /// with a name that is free.
    pub fn target(&self) -> PathBuf {
        let ext = self.p.export.ext();
        if let Some(out) = &self.out {
            return out.with_extension(ext);
        }
        let name = self.dir.as_deref().map(library::name).unwrap_or_else(|| "Video".into());
        outgoing::free(&library::folder(), &name, &self.p.export)
    }

    pub(super) fn export(&mut self) {
        if self.exporting.is_some() || self.p.timeline.is_empty() || self.holed() {
            return;
        }
        if let (false, Some(dir)) = (self.also.is_empty(), self.dir.clone()) {
            return self.export_formats(dir);
        }
        self.play(false);
        self.write();
        self.weigh_no_more();
        let job = Job { done: 0.0, since: Instant::now(), stop: Arc::default() };
        let (p, out, stop) = (self.p.clone(), self.target(), job.stop.clone());
        let dir = self.dir.clone();
        (self.exporting, self.exported) = (Some(job), None);
        if !crate::services::guard::may_write(&out) {
            self.exporting = None;
            return;
        }
        self.work(move |tell| {
            let last = Cell::new(-1.0_f32);
            if let Some(d) = out.parent() {
                let _ = std::fs::create_dir_all(d);
            }
            let made = super::export(
                &p,
                &out,
                &|v| {
                    // The bar moves by pixels, not by frames.
                    if v - last.get() >= 0.004 || v >= 1.0 {
                        last.set(v);
                        tell(Reply::Exporting(v));
                    }
                },
                &stop,
            );
            let stopped = stop.load(Ordering::Relaxed);
            if let (Ok(()), Some(d)) = (&made, &dir) {
                library::went_out(d, &out);
            }
            tell(Reply::Exported(made.map(|()| out).map_err(|e| if stopped { String::new() } else { e })));
        });
    }

    fn generate(&mut self) {
        let Some((i, _)) = cut::at(&self.p, self.at) else { return };
        if self.captioning.is_some() {
            return;
        }
        let job = Job { done: 0.0, since: Instant::now(), stop: Arc::default() };
        let (p, stop) = (self.p.clone(), job.stop.clone());
        self.captioning = Some(job);
        // Every clip there is on the line, the one being seen first.
        let mut ids = vec![p.timeline[i].clip];
        for x in &p.timeline {
            if !ids.contains(&x.clip) {
                ids.push(x.clip);
            }
        }
        ids.retain(|id| p.clips.iter().any(|c| c.id == *id && (c.mic.is_some() || c.system.is_some())));
        if ids.is_empty() {
            self.captioning = None;
            self.say(tr("No tiene sonido", "It has no audio"), true);
            return;
        }
        let language = super::side::said(&p.captions.language, "language", "auto");
        self.work(move |tell| {
            let n = ids.len() as f32;
            let mut mute = true;
            for (k, id) in ids.into_iter().enumerate() {
                let said = super::transcribe(&p, id, &p.captions.model, &language, &|v| tell(Reply::Captioning((k as f32 + v) / n)), &stop);
                let failed = said.is_err();
                mute &= said.as_ref().is_ok_and(Vec::is_empty);
                let said = said.map_err(|e| if stop.load(Ordering::Relaxed) { String::new() } else { e });
                tell(Reply::Captioned(id, said));
                if failed {
                    break;
                }
            }
            if mute {
                tell(Reply::Failed(tr("No se oye ninguna voz", "No speech found").into()));
            }
            tell(Reply::Captioning(2.0));
        });
    }

    /// The captions of a file, instead of the ones there are or with them.
    pub(super) fn bring(&mut self, add: bool) {
        let cues = std::mem::take(&mut self.brought);
        let mut p = (*self.p).clone();
        if subs::put(&mut p, &cues, add) == 0 {
            self.say(tr("Ninguno cae en el video", "None of them fall within the video"), true);
            return;
        }
        // Each file is a step of its own, however close they are.
        self.hist.hold(false);
        self.put("captions", p);
        self.to_tab(Tab::Captions);
    }

    fn end_crop(&mut self, keep: bool) {
        let Some(c) = self.crop.take() else { return };
        if keep {
            self.edit("crop", |p| p.frame.crop = c);
        }
        self.show_changes();
    }

    // ------------------------------------------------------------ replies

    pub(super) fn arrived(&mut self, r: Reply) {
        match r {
            Reply::Opened(dir, p) => match p.and_then(|p| self.open(dir, p)) {
                Ok(()) => self.effects.push(Effect::WindowsChanged),
                Err(e) => self.say(e, true),
            },
            Reply::Items(v) => self.shelf.items = Some(v),
            Reply::Cover(dir, file) => drop(self.shelf.covers.insert(dir, file)),
            Reply::Chosen(what, Ok(Some(path))) => self.take(what, path),
            Reply::Chosen(_, Ok(None)) => {}
            Reply::Chosen(_, Err(e)) | Reply::Failed(e) => self.say(e, true),
            Reply::Clips(Ok(clips)) => {
                let mut p = (*self.p).clone();
                let mut after = self.piece();
                for c in clips {
                    after = Some(cut::add_clip(&mut p, c, after));
                }
                self.put("clip", p);
                self.library = false;
                self.effects.push(Effect::WindowsChanged);
                if let Some(i) = after {
                    self.select(Sel::Piece(i));
                    let at = cut::spans(&self.p)[i].0;
                    self.go_to(at);
                }
            }
            Reply::Clips(Err(e)) | Reply::Imported(Err(e)) | Reply::Camera(Err(e)) => self.say(e, true),
            Reply::Camera(Ok(path)) => self.edit("camera", |p| (p.camera.file, p.camera.show) = (path.to_string_lossy().into_owned(), true)),
            Reply::CameraShape(file, shape) => {
                if self.camera_shape.0 == file {
                    self.camera_shape.1 = shape;
                }
            }
            Reply::SoundLen(file, len) => drop(self.sounds.borrow_mut().insert(file, len)),
            Reply::SoundIn(path, Ok(len)) => {
                let file = path.to_string_lossy().into_owned();
                self.sounds.borrow_mut().insert(file.clone(), len);
                let at = self.at as u64;
                self.edit("sound", |p| p.sounds.push(Sound { file, at, from: 0, to: len, volume: 1.0 }));
                self.select(Sel::Sound(self.p.sounds.len() - 1));
            }
            Reply::SoundIn(_, Err(e)) => self.say(e, true),
            Reply::Imported(Ok(dir)) => {
                self.shelf.pick(&dir);
                self.look_at_shelf();
            }
            Reply::Suggested(clip, found) => {
                let mut p = (*self.p).clone();
                let n = cut::suggest(&mut p, clip, found);
                self.put("suggest", p);
                if n == 0 && !self.p.zooms.iter().any(|z| z.auto) {
                    self.say(tr("Nada que sugerir", "Nothing to suggest"), false);
                }
            }
            Reply::Exporting(v) => {
                if let Some(j) = &mut self.exporting {
                    j.done = v.clamp(0.0, 1.0);
                }
            }
            Reply::Exported(r) => {
                (self.exporting, self.asks) = (None, None);
                match r {
                    Ok(path) => {
                        let mut said = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                        if let Ok(m) = std::fs::metadata(&path) {
                            said += &format!("  ·  {}", outgoing::bytes(m.len()));
                        }
                        if self.copies() {
                            self.copy_files(vec![path.clone()]);
                            said += tr("  ·  copiado", "  ·  copied");
                        }
                        self.exported = Some(path);
                        self.out = None;
                        self.say(said, false);
                    }
                    Err(e) if e.is_empty() => {}
                    Err(e) => self.say(e, true),
                }
                self.want_weight();
            }
            Reply::Matting(whose, v) => {
                if let Some(j) = self.matting.as_mut().filter(|j| Arc::ptr_eq(&j.stop, &whose)) {
                    j.done = v.clamp(0.0, 1.0);
                }
            }
            Reply::Matted(whose, r) => {
                // Of the project that is open.
                if self.matting.as_ref().is_some_and(|j| Arc::ptr_eq(&j.stop, &whose)) {
                    self.matting = None;
                    if let Err(e) = r {
                        if !whose.load(Ordering::Relaxed) {
                            self.room.failed = true;
                            self.say(e, true);
                        }
                    }
                    self.show_changes();
                    // Without it nobody knew what an export takes.
                    self.want_weight();
                }
            }
            Reply::Weighed(of, found) => self.weighed(of, found),
            Reply::Copy(paths) => self.copy_here(&paths),
            Reply::Batch(b) => self.batch = Some(b),
            Reply::Batched(done, failed) => self.batched(done, failed),
            Reply::Captioning(v) if v > 1.5 => self.captioning = None,
            Reply::Captioning(v) => {
                if let Some(j) = &mut self.captioning {
                    j.done = v.clamp(0.0, 1.0);
                }
            }
            Reply::Captioned(clip, Ok(lines)) if lines.is_empty() && !self.p.captions.lines.iter().any(|l| l.clip == clip) => {}
            Reply::Captioned(clip, Ok(lines)) => {
                // The one that is picked may not be the same number after.
                if matches!(self.sel, Sel::Line(_)) {
                    self.select(Sel::None);
                }
                self.edit("captions", |p| {
                    spoken::again(&mut p.captions.lines, clip, lines);
                    dress(&mut p.captions);
                });
            }
            Reply::Captioned(_, Err(e)) => {
                if !e.is_empty() {
                    self.say(e, true);
                }
            }
            Reply::Listening(v) => self.listening(v),
            Reply::Life(clip, life) => self.learned(clip, life),
            Reply::Brought(Ok(cues)) => {
                self.brought = cues;
                if subs::cues(&self.p).is_empty() { self.bring(false) } else { self.ask(ask::Ask::Bring) }
            }
            Reply::Brought(Err(e)) => self.say(e, true),
            Reply::Written => self.take_in(),
            Reply::Look(Ok(said)) => self.say(said, false),
            Reply::Look(Err(e)) => self.say(e, true),
            Reply::Looked(turn, name, pm) => self.looks.arrived(turn, name, *pm),
            Reply::Models(v) => self.models = v,
            Reply::Fonts(v) => self.fonts = v,
            Reply::Font(Ok(name)) => {
                self.set_font(name);
                self.letters = None;
                self.look_for_fonts();
            }
            Reply::Font(Err(e)) => {
                if let Some(l) = &mut self.letters {
                    l.getting = false;
                }
                self.say(e, true);
            }
            Reply::Renamed(old, Ok(new)) => {
                self.renamed(&old, &new);
                self.shelf.left(&old);
                self.shelf.pick(&new);
                self.look_at_shelf();
            }
            Reply::Renamed(_, Err(e)) => {
                self.say(e, true);
                self.look_at_shelf();
            }
            Reply::Recording(Ok(())) if self.dir.is_none() => self.quit(),
            Reply::Recording(Ok(())) => {}
            Reply::Recording(Err(e)) | Reply::Found(_, _, Err(e)) => self.say(e, true),
            Reply::Found(id, file, Ok(new)) => self.found(id, &file, &new),
            Reply::Deleted(dir, Ok(())) => {
                self.shelf.left(&dir);
                self.shelf.covers.remove(&dir);
                if self.dir.as_ref() == Some(&dir) {
                    self.dirty = None;
                    self.close_project();
                    self.p = Arc::default();
                }
                self.look_for_clips();
                self.look_at_shelf();
            }
            Reply::Deleted(dir, Err((false, e))) if dir.is_dir() => {
                eprintln!("nosbar: recorder: {e}");
                let was = self.over_it();
                self.shelf.ask_for_good(dir);
                self.refocus(was);
            }
            Reply::Deleted(_, Err((_, e))) => {
                self.say(e, true);
                self.look_at_shelf();
            }
        }
    }

    fn set_font(&mut self, name: String) {
        let sel = self.sel;
        let captions = self.letters.as_ref().is_some_and(|l| l.captions);
        self.edit("font", |p| match sel {
            _ if captions => p.captions.font = name,
            Sel::Annot(i) => p.annots[i].font = name,
            _ => {}
        });
    }

    fn look_for_fonts(&self) {
        self.work(|tell| tell(Reply::Fonts(fonts::installed())));
    }

    // ------------------------------------------------------------ settings

    fn reload_settings(&mut self) {
        let s = crate::editor::load_settings(self.follow);
        crate::services::behind::own::look();
        (self.keys, self.quality, self.copy) = (own_keys(), own_quality(), None);
        self.wallpapers = crate::editor::app::wallpapers(&s);
        self.effects.push(Effect::Repaint);
    }

    fn check_settings(&mut self) {
        let now = stamp();
        if now != self.settings_stamp {
            self.settings_stamp = now;
            self.reload_settings();
        }
    }

    /// The keys as they are now, for the bar to keep.
    fn write_keys(&mut self) {
        self.write_setting(super::keys::SETTING, self.keys.written());
    }

    fn write_setting(&mut self, key: &str, value: String) {
        let args: Vec<String> = ["settings", "set", key].map(String::from).into_iter().chain([value]).collect();
        self.work(move |tell| {
            if let Some(Err(e)) = crate::ipc::try_daemon(&args) {
                tell(Reply::Failed(e));
            }
        });
    }

    fn handle(&mut self, msg: Msg) -> Vec<Effect> {
        match msg {
            Msg::Do(a) => self.act(a),
            Msg::Edit(step, f) => {
                if step.starts_with("st_z_") {
                    self.see_zoom();
                }
                if step.starts_with("st_w_") {
                    self.see_moment();
                }
                let (seen, sel) = (self.laid(), self.sel);
                self.edit(step, |p| {
                    f(p);
                    // A zoom that lets go of the pointer stays where it is.
                    if let ("st_z_follow", Sel::Zoom(n)) = (step, sel) {
                        let z = &mut p.zooms[n];
                        if !z.follow {
                            let mid = |o: f32, l: f32| ((0.5 - o) / l).clamp(0.0, 1.0);
                            (z.x, z.y) = (mid(seen[0], seen[2]), mid(seen[1], seen[3]));
                        }
                    }
                });
            }
            Msg::Tab(t) => self.to_tab(t),
            Msg::Lanes(p) => return self.on_lanes(p),
            Msg::Stage(p) => self.on_stage(p),
            Msg::Scale(v) => {
                let x = self.middle();
                let eye = self.eye();
                self.zoom_line(f64::from(v) / eye.per, x, false);
            }
            Msg::ZoomIn(on) => self.act(if on { Action::Closer } else { Action::Further }),
            Msg::MenuAt(of, at) => {
                self.menu = if self.menu.is_some() { None } else { Some(Menu { of, at }) };
                coming("menu");
            }
            Msg::MenuClose => self.menu = None,
            Msg::Pick(i) => {
                if self.picker.as_ref().is_some_and(|p| p.target == i) {
                    self.picker = None;
                } else {
                    let clear = !matches!(i, Ink::Solid | Ink::Stop(_) | Ink::Mark | Ink::Room);
                    self.picker = Some(Picker::new(i, self.ink(i), clear));
                    self.letters = None;
                    self.looks.open = false;
                    coming("picker");
                }
            }
            Msg::PickArea(area, p) => {
                let edge = 10.0 * self.ui.get();
                match p.phase {
                    crate::ui::PointerPhase::Down => self.hist.hold(true),
                    crate::ui::PointerPhase::Up => self.hist.hold(false),
                    _ => {}
                }
                if self.picker.as_mut().is_some_and(|pk| pk.pointer(area, &p, edge)) {
                    self.picked_color();
                }
            }
            Msg::PickAlpha(v) => {
                if let Some(pk) = &mut self.picker {
                    pk.set_alpha(v);
                }
                self.picked_color();
            }
            Msg::PickHex(s) => {
                if self.picker.as_mut().is_some_and(|pk| pk.set_hex(s)) {
                    self.picked_color();
                }
            }
            Msg::PickClose => self.picker = None,
            Msg::Paint(i, c) => {
                self.paint(i, c);
                if self.picker.as_ref().is_some_and(|p| p.target == i) {
                    self.picker = Some(Picker::new(i, c, self.picker.as_ref().is_some_and(|p| p.alpha)));
                }
            }
            Msg::Letters(captions) => {
                if self.letters.take().is_none() {
                    self.letters = Some(Letters { captions, ..Default::default() });
                    self.picker = None;
                    self.looks.open = false;
                    self.tongues = None;
                    coming("letters");
                    self.focus("st_font_q", false);
                    if self.fonts.is_empty() {
                        self.look_for_fonts();
                    }
                }
            }
            Msg::LettersQuery(q) => {
                if let Some(l) = &mut self.letters {
                    l.query = q;
                }
            }
            Msg::LettersClose => self.letters = None,
            Msg::Tongues => {
                if self.tongues.take().is_none() {
                    self.tongues = Some(String::new());
                    (self.picker, self.letters) = (None, None);
                    coming("tongues");
                    self.focus("st_tongue_q", false);
                }
            }
            Msg::Models => {
                self.models_open = !self.models_open;
                self.want_models();
            }
            Msg::Model(name) => {
                self.models_open = false;
                self.edit("st_model", |p| p.captions.model = name);
            }
            Msg::TonguesQuery(q) => {
                if let Some(t) = &mut self.tongues {
                    *t = q;
                }
            }
            Msg::TonguesClose => self.tongues = None,
            Msg::Tongue(code) => {
                self.tongues = None;
                self.edit("st_language", |p| p.captions.language = code.into());
            }
            Msg::Font(name) => {
                self.set_font(name);
                self.letters = None;
            }
            Msg::GetFont(name) => {
                if let Some(l) = self.letters.as_mut().filter(|l| !l.getting) {
                    l.getting = true;
                    self.work(move |tell| tell(Reply::Font(fonts::fetch(&name))));
                }
            }
            Msg::Choose(w) => self.choose(w),
            Msg::Without(id) => {
                let mut p = (*self.p).clone();
                if cut::without(&mut p, id) {
                    self.put("without", p);
                }
            }
            Msg::OutFolder => {
                if let Some(d) = self.exported.clone().unwrap_or_else(|| self.target()).parent() {
                    show_file(d);
                }
            }
            Msg::OpenOut => {
                if let Some(p) = &self.exported {
                    show_file(p);
                }
            }
            Msg::CopyOut => {
                if let Some(p) = self.exported.clone() {
                    self.copy_files(vec![p]);
                }
            }
            Msg::Copies(on) => self.set_copies(on),
            Msg::Also(f) => self.turn_format(f),
            Msg::Crop(true) => {
                self.play(false);
                self.select(Sel::None);
                self.cropping = Cropping::default();
                self.crop_to(self.p.frame.crop);
                self.show_changes();
            }
            Msg::Crop(false) => self.crop_all(),
            Msg::Cropping(set) => self.set_crop(set),
            Msg::Quality(q) => self.set_quality(q),
            Msg::CropDone(keep) => self.end_crop(keep),
            Msg::Silences(set) => self.set_silences(set),
            Msg::Export => self.export(),
            Msg::ExportStop => {
                if let Some(j) = &self.exporting {
                    j.stop.store(true, Ordering::Relaxed);
                }
            }
            Msg::Asked(yes) => self.answer(yes),
            Msg::BringToo => {
                self.asks = None;
                self.bring(true);
            }
            Msg::Generate => self.generate(),
            Msg::GenerateStop => {
                if let Some(j) = &self.captioning {
                    j.stop.store(true, Ordering::Relaxed);
                }
            }
            Msg::Room(v) => self.set_room(v),
            Msg::RoomMake => self.look_at_room(true),
            // Without it the webcam is what it was.
            Msg::RoomStop => self.set_room(""),
            Msg::Sides => {
                self.sides = !self.sides;
                if !self.sides {
                    self.edit("pad", |p| p.frame.pad = [p.frame.pad[0]; 4]);
                }
            }
            Msg::SetSize(wide, s) => {
                let n: u32 = s.chars().filter(char::is_ascii_digit).take(5).collect::<String>().parse().unwrap_or(0);
                self.edit("size", |p| *if wide { &mut p.export.width } else { &mut p.export.height } = n.min(7680));
            }
            Msg::Rebind(a) => self.rebind = if self.rebind == Some(a) { None } else { Some(a) },
            Msg::Unbind(a) => {
                // Back to its own; asked again, none.
                let own = Keyed::parse(a.keys());
                if self.keys.of(a) == own { self.keys.set(a, None) } else { self.keys.reset(a) }
                self.rebind = None;
                self.write_keys();
            }
            Msg::KeysReset => {
                self.keys = Keys::default();
                self.rebind = None;
                self.write_keys();
            }
            Msg::Shelf(m) => self.on_shelf(m),
            Msg::Look(m) => self.on_looks(m),
            Msg::Minimize => self.effects.push(Effect::Window { window: WINDOW, action: WindowAction::Minimize }),
            Msg::Maximize => self.effects.push(Effect::Window { window: WINDOW, action: WindowAction::Maximize }),
            Msg::Nothing => {}
        }
        Vec::new()
    }

    /// Everything that was queued on the way.
    fn queued(&mut self, mut fx: Vec<Effect>) -> Vec<Effect> {
        fx.append(&mut self.effects);
        // One timer of each is enough.
        let mut seen = Vec::new();
        fx.retain(|e| match e {
            Effect::Timer { id, .. } => !seen.contains(id) && {
                seen.push(id);
                true
            },
            _ => true,
        });
        fx
    }

    fn new_frame(&mut self) {
        let (shot, ended) = self.preview.borrow().take();
        if let Some(s) = shot {
            if self.playing {
                self.at = s.at;
                self.keep_up();
            }
            self.shot = Some(s);
        }
        if ended && self.playing {
            self.playing = false;
            self.at = cut::length(&self.p);
        }
    }

    /// A key while a shortcut is being changed.
    fn bind(&mut self, a: Action, c: Keyed, release: bool) {
        if release || !c.usable() && c.sym != 0xff1b {
            return;
        }
        self.rebind = None;
        if c.sym != 0xff1b {
            self.keys.set(a, Some(c));
            self.write_keys();
        }
    }

    /// Escape (true) goes back one thing at a time.
    pub(super) fn step_back(&mut self, escape: bool) -> bool {
        if self.asks.is_some() {
            // Enter is what is lit.
            self.answer(!escape);
            return true;
        }
        if self.menu.take().is_some() || self.picker.take().is_some() || self.letters.take().is_some() || self.tongues.take().is_some() || std::mem::take(&mut self.models_open) || self.looks.step_back() {
            return true;
        }
        if std::mem::take(&mut self.shortcuts) {
            return true;
        }
        if self.library && self.shelf.asking() && !escape {
            // There is no way back from that one: only its button does it.
            if !self.shelf.for_good {
                self.on_shelf(ShelfMsg::Delete);
            }
            return true;
        }
        if self.library && (self.shelf.step_back() || escape && self.shelf.unmark()) {
            return true;
        }
        if self.crop.is_some() {
            self.end_crop(!escape);
            return true;
        }
        if self.silences.is_some() && !self.library {
            if escape {
                self.close_silences();
            } else {
                self.do_silences();
            }
            return true;
        }
        if self.library {
            if escape && self.dir.is_some() {
                self.library = false;
                self.effects.push(Effect::WindowsChanged);
                return true;
            }
            return false;
        }
        if escape && self.sel != Sel::None {
            self.select(Sel::None);
            return true;
        }
        if escape && self.exporting.is_some() {
            self.stop_export();
            return true;
        }
        false
    }
}

impl App for Studio {
    type Msg = Msg;

    fn windows(&self) -> Vec<WindowSpec> {
        vec![WindowSpec { name: WINDOW.into(), kind: WindowKind::Normal { size: SIZE, class: super::CLASS, title: self.title() } }]
    }

    fn decorated(&self, _window: &str) -> bool {
        crate::session::is_gnome()
    }

    fn large(&self, _window: &str) -> bool {
        true
    }

    fn window_state(&mut self, _window: &str, state: WindowState) {
        let back = state.active && !self.win.active;
        self.win = state;
        if back {
            if self.follow {
                self.check_settings();
            }
            // Something may have been recorded meanwhile.
            if self.library {
                self.look_at_shelf();
            }
            self.look_for_clips();
        }
    }

    fn view(&self, _window: &str, screen: Screen) -> Element<Msg> {
        super::view::view(self, screen)
    }

    fn animating(&self, window: &str) -> bool {
        tween::moving(window)
    }

    fn accepts(&self, _window: &str) -> &'static [&'static str] {
        &["text/uri-list"]
    }

    fn on_drag_over(&mut self, _window: &str, over: bool) {
        self.shelf.dropping = over;
    }

    fn on_data(&mut self, _window: &str, data: Option<Incoming>) -> Vec<Effect> {
        self.shelf.dropping = false;
        let said = data.map(|d| String::from_utf8_lossy(&d.bytes).replace('\r', "")).unwrap_or_default();
        let path = said.lines().find_map(portal::path_of).filter(|p| p.is_file());
        if let Some(path) = path {
            let ext = path.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
            let is = |l: &[&str]| l.contains(&ext.as_str());
            match () {
                () if is(&library::VIDEOS) && self.library => self.take(For::Import, path),
                () if is(&library::VIDEOS) => {
                    self.work(move |tell| tell(Reply::Clips(probe(&path).map(|c| vec![c]))));
                }
                () if self.library => {}
                () if is(&library::SOUNDS) => self.take(For::Sound, path),
                () if is(&["png", "jpg", "jpeg", "webp"]) => self.take(For::Image, path),
                () => {}
            }
        }
        self.queued(Vec::new())
    }

    fn update(&mut self, msg: Msg) -> Vec<Effect> {
        let was = self.library;
        let fx = self.handle(msg);
        let mut fx = self.queued(fx);
        if was != self.library {
            fx.push(Effect::WindowsChanged);
        }
        fx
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
        self.effects.push(Effect::Repaint);
        vec![WINDOW.into()]
    }

    fn take_effects(&mut self) -> Vec<Effect> {
        self.queued(Vec::new())
    }

    fn on_command(&mut self, args: &[String]) -> (Result<(), String>, Vec<Effect>) {
        match args.first().map(String::as_str) {
            Some("studio-start") => {
                if !self.follow {
                    self.effects.push(Effect::Timer { id: "watch", ms: WATCH_MS });
                }
            }
            // The shelf of small pictures is the image editor's.
            Some("studio-wake" | "editor-wake") => {
                let got = std::mem::take(&mut *self.inbox.lock().unwrap_or_else(|e| e.into_inner()));
                got.into_iter().for_each(|r| self.arrived(r));
                self.check_settings();
                self.new_frame();
            }
            _ => return (Err("unknown editor command".into()), Vec::new()),
        }
        (Ok(()), self.queued(Vec::new()))
    }

    fn on_outside_click(&mut self, _window: &str) -> Vec<Effect> {
        self.quit();
        self.queued(Vec::new())
    }

    fn on_escape(&mut self, window: &str) -> Vec<Effect> {
        self.on_key(window, KeyPress::Escape)
    }

    fn on_key(&mut self, _window: &str, key: KeyPress) -> Vec<Effect> {
        let (was, over) = (self.library, self.over_it());
        match key {
            KeyPress::Escape | KeyPress::Enter if self.step_back(key == KeyPress::Escape) => {}
            _ if self.library && !self.shortcuts => self.shelf_key(key, false),
            _ => {}
        }
        if was != self.library {
            self.effects.push(Effect::WindowsChanged);
        }
        self.refocus(over);
        self.queued(Vec::new())
    }

    fn on_chord(&mut self, _window: &str, chord: Chord) -> Option<Vec<Effect>> {
        let fx = self.focus_key(&chord)?;
        Some(self.queued(fx))
    }

    fn on_press(&mut self, _window: &str) -> bool {
        self.focus.clear()
    }

    fn on_shortcut(&mut self, _window: &str, key: ShortcutKey) -> ShortcutStep<Effect> {
        let c = Keyed::new(key.mods, key.sym);
        if let Some(a) = self.rebind {
            self.bind(a, c, key.release);
            return ShortcutStep::Ran(self.queued(Vec::new()));
        }
        let over = self.over_it();
        if key.release || key.mods & SUPER != 0 || matches!(over, Some(Over::Delete | Over::Ask)) {
            return ShortcutStep::Ignore;
        }
        // What is being typed goes first, but for what no field uses.
        let plain = key.mods & (super::keys::CTRL | ALT) == 0 && !(0xffbe..=0xffc9).contains(&c.sym);
        let field = [0x61, 0x63, 0x76, 0x78, 0x7a].contains(&c.sym) || (0xff50..=0xff57).contains(&c.sym);
        if key.typing && (plain || field) {
            return ShortcutStep::Ignore;
        }
        // Space, Enter, the arrows, Home and End are the control's that has the
        // keyboard, and the list's that is open.
        let moves = c.sym == 0x20 || c.sym == 0xff0d || (0xff50..=0xff54).contains(&c.sym) || c.sym == 0xff57;
        if plain && moves && (self.focus.is_on() || over.is_some()) {
            return ShortcutStep::Ignore;
        }
        if self.shortcuts && c.sym != 0xffbe {
            return ShortcutStep::Ignore;
        }
        // With Shift the arrows choose what they go over.
        let arrow = [KeyPress::Left, KeyPress::Up, KeyPress::Right, KeyPress::Down].into_iter().zip(0xff51..).find(|a| a.1 == c.sym);
        if let (Some((arrow, _)), true, true) = (arrow, self.library && !self.shelf.adding, c.mods == super::keys::SHIFT) {
            self.shelf_key(arrow, true);
            return ShortcutStep::Ran(self.queued(Vec::new()));
        }
        let Some(a) = self.keys.find(c, self.library, self.sel.lane()) else { return ShortcutStep::Ignore };
        // Arrows and Enter are the menu's, and the grid's.
        if self.library && plain && matches!(c.sym, 0xff51..=0xff54) {
            return ShortcutStep::Ignore;
        }
        let was = self.library;
        self.act(a);
        if was != self.library {
            self.focus.clear();
            self.effects.push(Effect::WindowsChanged);
        }
        self.refocus(over);
        ShortcutStep::Ran(self.queued(Vec::new()))
    }

    fn on_timer(&mut self, id: &'static str) -> Vec<Effect> {
        match id {
            "toast" => self.toast = None,
            "save" => self.write(),
            "weigh" => self.weigh_now(),
            "watch" => {
                self.effects.push(Effect::Timer { id: "watch", ms: WATCH_MS });
                self.check_settings();
            }
            _ => {}
        }
        self.queued(Vec::new())
    }
}

/// The clock of what moves.
pub fn now() -> Instant {
    transition::now()
}
