//! From a project to finished pictures and files.
//!
//! - `timeline.rs`: what plays when; `camera.rs`: the zooms; `track.rs`:
//!   the path of the pointer; `suggest.rs`: zooms worth having.
//! - `probe.rs`, `decode.rs`, `proxy.rs`: pictures out of video files, by
//!   pipes from `ffmpeg`, and the small copy the editor scrubs with.
//! - `planes.rs`: scaling and colors; `back.rs`, `pointer.rs`, `clicks.rs`,
//!   `notes.rs`, `said.rs`, `words.rs`, `keys.rs`: the layers; `scene.rs`: all of
//!   them in one picture; `halo.rs`: what goes out of focus around the webcam;
//!   `dress.rs`: the webcam without its room; `plan.rs`: a project laid out at
//!   one size.
//! - `sweep.rs`: the blur of what moves with the camera.
//! - `layout.rs`: where things go in a frame of another shape.
//!   `webcam.rs`: where the webcam is, with a zoom and in its moments.
//! - `sound.rs`: the mix; `clean.rs`: the microphone without its noise;
//!   `hush.rs`: where nobody speaks; `export.rs`: MP4, MOV, WebM and GIF; `cli.rs`: `nosbar rec
//!   export|frame|probe|zooms`.

mod back;
mod camera;
pub mod webcam;
pub(crate) mod child;
pub mod clean;
pub mod cli;
pub mod clicks;
mod decode;
mod dress;
mod export;
mod halo;
pub mod hush;
pub mod keys;
pub mod layout;
mod motion;
mod notes;
mod plan;
mod planes;
pub mod pointer;
mod probe;
mod proxy;
mod said;
mod scene;
pub mod sound;
mod suggest;
mod sweep;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod tests_voice;
mod timeline;
mod track;
mod words;

pub use said::MARK;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::Arc;

use tiny_skia::Pixmap;

use super::matte;
use super::project::{Project, Zoom};
use decode::Source;
pub use motion::{Motion, NEW as NEW_MOTION};
use plan::{Parts, Pics, Plan};
use timeline::Timeline;

/// Pictures out of a file and back, for who makes another one of it.
pub(crate) mod raw {
    pub use super::decode::{input, Stream, Want};
    pub use super::export::rate;
    pub use super::planes::Frame;
    pub use super::probe::{probe, Video};
}

/// Length of the timeline, ms.
pub fn length(p: &Project) -> u64 {
    Timeline::new(p).len.round() as u64
}

/// From where to where of a timeline of `len` ms an export goes: between its
/// marks, if they leave anything of it.
pub fn range(p: &Project, len: f64) -> (f64, f64) {
    let marks = p.export.range.map(|[a, b]| (a as f64, (b as f64).min(len)));
    marks.filter(|(a, b)| a < b).unwrap_or((0.0, len))
}

/// Longest side an H.264 encoder takes.
const SIDE_MAX: f64 = 4096.0;
/// Longest side of a GIF that was not given a size.
const GIF_SIDE: f64 = 1280.0;

/// The part of the recording that is used, in its pixels: of what plays first.
fn used(p: &Project) -> (f64, f64) {
    let first = Timeline::new(p).spans.first().map(|s| s.clip).or((!p.clips.is_empty()).then_some(0));
    let (w, h) = first.map(|i| (p.clips[i].width, p.clips[i].height)).filter(|(w, h)| *w > 0 && *h > 0).unwrap_or((1920, 1080));
    let crop = plan::crop(p.frame.crop);
    (w as f64 * crop[2], h as f64 * crop[3])
}

/// The shape the frame was given, if it is not the recording's.
fn aspect(p: &Project) -> Option<f64> {
    (p.frame.aspect.is_finite() && p.frame.aspect > 0.0).then(|| (p.frame.aspect as f64).clamp(0.1, 10.0))
}

/// Output size in pixels for the export options (even numbers).
pub fn size(p: &Project) -> (u32, u32) {
    let (w, h) = used(p);
    let aspect = aspect(p).unwrap_or(w / h);
    let is_gif = p.export.is_gif();
    let (mut ow, mut oh) = match (p.export.width as f64, p.export.height as f64) {
        (0.0, 0.0) => {
            // As long as the recording on its longest side.
            let long = if is_gif { w.max(h).min(GIF_SIDE) } else { w.max(h) };
            if aspect >= 1.0 { (long, long / aspect) } else { (long * aspect, long) }
        }
        (ow, 0.0) => (ow, ow / aspect),
        (0.0, oh) => (oh * aspect, oh),
        both => both,
    };
    if is_gif && p.export.gif_small {
        (ow, oh) = (ow * 0.65, oh * 0.65);
    }
    let k = (SIDE_MAX / ow.max(oh)).min(1.0);
    let even = |v: f64| ((v * k / 2.0).round() as u32 * 2).max(2);
    (even(ow), even(oh))
}

/// What the editor is drawn with. A file that is made has nothing to do with
/// it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Quality {
    /// Half as wide and high.
    Light,
    #[default]
    Normal,
    /// While it is looked for, too: with a small copy twice as big.
    Sharp,
}

impl Quality {
    pub const ALL: [Quality; 3] = [Quality::Light, Quality::Normal, Quality::Sharp];

    /// As it is written in the settings.
    pub fn id(self) -> &'static str {
        match self {
            Quality::Light => "light",
            Quality::Normal => "normal",
            Quality::Sharp => "sharp",
        }
    }

    pub fn of(id: &str) -> Quality {
        Self::ALL.into_iter().find(|q| q.id() == id).unwrap_or_default()
    }
}

/// Draws any moment of a project, for the editor.
pub struct Renderer {
    project: Arc<Project>,
    parts: Parts,
    plan: Option<Arc<Plan>>,
    /// Open files; None for one that cannot be read.
    sources: HashMap<PathBuf, Option<Source>>,
    /// Of each clip, as of so many made (`matte::done`).
    mattes: (u64, HashMap<usize, Option<PathBuf>>),
    settled: bool,
    quality: Quality,
}

/// Where the small copy of a clip's videos goes.
fn cache(dir: &str) -> PathBuf {
    if dir.is_empty() {
        let shared = crate::services::util::cache_dir().join("recorder");
        proxy::forget_old(&shared);
        shared
    } else {
        Path::new(dir).join("thumbs")
    }
}

/// The matte of the webcam of a clip, if there is one.
fn matte_file(p: &Project, clip: usize) -> Option<PathBuf> {
    matte::ready(&export::camera_file(p, clip)?, &cache(&p.clips[clip].dir))
}

/// The webcams on the timeline whose matte is wanted and is not there, and
/// where it goes.
pub fn unmatted(p: &Project) -> Vec<(PathBuf, PathBuf)> {
    if !matte::wanted(p) {
        return vec![];
    }
    let used = |i: &usize| p.timeline.iter().any(|x| x.clip == p.clips[*i].id);
    let of = |i: usize| Some((export::camera_file(p, i)?, cache(&p.clips[i].dir)));
    let mut all: Vec<_> = (0..p.clips.len()).filter(used).filter_map(of).filter(|(c, dir)| c.is_file() && matte::ready(c, dir).is_none()).collect();
    // A picture that is held is of the same webcam.
    all.sort();
    all.dedup();
    all
}

impl Renderer {
    pub fn new(p: &Project) -> Renderer {
        // The slow things of the first frame, while the window is made.
        let (look, words) = (p.frame.clone(), p.captions.on || !p.annots.is_empty());
        let warm = move || {
            back::warm(&look);
            if words {
                words::warm();
            }
        };
        let _ = std::thread::Builder::new().name("rec-warm".into()).spawn(warm);
        Renderer { project: Arc::new(p.clone()), parts: Parts::default(), plan: None, sources: HashMap::new(), mattes: Default::default(), settled: true, quality: Quality::default() }
    }

    pub fn set_quality(&mut self, q: Quality) {
        if self.quality != q {
            self.quality = q;
            self.sources.clear();
        }
    }

    /// The project changed (cheap: keeps decoders and caches that still apply).
    pub fn set(&mut self, p: &Project) {
        if *self.project != *p {
            let old = &self.project;
            if old.clips != p.clips || old.camera.file != p.camera.file || old.frame.file != p.frame.file {
                // What could not be read may be there now.
                self.sources.retain(|_, s| s.is_some());
            }
            self.project = Arc::new(p.clone());
            self.mattes = Default::default();
            self.plan = None;
        }
    }

    fn matte(&mut self, clip: usize) -> Option<PathBuf> {
        if !matte::wanted(&self.project) {
            return None;
        }
        let done = matte::done();
        if self.mattes.0 != done {
            self.mattes = (done, HashMap::new());
        }
        self.mattes.1.entry(clip).or_insert_with(|| matte_file(&self.project, clip)).clone()
    }

    /// Where all of the recording (what the crop takes away too) is in the
    /// frame of `t`: x, y, w, h in 0..1 of it. None where nothing plays.
    pub fn placed(&mut self, t: u64) -> Option<[f32; 4]> {
        if self.plan.is_none() {
            self.plan = Plan::new(&self.project, size(&self.project), &mut self.parts).map(Arc::new);
        }
        let plan = self.plan.as_ref()?;
        Some(plan.placed(&plan.shot(t as f64)?))
    }

    /// Where the caption of the last frame is in it; None without one.
    pub fn worded(&self) -> Option<[f32; 4]> {
        self.plan.as_ref()?.worded()
    }

    /// The last frame was made of the real recording. False: of its small
    /// copy, because the decoder is not there yet; asked again a moment
    /// later it will be sharp.
    pub fn settled(&self) -> bool {
        self.settled
    }

    /// Nobody has looked for a while: the decoders go, each a process with
    /// its own memory. The next frame that needs one starts it again.
    pub fn rest(&mut self) {
        self.sources.values_mut().flatten().for_each(Source::rest);
    }

    fn source(&mut self, file: &Path, dir: &str) -> Option<&mut Source> {
        if !self.sources.contains_key(file) {
            let made = Source::open(file, None, Some(&cache(dir))).ok().map(|s| match self.quality {
                Quality::Light => s.light(),
                Quality::Normal => s,
                Quality::Sharp => s.sharp(),
            });
            self.sources.insert(file.to_path_buf(), made);
        }
        self.sources.get_mut(file)?.as_mut()
    }

    /// The finished frame at timeline time `t`, scaled to fit `max` (w, h),
    /// never bigger than the export.
    pub fn frame(&mut self, t: u64, max: (u32, u32)) -> Pixmap {
        self.draw(t as f64, max, false)
    }

    /// The same, always from the real recording, however long that takes.
    pub fn exact(&mut self, t: u64, max: (u32, u32)) -> Pixmap {
        self.draw(t as f64, max, true)
    }

    fn draw(&mut self, t: f64, max: (u32, u32), exact: bool) -> Pixmap {
        let (w, h) = size(&self.project);
        let k = (max.0.max(1) as f64 / w as f64).min(max.1.max(1) as f64 / h as f64).min(1.0);
        let side = |v: u32| ((v as f64 * k).round() as u32).max(2);
        let size = (side(w), side(h));
        let kept = self.plan.take().filter(|p| (p.w, p.h) == size);
        self.plan = kept.or_else(|| Plan::new(&self.project, size, &mut self.parts).map(Arc::new));
        self.settled = true;
        let empty = || Pixmap::new(size.0, size.1).unwrap_or_else(|| Pixmap::new(1, 1).expect("one pixel"));
        let Some(plan) = self.plan.clone() else { return empty() };
        let shot = plan.shot(t);
        let mut pics = Pics::default();
        let mut used = vec![];
        if let Some(s) = &shot {
            let p = self.project.clone();
            let clip = &p.clips[s.clip];
            let (screen, camera) = (sound::file(clip), export::camera_file(&p, s.clip));
            let mut whole = true;
            // What cannot be read is a dark picture, not an error.
            pics.screen = Some(match self.source(&screen, &clip.dir).map(|v| v.at(s.seen, exact)) {
                Some((f, real)) => {
                    whole &= real;
                    f
                }
                None => Arc::new(planes::Frame::flat(16, 16, 16)),
            });
            if let Some(file) = &camera {
                if let Some((f, real)) = self.source(file, &clip.dir).map(|v| v.at(s.seen, exact)) {
                    whole &= real;
                    pics.camera = Some(f);
                }
            }
            let matte = pics.camera.as_ref().and_then(|_| self.matte(s.clip));
            if let Some(file) = &matte {
                if let Some((f, real)) = self.source(file, &clip.dir).map(|v| v.at(s.seen, exact)) {
                    whole &= real;
                    pics.matte = Some(f);
                }
            }
            used.push(screen);
            used.extend(camera);
            used.extend(matte);
            if p.frame.background == "video" && !p.frame.file.is_empty() {
                let file = PathBuf::from(&p.frame.file);
                if let Some(v) = self.source(&file, "") {
                    let len = v.video.len.max(1) as f64;
                    let (f, real) = v.at(t % len, exact);
                    whole &= real;
                    pics.back = Some(f);
                }
                used.push(file);
            }
            self.settled = whole;
        }
        for (file, s) in &mut self.sources {
            if let Some(s) = s.as_mut().filter(|_| !used.contains(file)) {
                s.rest();
            }
        }
        plan.paint(shot.as_ref(), &pics, true, None).unwrap_or_else(empty)
    }
}

/// Where a text or a picture put on the recording is seen, x, y, w, h in
/// 0..1 of the frame, with all of the recording at `placed` of it. None when
/// that is nothing but its place on the recording.
pub fn held(p: &Project, a: &super::project::Annot, placed: [f32; 4]) -> Option<[f32; 4]> {
    let (w, h) = size(p);
    let laid = layout::lay(p, timeline::clip_index(p, a.clip).unwrap_or(0), w, h);
    let (fw, fh) = (w as f64, h as f64);
    let [x, y, pw, ph] = placed.map(|v| v as f64);
    let whole = notes::Whole { x: x * fw, y: y * fh, w: pw * fw, h: ph * fh };
    let (_, _, b) = notes::held(a, whole, &laid)?;
    Some([b.x / fw, b.y / fh, b.w / fw, b.h / fh].map(|v| v as f32))
}

/// The part of the frame captions can be put in while `clip` plays, x, y, w,
/// h in 0..1 of it.
pub fn safe(p: &Project, clip: u32) -> [f32; 4] {
    let (w, h) = size(p);
    let r = layout::lay(p, timeline::clip_index(p, clip).unwrap_or(0), w, h).safe();
    let (w, h) = (w as f64, h as f64);
    [r.x / w, r.y / h, r.w / w, r.h / h].map(|v| v as f32)
}

/// Suggested zooms for a clip from its pointer log, `scale` times closer if
/// what they are about fits.
pub fn suggest(p: &Project, clip: u32, scale: f32) -> Vec<Zoom> {
    // Nothing is done in one that is held.
    let Some(c) = timeline::clip_index(p, clip).map(|i| &p.clips[i]).filter(|c| c.still.is_none()) else { return vec![] };
    suggest::suggest(&plan::log(c), clip, c.len as f64, scale)
}

/// Where in the clip something was done nearest to its time `t`, among what
/// the video shows of it; None if nothing was, `within` ms.
pub fn nearest(p: &Project, clip: u32, t: f64, within: f64) -> Option<[f32; 2]> {
    let c = &p.clips[timeline::clip_index(p, clip)?];
    if let Some(s) = c.still {
        return suggest::nearest(&plan::log(c), s.at as f64, within, |t| t <= s.at as f64);
    }
    let seen = |t: f64| p.timeline.iter().any(|x| x.clip == clip && x.from as f64 <= t && t < x.to as f64);
    suggest::nearest(&plan::log(c), t, within, seen)
}

/// The zooms a recording starts with: one for each time the zoom key was
/// pressed while it lasted.
pub fn marked(c: &super::project::Clip, scale: f32) -> Vec<Zoom> {
    suggest::marked(&plan::log(c), c.id, c.len as f64, scale)
}

/// Export to `out`; `progress` gets 0..1; returns when done. `stop` set =
/// give up and delete the partial file.
pub fn export(p: &Project, out: &Path, progress: &dyn Fn(f32), stop: &AtomicBool) -> Result<(), String> {
    export::export(p, out, progress, stop)
}

/// What the file of an export would take, bytes, more or less: a few
/// stretches of it are drawn and packed. A second or so.
pub fn weigh(p: &Project, stop: &AtomicBool) -> Result<u64, String> {
    export::weigh(p, stop)
}

/// A video file as a clip with id 1 (an import): size, rate, length and
/// which tracks it has.
pub fn probe(file: &Path) -> Result<super::project::Clip, String> {
    probe::clip(file)
}
