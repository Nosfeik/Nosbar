//! A project into a file. Frames are decoded in order, drawn many at a time
//! and handed to ffmpeg in order again, that encodes them with whatever
//! there is: an NVIDIA card, the integrated GPU or the processor.

use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{channel, sync_channel, Receiver, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use super::super::matte;
use super::super::project::{ExportOpts, Project};
use super::super::subs;
use super::child;
use super::decode::{Stream, Want};
use super::plan::{Parts, Pics, Plan, Shot};
use super::planes::{self, Frame, Pool};
use super::probe::{self, Video};
use super::sound::{self, Mixer};

/// For an encoder to show that it works.
const PATIENCE: Duration = Duration::from_secs(8);

/// What makes the video small.
#[derive(Clone, Debug, PartialEq)]
pub enum Codec {
    Nvenc,
    Vaapi(PathBuf),
    Software,
    /// Half the size of the others, by the processor: faster than frames are
    /// drawn, and better for its size than what the GPUs make. The one of AMD
    /// also has two lines too many at 1080.
    Av1,
    /// For a WebM where there is no AV1.
    Vp9,
}

fn read(path: impl AsRef<Path>) -> String {
    std::fs::read_to_string(path).unwrap_or_default().trim().to_string()
}

/// The NVIDIA card, if it is there and it is worth using: on battery it is not woken
/// up for this, the integrated GPU encodes faster than frames are drawn.
fn rtx() -> bool {
    let Ok(cards) = std::fs::read_dir("/sys/bus/pci/drivers/nvidia") else { return false };
    let mut cards = cards.flatten().map(|e| e.path()).filter(|p| p.join("power/runtime_status").exists()).peekable();
    if cards.peek().is_none() {
        return false;
    }
    let plugged = || {
        let supplies = std::fs::read_dir("/sys/class/power_supply").into_iter().flatten().flatten();
        let mut mains = supplies.map(|e| e.path()).filter(|p| read(p.join("type")) == "Mains").peekable();
        mains.peek().is_none() || mains.any(|p| read(p.join("online")) == "1")
    };
    cards.any(|c| read(c.join("power/runtime_status")) == "active") || plugged()
}

/// Render nodes that are not NVIDIA's, which has no VAAPI worth the name.
fn nodes() -> Vec<PathBuf> {
    let mut all: Vec<PathBuf> = std::fs::read_dir("/dev/dri").into_iter().flatten().flatten().map(|e| e.path()).collect();
    all.retain(|p| {
        let name = p.file_name().unwrap_or_default().to_string_lossy().into_owned();
        name.starts_with("renderD") && read(format!("/sys/class/drm/{name}/device/vendor")) != "0x10de"
    });
    all.sort();
    all
}

impl Codec {
    /// Options before the inputs and for the video.
    fn args(&self, quality: f32) -> (Vec<String>, Vec<String>) {
        // From passable to beyond what anyone can tell apart.
        let q = if quality.is_finite() { quality.clamp(0.0, 1.0) } else { 0.8 };
        let qp = (34.0 - 18.0 * q).round() as i32;
        // They count to 63.
        let far = (50.0 - 25.0 * q).round() as i32;
        let own = |s: &str| s.split_whitespace().map(str::to_string).collect::<Vec<_>>();
        match self {
            Codec::Nvenc => (vec![], own(&format!("-vf setsar=1 -c:v h264_nvenc -preset p5 -tune hq -rc vbr -cq {} -b:v 0 -spatial-aq 1 -bf 2 -profile:v high", qp + 2))),
            Codec::Vaapi(node) => {
                let before = vec!["-vaapi_device".into(), node.to_string_lossy().into_owned()];
                (before, own(&format!("-vf setsar=1,format=nv12,hwupload -c:v h264_vaapi -rc_mode CQP -qp {qp} -profile:v high")))
            }
            Codec::Software => (vec![], own(&format!("-vf setsar=1 -c:v libx264 -preset veryfast -crf {qp} -profile:v high -pix_fmt yuv420p"))),
            Codec::Av1 => (vec![], own(&format!("-vf setsar=1 -c:v libsvtav1 -preset 10 -crf {far} -pix_fmt yuv420p"))),
            Codec::Vp9 => (vec![], own(&format!("-vf setsar=1 -c:v libvpx-vp9 -deadline realtime -cpu-used 8 -row-mt 1 -crf {far} -b:v 0 -pix_fmt yuv420p"))),
        }
    }

    /// It can encode this size, tried with a few frames.
    fn works(&self, w: u32, h: u32) -> bool {
        let (before, video) = self.args(0.8);
        let mut cmd = child::command("ffmpeg");
        cmd.args(["-hide_banner", "-loglevel", "error", "-nostdin"])
            .args(before)
            .args(["-f", "lavfi", "-i", &format!("color=s={w}x{h}:r=30:d=1"), "-frames:v", "4"])
            .args(video)
            .args(["-f", "null", "-"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        // A GPU that is there and does not answer is not one to wait for.
        child::spawn(cmd).and_then(|mut c| child::wait(&mut c, &AtomicBool::new(false), Some(PATIENCE))).is_ok_and(|s| s.success())
    }

    /// The one for an export with `look`.
    fn of(look: &ExportOpts, w: u32, h: u32) -> Result<Codec, String> {
        if !look.av1() {
            return Ok(Codec::pick(w, h));
        }
        let vp9 = (look.ext() == "webm").then_some(Codec::Vp9);
        [Codec::Av1].into_iter().chain(vp9).find(|c| c.works(w, h)).ok_or_else(|| "ffmpeg: no AV1 encoder (libsvtav1)".into())
    }

    fn pick(w: u32, h: u32) -> Codec {
        if let Ok(forced) = std::env::var("NOSBAR_REC_ENCODER") {
            return match forced.as_str() {
                "nvenc" => Codec::Nvenc,
                "vaapi" => nodes().into_iter().next().map_or(Codec::Software, Codec::Vaapi),
                _ => Codec::Software,
            };
        }
        let all = rtx().then_some(Codec::Nvenc).into_iter().chain(nodes().into_iter().map(Codec::Vaapi));
        all.into_iter().find(|c| c.works(w, h)).unwrap_or(Codec::Software)
    }
}

/// What a finished file has to be.
pub struct Spec {
    pub w: u32,
    pub h: u32,
    pub fps: f64,
    /// Of the timeline: where it starts, and how many go out.
    pub first: u64,
    pub frames: u64,
    /// Only a few stretches of it, to know what all of it takes.
    taste: Option<Taste>,
}

/// So many stretches, this long, spread over all of it.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Taste {
    runs: u64,
    each: u64,
}

impl Taste {
    /// None: all of it is little more than that.
    fn of(frames: u64, fps: f64, gif: bool) -> Option<Taste> {
        // A zoom or a page that moves is what weighs, and lasts a second.
        let secs = frames as f64 / fps;
        let t = Taste { runs: (secs / 4.0).clamp(4.0, 12.0) as u64, each: if gif { 8 } else { 12 } };
        (t.runs * t.each * 3 / 2 < frames).then_some(t)
    }
}

impl Spec {
    /// How many frames are drawn, and which one of the timeline is each.
    fn drawn(&self) -> u64 {
        self.taste.map_or(self.frames, |t| t.runs * t.each)
    }

    fn nth(&self, n: u64) -> u64 {
        let Some(t) = self.taste else { return self.first + n };
        let (run, in_it) = (n / t.each, n % t.each);
        let middle = (2 * run + 1) * self.frames / (2 * t.runs);
        self.first + (middle - t.each / 2) + in_it
    }
}

/// "60", or "60000/1001" for the rates that are not whole.
pub fn rate(fps: f64) -> String {
    let ntsc = (fps * 1.001).round() * 1000.0 / 1001.0;
    if (fps - fps.round()).abs() < 1e-3 {
        format!("{}", fps.round())
    } else if (fps - ntsc).abs() < 2e-3 {
        format!("{}/1001", (ntsc * 1001.0).round())
    } else {
        format!("{fps:.4}")
    }
}

/// The frames of every shot, in order.
struct Feed {
    plan: Arc<Plan>,
    fps: f64,
    pools: [Arc<Pool>; 3],
    videos: Vec<[Option<Video>; KINDS]>,
    open: Vec<((usize, usize), f64, Stream)>,
    back: Option<Stream>,
    /// Of the background.
    frame: u64,
}

/// Which frame of a stream at `fps` is on at `at`, if the first one is at `from`.
fn nth(at: f64, from: f64, fps: f64) -> u64 {
    ((at - from) * fps / 1000.0 + 0.02) as u64
}

/// The screen, the webcam, who is in front of it.
const KINDS: usize = 3;

/// The file of the webcam of a clip, if one is to be shown.
pub fn camera_file(p: &Project, clip: usize) -> Option<PathBuf> {
    let (look, clip) = (&p.camera, &p.clips[clip]);
    if !look.show {
        None
    } else if !look.file.is_empty() {
        Some(PathBuf::from(&look.file))
    } else {
        (clip.camera && !clip.dir.is_empty()).then(|| Path::new(&clip.dir).join("camera.mkv"))
    }
}

impl Feed {
    /// From frame `first` of the timeline on.
    fn new(plan: Arc<Plan>, fps: f64, first: u64) -> Result<Feed, String> {
        let p = plan.project.clone();
        let mut videos = vec![];
        for (i, clip) in p.clips.iter().enumerate() {
            let used = plan.time.spans.iter().any(|s| s.clip == i);
            let screen = if used { Some(probe::probe(&sound::file(clip))?) } else { None };
            // A video without its webcam is still a video.
            let camera = camera_file(&p, i).filter(|_| used).and_then(|f| probe::probe(&f).ok());
            // Its room is not shown because something is missing.
            let matte = match &camera {
                Some(_) if matte::wanted(&p) => Some(probe::probe(&super::matte_file(&p, i).ok_or_else(matte::none)?)?),
                _ => None,
            };
            videos.push([screen, camera, matte]);
        }
        let mut frame = 0;
        let back = (p.frame.background == "video" && !p.frame.file.is_empty())
            .then(|| probe::probe(Path::new(&p.frame.file)).ok())
            .flatten()
            .map(|v| {
                // It goes round: as far into it as it would be by now.
                frame = first % ((v.len as f64 * fps / 1000.0).round() as u64).max(1);
                let s = (plan.w as f64 / v.width as f64).max(plan.h as f64 / v.height as f64).min(1.0);
                let side = |n: u32| ((n as f64 * s / 2.0).ceil() as u32 * 2).max(2);
                let size = Some((side(v.width), side(v.height)));
                Stream::open(Want { file: PathBuf::from(&p.frame.file), video: v, from: 0.0, fps, size, ahead: 4, looped: true }, 0, &Arc::default())
            });
        Ok(Feed { plan, fps, pools: Default::default(), videos, open: vec![], back, frame })
    }

    /// The video `kind` of a piece, from what is seen at `at` on.
    fn start(&mut self, span: usize, kind: usize, at: f64) {
        if self.open.iter().any(|o| o.0 == (span, kind)) {
            return;
        }
        let plan = self.plan.clone();
        let s = &plan.time.spans[span];
        let Some(video) = &self.videos[s.clip][kind] else { return };
        let file = match kind {
            0 => Some(sound::file(&plan.project.clips[s.clip])),
            1 => camera_file(&plan.project, s.clip),
            _ => super::matte_file(&plan.project, s.clip),
        };
        let Some(file) = file else { return };
        // A fast piece needs fewer frames than it has.
        let fps = (video.fps as f64).min(self.fps / s.speed);
        // Counted from the start of the piece, wherever it is taken up: the
        // frames are the same ones.
        let from = s.seen(s.start);
        let first = nth(at, from, fps);
        let want = Want { file, video: video.clone(), from: from + first as f64 * 1000.0 / fps, fps, size: None, ahead: 6, looped: false };
        self.open.push(((span, kind), fps, Stream::open(want, first, &self.pools[kind])));
    }

    fn pics(&mut self, shot: &Shot) -> Pics {
        self.open.retain(|o| o.0 .0 >= shot.span);
        let plan = self.plan.clone();
        let span = &plan.time.spans[shot.span];
        for kind in 0..KINDS {
            self.start(shot.span, kind, shot.seen);
            // The next one gets ready while this one ends.
            if shot.span + 1 < plan.time.spans.len() && span.end - shot.t < 1200.0 {
                let next = &plan.time.spans[shot.span + 1];
                self.start(shot.span + 1, kind, next.seen(next.start));
            }
        }
        let mut get = |kind: usize| -> Option<Arc<Frame>> {
            let (_, fps, s) = self.open.iter_mut().find(|o| o.0 == (shot.span, kind))?;
            s.wait(nth(shot.seen, span.seen(span.start), *fps))
        };
        let (screen, camera, matte) = (get(0), get(1), get(2));
        let back = self.back.as_mut().and_then(|s| s.wait(self.frame));
        self.frame += 1;
        Pics { screen: Some(screen.unwrap_or_else(|| Arc::new(Frame::flat(16, 16, 16)))), camera, matte, back }
    }
}

fn pipe() -> std::io::Result<(OwnedFd, std::fs::File)> {
    let mut fds = [0; 2];
    // SAFETY: pipe2 fills two descriptors that nobody else has yet.
    unsafe {
        if libc::pipe2(fds.as_mut_ptr(), libc::O_CLOEXEC) != 0 {
            return Err(std::io::Error::last_os_error());
        }
        Ok((OwnedFd::from_raw_fd(fds[0]), std::fs::File::from_raw_fd(fds[1])))
    }
}

/// Give `cmd` our end of a pipe as its descriptor 3.
fn as_three(cmd: &mut Command, fd: &OwnedFd) {
    let fd = fd.as_raw_fd();
    // SAFETY: between fork and exec, only async-signal-safe calls.
    unsafe {
        cmd.pre_exec(move || {
            // The same number already: only take the close-on-exec away.
            let done = if fd == 3 { libc::fcntl(3, libc::F_SETFD, 0) } else { libc::dup2(fd, 3) };
            if done < 0 { Err(std::io::Error::last_os_error()) } else { Ok(()) }
        });
    }
}

/// An ffmpeg that takes our frames and what it says when it fails.
struct Sink {
    child: Child,
    said: Option<std::thread::JoinHandle<String>>,
}

impl Drop for Sink {
    fn drop(&mut self) {
        child::end(&mut self.child);
    }
}

impl Sink {
    fn start(mut cmd: Command) -> Result<Sink, String> {
        cmd.stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::piped());
        let mut child = child::spawn(cmd).map_err(|e| format!("ffmpeg: {e}"))?;
        let err = child.stderr.take();
        let said = std::thread::spawn(move || {
            let mut s = String::new();
            let _ = err.map(|mut e| e.read_to_string(&mut s));
            s
        });
        Ok(Sink { child, said: Some(said) })
    }

    fn finish(mut self, stop: &AtomicBool) -> Result<(), String> {
        drop(self.child.stdin.take());
        let ok = child::wait(&mut self.child, stop, None).is_ok_and(|s| s.success());
        let said = self.said.take().and_then(|s| s.join().ok()).unwrap_or_default();
        if ok { Ok(()) } else { Err(format!("ffmpeg: {}", said.lines().find(|l| !l.trim().is_empty()).unwrap_or("it stopped"))) }
    }
}

/// Every frame of `plan` drawn and written to `sink`, as planes or as RGBA.
fn frames(plan: &Arc<Plan>, spec: &Spec, sink: &mut Sink, rgba: bool, progress: &dyn Fn(f32), stop: &AtomicBool) -> Result<(), String> {
    let mut feed = Feed::new(plan.clone(), spec.fps, spec.first)?;
    let mut stdin = sink.child.stdin.take().ok_or("ffmpeg: no input")?;
    super::decode::widen(&stdin);
    let workers = std::thread::available_parallelism().map_or(4, |n| n.get()).saturating_sub(2).clamp(2, 12);
    // Frames between being decoded and being written.
    let most = workers * 2;
    let (tokens_tx, tokens) = channel::<()>();
    for _ in 0..most {
        let _ = tokens_tx.send(());
    }
    let (jobs_tx, jobs) = sync_channel::<(u64, Option<Shot>, Pics)>(workers);
    let jobs: Mutex<Receiver<_>> = Mutex::new(jobs);
    let (done_tx, done) = channel::<(u64, Vec<u8>)>();
    let spare: Mutex<Vec<Vec<u8>>> = Mutex::default();
    let (written, broken) = (AtomicU64::new(0), AtomicBool::new(false));
    let bytes = |pm: &tiny_skia::Pixmap| {
        let mut out = spare.lock().unwrap_or_else(|e| e.into_inner()).pop().unwrap_or_default();
        if rgba {
            out.clear();
            out.extend_from_slice(pm.data());
        } else {
            planes::to_planes(pm.data(), pm.width() as usize, pm.height() as usize, &mut out);
        }
        out
    };
    std::thread::scope(|sc| {
        for _ in 0..workers {
            let done = done_tx.clone();
            let (jobs, bytes) = (&jobs, &bytes);
            sc.spawn(move || {
                let mut canvas = None;
                loop {
                    let next = jobs.lock().unwrap_or_else(|e| e.into_inner()).recv();
                    let Ok((n, shot, pics)) = next else { break };
                    canvas = plan.paint(shot.as_ref(), &pics, false, canvas.take());
                    drop(pics);
                    let Some(pm) = &canvas else { break };
                    if done.send((n, bytes(pm))).is_err() {
                        break;
                    }
                }
            });
        }
        drop(done_tx);
        let (spare, written, broken) = (&spare, &written, &broken);
        let writer = sc.spawn(move || {
            let mut waiting = BTreeMap::new();
            let mut next = 0;
            for (n, buf) in done {
                waiting.insert(n, buf);
                while let Some(buf) = waiting.remove(&next) {
                    // Broken: nothing else is written, but the frames under
                    // way still have to be taken for everyone to end.
                    if !broken.load(Ordering::Relaxed) && stdin.write_all(&buf).is_err() {
                        broken.store(true, Ordering::Relaxed);
                    }
                    spare.lock().unwrap_or_else(|e| e.into_inner()).push(buf);
                    next += 1;
                    written.store(next, Ordering::Relaxed);
                    let _ = tokens_tx.send(());
                }
            }
        });
        let mut before = None;
        for n in 0..spec.drawn() {
            let over = || broken.load(Ordering::Relaxed) || stop.load(Ordering::Relaxed);
            let room = loop {
                match tokens.recv_timeout(Duration::from_millis(100)) {
                    Err(RecvTimeoutError::Timeout) if !over() => {}
                    r => break r.is_ok(),
                }
            };
            if !room || over() {
                break;
            }
            let at = spec.nth(n);
            if before.replace(at).is_some_and(|b| b + 1 != at) {
                // Somewhere else: nobody reads all there is in between.
                feed.open.clear();
            }
            let shot = plan.shot(at as f64 * 1000.0 / spec.fps);
            let pics = shot.as_ref().map_or_else(Pics::default, |s| feed.pics(s));
            if jobs_tx.send((n, shot, pics)).is_err() {
                break;
            }
            progress(written.load(Ordering::Relaxed) as f32 / spec.drawn() as f32);
        }
        drop(jobs_tx);
        while !writer.is_finished() {
            if stop.load(Ordering::Relaxed) {
                // It may be what the writing is waiting for.
                let _ = sink.child.kill();
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    });
    Ok(())
}

/// The sound into the pipe ffmpeg reads it from.
fn hear(mut mix: Mixer, mut to: std::fs::File, frames: u64, stop: &AtomicBool) {
    let mut buf = vec![0f32; 2 * 4800];
    let mut bytes = Vec::with_capacity(buf.len() * 4);
    let mut left = frames;
    while left > 0 && !stop.load(Ordering::Relaxed) {
        let want = (left as usize).min(4800);
        let got = mix.read(&mut buf[..want * 2]);
        // As long as the picture, to the sample.
        buf[got..want * 2].fill(0.0);
        bytes.clear();
        bytes.extend(buf[..want * 2].iter().flat_map(|v| v.to_le_bytes()));
        if to.write_all(&bytes).is_err() {
            return;
        }
        left -= want as u64;
    }
}

fn base(quiet: &str) -> Command {
    let mut cmd = child::command("ffmpeg");
    // It talks past ffmpeg's own level.
    cmd.env("SVT_LOG", "1");
    cmd.args(["-hide_banner", "-loglevel", quiet, "-nostdin", "-y"]);
    cmd
}

/// A whole picture every two seconds: what the platforms ask for, and what a
/// player jumps to.
fn apart(fps: f64) -> u64 {
    (fps * 2.0).round().max(1.0) as u64
}

/// ffmpeg with our frames coming in, and what packs them.
fn pack(p: &Project, spec: &Spec) -> Result<(Command, Vec<String>), String> {
    let (before, video) = Codec::of(&p.export, spec.w, spec.h)?.args(p.export.quality);
    let color = ["-color_range", "tv", "-colorspace", "bt709", "-color_primaries", "bt709", "-color_trc", "bt709"];
    let mut cmd = base("error");
    cmd.args(before);
    cmd.args(["-f", "rawvideo", "-pix_fmt", "yuv420p", "-s", &format!("{}x{}", spec.w, spec.h), "-r", &rate(spec.fps)]).args(color);
    cmd.args(["-i", "pipe:0"]);
    // Each stretch that is tasted starts with a whole one too.
    let whole = spec.taste.map_or(apart(spec.fps), |t| t.each);
    let mut out: Vec<String> = ["-map", "0:v:0"].map(String::from).into();
    out.extend(video);
    out.extend(["-g".into(), whole.to_string()]);
    out.extend(color.map(String::from));
    Ok((cmd, out))
}

/// An MP4, a MOV or a WebM.
fn video(plan: &Arc<Plan>, spec: &Spec, out: &Path, progress: &dyn Fn(f32), stop: &AtomicBool) -> Result<(), String> {
    let p = &plan.project;
    let web = p.export.ext() == "webm";
    let mix = Mixer::new(p, (spec.first as f64 * 1000.0 / spec.fps).round() as u64);
    let (mut cmd, packed) = pack(p, spec)?;
    let sound = if mix.sounds() { Some(pipe().map_err(|e| e.to_string())?) } else { None };
    if let Some((fd, _)) = &sound {
        cmd.args(["-f", "f32le", "-ar", "48000", "-ac", "2", "-i", "pipe:3"]);
        as_three(&mut cmd, fd);
    }
    cmd.args(packed);
    if sound.is_some() {
        cmd.args(["-map", "1:a:0"]).args(if web { ["-c:a", "libopus", "-b:a", "160k"] } else { ["-c:a", "aac", "-b:a", "192k"] });
    }
    // What says where everything is goes first: it can be seen before all of
    // it has come.
    cmd.args(if web { ["-cues_to_front", "1"] } else { ["-movflags", "+faststart"] });
    cmd.args(["-f", p.export.ext()]).arg(super::decode::input(out));
    let mut sink = Sink::start(cmd)?;
    std::thread::scope(|sc| {
        let samples = (spec.frames as f64 / spec.fps * sound::RATE as f64).round() as u64;
        if let Some((fd, to)) = sound {
            // Ours has to go, or ffmpeg dying would not be noticed.
            drop(fd);
            sc.spawn(move || hear(mix, to, samples, stop));
        }
        let drawn = frames(plan, spec, &mut sink, false, progress, stop);
        if drawn.is_err() || stop.load(Ordering::Relaxed) {
            let _ = sink.child.kill();
        }
        let ended = sink.finish(stop);
        drawn.and(ended)
    })
}

/// How many colors a GIF has, and how the ones it has not are faked. The
/// fewer there are the plainer the pattern: a fine one takes more than the
/// colors it saves.
fn inks(look: &ExportOpts) -> (u32, &'static str) {
    let most = if look.gif_small { 72.0 / 256.0 } else { 1.0 };
    let n = (f64::from(look.gif_colors.clamp(4, 256)) * most).round().max(4.0) as u32;
    (n, if n > 128 { "sierra2_4a" } else if n >= 48 { "bayer:bayer_scale=4" } else { "bayer:bayer_scale=5" })
}

fn gif(plan: &Arc<Plan>, spec: &Spec, out: &Path, progress: &dyn Fn(f32), stop: &AtomicBool) -> Result<(), String> {
    let look = &plan.project.export;
    // Its colors are chosen from all of the frames, so they are drawn once
    // and kept as they are until they are.
    let (frames_file, palette) = (out.with_extension("frames.mkv"), out.with_extension("palette.png"));
    let run = || -> Result<(), String> {
        let mut cmd = base("error");
        cmd.args(["-f", "rawvideo", "-pix_fmt", "rgba", "-s", &format!("{}x{}", spec.w, spec.h), "-r", &rate(spec.fps), "-i", "pipe:0"]);
        cmd.args(["-c:v", "libx264rgb", "-preset", "ultrafast", "-qp", "0", "-f", "matroska"]).arg(super::decode::input(&frames_file));
        let mut sink = Sink::start(cmd)?;
        let drawn = frames(plan, spec, &mut sink, true, &|v| progress(v * 0.8), stop);
        let ended = sink.finish(stop);
        drawn.and(ended)?;
        let pass = |cmd: Command| Sink::start(cmd)?.finish(stop);
        let (colors, dither) = inks(look);
        let mut cmd = base("error");
        cmd.arg("-i").arg(super::decode::input(&frames_file));
        cmd.args(["-vf", &format!("palettegen=max_colors={colors}:stats_mode=full:reserve_transparent=0"), "-frames:v", "1", "-update", "1", "-f", "image2"]);
        cmd.arg(super::decode::input(&palette));
        pass(cmd)?;
        progress(0.9);
        let mut cmd = base("error");
        cmd.arg("-i").arg(super::decode::input(&frames_file)).arg("-i").arg(super::decode::input(&palette));
        cmd.args(["-lavfi", &format!("paletteuse=dither={dither}:diff_mode=rectangle")]);
        if spec.taste.is_some() {
            cmd.args(["-c:v", "gif", "-f", "framecrc"]);
        } else {
            cmd.args(["-loop", if look.gif_loop { "0" } else { "-1" }, "-f", "gif"]);
        }
        cmd.arg(super::decode::input(out));
        pass(cmd)
    };
    let done = run();
    let _ = std::fs::remove_file(&frames_file);
    let _ = std::fs::remove_file(&palette);
    done
}

/// What each frame takes, out of what ffmpeg's `framecrc` wrote: when it is
/// shown, in seconds, and its bytes.
fn weights(said: &str) -> Vec<(f64, u64)> {
    let tick = said.lines().find_map(|l| l.strip_prefix("#tb 0: ")?.split_once('/')).and_then(|(a, b)| Some(a.trim().parse::<f64>().ok()? / b.trim().parse::<f64>().ok()?));
    let Some(tick) = tick else { return vec![] };
    let one = |l: &str| {
        let v: Vec<&str> = l.split(',').map(str::trim).collect();
        (v.len() >= 5 && v[0] == "0").then(|| Some((v[2].parse::<f64>().ok()? * tick, v[4].parse().ok()?))).flatten()
    };
    said.lines().filter(|l| !l.starts_with('#')).filter_map(one).collect()
}

/// All of it, out of what the frames of a few stretches take: `whole` of them
/// are whole pictures, the rest what changed.
fn whole_weight(found: &[(f64, u64)], fps: f64, t: Taste, frames: u64, whole: u64) -> u64 {
    let first = |(at, _): &&(f64, u64)| ((at * fps).round() as u64).is_multiple_of(t.each);
    let (heads, rest): (Vec<_>, Vec<_>) = found.iter().partition(first);
    let sum = |v: &[&(f64, u64)]| v.iter().map(|x| x.1).sum::<u64>() as f64;
    let (head, rest) = (sum(&heads) / t.runs as f64, sum(&rest) / (t.runs * (t.each - 1)).max(1) as f64);
    (head * whole as f64 + rest * frames.saturating_sub(whole) as f64) as u64
}

/// What the file of an export would take, bytes, more or less: a few
/// stretches of it are made. Of a short one, all.
pub fn weigh(p: &Project, stop: &AtomicBool) -> Result<u64, String> {
    static N: AtomicU64 = AtomicU64::new(0);
    let project = drawn(p);
    let plan = Arc::new(Plan::new(&project, super::size(p), &mut Parts::default()).ok_or("no memory for a frame")?);
    if plan.time.spans.is_empty() {
        return Err("nothing on the timeline".into());
    }
    let is_gif = p.export.is_gif();
    let mut spec = spec(p, &plan);
    let taste = Taste::of(spec.frames, spec.fps, is_gif);
    // Of a short one, all of it is one stretch.
    let taste = taste.unwrap_or(Taste { runs: 1, each: spec.frames });
    spec.taste = Some(taste);
    let said = std::env::temp_dir().join(format!("nosbar-weigh-{}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
    let run = || -> Result<Vec<(f64, u64)>, String> {
        if is_gif {
            gif(&plan, &spec, &said, &|_| {}, stop)?;
        } else {
            let (mut cmd, packed) = pack(p, &spec)?;
            cmd.args(packed).args(["-f", "framecrc"]).arg(super::decode::input(&said));
            let mut sink = Sink::start(cmd)?;
            let drawn = frames(&plan, &spec, &mut sink, false, &|_| {}, stop);
            let ended = sink.finish(stop);
            drawn.and(ended)?;
        }
        std::fs::read_to_string(&said).map(|s| weights(&s)).map_err(|e| e.to_string())
    };
    let found = run();
    let _ = std::fs::remove_file(&said);
    let found = match found {
        _ if stop.load(Ordering::Relaxed) => return Err("stopped".into()),
        f => f?,
    };
    let (t, secs) = (taste, spec.frames as f64 / spec.fps);
    if is_gif {
        return Ok(whole_weight(&found, spec.fps, t, spec.frames, 1));
    }
    let sound = if Mixer::now(p, 0).sounds() { secs * if p.export.ext() == "webm" { 20_000.0 } else { 24_000.0 } } else { 0.0 };
    // Each frame has its line in the index, and the rest is little.
    let index = spec.frames * 10 + 2_000;
    let whole = spec.frames.div_ceil(apart(spec.fps));
    Ok(whole_weight(&found, spec.fps, t, spec.frames, whole) + sound as u64 + index)
}

/// How many frames a second, and how many in all.
pub fn spec(p: &Project, plan: &Plan) -> Spec {
    let own = plan.time.spans.iter().map(|s| p.clips[s.clip].fps as f64).filter(|f| f.is_finite() && *f > 0.0).fold(0.0, f64::max);
    let own = if own > 0.0 { own } else { 30.0 };
    let is_gif = p.export.is_gif();
    let fps = if p.export.fps.is_finite() && p.export.fps > 0.0 {
        p.export.fps as f64
    } else if is_gif {
        own.min(if p.export.gif_small { 12.0 } else { 20.0 })
    } else {
        own
    };
    // A GIF counts in hundredths of a second, and 2 is the least a browser
    // believes.
    let fps = fps.clamp(1.0, if is_gif { 50.0 } else { 240.0 });
    let (from, to) = super::range(p, plan.time.len);
    let [first, last] = [from, to].map(|t| (t * fps / 1000.0).round() as u64);
    Spec { w: plan.w, h: plan.h, fps, first, frames: last.saturating_sub(first).max(1), taste: None }
}

/// What there is in the picture of `p`: its captions may go only in a file.
fn drawn(p: &Project) -> Arc<Project> {
    let mut p = p.clone();
    p.captions.on &= !subs::bare(&p);
    Arc::new(p)
}

/// What an export to this same file left when it was killed half way.
fn forget_halves(out: &Path, name: &str) {
    for p in out.parent().and_then(|d| std::fs::read_dir(if d.as_os_str().is_empty() { Path::new(".") } else { d }).ok()).into_iter().flatten().flatten().map(|e| e.path()) {
        let file = p.file_name().unwrap_or_default().to_string_lossy();
        let rest = file.strip_prefix('.').and_then(|f| f.strip_prefix(name)).and_then(|f| f.strip_prefix('.'));
        if rest.and_then(|r| r.split_once('.')).is_some_and(|(pid, end)| child::gone(pid) && matches!(end, "part" | "frames.mkv" | "palette.png")) {
            let _ = std::fs::remove_file(&p);
        }
    }
}

pub fn export(p: &Project, out: &Path, progress: &dyn Fn(f32), stop: &AtomicBool) -> Result<(), String> {
    let missing = super::unmatted(p);
    // As long as the rest, or less.
    let first = if missing.is_empty() { 0.0 } else { 0.4 };
    matte::prepare(&missing, false, &|v| progress(v * first), stop)?;
    let progress = &|v: f32| progress(first + v * (1.0 - first));
    let project = drawn(p);
    let plan = Arc::new(Plan::new(&project, super::size(p), &mut Parts::default()).ok_or("no memory for a frame")?);
    if plan.time.spans.is_empty() {
        return Err("nothing on the timeline".into());
    }
    if let Some(dir) = out.parent().filter(|d| !d.as_os_str().is_empty()) {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    let spec = spec(p, &plan);
    // Beside it until it is whole: what is there with its name can be played.
    let name = out.file_name().ok_or("no name for the file")?.to_string_lossy().into_owned();
    let part = out.with_file_name(format!(".{name}.{}.part", std::process::id()));
    forget_halves(out, &name);
    let done = if p.export.is_gif() { gif(&plan, &spec, &part, progress, stop) } else { video(&plan, &spec, &part, progress, stop) };
    let done = match done {
        _ if stop.load(Ordering::Relaxed) => Err("stopped".into()),
        Ok(()) => std::fs::rename(&part, out).map_err(|e| format!("{}: {e}", out.display())),
        Err(e) => Err(e),
    };
    if done.is_err() {
        let _ = std::fs::remove_file(&part);
        return done;
    }
    for (file, text) in subs::files(p, out) {
        if crate::services::guard::may_write(&file) {
            crate::settings::write_atomic(&file, text)?;
        }
    }
    progress(1.0);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rates_are_said_exactly() {
        assert_eq!(rate(60.0), "60");
        assert_eq!(rate(59.94), "60000/1001");
        assert_eq!(rate(23.976), "24000/1001");
        assert_eq!(rate(12.5), "12.5000");
    }

    #[test]
    fn quality_goes_from_small_to_good() {
        let crf = |q: f32| {
            let v = Codec::Software.args(q).1;
            v[v.iter().position(|a| a == "-crf").unwrap() + 1].parse::<i32>().unwrap()
        };
        assert!(crf(0.0) > crf(0.8) && crf(0.8) > crf(1.0));
        assert_eq!((crf(f32::NAN), crf(9.0)), (crf(0.8), crf(1.0)));
    }

    #[test]
    fn each_kind_of_file_is_packed_with_its_own() {
        let of = |format: &str, codec: &str| {
            let e = ExportOpts { format: format.into(), codec: codec.into(), ..Default::default() };
            (e.ext(), e.av1())
        };
        assert_eq!((of("mp4", ""), of("mp4", "av1"), of("", "")), (("mp4", false), ("mp4", true), ("mp4", false)));
        // The rest have one.
        assert_eq!((of("webm", ""), of("mov", "av1"), of("gif", "av1")), (("webm", true), ("mov", false), ("gif", false)));
    }

    #[test]
    fn a_gif_has_the_colors_it_was_given() {
        let of = |gif_colors, gif_small| inks(&ExportOpts { gif_colors, gif_small, ..Default::default() });
        // What there was before they could be chosen, in both sizes.
        assert_eq!((of(256, false), of(256, true)), ((256, "sierra2_4a"), (72, "bayer:bayer_scale=4")));
        assert_eq!((of(32, false).0, of(64, true).0, of(0, false).0, of(9000, false).0), (32, 18, 4, 256));
        let old: ExportOpts = serde_json::from_str(r#"{"format":"gif","gif_small":true}"#).unwrap();
        assert_eq!(inks(&old).0, 72);
    }
}
