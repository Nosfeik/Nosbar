//! Recording a project: a folder with the screen (without the pointer), the
//! pointer apart, each sound on its track and the camera, that the editor
//! puts together. The quick video, ready to send, is `screenshot::record`.

pub mod answers;
pub mod apart;
mod camera;
mod cast;
mod clock;
pub mod disk;
mod engine;
mod finish;
mod journal;
pub mod keys;
pub mod level;
mod log;
pub mod look;
pub mod meter;
pub mod modes;
mod mute;
mod plugged;
mod portal;
pub(in crate::services) mod shape;
mod share;
mod trash;

use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Sender};
use std::sync::{Mutex, Once};
use std::time::Duration;

use serde_json::{json, Value};

pub use camera::{devices, Device};
pub(in crate::services) use clock::now;
pub(in crate::services) use share::there as shared;
use engine::{Ask, Dropping, End};
pub use engine::{Options, Pick};

use super::project;
use crate::i18n::tr;
use crate::services::screenshot::geom::Rect;
use crate::services::screenshot::record::{self, Audio, Target};
use crate::services::{gnome, prefs, util};

struct Handle {
    ask: Sender<Ask>,
    dir: PathBuf,
    mic: Option<String>,
}

fn lock() -> std::sync::MutexGuard<'static, Option<Handle>> {
    static NOW: Mutex<Option<Handle>> = Mutex::new(None);
    NOW.lock().unwrap_or_else(|e| e.into_inner())
}

/// Counting down, recording or saving.
pub fn recording() -> bool {
    lock().is_some()
}

fn ask(a: Ask) -> Result<(), String> {
    let gone = || "not recording".to_string();
    lock().as_ref().ok_or_else(gone)?.ask.send(a).map_err(|_| gone())
}

/// Pause, or go on.
pub fn toggle_pause() -> Result<(), String> {
    ask(Ask::Pause)
}

/// "Look here": the editor starts a zoom on it.
pub fn mark() -> Result<(), String> {
    ask(Ask::Mark(clock::now()))
}

/// The microphone out of the take, or back in it.
fn toggle_mic() -> Result<(), String> {
    ask(Ask::Mic)
}

/// The microphone of the take that is being made; empty: the default one.
pub fn mic() -> Option<String> {
    lock().as_ref()?.mic.clone()
}

/// It is this one in the end, which may not be the one that was asked for.
fn hears(mic: Option<String>) {
    if let Some(h) = lock().as_mut() {
        h.mic = mic;
    }
}

/// What a click on the shell's own controls of a recording runs.
pub fn control(args: &[String]) -> bool {
    let a: Vec<&str> = args.iter().map(String::as_str).collect();
    matches!(a[..], ["rec", "pause" | "mark" | "stop" | "mic" | "camera" | "discard" | "restart", ..] | ["screenshot", "record", "pause" | "stop"])
}

/// One of them was just clicked: that click is not part of the take.
pub fn own_click() {
    let _ = ask(Ask::Own(clock::now()));
}

/// Call off the countdown; a recording goes on.
pub fn cancel() {
    if status()["countdown"].is_u64() {
        let _ = ask(Ask::Stop(clock::now(), None));
    }
}

/// Stop, and wait until the project is written.
pub fn stop() -> Result<PathBuf, String> {
    let (tx, rx) = channel();
    ask(Ask::Stop(clock::now(), Some(tx)))?;
    match rx.recv_timeout(Duration::from_secs(120)) {
        Ok(r) => r,
        // Nobody answers a countdown that was cancelled.
        Err(_) => Err("nothing was recorded".into()),
    }
}

/// `dir/<stamp>.nosrec`, or `_2`, `_3`... if that one exists.
fn free_dir(dir: &Path, stamp: &str) -> PathBuf {
    let of = |n: u32| dir.join(if n < 2 { format!("{stamp}.{}", project::EXT) } else { format!("{stamp}_{n}.{}", project::EXT) });
    (1..1000).map(of).find(|p| !p.exists()).unwrap_or_else(|| of(1))
}

/// Start, and return once it records (after its countdown).
pub fn start(o: Options) -> Result<(), String> {
    if !gnome::offers("grabadora.empieza") {
        return Err("recorder: only on GNOME and Hyprland".into());
    }
    if record::recording() {
        return Err("already recording".into());
    }
    if !crate::services::guard::may_write(&o.folder) {
        return Err(format!("{}: not in test mode", o.folder.display()));
    }
    static LISTEN: Once = Once::new();
    LISTEN.call_once(|| {
        gnome::subscribe("grabadora.puntero", |v| {
            let _ = ask(Ask::Pointer(v.clone()));
        });
        gnome::subscribe(gnome::KEYS, |v| {
            let _ = ask(Ask::Keys(v.clone()));
        });
    });
    let (tx, rx) = channel();
    let (ready_tx, ready_rx) = channel();
    let dir = free_dir(&o.folder, &chrono::Local::now().format(record::NAME).to_string());
    {
        let mut h = lock();
        if h.is_some() {
            return Err("already recording".into());
        }
        *h = Some(Handle { ask: tx, dir: dir.clone(), mic: o.mic.clone() });
    }
    let started = std::thread::Builder::new().name("recorder".into()).spawn(move || {
        let (mut o, mut dir) = (o, dir);
        let (end, reply) = loop {
            let folder = o.folder.clone();
            match engine::run(o, dir.clone(), &rx, &ready_tx) {
                (End::Dropped { secs, again }, _) => {
                    let thrown = trash::put(&dir).map_err(|e| eprintln!("nosbar: recorder: {}: {e}", dir.display())).is_ok();
                    let Some(next) = again else {
                        *lock() = None;
                        return dropped(&dir, secs, thrown);
                    };
                    (o, dir) = (next, free_dir(&folder, &chrono::Local::now().format(record::NAME).to_string()));
                    if let Some(h) = lock().as_mut() {
                        h.dir = dir.clone();
                    }
                }
                other => break other,
            }
        };
        *lock() = None;
        if let Some(r) = reply {
            let _ = r.send(match &end {
                End::Saved(d) | End::Cut(d, _) | End::Full(d) => Ok(d.dir.clone()),
                End::Failed(e) => Err(e.clone()),
                End::Nothing | End::Dropped { .. } => Err("cancelled".into()),
            });
        }
        announce(&end);
    });
    if let Err(e) = started {
        *lock() = None;
        return Err(e.to_string());
    }
    ready_rx.recv().map_err(|_| "the recorder died".to_string())?
}

/// Give back the volume of the microphone that a bar that died left turned
/// down, and make projects of the recordings it left halfway.
pub fn rescue() {
    if !gnome::offers("grabadora.empieza") {
        return;
    }
    let _ = std::thread::Builder::new().name("recorder rescue".into()).spawn(move || {
        // A quick video turns it down too, and leaves no folder.
        level::rescue();
        share::sweep();
        let folder = folder();
        if !folder.is_dir() || !crate::services::guard::may_write(&folder) {
            return;
        }
        // Its recorder may still be closing the file.
        std::thread::sleep(Duration::from_secs(3));
        for dir in left(&folder) {
            match journal::read(&dir).ok_or_else(|| "no journal".to_string()).and_then(finish::Take::finish) {
                Ok(done) => announce(&End::Cut(done, String::new())),
                Err(e) => eprintln!("nosbar: recorder: {}: {e}", dir.display()),
            }
        }
    });
}

/// The folders with a recording that is not a project yet.
fn left(folder: &Path) -> Vec<PathBuf> {
    let now = lock().as_ref().map(|h| h.dir.clone());
    let all = std::fs::read_dir(folder).into_iter().flatten().flatten().map(|e| e.path());
    let halfway = |d: &PathBuf| d.join(finish::RAW).is_file() && d.join(journal::FILE).is_file() && !d.join(project::FILE).exists();
    all.filter(|d| d.extension().is_some_and(|e| e == project::EXT) && Some(d) != now.as_ref() && halfway(d)).collect()
}

pub fn folder() -> PathBuf {
    prefs::folder(&prefs::get().recorder.folder).unwrap_or_else(default_folder)
}

pub fn default_folder() -> PathBuf {
    record::video_dir().join("Nosbar")
}

/// A video that is saved as it comes goes to the same folder, if one was
/// chosen; if not, next to the other videos.
pub fn quick_folder() -> PathBuf {
    prefs::folder(&prefs::get().recorder.folder).unwrap_or_else(record::video_dir)
}

/// It was thrown away: it can still be taken back.
fn dropped(dir: &Path, secs: u64, thrown: bool) {
    let body = format!("{} · {}", record::clock(secs), crate::services::screenshot::tilde(dir, &util::home()));
    let d = dir.to_string_lossy();
    if thrown {
        let back = crate::services::notifications::local_run(&["rec", "recover", &d]);
        answers::say("", tr("Grabación descartada", "Recording discarded"), &body, None, &[(tr("Recuperar", "Recover"), &back)]);
    } else {
        // There is no trash there: it stays, and nothing is lost.
        answers::say(record::CUT, tr("No se pudo descartar", "Couldn't discard it"), &body, None, &[(tr("Carpeta", "Folder"), &d)]);
    }
}

/// The one that was in `dir`, out of the trash and into the editor.
fn recover(dir: &Path) -> Result<(), String> {
    if !dir.is_absolute() || dir.extension().is_none_or(|e| e != project::EXT) || !crate::services::guard::may_write(dir) {
        return Err(format!("{}: not a recording", dir.display()));
    }
    trash::take_back(dir)?;
    if dir.join(project::FILE).exists() {
        return Ok(());
    }
    let done = journal::read(dir).ok_or_else(|| "no journal".to_string()).and_then(finish::Take::finish)?;
    announce(&End::Saved(done));
    Ok(())
}

/// The editor opens with it. Without one, a notification says where it is.
fn announce(end: &End) {
    let mark = if matches!(end, End::Saved(_)) { "" } else { record::CUT };
    let (done, title) = match end {
        End::Nothing | End::Dropped { .. } => return,
        End::Failed(e) => {
            answers::say(mark, tr("No se pudo grabar", "Recording failed"), &crate::i18n::errors::said(e), None, &[]);
            return;
        }
        End::Saved(d) => (d, tr("Grabación guardada", "Recording saved")),
        End::Cut(d, _) => (d, tr("La grabación se cortó", "The recording was cut short")),
        End::Full(d) => (d, tr("Se acabó el espacio en disco", "The disk ran out of space")),
    };
    if matches!(end, End::Saved(_)) && !done.camera_lost && open_editor(&done.dir) {
        return;
    }
    let video = done.dir.join(finish::VIDEO);
    let thumb = record::thumbnail(&video).map(|t| t.to_string_lossy().into_owned());
    let mut body = format!("{} · {}", record::clock(done.secs), crate::services::screenshot::tilde(&done.dir, &util::home()));
    if done.camera_lost {
        body = format!("{} · {body}", tr("Sin la cámara", "Without the camera"));
    }
    let (v, d) = (video.to_string_lossy(), done.dir.to_string_lossy());
    let open = [(tr("Abrir", "Open"), &*v), (tr("Carpeta", "Folder"), &*d)];
    // One that is as it was asked for can wait.
    if matches!(end, End::Saved(_)) {
        crate::services::notifications::post_marked(mark, tr("Grabadora", "Recorder"), title, &body, thumb.as_deref(), &open);
    } else {
        answers::say(mark, title, &body, thumb.as_deref(), &open);
    }
}

/// `nosbar rec open DIR`. A nosbar without an editor says so with its exit
/// code, right away.
fn open_editor(dir: &Path) -> bool {
    let Ok(exe) = crate::services::screenshot::own_exe() else { return false };
    let child = util::command(exe).args(["rec", "open"]).arg(dir).stderr(std::process::Stdio::null()).stdout(std::process::Stdio::null()).spawn();
    let Ok(mut child) = child else { return false };
    for _ in 0..60 {
        match child.try_wait() {
            Ok(Some(s)) => return s.success(),
            Ok(None) => std::thread::sleep(Duration::from_millis(50)),
            Err(_) => return false,
        }
    }
    // Still there: it is the editor.
    std::thread::spawn(move || child.wait());
    true
}

/// What the settings say, for `pick`.
pub fn options(pick: Pick, system: bool, mic: bool) -> Options {
    let p = prefs::get().recorder;
    Options {
        pick,
        system,
        mic: mic.then_some(p.mic),
        camera: p.camera.then(|| asked(p.camera_device)),
        hide: p.hide,
        countdown: p.countdown,
        keys: keys::Mode::parse(&p.keys),
        folder: folder(),
    }
}

/// `device` as the settings want it.
pub fn asked(device: String) -> look::Want {
    let p = prefs::get().recorder;
    look::Want { device, mode: modes::Mode::of(&p.camera_size, p.camera_fps) }
}

/// The camera's window is shown.
pub const PREVIEW: &str = "recorder.camera.preview";

const USAGE: &str = "usage: rec start [--display NAME|--window ID|--area X,Y,W,H] [--system] [--mic] [--camera DEVICE] [--countdown SECONDS] [--keys off|shortcuts|all] [--quick] | stop | pause | mark | mic | camera | discard [--ask] | restart [--ask] | recover FOLDER | status";

/// What `rec start` was asked for.
#[derive(Debug, PartialEq)]
struct Asked {
    pick: Pick,
    system: bool,
    mic: bool,
    camera: Option<String>,
    countdown: Option<u8>,
    keys: Option<keys::Mode>,
    quick: bool,
}

fn parse(args: &[&str]) -> Result<Asked, String> {
    let mut a = Asked { pick: Pick::Display(None), system: false, mic: false, camera: None, countdown: None, keys: None, quick: false };
    let mut it = args.iter();
    while let Some(word) = it.next() {
        let (name, given) = word.split_once('=').map_or((*word, None), |(n, v)| (n, Some(v)));
        let mut value = || given.or_else(|| it.next().copied()).filter(|v| !v.is_empty()).ok_or_else(|| format!("rec: {name} needs a value"));
        let wrong = |v: &str| format!("rec: {name} {v}?");
        match name {
            "--display" => a.pick = Pick::Display(Some(value()?.into())),
            // Hyprland writes its windows in hexadecimal.
            "--window" => a.pick = value().and_then(|v| v.strip_prefix("0x").map_or_else(|| v.parse(), |h| u64::from_str_radix(h, 16)).map_err(|_| wrong(v))).map(Pick::Window)?,
            "--area" => {
                let v = value()?;
                let n: Vec<i32> = v.split(',').filter_map(|n| n.trim().parse().ok()).collect();
                a.pick = match n[..] {
                    [x, y, w, h] if w >= 16 && h >= 16 => Pick::Area(Rect::new(x, y, w, h)),
                    _ => return Err(wrong(v)),
                };
            }
            "--camera" => a.camera = Some(value()?.into()),
            "--countdown" => a.countdown = Some(value().and_then(|v| v.parse().map_err(|_| wrong(v)))?),
            "--keys" => {
                let v = value()?;
                a.keys = Some(Some(keys::Mode::parse(v)).filter(|m| m.name() == v).ok_or_else(|| wrong(v))?);
            }
            "--system" => a.system = true,
            "--mic" => a.mic = true,
            "--quick" => a.quick = true,
            _ => return Err(USAGE.into()),
        }
    }
    // They would be left out without a word.
    let left_out = [("--camera", a.camera.is_some()), ("--countdown", a.countdown.is_some()), ("--keys", a.keys.is_some())];
    if let Some((name, _)) = left_out.into_iter().find(|(_, given)| a.quick && *given) {
        return Err(format!("rec: --quick has no {name}"));
    }
    Ok(a)
}

fn begin(a: Asked) -> Result<(), String> {
    if a.quick {
        return quick(&a);
    }
    let mut o = options(a.pick, a.system, a.mic);
    o.camera = None;
    if let Some(c) = a.camera {
        let all = devices();
        let named = all.iter().find(|d| d.path == c || d.name.to_lowercase().contains(&c.to_lowercase()));
        o.camera = Some(asked(named.map(|d| d.path.clone()).ok_or_else(|| format!("rec: no camera {c}"))?));
    }
    o.countdown = a.countdown.unwrap_or(o.countdown);
    o.keys = a.keys.unwrap_or(o.keys);
    start(o)
}

/// One MP4 with the pointer and the sounds in it, as from the capture bar.
fn quick(a: &Asked) -> Result<(), String> {
    let audio = Audio { system: a.system, mic: a.mic };
    let target = match &a.pick {
        Pick::Display(Some(name)) => Target::Monitor(name.clone()),
        Pick::Display(None) => Target::Monitor(gnome::call("monitor", Value::Null)?.as_str().ok_or("GNOME: no monitor")?.into()),
        Pick::Area(r) => Target::Region(record::even(*r)),
        Pick::Window(id) => {
            let v = gnome::call("grabadora.marco", json!({"id": id})).map_err(|e| engine::missing(e))?;
            let n: Vec<i32> = v.as_array().into_iter().flatten().filter_map(|n| n.as_f64().map(|n| n.round() as i32)).collect();
            let [x, y, w, h] = n[..] else { return Err("GNOME: no window".into()) };
            Target::Region(record::even(Rect::new(x, y, w, h)))
        }
    };
    record::start_gnome(target, audio, true)
}

/// `nosbar rec …`. Some: what it prints.
pub fn command(args: &[&str]) -> Result<Option<Value>, String> {
    match args {
        ["start", rest @ ..] => parse(rest).and_then(begin).map(|()| None),
        ["stop"] => record::stop().map(|_| None),
        ["pause"] => record::toggle_pause().map(|()| None),
        ["mark"] => mark().map(|()| None),
        ["mic"] => toggle_mic().map(|()| None),
        // From the controls and the keys it has to be asked for twice.
        [what @ ("discard" | "restart"), rest @ ..] if matches!(rest, [] | ["--ask"]) => {
            ask(Ask::Drop(Dropping { again: *what == "restart", sure: rest.is_empty() })).map(|()| None)
        }
        ["recover", dir] => recover(Path::new(dir)).map(|()| None),
        ["camera"] => {
            let shown = prefs::get().recorder.preview;
            let words = ["settings", "set", PREVIEW, if shown { "off" } else { "on" }];
            crate::ipc::dispatch(&words.map(str::to_owned)).map(|()| None)
        }
        ["status"] => Ok(Some(status())),
        _ => Err(USAGE.into()),
    }
}

fn status() -> Value {
    let mut v = crate::bus::last(record::TOPIC).and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_else(|| json!({"active": false}));
    if let Some(h) = lock().as_ref() {
        v["dir"] = json!(h.dir);
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_to_record() {
        let of = |line: &str| parse(&line.split_whitespace().collect::<Vec<_>>());
        let plain = Asked { pick: Pick::Display(None), system: false, mic: false, camera: None, countdown: None, keys: None, quick: false };
        assert_eq!(of(""), Ok(Asked { ..plain }));
        assert_eq!(of("--display HDMI-1 --system").unwrap().pick, Pick::Display(Some("HDMI-1".into())));
        assert_eq!(of("--area 10,-20,640,480 --mic --quick").unwrap().pick, Pick::Area(Rect::new(10, -20, 640, 480)));
        let a = of("--window=42 --camera=/dev/video0 --countdown 0 --system --mic").unwrap();
        assert_eq!(of("--window 0x5593f5a749d0").unwrap().pick, Pick::Window(0x5593_f5a7_49d0));
        assert_eq!((a.pick, a.camera.as_deref(), a.countdown, a.system, a.mic, a.quick), (Pick::Window(42), Some("/dev/video0"), Some(0), true, true, false));
        assert_eq!(of("--keys shortcuts").unwrap().keys, Some(keys::Mode::Shortcuts));
        assert_eq!(of("--keys all --quick"), Err("rec: --quick has no --keys".into()));
        assert_eq!(of("--quick --mic --countdown 3"), Err("rec: --quick has no --countdown".into()));
        assert_eq!(of("--camera /dev/video0 --quick"), Err("rec: --quick has no --camera".into()));
        for bad in ["--keys some", "--area 1,2,3", "--area 0,0,4,4", "--window x", "--window", "--camera=", "now", "--countdown -1"] {
            assert!(of(bad).is_err(), "{bad}");
        }
        assert!(command(&["open", "/x"]).is_err() && command(&[]).is_err());
    }

    #[test]
    fn a_folder_for_each() {
        let dir = std::env::temp_dir().join(format!("nosbar-free-{}", std::process::id()));
        assert_eq!(free_dir(&dir, "R"), dir.join("R.nosrec"));
        std::fs::create_dir_all(dir.join("R.nosrec")).unwrap();
        assert_eq!(free_dir(&dir, "R"), dir.join("R_2.nosrec"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn finds_what_was_left_halfway() {
        let dir = std::env::temp_dir().join(format!("nosbar-left-{}", std::process::id()));
        let put = |name: &str, files: &[&str]| {
            std::fs::create_dir_all(dir.join(name)).unwrap();
            files.iter().for_each(|f| std::fs::write(dir.join(name).join(f), "x").unwrap());
        };
        put("done.nosrec", &[finish::VIDEO, project::FILE]);
        put("saved.nosrec", &[finish::RAW, journal::FILE, project::FILE]);
        put("cut.nosrec", &[finish::RAW, journal::FILE]);
        put("other", &[finish::RAW, journal::FILE]);
        assert_eq!(left(&dir), [dir.join("cut.nosrec")]);
        std::fs::remove_dir_all(&dir).unwrap();
        assert!(left(&dir).is_empty());
    }

    #[test]
    fn nothing_to_stop() {
        assert!(!recording());
        assert!(stop().is_err() && toggle_pause().is_err() && mark().is_err());
        for words in [["mic"].as_slice(), &["discard"], &["restart", "--ask"], &["recover", "/nowhere/R.nosrec"], &["recover", "R.nosrec"]] {
            assert!(command(words).is_err(), "{words:?}");
        }
        assert_eq!(command(&["discard", "--now"]), Err(USAGE.into()));
    }
}
