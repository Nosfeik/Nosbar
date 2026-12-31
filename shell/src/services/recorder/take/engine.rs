//! One recording from beginning to end, on a thread of its own: what the
//! screen gives (`cast`), handed to gpu-screen-recorder (`portal`), which
//! encodes on the GPU; the pointer, from the extension or what does its work
//! on Hyprland (`services/hypr/grabadora.rs`); and the camera.
//!
//! The recorder and the ffmpegs get a signal when the thread that started
//! them ends (PR_SET_PDEATHSIG), so everything is started, stopped and waited
//! for here.

use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::net::UnixStream;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use super::answers;
use super::camera::Camera;
use super::cast::{Cast, Source};
use super::clock::{now, Pauses};
use super::finish::{self, Done, Take, RAW, RAW_CAMERA};
use super::journal::{self, Journal};
use super::keys;
use super::log::{Box4, Raw, View};
use super::look;
use super::plugged;
use super::portal::Portal;
use super::{disk, level, mute};
use crate::i18n::tr;
use crate::services::screenshot::geom::Rect;
use crate::services::screenshot::record::{PROGRAM, TOPIC};
use crate::services::{caffeine, gnome, util};

/// What to record.
#[derive(Clone, Debug, PartialEq)]
pub enum Pick {
    /// By its connector; None: the one with the pointer.
    Display(Option<String>),
    /// In the desktop's logical pixels.
    Area(Rect),
    Window(u64),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Options {
    pub pick: Pick,
    pub system: bool,
    /// The microphone; empty: the default one.
    pub mic: Option<String>,
    /// Its name or its path; empty: the first one.
    pub camera: Option<look::Want>,
    /// While it records, only a dot.
    pub hide: bool,
    pub countdown: u8,
    /// Which of the keys pressed go in the project.
    pub keys: keys::Mode,
    pub folder: PathBuf,
}

pub type Reply = Sender<Result<PathBuf, String>>;

pub enum Ask {
    /// When it was asked for.
    Stop(i64, Option<Reply>),
    Pause,
    /// The microphone out of it, or back.
    Mic,
    Drop(Dropping),
    Mark(i64),
    /// When one of the recorder's own controls was clicked.
    Own(i64),
    /// From the extension.
    Pointer(Value),
    Keys(Value),
}

/// Throw away what there is of the take.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Dropping {
    /// And begin another one like it.
    pub again: bool,
    /// Without asking first.
    pub sure: bool,
}

/// What `watch` ends with.
enum Why {
    Asked(i64, Option<Reply>),
    Dropped { again: bool },
    /// The disk is almost full.
    Full(i64),
    /// The window was closed, which is the end of its video.
    Closed(i64),
    /// The recorder ended by itself.
    Died(i64),
}

/// How it went.
#[derive(Debug, PartialEq)]
pub enum End {
    /// Cancelled before it began.
    Nothing,
    Saved(Done),
    /// It stopped by itself; this is what it had.
    Cut(Done, String),
    /// It was stopped, whole, because there was no room for more.
    Full(Done),
    /// What there is of it is in its folder, not finished. `again`: with
    /// these another one begins.
    Dropped { secs: u64, again: Option<Options> },
    Failed(String),
}

/// gpu-screen-recorder on the stream of `Portal`, without the pointer. The
/// sounds go each on its track, the system's first; a keyframe per second
/// lets the end be cut anywhere near.
pub fn args(o: &Options, socket: &Path, out: &Path) -> Vec<String> {
    // Written as it comes: killed, only its last second is lost.
    let mut a: Vec<String> = "-w portal -c mkv -k h264 -ac opus -f 60 -cursor no -v no -keyint 1 -ffmpeg-opts flush_packets=1;cluster_time_limit=500"
        .split(' ')
        .map(str::to_owned)
        .collect();
    if o.system {
        a.extend(["-a".into(), "default_output".into()]);
    }
    if let Some(m) = &o.mic {
        a.extend(["-a".into(), if m.is_empty() { "default_input".into() } else { format!("device:{m}") }]);
    }
    a.extend(["-write-first-frame-ts".into(), "yes".into()]);
    a.extend(["-ipc".into(), socket.to_string_lossy().into(), "-o".into(), out.to_string_lossy().into()]);
    a
}

fn recorder(o: &Options, socket: &Path, out: &Path) -> Command {
    let mut cmd = util::command(PROGRAM);
    cmd.args(args(o, socket, out)).env(level::AS_IT_IS.0, level::AS_IT_IS.1).current_dir(util::home()).stdin(Stdio::null());
    cmd
}

/// It is only thrown away when it is asked for twice: this soon after the
/// first time.
const SURE: Duration = Duration::from_secs(3);
/// Two clicks quicker than this are one, of a nervous finger.
const TWICE: Duration = Duration::from_millis(350);

/// What was asked for once, `again` or not, and when.
#[derive(Default)]
struct Question(Option<(bool, Instant)>);

impl Question {
    /// Ask it, or take the second time as the answer.
    fn put(&mut self, again: bool, now: Instant) -> bool {
        match self.0 {
            Some((what, at)) if what == again && now < at + SURE => now >= at + TWICE,
            _ => {
                self.0 = Some((again, now));
                false
            }
        }
    }

    /// Until it is taken back.
    fn left(&self, now: Instant) -> Option<Duration> {
        self.0.and_then(|(_, at)| (at + SURE).checked_duration_since(now)).filter(|d| !d.is_zero())
    }

    /// What is being asked, for the bar.
    fn word(&self, now: Instant) -> Option<&'static str> {
        self.left(now)?;
        self.0.map(|(again, _)| if again { "restart" } else { "discard" })
    }
}

/// A recording that is running.
struct Live {
    dir: PathBuf,
    socket: PathBuf,
    child: Child,
    log: Arc<Mutex<String>>,
    camera: Option<Camera>,
    // The stream first: the portal has nothing to give without it.
    cast: Cast,
    portal: Portal,
    seen: Seen,
    hide: bool,
    system: bool,
    mic: bool,
    muted: bool,
    question: Question,
    written: i64,
    pauses: Pauses,
    raw: Raw,
    journal: Journal,
    keys: keys::Mode,
}

/// What the extension says of the place that is recorded.
#[derive(Debug, PartialEq)]
struct Seen {
    source: Source,
    view: View,
    scale: f32,
    theme: String,
    /// It leaves the camera's window out of the video. The code of before,
    /// which is there until the next login, doesn't.
    apart: bool,
    /// What is recorded of the output with our windows, where they would be
    /// in the video (Hyprland), and whether the controls are.
    frame: Option<Box4>,
    covers: bool,
    /// The output they go to, so that they are not in it.
    aside: Option<String>,
}

impl Seen {
    fn parse(v: &Value, pick: &Pick) -> Option<Self> {
        let four = |k: &str| -> Option<Box4> {
            let v: Vec<f64> = v[k].as_array()?.iter().filter_map(Value::as_f64).collect();
            v.try_into().ok().filter(|b: &Box4| b[2] >= 1.0 && b[3] >= 1.0)
        };
        let (source, view) = match pick {
            Pick::Window(id) => (Source::Window(*id), View::Window { buffer: four("caja")?, frame: four("marco")? }),
            _ => {
                let z = four("zona")?;
                let i = |n: usize| z[n].round() as i32;
                (Source::Area(Rect::new(i(0), i(1), i(2), i(3))), View::Area(z))
            }
        };
        // Hyprland says how its portal calls it.
        let source = v["fuente"].as_str().map_or(source, |s| Source::Shared(s.into()));
        Some(Self {
            source,
            view,
            scale: v["escala"].as_f64().filter(|s| *s > 0.0).unwrap_or(1.0) as f32,
            theme: v["tema"].as_str().unwrap_or_default().into(),
            apart: v["camara"] == true,
            frame: four("cuadro"),
            covers: v["controles"] == true,
            aside: v["aparte"].as_str().map(str::to_owned),
        })
    }

    /// The same place again, wherever the pointer is by then.
    fn same(&self, pick: &Pick) -> Pick {
        match (pick, &self.view) {
            (Pick::Display(None), View::Area(z)) => {
                let i = |n: usize| z[n].round() as i32;
                Pick::Area(Rect::new(i(0), i(1), i(2), i(3)))
            }
            _ => pick.clone(),
        }
    }
}

fn place(pick: &Pick, camera: bool) -> Value {
    let mut v = match pick {
        Pick::Display(name) => json!({"salida": name}),
        Pick::Area(r) => json!({"zona": {"x": r.x, "y": r.y, "w": r.w, "h": r.h}}),
        Pick::Window(id) => json!({"id": id}),
    };
    // Its shortcut is only there with one.
    v["camara"] = json!(camera);
    v
}

/// What the extension said, for a person.
pub fn missing(e: String) -> String {
    match () {
        _ if e.contains("sin ventana") => tr("La ventana ya no está", "The window is gone").into(),
        _ if e.contains("sin monitor") => tr("Esa pantalla no está", "That display isn't there").into(),
        _ => e,
    }
}

/// What the bar shows.
fn publish(v: Value) {
    crate::bus::publish(TOPIC, &v);
}

/// The whole thing. `ready` is told once it records, or why it does not.
pub fn run(mut o: Options, dir: PathBuf, asks: &Receiver<Ask>, ready: &Sender<Result<(), String>>) -> (End, Option<Reply>) {
    let asked = (o.mic.clone(), o.camera.clone());
    let secs = o.countdown;
    if plugged::settle(&mut o) {
        o.countdown = o.countdown.max(plugged::READ);
    }
    // From the countdown on: it is well by the first word.
    let mut level = o.mic.as_deref().map(level::keep);
    // Neither the screen nor the laptop goes to sleep meanwhile.
    let _awake = caffeine::keep(tr("Grabando", "Recording"));
    // And one sees oneself while it counts.
    look::hold(o.camera.clone());
    let cancelled = || {
        look::let_go();
        publish(json!({"active": false}));
        let _ = ready.send(Err("cancelled".into()));
        (End::Nothing, None)
    };
    if !countdown(o.countdown, asks) {
        return cancelled();
    }
    if o.countdown > 0 {
        // Something may have been plugged in or out meanwhile.
        let before = (o.mic.clone(), o.camera.clone());
        (o.mic, o.camera) = asked.clone();
        plugged::settle(&mut o);
        if o.camera != before.1 {
            look::hold(o.camera.clone());
        }
        if o.mic != before.0 {
            drop(level.take());
            level = o.mic.as_deref().map(level::keep);
        }
    }
    // The camera first: it is slow to start and nothing else waits then.
    // Without a picture of it there is still one of the screen.
    let camera = match o.camera.as_ref().map(look::take).transpose() {
        Ok(c) => c,
        Err(e) => {
            eprintln!("nosbar: recorder: {e}");
            if plugged::no_camera() && !countdown(plugged::READ, asks) {
                return cancelled();
            }
            None
        }
    };
    answers::put_away();
    super::hears(o.mic.clone());
    let mut live = match Live::start(&o, &dir, camera) {
        Ok(l) => l,
        Err(e) => {
            look::let_go();
            look::keep_out(None);
            gnome::send("grabadora.termina", Value::Null);
            discard(&dir);
            publish(json!({"active": false}));
            let _ = ready.send(Err(e.clone()));
            return (End::Failed(e), None);
        }
    };
    let _ = ready.send(Ok(()));
    live.listen(true);
    let why = live.watch(asks);
    if let Why::Dropped { again } = why {
        publish(json!({"active": false}));
        // What was not plugged in may be by then.
        let again = again.then(|| Options { pick: live.seen.same(&o.pick), mic: asked.0, camera: asked.1, countdown: secs, ..o.clone() });
        let secs = live.elapsed() as u64 / 1_000_000;
        // Whole, with its end: it can be taken out of the trash.
        if let Err(e) = live.stop(now(), true, asks) {
            eprintln!("nosbar: recorder: {e}");
        }
        look::keep_out(None);
        return (End::Dropped { secs, again }, None);
    }
    publish(json!({"active": false, "saving": true, "project": true, "hidden": live.hide}));
    let mark = matches!(why, Why::Asked(..) | Why::Full(_));
    let full = matches!(why, Why::Full(_));
    let (reply, stopped, cut) = match why {
        Why::Asked(t, reply) => (reply, t, None),
        Why::Died(t) => (None, t, Some(tail_of(&live.log))),
        Why::Closed(t) | Why::Full(t) => (None, t, None),
        Why::Dropped { .. } => unreachable!("answered above"),
    };
    let taken = live.stop(stopped, mark, asks);
    look::keep_out(None);
    drop(level);
    let end = match (taken.and_then(Take::finish), cut) {
        (Ok(done), _) if full => End::Full(done),
        (Ok(done), None) => End::Saved(done),
        (Ok(done), Some(e)) => End::Cut(done, e),
        (Err(e), _) => {
            // What there is of it stays: it may still play.
            discard(&dir);
            End::Failed(e)
        }
    };
    publish(json!({"active": false}));
    (end, reply)
}

/// Seconds before it starts. False: stopped meanwhile.
fn countdown(secs: u8, asks: &Receiver<Ask>) -> bool {
    for left in (1..=secs).rev() {
        publish(json!({"active": false, "countdown": left}));
        let until = Instant::now() + Duration::from_secs(1);
        while let Some(wait) = until.checked_duration_since(Instant::now()) {
            match asks.recv_timeout(wait) {
                Ok(Ask::Stop(..) | Ask::Drop(Dropping { again: false, .. })) => return false,
                Err(RecvTimeoutError::Disconnected) => return false,
                _ => {}
            }
        }
    }
    if secs > 0 {
        publish(json!({"active": false}));
        // Its pill must not be in the video.
        std::thread::sleep(Duration::from_millis(250));
    }
    true
}

/// A folder of a recording that did not happen.
fn discard(dir: &Path) {
    let raw = dir.join(RAW);
    let empty = |f: &Path| std::fs::metadata(f).is_ok_and(|m| m.len() == 0);
    let _ = std::fs::remove_file(finish::first_frame(&raw));
    if empty(&raw) {
        let _ = std::fs::remove_file(&raw);
    }
    if !raw.exists() {
        let _ = std::fs::remove_file(dir.join(RAW_CAMERA));
        let _ = std::fs::remove_file(dir.join(journal::FILE));
    }
    // Only if nothing is left in it.
    let _ = std::fs::remove_dir(dir);
}

fn tail_of(log: &Mutex<String>) -> String {
    crate::services::screenshot::record::last_line(log)
}

/// How long the recorder may take to have its first frame.
const FIRST: Duration = Duration::from_secs(10);
/// What was pressed this long before the end, µs, was to end it.
const KEY_THAT_STOPS: i64 = 400_000;
/// The end mark is up this long, so that it is in the video for sure.
const MARKED: Duration = Duration::from_millis(350);
/// A window of ours is gone from the screen by then.
const HIDDEN: Duration = Duration::from_millis(400);

impl Live {
    fn start(o: &Options, dir: &Path, mut camera: Option<Camera>) -> Result<Self, String> {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        if disk::free(dir).is_some_and(|free| disk::left(free, 0, 0) == 0) {
            return Err(tr("El disco está lleno", "The disk is full").into());
        }
        let v = gnome::call("grabadora.empieza", place(&o.pick, camera.is_some())).map_err(|e| missing(e))?;
        let seen = Seen::parse(&v, &o.pick).ok_or("GNOME: nothing to record there")?;
        look::go_aside(seen.aside.clone());
        if camera.is_some() && !seen.apart {
            // It would be in the video.
            look::hide(true);
            std::thread::sleep(HIDDEN);
        } else if camera.is_some() && seen.aside.is_some() {
            std::thread::sleep(HIDDEN);
        } else if camera.is_some() && seen.frame.is_some() {
            // It goes to where it isn't.
            look::keep_out(seen.frame);
            std::thread::sleep(HIDDEN);
        }
        let cast = Cast::start(&seen.source)?;
        let runtime = std::env::var_os("XDG_RUNTIME_DIR").map_or_else(std::env::temp_dir, PathBuf::from);
        let own = |what: &str| runtime.join(format!("nosbar-rec-{}-{what}", std::process::id()));
        let portal = Portal::open(&own("bus"), cast.node)?;
        let (socket, out) = (own("ipc"), dir.join(RAW));
        let _ = std::fs::remove_file(&socket);
        let mut cmd = recorder(o, &socket, &out);
        cmd.env("DBUS_SESSION_BUS_ADDRESS", portal.address()).stdout(Stdio::null()).stderr(Stdio::piped()).process_group(0);
        // SAFETY: prctl is async-signal-safe and touches no Rust state.
        unsafe {
            cmd.pre_exec(|| {
                libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGINT);
                Ok(())
            });
        }
        let mut child = cmd.spawn().map_err(|e| util::unable(PROGRAM, &e))?;
        let log = crate::services::screenshot::record::tail(&mut child);
        let first = finish::first_frame(&out);
        let until = Instant::now() + FIRST;
        let written = loop {
            if let Some(t) = std::fs::read_to_string(&first).ok().and_then(|t| finish::written(&t)) {
                break t;
            }
            let ended = child.try_wait().ok().flatten().is_some();
            if ended || Instant::now() > until {
                let _ = child.kill();
                let _ = child.wait();
                return Err(if ended { tail_of(&log) } else { format!("{PROGRAM}: no picture") });
            }
            std::thread::sleep(Duration::from_millis(10));
        };
        if let Some(e) = camera.as_mut().and_then(|c| c.record(&dir.join(RAW_CAMERA)).err()) {
            eprintln!("nosbar: recorder: {e}");
            camera = None;
        }
        // For the bar that comes after this one, if it dies.
        let journal = Journal::new(&Take {
            dir: dir.to_owned(),
            written,
            pauses: Pauses::default(),
            covered: None,
            stopped: 0,
            ended: None,
            view: seen.view.clone(),
            scale: seen.scale,
            theme: seen.theme.clone(),
            log: Raw::default(),
            system: o.system,
            mic: o.mic.is_some(),
            camera: camera.as_ref().and_then(|c| Some((dir.join(RAW_CAMERA), c.started()?))),
        });
        Ok(Self {
            journal,
            dir: dir.to_owned(),
            socket,
            child,
            log,
            camera,
            cast,
            portal,
            // With them in the video, as little of them as there can be.
            hide: o.hide || seen.covers,
            seen,
            system: o.system,
            mic: o.mic.is_some(),
            muted: false,
            question: Question::default(),
            written,
            pauses: Pauses::default(),
            raw: Raw::default(),
            keys: o.keys,
        })
    }

    /// The extension looks at the keys only between these two.
    fn listen(&self, on: bool) {
        if self.keys != keys::Mode::Off {
            let mode = if on { self.keys } else { keys::Mode::Off };
            gnome::send("grabadora.teclas", json!({"modo": mode.name()}));
        }
    }

    fn pressed(&mut self, v: &Value) {
        let keys = keys::recorded(keys::batch(v, self.keys), self.written, &self.pauses);
        if !keys.is_empty() {
            self.journal.line(&keys::line(&keys));
            self.raw.keys.extend(keys);
        }
    }

    /// Recorded so far, µs.
    fn elapsed(&self) -> i64 {
        (self.pauses.squeeze_at(now()) - self.written).max(0)
    }

    fn tell(&self) {
        let mut v = json!({
            "active": true, "elapsed": self.elapsed() / 1_000_000, "paused": self.pauses.paused(),
            "project": true, "hidden": self.hide, "marks": self.raw.marks.len(),
            "camera": self.camera.is_some() && self.seen.apart, "keys": self.keys.name(),
        });
        if self.mic {
            v["mic"] = json!(if self.muted { "off" } else { "on" });
        }
        if let Some(word) = self.question.word(Instant::now()) {
            v["asking"] = json!(word);
        }
        if let Some(secs) = self.room().filter(|s| *s < disk::SOON) {
            v["room"] = json!(secs);
        }
        publish(v);
    }

    /// Seconds that still fit in the disk. None: it doesn't say.
    fn room(&self) -> Option<u64> {
        let used = disk::size(&[&self.dir.join(RAW), &self.dir.join(RAW_CAMERA)]);
        Some(disk::left(disk::free(&self.dir)?, used, self.elapsed() as u64 / 1_000_000))
    }

    fn mute(&mut self, on: bool) {
        match mute::set(self.child.id(), on) {
            Ok(()) => self.muted = on,
            Err(e) => eprintln!("nosbar: recorder: {e}"),
        }
    }

    /// Until it is asked to stop, or it stops by itself.
    fn watch(&mut self, asks: &Receiver<Ask>) -> Why {
        self.tell();
        loop {
            if let Ok(Some(_)) = self.child.try_wait() {
                return Why::Died(now());
            }
            // Its next second; paused there is none.
            let left = if self.pauses.paused() { 1_000_000 } else { 1_000_000 - self.elapsed() % 1_000_000 };
            let left = Duration::from_micros(left as u64);
            let left = self.question.left(Instant::now()).map_or(left, |d| d.min(left));
            match asks.recv_timeout(left) {
                Ok(Ask::Stop(t, reply)) => return Why::Asked(t, reply),
                Ok(Ask::Drop(d)) => {
                    if d.sure || self.question.put(d.again, Instant::now()) {
                        return Why::Dropped { again: d.again };
                    }
                    self.tell();
                }
                Ok(Ask::Mic) => {
                    if self.mic {
                        self.mute(!self.muted);
                    }
                    self.tell();
                }
                Ok(Ask::Pause) => {
                    if let Err(e) = self.pause(!self.pauses.paused()) {
                        eprintln!("nosbar: recorder: {e}");
                    }
                    self.tell();
                }
                Ok(Ask::Mark(t)) => {
                    self.raw.marks.push(t);
                    self.journal.mark(t);
                    self.tell();
                }
                Ok(Ask::Own(t)) => {
                    self.raw.own.push(t);
                    self.journal.own(t);
                }
                Ok(Ask::Pointer(v)) if v["fin"] == true => return Why::Closed(now()),
                Ok(Ask::Pointer(v)) if v["otra"] == true => self.share_again(),
                Ok(Ask::Pointer(v)) => {
                    self.raw.add(&v);
                    self.journal.line(&v);
                }
                Ok(Ask::Keys(v)) => self.pressed(&v),
                Err(RecvTimeoutError::Disconnected) => return Why::Asked(now(), None),
                Err(RecvTimeoutError::Timeout) => {
                    if self.room() == Some(0) {
                        return Why::Full(now());
                    }
                    if self.muted {
                        // Another microphone was plugged in: the recorder
                        // listens to it with a stream that is not muted.
                        let _ = mute::set(self.child.id(), true);
                    }
                    self.tell();
                }
            }
        }
    }

    /// The window has another size. Hyprland's portal can't follow it more
    /// than once (it goes on with pictures in memory, which the recorder
    /// refuses): a new stream takes the place of that one.
    fn share_again(&mut self) {
        match Cast::start(&self.seen.source) {
            Ok(c) => {
                self.portal.give(c.node);
                // The old one ends here, and the recorder asks for this.
                self.cast = c;
            }
            Err(e) => eprintln!("nosbar: recorder: {e}"),
        }
    }

    fn pause(&mut self, on: bool) -> Result<(), String> {
        let before = now();
        set_paused(&self.socket, on)?;
        let t = (before + now()) / 2;
        self.pauses.set(on, t);
        self.journal.pause(on, t);
        self.listen(!on);
        if let Some(c) = &self.camera {
            c.pause(on, t);
        }
        Ok(())
    }

    /// End everything. `mark`: with the shell and the recorder still there.
    fn stop(mut self, stopped: i64, mark: bool, asks: &Receiver<Ask>) -> Result<Take, String> {
        // The mark has to be recorded: a paused one goes on for it.
        let going = !self.pauses.paused() || self.pause(false).is_ok();
        self.listen(false);
        // Hyprland can't show it only in the video.
        let marks = gnome::serves("grabadora.tapa");
        let covered = (mark && going && marks)
            .then(|| gnome::call_for("grabadora.tapa", Value::Null, Duration::from_secs(2)))
            .and_then(|r| r.map_err(|e| eprintln!("nosbar: recorder: {e}")).ok()?.as_i64());
        self.journal.end(stopped, covered);
        if covered.is_some() {
            std::thread::sleep(MARKED);
        }
        // SAFETY: plain kill(2) on our own child's pid.
        unsafe { libc::kill(self.child.id() as i32, libc::SIGINT) };
        // Without a mark, its last picture says how late the video is.
        let ended = (going && !marks).then(now);
        if let Some(t) = ended {
            self.journal.told(t);
        }
        let until = Instant::now() + Duration::from_secs(20);
        while !matches!(self.child.try_wait(), Ok(Some(_)) | Err(_)) {
            if Instant::now() > until {
                let _ = self.child.kill();
                let _ = self.child.wait();
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        let _ = std::fs::remove_file(&self.socket);
        // What it still had of the pointer comes before its answer.
        let _ = gnome::call("grabadora.termina", Value::Null);
        for a in asks.try_iter() {
            match a {
                Ask::Pointer(v) => self.raw.add(&v),
                Ask::Keys(v) => self.pressed(&v),
                _ => {}
            }
        }
        // The shortcut that stopped it is not part of it.
        self.raw.keys.retain(|k| k.t < stopped - KEY_THAT_STOPS);
        let camera = self.camera.take().and_then(|c| c.finish().map_err(|e| eprintln!("nosbar: recorder: {e}")).ok());
        if !self.dir.join(RAW).exists() {
            return Err(tail_of(&self.log));
        }
        Ok(Take {
            dir: self.dir,
            written: self.written,
            pauses: self.pauses,
            covered,
            stopped,
            ended,
            view: self.seen.view,
            scale: self.seen.scale,
            theme: self.seen.theme,
            log: self.raw,
            system: self.system,
            mic: self.mic,
            camera,
        })
    }
}

/// Through the recorder's socket, which answers once it is done (a signal
/// does not say when).
fn set_paused(socket: &Path, on: bool) -> Result<(), String> {
    let fail = |e: std::io::Error| format!("{PROGRAM}: {e}");
    let mut s = UnixStream::connect(socket).map_err(fail)?;
    s.set_read_timeout(Some(Duration::from_secs(2))).map_err(fail)?;
    writeln!(s, "{}", json!({"id": 1, "name": "set-paused", "data": on})).map_err(fail)?;
    let mut line = String::new();
    BufReader::new(s.take(4096)).read_line(&mut line).map_err(fail)?;
    let v: Value = serde_json::from_str(&line).unwrap_or_default();
    (v["result"] == "ok").then_some(()).ok_or_else(|| format!("{PROGRAM}: {}", line.trim()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn options() -> Options {
        Options { pick: Pick::Display(None), system: true, mic: Some(String::new()), camera: None, hide: false, countdown: 0, keys: keys::Mode::Off, folder: "/v".into() }
    }

    #[test]
    fn says_what_is_gone() {
        assert_eq!(missing("GNOME: Error: sin ventana".into()), "The window is gone");
        assert_eq!(missing("GNOME: timeout".into()), "GNOME: timeout");
        crate::i18n::install(false);
        assert_eq!(missing("GNOME: Error: sin monitor".into()), "Esa pantalla no está");
    }

    #[test]
    fn each_sound_on_its_track() {
        let line = |o: &Options| args(o, Path::new("/r/s"), Path::new("/v/raw.mkv")).join(" ");
        let (start, end) = (
            "-w portal -c mkv -k h264 -ac opus -f 60 -cursor no -v no -keyint 1 -ffmpeg-opts flush_packets=1;cluster_time_limit=500",
            "-write-first-frame-ts yes -ipc /r/s -o /v/raw.mkv",
        );
        let mut o = options();
        assert_eq!(line(&o), format!("{start} -a default_output -a default_input {end}"));
        (o.system, o.mic) = (false, Some("alsa_input.usb".into()));
        assert_eq!(line(&o), format!("{start} -a device:alsa_input.usb {end}"));
        o.mic = None;
        assert_eq!(line(&o), format!("{start} {end}"));
        // As loud as it comes, whatever volume its name had before.
        let cmd = recorder(&o, Path::new("/r/s"), Path::new("/v/raw.mkv"));
        assert!(cmd.get_envs().any(|(k, v)| k == "PULSE_PROP" && v.is_some_and(|v| v == "state.restore-props=false")));
    }

    #[test]
    fn what_the_extension_says() {
        let v = json!({"escala": 1.25, "tema": "Adwaita", "zona": [0, 30, 1920, 1170], "caja": [75, 75, 850, 650], "marco": [100, 100, 800, 600]});
        let s = Seen::parse(&v, &Pick::Display(None)).unwrap();
        assert_eq!((s.source, s.scale), (Source::Area(Rect::new(0, 30, 1920, 1170)), 1.25));
        let s = Seen::parse(&v, &Pick::Window(7)).unwrap();
        assert_eq!(s.source, Source::Window(7));
        assert_eq!(s.view, View::Window { buffer: [75.0, 75.0, 850.0, 650.0], frame: [100.0, 100.0, 800.0, 600.0] });
        assert_eq!(Seen::parse(&json!({"zona": [0, 0, 0, 5]}), &Pick::Display(None)), None);
        assert_eq!(place(&Pick::Window(7), false), json!({"id": 7, "camara": false}));
        assert_eq!(place(&Pick::Area(Rect::new(1, 2, 3, 4)), true), json!({"zona": {"x": 1, "y": 2, "w": 3, "h": 4}, "camara": true}));
        // The extension of before says nothing of the camera's window.
        assert!(!s.apart && !s.covers && s.frame.is_none());
        // Hyprland: how its portal calls it, and what of ours is in the way.
        let v = json!({"escala": 1.25, "fuente": "region:eDP-1@0,30,1920,1170", "zona": [0, 30, 1920, 1170], "cuadro": [0, 30, 1920, 1170], "controles": true});
        let s = Seen::parse(&v, &Pick::Display(None)).unwrap();
        assert_eq!((&s.source, s.frame, s.covers), (&Source::Shared("region:eDP-1@0,30,1920,1170".into()), Some([0.0, 30.0, 1920.0, 1170.0]), true));
        assert_eq!(s.same(&Pick::Display(None)), Pick::Area(Rect::new(0, 30, 1920, 1170)));
    }

    /// Once asks and twice does it, but neither a double click nor another
    /// button, nor what was asked a while ago.
    #[test]
    fn a_take_is_thrown_away_the_second_time() {
        let t = Instant::now();
        let at = |ms: u64| t + Duration::from_millis(ms);
        let mut q = Question::default();
        assert_eq!((q.word(t), q.left(t)), (None, None));
        assert!(!q.put(false, t) && q.word(at(100)) == Some("discard"));
        assert!(!q.put(false, at(120)), "a double click");
        assert!(q.put(false, at(900)));
        // The other one is another question.
        assert!(!q.put(true, at(1000)) && q.word(at(1000)) == Some("restart"));
        assert!(!q.put(false, at(2000)));
        assert_eq!(q.left(at(4999)), Some(Duration::from_millis(1)));
        assert_eq!((q.left(at(5000)), q.word(at(5000))), (None, None));
        assert!(!q.put(false, at(5000)), "too late: it asks again");
        assert!(q.put(false, at(5400)));
    }

    #[test]
    fn again_is_in_the_same_place() {
        let seen = Seen::parse(&json!({"zona": [0, 30, 1920, 1170]}), &Pick::Display(None)).unwrap();
        assert_eq!(seen.same(&Pick::Display(None)), Pick::Area(Rect::new(0, 30, 1920, 1170)));
        assert_eq!(seen.same(&Pick::Display(Some("DP-1".into()))), Pick::Display(Some("DP-1".into())));
        assert_eq!(seen.same(&Pick::Window(7)), Pick::Window(7));
    }

    #[test]
    fn a_countdown_can_be_stopped() {
        let (tx, rx) = std::sync::mpsc::channel();
        assert!(countdown(0, &rx));
        tx.send(Ask::Pause).unwrap();
        tx.send(Ask::Stop(0, None)).unwrap();
        let from = Instant::now();
        assert!(!countdown(5, &rx) && from.elapsed() < Duration::from_secs(1));
    }

    #[test]
    fn pauses_through_the_socket() {
        let path = std::env::temp_dir().join(format!("nosbar-ipc-{}", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let l = std::os::unix::net::UnixListener::bind(&path).unwrap();
        let server = std::thread::spawn(move || {
            ["{\"id\":1,\"result\":\"ok\"}", "{\"id\":1,\"error\":\"no\"}"].map(|answer| {
                let (mut s, _) = l.accept().unwrap();
                let mut line = String::new();
                BufReader::new(s.try_clone().unwrap()).read_line(&mut line).unwrap();
                writeln!(s, "{answer}").unwrap();
                serde_json::from_str::<Value>(&line).unwrap()["data"].as_bool().unwrap()
            })
        });
        assert_eq!(set_paused(&path, true), Ok(()));
        assert!(set_paused(&path, false).unwrap_err().contains("no"));
        assert_eq!(server.join().unwrap(), [true, false]);
        std::fs::remove_file(&path).unwrap();
        assert!(set_paused(&path, true).is_err());
    }

    #[test]
    fn nothing_is_left_of_one_that_did_not_start() {
        let dir = std::env::temp_dir().join(format!("nosbar-discard-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(RAW), "").unwrap();
        discard(&dir);
        assert!(!dir.exists());
        // A video that could not be finished stays.
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(RAW), "video").unwrap();
        discard(&dir);
        assert!(dir.join(RAW).exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
