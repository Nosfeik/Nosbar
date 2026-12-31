//! Pictures out of video files, by pipes of raw frames from `ffmpeg`.
//!
//! - `Stream`: frames one after another from a moment on, read ahead in a
//!   thread. What an export and playing use.
//! - `Source`: any frame of a file for the editor: what was shown lately,
//!   the stream when it is close, and while neither is, the small copy
//!   (`proxy.rs`) so that scrubbing does not wait for a decoder to start.

use std::collections::VecDeque;
use std::ffi::OsString;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Child, Stdio};
use std::sync::mpsc::{sync_channel, Receiver, TryRecvError};
use std::sync::{Arc, Mutex};

use super::child;
use super::planes::{Frame, Pool};
use super::probe::{self, Color, Video};
use super::proxy::{self, Proxy};

/// A file for ffmpeg's `-i`: never an option or another protocol, whatever
/// its name is.
pub fn input(file: &Path) -> OsString {
    let mut s = OsString::from("file:");
    s.push(file);
    s
}

/// A pipe that holds more than a sixteenth of a frame.
pub fn widen(pipe: &impl std::os::fd::AsRawFd) {
    // SAFETY: a plain fcntl on a descriptor we own; failing is harmless.
    unsafe { libc::fcntl(pipe.as_raw_fd(), libc::F_SETPIPE_SZ, 1 << 20) };
}

/// The child of a reader thread, to stop it from outside.
#[derive(Default)]
struct Leash {
    child: Mutex<(Option<Child>, bool)>,
}

impl Leash {
    /// False if it was already told to stop.
    fn hold(&self, mut child: Child) -> bool {
        let mut g = self.child.lock().unwrap_or_else(|e| e.into_inner());
        if g.1 {
            child::end(&mut child);
            return false;
        }
        g.0 = Some(child);
        true
    }

    fn stop(&self) {
        let mut g = self.child.lock().unwrap_or_else(|e| e.into_inner());
        g.1 = true;
        if let Some(mut c) = g.0.take() {
            child::end(&mut c);
        }
    }
}

/// What to read and how.
#[derive(Clone)]
pub struct Want {
    pub file: PathBuf,
    pub video: Video,
    /// Frame 0 of the stream shows at `from` (ms from the first frame of the
    /// file), the next ones `1 / fps` s apart.
    pub from: f64,
    pub fps: f64,
    /// Decode to this size instead of its own.
    pub size: Option<(u32, u32)>,
    /// Frames kept ready.
    pub ahead: usize,
    /// Start again when it ends, for ever.
    pub looped: bool,
}

impl Want {
    fn size(&self) -> (u32, u32) {
        self.size.unwrap_or((self.video.width, self.video.height))
    }

    fn color(&self) -> Color {
        // What is converted comes out as HD.
        if self.video.plain && !self.looped { self.video.color } else { Color::default() }
    }

    fn args(&self) -> Vec<OsString> {
        let at = self.video.start + self.from.max(0.0) / 1000.0;
        if self.looped {
            let (w, h) = self.size();
            let filter = format!("fps=fps={:.6},scale={w}:{h}:flags=area:out_color_matrix=bt709:out_range=limited,format=yuv420p", self.fps);
            let mut args: Vec<OsString> = ["-hide_banner", "-loglevel", "error", "-nostdin", "-stream_loop", "-1", "-i"].map(Into::into).into();
            args.push(input(&self.file));
            args.extend(["-map", "0:v:0", "-an", "-sn", "-dn", "-vf"].map(Into::into));
            args.push(filter.into());
            args.extend(["-fps_mode", "passthrough", "-f", "rawvideo", "pipe:1"].map(Into::into));
            return args;
        }
        // The last frame before `at` counts, however long ago it came: a
        // still screen may have been recorded without frames for a while.
        // So nothing is cut by the seek, and the filter picks.
        let mut filter = format!("fps=fps={:.6}:start_time={at:.6}", self.fps);
        if let Some((w, h)) = self.size {
            filter += &format!(",scale={w}:{h}:flags=area");
        }
        if !self.video.plain {
            filter += ",scale=out_color_matrix=bt709:out_range=limited,format=yuv420p";
        }
        let mut args: Vec<OsString> = ["-hide_banner", "-loglevel", "error", "-nostdin", "-noaccurate_seek", "-seek_timestamp", "1"].map(Into::into).into();
        args.extend(["-ss".into(), format!("{at:.6}").into(), "-copyts".into(), "-i".into(), input(&self.file)]);
        args.extend(["-map", "0:v:0", "-an", "-sn", "-dn", "-vf"].map(Into::into));
        args.push(filter.into());
        args.extend(["-fps_mode", "passthrough", "-pix_fmt", "yuv420p", "-f", "rawvideo", "pipe:1"].map(Into::into));
        args
    }
}

pub struct Stream {
    rx: Receiver<Arc<Frame>>,
    leash: Arc<Leash>,
    /// The number of the frame that comes next out of `rx`.
    next: u64,
    last: Option<Arc<Frame>>,
    ended: bool,
}

impl Drop for Stream {
    fn drop(&mut self) {
        self.leash.stop();
    }
}

impl Stream {
    /// Frames are counted from `first`.
    pub fn open(want: Want, first: u64, pool: &Arc<Pool>) -> Stream {
        let (tx, rx) = sync_channel(want.ahead.max(1));
        let leash = Arc::new(Leash::default());
        let (held, pool) = (leash.clone(), pool.clone());
        let run = move || {
            let mut cmd = child::command("ffmpeg");
            cmd.args(want.args()).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null());
            let Ok(mut child) = child::spawn(cmd) else { return };
            let Some(mut out) = child.stdout.take() else { return child::end(&mut child) };
            widen(&out);
            if !held.hold(child) {
                return;
            }
            let (w, h) = want.size();
            loop {
                let mut f = pool.take(w, h, want.color());
                if out.read_exact(&mut f.data).is_err() || tx.send(Arc::new(f)).is_err() {
                    break;
                }
            }
            held.stop();
        };
        let _ = std::thread::Builder::new().name("rec-decode".into()).spawn(run);
        Stream { rx, leash, next: first, last: None, ended: false }
    }

    /// Frame `k` is still to come, or is the last one that came.
    pub fn reaches(&self, k: u64) -> bool {
        k + 1 >= self.next && (self.last.is_some() || k >= self.next)
    }

    fn take(&mut self, f: Arc<Frame>) {
        self.last = Some(f);
        self.next += 1;
    }

    /// Frame `k`, waiting for it. Past the end, the last one there is.
    pub fn wait(&mut self, k: u64) -> Option<Arc<Frame>> {
        while self.next <= k && !self.ended {
            match self.rx.recv() {
                Ok(f) => self.take(f),
                Err(_) => self.ended = true,
            }
        }
        self.last.clone()
    }

    /// The one that comes next, waiting for it; None when there are no more.
    pub fn each(&mut self) -> Option<Arc<Frame>> {
        self.rx.recv().ok().inspect(|f| self.take(f.clone()))
    }

    /// Like `wait`, only with what is already here. `each` gets what it
    /// passes by.
    pub fn poll(&mut self, k: u64, mut each: impl FnMut(u64, &Arc<Frame>)) -> Option<Arc<Frame>> {
        while self.next <= k && !self.ended {
            match self.rx.try_recv() {
                Ok(f) => {
                    each(self.next, &f);
                    self.take(f);
                }
                Err(TryRecvError::Empty) => return None,
                Err(TryRecvError::Disconnected) => self.ended = true,
            }
        }
        self.last.clone()
    }
}

/// Most bytes of decoded frames a source keeps.
const KEEP: usize = 160 << 20;
/// A stream this many frames behind still gets there sooner than a new one.
const NEAR: u64 = 90;

/// Any frame of one file, for the editor.
pub struct Source {
    file: PathBuf,
    pub video: Video,
    size: Option<(u32, u32)>,
    pool: Arc<Pool>,
    kept: VecDeque<(u64, Arc<Frame>)>,
    stream: Option<Stream>,
    proxy: Option<Proxy>,
    /// Where to make it, until it is needed, and how long its long side.
    cache: Option<PathBuf>,
    side: u32,
    asked: u64,
    /// Times in a row that the next frame asked was just ahead: it plays.
    run: u32,
}

impl Source {
    /// `cache`: where its small copy goes, if it should have one.
    pub fn open(file: &Path, size: Option<(u32, u32)>, cache: Option<&Path>) -> Result<Source, String> {
        let video = probe::probe(file)?;
        Ok(Source {
            file: file.to_path_buf(),
            video,
            size,
            pool: Arc::default(),
            kept: VecDeque::new(),
            stream: None,
            proxy: None,
            cache: cache.map(Path::to_path_buf),
            side: proxy::SIDE,
            asked: u64::MAX,
            run: 0,
        })
    }

    /// Half as wide and high: a fourth of the work.
    pub fn light(mut self) -> Source {
        let half = |v: u32| (v / 4 * 2).max(2);
        self.size = Some((half(self.video.width), half(self.video.height)));
        self
    }

    /// With a small copy that is not that small.
    pub fn sharp(mut self) -> Source {
        self.side = proxy::SHARP;
        self
    }

    /// The number of the frame that shows at `t` ms.
    fn number(&self, t: f64) -> u64 {
        let last = (self.video.len as f64 * self.video.fps as f64 / 1000.0).ceil().max(1.0) as u64 - 1;
        ((t.max(0.0) * self.video.fps as f64 / 1000.0 + 0.02) as u64).min(last)
    }

    fn aim(&mut self, k: u64) {
        let fps = self.video.fps as f64;
        let want = Want {
            file: self.file.clone(),
            video: self.video.clone(),
            from: k as f64 * 1000.0 / fps,
            fps,
            size: self.size,
            ahead: 6,
            looped: false,
        };
        // The old one goes first: two decoders of a big video are a lot.
        self.stream = None;
        self.stream = Some(Stream::open(want, k, &self.pool));
    }

    fn keep(kept: &mut VecDeque<(u64, Arc<Frame>)>, k: u64, f: &Arc<Frame>) {
        if kept.iter().any(|(n, _)| *n == k) {
            return;
        }
        let most = (KEEP / f.data.len().max(1)).clamp(3, 64);
        while kept.len() >= most {
            kept.pop_front();
        }
        kept.push_back((k, f.clone()));
    }

    /// The frame at `t` ms, and whether it is the real one (false: the small
    /// copy, the real one is on its way). `exact`: wait for the real one.
    pub fn at(&mut self, t: f64, exact: bool) -> (Arc<Frame>, bool) {
        if let Some(dir) = self.cache.take_if(|_| !exact) {
            self.proxy = Proxy::open(&self.file, &self.video, &dir, self.side);
        }
        let k = self.number(t);
        let step = k.wrapping_sub(self.asked);
        self.run = if (1..=8).contains(&step) { self.run + 1 } else { 0 };
        let again = step == 0;
        self.asked = k;
        if let Some((_, f)) = self.kept.iter().find(|(n, _)| *n == k) {
            return (f.clone(), true);
        }
        let near = self.stream.as_ref().is_some_and(|s| s.reaches(k) && k - s.next.min(k) < NEAR);
        if near {
            let kept = &mut self.kept;
            if let Some(f) = self.stream.as_mut().and_then(|s| s.poll(k, |n, f| Self::keep(kept, n, f))) {
                Self::keep(&mut self.kept, k, &f);
                return (f, true);
            }
        }
        let small = if exact { None } else { self.proxy.as_mut().and_then(|p| p.at(t)) };
        if !near && (small.is_none() || again || self.run >= 2) {
            self.aim(k);
        }
        if let Some(f) = small {
            return (f, false);
        }
        match self.stream.as_mut().and_then(|s| s.wait(k)) {
            Some(f) => {
                Self::keep(&mut self.kept, k, &f);
                (f, true)
            }
            // Nothing came out of the file.
            None => (Arc::new(Frame::flat(16, 16, 16)), true),
        }
    }

    /// Let go of its decoder, not of what it already gave.
    pub fn rest(&mut self) {
        self.stream = None;
    }
}
