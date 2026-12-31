//! Output and input devices, the apps that sound and where each one does.
//!
//! The volume topic stays with `pulse.rs` (libpulse, event driven). The lists
//! are read with `pactl -f json` on this thread while something shows them
//! (`watch`), and again on pulse events (`changed`, debounced).
//!
//! An app sent to a device of its own stays there although it is the default
//! one today, so it goes in PipeWire's metadata (`target.object`): for `pactl
//! move-sink-input` the default device means "follow it". WirePlumber
//! remembers it by application and gives it to its next stream, but a stream
//! never goes back to a device that left and came back, and a stream made
//! while it was away never goes to it: `settle` does those two, with what was
//! chosen here (`FILE`).
//!
//! What people choose is a place: a device, or each port of one that has
//! several plugged in at once (`NAME#PORT`: a laptop's speakers and its
//! headphones). A paired Bluetooth device that is not connected can be asked
//! for too (`bluetooth:ADDRESS`): it is connected first (`bring`).

use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicU8, Ordering};
use std::sync::mpsc::{channel, RecvTimeoutError, Sender};
use std::sync::{Condvar, Mutex, MutexGuard, OnceLock};
use std::thread;
use std::time::{Duration, Instant};

use super::media::{self, Owner};
use crate::settings::tr;

mod face;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Device {
    pub index: u64,
    pub name: String,
    pub description: String,
    pub volume: i64,
    pub muted: bool,
    pub bluetooth: bool,
    /// `headphones`, `hdmi`, `bluetooth` or `speaker`.
    pub kind: &'static str,
    /// What `target.object` calls it.
    serial: String,
    /// The inside of an app (Spotifast's equalizer), not a place to sound.
    hidden: bool,
    /// The port in use, and all that can be when there are several.
    port: String,
    ports: Vec<Port>,
    /// Its own name, whatever port is in use.
    own: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
struct Port {
    name: String,
    description: String,
    kind: &'static str,
}

/// Between the name of a device and its port in what people choose.
const PORT: char = '#';
/// Before the address of a Bluetooth device that is not connected.
const AWAY: &str = "bluetooth:";

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Stream {
    pub index: u64,
    pub app: String,
    pub media: String,
    pub icon: String,
    pub volume: i64,
    pub muted: bool,
    /// Index of the sink it is on.
    sink: u64,
    pid: u32,
    /// The program that plays, and the id of its app if it says one.
    binary: String,
    app_id: String,
    /// It has something to play and is not paused, and it is not the sound of
    /// a notification (`judge`, for the ones that don't say it).
    playing: bool,
    /// It is a page's, in a browser or in an app made of one.
    page: bool,
    /// PipeWire's id of its node.
    id: String,
    /// The device its app asked for.
    asks: Option<String>,
    /// Its app does not let it move.
    fixed: bool,
    target: Target,
}

/// Where a stream was sent.
#[derive(Clone, Debug, Default, PartialEq)]
enum Target {
    /// Nobody said.
    #[default]
    Free,
    /// Wherever the default is, said by hand.
    Default,
    Sink(String),
    /// To a device that is not here.
    Gone,
}

/// Average channel volume in percent (`value` / 65536).
fn volume_of(v: &Value) -> i64 {
    let vals: Vec<f64> = v["volume"]
        .as_object()
        .map(|m| m.values().filter_map(|c| c["value"].as_f64()).collect())
        .unwrap_or_default();
    if vals.is_empty() {
        return 0;
    }
    (vals.iter().sum::<f64>() / vals.len() as f64 * 100.0 / 65536.0).round() as i64
}

fn items(v: &Value) -> &[Value] {
    v.as_array().map_or(&[], Vec::as_slice)
}

/// What a device is, from the `port` in use (the jack of the laptop's own
/// card) or what it says of itself, its `form`.
pub(super) fn kind(port: &str, form: &str, name: &str, bluetooth: bool) -> &'static str {
    let what = format!("{port} {form}").to_lowercase();
    let is = |words: &[&str]| words.iter().any(|w| what.contains(w));
    if is(&["headphone", "headset", "hands"]) {
        "headphones"
    } else if is(&["hdmi", "displayport", "tv"]) || name.contains("hdmi") {
        "hdmi"
    } else if bluetooth && !is(&["speaker", "hifi", "portable", "car"]) {
        "bluetooth"
    } else {
        "speaker"
    }
}

/// "EarPods Analog Stereo" without its `profile`, which only tells apart two
/// outputs of the same card.
pub(super) fn short(name: &str, profile: &str) -> String {
    name.strip_suffix(profile).map(str::trim_end).filter(|s| !s.is_empty()).unwrap_or(name).to_owned()
}

/// What people call a device: by its `port` one that is part of the computer,
/// and what one plugs in or connects by its own `name`. `port` is all that is
/// known of it.
pub(super) fn called(port: &str, bus: &str, kind: &str, name: String) -> String {
    let port = port.to_lowercase();
    let is = |words: &[&str]| words.iter().any(|w| port.contains(w));
    if matches!(bus, "usb" | "bluetooth") || matches!(kind, "hdmi" | "bluetooth") {
        return name;
    }
    let head = is(&["headphone", "headset", "hands"]);
    let word = match () {
        _ if is(&["mic"]) && head => tr("Micrófono de los audífonos", "Headset microphone"),
        _ if is(&["intern", "digital mic", "dmic"]) => tr("Micrófono interno", "Internal microphone"),
        _ if is(&["mic"]) => tr("Micrófono", "Microphone"),
        _ if head => tr("Audífonos", "Headphones"),
        _ if is(&["speaker"]) => tr("Bocinas", "Speakers"),
        _ if is(&["line"]) => tr("Línea", "Line"),
        _ => return name,
    };
    word.to_owned()
}

/// The monitor at the other end of a port: its card says it.
fn screen<'a>(cards: &'a Value, d: &Value) -> Option<&'a str> {
    let card = items(cards).iter().find(|c| c["name"].is_string() && c["name"] == d["properties"]["device.name"])?;
    let port = &card["ports"][d["active_port"].as_str()?]["properties"];
    port["device.product.name"].as_str().filter(|n| !n.is_empty())
}

/// The sinks or sources of `pactl -f json list`; monitors are skipped.
pub fn parse_devices(list: &Value, cards: &Value) -> Vec<Device> {
    let list: Vec<&Value> = items(list)
        .iter()
        .filter(|d| {
            d["properties"]["device.class"] != "monitor"
                && !d["name"].as_str().unwrap_or("").ends_with(".monitor")
        })
        .collect();
    let full = |d: &Value| d["description"].as_str().unwrap_or("").to_owned();
    let short = |d: &Value| short(&full(d), d["properties"]["device.profile.description"].as_str().unwrap_or(""));
    list.iter()
        .filter_map(|d| {
            let name = d["name"].as_str()?.to_string();
            let p = &d["properties"];
            let mine = short(d);
            let alone = list.iter().filter(|o| short(o) == mine).count() == 1;
            let own = Some(if alone { mine } else { full(d) }).filter(|s| !s.is_empty()).unwrap_or_else(|| name.clone());
            let bus = p["device.bus"].as_str().unwrap_or("");
            let bluetooth = bus == "bluetooth" || name.contains("bluez");
            let index = d["index"].as_u64().unwrap_or(0);
            let port = |o: &Value| {
                let says = |k: &str| o[k].as_str().unwrap_or("");
                let kind = kind(&format!("{} {}", says("name"), says("type")), p["device.form_factor"].as_str().unwrap_or(""), &name, bluetooth);
                let text = format!("{} {} {}", says("name"), says("type"), says("description"));
                let own = screen(cards, d).filter(|_| kind == "hdmi").map_or_else(|| own.clone(), str::to_owned);
                Port { name: says("name").to_owned(), description: called(&text, bus, kind, own), kind }
            };
            let now = port(items(&d["ports"]).iter().find(|o| o["name"] == d["active_port"]).unwrap_or(&Value::Null));
            // Nothing in the jack: it can't be chosen.
            let there = |o: &&Value| o["availability"] != "not available" || o["name"] == d["active_port"];
            let ports: Vec<Port> = items(&d["ports"]).iter().filter(there).map(port).collect();
            Some(Device {
                index,
                volume: volume_of(d),
                muted: d["mute"].as_bool().unwrap_or(false),
                bluetooth,
                serial: p["object.serial"].as_str().map_or_else(|| index.to_string(), str::to_owned),
                hidden: p["node.hidden"] == "true",
                name,
                description: now.description,
                kind: now.kind,
                port: now.name,
                ports: if ports.len() > 1 { ports } else { Vec::new() },
                own,
            })
        })
        .collect()
}

/// Something to choose: a device, or one of its ports.
#[derive(Clone, Debug, PartialEq)]
struct Place<'a> {
    id: String,
    device: &'a Device,
    port: Option<&'a str>,
    description: String,
    kind: &'static str,
}

fn places(devices: &[Device]) -> Vec<Place<'_>> {
    let mut out: Vec<Place> = Vec::new();
    for d in devices {
        if d.ports.is_empty() {
            out.push(Place { id: d.name.clone(), device: d, port: None, description: d.description.clone(), kind: d.kind });
        }
        out.extend(d.ports.iter().map(|p| {
            let id = format!("{}{PORT}{}", d.name, p.name);
            Place { id, device: d, port: Some(&p.name), description: p.description.clone(), kind: p.kind }
        }));
    }
    // The speakers of two cards.
    let names: Vec<String> = out.iter().map(|p| p.description.clone()).collect();
    for p in &mut out {
        if names.iter().filter(|n| **n == p.description).count() > 1 && !p.device.own.is_empty() && p.device.own != p.description {
            p.description = format!("{} · {}", p.description, p.device.own);
        }
    }
    out
}

/// The microphones there are now, by their name for the sound server and as
/// they are called, and the default one. None: it does not say.
pub fn microphones() -> Option<(Vec<(String, String)>, String)> {
    let list: Value = serde_json::from_str(&pactl(&["-f", "json", "list", "sources"]).ok()?).ok()?;
    let all = parse_devices(&list, &Value::Null).into_iter().map(|d| (d.name, d.description)).collect();
    list.is_array().then(|| (all, pactl(&["get-default-source"]).unwrap_or_default().trim().to_owned()))
}

/// A microphone that is not here, from what its name says of it, as in
/// `alsa_input.usb-MAKER_MODEL_SERIAL-00.mono-fallback`.
pub fn absent(name: &str) -> String {
    let Some((_, usb)) = name.split_once(".usb-") else {
        return match name {
            n if n.starts_with("bluez") => "Bluetooth".into(),
            n if n.starts_with("alsa_") => tr("Micrófono interno", "Internal microphone").into(),
            n => n.into(),
        };
    };
    let port = usb.rsplit_once('.').map_or(usb, |(p, _)| p);
    let mut words: Vec<&str> = port.rsplit_once('-').map_or(port, |(m, _)| m).split('_').filter(|w| !w.is_empty()).collect();
    let serial = |w: &str| w.len() >= 6 && w.chars().all(|c| c.is_ascii_alphanumeric()) && w.chars().any(|c| c.is_ascii_digit());
    if words.len() > 1 && words.last().is_some_and(|w| serial(w)) {
        words.pop();
    }
    // The number of a maker without a name.
    if words.len() > 1 && words[0].len() == 4 && words[0].chars().all(|c| c.is_ascii_hexdigit()) {
        words.remove(0);
    }
    words.join(" ")
}

/// The device of a place (`id` of the topic).
pub fn device_of(id: &str) -> &str {
    id.split_once(PORT).map_or(id, |(name, _)| name)
}

/// The place where the device called `name` is now.
fn place_of(devices: &[Device], name: &str) -> String {
    match devices.iter().find(|d| d.name == name && !d.ports.is_empty()) {
        Some(d) => format!("{name}{PORT}{}", d.port),
        None => name.to_owned(),
    }
}

/// It says it is the sound of something that happened: with a role, or with
/// the name of the event (libcanberra).
fn notice(p: &Value) -> bool {
    let role = p["media.role"].as_str().unwrap_or("").to_lowercase();
    matches!(role.as_str(), "event" | "notification") || p["event.id"].is_string()
}

/// The streams of `pactl -f json list`. What one does not say of its app
/// (the ones without a Pulse client) is in its client.
pub fn parse_streams(list: &Value, clients: &Value) -> Vec<Stream> {
    items(list)
        .iter()
        .filter_map(|s| {
            let p = &s["properties"];
            let client = items(clients)
                .iter()
                .map(|c| &c["properties"])
                .find(|c| c["object.id"].is_string() && c["object.id"] == p["client.id"])
                .unwrap_or(&Value::Null);
            let str_of = |k: &str| p[k].as_str().unwrap_or("").to_string();
            let app = [
                (p, "application.name"),
                (client, "application.name"),
                (p, "application.process.binary"),
                (p, "node.name"),
                (p, "media.name"),
            ]
            .iter()
            .filter_map(|(of, k)| of[*k].as_str())
            .find(|s| !s.is_empty())
            .unwrap_or("?");
            let said = |k: &str| p[k].as_str().or(client[k].as_str()).unwrap_or("").to_string();
            let app_id = [said("application.id"), said("pipewire.access.portal.app_id")].into_iter().find(|s| !s.is_empty());
            Some(Stream {
                index: s["index"].as_u64()?,
                app: app.to_owned(),
                media: str_of("media.name"),
                icon: str_of("application.icon_name"),
                volume: volume_of(s),
                muted: s["mute"].as_bool().unwrap_or(false),
                sink: s["sink"].as_u64().unwrap_or(u64::MAX),
                pid: said("application.process.id").parse().unwrap_or(0),
                binary: said("application.process.binary"),
                app_id: app_id.unwrap_or_default(),
                playing: s["corked"] != true && !notice(p),
                // Chromium calls all of them this, and nobody else does.
                page: p["media.name"] == "Playback",
                id: str_of("object.id"),
                asks: p["target.object"].as_str().map(str::to_owned),
                fixed: p["node.dont-move"] == "true",
                target: Target::Free,
            })
        })
        .collect()
}

/// `target.object` of every node in `pw-metadata -n default`.
fn parse_targets(text: &str) -> HashMap<&str, &str> {
    let field = |line: &str, key: &str| -> Option<(usize, usize)> {
        let from = line.find(key)? + key.len();
        Some((from, from + line[from..].find('\'')?))
    };
    text.lines()
        .filter_map(|line| {
            let id = line.split(" id:").nth(1)?.split(' ').next()?;
            let (a, b) = field(line, "key:'")?;
            let (c, d) = field(line, "value:'")?;
            (&line[a..b] == "target.object").then_some((id, &line[c..d]))
        })
        .collect()
}

fn output(program: &str, args: &[&str]) -> Result<String, String> {
    let out = crate::services::util::command(program)
        .args(args)
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("{program}: {e}"))?;
    if !out.status.success() {
        return Err(format!(
            "{program} {}: {}",
            args.first().unwrap_or(&""),
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

fn pactl(args: &[&str]) -> Result<String, String> {
    output("pactl", args)
}

/// Everything at one moment.
#[derive(Clone, Debug, Default)]
struct Audio {
    available: bool,
    default_sink: String,
    default_source: String,
    sinks: Vec<Device>,
    sources: Vec<Device>,
    streams: Vec<Stream>,
}

impl Audio {
    fn now() -> Self {
        let json = |args: &[&str]| -> Value {
            pactl(args).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or(Value::Null)
        };
        let targets = output("pw-metadata", &["-n", "default"]).ok();
        Self::parse(&json(&["-f", "json", "info"]), &json(&["-f", "json", "list"]), targets.as_deref())
    }

    /// `targets`: None = a PulseAudio, which has none.
    fn parse(info: &Value, all: &Value, targets: Option<&str>) -> Self {
        let (hidden, sinks): (Vec<Device>, Vec<Device>) = parse_devices(&all["sinks"], &all["cards"]).into_iter().partition(|d| d.hidden);
        let mut out = Self {
            available: !info.is_null(),
            default_sink: info["default_sink_name"].as_str().unwrap_or("").to_owned(),
            default_source: info["default_source_name"].as_str().unwrap_or("").to_owned(),
            sinks,
            sources: parse_devices(&all["sources"], &all["cards"]),
            streams: parse_streams(&all["sink_inputs"], &all["clients"]),
        };
        // From one part of an app to another: what it plays is the other end.
        out.streams.retain(|s| !hidden.iter().any(|d| d.index == s.sink || s.asks.as_ref() == Some(&d.name)));
        let targets = targets.map(parse_targets);
        for i in 0..out.streams.len() {
            let s = &out.streams[i];
            let target = match &targets {
                Some(t) => match t.get(s.id.as_str()) {
                    None => Target::Free,
                    Some(&"-1") => Target::Default,
                    Some(v) => match out.sinks.iter().find(|d| d.serial == *v || d.name == *v) {
                        Some(d) => Target::Sink(d.name.clone()),
                        None => Target::Gone,
                    },
                },
                None => match out.sink_of(s) {
                    Some(d) if d.name != out.default_sink => Target::Sink(d.name.clone()),
                    _ => Target::Default,
                },
            };
            out.streams[i].target = target;
        }
        out
    }

    fn has(&self, sink: &str) -> bool {
        self.sinks.iter().any(|d| d.name == sink)
    }

    fn sink_of(&self, s: &Stream) -> Option<&Device> {
        self.sinks.iter().find(|d| d.index == s.sink)
    }

    /// The device a stream is told to use; None = the default one.
    fn told<'a>(&self, s: &'a Stream) -> Option<&'a str> {
        match &s.target {
            Target::Sink(name) => Some(name),
            Target::Free => s.asks.as_deref().filter(|n| self.has(n)),
            Target::Default | Target::Gone => None,
        }
    }

    /// An output by its name, or by a part of the one people read.
    fn find(&self, words: &str) -> Result<Place<'_>, String> {
        let all = places(&self.sinks);
        let words = words.to_lowercase();
        let by = |same: &dyn Fn(&Place) -> bool| {
            let mut found = all.iter().filter(|p| same(p));
            found.next().filter(|_| found.next().is_none())
        };
        by(&|p| p.id.to_lowercase() == words)
            .or_else(|| by(&|p| p.description.to_lowercase() == words))
            .or_else(|| by(&|p| !words.is_empty() && p.description.to_lowercase().contains(&words)))
            .cloned()
            // Whatever its port is.
            .or_else(|| self.sinks.iter().find(|d| d.name.to_lowercase() == words).map(|d| Place { port: None, ..places(std::slice::from_ref(d)).remove(0) }))
            .ok_or_else(|| {
                let names: Vec<&str> = all.iter().map(|p| p.description.as_str()).collect();
                format!("sound: no single output called that; there are: default, {}", names.join(", "))
            })
    }

    /// The apps a player sounds through: it is their process or an ancestor
    /// (a browser plays from a child), or they have its name.
    fn apps_of(&self, o: &Owner, parent: &dyn Fn(u32) -> Option<u32>) -> BTreeSet<String> {
        let names = [o.name.as_str(), o.desktop.rsplit('.').next().unwrap_or(""), o.identity.as_str()];
        let owns = |s: &Stream| {
            let up = std::iter::successors(Some(s.pid).filter(|p| *p > 1), |p| parent(*p).filter(|p| *p > 1));
            (o.pid > 1 && up.take(32).any(|p| p == o.pid)) || names.iter().any(|n| n.eq_ignore_ascii_case(&s.app))
        };
        self.streams.iter().filter(|s| owns(s)).map(|s| s.app.clone()).collect()
    }
}

fn parent(pid: u32) -> Option<u32> {
    let status = std::fs::read_to_string(format!("/proc/{pid}/status")).ok()?;
    status.lines().find_map(|l| l.strip_prefix("PPid:"))?.trim().parse().ok()
}

// ---------------------------------------------------------------- what is only a tone

/// The tone of a message in a chat says nothing of itself (Chromium gives no
/// role to what a page plays), and its stream goes on in silence for 10 s
/// more: a page counts once it is past that, or as soon as its app says that
/// it plays (MPRIS). Measured with Electron 44: 11.06 s for a tone of one.
const TONE: Duration = Duration::from_secs(12);
/// Of the rest, nobody has the time to do anything with one this short.
const BLIP: Duration = Duration::from_millis(1500);

/// A stream since it came. One that was there before is not here.
#[derive(Clone, Copy, Debug)]
struct Heard {
    /// It began to sound, as far as is known.
    at: Instant,
    /// It is more than a tone.
    real: bool,
    /// The last time it was paused.
    quiet: bool,
}
type Heards = BTreeMap<u64, Heard>;
static HEARD: Mutex<Heards> = Mutex::new(BTreeMap::new());
/// Some stream changed since the last read, with nobody looking.
static STALE: AtomicBool = AtomicBool::new(false);

fn heard() -> MutexGuard<'static, Heards> {
    HEARD.lock().unwrap_or_else(|e| e.into_inner())
}

/// From pulse.rs: the stream `index` came, or something of it changed.
pub fn stirred(index: u64, new: bool) {
    let looking = watched();
    if !looking {
        STALE.store(true, Ordering::Relaxed);
    }
    let mut all = heard();
    let now = Heard { at: Instant::now(), real: false, quiet: false };
    if new {
        all.insert(index, now);
    } else if let Some(h) = all.get_mut(&index).filter(|h| !looking && !h.real) {
        // The next tone goes in the stream of the last one, if it is there.
        *h = now;
    }
}

/// From pulse.rs: it went away. What opens next must not show it for a moment.
pub fn gone(index: u64) {
    heard().remove(&index);
    if watched() {
        return;
    }
    let last = crate::bus::last("audio_devices").and_then(|t| serde_json::from_str::<Value>(&t).ok());
    if let Some(topic) = last.and_then(|t| without(t, index)) {
        crate::bus::publish("audio_devices", &topic);
    }
}
/// The lists without that stream. None = it was not in them.
fn without(mut topic: Value, index: u64) -> Option<Value> {
    let apps = topic["apps"].as_array_mut()?;
    let had = apps.len();
    apps.retain(|a| a["index"] != index);
    (apps.len() < had).then_some(topic)
}

/// What may still be only a tone doesn't play. When to look again, if one of
/// them can turn out to be more.
fn judge(audio: &mut Audio, voices: &[Voice], heard: &mut Heards, now: Instant) -> Option<Duration> {
    let mut again: Option<Duration> = None;
    for s in &mut audio.streams {
        let Some(h) = heard.get_mut(&s.index) else { continue };
        if !s.playing {
            h.quiet = true;
            continue;
        }
        if std::mem::take(&mut h.quiet) && s.page {
            (h.at, h.real) = (now, false);
        }
        let left = (if s.page { TONE } else { BLIP }).saturating_sub(now.saturating_duration_since(h.at));
        h.real |= left.is_zero() || voices.iter().any(|(o, apps)| o.playing && apps.contains(&s.app));
        if !h.real {
            s.playing = false;
            again = Some(again.map_or(left, |a| a.min(left)));
        }
    }
    again
}

// ---------------------------------------------------------------- where each app sounds

/// The output of each app that has its own. A player with nothing sounding
/// waits here under `waits`, with `DEFAULT` for none: WirePlumber gives its
/// next stream the one before.
type Chosen = BTreeMap<String, String>;
const DEFAULT: &str = "default";
/// Under `$XDG_STATE_HOME/nosbar`.
const FILE: &str = "audio-outputs.json";

static CHOSEN: Mutex<Option<Chosen>> = Mutex::new(None);
/// The apps each player (by its short name) sounded through: a browser closes
/// its stream on every pause.
static SOUNDED: Mutex<BTreeMap<String, BTreeSet<String>>> = Mutex::new(BTreeMap::new());

fn file() -> PathBuf {
    super::usage::state_dir().join(FILE)
}

/// Held while a choice is made or put back: one at a time.
fn chosen() -> MutexGuard<'static, Option<Chosen>> {
    let mut c = CHOSEN.lock().unwrap_or_else(|e| e.into_inner());
    c.get_or_insert_with(|| std::fs::read_to_string(file()).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default());
    c
}

fn save(c: &Chosen) {
    let text = serde_json::to_string(c).unwrap_or_default();
    if let Err(e) = crate::settings::write_atomic(&file(), text) {
        eprintln!("nosbar: sound: {e}");
    }
}

/// A player and the apps it sounds through.
type Voice = (Owner, BTreeSet<String>);

fn voices(audio: &Audio) -> Vec<Voice> {
    let mut known = SOUNDED.lock().unwrap_or_else(|e| e.into_inner());
    let list = media::owners().into_iter().map(|o| {
        let apps = audio.apps_of(&o, &parent);
        if !apps.is_empty() {
            known.insert(o.name.clone(), apps.clone());
        }
        let apps = if apps.is_empty() { known.get(&o.name).cloned().unwrap_or_default() } else { apps };
        (o, apps)
    });
    list.collect()
}

fn waits(o: &Owner) -> String {
    format!("mpris:{}", o.name)
}

/// The streams that are not where their app was sent, and where they go
/// (None = the default one). What was changed somewhere else since is what
/// counts now.
fn settle(audio: &Audio, chosen: &mut Chosen, voices: &[Voice]) -> Vec<(Stream, Option<String>)> {
    let mut new = BTreeSet::new();
    for (o, apps) in voices {
        let sounds: Vec<&String> = apps.iter().filter(|a| audio.streams.iter().any(|s| s.app == **a)).collect();
        if sounds.is_empty() {
            continue;
        }
        let Some(sink) = chosen.remove(&waits(o)) else { continue };
        for app in sounds {
            chosen.remove(app);
            if sink != DEFAULT {
                chosen.insert(app.clone(), sink.clone());
            }
            new.insert(app.clone());
        }
    }
    let mut out = Vec::new();
    for s in audio.streams.iter().filter(|s| !s.fixed) {
        let new = new.contains(&s.app);
        match (chosen.get(&s.app).cloned(), &s.target) {
            (None, Target::Sink(_)) if new => out.push((s.clone(), None)),
            (None, _) => {}
            (Some(want), Target::Sink(now)) if *now == want => {}
            (Some(_), Target::Sink(now)) if !new => {
                chosen.insert(s.app.clone(), now.clone());
            }
            (Some(_), Target::Default) if !new => {
                chosen.remove(&s.app);
            }
            (Some(want), _) if audio.has(&want) => out.push((s.clone(), Some(want))),
            _ => {}
        }
    }
    out
}

/// Send a stream to a device, or (None) wherever the default is.
fn send(audio: &Audio, s: &Stream, sink: Option<&str>) -> Result<(), String> {
    let index = s.index.to_string();
    let Some(name) = sink else { return pactl(&["move-sink-input", &index, "@DEFAULT_SINK@"]).map(|_| ()) };
    let serial = audio.sinks.iter().find(|d| d.name == name).map_or("", |d| d.serial.as_str());
    output("pw-metadata", &["-n", "default", &s.id, "target.object", serial, "Spa:Id"])
        .or_else(|_| pactl(&["move-sink-input", &index, name]))
        .map(|_| ())
}

/// `who`: the index of a stream (or several), the name of an app or a player.
fn route(who: &str, to: &str) -> Result<(), String> {
    let mut held = chosen();
    let chosen = held.get_or_insert_default();
    let audio = Audio::now();
    let sink = if to == DEFAULT {
        None
    } else {
        let place = audio.find(to)?;
        if let Some(port) = place.port {
            pactl(&["set-sink-port", &place.device.name, port])?;
        }
        // The only one there is: nothing is taken away from the default one,
        // which may be another later.
        Some(place.device.name.clone()).filter(|_| audio.sinks.len() > 1)
    };
    let voices = voices(&audio);
    let voice = voices.iter().find(|(o, _)| o.bus == who).or_else(|| voices.iter().find(|(o, _)| o.name.eq_ignore_ascii_case(who)));
    let index: Vec<u64> = who.split(',').filter_map(|i| i.parse().ok()).collect();
    let named: BTreeSet<String> = audio
        .streams
        .iter()
        .filter(|s| index.contains(&s.index) || s.app.eq_ignore_ascii_case(who))
        .map(|s| s.app.clone())
        .collect();
    let apps = match voice {
        _ if !named.is_empty() => named,
        Some((o, apps)) => {
            if !audio.streams.iter().any(|s| apps.contains(&s.app)) {
                chosen.insert(waits(o), sink.unwrap_or_else(|| DEFAULT.into()));
                save(chosen);
                return Ok(());
            }
            chosen.remove(&waits(o));
            apps.clone()
        }
        None => return Err(format!("sound: {who} is not playing")),
    };
    for app in &apps {
        match &sink {
            Some(name) => chosen.insert(app.clone(), name.clone()),
            None => chosen.remove(app),
        };
    }
    save(chosen);
    let mine = audio.streams.iter().filter(|s| !s.fixed && apps.contains(&s.app));
    mine.map(|s| send(&audio, s, sink.as_deref())).fold(Ok(()), Result::and)
}

fn topic(audio: &Audio, chosen: &Chosen, voices: &[Voice]) -> Value {
    let list = |devices: &[Device]| -> Vec<Value> {
        let one = |p: Place| {
            let d = p.device;
            json!({"name": p.id, "description": p.description, "volume": d.volume, "muted": d.muted, "bluetooth": d.bluetooth, "kind": p.kind})
        };
        places(devices).into_iter().map(one).collect()
    };
    let at = |sink: &str| place_of(&audio.sinks, sink);
    // Where it is told to sound, and where it does: one just sent is on its
    // way.
    let place = |s: &Stream| {
        let told = audio.told(s);
        let sink = told.unwrap_or_else(|| audio.sink_of(s).map_or(&audio.default_sink, |d| &d.name));
        (told.map(at), at(sink))
    };
    let players = voices.iter().filter_map(|(o, apps)| {
        let mut mine = audio.streams.iter().filter(|s| apps.contains(&s.app)).peekable();
        let (output, sink) = if mine.peek().is_some() {
            place(mine.find(|s| !s.fixed)?)
        } else {
            let want = chosen.get(&waits(o)).or_else(|| apps.iter().find_map(|a| chosen.get(a))).filter(|n| audio.has(n)).cloned();
            let sink = at(want.as_ref().unwrap_or(&audio.default_sink));
            (want.as_deref().map(at), sink)
        };
        Some((o.bus.clone(), json!({"output": output, "sink": sink})))
    });
    json!({
        "available": audio.available,
        "default_sink": at(&audio.default_sink),
        "default_source": place_of(&audio.sources, &audio.default_source),
        "sinks": list(&audio.sinks),
        "sources": list(&audio.sources),
        "apps": audio.streams.iter().map(|s| {
            let (output, sink) = place(s);
            json!({"index": s.index, "app": s.app, "media": s.media, "icon": s.icon, "volume": s.volume, "muted": s.muted,
                   "output": output, "sink": sink, "fixed": s.fixed, "playing": s.playing})
        }).collect::<Vec<_>>(),
        "players": players.collect::<serde_json::Map<_, _>>(),
    })
}

/// Read it all, put back what is not in its place and tell who looks. When to
/// do it again, if something will be another thing by then.
fn refresh() -> Option<Duration> {
    STALE.store(false, Ordering::Relaxed);
    let mut held = chosen();
    let chosen = held.get_or_insert_default();
    let mut audio = Audio::now();
    let voices = voices(&audio);
    let before = chosen.clone();
    for (s, sink) in settle(&audio, chosen, &voices) {
        if let Err(e) = send(&audio, &s, sink.as_deref()) {
            eprintln!("nosbar: sound: {e}");
            continue;
        }
        let sent = audio.streams.iter_mut().filter(|t| t.index == s.index);
        sent.for_each(|t| t.target = sink.clone().map_or(Target::Default, Target::Sink));
    }
    if *chosen != before {
        save(chosen);
    }
    let again = judge(&mut audio, &voices, &mut heard(), Instant::now());
    let mut topic = topic(&audio, chosen, &voices);
    face::dress(&mut topic, &audio.streams);
    crate::bus::publish("audio_devices", &topic);
    again
}

// ---------------------------------------------------------------- when

/// Who shows the lists.
#[derive(Clone, Copy)]
pub enum Viewer {
    Settings = 1,
    Menu = 2,
    Controls = 4,
    Player = 8,
    /// The Bluetooth menu, for the output in use.
    Bluetooth = 16,
}

static VIEWERS: AtomicU8 = AtomicU8::new(0);
/// A device, a stream or a player came since the last read.
static CAME: AtomicBool = AtomicBool::new(false);
static TX: OnceLock<Mutex<Sender<()>>> = OnceLock::new();

fn watched() -> bool {
    VIEWERS.load(Ordering::Relaxed) != 0
}

fn poke() {
    let tx = TX.get_or_init(|| {
        let (tx, rx) = channel::<()>();
        thread::spawn(move || {
            let mut again: Option<Instant> = None;
            loop {
                let due = match again.map(|t| rx.recv_timeout(t.saturating_duration_since(Instant::now()))) {
                    None if rx.recv().is_err() => return,
                    Some(Err(RecvTimeoutError::Disconnected)) => return,
                    Some(Err(RecvTimeoutError::Timeout)) => true,
                    _ => false,
                };
                // Coalesce bursts (slider drags fire many events).
                loop {
                    match rx.recv_timeout(Duration::from_millis(150)) {
                        Ok(()) => continue,
                        Err(RecvTimeoutError::Timeout) => break,
                        Err(RecvTimeoutError::Disconnected) => return,
                    }
                }
                let came = CAME.swap(false, Ordering::Relaxed)
                    && (chosen().as_ref().is_some_and(|c| !c.is_empty()) || crate::bus::last("audio_devices").is_none());
                if came || due || watched() {
                    again = refresh().map(|left| Instant::now() + left);
                }
            }
        });
        Mutex::new(tx)
    });
    let _ = tx.lock().unwrap_or_else(|e| e.into_inner()).send(());
}

/// `who` starts or stops showing the lists.
pub fn watch(who: Viewer, on: bool) {
    if on {
        VIEWERS.fetch_or(who as u8, Ordering::Relaxed);
        poke();
    } else {
        VIEWERS.fetch_and(!(who as u8), Ordering::Relaxed);
    }
}

/// The lists once, for what is about to open, if they may be old.
pub fn warm() {
    if STALE.load(Ordering::Relaxed) || crate::bus::last("audio_devices").is_none() {
        thread::spawn(refresh);
    }
}

/// The names of the devices are others: now, or when somebody looks.
pub(super) fn again() {
    STALE.store(true, Ordering::Relaxed);
    changed();
}

/// A pulse subscription event (from pulse.rs).
pub fn changed() {
    if watched() {
        poke();
    }
}

/// Something new that may have a place of its own: a device, a stream, a
/// player, or the whole server.
pub fn came() {
    CAME.store(true, Ordering::Relaxed);
    *NEW.0.lock().unwrap_or_else(|e| e.into_inner()) += 1;
    NEW.1.notify_all();
    poke();
}

// ---------------------------------------------------------------- one that is not here

/// Goes up with each `came`.
static NEW: (Mutex<u64>, Condvar) = (Mutex::new(0), Condvar::new());
/// Goes up when an output is chosen: what was asked for before no longer is.
static CHOICE: AtomicU64 = AtomicU64::new(0);
/// A device takes this long, once connected, to be an output.
const ARRIVES: Duration = Duration::from_secs(10);
/// The session manager may make it the default one meanwhile.
const SETTLES: Duration = Duration::from_millis(300);

fn default_sink() -> String {
    pactl(&["get-default-sink"]).map(|s| s.trim().to_owned()).unwrap_or_default()
}

/// Connect the Bluetooth device `address` and sound there: `who` alone, or
/// everything. It is "connecting" (`bluetooth`) until it does.
fn bring(address: &str, who: Option<&str>) {
    let turn = CHOICE.fetch_add(1, Ordering::SeqCst) + 1;
    let (id, who) = (address.replace(':', "_"), who.map(str::to_owned));
    let before = default_sink();
    super::bluetooth::connect(address, move || {
        let find = || {
            let list = pactl(&["-f", "json", "list", "sinks"]).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or(Value::Null);
            parse_devices(&list, &Value::Null).into_iter().map(|d| d.name).find(|n| n.contains(&id))
        };
        let sink = arrival(ARRIVES, find).ok_or("connected, but it is not an output")?;
        if CHOICE.load(Ordering::SeqCst) != turn {
            return Ok(());
        }
        let Some(who) = who else { return pactl(&["set-default-sink", &sink]).map(|_| ()) };
        thread::sleep(SETTLES);
        let r = route(&who, &sink);
        // The rest stays where it was.
        if !before.is_empty() && before != sink && default_sink() == sink {
            pactl(&["set-default-sink", &before])?;
        }
        poke();
        r
    });
}

/// What `find` finds, looking again each time something comes.
fn arrival(most: Duration, find: impl Fn() -> Option<String>) -> Option<String> {
    let until = Instant::now() + most;
    loop {
        let seen = *NEW.0.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(found) = find() {
            return Some(found);
        }
        let left = until.checked_duration_since(Instant::now())?;
        let held = NEW.0.lock().unwrap_or_else(|e| e.into_inner());
        drop(NEW.1.wait_timeout_while(held, left, |now| *now == seen));
    }
}

/// Use this device, or this port of one (`Place::id`).
fn prefer(what: &str, id: &str) -> Result<String, String> {
    let (name, port) = id.split_once(PORT).map_or((id, None), |(n, p)| (n, Some(p)));
    if let Some(port) = port {
        pactl(&[&format!("set-{what}-port"), name, port])?;
    }
    pactl(&[&format!("set-default-{what}"), name])
}

fn pct(v: &str) -> Result<String, String> {
    let n: f64 = v.parse().map_err(|_| "sound: volume expects a number")?;
    Ok(format!("{}%", n.round().clamp(0.0, 150.0) as i64))
}

/// `7` or `7,9`: the streams of an app are moved together.
fn streams(list: &str) -> Result<Vec<&str>, String> {
    let all: Vec<&str> = list.split(',').collect();
    if all.iter().any(|i| i.parse::<u64>().is_err()) {
        return Err("sound: bad stream index".into());
    }
    Ok(all)
}

/// The same for all of them, also when one is gone meanwhile.
fn each(list: &str, what: &str, value: &str) -> Result<String, String> {
    let all: Vec<_> = streams(list)?.into_iter().map(|i| pactl(&[what, i, value])).collect();
    let done = all.iter().any(Result::is_ok);
    all.into_iter().find(|r| r.is_ok() == done).unwrap_or(Ok(String::new()))
}

/// `sound refresh | output NAME | input NAME | input-volume N |
/// input-mute | app-volume INDEX N | app-mute INDEX [on|off] |
/// app-unmute INDEX | app-output APP NAME|default`. INDEX can be several
/// (`7,9`), the streams of one app. The output of both can be
/// `bluetooth:ADDRESS`, a paired device that is not connected.
pub fn command(args: &[&str]) -> Result<(), String> {
    if let ["output", to] | ["app-output", _, to] = args {
        if let Some(address) = to.strip_prefix(AWAY) {
            bring(address, (args.len() == 3).then_some(args[1]));
            return Ok(());
        }
        CHOICE.fetch_add(1, Ordering::SeqCst);
    }
    let r = match args {
        ["refresh"] => Ok(String::new()),
        ["output", name] => prefer("sink", name),
        ["input", name] => prefer("source", name),
        ["input-volume", v] => pactl(&["set-source-volume", "@DEFAULT_SOURCE@", &pct(v)?]),
        ["input-mute"] => pactl(&["set-source-mute", "@DEFAULT_SOURCE@", "toggle"]),
        ["app-volume", idx, v] => each(idx, "set-sink-input-volume", &pct(v)?),
        ["app-mute", idx] => each(idx, "set-sink-input-mute", "toggle"),
        ["app-mute", idx, "on"] => each(idx, "set-sink-input-mute", "1"),
        ["app-mute", idx, "off"] | ["app-unmute", idx] => each(idx, "set-sink-input-mute", "0"),
        ["app-output", who, to] => route(who, to).map(|()| String::new()),
        _ => {
            return Err(
                "sound: expected refresh|output NAME|input NAME|input-volume N|input-mute|app-volume I N|app-mute I [on|off]|app-unmute I|app-output APP NAME|default"
                    .into(),
            )
        }
    };
    // Events refresh the list too, but not every server sends one for a default change.
    poke();
    r.map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A laptop with EarPods and Spotifast (whose equalizer is a sink of its
    /// own with another stream behind it), and a browser.
    const ALL: &str = r#"{
        "sinks": [
            {"index":66,"name":"alsa_output.pci-0000_00_1f.3.analog-stereo","description":"Ryzen HD Audio Controller Analog Stereo","mute":false,
             "volume":{"front-left":{"value":24248,"value_percent":"37%"},"front-right":{"value":24248}},
             "ports":[{"name":"analog-output-speaker","description":"Speakers","type":"Speaker","availability":"availability unknown"},
                      {"name":"analog-output-headphones","description":"Headphones","type":"Headphones","availability":"not available"}],"active_port":"analog-output-speaker",
             "properties":{"device.class":"sound","device.bus":"pci","device.profile.description":"Analog Stereo","object.serial":"66"}},
            {"index":70,"name":"bluez_output.AA_BB_CC_DD_EE_FF.1","description":"WH-1000XM4","mute":true,"volume":{"mono":{"value":65536}},
             "ports":[],"active_port":null,"properties":{"device.bus":"bluetooth","device.form_factor":"headset","object.serial":"70"}},
            {"index":83,"name":"spotifast.soloist.1234","description":"Spotifast Soloist processing","mute":false,"volume":{"mono":{"value":65536}},
             "ports":[],"active_port":null,"properties":{"node.hidden":"true","object.serial":"83"}},
            {"index":139,"name":"alsa_output.usb-EarPods.analog-stereo","description":"EarPods Analog Stereo","mute":false,"volume":{"mono":{"value":65536}},
             "ports":[{"name":"analog-output-headphones","type":"Headphones"}],"active_port":"analog-output-headphones",
             "properties":{"device.class":"sound","device.bus":"usb","device.profile.description":"Analog Stereo","object.serial":"139"}}],
        "sources": [
            {"index":59,"name":"alsa_output.pci-0000_00_1f.3.analog-stereo.monitor","description":"Monitor of Ryzen","volume":{"mono":{"value":65536}},"properties":{"device.class":"monitor"}},
            {"index":60,"name":"alsa_input.pci-0000_00_1f.3.analog-stereo","description":"Ryzen","volume":{"mono":{"value":21588}},
             "ports":[{"name":"analog-input-internal-mic","description":"Internal Microphone","type":"Mic","availability":"availability unknown"}],
             "active_port":"analog-input-internal-mic","properties":{"device.class":"sound","device.bus":"pci"}}],
        "sink_inputs": [
            {"index":84,"sink":66,"mute":false,"volume":{"mono":{"value":65536}},"properties":{
                "media.name":"Soloist output","node.name":"spotifast.soloist.1234.output","client.id":"76","object.id":"78"}},
            {"index":204,"sink":83,"mute":false,"volume":{"mono":{"value":65536}},"properties":{
                "application.name":"Spotify","media.name":"Spotify","target.object":"spotifast.soloist.1234","node.dont-move":"true","client.id":"102","object.id":"101"}},
            {"index":112,"sink":66,"mute":false,"volume":{"front-left":{"value":52429},"front-right":{"value":52429}},"properties":{
                "application.name":"Firefox","application.icon_name":"firefox","media.name":"YouTube","application.process.id":"501","client.id":"9","object.id":"110"}},
            {"index":113,"sink":66,"mute":true,"volume":{"mono":{"value":32768}},"properties":{
                "application.process.binary":"mpv","media.name":"song.flac","application.process.id":"900","object.id":"111"}},
            {"mute":false,"properties":{}}],
        "clients": [
            {"index":82,"properties":{"application.name":"spotifast","application.process.id":"300","object.id":"76"}},
            {"index":203,"properties":{"application.name":"Spotify","application.process.id":"301","object.id":"102"}}]}"#;
    const SPEAKERS: &str = "alsa_output.pci-0000_00_1f.3.analog-stereo";
    const EARPODS: &str = "alsa_output.usb-EarPods.analog-stereo";
    const HEADSET: &str = "bluez_output.AA_BB_CC_DD_EE_FF.1";

    /// `targets`: node and what its `target.object` says.
    fn audio(targets: &[(u32, &str)]) -> Audio {
        audio_of(&serde_json::from_str(ALL).unwrap(), targets)
    }
    /// With something in the jack of the laptop: its card has two ports.
    fn plugged() -> Value {
        let mut all: Value = serde_json::from_str(ALL).unwrap();
        all["sinks"][0]["ports"][1]["availability"] = json!("available");
        all
    }
    fn audio_of(all: &Value, targets: &[(u32, &str)]) -> Audio {
        let lines = targets.iter().map(|(id, to)| format!("update: id:{id} key:'target.object' value:'{to}' type:'Spa:Id'\n"));
        let text = format!(
            "Found \"default\" metadata 41\nupdate: id:0 key:'default.audio.sink' value:'{{\"name\":\"x\"}}' type:'Spa:String:JSON'\n{}",
            lines.collect::<String>()
        );
        let info = json!({"default_sink_name": SPEAKERS, "default_source_name": "alsa_input.pci-0000_00_1f.3.analog-stereo"});
        Audio::parse(&info, all, Some(&text))
    }

    fn owner(name: &str, pid: u32) -> Owner {
        Owner { bus: format!("org.mpris.MediaPlayer2.{name}.instance1"), name: name.into(), pid, ..Owner::default() }
    }

    fn chosen(list: &[(&str, &str)]) -> Chosen {
        list.iter().map(|(a, b)| ((*a).to_owned(), (*b).to_owned())).collect()
    }

    fn moves(a: &Audio, c: &mut Chosen, voices: &[Voice]) -> Vec<(u64, Option<String>)> {
        settle(a, c, voices).into_iter().map(|(s, to)| (s.index, to)).collect()
    }

    #[test]
    fn one_that_is_not_here_is_called_by_its_name() {
        crate::i18n::install(false);
        for (name, says) in [
            ("alsa_input.usb-Apple__Inc._EarPods_A1B2C3D4E5-00.mono-fallback", "Apple Inc. EarPods"),
            ("alsa_input.usb-046d_HD_Pro_Webcam_C920_A1B2C3D4-02.analog-stereo", "HD Pro Webcam C920"),
            ("alsa_input.usb-C-Media_Electronics_Inc._USB_Audio_Device-00.mono-fallback", "C-Media Electronics Inc. USB Audio Device"),
            ("alsa_input.usb-Blue_Yeti-00", "Blue Yeti"),
            ("alsa_input.pci-0000_00_1f.3.analog-stereo", "Micrófono interno"),
            ("bluez_input.AA_BB_CC_DD_EE_FF.0", "Bluetooth"),
            ("falso.microfono2", "falso.microfono2"),
        ] {
            assert_eq!(absent(name), says, "{name}");
        }
    }

    #[test]
    fn devices_say_what_they_are() {
        let a = audio(&[]);
        let list: Vec<_> = a.sinks.iter().map(|d| (d.description.as_str(), d.kind, d.volume, d.muted, d.bluetooth)).collect();
        assert_eq!(
            list,
            [
                (tr("Bocinas", "Speakers"), "speaker", 37, false, false),
                ("WH-1000XM4", "headphones", 100, true, true),
                ("EarPods", "headphones", 100, false, false),
            ]
        );
        // The microphone, not the monitor of an output.
        let mics: Vec<_> = a.sources.iter().map(|d| (d.name.as_str(), d.description.as_str(), d.volume)).collect();
        assert_eq!(mics, [("alsa_input.pci-0000_00_1f.3.analog-stereo", tr("Micrófono interno", "Internal microphone"), 33)]);
        let parse_devices = |list: &Value| parse_devices(list, &Value::Null);
        assert!(parse_devices(&Value::Null).is_empty() && parse_devices(&json!({})).is_empty());

        let hdmi = |n: &str, profile: &str| {
            json!({"name": n, "description": format!("Radeon {profile}"), "properties": {"device.profile.description": profile}})
        };
        // Two of the same card keep what tells them apart.
        let two = parse_devices(&json!([hdmi("a.hdmi-stereo", "HDMI 1"), hdmi("a.hdmi-stereo-extra1", "HDMI 2")]));
        assert_eq!(two.iter().map(|d| (d.description.as_str(), d.kind)).collect::<Vec<_>>(), [("Radeon HDMI 1", "hdmi"), ("Radeon HDMI 2", "hdmi")]);
        let of = |form: &str| parse_devices(&json!([{"name": "bluez_output.1", "properties": {"device.form_factor": form}}]))[0].kind;
        assert_eq!([of("headphone"), of("portable"), of("unknown")], ["headphones", "speaker", "bluetooth"]);
    }

    #[test]
    fn a_port_names_what_is_part_of_the_computer() {
        let of = |port: &str, bus: &str, kind: &str| called(port, bus, kind, "Card".into());
        for (port, es, en) in [
            ("analog-output-speaker Speaker Speakers", "Bocinas", "Speakers"),
            ("[Out] Headphones Headphones", "Audífonos", "Headphones"),
            ("analog-input-internal-mic Mic Internal Microphone", "Micrófono interno", "Internal microphone"),
            ("[In] Mic1 Mic Digital Microphone", "Micrófono interno", "Internal microphone"),
            ("analog-input-mic Mic Microphone", "Micrófono", "Microphone"),
            ("analog-input-headset-mic Mic Headset Microphone", "Micrófono de los audífonos", "Headset microphone"),
            ("analog-output-lineout Line Line Out", "Línea", "Line"),
            ("analog-output Analog Analog Output", "Card", "Card"),
            ("", "Card", "Card"),
        ] {
            assert_eq!(of(port, "pci", "speaker"), tr(es, en), "{port}");
            // What one plugs in has its own.
            assert_eq!(of(port, "usb", "speaker"), "Card");
            assert_eq!(of(port, "bluetooth", "headphones"), "Card");
        }
        assert_eq!(of("hdmi-output-0 HDMI HDMI / DisplayPort", "pci", "hdmi"), "Card");
    }

    #[test]
    fn a_monitor_is_called_by_its_name() {
        let sink = json!([{"name": "alsa_output.gpu.hdmi-stereo", "description": "Radeon High Definition Audio Controller Digital Stereo (HDMI)",
            "ports": [{"name": "hdmi-output-0", "type": "HDMI", "description": "HDMI / DisplayPort", "availability": "available"}], "active_port": "hdmi-output-0",
            "properties": {"device.name": "alsa_card.gpu", "device.bus": "pci", "device.profile.description": "Digital Stereo (HDMI)"}}]);
        let cards = |name: Value| json!([{"name": "alsa_card.other"}, {"name": "alsa_card.gpu", "ports": {"hdmi-output-0": {"properties": {"device.product.name": name}}}}]);
        let of = |cards: &Value| parse_devices(&sink, cards).remove(0).description;
        assert_eq!(of(&cards(json!("LG UltraGear"))), "LG UltraGear");
        // Nobody says it: at least its card.
        assert_eq!([of(&cards(Value::Null)), of(&Value::Null)], ["Radeon High Definition Audio Controller"; 2]);
    }

    /// Speakers and headphones of one card, both there: two places, one of
    /// them in use, and an app is in the one its card is on.
    #[test]
    fn a_card_with_two_ports_is_two_places() {
        let a = audio_of(&plugged(), &[(110, "66"), (111, "139")]);
        let (speakers, jack) = (format!("{SPEAKERS}#analog-output-speaker"), format!("{SPEAKERS}#analog-output-headphones"));
        let t = topic(&a, &Chosen::new(), &[]);
        let list: Vec<_> = t["sinks"].as_array().unwrap().iter().map(|d| (d["name"].as_str().unwrap(), d["description"].as_str().unwrap(), d["kind"].as_str().unwrap())).collect();
        assert_eq!(
            list,
            [
                (speakers.as_str(), tr("Bocinas", "Speakers"), "speaker"),
                (jack.as_str(), tr("Audífonos", "Headphones"), "headphones"),
                (HEADSET, "WH-1000XM4", "headphones"),
                (EARPODS, "EarPods", "headphones"),
            ]
        );
        assert_eq!(t["default_sink"], speakers.as_str());
        let at = |app: &str| t["apps"].as_array().unwrap().iter().find(|s| s["app"] == app).map(|s| (s["output"].clone(), s["sink"].clone())).unwrap();
        assert_eq!(at("Firefox"), (json!(speakers), json!(speakers)));
        assert_eq!(at("mpv"), (json!(EARPODS), json!(EARPODS)));
        assert_eq!(at("spotifast"), (Value::Null, json!(speakers)));
        // Either is found, and the card alone too, without touching its port.
        let port = |words: &str| a.find(words).map(|p| (p.device.name.clone(), p.port.map(str::to_owned))).unwrap();
        assert_eq!(port(&jack), (SPEAKERS.into(), Some("analog-output-headphones".into())));
        assert_eq!(port(tr("Audífonos", "Headphones")), port(&jack));
        assert_eq!(port(SPEAKERS), (SPEAKERS.into(), None));
        // With nothing in the jack there is one, called as always.
        assert_eq!(topic(&audio(&[]), &Chosen::new(), &[])["default_sink"], SPEAKERS);
    }

    #[test]
    fn two_that_are_called_the_same_say_which_card_they_are_of() {
        let mut all: Value = serde_json::from_str(ALL).unwrap();
        let mut other = all["sinks"][0].clone();
        (other["name"], other["description"]) = (json!("alsa_output.other"), json!("Xonar Analog Stereo"));
        all["sinks"].as_array_mut().unwrap().push(other);
        let t = topic(&audio_of(&all, &[]), &Chosen::new(), &[]);
        let speakers = tr("Bocinas", "Speakers");
        assert_eq!(t["sinks"][0]["description"], format!("{speakers} · Ryzen HD Audio Controller"));
        assert_eq!(t["sinks"][3]["description"], format!("{speakers} · Xonar"));
    }

    /// Spotifast's equalizer is a sink too: it is not offered, nor found.
    #[test]
    fn the_inside_of_an_app_is_no_output() {
        let a = audio(&[]);
        let t = topic(&a, &Chosen::new(), &[]);
        assert!(t["sinks"].as_array().unwrap().iter().all(|d| !d["name"].as_str().unwrap().starts_with("spotifast")));
        assert!(a.find("spotifast.soloist.1234").is_err() && a.find("Soloist").is_err());
    }

    #[test]
    fn it_waits_for_the_output_of_what_was_connected() {
        let most = Duration::from_millis(400);
        // It never comes.
        let start = Instant::now();
        assert_eq!(arrival(most, || None), None);
        assert!(start.elapsed() >= most);
        // It is there already, or it comes a moment later.
        assert_eq!(arrival(most, || Some("a".into())), Some("a".into()));
        let there = std::sync::Arc::new(AtomicBool::new(false));
        let later = there.clone();
        thread::spawn(move || {
            thread::sleep(Duration::from_millis(60));
            later.store(true, Ordering::SeqCst);
            *NEW.0.lock().unwrap() += 1;
            NEW.1.notify_all();
        });
        let long = Duration::from_secs(20);
        let start = Instant::now();
        assert_eq!(arrival(long, || there.load(Ordering::SeqCst).then(|| "b".to_owned())), Some("b".into()));
        assert!(start.elapsed() < long / 2);
    }

    #[test]
    fn streams_name_the_app() {
        let a = audio(&[]);
        let list: Vec<_> = a.streams.iter().map(|s| (s.index, s.app.as_str(), s.volume, s.muted)).collect();
        // Without the one that ends inside Spotifast, and with its client's name.
        assert_eq!(list, [(84, "spotifast", 100, false), (112, "Firefox", 80, false), (113, "mpv", 50, true)]);
        assert_eq!(a.streams[1].icon, "firefox");
        // The program of one may be in its client.
        let said: Vec<_> = a.streams.iter().map(|s| (s.binary.as_str(), s.pid, s.playing)).collect();
        assert_eq!(said, [("", 300, true), ("", 501, true), ("mpv", 900, true)]);
    }

    /// Paused, or the sound of a notification: nobody would look for it.
    #[test]
    fn a_paused_stream_is_not_playing() {
        let mut all: Value = serde_json::from_str(ALL).unwrap();
        all["sink_inputs"][2]["corked"] = json!(true);
        all["sink_inputs"][3]["corked"] = json!(false);
        all["sink_inputs"][0]["properties"]["media.role"] = json!("event");
        let t = topic(&audio_of(&all, &[]), &Chosen::new(), &[]);
        let playing: Vec<_> = t["apps"].as_array().unwrap().iter().map(|a| (a["index"].as_u64().unwrap(), a["playing"] == true)).collect();
        assert_eq!(playing, [(84, false), (112, false), (113, true)]);
    }

    /// Roles in any case, and libcanberra's own way to say it.
    #[test]
    fn what_says_it_is_a_notice_is_not_playing() {
        let playing = |p: Value| {
            let list = json!([{"index": 1, "corked": false, "properties": p}]);
            parse_streams(&list, &Value::Null)[0].playing
        };
        for p in [json!({"media.role": "event"}), json!({"media.role": "Notification"}), json!({"media.role": "notification"}), json!({"event.id": "message-new-instant"})] {
            assert!(!playing(p.clone()), "{p}");
        }
        for p in [json!({}), json!({"media.role": "music"}), json!({"media.role": "Communication"}), json!({"event.id": null})] {
            assert!(playing(p.clone()), "{p}");
        }
    }

    /// A chat's stream as Electron 44 gives it, beside a player's.
    fn chat(corked: bool) -> Audio {
        let list = json!([
            {"index": 145, "corked": corked, "properties": {"application.name": "tonochat", "application.icon_name": "tonochat",
                "application.process.binary": "electron", "application.process.id": "800", "media.name": "Playback"}},
            {"index": 150, "corked": false, "properties": {"application.name": "mpv", "media.name": "song.flac", "application.process.id": "900"}}]);
        Audio { streams: parse_streams(&list, &Value::Null), ..Audio::default() }
    }

    #[test]
    fn a_tone_is_not_something_that_plays() {
        let t0 = Instant::now();
        let at = |ms: u64| t0 + Duration::from_millis(ms);
        let new = |ms: u64| Heard { at: at(ms), real: false, quiet: false };
        let ask = |heards: &mut Heards, corked: bool, voices: &[Voice], ms: u64| {
            let mut a = chat(corked);
            let again = judge(&mut a, voices, heards, at(ms)).map(|d| d.as_millis());
            ([a.streams[0].playing, a.streams[1].playing], again)
        };
        // The ones that were there before.
        assert_eq!(ask(&mut Heards::new(), false, &[], 0), ([true, true], None));
        // The page sounds for one second and goes on in silence for ten more:
        // it is never there. A song is, once it is longer than a beep.
        let mut h = Heards::from([(145, new(0)), (150, new(0))]);
        assert_eq!(ask(&mut h, false, &[], 200), ([false, false], Some(1300)));
        assert_eq!(ask(&mut h, false, &[], 1500), ([false, true], Some(10_500)));
        assert_eq!(ask(&mut h, false, &[], 11_060), ([false, true], Some(940)));
        assert_eq!(ask(&mut h, true, &[], 11_100), ([false, true], None));
        // Another message: the same stream starts over, whenever that is.
        assert_eq!(ask(&mut h, false, &[], 14_000), ([false, true], Some(12_000)));
        // A call, that says nothing either.
        assert_eq!(ask(&mut h, false, &[], 26_000), ([true, true], None));
        assert_eq!(ask(&mut h, false, &[], 26_100), ([true, true], None));

        // What the page plays is something its app says it plays.
        let voice = |playing: bool| {
            let o = Owner { playing, ..owner("chromium", 800) };
            [(o, BTreeSet::from(["tonochat".to_owned()]))]
        };
        let mut h = Heards::from([(145, new(0))]);
        assert_eq!(ask(&mut h, false, &voice(false), 100).0, [false, true], "an old video, paused");
        assert_eq!(ask(&mut h, false, &voice(true), 200), ([true, true], None));
        assert_eq!(ask(&mut h, false, &voice(false), 300), ([true, true], None), "it stays");
        assert_eq!(ask(&mut h, true, &voice(false), 400).0, [false, true]);
        assert_eq!(ask(&mut h, false, &voice(false), 500).0, [false, true], "and a tone after it");
    }

    /// What went while nobody looked is not in what opens next.
    #[test]
    fn a_stream_that_went_is_not_in_the_lists() {
        let t = topic(&audio(&[]), &Chosen::new(), &[]);
        let left = without(t.clone(), 112).unwrap();
        let index: Vec<_> = left["apps"].as_array().unwrap().iter().map(|a| a["index"].as_u64().unwrap()).collect();
        assert_eq!(index, [84, 113]);
        assert_eq!(left["sinks"], t["sinks"]);
        assert_eq!((without(t, 7), without(Value::Null, 112)), (None, None));
    }

    #[test]
    fn an_app_is_told_where_to_sound() {
        crate::i18n::install(false);
        let a = audio(&[(78, "139"), (110, "-1"), (111, "9999")]);
        let told: Vec<_> = a.streams.iter().map(|s| a.told(s)).collect();
        assert_eq!(told, [Some(EARPODS), None, None]);
        assert_eq!([&a.streams[1].target, &a.streams[2].target], [&Target::Default, &Target::Gone]);
        // PulseAudio says it by where it is.
        let info = json!({"default_sink_name": EARPODS});
        let old = Audio::parse(&info, &serde_json::from_str(ALL).unwrap(), None);
        assert_eq!(old.told(&old.streams[0]), Some(SPEAKERS));
        // By name, by what people read, or a part of it.
        for words in [EARPODS, "earpods", "Pods"] {
            assert_eq!(a.find(words).unwrap().device.name, EARPODS, "{words}");
        }
        assert!(a.find("o").is_err() && a.find("").is_err());
    }

    #[test]
    fn a_player_sounds_through_its_process_or_its_name() {
        let a = audio(&[]);
        // 501 is a child of a child of 480.
        let parent = |p: u32| match p {
            501 => Some(490),
            490 => Some(480),
            300 | 480 | 900 => Some(1),
            _ => None,
        };
        let of = |o: Owner| a.apps_of(&o, &parent).into_iter().collect::<Vec<_>>();
        assert_eq!(of(owner("chromium", 480)), ["Firefox"]);
        assert_eq!(of(owner("spotifast", 300)), ["spotifast"]);
        assert_eq!(of(owner("mpv", 0)), ["mpv"]);
        assert!(of(owner("vlc", 77)).is_empty());
    }

    #[test]
    fn a_choice_waits_for_its_device_and_yields_to_a_newer_one() {
        let mut c = chosen(&[("Firefox", EARPODS)]);
        // Its device came back with another number, or the stream is new.
        for target in [&[(110, "9999")][..], &[]] {
            assert_eq!(moves(&audio(target), &mut c, &[]), [(112, Some(EARPODS.to_owned()))]);
        }
        assert!(moves(&audio(&[(110, "139")]), &mut c, &[]).is_empty());
        // Gone: it stays chosen.
        let mut gone = chosen(&[("Firefox", "usb-dac")]);
        assert!(moves(&audio(&[(110, "9999")]), &mut gone, &[]).is_empty());
        assert_eq!(gone["Firefox"], "usb-dac");
        // Changed with another program.
        assert!(moves(&audio(&[(110, "70")]), &mut c, &[]).is_empty());
        assert_eq!(c["Firefox"], HEADSET);
        assert!(moves(&audio(&[(110, "-1")]), &mut c, &[]).is_empty());
        assert!(c.is_empty());
    }

    #[test]
    fn what_was_chosen_in_silence_counts_when_it_sounds() {
        let voices = |a: &Audio| vec![(owner("firefox", 0), a.apps_of(&owner("firefox", 0), &|_| None))];
        // WirePlumber gave the stream the device before.
        let a = audio(&[(110, "70")]);
        let mut c = chosen(&[("Firefox", HEADSET), ("mpris:firefox", EARPODS)]);
        assert_eq!(moves(&a, &mut c, &voices(&a)), [(112, Some(EARPODS.to_owned()))]);
        assert_eq!(c, chosen(&[("Firefox", EARPODS)]));
        let mut c = chosen(&[("Firefox", HEADSET), ("mpris:firefox", DEFAULT)]);
        assert_eq!(moves(&a, &mut c, &voices(&a)), [(112, None)]);
        assert!(c.is_empty());
        // Still nothing: it waits, and the player says where it will be.
        let mut quiet = a.clone();
        quiet.streams.clear();
        let mut c = chosen(&[("Firefox", HEADSET), ("mpris:firefox", EARPODS)]);
        let voices = vec![(owner("firefox", 0), ["Firefox".to_owned()].into())];
        assert!(moves(&quiet, &mut c, &voices).is_empty() && c.len() == 2);
        let t = topic(&quiet, &c, &voices);
        assert_eq!(t["players"]["org.mpris.MediaPlayer2.firefox.instance1"], json!({"output": EARPODS, "sink": EARPODS}));
    }

    #[test]
    fn commands_validate_before_running() {
        assert!(command(&["app-volume", "x", "10"]).is_err());
        assert!(command(&["app-volume", "1", "loud"]).is_err());
        assert!(command(&["app-mute", "1,x", "on"]).is_err() && command(&["app-volume", "", "10"]).is_err());
        assert_eq!(streams("7,9").unwrap(), ["7", "9"]);
        assert!(command(&["bogus"]).is_err());
        assert_eq!(pct("37.6").unwrap(), "38%");
        assert_eq!(pct("900").unwrap(), "150%");
        assert_eq!(pct("-3").unwrap(), "0%");
    }
}
