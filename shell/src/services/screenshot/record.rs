//! Video from the capture bar: gpu-screen-recorder on the chosen region,
//! the `recording` topic for the bar's red indicator and, when it stops, a
//! notification with the file.
//!
//! gpu-screen-recorder captures and encodes on the GPU the monitor is
//! connected to (it turns prime-run off by itself): a panel on an
//! AMD iGPU is encoded there (VAAPI); a monitor on an NVIDIA card would use
//! NVENC. SIGINT stops it and writes the file. The child gets SIGINT too
//! if the daemon dies (PR_SET_PDEATHSIG), so a restart of the bar still
//! leaves a playable video.

use std::io::Read;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Stdio};
use std::sync::mpsc::{channel, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use super::geom::Rect;
use crate::i18n::tr;
use crate::services::recorder::take::{self, disk, level};
use crate::services::util;

pub const PROGRAM: &str = "gpu-screen-recorder";
pub const TOPIC: &str = "recording";
/// File name of the videos (strftime), without the extension.
pub const NAME: &str = "Recording_%Y-%m-%d_%H-%M-%S";

/// Audio sources of a recording.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Audio {
    /// The default output (what the speakers play).
    pub system: bool,
    /// The default input.
    pub mic: bool,
}

/// Width and height even (the encoders want 4:2:0) and at least 2.
pub fn even(r: Rect) -> Rect {
    Rect::new(r.x, r.y, (r.w & !1).max(2), (r.h & !1).max(2))
}

/// What to record for a selection: it clipped to the monitor it overlaps the
/// most (gpu-screen-recorder captures from one monitor), with even sides.
pub fn region(sel: Rect, monitors: &[Rect]) -> Rect {
    let area = |r: Rect| r.w as i64 * r.h as i64;
    let clipped = monitors
        .iter()
        .map(|m| sel.intersect(*m))
        .filter(|r| !r.is_empty())
        .max_by_key(|r| area(*r))
        .unwrap_or(sel);
    even(clipped)
}

/// The command line. Both audio sources go to one mixed track, so any
/// player plays the voice and the system sound together.
pub fn args(region: Rect, audio: Audio, out: &Path) -> Vec<String> {
    let mut a: Vec<String> = [
        "-w",
        &format!("{}x{}+{}+{}", region.w, region.h, region.x, region.y),
        "-c",
        "mp4",
        "-k",
        "h264",
        "-ac",
        "aac",
        "-f",
        "60",
        "-cursor",
        "yes",
        "-v",
        "no",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    let source = match (audio.system, audio.mic) {
        (true, true) => Some("default_output|default_input"),
        (true, false) => Some("default_output"),
        (false, true) => Some("default_input"),
        (false, false) => None,
    };
    if let Some(s) = source {
        a.extend(["-a".into(), s.into()]);
    }
    a.extend(["-o".into(), out.to_string_lossy().into_owned()]);
    a
}

/// `0:07`, `12:34`, `1:02:03`.
pub fn clock(secs: u64) -> String {
    let (h, m, s) = (secs / 3600, secs / 60 % 60, secs % 60);
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    }
}

/// XDG_VIDEOS_DIR from `user-dirs.dirs` (`"$HOME/Videos"` or an absolute path).
fn videos_in_user_dirs(text: &str, home: &Path) -> Option<PathBuf> {
    let line = text
        .lines()
        .map(str::trim)
        .find_map(|l| l.strip_prefix("XDG_VIDEOS_DIR="))?;
    let v = line.trim().trim_matches('"');
    let p = if let Some(rest) = v.strip_prefix("$HOME") {
        home.join(rest.trim_start_matches('/'))
    } else if v.starts_with('/') {
        PathBuf::from(v)
    } else {
        return None;
    };
    // `$HOME/` alone means "no videos folder" to xdg-user-dirs.
    (p != home).then_some(p)
}

/// The user's videos folder, ~/Videos if there is none.
pub fn video_dir() -> PathBuf {
    let home = util::home();
    let config = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| home.join(".config"));
    std::fs::read_to_string(config.join("user-dirs.dirs"))
        .ok()
        .and_then(|t| videos_in_user_dirs(&t, &home))
        .unwrap_or_else(|| home.join("Videos"))
}

/// `dir/<stamp>.mp4`, or `_2`, `_3`... if that one exists.
pub fn free_file(dir: &Path, stamp: &str) -> PathBuf {
    let first = dir.join(format!("{stamp}.mp4"));
    if !first.exists() {
        return first;
    }
    (2..1000)
        .map(|n| dir.join(format!("{stamp}_{n}.mp4")))
        .find(|p| !p.exists())
        .unwrap_or(first)
}

/// What Super+Shift+S does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BarKey {
    /// Open the capture bar.
    Open,
    /// The bar is open: close it.
    Close,
    /// A video is being recorded: stop and save it.
    Stop,
}

pub fn bar_key(recording: bool, bar_open: bool) -> BarKey {
    if recording {
        BarKey::Stop
    } else if bar_open {
        BarKey::Close
    } else {
        BarKey::Open
    }
}

// ------------------------------------------------------------ process

type Reply = Sender<Result<PathBuf, String>>;

enum Ask {
    Stop(Reply),
    Pause,
}

struct Handle {
    ask: Sender<Ask>,
}

fn current() -> &'static Mutex<Option<Handle>> {
    static REC: Mutex<Option<Handle>> = Mutex::new(None);
    &REC
}

fn lock() -> std::sync::MutexGuard<'static, Option<Handle>> {
    current().lock().unwrap_or_else(|e| e.into_inner())
}

/// This one, or a project (`recorder::take`): they are never at once.
pub fn recording() -> bool {
    lock().is_some() || take::recording()
}

fn publish(elapsed: Option<(u64, bool)>) {
    let v = match elapsed {
        Some((s, paused)) => serde_json::json!({"active": true, "elapsed": s, "paused": paused}),
        None => serde_json::json!({"active": false}),
    };
    crate::bus::publish(TOPIC, &v);
}

/// Time on the video: what passes while paused is not in it.
struct Tape {
    started: Instant,
    paused: Option<Instant>,
    lost: Duration,
}

impl Tape {
    fn new(now: Instant) -> Self {
        Self { started: now, paused: None, lost: Duration::ZERO }
    }

    fn at(&self, now: Instant) -> Duration {
        self.paused.unwrap_or(now).duration_since(self.started).saturating_sub(self.lost)
    }

    /// Until its next second; a paused one has none.
    fn tick(&self, now: Instant) -> Duration {
        let ms = if self.paused.is_some() { 0 } else { self.at(now).as_millis() as u64 % 1000 };
        Duration::from_millis(1000 - ms)
    }

    fn toggle(&mut self, now: Instant) {
        match self.paused.take() {
            Some(from) => self.lost += now.duration_since(from),
            None => self.paused = Some(now),
        }
    }
}

/// Seconds before a capture, on the bar (`{countdown}`). False: cancelled.
pub(super) fn countdown(secs: u8, wake: std::os::fd::RawFd) -> bool {
    for left in (1..=secs).rev() {
        crate::bus::publish(TOPIC, &serde_json::json!({"active": false, "countdown": left}));
        let until = Instant::now() + Duration::from_secs(1);
        while let Some(ms) = until.checked_duration_since(Instant::now()).map(|d| d.as_millis() as i32).filter(|ms| *ms > 0) {
            let mut fd = libc::pollfd { fd: wake, events: libc::POLLIN, revents: 0 };
            // SAFETY: one valid pollfd, and a local buffer for our own pipe.
            unsafe {
                if libc::poll(&mut fd, 1, ms) > 0 {
                    let mut buf = [0u8; 64];
                    libc::read(wake, buf.as_mut_ptr() as *mut libc::c_void, buf.len());
                }
            }
            if super::snip::commands().cancel {
                publish(None);
                return false;
            }
        }
    }
    if secs > 0 {
        publish(None);
        // Its pill must not be in the picture.
        std::thread::sleep(Duration::from_millis(250));
    }
    true
}

/// What to record on GNOME, in the desktop's logical pixels.
#[derive(Clone, Debug, PartialEq)]
pub enum Target {
    /// By its connector: exactly its real pixels.
    Monitor(String),
    Region(Rect),
}

/// `args` for GNOME, where a whole monitor is asked for by name.
///
/// The mp4 grows by fragments, one per keyframe, that sit in a 256 KB buffer:
/// on a still screen a killed recorder left nothing playable. With a keyframe
/// per second and no buffering, only the last second is lost.
pub fn args_for(target: &Target, audio: Audio, cursor: bool, out: &Path) -> Vec<String> {
    let mut a = args(match target {
        Target::Region(r) => *r,
        Target::Monitor(_) => Rect::default(),
    }, audio, out);
    if let Target::Monitor(name) = target {
        a[1] = name.clone();
    }
    if let Some(i) = a.iter().position(|s| s == "-cursor").filter(|_| !cursor) {
        a[i + 1] = "no".into();
    }
    let out = a.len() - 2;
    a.splice(out..out, ["-keyint", "1", "-ffmpeg-opts", "flush_packets=1"].map(String::from));
    a
}

/// Record with gpu-screen-recorder straight from the scanout (KMS): the
/// frames never leave the GPU and GNOME asks for no permission, unlike its
/// portal.
pub(crate) fn start_gnome(target: Target, audio: Audio, cursor: bool) -> Result<(), String> {
    let dir = take::quick_folder();
    if crate::services::guard::may_write(&dir) {
        std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    // What was said of the take before this one.
    take::answers::put_away();
    let stamp = chrono::Local::now().format(NAME).to_string();
    let out = free_file(&dir, &stamp);
    let argv = args_for(&target, audio, cursor, &out);
    let mic = audio.mic.then(|| level::keep(""));
    let awake = crate::services::caffeine::keep(tr("Grabando", "Recording"));
    start_with(PROGRAM.into(), argv, out, |end| {
        drop((mic, awake));
        crate::services::gnome::send("captura.grabando", serde_json::json!({"si": false}));
        announce(end);
    })?;
    let zone = match target {
        Target::Region(r) => serde_json::json!({"x": r.x, "y": r.y, "w": r.w, "h": r.h}),
        Target::Monitor(_) => serde_json::Value::Null,
    };
    crate::services::gnome::send("captura.grabando", serde_json::json!({"si": true, "zona": zone, "color": "#ff5470"}));
    Ok(())
}

/// The first frame of a video, for its notification.
pub(crate) fn thumbnail(video: &Path) -> Option<PathBuf> {
    let dir = util::cache_dir();
    std::fs::create_dir_all(&dir).ok()?;
    let out = dir.join("recording.png");
    let _ = std::fs::remove_file(&out);
    let ok = util::command("ffmpeg")
        .args(["-v", "error", "-y", "-i"])
        .arg(video)
        .args(["-frames:v", "1", "-vf", "scale=640:-2"])
        .arg(&out)
        .stdin(Stdio::null())
        .status()
        .is_ok_and(|s| s.success());
    (ok && out.is_file()).then_some(out)
}

/// The icon of a video that ended before it was stopped (`named_glyph`).
pub const CUT: &str = "nosbar-recording-cut";

fn announce(end: &End) {
    if !crate::settings::live() {
        return;
    }
    let app = tr("Grabación", "Recording");
    let failed = |e: &str| super::notifications::post_marked(CUT, app, tr("No se pudo grabar", "Recording failed"), &crate::i18n::errors::said(e), None, &[]);
    let (path, secs, title) = match end {
        End::Saved(path, secs) => (path, secs, tr("Grabación guardada", "Recording saved")),
        End::Cut(path, secs, _) => (path, secs, tr("La grabación se cortó", "The recording was cut short")),
        End::Full(path, secs) => (path, secs, tr("Se acabó el espacio en disco", "The disk ran out of space")),
        End::Failed(e) => {
            failed(e);
            return;
        }
    };
    let thumb = thumbnail(path);
    if let (End::Cut(_, _, e), None) = (end, &thumb) {
        // Not even a first frame.
        failed(e);
        return;
    }
    let dir = path.parent().unwrap_or(Path::new("/"));
    let body = format!("{} · {}", clock(*secs), super::tilde(dir, &util::home()));
    let (p, d) = (path.to_string_lossy(), dir.to_string_lossy());
    super::notifications::post_marked(
        if matches!(end, End::Cut(..) | End::Full(..)) { CUT } else { "" },
        app,
        title,
        &body,
        thumb.map(|t| t.to_string_lossy().into_owned()).as_deref(),
        &[
            (tr("Abrir", "Open"), &p),
            (tr("Carpeta", "Folder"), &d),
            (tr("Borrar", "Delete"), &super::notifications::local_run(&["screenshot", "delete", &p])),
        ],
    );
}

/// How a recording ended.
#[derive(Debug, PartialEq)]
enum End {
    /// Stopped on request and the file is there.
    Saved(PathBuf, u64),
    /// Exited by itself, with what it had until then: and its last error line.
    Cut(PathBuf, u64, String),
    /// Stopped, whole, because there was no room for more.
    Full(PathBuf, u64),
    /// Left no file: the last error line.
    Failed(String),
}

/// Record `region` into the videos folder. Returns once the recorder runs;
/// `stop` ends it.
pub fn start(region: Rect, audio: Audio) -> Result<(), String> {
    let dir = video_dir();
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let stamp = chrono::Local::now().format(NAME).to_string();
    let out = free_file(&dir, &stamp);
    let argv = args(region, audio, &out);
    start_with(PROGRAM.into(), argv, out, |end| notify(end))
}

/// Spawn `program` from the thread that watches it: PR_SET_PDEATHSIG fires
/// when the thread that forked exits, so it must live as long as the child.
fn start_with(
    program: String,
    argv: Vec<String>,
    out: PathBuf,
    done: impl FnOnce(&End) + Send + 'static,
) -> Result<(), String> {
    let mut rec = lock();
    if rec.is_some() {
        return Err("already recording".into());
    }
    let (ask_tx, ask_rx) = channel::<Ask>();
    let (ready_tx, ready_rx) = channel::<Result<(), String>>();
    std::thread::Builder::new()
        .name("recorder".into())
        .spawn(move || {
            // SIGINT stops the recorder: `util::command` starts it with
            // SIGINT neither blocked (`shutdown`) nor ignored.
            let mut cmd = util::command(&program);
            cmd.args(&argv)
                .env(level::AS_IT_IS.0, level::AS_IT_IS.1)
                .current_dir(util::home())
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::piped())
                .process_group(0);
            // SAFETY: prctl is async-signal-safe and touches no Rust state.
            unsafe {
                cmd.pre_exec(|| {
                    libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGINT);
                    Ok(())
                });
            }
            let mut child = match cmd.spawn() {
                Ok(c) => c,
                Err(e) => {
                    let _ = ready_tx.send(Err(util::unable(&program, &e)));
                    return;
                }
            };
            let log = tail(&mut child);
            let started = Instant::now();
            publish(Some((0, false)));
            let _ = ready_tx.send(Ok(()));
            let (end, reply) = watch(&mut child, &ask_rx, started, &out, &log);
            *lock() = None;
            publish(None);
            if let Some(r) = reply {
                let _ = r.send(match &end {
                    End::Saved(p, _) | End::Cut(p, ..) | End::Full(p, _) => Ok(p.clone()),
                    End::Failed(e) => Err(e.clone()),
                });
            }
            done(&end);
        })
        .map_err(|e| e.to_string())?;
    match ready_rx.recv() {
        Ok(Ok(())) => {
            *rec = Some(Handle { ask: ask_tx });
            Ok(())
        }
        Ok(Err(e)) => Err(e),
        Err(_) => Err("recorder thread died".into()),
    }
}

/// Keep the last bytes the child writes to stderr (its error, if it fails).
pub(crate) fn tail(child: &mut Child) -> Arc<Mutex<String>> {
    let log = Arc::new(Mutex::new(String::new()));
    if let Some(mut err) = child.stderr.take() {
        let log = log.clone();
        std::thread::spawn(move || {
            let mut buf = [0u8; 1024];
            while let Ok(n) = err.read(&mut buf) {
                if n == 0 {
                    break;
                }
                let mut l = log.lock().unwrap_or_else(|e| e.into_inner());
                l.push_str(&String::from_utf8_lossy(&buf[..n]));
                if l.len() > 4096 {
                    let cut = l.len() - 2048;
                    let cut = (cut..l.len()).find(|i| l.is_char_boundary(*i)).unwrap_or(0);
                    l.drain(..cut);
                }
            }
        });
    }
    log
}

pub(crate) fn last_line(log: &Mutex<String>) -> String {
    let l = log.lock().unwrap_or_else(|e| e.into_inner());
    l.lines()
        .rev()
        .map(str::trim)
        .find(|s| !s.is_empty())
        .unwrap_or("gpu-screen-recorder exited")
        .to_string()
}

/// Tick the topic every second until asked to stop or the child exits.
fn watch(
    child: &mut Child,
    asked: &std::sync::mpsc::Receiver<Ask>,
    started: Instant,
    out: &Path,
    log: &Mutex<String>,
) -> (End, Option<Reply>) {
    let mut tape = Tape::new(started);
    let full = || out.parent().and_then(disk::free).is_some_and(|free| free < disk::SPARE);
    loop {
        let wait = tape.tick(Instant::now());
        let mut no_room = false;
        let reply = match asked.recv_timeout(wait) {
            Ok(Ask::Stop(r)) => Some(r),
            Ok(Ask::Pause) => {
                // SAFETY: plain kill(2) on our own child's pid.
                unsafe { libc::kill(child.id() as i32, libc::SIGUSR2) };
                tape.toggle(Instant::now());
                publish(Some((tape.at(Instant::now()).as_secs(), tape.paused.is_some())));
                continue;
            }
            Err(RecvTimeoutError::Disconnected) => None,
            Err(RecvTimeoutError::Timeout) => {
                if let Ok(Some(_)) = child.try_wait() {
                    let e = last_line(log);
                    let end = if has_data(out) {
                        End::Cut(out.to_path_buf(), tape.at(Instant::now()).as_secs(), e)
                    } else {
                        End::Failed(e)
                    };
                    return (end, None);
                }
                if !full() {
                    publish(Some((tape.at(Instant::now()).as_secs(), tape.paused.is_some())));
                    continue;
                }
                no_room = true;
                None
            }
        };
        let secs = tape.at(Instant::now()).as_secs();
        // SAFETY: plain kill(2) on our own child's pid.
        unsafe { libc::kill(child.id() as i32, libc::SIGINT) };
        let deadline = Instant::now() + Duration::from_secs(20);
        let status = loop {
            match child.try_wait() {
                Ok(Some(s)) => break Some(s),
                Ok(None) if Instant::now() < deadline => {
                    std::thread::sleep(Duration::from_millis(50))
                }
                _ => {
                    let _ = child.kill();
                    break child.wait().ok();
                }
            }
        };
        let end = if has_data(out) && status.is_some_and(|s| s.success()) {
            if no_room { End::Full(out.to_path_buf(), secs) } else { End::Saved(out.to_path_buf(), secs) }
        } else {
            End::Failed(last_line(log))
        };
        return (end, reply);
    }
}

fn has_data(out: &Path) -> bool {
    std::fs::metadata(out).is_ok_and(|m| m.len() > 0)
}

fn ask() -> Result<Sender<Ask>, String> {
    lock().as_ref().map(|h| h.ask.clone()).ok_or_else(|| "not recording".into())
}

/// Pause the recording, or go on.
pub fn toggle_pause() -> Result<(), String> {
    if take::recording() {
        return take::toggle_pause();
    }
    ask()?.send(Ask::Pause).map_err(|_| "the recorder already stopped".into())
}

/// Stop the recording and wait until the file is written.
pub fn stop() -> Result<PathBuf, String> {
    if take::recording() {
        return take::stop();
    }
    let tx = ask()?;
    let (rtx, rrx) = channel();
    tx.send(Ask::Stop(rtx)).map_err(|_| "the recorder already stopped")?;
    rrx.recv_timeout(Duration::from_secs(30))
        .map_err(|_| "the recorder did not answer".to_string())?
}

fn notify(end: &End) {
    if !crate::settings::live() {
        return;
    }
    let app = tr("Grabación", "Recording");
    match end {
        End::Saved(path, secs) | End::Full(path, secs) => {
            let dir = path.parent().unwrap_or(Path::new("/"));
            let body = format!("{} · {}", clock(*secs), super::tilde(dir, &util::home()));
            let (p, d) = (path.to_string_lossy(), dir.to_string_lossy());
            super::notifications::post_local(
                app,
                tr("Grabación guardada", "Recording saved"),
                &body,
                None,
                &[(tr("Abrir", "Open"), &p), (tr("Carpeta", "Folder"), &d)],
            );
        }
        End::Cut(_, _, e) | End::Failed(e) => {
            super::notifications::post_marked(CUT, app, tr("No se pudo grabar", "Recording failed"), &crate::i18n::errors::said(e), None, &[]);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn joined(r: Rect, a: Audio) -> String {
        args(r, a, Path::new("/v/Recording.mp4")).join(" ")
    }

    #[test]
    fn time_stops_while_paused() {
        let t0 = Instant::now();
        let s = |n: u64| t0 + Duration::from_millis(n);
        let mut tape = Tape::new(t0);
        assert_eq!(tape.tick(s(2300)), Duration::from_millis(700));
        tape.toggle(s(2999));
        assert_eq!(tape.at(s(9000)), Duration::from_millis(2999));
        // Nothing to count: it must not wake every millisecond.
        assert_eq!(tape.tick(s(9000)), Duration::from_secs(1));
        tape.toggle(s(10_000));
        assert_eq!(tape.at(s(10_500)), Duration::from_millis(3499));
    }

    #[test]
    fn audio_choice_builds_the_sources() {
        let r = Rect::new(10, 20, 640, 480);
        let base = "-w 640x480+10+20 -c mp4 -k h264 -ac aac -f 60 -cursor yes -v no";
        let none = Audio::default();
        assert_eq!(joined(r, none), format!("{base} -o /v/Recording.mp4"));
        let sys = Audio { system: true, mic: false };
        assert_eq!(joined(r, sys), format!("{base} -a default_output -o /v/Recording.mp4"));
        let mic = Audio { system: false, mic: true };
        assert_eq!(joined(r, mic), format!("{base} -a default_input -o /v/Recording.mp4"));
        let both = Audio { system: true, mic: true };
        assert_eq!(
            joined(r, both),
            format!("{base} -a default_output|default_input -o /v/Recording.mp4")
        );
        // One `-a` at most: both sources share a single track.
        let a = args(r, both, Path::new("/x.mp4"));
        assert_eq!(a.iter().filter(|s| *s == "-a").count(), 1);
    }

    #[test]
    fn gnome_arguments() {
        let sys = Audio { system: true, mic: false };
        let safe = "-keyint 1 -ffmpeg-opts flush_packets=1 -o /v/R.mp4";
        let of = |t, cursor| args_for(&t, sys, cursor, Path::new("/v/R.mp4")).join(" ");
        assert_eq!(
            of(Target::Monitor("eDP-1".into()), false),
            format!("-w eDP-1 -c mp4 -k h264 -ac aac -f 60 -cursor no -v no -a default_output {safe}")
        );
        assert_eq!(
            of(Target::Region(Rect::new(-10, 20, 640, 480)), true),
            format!("-w 640x480+-10+20 -c mp4 -k h264 -ac aac -f 60 -cursor yes -v no -a default_output {safe}")
        );
    }

    #[test]
    fn region_is_even_and_on_one_monitor() {
        assert_eq!(even(Rect::new(1, 2, 641, 481)), Rect::new(1, 2, 640, 480));
        assert_eq!(even(Rect::new(0, 0, 1, 1)), Rect::new(0, 0, 2, 2));
        let mons = [Rect::new(0, 0, 2560, 1600), Rect::new(2560, 0, 1920, 1080)];
        // Mostly on the external monitor: clipped to it.
        assert_eq!(region(Rect::new(2500, 100, 501, 300), &mons), Rect::new(2560, 100, 440, 300));
        assert_eq!(region(Rect::new(100, 100, 300, 301), &mons), Rect::new(100, 100, 300, 300));
        assert_eq!(region(Rect::new(5, 5, 9, 9), &[]), Rect::new(5, 5, 8, 8));
    }

    #[test]
    fn clock_and_folder() {
        assert_eq!(clock(0), "0:00");
        assert_eq!(clock(7), "0:07");
        assert_eq!(clock(754), "12:34");
        assert_eq!(clock(3723), "1:02:03");
        let home = Path::new("/home/me");
        let dirs = "# xdg\nXDG_DESKTOP_DIR=\"$HOME/Desktop\"\nXDG_VIDEOS_DIR=\"$HOME/Vídeos\"\n";
        assert_eq!(videos_in_user_dirs(dirs, home), Some(PathBuf::from("/home/me/Vídeos")));
        assert_eq!(videos_in_user_dirs("XDG_VIDEOS_DIR=\"/srv/v\"", home), Some(PathBuf::from("/srv/v")));
        assert_eq!(videos_in_user_dirs("XDG_VIDEOS_DIR=\"$HOME/\"", home), None);
        assert_eq!(videos_in_user_dirs("XDG_MUSIC_DIR=\"$HOME/Music\"", home), None);
    }

    #[test]
    fn super_shift_s_stops_closes_or_opens() {
        assert_eq!(bar_key(true, false), BarKey::Stop);
        assert_eq!(bar_key(true, true), BarKey::Stop);
        assert_eq!(bar_key(false, true), BarKey::Close);
        assert_eq!(bar_key(false, false), BarKey::Open);
    }

    #[test]
    fn same_second_videos_get_their_own_names() {
        let dir = std::env::temp_dir().join(format!("nosbar-rec-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        assert_eq!(free_file(&dir, "R"), dir.join("R.mp4"));
        std::fs::write(dir.join("R.mp4"), b"x").unwrap();
        assert_eq!(free_file(&dir, "R"), dir.join("R_2.mp4"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A stand-in recorder: writes the file when SIGINT arrives, like
    /// gpu-screen-recorder does.
    fn fake(out: &Path, script: &str) -> (String, Vec<String>) {
        let s = script.replace("OUT", &out.to_string_lossy());
        ("sh".into(), vec!["-c".into(), s])
    }

    #[test]
    fn start_tick_and_stop_saves() {
        let dir = std::env::temp_dir().join(format!("nosbar-rec-run-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let out = dir.join("v.mp4");
        let (prog, argv) = fake(&out, "trap 'printf data > OUT; exit 0' INT; while :; do sleep 0.05; done");
        let (tx, rx) = channel();
        // Started from a thread that blocks SIGINT, as the daemon's do
        // (`shutdown`): the recorder must still get it.
        let (p, a, o) = (prog.clone(), argv.clone(), out.clone());
        std::thread::spawn(move || {
            // SAFETY: changes the mask of this test thread only.
            unsafe {
                let mut set: libc::sigset_t = std::mem::zeroed();
                libc::sigemptyset(&mut set);
                libc::sigaddset(&mut set, libc::SIGINT);
                libc::pthread_sigmask(libc::SIG_BLOCK, &set, std::ptr::null_mut());
            }
            start_with(p, a, o, move |e| {
                let _ = tx.send(format!("{e:?}"));
            })
        })
        .join()
        .unwrap()
        .unwrap();
        assert!(recording());
        assert_eq!(crate::bus::last(TOPIC).unwrap(), r#"{"active":true,"elapsed":0,"paused":false}"#);
        // A second one is refused while this one runs.
        assert!(start_with(prog, argv, out.clone(), |_| {}).is_err());
        std::thread::sleep(Duration::from_millis(1150));
        assert_eq!(crate::bus::last(TOPIC).unwrap(), r#"{"active":true,"elapsed":1,"paused":false}"#);
        assert_eq!(stop().unwrap(), out);
        assert!(!recording());
        assert_eq!(crate::bus::last(TOPIC).unwrap(), r#"{"active":false}"#);
        assert!(rx.recv().unwrap().starts_with("Saved("));
        assert_eq!(std::fs::read(&out).unwrap(), b"data");
        assert!(stop().is_err());

        // A recorder that dies by itself reports its last error line, and
        // what it had written until then if anything.
        let (prog, argv) = fake(&out, "echo 'no space left' >&2; exit 1");
        let (tx, rx) = channel();
        start_with(prog, argv, out.clone(), move |e| {
            let _ = tx.send(format!("{e:?}"));
        })
        .unwrap();
        assert_eq!(rx.recv().unwrap(), format!("{:?}", End::Cut(out.clone(), 1, "no space left".into())));
        std::fs::remove_file(&out).unwrap();
        let (prog, argv) = fake(&out, "echo 'gsr error: no capture' >&2; exit 1");
        let (tx, rx) = channel();
        start_with(prog, argv, out.clone(), move |e| {
            let _ = tx.send(format!("{e:?}"));
        })
        .unwrap();
        let end = rx.recv_timeout(Duration::from_secs(5)).unwrap();
        assert_eq!(end, r#"Failed("gsr error: no capture")"#);
        assert!(!recording());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// The real recorder on the running X session for ~3 s, started from a
    /// thread that blocks SIGINT like the daemon's. By hand:
    /// `cargo test --release -- --ignored real_recorder`.
    #[test]
    #[ignore]
    fn real_recorder_stops_and_saves() {
        let out = std::env::temp_dir().join(format!("nosbar-rec-real-{}.mp4", std::process::id()));
        let argv = args(Rect::new(100, 100, 640, 360), Audio { system: true, mic: false }, &out);
        let (tx, rx) = channel();
        std::thread::spawn(move || {
            // SAFETY: changes the mask of this test thread only.
            unsafe {
                let mut set: libc::sigset_t = std::mem::zeroed();
                libc::sigemptyset(&mut set);
                libc::sigaddset(&mut set, libc::SIGINT);
                libc::pthread_sigmask(libc::SIG_BLOCK, &set, std::ptr::null_mut());
            }
            start_with(PROGRAM.into(), argv, out.clone(), move |e| {
                let _ = tx.send(format!("{e:?}"));
            })
        })
        .join()
        .unwrap()
        .unwrap();
        std::thread::sleep(Duration::from_secs(3));
        let t = Instant::now();
        let saved = stop();
        let end = rx.recv_timeout(Duration::from_secs(5)).unwrap();
        eprintln!("stop took {:?}: {end}", t.elapsed());
        let path = saved.unwrap();
        let len = std::fs::metadata(&path).unwrap().len();
        std::fs::remove_file(&path).unwrap();
        assert!(len > 0);
        assert!(t.elapsed() < Duration::from_secs(10));
    }
}
