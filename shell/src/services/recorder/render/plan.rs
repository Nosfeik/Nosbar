//! A project made ready to be drawn at one size: where everything is at
//! every moment. It does not decode: it says what frames a moment needs and
//! draws it once it has them.

use std::collections::{HashMap, VecDeque};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::Path;
use std::sync::{Arc, Mutex, OnceLock};

use tiny_skia::{FilterQuality, Pixmap, PixmapPaint, Transform};

use super::super::project::{AnnotKind, Clip, FrameLook, Moment, MomentKind, Project, Zoom};
use super::super::spoken;
use super::camera::{ease, mix, Camera, Card};
use super::keys::{self, Stroke};
use super::layout::{self, Laid, Layout, Spot};
use super::notes::{self, Whole};
use super::planes::{Frame, Place, Sampler};
use super::pointer::{self, Pointers};
use super::scene::{self, Back, Dim, Scene, Sprite, Tile};
use super::timeline::{Span, Timeline};
use super::track::{Log, Track};
use super::webcam::{self, Pose, Turn};
use super::{back, clicks, dress, said, sweep};

/// What is slow to make and rarely changes, kept from one plan to the next.
#[derive(Default)]
pub struct Parts {
    stills: Vec<(u64, Arc<Pixmap>)>,
    logs: HashMap<String, Arc<Log>>,
    tracks: Vec<((String, u32, u64), Arc<Track>)>,
    pointers: Option<(String, Arc<Pointers>)>,
    size: Option<f32>,
    sprites: Arc<Sprites>,
    rooms: Arc<Rooms>,
}

/// What is behind who is in the webcam.
#[derive(Default)]
struct Rooms {
    /// The background of the video as the webcam's, the last used first.
    own: Mutex<Vec<(u64, Arc<Frame>)>>,
    /// The last pictures of the webcam that were given another: a video of 60
    /// a second shows each one twice.
    worn: Mutex<VecDeque<Worn>>,
}

/// A webcam, its matte and what was asked for, and what came out.
struct Worn(Arc<Frame>, Arc<Frame>, u64, Arc<OnceLock<Arc<Frame>>>);

/// Annotations as they were last drawn: most frames show them the same.
#[derive(Default)]
struct Sprites(Mutex<HashMap<u64, Sprite>>);

impl Sprites {
    fn get(&self, key: u64, make: impl FnOnce() -> Option<Sprite>) -> Option<Sprite> {
        if let Some(s) = self.0.lock().unwrap_or_else(|e| e.into_inner()).get(&key) {
            return Some(s.clone());
        }
        let made = make()?;
        let mut kept = self.0.lock().unwrap_or_else(|e| e.into_inner());
        // While it zooms every frame has its own.
        if kept.len() > 48 {
            kept.clear();
        }
        kept.insert(key, made.clone());
        Some(made)
    }
}

fn key(parts: &[&dyn std::fmt::Debug]) -> u64 {
    let mut h = DefaultHasher::new();
    format!("{parts:?}").hash(&mut h);
    h.finish()
}

impl Parts {
    fn still(&mut self, id: u64, make: impl FnOnce() -> Option<Pixmap>) -> Option<Arc<Pixmap>> {
        if let Some(i) = self.stills.iter().position(|s| s.0 == id) {
            // The last used go last.
            let s = self.stills.remove(i);
            self.stills.push(s.clone());
            return Some(s.1);
        }
        let made = Arc::new(make()?);
        if self.stills.len() >= 6 {
            self.stills.remove(0);
        }
        self.stills.push((id, made.clone()));
        Some(made)
    }

    fn track(&mut self, clip: &Clip, smooth: f32) -> Arc<Track> {
        if !clip.cursor || clip.dir.is_empty() {
            return Arc::default();
        }
        let len = clip.still.map_or(clip.len, |s| s.len);
        let id = (clip.dir.clone(), smooth.to_bits(), len);
        if let Some((_, t)) = self.tracks.iter().find(|(k, _)| *k == id) {
            return t.clone();
        }
        let log = self.logs.entry(clip.dir.clone()).or_insert_with(|| Arc::new(log(clip))).clone();
        let made = Arc::new(Track::new((*log).clone(), len as f64, smooth));
        if self.tracks.len() >= 8 {
            self.tracks.remove(0);
        }
        self.tracks.push((id, made.clone()));
        made
    }
}

/// The pointer log of a clip; empty without one.
pub fn log(clip: &Clip) -> Log {
    if !clip.cursor || clip.dir.is_empty() {
        return Log::default();
    }
    Log::parse(&std::fs::read_to_string(Path::new(&clip.dir).join("cursor.jsonl")).unwrap_or_default())
}

struct ClipPlan {
    /// The part of the recording that is used, x, y, w, h in 0..1.
    crop: [f64; 4],
    laid: Laid,
    camera: Camera,
    track: Arc<Track>,
    keys: Vec<Stroke>,
    /// The background with the shadow of the recording at rest.
    shaded: Arc<Pixmap>,
    held: Option<Held>,
    /// Where the webcam is somewhere else.
    moments: Vec<Moment>,
    /// Its pointer is in the picture already.
    baked: bool,
}

/// The moment a clip that does not move is of: what is on it then stays.
#[derive(Clone, Copy)]
struct Held {
    clip: u32,
    at: f64,
    /// Of the piece it was taken from: from when, and how fast it goes.
    from: f64,
    speed: f64,
}

impl Held {
    fn of(p: &Project, clip: &Clip) -> Option<Held> {
        let s = clip.still?;
        let piece = p.timeline.iter().find(|x| x.clip == s.clip && x.from <= s.at && s.at <= x.to);
        let (from, speed) = piece.map_or((0.0, 1.0), |x| (x.from as f64, super::timeline::speed(x.speed)));
        Some(Held { clip: s.clip, at: s.at as f64, from, speed })
    }
}

/// Where the recording is at a moment.
struct Framed {
    card: Card,
    /// The same without the zoom.
    base: Card,
    /// What it is seen through, if that is not all of it.
    window: Option<Card>,
    webcam: Turn,
    /// How much of the way it is to where it goes without a stacked webcam.
    alone: f64,
}

pub struct Plan {
    pub project: Arc<Project>,
    pub w: u32,
    pub h: u32,
    pub time: Timeline,
    clips: Vec<ClipPlan>,
    /// The same without the webcam, for the moments a stacked one is out.
    alone: Option<Box<Plan>>,
    plain: Arc<Pixmap>,
    pointers: Arc<Pointers>,
    /// The size of the desktop's pointer, logical pixels.
    desktop: f32,
    sprites: Arc<Sprites>,
    /// Where the caption of the last picture is, in parts of it.
    worded: std::sync::Mutex<Option<[f32; 4]>>,
    rooms: Arc<Rooms>,
    /// What `plain` is of.
    ground: u64,
}

/// A moment of the video.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shot {
    /// On the timeline, ms.
    pub t: f64,
    /// Its place in `Timeline::spans`.
    pub span: usize,
    pub clip: usize,
    /// In the clip, ms.
    pub at: f64,
    /// In its recording: the same, unless it is held.
    pub seen: f64,
    pub speed: f64,
}

/// The decoded frames a shot is made of.
#[derive(Clone, Default)]
pub struct Pics {
    pub screen: Option<Arc<Frame>>,
    pub camera: Option<Arc<Frame>>,
    /// Who is in it (`recorder::matte`).
    pub matte: Option<Arc<Frame>>,
    pub back: Option<Arc<Frame>>,
}

/// `crop` as something that can be drawn.
pub fn crop(c: [f32; 4]) -> [f64; 4] {
    if !c.iter().all(|v| v.is_finite()) {
        return [0.0, 0.0, 1.0, 1.0];
    }
    let x = (c[0] as f64).clamp(0.0, 0.98);
    let y = (c[1] as f64).clamp(0.0, 0.98);
    [x, y, (c[2] as f64).clamp(0.02, 1.0 - x), (c[3] as f64).clamp(0.02, 1.0 - y)]
}

/// What the padding leaves of the output.
pub fn room(look: &FrameLook, w: u32, h: u32) -> Card {
    let (w, h) = (w as f64, h as f64);
    let short = w.min(h);
    let pad = look.pad.map(|p| if p.is_finite() { (p as f64).clamp(0.0, 0.45) * short } else { 0.0 });
    // top, right, bottom, left, like CSS.
    let (mut x, mut y, mut iw, mut ih) = (pad[3], pad[0], w - pad[1] - pad[3], h - pad[0] - pad[2]);
    if iw < w * 0.1 {
        (x, iw) = (w * 0.45, w * 0.1);
    }
    if ih < h * 0.1 {
        (y, ih) = (h * 0.45, h * 0.1);
    }
    Card { x, y, w: iw, h: ih }
}

/// Where a recording of `aspect` goes on the output, without zoom.
pub fn rest(look: &FrameLook, aspect: f64, w: u32, h: u32) -> Card {
    let Card { x, y, w: iw, h: ih } = room(look, w, h);
    let cw = iw.min(ih * aspect);
    let ch = cw / aspect;
    // All of the room on a side that is off by less than a pixel.
    let snug = |a: f64, b: f64| if (a - b).abs() < 1.0 { b } else { a };
    let (cw, ch) = (snug(cw, iw), snug(ch, ih));
    Card { x: x + (iw - cw) / 2.0, y: y + (ih - ch) / 2.0, w: cw, h: ch }
}

fn fine(v: f32, lo: f32, hi: f32) -> f32 {
    if v.is_finite() { v.clamp(lo, hi) } else { lo }
}

impl Plan {
    pub fn new(project: &Arc<Project>, (w, h): (u32, u32), parts: &mut Parts) -> Option<Plan> {
        let p = &**project;
        let (w, h) = (w.max(2), h.max(2));
        let look = &p.frame;
        let short = w.min(h) as f64;
        let bg = key(&[&look.background, &look.file, &look.colors, &look.angle, &w, &h]);
        let plain = parts.still(bg, || back::still(look, w, h))?;
        let crop = crop(look.crop);
        let radius = fine(look.radius, 0.0, 0.5) as f64 * short;
        let mut clips = vec![];
        // What is held starts from where its recording was.
        let mut order: Vec<usize> = (0..p.clips.len()).collect();
        order.sort_by_key(|i| p.clips[*i].still.is_some());
        for &i in &order {
            let clip = &p.clips[i];
            let laid = layout::lay(p, i, w, h);
            let base = laid.card;
            let shaded = if laid.layout == Layout::Fill {
                plain.clone()
            } else {
                let id = key(&[&bg, &base, &laid.camera, &radius, &look.shadow]);
                parts.still(id, || {
                    let mut pm = (*plain).clone();
                    for piece in [Some(base), laid.camera].into_iter().flatten() {
                        scene::bake(&mut pm, piece, radius, look.shadow, short);
                    }
                    Some(pm)
                })?
            };
            let track = parts.track(clip, p.cursor.smooth);
            // Zooms look at the recording; the camera at the part in use.
            let used = |x: f32, y: f32| [((x as f64 - crop[0]) / crop[2]) as f32, ((y as f64 - crop[1]) / crop[3]) as f32];
            let zooms: Vec<Zoom> = p
                .zooms
                .iter()
                .map(|z| {
                    let [x, y] = used(z.x, z.y);
                    let motion = if z.motion.is_empty() { &p.motion } else { &z.motion };
                    Zoom { x, y, scale: laid.scale(z.scale as f64) as f32, motion: motion.clone(), ..z.clone() }
                })
                .collect();
            let hand = |t: f64| {
                let [x, y] = track.at(t);
                used(x, y)
            };
            let pointer: Option<&dyn Fn(f64) -> [f32; 2]> = if track.is_empty() { None } else { Some(&hand) };
            let held = Held::of(p, clip);
            let still = |_: f64| held.map_or([0.5; 2], |h| hand(h.at));
            let pointer: Option<&dyn Fn(f64) -> [f32; 2]> = if held.is_some() && pointer.is_some() { Some(&still) } else { pointer };
            let mut camera = Camera::through(base, laid.view(), clip.id, &zooms, pointer);
            if let Some(h) = held {
                let was = order.iter().zip(&clips).find(|(n, _)| p.clips[**n].id == h.clip).map(|(_, c): (_, &ClipPlan)| c.camera.at(h.at, h.speed));
                camera.hold(was.unwrap_or(base));
            } else if laid.layout == Layout::Fill {
                let arrows: Vec<Arrow> = p.annots.iter().filter(|a| a.kind == AnnotKind::Arrow && !a.all && a.clip == clip.id).map(|a| (a.at as f64, (a.at + a.len) as f64, used(a.x + a.w, a.y + a.h))).collect();
                if pointer.is_some() || !arrows.is_empty() {
                    let own = |t: f64| if track.is_empty() { [0.5; 2] } else { hand(t) };
                    camera.pan(clip.len as f64, &|t| pointed(&arrows, t, own(t)));
                }
            }
            let moments = webcam::moments(p, clip.id, laid.camera.is_some());
            // A picture that is held has the ones of its recording.
            let mut pressed = if p.keys.show && held.is_none() { keys::strokes(p, clip, &track.log.keys) } else { vec![] };
            pressed.retain(|k| !k.hidden);
            clips.push(ClipPlan { crop, laid, camera, track, keys: pressed, shaded, held, moments, baked: clip.baked });
        }
        let mut clips: Vec<_> = order.into_iter().zip(clips).collect();
        clips.sort_by_key(|(i, _)| *i);
        let clips: Vec<ClipPlan> = clips.into_iter().map(|(_, c)| c).collect();
        let alone = if clips.iter().any(|c| c.laid.camera.is_some() && !c.moments.is_empty()) {
            let mut all = p.clone();
            all.frame.layout = layout::FIT.into();
            Some(Box::new(Plan::new(&Arc::new(all), (w, h), parts)?))
        } else {
            None
        };
        let style = &p.cursor.style;
        let pointers = match &parts.pointers {
            Some((s, kept)) if s == style => kept.clone(),
            _ => {
                let made = Arc::new(Pointers::new(style));
                parts.pointers = Some((style.clone(), made.clone()));
                made
            }
        };
        let desktop = *parts.size.get_or_insert_with(pointer::desktop_size);
        Some(Plan { project: project.clone(), w, h, time: Timeline::new(p), clips, alone, plain, pointers, desktop, sprites: parts.sprites.clone(), worded: Default::default(), rooms: parts.rooms.clone(), ground: bg })
    }

    /// Where the caption of the last picture that was painted is.
    pub fn worded(&self) -> Option<[f32; 4]> {
        *self.worded.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn shot(&self, t: f64) -> Option<Shot> {
        let s = self.time.at(t)?;
        let span = self.time.spans.iter().position(|o| std::ptr::eq(o, s))?;
        Some(Shot { t, span, clip: s.clip, at: s.clip_time(t), seen: s.seen(t), speed: s.speed })
    }

    /// The time of clip `id` in a shot, and how fast it goes: its own, or
    /// the one that is held in it.
    fn when(&self, shot: &Shot, id: u32) -> Option<(f64, f64)> {
        if self.project.clips[shot.clip].id == id {
            return Some((shot.at, shot.speed));
        }
        self.clips[shot.clip].held.filter(|h| h.clip == id).map(|h| (h.at, h.speed))
    }

    /// What the webcam is doing at `at` of the clip of span `n`. On a picture
    /// that is held, what it was, unless it has moments of its own.
    fn turned(&self, n: usize, at: f64) -> Turn {
        let spans = &self.time.spans;
        let own = &self.clips[spans[n].clip].moments;
        match webcam::held(&self.project, spans, n).filter(|_| own.is_empty()) {
            Some(h) => h.span.map_or(Turn::at(None), |m| webcam::turn(&self.clips[h.clip].moments, spans, m, h.at)),
            None => webcam::turn(own, spans, n, at),
        }
    }

    /// How close the view is then (`Camera::near`), held or not.
    fn near(&self, n: usize, at: f64, speed: f64) -> f64 {
        let own = self.clips[self.time.spans[n].clip].camera.near(at, speed);
        match webcam::held(&self.project, &self.time.spans, n).filter(|_| own == 0.0) {
            Some(h) => self.clips[h.clip].camera.near(h.at, h.speed),
            None => own,
        }
    }

    fn framed(&self, shot: &Shot) -> Framed {
        let clip = &self.clips[shot.clip];
        let webcam = self.turned(shot.span, shot.at);
        let at = |c: &ClipPlan| (c.camera.at(shot.at, shot.speed), c.camera.base, c.laid.window);
        let a = at(clip);
        let alone = if clip.laid.camera.is_some() { webcam.gone() } else { 0.0 };
        let (card, base, window) = match self.alone.as_ref().filter(|_| alone > 0.0).map(|p| at(&p.clips[shot.clip])) {
            Some(b) if alone >= 1.0 => b,
            Some(b) => (mix(a.0, b.0, alone), mix(a.1, b.1, alone), a.2.zip(b.2).map(|(a, b)| mix(a, b, alone))),
            None => a,
        };
        Framed { card, base, window, webcam, alone }
    }

    /// Where all of the recording is, crop or not, in parts of the picture.
    pub fn placed(&self, shot: &Shot) -> [f32; 4] {
        let clip = &self.clips[shot.clip];
        let r = all_of(self.framed(shot).card, clip.crop);
        let (w, h) = (self.w as f64, self.h as f64);
        [r.x / w, r.y / h, r.w / w, r.h / h].map(|v| v as f32)
    }

    /// How far the picture of a shot can be from its moment, ms of its clip:
    /// a frame of the recording and, when the video has fewer, one of its own
    /// (the nearest one is shown, that may still be to come).
    fn odd(&self, shot: &Shot) -> f64 {
        let p = &*self.project;
        let own = |fps: f32| if fps.is_finite() && fps >= 1.0 { 1000.0 / f64::from(fps) } else { 1000.0 / 30.0 };
        own(p.clips[shot.clip].fps).max(shot.speed * 1000.0 / super::export::spec(p, self).fps)
    }

    /// The finished picture. `shared`: use every thread for it. `out`: one
    /// of the right size to draw on.
    pub fn paint(&self, shot: Option<&Shot>, pics: &Pics, shared: bool, out: Option<Pixmap>) -> Option<Pixmap> {
        let mut out = match out.filter(|o| (o.width(), o.height()) == (self.w, self.h)) {
            Some(o) => o,
            None => Pixmap::new(self.w, self.h)?,
        };
        let (w, h) = (self.w as usize, self.h as usize);
        let back = pics.back.as_ref().map(|f| {
            let s = (w as f64 / f.w as f64).max(h as f64 / f.h as f64);
            let over = |side: usize, long: usize| Place { at: (side as f64 - long as f64 * s) / 2.0, scale: s, from: 0, to: long };
            Sampler::new(f, over(w, f.w), over(h, f.h), (0, w), (0, h))
        });
        let (Some(shot), Some(screen)) = (shot, &pics.screen) else {
            out.data_mut().copy_from_slice(self.plain.data());
            return Some(out);
        };
        let p = &*self.project;
        let own = &self.clips[shot.clip];
        let short = self.w.min(self.h) as f64;
        let Framed { card, base, window, webcam: turn, alone } = self.framed(shot);
        // The words go by what most of it looks like.
        let clip = self.alone.as_ref().filter(|_| alone >= 0.5).map_or(own, |p| &p.clips[shot.clip]);
        let halfway = alone > 0.0 && alone < 1.0;
        // What it is seen through: all that is drawn of it.
        let hole = window.unwrap_or(card);
        let grown = if window.is_some() { 1.0 } else { card.w / base.w };
        // Where it goes by while the picture is taken, if it moves.
        let way = sweep::path(|t| self.framed(&Shot { at: t, ..*shot }).card, shot, p.blur, on(hole, w, h));

        let mut hidden = None;
        let odd = self.odd(shot);
        for a in p.annots.iter().filter(|a| a.kind == AnnotKind::Blur && (a.all || self.when(shot, a.clip).is_some_and(|(at, _)| hides(a.at, a.len, at, odd)))) {
            notes::haze(hidden.get_or_insert_with(|| (**screen).clone()), [a.x, a.y, a.w, a.h], a.strength);
        }
        let frame = hidden.as_ref().unwrap_or(screen);
        let used = |at: f64, long: f64, side: usize| {
            let from = ((at * side as f64).round() as usize).min(side - 1);
            (from, (((at + long) * side as f64).round() as usize).clamp(from + 1, side))
        };
        let ((x0, x1), (y0, y1)) = (used(clip.crop[0], clip.crop[2], frame.w), used(clip.crop[1], clip.crop[3], frame.h));
        let place = |at: f64, long: f64, from: usize, to: usize| Place { at, scale: long / (to - from) as f64, from, to };
        let seen = |at: f64, long: f64, side: usize| {
            let from = ((at - 0.5).floor().max(0.0) as usize).min(side);
            (from, ((at + long + 0.5).ceil().max(0.0) as usize).clamp(from, side) - from)
        };
        let at = |c: &Card| [place(c.x, c.w, x0, x1), place(c.y, c.h, y0, y1)];
        let video = if way.is_empty() {
            let [px, py] = at(&card);
            Sampler::new(frame, px, py, seen(hole.x, hole.w, w), seen(hole.y, hole.h, h))
        } else {
            // All that it covers at some moment.
            let all = if window.is_some() { hole } else { way.iter().copied().reduce(around).unwrap_or(hole) };
            Sampler::moving(frame, &way.iter().map(at).collect::<Vec<_>>(), seen(all.x, all.w, w), seen(all.y, all.h, h))
        };

        let whole = all_of(card, clip.crop);
        let mut over = vec![];
        for a in p.annots.iter().filter(|a| a.kind != AnnotKind::Blur) {
            let (age, left) = match self.when(shot, a.clip) {
                _ if a.all => (shot.t, self.time.len - shot.t),
                Some((at, speed)) if shows(a.at, a.len, at) => ((at - a.at as f64) / speed, ((a.at + a.len) as f64 - at) / speed),
                _ => continue,
            };
            let drawn = notes::grown(a, age);
            let alpha = notes::fade(age, left);
            let held = notes::held(a, whole, &clip.laid);
            let goes = held.is_none() && !way.is_empty();
            let (a, whole) = held.as_ref().map_or((a, whole), |(a, r, _)| (a, *r));
            // The same place, to the hundredth of a pixel: the same drawing.
            let id = key(&[a, &[whole.x, whole.y, whole.w, whole.h].map(|v| (v * 100.0).round() as i64), &((drawn * 1000.0) as i32), &w, &h]);
            if let Some(s) = self.sprites.get(id, || notes::draw(a, whole, (self.w, self.h), drawn)) {
                // What is put on the recording goes with it.
                let s = if goes { sweep::along(&s, card, &way, (self.w, self.h)).unwrap_or(s) } else { s };
                over.push(Sprite { alpha: s.alpha * alpha, ..s });
            }
        }

        let filmed = pics.camera.as_ref().filter(|_| p.camera.show);
        let pose = filmed.and_then(|f| self.pose(f, shot.span, turn, shot.at, shot.speed));
        // Wherever it is, it is seen with what goes behind.
        let dressed = pose.and_then(|_| self.dressed(pics));
        let worn = dressed.as_ref().or(filmed);
        let mut scene = Scene {
            back: match back {
                Some(v) => Back::Video(v),
                None if halfway => Back::Still(&self.plain),
                None if clip.laid.window.is_some() || card == clip.camera.base => Back::Shaded(&clip.shaded),
                None => Back::Still(&self.plain),
            },
            screen: if clip.laid.layout == Layout::Fill {
                Tile { video, rect: card, radius: 0.0, shadow: 0.0, unit: short, way: vec![] }
            } else {
                let radius = fine(p.frame.radius, 0.0, 0.5) as f64 * short;
                // Only what is not seen through a window that stays.
                let edges = match &way[..] {
                    [a, .., b] if window.is_none() => [*a, card, *b].map(|c| (c, radius * c.w / base.w)).into(),
                    _ => vec![],
                };
                Tile { video, rect: hole, radius: radius * grown, shadow: p.frame.shadow, unit: short * grown, way: edges }
            },
            notes: over,
            dim: None,
            pointer: vec![],
            camera: worn.zip(pose.as_ref()).map(|(f, pose)| self.bubble(f, &own.laid, pose, pics.back.is_none() && !halfway)),
            // Stacked, the webcam is not over the recording: there is nothing
            // behind it to put out of focus.
            halo: if p.camera.halo && own.laid.camera.is_none() { fine(p.camera.halo_width, 0.0, 0.5) * pose.map_or(0.0, |p| p.halo as f32) } else { 0.0 },
            top: vec![],
        };
        if (p.cursor.show || p.cursor.clicking()) && !clip.track.is_empty() {
            self.pointer(&mut scene, shot, clip, whole, base);
            if clip.laid.window.is_some() {
                // It does not leave its piece.
                scene.notes.append(&mut scene.pointer);
            }
        }
        let mut worded = None;
        if p.captions.on {
            let line = p.captions.lines.iter().rev().find_map(|l| self.when(shot, l.clip).filter(|(at, _)| shows(l.at, l.len, *at)).map(|w| (l, w)));
            if let Some((l, (at, speed))) = line {
                let (age, left) = ((at - l.at as f64) / speed, ((l.at + l.len) as f64 - at) / speed);
                let (look, size) = (&p.captions, (self.w, self.h));
                let spot = clip.laid.spot(look.place);
                let rect = |at: f64| self.pose(filmed?, shot.span, self.turned(shot.span, at), at, shot.speed).map(|p| p.rect);
                let wide = (spot, if own.held.is_some() || webcam::still(&p.camera, &own.moments) {
                    self.room(scene.camera.as_ref().map(|c| c.rect), spot)
                } else {
                    // The least there is while it is read, or its words would
                    // go from one row to another.
                    let s = &self.time.spans[shot.span];
                    let (from, to) = ((l.at as f64).max(s.from), ((l.at + l.len) as f64).min(s.from + (s.end - s.start) * s.speed));
                    let n = ((to - from) / 100.0).clamp(1.0, 600.0).ceil();
                    (0..=n as usize).map(|i| self.room(rect(from + (to - from) * i as f64 / n), spot)).fold(f64::INFINITY, f64::min)
                });
                // All of its plate, also when its words come one by one.
                worded = notes::seat(look, "", &l.text, size, wide, notes::GROW, f64::INFINITY).map(|s| {
                    let (w, h) = (self.w as f64, self.h as f64);
                    [s.x / w, s.y / h, s.w / w, s.h / h].map(|v| v as f32)
                });
                let how = said::how(look);
                let shown = scene.top.len();
                scene.top.extend(if how == said::How::Build {
                    None
                } else if age < notes::GROW {
                    notes::caption(look, &l.text, size, wide, age, left)
                } else {
                    // It does not change any more.
                    let id = key(&[&l.text, &look.font, &look.size, &look.color, &size, &wide]);
                    let all = self.sprites.get(id, || notes::caption(look, &l.text, size, wide, notes::GROW, f64::INFINITY));
                    all.map(|s| Sprite { alpha: notes::fade(age, left), ..s })
                });
                if how != said::How::Whole {
                    let words: Vec<[f64; 2]> = spoken::moments(l).iter().map(|w| w.map(|v| v / shot.speed)).collect();
                    scene.top.extend(self.told(&said::Told { look, line: &l.text, words: &words, out: size, place: wide, age, left }));
                }
                if halfway {
                    // They change places: out in one, in in the other.
                    scene.top[shown..].iter_mut().for_each(|s| s.alpha *= (1.0 - 2.0 * alone).abs() as f32);
                }
            }
        }
        let pressed = self.clips.iter().flat_map(|c| &c.keys).rev().find_map(|k| self.when(shot, k.clip).filter(|(at, _)| shows(k.at, k.len, *at)).map(|w| (k, w)));
        if let Some((k, (at, speed))) = pressed {
            let (face, size) = (k.face(at), (self.w, self.h));
            // Where the captions go, and the one there is if it is taller.
            let said = worded.map(|[x, y, w, h]| Card { x: f64::from(x) * self.w as f64, y: f64::from(y) * self.h as f64, w: f64::from(w) * self.w as f64, h: f64::from(h) * self.h as f64 });
            let usual = keys::captions(p, &clip.laid, size);
            let said = said.filter(|s| usual.is_none_or(|u| s.h > u.h + 4.0));
            // All of the frame is not something to keep off of.
            let whole = [turn.from, turn.to].contains(&Some(MomentKind::Full));
            let cam = scene.camera.as_ref().map(|c| c.rect).filter(|_| !whole);
            let busy: Vec<Card> = usual.into_iter().chain(said).chain(cam).collect();
            // By what it says: a face tells nobody.
            let id = key(&[&"keys", &face.says(), &p.keys.size, &p.keys.place, &size, &busy]);
            let drawn = self.sprites.get(id, || keys::draw(face, &p.keys, &clip.laid, size, &busy));
            scene.top.extend(drawn.map(|s| Sprite { alpha: keys::solid(k, at, speed), ..s }));
        }
        *self.worded.lock().unwrap_or_else(|e| e.into_inner()) = worded;
        scene.draw(&mut out, shared);
        Some(out)
    }

    /// What a caption has of its own while it is said, that stays as it is
    /// from the moment a word is there to the next one.
    fn told(&self, t: &said::Told) -> Option<Sprite> {
        let how = said::how(t.look);
        let make = |t: &said::Told| if how == said::How::Build { said::build(t) } else { said::mark(t) };
        let Some(n) = said::still(how, t.words, t.age).filter(|_| how == said::How::Build || t.age >= notes::GROW) else { return make(t) };
        let look = t.look;
        let id = key(&[&"told", &n, &look.spoken, &t.line, &look.font, &look.size, &look.color, &look.mark, &t.out, &t.place]);
        let s = self.sprites.get(id, || make(&said::Told { left: f64::INFINITY, ..*t }))?;
        Some(Sprite { alpha: notes::fade(t.age, t.left), ..s })
    }

    /// The webcam with what goes behind who is in it, if that is not its room.
    fn dressed(&self, pics: &Pics) -> Option<Arc<Frame>> {
        const KEPT: usize = 8;
        let look = &self.project.camera;
        let (cam, matte) = (pics.camera.as_ref()?, pics.matte.as_ref()?);
        let behind = dress::behind(look)?;
        let own = look.room == "none" && look.room_color.is_empty();
        if let (true, Some(f)) = (own, &pics.back) {
            // It moves too.
            let own = dress::backdrop(dress::View::Video(f), cam, look.mirror);
            return Some(Arc::new(dress::dress(cam, matte, &own.as_ref().map_or(behind, dress::Behind::Picture))));
        }
        let id = key(&[&self.ground, &look.room, &look.room_blur, &look.room_color, &look.mirror]);
        let worn = {
            let mut kept = self.rooms.worn.lock().unwrap_or_else(|e| e.into_inner());
            let same = kept.iter().find(|w| Arc::ptr_eq(&w.0, cam) && Arc::ptr_eq(&w.1, matte) && w.2 == id).map(|w| w.3.clone());
            same.unwrap_or_else(|| {
                kept.truncate(KEPT - 1);
                kept.push_front(Worn(cam.clone(), matte.clone(), id, Arc::default()));
                kept[0].3.clone()
            })
        };
        // Whoever comes second waits for the first.
        let made = worn.get_or_init(|| {
            let ground = if own { self.ground_for(cam) } else { None };
            Arc::new(dress::dress(cam, matte, &ground.as_deref().map_or(behind, dress::Behind::Picture)))
        });
        Some(made.clone())
    }

    /// The background of the video, that stays still, as big as `cam`.
    fn ground_for(&self, cam: &Frame) -> Option<Arc<Frame>> {
        let mirror = self.project.camera.mirror;
        let id = key(&[&self.ground, &cam.w, &cam.h, &cam.color, &mirror]);
        let mut kept = self.rooms.own.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(r) = kept.iter().find(|r| r.0 == id) {
            return Some(r.1.clone());
        }
        let made = Arc::new(dress::backdrop(dress::View::Still(&self.plain), cam, mirror)?);
        // The webcam and its small copy.
        kept.truncate(1);
        kept.insert(0, (id, made.clone()));
        Some(made)
    }

    /// How wide a caption can be: it keeps off the webcam when there is
    /// enough left for it in the middle.
    fn room(&self, camera: Option<Card>, spot: Spot) -> f64 {
        let (w, h) = (self.w as f64, self.h as f64);
        let most = w * notes::WIDEST;
        // On the seam of two pieces there is nothing beside it.
        let Spot::Floor(floor) = spot else { return most };
        let top = if floor == notes::FLOOR { 0.8 } else { floor - 0.1 };
        let Some(c) = camera.filter(|c| c.y < h * floor && c.y + c.h > h * top) else { return most };
        let beside = (c.x - w / 2.0).max(w / 2.0 - c.x - c.w);
        let free = 2.0 * (beside - w.min(h) * 0.02);
        if free > w * 0.42 { free.min(most) } else { most }
    }

    /// Where the webcam is at `at` of the clip of span `n`; None when it is
    /// out.
    fn pose(&self, f: &Frame, n: usize, turn: Turn, at: f64, speed: f64) -> Option<Pose> {
        let laid = &self.clips[self.time.spans[n].clip].laid;
        let c = &self.project.camera;
        let part = crop(c.crop);
        let of = (part[2] * f.w as f64, part[3] * f.h as f64);
        webcam::pose(c, laid, || self.near(n, at, speed), turn, of, (self.w as f64, self.h as f64))
    }

    /// The webcam in its shape: a bubble, or its piece of the frame. The
    /// shadow of a piece may be on the background already.
    fn bubble<'a>(&self, f: &'a Frame, laid: &Laid, pose: &Pose, shaded: bool) -> Tile<'a> {
        let c = &self.project.camera;
        let short = self.w.min(self.h) as f64;
        let part = crop(c.crop);
        let (pw, ph) = (part[2] * f.w as f64, part[3] * f.h as f64);
        let rect = pose.rect;
        let (bw, bh) = (rect.w, rect.h);
        // The part of the webcam that fills it.
        let sw = pw.min(ph * bw / bh) / pose.zoom;
        let sh = sw * bh / bw;
        // A wide piece leaves out more of the chest than of the head.
        let over = if laid.camera.is_some() { 0.35 } else { 0.5 };
        let inside = |at: f64, long: f64, s: f64, over: f64, side: usize, to: f64, size: f64| {
            let start = at * side as f64 + (long - s) * over;
            let from = start.max(0.0) as usize;
            let end = ((start + s).ceil() as usize).clamp(from + 1, side);
            let scale = size / s;
            Place { at: to - (start - from as f64) * scale, scale, from: from.min(side - 1), to: end }
        };
        // Every pixel it touches, and no doubt about the last one: its shape
        // is measured with less precision.
        let clip = |at: f64, long: f64, side: usize| {
            let from = ((at - 0.01).floor().max(0.0) as usize).min(side);
            (from, ((at + long + 0.01).ceil().max(0.0) as usize).clamp(from, side) - from)
        };
        let (across, down) = (clip(rect.x, bw, self.w as usize), clip(rect.y, bh, self.h as usize));
        // Mirrored, the pixels it is on go the other way around: when it is
        // not on whole ones, what is left at each end changes sides too.
        let x = if c.mirror { (2 * across.0 + across.1) as f64 - rect.x - bw } else { rect.x };
        let (px, py) = (inside(part[0], pw, sw, 0.5, f.w, x, bw), inside(part[1], ph, sh, over, f.h, rect.y, bh));
        let mut video = Sampler::new(f, px, py, across, down);
        video.mirror = c.mirror;
        if laid.camera.is_some() {
            let look = &self.project.frame;
            return Tile { video, rect, radius: fine(look.radius, 0.0, 0.5) as f64 * short, shadow: if shaded { 0.0 } else { look.shadow }, unit: short, way: vec![] };
        }
        Tile { video, rect, radius: bw.min(bh) / 2.0 * pose.round, shadow: c.shadow * pose.shadow as f32, unit: short * 0.7, way: vec![] }
    }

    /// The pointer at a moment of the timeline, in parts of the recording.
    fn hand(&self, t: f64) -> Option<([f32; 2], &Span)> {
        let s = self.time.at(t)?;
        Some((self.clips[s.clip].track.at(s.seen(t)), s))
    }

    /// Since when the recording runs in a piece, in its clip: holding a
    /// picture does not count as a cut.
    fn begun(&self, n: usize) -> f64 {
        let s = &self.time.spans[n];
        let id = self.project.clips[s.clip].id;
        let before = n.checked_sub(1).and_then(|b| self.clips[self.time.spans[b].clip].held).filter(|h| h.clip == id && h.at == s.from);
        self.clips[s.clip].held.or(before).map_or(s.from, |h| h.from)
    }

    /// For a video that starts again: how much of the way back to its first
    /// place the pointer is at `t`.
    fn homing(&self, t: f64) -> f64 {
        if !self.project.cursor.loops || self.time.len <= 0.0 {
            return 0.0;
        }
        let (from, to) = super::range(&self.project, self.time.len);
        let back = ((to - from) * 0.3).min(1400.0);
        ease((t - (to - back)) / back)
    }

    fn pointer(&self, scene: &mut Scene, shot: &Shot, clip: &ClipPlan, whole: Whole, base: Card) {
        // Held in the middle of whatever it was doing.
        let shot = &clip.held.map_or(*shot, |h| Shot { at: h.at, speed: h.speed, ..*shot });
        let look = &self.project.cursor;
        let info = &self.project.clips[shot.clip];
        let grown = whole.w * clip.crop[2] / base.w;
        // Output pixels per recorded pixel, at rest.
        let per = base.w / (info.width.max(1) as f64 * clip.crop[2]);
        let scale = if info.scale.is_finite() && info.scale > 0.0 { info.scale } else { 1.0 };
        let mut size = self.desktop * scale * fine(look.size, 0.1, 12.0) * per as f32;
        if !look.constant {
            size *= grown as f32;
        }

        let home = self.homing(shot.t);
        let start = self.hand(super::range(&self.project, self.time.len).0).map(|h| h.0);
        let place = |at: f64, t: f64| {
            let p = clip.track.at(at);
            let k = self.homing(t) as f32;
            let p = match start {
                Some(s) if k > 0.0 => [p[0] + (s[0] - p[0]) * k, p[1] + (s[1] - p[1]) * k],
                _ => p,
            };
            (whole.x + p[0] as f64 * whole.w, whole.y + p[1] as f64 * whole.h, p)
        };
        let before = |ms: f64| place((shot.at - ms * shot.speed).max(0.0), (shot.t - ms).max(0.0));
        let from = self.begun(shot.span);

        // The mark of each click stays where it was; a light goes along with
        // the pointer, if it is seen.
        let ms = look.click_ms.clamp(50, 5000) as f64;
        if look.clicking() && clicks::KINDS.contains(&look.click.as_str()) {
            let color = back::color(&look.click_color, [255, 255, 255, 153]);
            let (alpha, around) = (fine(look.click_opacity, 0.0, 1.0), size * fine(look.click_size, 0.1, 10.0));
            for c in clip.track.clicks((shot.at - ms * shot.speed).max(from), shot.at) {
                let t = ((shot.at - c.down) / shot.speed / ms) as f32;
                let (x, y) = if look.click == "spotlight" && look.show {
                    let (x, y, _) = place(shot.at, shot.t);
                    (x, y)
                } else {
                    (whole.x + c.x as f64 * whole.w, whole.y + c.y as f64 * whole.h)
                };
                let r = clicks::reach(around) as f64;
                let (x0, y0) = ((x - r).floor(), (y - r).floor());
                let side = (r * 2.0).ceil() as u32 + 2;
                let at = ((x - x0) as f32, (y - y0) as f32);
                if let Some(pm) = clicks::draw(&look.click, t, around, color, alpha, at, side.min(6000)) {
                    scene.pointer.push(Sprite { pix: Arc::new(pm), x: x0 as i32, y: y0 as i32, alpha: 1.0 });
                }
                if look.click == "spotlight" {
                    let (by, from, to) = clicks::dim(t, around, alpha);
                    if scene.dim.as_ref().is_none_or(|d| d.by < by) {
                        scene.dim = Some(Dim { x: x as f32, y: y as f32, by, from, to });
                    }
                }
            }
        }

        if !look.show || clip.baked {
            return;
        }
        let (x, y, p) = place(shot.at, shot.t);
        let crop = clip.crop;
        let out = |v: f32, at: f64, long: f64| (at - v as f64).max(v as f64 - at - long).max(0.0) / long;
        if out(p[0], crop[0], crop[2]).max(out(p[1], crop[1], crop[3])) > 0.004 {
            return;
        }
        let (shape, since) = if home > 0.85 {
            self.time.spans.first().map_or(("default", 0.0), |s| self.clips[s.clip].track.shape(s.seen(s.start)))
        } else {
            clip.track.shape(shot.at)
        };
        // What was being used had it hidden, as while typing.
        if shape == "none" {
            return;
        }
        let (shape, since) = if look.fixed { ("default", 0.0) } else { (shape, since) };
        let Some(cast) = self.pointers.get(shape, size, shot.at - since) else { return };
        let press = press(clip.track.clicks((shot.at - 60_000.0).max(0.0), shot.at), shot.at, shot.speed, look.bounce_ms.clamp(20, 2000) as f64);
        let k = Pointers::fit(size) * (1.0 - fine(look.bounce, 0.0, 0.8) * press as f32).max(0.05);
        // It hangs from its tip: what is below stays behind.
        let sway = fine(look.sway, 0.0, 1.0);
        let turn = if sway > 0.0 {
            // Its speed in its own sizes a second, over a moment.
            let v = (0..6).map(|i| (before(i as f64 * 22.0).0 - before((i + 1) as f64 * 22.0).0) * (6 - i) as f64).sum::<f64>() / 21.0 / 0.022;
            (v / size as f64 / 14.0).tanh() as f32 * 16.0 * sway
        } else {
            0.0
        };
        let blur = fine(look.blur, 0.0, 1.0) as f64;
        let (ox, oy, _) = before(blur * 34.0);
        let path = (ox - x, oy - y);
        if let Some(s) = cast_at(&cast, (x, y), k, turn, path, 1.0 - 0.55 * blur) {
            scene.pointer.push(s);
        }
    }
}

/// From when to when an arrow is there, and what it points at.
type Arrow = (f64, f64, [f32; 2]);

/// What is worth seeing at `t`: the pointer or, while there is an arrow, what
/// it points at. It goes from one to the other in a moment.
fn pointed(arrows: &[Arrow], t: f64, hand: [f32; 2]) -> [f32; 2] {
    const GO: f64 = 600.0;
    arrows.iter().fold(hand, |to, (from, end, tip)| {
        let k = ease((t - from + GO) / GO).min(ease((end + GO - t) / GO)) as f32;
        [to[0] + (tip[0] - to[0]) * k, to[1] + (tip[1] - to[1]) * k]
    })
}

/// The part of `c` that is on a picture `w` by `h`.
fn on(c: Card, w: usize, h: usize) -> Card {
    let side = |at: f64, long: f64, all: usize| {
        let from = at.clamp(0.0, all as f64);
        (from, (at + long).clamp(from, all as f64) - from)
    };
    let ((x, w), (y, h)) = (side(c.x, c.w, w), side(c.y, c.h, h));
    Card { x, y, w, h }
}

/// What two of them cover, and what is between.
fn around(a: Card, b: Card) -> Card {
    let (x, y) = (a.x.min(b.x), a.y.min(b.y));
    Card { x, y, w: (a.x + a.w).max(b.x + b.w) - x, h: (a.y + a.h).max(b.y + b.h) - y }
}

/// All of the recording, from where the part that is used is.
fn all_of(card: Card, crop: [f64; 4]) -> Whole {
    let (w, h) = (card.w / crop[2], card.h / crop[3]);
    Whole { x: card.x - crop[0] * w, y: card.y - crop[1] * h, w, h }
}

fn shows(at: u64, len: u64, t: f64) -> bool {
    t >= at as f64 && t < (at + len) as f64
}

/// The same for what must not be seen: also when the picture of `t` may be
/// up to `odd` ms from there. A frame too many is nothing, one too few is
/// the secret.
fn hides(at: u64, len: u64, t: f64, odd: f64) -> bool {
    t >= at as f64 - odd && t < (at + len) as f64 + odd
}

/// How pressed the pointer looks, 0..1 (a bit under 0 when it comes back).
fn press(clicks: &[super::track::Click], t: f64, speed: f64, ms: f64) -> f64 {
    let Some(c) = clicks.last() else { return 0.0 };
    let half = ms * 0.5;
    let down = ((t - c.down) / speed / half).clamp(0.0, 1.0);
    let down = 1.0 - (1.0 - down).powi(2);
    // Let go sooner than it went down: it still goes all the way.
    let up = (t - c.up.max(c.down + half * speed)) / speed / (ms * 1.6);
    if up <= 0.0 {
        return down;
    }
    let u = up.min(1.0) - 1.0;
    1.0 - (1.0 + 2.4 * u.powi(3) + 1.4 * u.powi(2))
}

/// The pointer with its hot point at `at`, `k` times its picture, turned
/// `turn` degrees and drawn out along `path` (where it was a moment ago).
/// `solid` of it stays where it is, so that it can always be followed.
fn cast_at(cast: &pointer::Cast, at: (f64, f64), k: f32, turn: f32, path: (f64, f64), solid: f64) -> Option<Sprite> {
    let far = |x: f32, y: f32| ((x - cast.hot.0).powi(2) + (y - cast.hot.1).powi(2)).sqrt();
    let (w, h) = (cast.pix.width() as f32, cast.pix.height() as f32);
    let r = (far(0.0, 0.0).max(far(w, 0.0)).max(far(0.0, h)).max(far(w, h)) * k).ceil() as f64 + 2.0;
    let side = (2.0 * r).ceil() as u32 + 1;
    let (x0, y0) = ((at.0 - r).floor(), (at.1 - r).floor());
    if !(x0.abs() < 1e6 && y0.abs() < 1e6) || side > 3000 {
        return None;
    }
    let mut one = Pixmap::new(side, side)?;
    let t = Transform::from_translate((at.0 - x0) as f32, (at.1 - y0) as f32)
        .pre_concat(Transform::from_rotate(turn))
        .pre_scale(k, k)
        .pre_translate(-cast.hot.0, -cast.hot.1);
    let look = PixmapPaint { quality: FilterQuality::Bilinear, ..Default::default() };
    one.draw_pixmap(0, 0, cast.pix.as_ref(), &look, t, None);
    let long = path.0.hypot(path.1);
    if long < 1.2 {
        return Some(Sprite { pix: Arc::new(one), x: x0 as i32, y: y0 as i32, alpha: 1.0 });
    }
    // Many of it, one pixel or so apart, less and less of each.
    let most = side as f64 * 0.9;
    let path = if long > most { (path.0 * most / long, path.1 * most / long) } else { path };
    let n = (long.min(most).ceil() as usize).clamp(2, 64);
    let steps: Vec<(i32, i32, u32)> = (0..n)
        .map(|i| {
            let u = i as f64 / (n - 1) as f64;
            let part = (1.0 - solid) * 2.0 * (1.0 - u) / n as f64 + if i == 0 { solid } else { 0.0 };
            ((path.0 * u).round() as i32, (path.1 * u).round() as i32, (part * 65536.0) as u32)
        })
        .collect();
    let all: u32 = steps.iter().map(|s| s.2).sum();
    let (lx, ly) = (steps.iter().map(|s| s.0).min()?, steps.iter().map(|s| s.1).min()?);
    let (hx, hy) = (steps.iter().map(|s| s.0).max()?, steps.iter().map(|s| s.1).max()?);
    let (w, h) = (side as usize + (hx - lx) as usize, side as usize + (hy - ly) as usize);
    let mut sum = vec![[0u32; 4]; w * h];
    let from = one.data().as_chunks::<4>().0;
    for (dx, dy, part) in steps {
        let (dx, dy) = ((dx - lx) as usize, (dy - ly) as usize);
        for (y, row) in from.chunks_exact(side as usize).enumerate() {
            for (o, p) in sum[(y + dy) * w + dx..].iter_mut().zip(row) {
                if p[3] > 0 {
                    for c in 0..4 {
                        o[c] += p[c] as u32 * part;
                    }
                }
            }
        }
    }
    let mut out = Pixmap::new(w as u32, h as u32)?;
    for (o, s) in out.data_mut().as_chunks_mut::<4>().0.iter_mut().zip(&sum) {
        *o = s.map(|v| ((v + all / 2) / all).min(255) as u8);
    }
    Some(Sprite { pix: Arc::new(out), x: x0 as i32 + lx, y: y0 as i32 + ly, alpha: 1.0 })
}
