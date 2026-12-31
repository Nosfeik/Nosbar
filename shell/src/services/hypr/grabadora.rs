//! What the recorder asks the compositor: the pointer, the
//! clicks, the keys and the box of a window, as `modulos/grabadora.js`.
//!
//! * The pointer (place, shape and which pixel points) is a protocol's:
//!   `cliente::Pointer`, one per output, on a thread that lives as long as
//!   the recording.
//! * The clicks, the keys and the shortcuts of a recording come from a few
//!   lines of Lua inside Hyprland (`grabadora.lua`), through a pipe of this
//!   process. Never by its event socket: any program of the user reads it.
//! * The keys: only while a recording takes them and not in its pauses; the
//!   Lua event also comes with the session locked, so each one that comes is
//!   kept only if Hyprland says, after it, that it is not.
//!
//! * Which pointer it is: Hyprland gives no picture of the ones of its own
//!   theme, so it is seen in what they change on the screen (`Shapes`).
//!
//! Nothing can be left out of a video of a monitor or of an area, so
//! `grabadora.tapa`, the end mark that only the video has, is not here: the
//! recorder goes by the clocks. Our windows go beside what is recorded:
//! `cuadro` is what of it is on the output that has them, `controles` that the
//! controls would be in it, `aparte` the output that takes both so that they
//! are not, and `camara` that there is a place for the camera
//! (`recorder::take::apart`).
//!
//! Methods: `grabadora.*`. Topics: `grabadora.puntero`, `gnome::KEYS`.

use std::collections::HashSet;
use std::fs::File;
use std::io::{ErrorKind, Read, Write};
use std::os::fd::{AsRawFd, FromRawFd, RawFd};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{sync_channel, SyncSender};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use xkbcommon::xkb;

use super::cliente::{Client, Ours, Pointer, Rect, Source, Where};
use super::super::recorder::take::keys::Mode;
use super::super::recorder::take::shape::{self, Painted, Theme};
use super::super::recorder::take::{apart, now, shared};
use super::super::{gnome, hyprland, places, util};
use crate::lock::compose::{Compose, Step};

pub fn init() {
    if !shared() {
        eprintln!("nosbar: recorder: xdg-desktop-portal-hyprland is not installed");
        return;
    }
    super::serve("grabadora.empieza", begin);
    super::serve("grabadora.marco", |a| Ok(json!(boxed(a["id"].as_u64().unwrap_or(0))?)));
    super::serve("grabadora.teclas", |a| {
        if let Some(t) = lock().as_ref() {
            t.say(&format!("m {}", Mode::parse(a["modo"].as_str().unwrap_or_default()).name()));
        }
        Ok(Value::Null)
    });
    super::serve("grabadora.termina", |_| {
        end(lock().take());
        Ok(Value::Null)
    });
}

/// How often what there was is sent, and how often the window is looked at.
const BATCH: Duration = Duration::from_millis(250);
const WINDOW: Duration = Duration::from_millis(33);
/// A window that hasn't changed its size for this long has the new one.
const STILL: Duration = Duration::from_millis(120);
/// How often Hyprland is told that this goes on (it waits 5 s), and asked
/// whether what is recorded is there.
const LIVE: Duration = Duration::from_secs(1);
/// More keys than this at once were waiting for a while: who knows whether
/// the session was locked then.
const TOO_MANY: usize = 40;

/// A shortcut of ours says so at most this long after its key, µs.
const OWN: i64 = 80_000;

const LUA: &str = include_str!("grabadora.lua");
/// The keys that write nothing (`ALONE` there), by their number in X.
const ALONE: [u32; 44] = [
    9, 22, 23, 36, 104, 107, 110, 111, 112, 113, 114, 115, 116, 117, 118, 119, 127, 133, 134, 135, // Escape to Menu
    67, 68, 69, 70, 71, 72, 73, 74, 75, 76, 95, 96, // F1 to F12
    191, 192, 193, 194, 195, 196, 197, 198, 199, 200, 201, 202, // F13 to F24
];

/// The same on GNOME (`noEscribe` and `SUPER`, `modulos/grabadora.js`), by
/// what the key is now. What is not here is never told as a shortcut.
fn is_alone(sym: u32) -> bool {
    matches!(sym, 0xff08 | 0xff09 | 0xfe20 | 0xff0d | 0xff8d | 0xff13 | 0xff1b | 0xff61 | 0xff63 | 0xff67 | 0xffff | 0xffeb | 0xffec)
        || (0xff50..=0xff57).contains(&sym)
        || ((0xff95..=0xff9f).contains(&sym) && sym != 0xff9d)
        || (0xffbe..=0xffe0).contains(&sym)
}

/// The shortcuts of a recording: as Hyprland writes keys, if the user didn't
/// choose others, with what they run (`rec …`) and their name in the table
/// of shortcuts.
const SHORTCUTS: [(&str, &str, &str); 4] = [
    ("marca", "CTRL + ALT + Z", "mark"),
    ("pausa", "CTRL + ALT + P", "pause"),
    // The first time it only asks.
    ("descarta", "CTRL + ALT + BackSpace", "discard --ask"),
    // Only with a camera.
    ("camara", "CTRL + ALT + C", "camera"),
];

type Box4 = [f64; 4];

/// The one that goes on.
struct Take {
    /// Our end of the pipe: the thread reads the orders among the rest.
    pipe: Mutex<File>,
    thread: JoinHandle<()>,
}

impl Take {
    fn say(&self, line: &str) {
        let mut f = self.pipe.lock().unwrap_or_else(|e| e.into_inner());
        let _ = f.write_all(format!("{line}\n").as_bytes());
    }
}

fn lock() -> std::sync::MutexGuard<'static, Option<Take>> {
    static NOW: Mutex<Option<Take>> = Mutex::new(None);
    NOW.lock().unwrap_or_else(|e| e.into_inner())
}

/// What it still had is told before this returns.
fn end(t: Option<Take>) {
    if let Some(t) = t {
        t.say("x");
        let _ = t.thread.join();
    }
}

// ------------------------------------------------------------- where it is

#[derive(Clone, Debug, PartialEq)]
struct Monitor {
    name: String,
    /// In the desktop's logical pixels.
    at: Box4,
    scale: f64,
}

/// The one with the notch and what hangs from it (`wl::pick_output`).
fn home(all: &[Monitor]) -> Option<&Monitor> {
    let named = |n: String| all.iter().find(|m| m.name == n);
    let asked = std::env::var("NOSBAR_OUTPUT").ok().and_then(named);
    let first = || gnome::last("primario")?.as_str().map(str::to_owned).and_then(named);
    let main = || places::main_of(all.iter().map(|m| m.name.as_str())).map(str::to_owned).and_then(named);
    asked.or_else(first).or_else(main).or(all.first())
}

fn monitors() -> Result<Vec<Monitor>, String> {
    Ok(read_monitors(&hyprland::query::<Value>("monitors")?))
}

fn read_monitors(v: &Value) -> Vec<Monitor> {
    let one = |m: &Value| {
        let n = |k: &str| m[k].as_f64();
        let scale = n("scale").filter(|s| *s > 0.0)?;
        let (mut w, mut h) = (n("width")?, n("height")?);
        // On its side.
        if m["transform"].as_i64().unwrap_or(0) % 2 == 1 {
            (w, h) = (h, w);
        }
        let at = [n("x")?, n("y")?, (w / scale).round(), (h / scale).round()];
        Some(Monitor { name: m["name"].as_str()?.into(), at, scale })
    };
    v.as_array().into_iter().flatten().filter_map(one).collect()
}

fn inside([x, y, w, h]: Box4, (px, py): (f64, f64)) -> bool {
    px >= x && py >= y && px < x + w && py < y + h
}

/// Where a window is, without its border: what its own picture has.
fn boxed(id: u64) -> Result<Box4, String> {
    window(&hyprland::query::<Value>("clients")?, id).ok_or_else(|| "sin ventana".into())
}

fn window(clients: &Value, id: u64) -> Option<Box4> {
    let address = format!("{id:#x}");
    let w = clients.as_array()?.iter().find(|w| w["address"] == address.as_str())?;
    let n = |k: &str, i: usize| w[k][i].as_f64();
    Some([n("at", 0)?, n("at", 1)?, n("size", 0)?, n("size", 1)?]).filter(|b| b[2] >= 1.0 && b[3] >= 1.0)
}

/// `z` with its edges on whole pixels of its monitor and even sides: with a
/// scale such as 4/3 they aren't always, and the video would have a line at
/// its edge. What is out of the monitor is cut.
fn whole([x, y, w, h]: Box4, m: &Monitor) -> Box4 {
    let edge = |v: f64, from: f64, end: f64, each: f64| {
        let v = v.round();
        [0, -1, 1, -2, 2, -3, 3, -4, 4].into_iter().map(|d| v + f64::from(d)).find(|v| {
            let p = (v - from) * m.scale / each;
            *v <= end && p > -0.01 && (p - p.round()).abs() < 0.01
        })
        .unwrap_or(v)
    };
    let [mx, my, mw, mh] = m.at;
    let (right, bottom) = (mx + mw, my + mh);
    let (x0, y0) = (edge(x.max(mx), mx, right, 1.0), edge(y.max(my), my, bottom, 1.0));
    let (x1, y1) = (edge((x + w).min(right), x0, right, 2.0), edge((y + h).min(bottom), y0, bottom, 2.0));
    [x0, y0, x1 - x0, y1 - y0]
}

/// What the portal is asked for, and what of the desktop that is.
fn share(z: Box4, m: &Monitor) -> (String, Box4) {
    let all = (0..4).all(|i| (z[i] - m.at[i]).abs() < 1.0);
    if all {
        return (format!("screen:{}", m.name), m.at);
    }
    let z = whole(z, m);
    (format!("region:{}@{},{},{},{}", m.name, z[0] - m.at[0], z[1] - m.at[1], z[2], z[3]), z)
}

fn four(v: &Value) -> Option<Box4> {
    Some([v["x"].as_f64()?, v["y"].as_f64()?, v["w"].as_f64()?, v["h"].as_f64()?])
}

/// The pointers' theme, as Hyprland takes it.
fn theme() -> String {
    let set = |k: &str| std::env::var(k).ok().filter(|v| !v.is_empty());
    let desktop = || {
        let out = util::command("gsettings").args(["get", "org.gnome.desktop.interface", "cursor-theme"]).output().ok()?;
        Some(String::from_utf8_lossy(&out.stdout).trim().trim_matches('\'').to_owned()).filter(|t| !t.is_empty())
    };
    set("HYPRCURSOR_THEME").or_else(|| set("XCURSOR_THEME")).or_else(desktop).unwrap_or_else(|| "default".into())
}

fn begin(a: &Value) -> super::Reply {
    end(lock().take());
    let all = monitors()?;
    let of = |p: (f64, f64)| all.iter().find(|m| inside(m.at, p));
    let middle = |b: Box4| (b[0] + b[2] / 2.0, b[1] + b[3] / 2.0);
    let id = a["id"].as_u64();
    let (source, zone, frame, m) = if let Some(id) = id {
        let b = boxed(id)?;
        (format!("window:{id}"), None, Some(b), of(middle(b)).or(all.first()))
    } else {
        let (z, m) = match four(&a["zona"]) {
            Some(z) => (z, of(middle(z)).or_else(|| of((z[0], z[1])))),
            None => {
                let name = match a["salida"].as_str() {
                    Some(n) => n.to_owned(),
                    None => hyprland::pointer_monitor().ok_or("sin monitor")?,
                };
                let m = all.iter().find(|m| m.name == name);
                (m.map_or([0.0; 4], |m| m.at), m)
            }
        };
        let m = m.ok_or("sin monitor")?;
        let (source, z) = share(z, m);
        (source, Some(z), None, Some(m))
    };
    let m = m.ok_or("sin monitor")?;
    // What is recorded where our windows are, from its corner.
    let ours = home(&all).filter(|h| h.name == m.name);
    let taken = zone.zip(ours).map(|(z, h)| [z[0] - h.at[0], z[1] - h.at[1], z[2], z[3]]);
    let room = taken.is_none_or(|z| apart::has_room(z, (m.at[2] as f32, m.at[3] as f32)));
    let covers = taken.is_some_and(|z| apart::controls_in(z, m.at[2]));
    // Whole, there is nowhere there to put them: another monitor, if any.
    let aside = all.iter().find(|o| o.name != m.name).filter(|_| covers || !room).map(|o| o.name.clone());
    let (taken, room, covers) = if aside.is_some() { (None, true, false) } else { (taken, room, covers) };
    let camera = a["camara"] == true;
    let (read, write) = pipe().map_err(|e| e.to_string())?;
    let (tx, rx) = sync_channel(1);
    let theme = theme();
    let job = Job { read, write: write.as_raw_fd(), window: id, monitor: m.name.clone(), monitors: all.clone(), theme: theme.clone(), camera };
    let thread = std::thread::Builder::new().name("recorder pointer".into()).spawn(move || job.run(&tx)).map_err(|e| e.to_string())?;
    let started = rx.recv_timeout(Duration::from_secs(4)).unwrap_or_else(|_| Err("Hyprland: no pointer".into()));
    let take = Take { pipe: Mutex::new(write), thread };
    if let Err(e) = started {
        end(Some(take));
        return Err(e);
    }
    *lock() = Some(take);
    Ok(json!({
        "escala": m.scale,
        "tema": theme,
        "fuente": source,
        "zona": zone,
        "marco": frame,
        // Its picture has neither shadow nor border.
        "caja": frame,
        "monitor": m.name,
        "camara": room,
        "cuadro": taken,
        "controles": covers,
        "aparte": aside,
    }))
}

/// A pipe with room for a lot, whose reading end never waits.
fn pipe() -> std::io::Result<(File, File)> {
    let mut fds = [0; 2];
    // SAFETY: pipe2 fills two descriptors that nobody else has.
    unsafe {
        if libc::pipe2(fds.as_mut_ptr(), libc::O_CLOEXEC) < 0 {
            return Err(std::io::Error::last_os_error());
        }
        libc::fcntl(fds[0], libc::F_SETFL, libc::O_NONBLOCK);
        libc::fcntl(fds[1], libc::F_SETPIPE_SZ, 1 << 20);
        Ok((File::from_raw_fd(fds[0]), File::from_raw_fd(fds[1])))
    }
}

// ---------------------------------------------------------- while it lasts

struct Job {
    read: File,
    /// Ours too, for Hyprland to open by its name in /proc.
    write: RawFd,
    window: Option<u64>,
    /// Where what is recorded is.
    monitor: String,
    monitors: Vec<Monitor>,
    /// The pointers'.
    theme: String,
    camera: bool,
}

/// What there is to tell.
#[derive(Default)]
struct Batch {
    points: Vec<Value>,
    boxes: Vec<Value>,
    shapes: Vec<Value>,
    keys: Vec<Value>,
    baked: bool,
}

impl Batch {
    fn tell(&mut self) {
        // The keys first: who stops it takes both in order.
        if !self.keys.is_empty() {
            super::publish(gnome::KEYS, json!({"teclas": std::mem::take(&mut self.keys)}));
        }
        if self.points.is_empty() && self.boxes.is_empty() && self.shapes.is_empty() {
            return;
        }
        let take = std::mem::take(self);
        let mut v = json!({"puntos": take.points, "cajas": take.boxes, "formas": take.shapes});
        if take.baked {
            v["horneado"] = json!(true);
        }
        super::publish("grabadora.puntero", v);
    }
}

impl Job {
    fn install(&self, id: u64) -> Result<(), String> {
        let mut table = String::new();
        for (name, keys, what) in SHORTCUTS {
            // Left without a key in Ajustes: none.
            let keys = super::atajos::keys(name).unwrap_or_else(|| keys.into());
            if !keys.is_empty() && (name != "camara" || self.camera) {
                table += &format!("[{}] = {what:?}, ", hyprland::lua_string(&keys));
            }
        }
        let alone: Vec<String> = ALONE.iter().map(u32::to_string).collect();
        let lua = LUA.replace("@alone@", &alone.join(", "));
        // A long string with a mark that the file doesn't have.
        let pipe = format!("/proc/{}/fd/{}", std::process::id(), self.write);
        hyprland::command(&format!("eval local f, e = load([=[{lua}]=], \"nosbar\"); if not f then error(e) end; f({id}, {pipe:?}, {{ {table}}})"))
    }

    fn run(mut self, ready: &SyncSender<Result<(), String>>) {
        static N: AtomicU64 = AtomicU64::new(0);
        let id = u64::from(std::process::id()) * 1000 + N.fetch_add(1, Ordering::Relaxed) % 1000;
        let started = Client::connect().and_then(|mut c| {
            let mut all = Vec::new();
            for m in &self.monitors {
                all.push((m.clone(), c.pointer(&m.name, false)?));
            }
            c.sync()?;
            // Without it there is still a video, with its pointer.
            if let Err(e) = self.install(id) {
                eprintln!("nosbar: recorder: no clicks and no keys: {e}");
            }
            Ok((c, all))
        });
        let (mut c, mut pointers) = match started {
            Ok(s) => s,
            Err(e) => return drop(ready.send(Err(e))),
        };
        let _ours = Ours::hold();
        let _ = ready.send(Ok(()));
        let seen = Arc::new(Seen::default());
        let looks = {
            // Where it is painted in the picture only matters if that is the video.
            let (seen, all, theme) = (seen.clone(), self.monitors.clone(), std::mem::take(&mut self.theme));
            let video = self.window.is_none().then(|| self.monitor.clone());
            std::thread::Builder::new().name("recorder shapes".into()).spawn(move || {
                let theme = Theme::load(&theme);
                Shapes { all: &all, video: video.as_deref(), theme, seen: &seen, last: None, left: None, apart: HashSet::new(), looked: false }.run();
            })
        };
        if let Err(e) = self.follow(&mut c, &mut pointers, id, &seen, looks.ok()) {
            eprintln!("nosbar: recorder: the pointer: {e}");
        }
        for (_, p) in pointers {
            c.forget(p);
        }
        let _ = hyprland::command(&format!("eval if nosbar_rec and nosbar_rec.id == {id} then nosbar_rec.stop() end"));
    }

    fn follow(&mut self, c: &mut Client, pointers: &mut [(Monitor, Pointer)], id: u64, seen: &Seen, mut looks: Option<JoinHandle<()>>) -> Result<(), String> {
        let mut b = Batch::default();
        let mut typed = Typed::default();
        let (mut at, mut held, mut buf) = ((f64::NAN, f64::NAN), 0u8, Vec::new());
        let mut frame = None;
        // How big its picture is, which moves with its animations, and since
        // when it is another size than the one that is recorded.
        let sized = self.window.and_then(|w| c.open(&Source::Window(w), false).ok());
        let (mut size, mut other) = ((0, 0), None::<Instant>);
        let (mut sent, mut looked, mut lived) = (Instant::now(), None::<Instant>, Instant::now());
        loop {
            // The window, before where the pointer is in it.
            if let Some(w) = self.window.filter(|_| looked.is_none_or(|t| t.elapsed() >= WINDOW)) {
                looked = Some(Instant::now());
                match boxed(w) {
                    Ok(f) if frame != Some(f) => {
                        frame = Some(f);
                        b.boxes.push(json!([now(), f[0], f[1], f[2], f[3]]));
                        // Still, the pointer is at another place of it.
                        at.0 = f64::NAN;
                    }
                    Ok(_) => {}
                    Err(e) if e == "sin ventana" => {
                        b.tell();
                        super::publish("grabadora.puntero", json!({"fin": true}));
                        return Ok(());
                    }
                    Err(_) => {}
                }
            }
            if let Some(now) = sized.as_ref().map(|s| c.size_of(s)).filter(|s| *s != size && s.0 > 0) {
                other = (size.0 > 0).then(Instant::now);
                size = now;
            }
            if other.is_some_and(|t| t.elapsed() >= STILL) {
                other = None;
                b.tell();
                super::publish("grabadora.puntero", json!({"otra": true}));
            }
            for (m, p) in pointers.iter_mut() {
                let s = c.whereabouts(p);
                let here = (m.at[0] + f64::from(s.at.0), m.at[1] + f64::from(s.at.1));
                if s.over && here != at && inside(m.at, here) {
                    at = here;
                    b.points.push(json!([now(), here.0, here.1, held]));
                }
            }
            for line in lines(&mut self.read, &mut buf)? {
                let mut words = line.split(' ');
                match words.next().unwrap_or_default() {
                    "b" => {
                        let n: Vec<f64> = words.filter_map(|w| w.parse().ok()).collect();
                        let [button, down, x, y] = n[..] else { continue };
                        let bit = match button as u32 {
                            272 => 1,
                            274 => 2,
                            273 => 4,
                            _ => continue,
                        };
                        held = if down == 1.0 { held | bit } else { held & !bit };
                        at = (x.floor(), y.floor());
                        b.points.push(json!([now(), x, y, held]));
                    }
                    "k" => typed.add(words),
                    // One of ours: that key is not of what is recorded.
                    "c" => {
                        typed.own();
                        gnome::run(std::iter::once("rec").chain(words).map(str::to_owned).collect());
                    }
                    "m" => {
                        typed.settle(&mut b.keys, true);
                        b.tell();
                        if let Err(e) = typed.mode(words.next().unwrap_or_default(), id) {
                            eprintln!("nosbar: recorder: no keys: {e}");
                        }
                    }
                    "x" => {
                        typed.settle(&mut b.keys, true);
                        seen.stop.store(true, Ordering::Relaxed);
                        let _ = looks.take().map(JoinHandle::join);
                        seen.told(&mut b);
                        b.tell();
                        return Ok(());
                    }
                    _ => {}
                }
            }
            typed.settle(&mut b.keys, false);
            if sent.elapsed() >= BATCH {
                sent = Instant::now();
                seen.told(&mut b);
                b.tell();
            }
            if lived.elapsed() >= LIVE {
                lived = Instant::now();
                // Its settings were read again, which empties all of it.
                if hyprland::query(&format!("repl return nosbar_rec ~= nil and nosbar_rec.live({id})")) == Ok(false) {
                    let _ = self.install(id).and_then(|()| typed.arm(id));
                }
                let _ = typed.unlocked(id);
                if monitors().is_ok_and(|all| !all.is_empty() && !all.iter().any(|m| m.name == self.monitor)) {
                    b.tell();
                    super::publish("grabadora.puntero", json!({"fin": true}));
                    return Ok(());
                }
            }
            // The next thing there is to do, or something that happens.
            let after = |t: Instant, each: Duration| each.saturating_sub(t.elapsed());
            let mut wait = after(lived, LIVE);
            if !(b.points.is_empty() && b.boxes.is_empty() && b.shapes.is_empty() && b.keys.is_empty()) || typed.waits() {
                wait = wait.min(after(sent, BATCH));
            }
            if let Some(t) = looked {
                wait = wait.min(after(t, WINDOW));
            }
            if let Some(t) = other {
                wait = wait.min(after(t, STILL));
            }
            c.turn(self.read.as_raw_fd(), wait.max(Duration::from_millis(1)))?;
        }
    }
}

// ----------------------------------------------------------- which pointer

/// What the thread that looks at the pointer leaves for the other one.
#[derive(Default)]
struct Seen {
    shapes: Mutex<Vec<Value>>,
    /// It is painted in the video.
    baked: AtomicBool,
    stop: AtomicBool,
}

impl Seen {
    fn told(&self, b: &mut Batch) {
        b.shapes.append(&mut self.shapes.lock().unwrap_or_else(|e| e.into_inner()));
        b.baked = self.baked.load(Ordering::Relaxed);
    }

    fn say(&self, v: Value) {
        self.shapes.lock().unwrap_or_else(|e| e.into_inner()).push(v);
    }
}

/// It may move between the two pictures it is looked for in: again, this
/// many times and this far apart. One that is animated is not looked at more
/// often than that either.
const TRIES: u8 = 4;
const APART: Duration = Duration::from_millis(60);

/// Which pointer it is, each time it changes. A program's own comes as a
/// picture. The ones of Hyprland's theme come clear, so it is looked for on the
/// screen: the same place with the pointer painted on it and without it. On an
/// output that can't show it apart both have it, and then the video does too.
struct Shapes<'a> {
    all: &'a [Monitor],
    /// The output that is recorded, if it is one.
    video: Option<&'a str>,
    theme: Theme,
    seen: &'a Seen,
    /// What was told last.
    last: Option<String>,
    /// The change that is being looked at: since when, the tries left, and
    /// when the next one is.
    left: Option<(i64, u8, Instant)>,
    /// The outputs where it was seen apart from the picture.
    apart: HashSet<String>,
    /// It was looked for on the one that is recorded.
    looked: bool,
}

impl Shapes<'_> {
    fn stopped(&self) -> bool {
        self.seen.stop.load(Ordering::Relaxed)
    }

    fn run(mut self) {
        while !self.stopped() {
            // Hyprland closes the connection of who asks while it is hidden.
            if self.watch().is_err() {
                std::thread::sleep(Duration::from_millis(400));
            }
        }
        // It was over it and was never apart from it.
        if self.looked && !self.video.is_some_and(|v| self.apart.contains(v)) {
            self.seen.baked.store(true, Ordering::Relaxed);
        }
    }

    fn tell(&mut self, what: String, v: Value) {
        if self.last.as_ref() != Some(&what) {
            self.seen.say(v);
            self.last = Some(what);
        }
    }

    fn watch(&mut self) -> Result<(), String> {
        let mut c = Client::connect()?;
        let mut pointers = Vec::new();
        for m in self.all {
            pointers.push((m, c.pointer(&m.name, true)?));
        }
        // Its pictures are made for the output with the biggest pixels.
        let dense = self.all.iter().map(|m| m.scale).fold(1.0, f64::max).ceil();
        while !self.stopped() {
            for (_, p) in &mut pointers {
                let Some(stream) = &mut p.pictures else { continue };
                let Some(f) = c.take(stream)? else { continue };
                let (w, h, picture) = (f.w as usize, f.h as usize, f.picture());
                let s = c.whereabouts(p);
                if !s.over {
                    continue;
                }
                if picture.rgba.iter().all(|v| *v == 0) {
                    self.left = Some((now(), TRIES, Instant::now()));
                    continue;
                }
                self.left = None;
                let px = shape::grid(&picture.rgba, w, h);
                let wide = if w as f64 / dense >= 16.0 { w as f64 / dense } else { w as f64 };
                let point = |v: i32| f64::from(v) / wide;
                let v = json!({"t": now(), "hx": point(s.hot.0), "hy": point(s.hot.1), "px": px});
                self.tell(px, v);
            }
            if let Some((t, tries, _)) = self.left.filter(|(.., at)| Instant::now() >= *at) {
                self.left = Some((t, tries - 1, Instant::now() + APART)).filter(|_| tries > 1);
                if let Some((m, p)) = pointers.iter().find(|(_, p)| c.whereabouts(p).over) {
                    let found = look(&mut c, m, p, dense, &self.theme);
                    self.found(&m.name, t, found);
                }
            }
            let most = Duration::from_millis(100);
            let wait = self.left.map_or(most, |(.., at)| at.saturating_duration_since(Instant::now()).min(most));
            c.turn(-1, wait.max(Duration::from_millis(1)))?;
        }
        Ok(())
    }

    /// What was seen on the output `on` of the change of `t`.
    fn found(&mut self, on: &str, t: i64, found: Option<Painted>) {
        let video = self.video == Some(on);
        self.looked |= video && found.is_some();
        let name = match found {
            Some(Painted::Apart(name)) => {
                self.apart.insert(on.to_owned());
                name
            }
            Some(Painted::Baked(name)) => {
                if video && !self.apart.contains(on) {
                    self.seen.baked.store(true, Ordering::Relaxed);
                }
                name
            }
            // Hidden, but only where it would be seen.
            _ if self.left.is_none() && self.apart.contains(on) => return self.tell("none".into(), json!({"t": t})),
            _ => return,
        };
        self.left = None;
        self.tell(name.into(), json!({"t": t, "nombre": name}));
    }
}

/// The box of the pointer on the screen, twice.
fn look(c: &mut Client, m: &Monitor, p: &Pointer, dense: f64, theme: &Theme) -> Option<Painted> {
    let (w, h) = c.pointer_size(p);
    let (w, h) = ((f64::from(w) / dense).round() as i32, (f64::from(h) / dense).round() as i32);
    if w < 4 || h < 4 {
        return None;
    }
    let s: Where = c.whereabouts(p);
    let (x, y) = (s.at.0 - s.hot.0, s.at.1 - s.hot.1);
    // Some air: Hyprland gives what falls inside of the output.
    let r = Rect { x: x.max(0), y: y.max(0), w, h };
    if x < 0 || y < 0 || f64::from(x + w) > m.at[2] || f64::from(y + h) > m.at[3] {
        return None;
    }
    let mut lights = |cursor| c.piece(&m.name, r, cursor).ok().map(|p| shape::lights(&p.rgba, p.w as usize, p.h as usize));
    let (bare, with) = (lights(false)?, lights(true)?);
    let hot = (s.hot.0 as f32 / w as f32, s.hot.1 as f32 / h as f32);
    Some(theme.painted(hot, &bare, &with))
}

/// What came whole; the rest waits in `buf`.
fn lines(from: &mut File, buf: &mut Vec<u8>) -> Result<Vec<String>, String> {
    let mut chunk = [0; 4096];
    loop {
        match from.read(&mut chunk) {
            Ok(0) => return Err("the pipe is closed".into()),
            Ok(n) => buf.extend_from_slice(&chunk[..n]),
            Err(e) if e.kind() == ErrorKind::WouldBlock => break,
            Err(e) if e.kind() == ErrorKind::Interrupted => {}
            Err(e) => return Err(e.to_string()),
        }
    }
    let end = buf.iter().rposition(|c| *c == b'\n').map_or(0, |i| i + 1);
    let whole: Vec<u8> = buf.drain(..end).collect();
    Ok(String::from_utf8_lossy(&whole).lines().map(str::to_owned).collect())
}

// ------------------------------------------------------------- what is typed

/// The keys: Hyprland gives their number, and here they get their name.
#[derive(Default)]
struct Typed {
    mode: Mode,
    /// Hyprland is telling them.
    armed: bool,
    board: Option<Board>,
    /// The ones that came since the last look: not yet known if they stay.
    fresh: Vec<Value>,
    /// The ones that do, unless they turn out to be a shortcut of ours: that
    /// is said right after its key.
    held: Vec<Value>,
}

fn locked() -> bool {
    // Not knowing is not a reason to write them down.
    hyprland::query::<Value>("locked").map_or(true, |v| v["locked"] != false)
}

impl Typed {
    fn mode(&mut self, name: &str, id: u64) -> Result<(), String> {
        self.mode = Mode::parse(name);
        self.board = (self.mode != Mode::Off).then(Board::now).flatten();
        self.arm(id)
    }

    /// Hyprland tells them only if they are wanted and nobody is at the lock.
    fn arm(&mut self, id: u64) -> Result<(), String> {
        self.armed = self.mode != Mode::Off && self.board.is_some() && !locked();
        let mode = if self.armed { self.mode } else { Mode::Off };
        hyprland::command(&format!("eval if nosbar_rec and nosbar_rec.id == {id} then nosbar_rec.keys({:?}) end", mode.name()))
    }

    /// It was locked, and it isn't any more.
    fn unlocked(&mut self, id: u64) -> Result<(), String> {
        if self.mode != Mode::Off && self.armed == locked() { self.arm(id) } else { Ok(()) }
    }

    fn add<'a>(&mut self, words: impl Iterator<Item = &'a str>) {
        let n: Vec<u32> = words.filter_map(|w| w.parse().ok()).collect();
        let ([code, mods, state], Some(board), true) = (&n[..], &mut self.board, self.armed) else { return };
        // The other end says it too.
        if self.mode == Mode::Shortcuts && mods & (4 | 8 | 64) == 0 && !ALONE.contains(code) {
            return;
        }
        self.fresh.extend(board.press(*code, *mods, *state == 2, self.mode));
    }

    /// The last one was a shortcut of the recorder.
    fn own(&mut self) {
        if self.fresh.pop().is_none() {
            self.held.pop();
        }
    }

    fn waits(&self) -> bool {
        !(self.fresh.is_empty() && self.held.is_empty())
    }

    /// They stay if the session isn't locked now, after they came. `out` gets
    /// the ones of a while ago, or `all`.
    fn settle(&mut self, out: &mut Vec<Value>, all: bool) {
        if !self.fresh.is_empty() {
            let many = self.fresh.len() > TOO_MANY;
            let mut came = std::mem::take(&mut self.fresh);
            if locked() {
                // `unlocked` listens again when it is over.
                self.armed = false;
            } else if !many {
                self.held.append(&mut came);
            }
        }
        let old = |v: &Value| all || v[0].as_i64().is_none_or(|t| now() - t > OWN);
        let n = self.held.iter().take_while(|v| old(v)).count();
        out.extend(self.held.drain(..n));
    }
}

/// The keyboard, to know what each key writes.
struct Board {
    keymap: xkb::Keymap,
    layout: u32,
    caps: bool,
    num: bool,
    compose: Compose,
}

impl Board {
    fn now() -> Option<Self> {
        Self::of(&hyprland::query::<Value>("devices").ok()?)
    }

    fn of(devices: &Value) -> Option<Self> {
        let all = devices["keyboards"].as_array()?;
        let k = all.iter().find(|k| k["main"] == true).or(all.first())?;
        let s = |n: &str| k[n].as_str().unwrap_or_default().to_owned();
        let ctx = xkb::Context::new(xkb::CONTEXT_NO_FLAGS);
        let (rules, model, layout, variant, options) = (s("rules"), s("model"), s("layout"), s("variant"), s("options"));
        let options = Some(options).filter(|o| !o.is_empty());
        let keymap = xkb::Keymap::new_from_names(&ctx, &rules, &model, &layout, &variant, options, xkb::KEYMAP_COMPILE_NO_FLAGS)?;
        Some(Self { keymap, layout: k["active_layout_index"].as_u64().unwrap_or(0) as u32, caps: k["capsLock"] == true, num: k["numLock"] == true, compose: Compose::ui() })
    }

    /// As the extension of GNOME tells it: `[t, keysym, letter, modifiers,
    /// repeated]`, or `[t, text]` for what somebody writes.
    fn press(&mut self, code: u32, mods: u32, repeated: bool, mode: Mode) -> Option<Value> {
        let mut state = xkb::State::new(&self.keymap);
        let bit = |name: &str| match self.keymap.mod_get_index(name) {
            xkb::MOD_INVALID => 0,
            i => 1u32 << i,
        };
        let down = [(1, "Shift"), (128, "Mod5")].iter().filter(|(m, _)| mods & m != 0).fold(0, |all, (_, n)| all | bit(n));
        let locks = [(self.caps, "Lock"), (self.num, "Mod2")].iter().filter(|(on, _)| *on).fold(0, |all, (_, n)| all | bit(n));
        state.update_mask(down, 0, locks, 0, 0, self.layout);
        let key = xkb::Keycode::new(code);
        let sym = state.key_get_one_sym(key).raw();
        // Alone they are nothing, but for Super.
        let modifies = (0xffe1..=0xffee).contains(&sym) || (0xfe01..=0xfe13).contains(&sym) || matches!(sym, 0xff7e | 0xff7f);
        if sym == 0 || modifies && !is_alone(sym) {
            match sym {
                0xffe5 => self.caps = !self.caps,
                0xff7f => self.num = !self.num,
                _ => {}
            }
            return None;
        }
        let letter = state.key_get_utf32(key);
        let writes = letter >= 0x20 && letter != 0x7f;
        let t = now();
        if mods & (4 | 8 | 64) != 0 || is_alone(sym) {
            self.compose.reset();
            // On GNOME it is told before it is down itself.
            let mods = if matches!(sym, 0xffeb | 0xffec) { mods & !64 } else { mods };
            return Some(json!([t, sym, letter, mods & 0xff, repeated]));
        }
        if mode != Mode::All || (!writes && !(0xfe50..=0xfe93).contains(&sym)) {
            return None;
        }
        let mut buf = [0; 64];
        let text = match self.compose.feed(sym, &mut buf) {
            Step::Pass => char::from_u32(letter).filter(|_| writes)?.to_string(),
            Step::Wait => return None,
            Step::Composed(n) => String::from_utf8_lossy(&buf[..n]).into_owned(),
        };
        Some(json!([t, text]))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn laptop() -> Vec<Monitor> {
        read_monitors(&json!([
            {"name": "eDP-1", "x": 0, "y": 0, "width": 2560, "height": 1600, "scale": 1.3333334, "transform": 0 },
            {"name": "HDMI-A-1", "x": 1920, "y": 0, "width": 3840, "height": 2160, "scale": 2.0, "transform": 1 },
        ]))
    }

    #[test]
    fn a_monitor_is_shared_whole_and_an_area_by_whole_pixels() {
        let m = laptop();
        assert_eq!((m[0].at, m[1].at), ([0.0, 0.0, 1920.0, 1200.0], [1920.0, 0.0, 1080.0, 1920.0]));
        assert_eq!(home(&m).map(|m| m.name.as_str()), Some("eDP-1"));
        assert_eq!(share(m[0].at, &m[0]), ("screen:eDP-1".into(), m[0].at));
        // At 4/3 a whole pixel is one of each three, and an even number of
        // them too.
        let (what, z) = share([100.0, 101.0, 640.0, 360.0], &m[0]);
        assert_eq!((what.as_str(), z), ("region:eDP-1@99,102,642,360", [99.0, 102.0, 642.0, 360.0]));
        for v in z {
            let p = v * 4.0 / 3.0;
            assert!((p - p.round()).abs() < 1e-6 && p.round() as i64 % 2 == 0, "{v}");
        }
        // Out of it there is nothing to record.
        let (what, z) = share([2900.0, 1800.0, 400.0, 400.0], &m[1]);
        assert_eq!((what.as_str(), z), ("region:HDMI-A-1@980,1800,100,120", [2900.0, 1800.0, 100.0, 120.0]));
    }

    #[test]
    fn a_pointer_in_the_picture_is_told_once() {
        let (all, seen) = (laptop(), Seen::default());
        let mut s = Shapes { all: &all, video: Some("eDP-1"), theme: Theme::load("no such theme"), seen: &seen, last: None, left: None, apart: HashSet::new(), looked: false };
        let baked = || seen.baked.load(Ordering::Relaxed);
        // On another output it says nothing of the video.
        s.found("HDMI-A-1", 1, Some(Painted::Baked("text")));
        assert!(!baked() && !s.looked);
        s.found("eDP-1", 2, Some(Painted::Apart("text")));
        s.found("eDP-1", 3, Some(Painted::Apart("grab")));
        // Not there: it is hidden, once there is no other try.
        s.left = Some((4, 1, Instant::now()));
        s.found("eDP-1", 4, Some(Painted::Nothing));
        s.left = None;
        s.found("eDP-1", 4, Some(Painted::Nothing));
        assert_eq!(*seen.shapes.lock().unwrap(), [json!({"t": 1, "nombre": "text"}), json!({"t": 3, "nombre": "grab"}), json!({"t": 4})]);
        // Seen apart once, something like it in the picture is something else.
        s.found("eDP-1", 5, Some(Painted::Baked("default")));
        assert!(!baked());
        s.apart.clear();
        s.found("eDP-1", 6, Some(Painted::Baked("text")));
        assert!(baked());
    }

    #[test]
    fn a_window_by_its_address() {
        let v = json!([{"address": "0x5593f5a749d0", "at": [23, 64], "size": [900, 500]}, {"address": "0x10", "at": [0, 0], "size": [0, 0]}]);
        assert_eq!(window(&v, 0x5593f5a749d0), Some([23.0, 64.0, 900.0, 500.0]));
        assert_eq!((window(&v, 0x10), window(&v, 1)), (None, None));
    }

    fn board(layout: &str) -> Board {
        Board::of(&json!({"keyboards": [{"main": false, "layout": "de"}, {"main": true, "layout": layout, "active_layout_index": 0}]})).unwrap()
    }

    #[test]
    fn keys_get_their_name() {
        use super::super::super::recorder::take::keys::{self, What};
        let mut b = board("us");
        let mut says = |code: u32, mods: u32, mode: Mode| {
            let list: Vec<Value> = b.press(code, mods, false, mode).into_iter().collect();
            keys::batch(&json!({"teclas": list}), mode).into_iter().next().map(|p| match p.what {
                What::Key { name, mods, .. } => format!("{mods}+{name}"),
                What::Text(t) => t,
            })
        };
        // Numbers of X: 33 is p, 38 a, 36 Enter, 37 Control.
        assert_eq!(says(33, 5, Mode::Shortcuts).as_deref(), Some("ctrl+shift+p"));
        assert_eq!(says(38, 64, Mode::Shortcuts).as_deref(), Some("super+a"));
        assert_eq!(says(37, 0, Mode::All), None);
        // What somebody writes, only with all of it.
        assert_eq!((says(38, 0, Mode::Shortcuts), says(38, 1, Mode::Shortcuts)), (None, None));
        assert_eq!((says(38, 0, Mode::All).as_deref(), says(38, 1, Mode::All).as_deref()), (Some("a"), Some("A")));
        // The ones that write nothing, in both; a key of the volume in none.
        for mode in [Mode::Shortcuts, Mode::All] {
            assert_eq!(says(36, 0, mode).as_deref(), Some("+enter"));
            assert_eq!((says(9, 0, mode).as_deref(), says(111, 0, mode).as_deref(), says(67, 1, mode).as_deref()), (Some("+esc"), Some("+up"), Some("shift+f1")));
            assert_eq!((says(133, 64, mode).as_deref(), says(123, 0, mode)), (Some("+super"), None));
        }
        // The keypad with numbers on it writes them.
        let mut b = Board::of(&json!({"keyboards": [{"main": true, "layout": "us", "numLock": true}]})).unwrap();
        assert_eq!((b.press(79, 0, false, Mode::Shortcuts), b.press(79, 0, false, Mode::All).map(|v| v[1].clone())), (None, Some(json!("7"))));
        // A dead key waits for its letter.
        let mut b = board("latam");
        assert_eq!(b.press(34, 0, false, Mode::All), None);
        assert_eq!(b.press(38, 0, false, Mode::All).map(|v| v[1].clone()), Some(json!("á")));
    }

    /// Nothing that writes stays in "shortcuts", whatever comes; the keypad
    /// neither, that writes numbers with the light of `NumLock` on.
    #[test]
    fn a_password_leaves_nothing_in_shortcuts() {
        let mut t = Typed { mode: Mode::Shortcuts, armed: true, board: Some(board("us")), fresh: Vec::new(), held: Vec::new() };
        for code in (10..=21).chain(24..=35).chain(38..=48).chain(49..=61).chain(79..=91) {
            assert!(!ALONE.contains(&code), "{code}");
            for mods in ["0", "1", "128"] {
                t.add([code.to_string().as_str(), mods, "1"].into_iter());
            }
        }
        assert!(t.fresh.is_empty());
        // Every one there is one that writes nothing.
        let mut b = board("us");
        assert!(ALONE.iter().all(|c| b.press(*c, 0, false, Mode::Shortcuts).is_none_or(|v| is_alone(v[1].as_u64().unwrap() as u32))));
        t.add(["54", "4", "1"].into_iter());
        assert_eq!(t.fresh.len(), 1);
        // Our own shortcut takes its key back, and a stopped one hears nothing.
        t.own();
        assert!(!t.waits());
        // Also when it was heard a bit before.
        t.held.push(json!([now(), 0x70, 112, 12, false]));
        t.own();
        assert!(!t.waits());
        t.armed = false;
        t.add(["54", "4", "1"].into_iter());
        assert!(!t.waits());
    }

    #[test]
    fn lines_come_whole() {
        let (mut r, mut w) = pipe().unwrap();
        let mut buf = Vec::new();
        w.write_all(b"b 272 1 5.00 6.00\nk 3").unwrap();
        assert_eq!(lines(&mut r, &mut buf).unwrap(), ["b 272 1 5.00 6.00"]);
        w.write_all(b"8 0 1\n").unwrap();
        assert_eq!(lines(&mut r, &mut buf).unwrap(), ["k 38 0 1"]);
        assert!(lines(&mut r, &mut buf).unwrap().is_empty() && buf.is_empty());
    }

    /// By hand, in a test session: what is said of the pointer.
    #[test]
    #[ignore]
    fn the_pointer_of_a_real_hyprland() {
        let mut c = Client::connect().unwrap();
        let out = std::env::var("SALIDA").unwrap_or_else(|_| "eDP-1".into());
        let mut p = c.pointer(&out, true).unwrap();
        let until = Instant::now() + Duration::from_secs(6);
        while Instant::now() < until {
            let got = c.take(p.pictures.as_mut().unwrap()).unwrap().map(|f| (f.w, f.h, f.picture()));
            if let Some((w, h, pic)) = got {
                let s = c.whereabouts(&p);
                let clear = pic.rgba.iter().all(|v| *v == 0);
                let r = super::super::cliente::Rect { x: s.at.0 - 32, y: s.at.1 - 32, w: 64, h: 64 };
                let t = Instant::now();
                let (a, b) = (c.piece(&out, r, false).unwrap(), c.piece(&out, r, true).unwrap());
                let diff = a.rgba.iter().zip(&b.rgba).filter(|(a, b)| a.abs_diff(**b) > 8).count();
                eprintln!("{w}x{h} {s:?} clear {clear} piece {}x{} differs {diff} in {:?}", a.w, a.h, t.elapsed());
                if let Ok(dir) = std::env::var("FOTOS") {
                    let name = format!("{dir}/p{}-{}-", s.at.0, s.at.1);
                    image::save_buffer(name.clone() + "a.png", &a.rgba, a.w, a.h, image::ColorType::Rgba8).unwrap();
                    image::save_buffer(name + "b.png", &b.rgba, b.w, b.h, image::ColorType::Rgba8).unwrap();
                }
            }
            c.turn(-1, Duration::from_millis(100)).unwrap();
        }
    }

    #[test]
    fn the_lua_can_be_quoted() {
        assert!(!LUA.contains("]=]"));
    }
}
