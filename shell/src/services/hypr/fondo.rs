//! How a new wallpaper comes in where nosbar draws the background itself
//! (`wallpaper_wl`): the same transitions, with the same settings, as the
//! GNOME extension's (`gnome/nosbar@nosfeik/modulos/fondo.js`).
//!
//! They are drawn by the GPU, in a process of their own that only lives while
//! one is on (`nosbar paint-wallpaper`, `stage`): painting 2560x1600 or a 4K
//! TV here would take a whole core and as much again in the compositor to
//! upload every frame, and the drivers that GL loads never leave a process.
//!
//! It works as a curtain. The still wallpaper stays where it is; the painter
//! puts a surface of its own over it, with the same picture, goes from it to
//! the new one and says so (`there`); then the still one changes underneath,
//! where nobody sees it, and the painter leaves. Whatever happens to the
//! painter, there is always a wallpaper behind it.
//!
//! The two talk through a socket, which is the painter's stdin: `Order`s with
//! the pictures as file descriptors go one way, words the other. When the
//! socket closes the painter ends.

use serde_json::{json, Value};
use std::io;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::os::unix::process::CommandExt;
use std::process::{ExitCode, Stdio};
use std::sync::Mutex;

use super::super::prefs::{self, Entrance};
use super::super::{hyprland, util, wallpaper};

mod gl;
mod shaders;
mod stage;

/// The painter's first argument; the second one is the first transition.
pub const PROCESS: &str = "paint-wallpaper";

/// How the next one comes in, as the last `fondo.entrada` said it. None: as
/// the settings had it at start.
static TOLD: Mutex<Option<Entrance>> = Mutex::new(None);

/// `fondo.poner {uri}` and `fondo.entrada {tipo, ms, lado, desde}`. There is
/// no topic `fondo`: here only the bar changes the wallpaper.
pub fn init() {
    super::serve("fondo.poner", |a| {
        let path = a["uri"].as_str().and_then(util::file_uri_to_path).ok_or("fondo.poner: uri")?;
        wallpaper::command(&["file", &path]).map(|()| Value::Null)
    });
    super::serve("fondo.entrada", |a| {
        let text = |k: &str| a[k].as_str().map(str::to_owned).ok_or(format!("fondo.entrada: {k}"));
        let ms = a["ms"].as_i64().ok_or("fondo.entrada: ms")?;
        *TOLD.lock().unwrap_or_else(|e| e.into_inner()) = Some(Entrance { kind: text("tipo")?, ms, side: text("lado")?, from: text("desde")? });
        Ok(Value::Null)
    });
    // Off this thread: it may have to look for one.
    let _ = std::thread::Builder::new().name("wall-first".into()).spawn(|| {
        no_animation();
        wallpaper::raise();
    });
}

pub fn entrance() -> Entrance {
    TOLD.lock().unwrap_or_else(|e| e.into_inner()).clone().unwrap_or_else(|| prefs::get().wall_entrance)
}

/// The painter's process.
pub fn main(args: &[String]) -> ExitCode {
    // Its file is `/proc/self/exe`: a name to tell it by.
    // SAFETY: a NUL-terminated name.
    unsafe { libc::prctl(libc::PR_SET_NAME, c"nosbar-wall".as_ptr() as libc::c_ulong, 0, 0, 0) };
    // SAFETY: stdin is the socket that `Painter::start` gave, and nobody
    // else's here.
    let sock = unsafe { OwnedFd::from_raw_fd(0) };
    match stage::run(args.first().map_or("", String::as_str), &sock) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("nosbar: wallpaper transition: {e}");
            ExitCode::FAILURE
        }
    }
}

// ---------------------------------------------------------------- what is asked

/// One change of wallpaper.
#[derive(Clone, Debug, PartialEq)]
pub struct Order {
    pub seq: u64,
    /// One of `shaders::KINDS`.
    pub kind: String,
    pub ms: u32,
    pub dir: (f32, f32),
    pub seed: f32,
    /// It shows what was there and waits to be told (`Painter::go`), for a moment.
    pub holds: bool,
    pub places: Vec<Place>,
}

/// A monitor that changes. With each go two pictures: what it shows now and
/// what it will.
#[derive(Clone, Debug, PartialEq)]
pub struct Place {
    pub output: String,
    /// The pictures', in pixels.
    pub size: (u32, u32),
    /// Where the circle opens, in logical pixels of the monitor (in another
    /// one, it falls outside). None: in the middle.
    pub centre: Option<(f32, f32)>,
}

impl Order {
    fn json(&self) -> Value {
        let places = self.places.iter().map(|p| json!({"output": p.output, "size": p.size, "centre": p.centre}));
        json!({"order": self.seq, "kind": self.kind, "ms": self.ms, "dir": self.dir, "seed": self.seed, "holds": self.holds, "places": places.collect::<Vec<_>>()})
    }

    fn parse(v: &Value) -> Option<Self> {
        let pair = |v: &Value| Some((v[0].as_f64()? as f32, v[1].as_f64()? as f32));
        let place = |v: &Value| {
            Some(Place {
                output: v["output"].as_str()?.to_owned(),
                size: (v["size"][0].as_u64()? as u32, v["size"][1].as_u64()? as u32),
                centre: pair(&v["centre"]),
            })
        };
        Some(Self {
            seq: v["order"].as_u64()?,
            kind: v["kind"].as_str()?.to_owned(),
            ms: v["ms"].as_u64()? as u32,
            dir: pair(&v["dir"])?,
            seed: v["seed"].as_f64()? as f32,
            holds: v["holds"].as_bool().unwrap_or(false),
            places: v["places"].as_array()?.iter().map(place).collect::<Option<_>>()?,
        })
    }
}

const SIDES: [(&str, (f32, f32)); 4] = [("right", (1.0, 0.0)), ("left", (-1.0, 0.0)), ("down", (0.0, 1.0)), ("up", (0.0, -1.0))];

/// Which one it is this time and where it goes: with `random` any but the
/// `last` one, to any side. None: it changes at once.
pub fn choose(e: &Entrance, last: Option<&str>, dice: u32) -> Option<(&'static str, (f32, f32))> {
    if e.kind == "random" {
        let others: Vec<_> = shaders::KINDS.iter().filter(|k| Some(k.name) != last).collect();
        let n = others.len();
        return Some((others[dice as usize % n].name, SIDES[dice as usize / n % 4].1));
    }
    let side = SIDES.iter().find(|s| s.0 == e.side).unwrap_or(&SIDES[0]).1;
    Some((shaders::kind(&e.kind)?.name, side))
}

/// How the transition `kind` goes in time, from 0 to 1: its share of it.
pub fn curve(kind: &str) -> fn(f64) -> f64 {
    match shaders::kind(kind).map_or(shaders::Curve::Sine, |k| k.curve) {
        shaders::Curve::Sine => |t| shaders::Curve::Sine.at(t),
        shaders::Curve::Smooth => |t| shaders::Curve::Smooth.at(t),
        shaders::Curve::Linear => |t| shaders::Curve::Linear.at(t),
    }
}

/// How opaque a fade is at `t` (0 to 1), of `u32::MAX`.
pub fn faded(t: f64) -> u32 {
    (shaders::Curve::Sine.at(t) * f64::from(u32::MAX)) as u32
}

/// What Hyprland says that matters here.
#[derive(Default, Debug)]
pub struct Desk {
    /// The pointer, in the layout.
    pointer: Option<(f64, f64)>,
    monitors: Vec<Value>,
    clients: Vec<Value>,
    still: bool,
}

impl Desk {
    /// Outside Hyprland there is nothing to ask: the circle opens in the
    /// middle.
    pub fn look() -> Self {
        if std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE").is_none() {
            return Self::default();
        }
        let list = |what| hyprland::query::<Vec<Value>>(what).unwrap_or_default();
        let at = hyprland::query::<Value>("cursorpos").unwrap_or_default();
        Self {
            pointer: at["x"].as_f64().zip(at["y"].as_f64()),
            monitors: list("monitors"),
            clients: list("clients"),
            still: hyprland::query::<Value>("getoption animations.enabled").is_ok_and(|v| off(&v)),
        }
    }

    /// The desktop moves nothing: neither does the wallpaper.
    pub fn still(&self) -> bool {
        self.still
    }

    fn monitor(&self, output: &str) -> Option<&Value> {
        self.monitors.iter().find(|m| m["name"] == output)
    }

    /// The pointer from the corner of that monitor.
    pub fn pointer_from(&self, output: &str) -> Option<(f32, f32)> {
        let (m, (x, y)) = (self.monitor(output)?, self.pointer?);
        Some(((x - m["x"].as_f64()?) as f32, (y - m["y"].as_f64()?) as f32))
    }

    /// Something in full screen hides it, and it would take frames from it.
    pub fn covered(&self, output: &str) -> bool {
        let Some(m) = self.monitor(output) else { return false };
        let shown = &m["activeWorkspace"]["name"];
        self.clients.iter().any(|c| c["fullscreen"] == 2 && c["workspace"]["name"] == *shown)
    }
}

/// An option that is not set, however this version writes it.
fn off(v: &Value) -> bool {
    v["bool"] == false || v["int"] == 0
}

/// Hyprland doesn't animate the wallpaper nor what covers it during a change:
/// the first one is there at once and the other adds nothing to what was
/// there. Lost when the configuration is read again, so it is said every time.
pub fn no_animation() {
    tell("hl.layer_rule({ name = \"nosbar-wallpaper\", match = { namespace = \"^nosbar-wallpaper\" }, no_anim = true })");
}

fn tell(lua: &str) {
    if std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE").is_none() {
        return;
    }
    if let Err(e) = hyprland::apply(lua) {
        eprintln!("nosbar: wallpaper: {e}");
    }
}

/// The colour of the wallpaper in the background of Hyprland itself, that is
/// seen while there is no bar. It is also left in `wallpaper-color`, for the
/// configuration to say it from the first frame.
pub fn behind([r, g, b]: [u8; 3]) {
    static LAST: Mutex<Option<String>> = Mutex::new(None);
    if std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE").is_none() {
        return;
    }
    let color = format!("rgb({r:02x}{g:02x}{b:02x})");
    tell(&format!("hl.config({{ misc = {{ background_color = \"{color}\" }} }})"));
    let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
    if last.as_ref() != Some(&color) {
        if let Err(e) = crate::settings::write_atomic(&util::cache_dir().join("wallpaper-color"), color.as_bytes()) {
            eprintln!("nosbar: wallpaper: {e}");
        }
        *last = Some(color);
    }
}

/// Of what covers the still wallpaper during a change.
pub const NAMESPACE: &str = "nosbar-wallpaper-change";

// ---------------------------------------------------------------- the painter

pub enum Said {
    /// It has shown its first frame of that order, and the time runs.
    Begins(u64),
    /// It got to the end of that order and covers everything with it.
    There(u64),
    /// It ended; `false`: it couldn't.
    Gone(bool),
}

/// The painter, from the bar. It leaves when this is dropped: by then what it
/// covers has to be the same.
pub struct Painter {
    sock: OwnedFd,
    /// A pidfd.
    process: Option<OwnedFd>,
}

impl Painter {
    /// `kind` is what it will draw first, that it can have ready meanwhile.
    /// `said` runs on a thread of its own.
    pub fn start(kind: &str, said: impl Fn(Said) + Send + 'static) -> Result<Self, String> {
        let (sock, theirs) = pair().map_err(|e| e.to_string())?;
        no_animation();
        // The binary that runs now, even if another one took its place.
        let mut painter = util::command("/proc/self/exe");
        painter.arg0("nosbar").args([PROCESS, kind]).stdin(Stdio::from(theirs)).stdout(Stdio::null());
        let mut child = painter.spawn().map_err(|e| format!("transition: {e}"))?;
        // SAFETY: a system call that returns a new descriptor or -1.
        let fd = unsafe { libc::syscall(libc::SYS_pidfd_open, child.id() as libc::pid_t, 0) } as RawFd;
        // SAFETY: new, and ours.
        let process = (fd >= 0).then(|| unsafe { OwnedFd::from_raw_fd(fd) });
        let ears = sock.try_clone().map_err(|e| e.to_string())?;
        let listen = move || {
            while let Ok(Some((words, _))) = receive(&ears) {
                if let Some(seq) = words["begins"].as_u64() {
                    said(Said::Begins(seq));
                }
                if let Some(seq) = words["there"].as_u64() {
                    said(Said::There(seq));
                }
            }
            said(Said::Gone(child.wait().is_ok_and(|s| s.success())));
        };
        std::thread::Builder::new().name("wall-change".into()).spawn(listen).map_err(|e| e.to_string())?;
        Ok(Self { sock, process })
    }

    /// `pictures`: two for each place, what it shows and what it will.
    pub fn play(&self, order: &Order, pictures: &[RawFd]) -> Result<(), String> {
        send(&self.sock, &order.json(), pictures).map_err(|e| format!("transition: {e}"))
    }

    /// What goes with that order is ready.
    pub fn go(&self, order: u64) -> Result<(), String> {
        send(&self.sock, &json!({"go": order}), &[]).map_err(|e| format!("transition: {e}"))
    }

    /// It doesn't answer.
    pub fn kill(&self) {
        if let Some(p) = &self.process {
            // SAFETY: a pidfd of ours: it can't be another process.
            unsafe { libc::syscall(libc::SYS_pidfd_send_signal, p.as_raw_fd(), libc::SIGKILL, std::ptr::null::<libc::siginfo_t>(), 0) };
        }
    }
}

impl Drop for Painter {
    fn drop(&mut self) {
        // The thread that listens has a copy of the socket: closing this one
        // would not be enough.
        // SAFETY: a socket of ours.
        unsafe { libc::shutdown(self.sock.as_raw_fd(), libc::SHUT_RDWR) };
    }
}

// ---------------------------------------------------------------- the socket

/// Whole messages, both ways.
fn pair() -> io::Result<(OwnedFd, OwnedFd)> {
    let mut fds = [0; 2];
    // SAFETY: room for the two that it returns.
    if unsafe { libc::socketpair(libc::AF_UNIX, libc::SOCK_SEQPACKET | libc::SOCK_CLOEXEC, 0, fds.as_mut_ptr()) } < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: new, and ours.
    Ok(unsafe { (OwnedFd::from_raw_fd(fds[0]), OwnedFd::from_raw_fd(fds[1])) })
}

/// As many as two pictures for each of 16 monitors.
const MOST: usize = 32;
/// Room for their control message, aligned like one.
type Control = [u64; 24];

fn send(sock: &OwnedFd, words: &Value, fds: &[RawFd]) -> io::Result<()> {
    if fds.len() > MOST {
        return Err(io::Error::other("too many pictures"));
    }
    let text = words.to_string();
    let mut part = libc::iovec { iov_base: text.as_ptr() as *mut _, iov_len: text.len() };
    let mut control: Control = [0; 24];
    let size = std::mem::size_of_val(fds) as u32;
    // SAFETY: every pointer lives through `sendmsg`; `control` has room for
    // `MOST` descriptors.
    let sent = unsafe {
        let mut m: libc::msghdr = std::mem::zeroed();
        (m.msg_iov, m.msg_iovlen) = (&mut part, 1);
        if !fds.is_empty() {
            m.msg_control = control.as_mut_ptr().cast();
            m.msg_controllen = libc::CMSG_SPACE(size) as _;
            let c = libc::CMSG_FIRSTHDR(&m);
            ((*c).cmsg_level, (*c).cmsg_type) = (libc::SOL_SOCKET, libc::SCM_RIGHTS);
            (*c).cmsg_len = libc::CMSG_LEN(size) as _;
            std::ptr::copy_nonoverlapping(fds.as_ptr(), libc::CMSG_DATA(c).cast(), fds.len());
        }
        libc::sendmsg(sock.as_raw_fd(), &m, libc::MSG_NOSIGNAL)
    };
    if sent < 0 { Err(io::Error::last_os_error()) } else { Ok(()) }
}

/// The next message and its descriptors; None: the other end closed.
fn receive(sock: &OwnedFd) -> io::Result<Option<(Value, Vec<OwnedFd>)>> {
    let mut text = vec![0u8; 16 << 10];
    let mut part = libc::iovec { iov_base: text.as_mut_ptr().cast(), iov_len: text.len() };
    let mut control: Control = [0; 24];
    let mut fds = Vec::new();
    // SAFETY: every pointer lives through `recvmsg`; the descriptors it gives
    // are new and ours.
    let got = unsafe {
        let mut m: libc::msghdr = std::mem::zeroed();
        (m.msg_iov, m.msg_iovlen) = (&mut part, 1);
        (m.msg_control, m.msg_controllen) = (control.as_mut_ptr().cast(), std::mem::size_of_val(&control) as _);
        let got = loop {
            let n = libc::recvmsg(sock.as_raw_fd(), &mut m, libc::MSG_CMSG_CLOEXEC);
            if n >= 0 || io::Error::last_os_error().kind() != io::ErrorKind::Interrupted {
                break n;
            }
        };
        if got < 0 {
            return Err(io::Error::last_os_error());
        }
        let mut c = libc::CMSG_FIRSTHDR(&m);
        while !c.is_null() {
            if ((*c).cmsg_level, (*c).cmsg_type) == (libc::SOL_SOCKET, libc::SCM_RIGHTS) {
                let n = ((*c).cmsg_len as usize - libc::CMSG_LEN(0) as usize) / size_of::<RawFd>();
                let first: *const RawFd = libc::CMSG_DATA(c).cast();
                fds.extend((0..n).map(|i| OwnedFd::from_raw_fd(first.add(i).read_unaligned())));
            }
            c = libc::CMSG_NXTHDR(&m, c);
        }
        got as usize
    };
    if got == 0 {
        return Ok(None);
    }
    Ok(Some((serde_json::from_slice(&text[..got])?, fds)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn order() -> Order {
        Order {
            seq: 7,
            kind: "circle".into(),
            ms: 900,
            dir: (0.0, -1.0),
            seed: 0.25,
            holds: true,
            places: vec![
                Place { output: "eDP-1".into(), size: (2560, 1600), centre: Some((-12.5, 300.0)) },
                Place { output: "HDMI-A-1".into(), size: (3840, 2160), centre: None },
            ],
        }
    }

    #[test]
    fn an_order_and_its_pictures_get_there() {
        let (a, b) = pair().unwrap();
        let mut pictures = Vec::new();
        for i in 0..4u8 {
            pictures.push(crate::services::wl::memfd(&[i; 3]).unwrap());
        }
        let fds: Vec<RawFd> = pictures.iter().map(|f| f.as_raw_fd()).collect();
        send(&a, &order().json(), &fds).unwrap();
        send(&a, &json!({"there": 7}), &[]).unwrap();
        let (words, got) = receive(&b).unwrap().unwrap();
        assert_eq!(Order::parse(&words), Some(order()));
        for (i, fd) in got.into_iter().enumerate() {
            use std::os::unix::fs::FileExt;
            let mut bytes = [9; 3];
            std::fs::File::from(fd).read_exact_at(&mut bytes, 0).unwrap();
            assert_eq!(bytes, [i as u8; 3]);
        }
        let (words, got) = receive(&b).unwrap().unwrap();
        assert!(words["there"] == 7 && got.is_empty() && Order::parse(&words).is_none());
        drop(a);
        assert!(receive(&b).unwrap().is_none(), "the other end closed");
        assert!(send(&b, &json!({}), &[0; MOST + 1]).is_err());
    }

    #[test]
    fn there_is_room_for_every_picture() {
        // SAFETY: only a size.
        let need = unsafe { libc::CMSG_SPACE((MOST * size_of::<RawFd>()) as u32) } as usize;
        assert!(need <= size_of::<Control>(), "{need}");
    }

    #[test]
    fn random_is_any_of_them_but_the_last() {
        let e = |kind: &str, side: &str| Entrance { kind: kind.into(), ms: 900, side: side.into(), from: "pointer".into() };
        assert_eq!(choose(&e("wipe", "up"), None, 5), Some(("wipe", (0.0, -1.0))));
        assert_eq!(choose(&e("fade", "?"), Some("fade"), 5), Some(("fade", (1.0, 0.0))));
        assert_eq!(choose(&e("none", "up"), None, 5), None);
        let all: Vec<_> = (0..32).map(|d| choose(&e("random", "up"), Some("wave"), d).unwrap()).collect();
        assert!(all.iter().all(|k| k.0 != "wave"));
        assert!(shaders::KINDS.iter().filter(|k| k.name != "wave").all(|k| SIDES.iter().all(|s| all.contains(&(k.name, s.1)))));
    }

    #[test]
    fn the_circle_opens_under_the_pointer_of_each_monitor() {
        let desk = Desk {
            pointer: Some((2000.0, 100.0)),
            monitors: vec![
                json!({"name": "eDP-1", "x": 0, "y": 0, "activeWorkspace": {"name": "1"}}),
                json!({"name": "HDMI-A-1", "x": 1920, "y": -50, "activeWorkspace": {"name": "6"}}),
            ],
            clients: vec![
                json!({"fullscreen": 1, "workspace": {"name": "1"}}),
                json!({"fullscreen": 2, "workspace": {"name": "2"}}),
                json!({"fullscreen": 2, "workspace": {"name": "6"}}),
            ],
            still: false,
        };
        assert_eq!(desk.pointer_from("eDP-1"), Some((2000.0, 100.0)));
        assert_eq!(desk.pointer_from("HDMI-A-1"), Some((80.0, 150.0)));
        assert_eq!(desk.pointer_from("DP-1"), None);
        // Maximized, or in another workspace, it is still seen.
        assert!(!desk.covered("eDP-1") && desk.covered("HDMI-A-1") && !desk.covered("DP-1"));
        assert!(!Desk::default().still() && Desk::default().pointer_from("eDP-1").is_none());
    }
}
