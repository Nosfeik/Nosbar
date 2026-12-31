//! Who is using the microphone, the camera or the screen, and if something
//! is in full screen where the notices come out.
//!
//! PipeWire knows the first three (`graph`, read from `pw-dump --monitor`:
//! it writes when something changes and sleeps the rest): who has a stream
//! that takes from a microphone, from a camera or from the screen the portal
//! gives. A browser opens the camera without PipeWire: `cameras` sees that.
//! A program that takes the screen without the portal is only told by
//! Hyprland (`screencastv2`), without its name, and so are a picture of the
//! screen and our own looks at it (`cliente::ours`): neither counts.
//!
//! Methods: `privacidad.ver` goes to the window of who shares the screen,
//! `privacidad.parar` ends what the portal is sharing. Topics: `privacidad
//! {micro, camara, pantalla, graba, completa, quien {camara, pantalla}}`.

use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::process::Stdio;
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::{Mutex, OnceLock};
use std::thread;
use std::time::{Duration, Instant};

use super::super::screenshot::record;
use super::super::{hyprland, outputs, util};
use super::{avisos, cliente};

mod cameras;
mod graph;

use graph::{Graph, Mute, User};

pub fn init() {
    super::serve("privacidad.ver", |_| to_sharer().map(|()| Value::Null));
    super::serve("privacidad.parar", |_| stop().map(|n| json!(n)));
    let (tx, rx) = channel();
    let _ = NEWS.set(Mutex::new(tx.clone()));
    let named = |name: &str| thread::Builder::new().name(name.into());
    let _ = named("privacy").spawn(move || follow(rx));
    let _ = named("pipewire").spawn(move || pipewire(tx));
    let _ = named("cameras").spawn(cameras::watch);
}

enum News {
    /// What changed in PipeWire. None: it is gone, with all it had.
    Graph(Option<Vec<Value>>),
    Cast(bool, String),
    CastsGone,
    /// Windows and workspaces moved.
    Moved,
    /// Who has a camera open, without PipeWire.
    Cameras(Vec<u32>),
}

static NEWS: OnceLock<Mutex<Sender<News>>> = OnceLock::new();

fn tell(news: News) {
    if let Some(tx) = NEWS.get() {
        let _ = tx.lock().unwrap_or_else(|e| e.into_inner()).send(news);
    }
}

/// `screencastv2>>1,monitor,eDP-1`.
pub(super) fn cast(data: &str) {
    let mut words = data.splitn(3, ',');
    if let (Some(on), Some(kind)) = (words.next(), words.next()) {
        // (Not what it is called: a window changes its title meanwhile.)
        tell(News::Cast(on == "1", kind.to_owned()));
    }
}
pub(super) fn forget_casts() {
    tell(News::CastsGone);
}
pub(super) fn moved() {
    tell(News::Moved);
}

/// PipeWire's objects, as they change. It comes back if PipeWire does.
fn pipewire(tx: Sender<News>) {
    use std::os::unix::process::CommandExt;
    loop {
        let mut c = util::command("pw-dump");
        c.args(["--monitor", "--no-colors"]).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null());
        // SAFETY: prctl is async-signal-safe. It goes with this thread.
        unsafe {
            c.pre_exec(|| {
                libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGTERM);
                Ok(())
            });
        }
        match c.spawn() {
            Ok(mut child) => {
                if let Some(out) = child.stdout.take() {
                    let reader = std::io::BufReader::with_capacity(1 << 16, out);
                    let lists = serde_json::Deserializer::from_reader(reader).into_iter::<Vec<Value>>();
                    for list in lists.map_while(Result::ok) {
                        if tx.send(News::Graph(Some(list))).is_err() {
                            break;
                        }
                    }
                }
                let _ = child.kill();
                let _ = child.wait();
            }
            Err(e) => {
                eprintln!("nosbar: privacy: {}", util::unable("pw-dump", &e));
                return;
            }
        }
        let _ = tx.send(News::Graph(None));
        thread::sleep(Duration::from_secs(5));
    }
}

// ---------------------------------------------------------------- what Hyprland says

/// What it says of each kind (monitor, window, …), ours apart, and since
/// when the screen has been looked at.
#[derive(Default)]
struct Casts {
    ours: BTreeMap<String, u32>,
    others: BTreeMap<String, u32>,
    /// How long it was looked at before `since`, all of the times together.
    before: Duration,
    since: Option<Instant>,
    ended: Option<Instant>,
}

impl Casts {
    /// A picture of the screen lasts half a second here, whoever takes it.
    const LOOK: Duration = Duration::from_millis(1600);
    /// And who takes a video of a screen where nothing moves stops for a
    /// while.
    const PAUSE: Duration = Duration::from_secs(3);

    fn say(&mut self, on: bool, kind: &str, ours: bool, now: Instant) {
        if on {
            if ours {
                *self.ours.entry(kind.into()).or_default() += 1;
                return;
            }
            if self.count() == 0 {
                if self.ended.is_none_or(|t| now - t > Self::PAUSE) {
                    self.before = Duration::ZERO;
                }
                self.since = Some(now);
            }
            *self.others.entry(kind.into()).or_default() += 1;
            return;
        }
        // Ours are the short ones.
        let mut less = |which: fn(&mut Self) -> &mut BTreeMap<String, u32>| which(self).get_mut(kind).filter(|n| **n > 0).map(|n| *n -= 1).is_some();
        if !less(|c| &mut c.ours) && less(|c| &mut c.others) && self.count() == 0 {
            self.before += self.since.take().map_or(Duration::ZERO, |t| now - t);
            self.ended = Some(now);
        }
    }

    /// The portal says who it is for: these were its own, and end with it.
    fn known(&mut self) {
        (self.others, self.before, self.since, self.ended) = Default::default();
    }

    fn count(&self) -> u32 {
        self.others.values().sum()
    }

    /// Somebody takes a video of the screen, and when to ask again.
    fn shared(&self, now: Instant) -> (bool, Option<Duration>) {
        let looked = self.before + self.since.map_or(Duration::ZERO, |t| now - t);
        if self.count() > 0 {
            let left = Self::LOOK.saturating_sub(looked);
            return (left.is_zero(), Some(left).filter(|l| !l.is_zero()));
        }
        match self.ended.map(|t| Self::PAUSE.saturating_sub(now - t)) {
            Some(left) if looked >= Self::LOOK && !left.is_zero() => (true, Some(left)),
            _ => (false, None),
        }
    }
}

// ---------------------------------------------------------------- the topic

/// A camera or a microphone that comes and goes in a moment (an app that
/// looks at what there is) says nothing.
const SETTLE: Duration = Duration::from_millis(120);

/// Who sees the screen now: what `privacidad.ver` goes to.
static SHARERS: Mutex<Vec<User>> = Mutex::new(Vec::new());

fn follow(rx: Receiver<News>) {
    let (mut graph, mut casts, mut open) = (Graph::default(), Casts::default(), Vec::new());
    let mut full = false;
    let mut said = Value::Null;
    let mut muted: Option<Mute> = None;
    let mut wait = None;
    loop {
        let first = match wait {
            Some(t) => rx.recv_timeout(t),
            None => rx.recv().map_err(|_| RecvTimeoutError::Disconnected),
        };
        let mut look = false;
        let mut take = |news: News| match news {
            News::Graph(Some(list)) => graph.take(&list),
            News::Graph(None) => (graph, muted) = (Graph::default(), None),
            News::Cast(on, kind) => casts.say(on, &kind, cliente::ours(), Instant::now()),
            News::CastsGone => casts = Casts::default(),
            News::Moved => look = true,
            News::Cameras(who) => open = who,
        };
        match first {
            Ok(news) => {
                take(news);
                // They come in bunches.
                let until = Instant::now() + SETTLE;
                while let Ok(news) = rx.recv_timeout(until.saturating_duration_since(Instant::now())) {
                    take(news);
                }
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }
        if look {
            full = fullscreen().unwrap_or(false);
        }
        mic_osd(&mut muted, graph.mute());
        let seen = graph.of_screens();
        if !seen.is_empty() {
            casts.known();
        }
        let shared;
        (shared, wait) = casts.shared(Instant::now());
        let topic = topic(&graph, seen, &open, shared, full);
        if topic != said {
            super::publish("privacidad", topic.clone());
            said = topic;
        }
    }
}

fn topic(graph: &Graph, seen: Vec<User>, cameras: &[u32], shared: bool, full: bool) -> Value {
    let me = std::process::id();
    let not_us = |u: &User| u.pid == 0 || !avisos::family(u.pid).contains(&me);
    let mics = names(&graph.of_microphones());
    let mut watching = graph.of_cameras();
    // PipeWire's own hold on a camera is told by who it gives it to.
    watching.extend(cameras.iter().map(|pid| User::of_process(*pid)));
    // (Our own recorder has a pill of its own.)
    let (recorders, sharers): (Vec<User>, Vec<User>) = seen.into_iter().filter(not_us).partition(User::records);
    let topic = json!({
        "micro": if mics.is_empty() { Value::Null } else { json!(mics) },
        "camara": !watching.is_empty(),
        "pantalla": !sharers.is_empty() || shared,
        "graba": !recorders.is_empty(),
        "completa": full,
        "quien": {"camara": names(&watching), "pantalla": names(if sharers.is_empty() { &recorders } else { &sharers })},
    });
    *SHARERS.lock().unwrap_or_else(|e| e.into_inner()) = if sharers.is_empty() { recorders } else { sharers };
    topic
}

/// Each app once, five at most, as GNOME's.
fn names(users: &[User]) -> Vec<String> {
    let mut all: Vec<String> = Vec::new();
    for name in users.iter().map(User::name).filter(|n| !n.is_empty()) {
        if !all.contains(&name) {
            all.push(name);
        }
    }
    all.truncate(5);
    all
}

/// The microphone was silenced or sounds again: its key says it nowhere else
/// (the one of the volume does, in pulse.rs).
fn mic_osd(before: &mut Option<Mute>, now: Option<Mute>) {
    let same = |a: &Mute, b: &Mute| a.node == b.node && a.on != b.on;
    if let (Some(a), Some(b)) = (before.as_ref(), now.as_ref()) {
        if same(a, b) {
            let icon = if b.on { "microphone-sensitivity-muted-symbolic" } else { "microphone-sensitivity-high-symbolic" };
            super::publish("osd", json!({"icono": icon, "nivel": b.level}));
        }
    }
    *before = now;
}

/// There is a window in full screen on the monitor the notices come out of.
fn fullscreen() -> Result<bool, String> {
    let monitors: Vec<Value> = hyprland::query("monitors")?;
    // They come out where the user is working (`App::opens_on`).
    let wanted = hyprland::focused_monitor();
    let clients: Vec<Value> = hyprland::query("clients")?;
    Ok(full_on(&monitors, &clients, wanted.as_deref()))
}

/// Without that monitor, the panel or the first.
fn full_on(monitors: &[Value], clients: &[Value], wanted: Option<&str>) -> bool {
    let name = |m: &Value| m["name"].as_str().unwrap_or("").to_owned();
    let its = monitors
        .iter()
        .find(|m| wanted == Some(&name(m)))
        .or_else(|| monitors.iter().find(|m| outputs::is_internal(&name(m))))
        .or_else(|| monitors.iter().min_by_key(|m| m["id"].as_i64()));
    let Some(space) = its.map(|m| &m["activeWorkspace"]["name"]).filter(|w| w.is_string()) else { return false };
    // 1 is only maximized: the bar is still there.
    clients.iter().any(|c| c["workspace"]["name"] == *space && c["mapped"] != false && c["fullscreen"].as_u64().is_some_and(|f| f & 2 != 0))
}

// ---------------------------------------------------------------- the pill's click

fn to_sharer() -> Result<(), String> {
    let who = SHARERS.lock().unwrap_or_else(|e| e.into_inner()).clone();
    let window = who.iter().find_map(|u| avisos::window_above(u.pid).or_else(|| avisos::window_of(0, &[&u.app_id, &u.binary, &u.name()])));
    avisos::go_to(window.ok_or("nobody with a window shares the screen")?);
    Ok(())
}

/// End what the portal shares, but for our own recording. How many.
///
/// The portal of Hyprland has an object for each session and ends it when it
/// is told to; whoever was sharing hears that it is over.
fn stop() -> Result<usize, String> {
    const NAME: &str = "org.freedesktop.impl.portal.desktop.hyprland";
    const ROOT: &str = "/org/freedesktop/portal/desktop/session";
    let fail = |e: zbus::Error| format!("portal: {e}");
    let bus = zbus::blocking::Connection::session().map_err(fail)?;
    let dbus = zbus::blocking::fdo::DBusProxy::new(&bus).map_err(|e| fail(e.into()))?;
    let children = |path: &str| -> Vec<String> {
        let xml = zbus::blocking::Proxy::new(&bus, NAME, path, "org.freedesktop.DBus.Introspectable").and_then(|p| p.call::<_, _, String>("Introspect", &()));
        nodes(&xml.unwrap_or_default())
    };
    let me = std::process::id();
    let mut ended = 0;
    for who in children(ROOT) {
        // `1_42`: the app that asked, `:1.42` on the bus.
        let owner = format!(":{}", who.replacen('_', ".", 1));
        let pid = owner.as_str().try_into().ok().and_then(|n| dbus.get_connection_unix_process_id(n).ok());
        if pid.is_some_and(|p| avisos::family(p).contains(&me)) {
            continue;
        }
        for session in children(&format!("{ROOT}/{who}")) {
            let path = format!("{ROOT}/{who}/{session}");
            let r = zbus::blocking::Proxy::new(&bus, NAME, path.as_str(), "org.freedesktop.impl.portal.Session").and_then(|p| p.call::<_, _, ()>("Close", &()));
            match r {
                Ok(()) => ended += 1,
                Err(e) => eprintln!("nosbar: portal: {e}"),
            }
        }
    }
    Ok(ended)
}

/// `<node name="x"/>` right under the root of an introspection.
fn nodes(xml: &str) -> Vec<String> {
    xml.split("<node name=\"").skip(1).filter_map(|s| s.split('"').next()).filter(|n| !n.is_empty() && !n.contains('/')).map(str::to_owned).collect()
}

/// Known by its program: it takes a video to keep, nobody is looking.
const RECORDERS: [&str; 6] = [record::PROGRAM, "gpu-screen-recorder-gtk", "gpu-screen-recorder-ui", "wf-recorder", "wl-screenrec", "kooha"];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picture_is_not_a_video_and_ours_do_not_count() {
        let t0 = Instant::now();
        let at = |ms: u64| t0 + Duration::from_millis(ms);
        let mut c = Casts::default();
        // One picture, and another one a second later.
        for start in [0, 1000] {
            c.say(true, "monitor", false, at(start));
            assert!(!c.shared(at(start + 100)).0);
            c.say(false, "monitor", false, at(start + 500));
        }
        assert_eq!(c.shared(at(1600)), (false, None));
        // A video: once it has lasted, and a while after its last frame.
        c.say(true, "monitor", false, at(9000));
        assert_eq!(c.shared(at(9600)), (false, Some(Duration::from_millis(1000))));
        assert_eq!(c.shared(at(10_600)), (true, None));
        c.say(false, "monitor", false, at(12_000));
        assert_eq!(c.shared(at(13_000)), (true, Some(Duration::from_secs(2))));
        // Something moved again: it is the same video.
        c.say(true, "monitor", false, at(14_000));
        assert!(c.shared(at(14_010)).0);
        // Ours come and go in the middle.
        c.say(true, "monitor", true, at(14_100));
        c.say(false, "monitor", false, at(14_700));
        assert_eq!((c.count(), c.shared(at(14_800)).0), (1, true));
        c.say(false, "monitor", false, at(15_000));
        assert_eq!(c.shared(at(18_100)), (false, None));
        // Only ours, for as long as they want; and an end nobody began.
        c.say(true, "workspace", true, at(20_000));
        assert_eq!(c.shared(at(29_000)), (false, None));
        c.say(false, "region", false, at(29_100));
        assert_eq!(c.count(), 0);
        // What the portal explains ends with it, at once.
        c.say(true, "monitor", false, at(30_000));
        assert!(c.shared(at(32_000)).0);
        c.known();
        assert_eq!(c.shared(at(32_000)), (false, None));
        c.say(false, "monitor", false, at(32_500));
        assert_eq!((c.count(), c.shared(at(32_600))), (0, (false, None)));
    }

    /// Against the Hyprland around it (scripts/dev/hypr/sesion, with nobody
    /// else looking at the screen), by hand: `OTRO="program that takes a video
    /// of it" nosbar-HASH --ignored --nocapture ours_do_not`.
    #[test]
    #[ignore]
    fn ours_do_not_light_the_pill_of_a_real_hyprland() {
        let shared = || crate::services::gnome::last("privacidad").is_some_and(|v| v["pantalla"] == true);
        let events = std::sync::Arc::new(std::sync::atomic::AtomicU32::new(0));
        init();
        avisos::init();
        thread::sleep(Duration::from_secs(1));
        // The event does come: it is told apart, not missed.
        let heard = events.clone();
        let dir = std::path::PathBuf::from(std::env::var_os("XDG_RUNTIME_DIR").unwrap()).join("hypr").join(std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE").unwrap());
        thread::spawn(move || {
            use std::io::BufRead;
            let s = std::os::unix::net::UnixStream::connect(dir.join(".socket2.sock")).unwrap();
            for line in std::io::BufReader::new(s).lines().map_while(Result::ok).filter(|l| l.starts_with("screencastv2>>1")) {
                eprintln!("{line}");
                heard.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            }
        });
        let mut c = cliente::Client::connect().unwrap();
        let space = c.workspaces().next().unwrap().to_owned();
        let mut s = c.open(&cliente::Source::Desktop(space), false).unwrap();
        let (mut frames, until) = (0, Instant::now() + Duration::from_secs(5));
        while Instant::now() < until {
            frames += u32::from(c.take(&mut s).unwrap().is_some());
            c.turn(-1, Duration::from_millis(50)).unwrap();
            assert!(!shared());
        }
        c.close(s);
        thread::sleep(Duration::from_secs(2));
        let ours = events.load(std::sync::atomic::Ordering::Relaxed);
        eprintln!("ours: {frames} pictures, {ours} events");
        assert!(frames > 20 && ours > 0 && !shared());
        let other = std::env::var("OTRO").expect("OTRO=command");
        let mut child = util::command("sh").args(["-c", &format!("exec {other}")]).spawn().unwrap();
        let until = Instant::now() + Duration::from_secs(4);
        while !shared() && Instant::now() < until {
            thread::sleep(Duration::from_millis(50));
        }
        assert!(shared(), "somebody else's");
        let _ = child.kill();
        let _ = child.wait();
        thread::sleep(Duration::from_secs(4));
        assert!(!shared());
    }

    #[test]
    fn full_screen_counts_where_the_notices_are() {
        let monitors = [json!({"id": 0, "name": "HDMI-A-1", "activeWorkspace": {"name": "6"}}), json!({"id": 1, "name": "eDP-1", "activeWorkspace": {"name": "2"}})];
        let window = |space: &str, how: u64| json!({"workspace": {"name": space}, "mapped": true, "fullscreen": how});
        let full = |clients: &[Value], wanted| full_on(&monitors, clients, wanted);
        assert!(full(&[window("2", 2)], None) && !full(&[window("6", 2), window("1", 2)], None));
        assert!(!full(&[window("2", 1)], None) && full(&[window("2", 3)], None));
        assert!(full(&[window("6", 2)], Some("HDMI-A-1")) && !full(&[window("6", 2)], Some("DP-9")));
        assert!(!full_on(&[], &[window("2", 2)], None));
    }

    #[test]
    fn sessions_are_read_from_the_introspection() {
        let xml = r#"<node><interface name="x"/><node name="1_42"/> <node name="1_7"/></node>"#;
        assert_eq!(nodes(xml), ["1_42", "1_7"]);
        assert!(nodes("<node></node>").is_empty());
    }
}
