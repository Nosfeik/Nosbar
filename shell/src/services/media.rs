//! MPRIS players over D-Bus (replaces playerctl and the gjs media module).
//! Players are tracked through NameOwnerChanged and PropertiesChanged
//! signals; the playback position is sampled once a second only while
//! something is playing and a view shows it (`watch_positions`).

use super::util;
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::thread;
use std::time::{Duration, Instant};
use zbus::blocking::{fdo, Connection, MessageIterator};
use zbus::names::InterfaceName;
use zbus::zvariant::{OwnedValue, Value as ZValue};
use zbus::{MatchRule, MessageType};

const PREFIX: &str = "org.mpris.MediaPlayer2.";
const MPRIS_PATH: &str = "/org/mpris/MediaPlayer2";
const PLAYER_IFACE: &str = "org.mpris.MediaPlayer2.Player";
const ROOT_IFACE: &str = "org.mpris.MediaPlayer2";
/// MPRIS's "no track" id, which says nothing about the track.
const NO_TRACK: &str = "/org/mpris/MediaPlayer2/TrackList/NoTrack";
/// Bus names that only mirror another player (playerctl's daemon follows
/// the active one): never a player of their own.
const MIRRORS: [&str; 1] = ["playerctld"];

#[derive(Clone, Default)]
struct Player {
    bus: String,
    owner: String,
    /// Its process (once per owner); 0 = unknown.
    pid: u32,
    name: String,
    props: Arc<HashMap<String, OwnedValue>>,
    /// Its introspection says `Volume` can be written (read once per owner).
    volume_rw: bool,
    /// `Identity` and `DesktopEntry` of the root interface (once per owner).
    identity: String,
    desktop: String,
    /// Its application: desktop id and icon file (once per owner).
    app: Option<(String, Option<String>)>,
}

static POSITION_WAKE: (Mutex<u64>, Condvar) = (Mutex::new(0), Condvar::new());

/// Sample the positions again now.
fn wake_positions() {
    let mut generation = POSITION_WAKE.0.lock().unwrap_or_else(|e| e.into_inner());
    *generation = generation.wrapping_add(1);
    POSITION_WAKE.1.notify_one();
}

/// Milliseconds on the clock of `media_positions`' `at`, so a view can tell
/// where the track is between two samples.
pub fn clock() -> u64 {
    static START: OnceLock<Instant> = OnceLock::new();
    START.get_or_init(Instant::now).elapsed().as_millis() as u64
}

/// Seconds into the track `now` (`clock`), from its entry of
/// `media_positions` under the bus name.
pub fn position_at(entry: &Value, now: u64) -> Option<f64> {
    let secs = entry["exact"].as_f64()?;
    let since = now.saturating_sub(entry["at"].as_u64()?) as f64 / 1000.0;
    let rate = if entry["playing"] == true { entry["rate"].as_f64().unwrap_or(1.0) } else { 0.0 };
    let length = entry["length"].as_f64().filter(|l| *l > 0.0).unwrap_or(f64::MAX);
    Some((secs + since * rate).clamp(0.0, length))
}

static CONN: OnceLock<Connection> = OnceLock::new();
static PLAYERS: Mutex<BTreeMap<String, Player>> = Mutex::new(BTreeMap::new());

fn players() -> std::sync::MutexGuard<'static, BTreeMap<String, Player>> {
    PLAYERS.lock().unwrap_or_else(|e| e.into_inner())
}

fn short_name(bus: &str) -> String {
    bus.trim_start_matches(PREFIX)
        .split('.')
        .next()
        .unwrap_or("")
        .to_string()
}

/// The player's own glyph, when it has one.
fn own_icon(name: &str) -> Option<&'static str> {
    Some(match name {
        "spotify" | "spotifast" => "",
        "firefox" => "󰈹",
        "mpv" => "",
        _ => return None,
    })
}

fn icon_for(name: &str) -> &'static str {
    own_icon(name).unwrap_or("")
}

fn length_str(secs: f64) -> String {
    let s = secs.max(0.0) as u64;
    format!("{}:{:02}", s / 60, s % 60)
}

fn prop_str(p: &HashMap<String, OwnedValue>, k: &str) -> Option<String> {
    p.get(k)
        .and_then(|v| <&str>::try_from(&**v).ok())
        .map(str::to_string)
}

fn prop_bool(p: &HashMap<String, OwnedValue>, k: &str) -> Option<bool> {
    p.get(k).and_then(|v| bool::try_from(&**v).ok())
}

fn prop_f64(p: &HashMap<String, OwnedValue>, k: &str) -> Option<f64> {
    p.get(k).and_then(|v| f64::try_from(&**v).ok())
}

fn as_i64(v: &ZValue) -> Option<i64> {
    match v {
        ZValue::I64(x) => Some(*x),
        ZValue::U64(x) => i64::try_from(*x).ok(),
        ZValue::I32(x) => Some(i64::from(*x)),
        ZValue::U32(x) => Some(i64::from(*x)),
        ZValue::F64(x) => Some(*x as i64),
        ZValue::Value(inner) => as_i64(inner),
        _ => None,
    }
}

fn metadata(p: &HashMap<String, OwnedValue>) -> HashMap<String, OwnedValue> {
    p.get("Metadata")
        .and_then(|v| v.try_clone().ok())
        .and_then(|v| HashMap::<String, OwnedValue>::try_from(v).ok())
        .unwrap_or_default()
}

fn track_length(md: &HashMap<String, OwnedValue>) -> f64 {
    md.get("mpris:length")
        .and_then(|v| as_i64(v))
        .map(|us| us as f64 / 1e6)
        .unwrap_or(-1.0)
}

/// Most covers kept in the cache; the oldest go first.
const COVER_CACHE_MAX: usize = 64;

/// Local path for a track's `mpris:artUrl`. `file://` is used as is. An
/// http(s) URL (Spotify, browsers) is fetched once with curl into the cache:
/// until it lands the cover is empty, then the topic is published again.
fn cover_path(url: &str) -> Option<String> {
    if let Some(path) = util::file_uri_to_path(url) {
        return Some(path);
    }
    if !(url.starts_with("https://") || url.starts_with("http://")) {
        return None;
    }
    let path = cover_cache_file(url);
    if path.is_file() {
        return Some(path.to_string_lossy().into_owned());
    }
    static FETCHING: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
    let fetching = FETCHING.get_or_init(Default::default);
    if fetching.lock().unwrap_or_else(|e| e.into_inner()).insert(url.to_string()) {
        let url = url.to_string();
        thread::spawn(move || {
            let ok = fetch_cover(&url, &path);
            fetching.lock().unwrap_or_else(|e| e.into_inner()).remove(&url);
            if ok {
                prune_covers(path.parent());
                publish();
            }
        });
    }
    None
}

fn cover_cache_file(url: &str) -> std::path::PathBuf {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    url.hash(&mut h);
    util::cache_dir().join("covers").join(format!("{:016x}", h.finish()))
}

fn fetch_cover(url: &str, path: &std::path::Path) -> bool {
    let Some(dir) = path.parent() else { return false };
    if std::fs::create_dir_all(dir).is_err() {
        return false;
    }
    let tmp = path.with_extension("tmp");
    let ok = util::command("curl")
        .args(["-fsSL", "--connect-timeout", "8", "--max-time", "20", "--max-filesize", "10000000", "-o"])
        .arg(&tmp)
        .arg(url)
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
        && std::fs::metadata(&tmp).is_ok_and(|m| m.len() > 0)
        && std::fs::rename(&tmp, path).is_ok();
    if !ok {
        let _ = std::fs::remove_file(&tmp);
    }
    ok
}

fn prune_covers(dir: Option<&std::path::Path>) {
    let Some(entries) = dir.and_then(|d| std::fs::read_dir(d).ok()) else { return };
    let mut files: Vec<_> = entries
        .flatten()
        .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path())))
        .collect();
    if files.len() <= COVER_CACHE_MAX {
        return;
    }
    files.sort();
    for (_, path) in &files[..files.len() - COVER_CACHE_MAX] {
        let _ = std::fs::remove_file(path);
    }
}

fn to_json(pl: &Player) -> Value {
    let p = &pl.props;
    let md = metadata(p);
    let artists: Vec<String> = md
        .get("xesam:artist")
        .and_then(|v| v.try_clone().ok())
        .and_then(|v| Vec::<String>::try_from(v).ok())
        .filter(|a| !a.is_empty())
        .unwrap_or_else(|| vec!["Unknown artist".into()]);
    let title = prop_str(&md, "xesam:title").unwrap_or_else(|| "Unknown title".into());
    let cover = prop_str(&md, "mpris:artUrl")
        .and_then(|u| cover_path(&u))
        .unwrap_or_default();
    let length = track_length(&md);
    json!({
        "busName": pl.bus,
        "name": pl.name,
        "icon": icon_for(&pl.name),
        "artist": artists.join(", "),
        "title": title,
        "cover": cover,
        "status": prop_str(p, "PlaybackStatus").unwrap_or_default(),
        "canNext": prop_bool(p, "CanGoNext").unwrap_or(false),
        "canPrev": prop_bool(p, "CanGoPrevious").unwrap_or(false),
        "canPlay": prop_bool(p, "CanPlay").unwrap_or(false),
        "shuffle": prop_bool(p, "Shuffle"),
        "loop": prop_str(p, "LoopStatus"),
        "volume": prop_f64(p, "Volume").map(|v| (v * 100.0).round()).unwrap_or(-1.0),
        // A slider only makes sense when the player takes the new value.
        "volumeWritable": pl.volume_rw
            && prop_f64(p, "Volume").is_some()
            && prop_bool(p, "CanControl") != Some(false),
        "length": length.round(),
        "lengthStr": length_str(length),
        "canSeek": prop_bool(p, "CanSeek").unwrap_or(false) && track_id(&md).is_some() && length > 0.0,
        "identity": pl.identity,
        "appIcon": pl.app.as_ref().and_then(|(_, icon)| icon.as_deref()),
        "track": track_id(&md),
        "canLike": pl.name == LIKES && track_id(&md).is_some(),
        "liked": liked(pl, &md),
    })
}

/// `mpris:trackid`, unless it says there is no track.
fn track_id(md: &HashMap<String, OwnedValue>) -> Option<String> {
    let id = match &**md.get("mpris:trackid")? {
        ZValue::ObjectPath(o) => o.to_string(),
        ZValue::Str(s) => s.to_string(),
        _ => return None,
    };
    (!id.is_empty() && id != NO_TRACK).then_some(id)
}

/// The player whose command line can save the track (MPRIS has no "like").
const LIKES: &str = "spotifast";
/// The track last asked about and whether it is in the library.
static LIKED: Mutex<Option<(String, bool)>> = Mutex::new(None);

/// The track is saved in the library; None when the player can't tell.
fn liked(pl: &Player, md: &HashMap<String, OwnedValue>) -> Option<bool> {
    let track = (pl.name == LIKES).then(|| track_id(md)).flatten()?;
    let known = LIKED.lock().unwrap_or_else(|e| e.into_inner());
    known.as_ref().filter(|(t, _)| *t == track).map(|(_, saved)| *saved)
}

/// The "saved" column of `spotifast now-playing --raw`.
fn parse_saved(raw: &str) -> Option<bool> {
    match raw.lines().next()?.split('\t').nth(10)?.trim() {
        "yes" => Some(true),
        "no" => Some(false),
        _ => None,
    }
}

/// Ask spotifast whether `track` is saved, after saving it or taking it out
/// when `toggle`. Runs on its own thread: it waits for the program.
fn ask_liked(track: String, toggle: bool) {
    thread::spawn(move || {
        if toggle {
            if !super::guard::side_effects_allowed("spotifast like") {
                return;
            }
            let done = util::command(LIKES).arg("like").output().is_ok_and(|o| o.status.success());
            if !done {
                eprintln!("nosbar: media: spotifast like failed");
            }
        }
        let saved = util::command(LIKES)
            .args(["now-playing", "--raw"])
            .output()
            .ok()
            .and_then(|o| parse_saved(&String::from_utf8_lossy(&o.stdout)));
        let new = saved.map(|s| (track, s));
        let old = std::mem::replace(&mut *LIKED.lock().unwrap_or_else(|e| e.into_inner()), new.clone());
        if old != new {
            publish();
        }
    });
}

/// Index of the player the bar shows: the one chosen in Ajustes →
/// Reproductor (none by default), else one that plays, else the one shown
/// before (`last`: pausing it does not bring another), else the first.
/// Players are (short name, playing) in bus-name order.
pub fn pick_preferred(players: &[(&str, bool)], preferred: &str, last: Option<usize>) -> Option<usize> {
    let preferred = preferred.trim();
    let last = last.filter(|i| *i < players.len());
    players
        .iter()
        .position(|(name, _)| !preferred.is_empty() && name.eq_ignore_ascii_case(preferred))
        .or_else(|| last.filter(|i| players[*i].1))
        .or_else(|| players.iter().position(|(_, playing)| *playing))
        .or(last)
        .or(if players.is_empty() { None } else { Some(0) })
}

/// Stopped (or no status yet) and without a title: a browser with nothing
/// loaded. The bar and the popup leave it out.
pub fn is_idle(status: &str, title: Option<&str>) -> bool {
    status != "Playing" && status != "Paused" && title.is_none_or(|t| t.trim().is_empty())
}

fn shown(map: &BTreeMap<String, Player>) -> Vec<&Player> {
    let live: Vec<&Player> = map
        .values()
        .filter(|p| {
            let status = prop_str(&p.props, "PlaybackStatus").unwrap_or_default();
            !is_idle(&status, prop_str(&metadata(&p.props), "xesam:title").as_deref())
        })
        .collect();
    let seen: Vec<Seen> = live.iter().map(|p| Seen::of(p)).collect();
    live.into_iter().zip(keep_real(&seen)).filter_map(|(p, keep)| keep.then_some(p)).collect()
}

/// Something plays, on any real player: before `shown` drops copies, so a
/// wrong guess there never lets the screen lock under the music (`idle`).
fn any_playing(map: &BTreeMap<String, Player>) -> bool {
    map.values().any(|p| prop_str(&p.props, "PlaybackStatus").as_deref() == Some("Playing"))
}

/// What a player is playing, to tell a copy of another player apart.
#[derive(Clone, Debug, Default, PartialEq)]
struct Track {
    id: String,
    title: String,
    artist: Vec<String>,
    /// Seconds, rounded (-1 when unknown).
    length: i64,
}

impl Track {
    fn of(p: &Player) -> Track {
        let md = metadata(&p.props);
        let id = track_id(&md).unwrap_or_default();
        let artist = md
            .get("xesam:artist")
            .and_then(|v| v.try_clone().ok())
            .and_then(|v| Vec::<String>::try_from(v).ok())
            .unwrap_or_default();
        Track {
            id,
            title: prop_str(&md, "xesam:title").unwrap_or_default(),
            artist,
            length: track_length(&md).round() as i64,
        }
    }
}

/// The same track: the same real track id, or the same title, artist and
/// length.
fn same_track(a: &Track, b: &Track) -> bool {
    let real_id = !a.id.is_empty() && a.id != NO_TRACK;
    (real_id && a.id == b.id)
        || (!a.title.trim().is_empty() && a.title == b.title && a.artist == b.artist && a.length == b.length)
}

/// What `keep_real` looks at in each player.
#[derive(Clone, Debug, Default)]
struct Seen {
    track: Track,
    status: String,
    /// A known icon, or a desktop entry / identity that names its own bus name.
    own: bool,
    /// Desktop entry (last part) and identity, lowercased: what a mirror
    /// repeats of the player it follows.
    desktop: String,
    identity: String,
}

impl Seen {
    fn of(p: &Player) -> Seen {
        let desktop = p.desktop.rsplit('.').next().unwrap_or("").to_lowercase();
        let identity: String = p.identity.to_lowercase().split_whitespace().collect();
        let own = !p.name.is_empty()
            && (own_icon(&p.name).is_some() || desktop == p.name || identity.starts_with(&p.name));
        Seen {
            track: Track::of(p),
            status: prop_str(&p.props, "PlaybackStatus").unwrap_or_default(),
            own,
            desktop,
            identity,
        }
    }
}

/// `a` is a copy of `b`: it has no identity of its own, repeats `b`'s
/// desktop entry or identity, and plays the same track in the same state.
/// Two independent players that only share a track id are not.
fn copies(a: &Seen, b: &Seen) -> bool {
    let repeats = (!a.desktop.is_empty() && a.desktop == b.desktop) || (!a.identity.is_empty() && a.identity == b.identity);
    !a.own && b.own && repeats && a.status == b.status && same_track(&a.track, &b.track)
}

/// Which players stay: only a clear copy of another goes; when in doubt
/// both stay.
fn keep_real(players: &[Seen]) -> Vec<bool> {
    players.iter().map(|a| !players.iter().any(|b| copies(a, b))).collect()
}

fn preferred_index(shown: &[&Player]) -> Option<usize> {
    let names: Vec<(&str, bool)> = shown
        .iter()
        .map(|p| {
            let playing = prop_str(&p.props, "PlaybackStatus").as_deref() == Some("Playing");
            (p.name.as_str(), playing)
        })
        .collect();
    static LAST: Mutex<String> = Mutex::new(String::new());
    let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
    let before = shown.iter().position(|p| p.bus == *last);
    let i = pick_preferred(&names, &super::prefs::get().player, before)?;
    last.clone_from(&shown[i].bus);
    Some(i)
}

/// Ajustes changed the preferred player: publish again off the UI thread.
pub fn reconfigure() {
    if CONN.get().is_some() {
        thread::spawn(publish);
    }
}

/// The application of the preferred player: `{id, name, icon}`.
fn preferred_app() -> Option<Value> {
    let player = super::prefs::get().player.trim().to_owned();
    // Nobody chose one: what opens the music here.
    let player = if player.is_empty() { super::defaults::app(super::defaults::MUSIC)? } else { player };
    let (id, name, icon) = super::apps::entry(&player, "")?;
    Some(json!({"id": id, "name": name, "icon": icon}))
}

fn publish() {
    let map = players();
    let playing = any_playing(&map);
    let shown = shown(&map);
    let list: Vec<Value> = shown.iter().map(|p| to_json(p)).collect();
    let preferred = preferred_index(&shown)
        .and_then(|i| list.get(i))
        .cloned()
        // an empty player instead of null so eww expressions like
        // `media.preferred.name` never index into null
        .unwrap_or_else(|| to_json(&Player::default()));
    drop(map);
    // Nothing runs: what the dashboard's play button opens.
    let app = list.is_empty().then(preferred_app).flatten();
    crate::bus::publish("media", &json!({ "preferred": preferred, "players": list, "playing": playing, "app": app }));
    super::idle::media_changed();
    wake_positions();
}

fn props_proxy<'a>(conn: &'a Connection, bus: &'a str) -> zbus::Result<fdo::PropertiesProxy<'a>> {
    fdo::PropertiesProxy::builder(conn)
        .destination(bus)?
        .path(MPRIS_PATH)?
        .build()
}

fn player_iface() -> InterfaceName<'static> {
    InterfaceName::from_static_str_unchecked(PLAYER_IFACE)
}

/// The `Volume` property of the Player interface in an introspection XML
/// is writable (`access="readwrite"` or `"write"`).
fn volume_writable(xml: &str) -> bool {
    let Some(start) = xml.find(&format!("<interface name=\"{PLAYER_IFACE}\"")) else {
        return false;
    };
    let iface = &xml[start..];
    let iface = &iface[..iface.find("</interface>").unwrap_or(iface.len())];
    iface
        .split("<property")
        .skip(1)
        .map(|p| &p[..p.find('>').unwrap_or(p.len())])
        .find(|p| p.contains("name=\"Volume\""))
        .is_some_and(|p| p.contains("access=\"readwrite\"") || p.contains("access=\"write\""))
}

fn introspect_volume(conn: &Connection, bus: &str) -> bool {
    conn.call_method(Some(bus), MPRIS_PATH, Some("org.freedesktop.DBus.Introspectable"), "Introspect", &())
        .ok()
        .and_then(|m| m.body().deserialize::<String>().ok())
        .is_some_and(|xml| volume_writable(&xml))
}

fn is_mirror(bus: &str) -> bool {
    MIRRORS.contains(&short_name(bus).as_str())
}

/// False: it is not a player, or it did not say what it plays.
fn load_player(conn: &Connection, bus: &str) -> bool {
    if is_mirror(bus) {
        return false;
    }
    let Ok(proxy) = props_proxy(conn, bus) else {
        return false;
    };
    let Ok(mut props) = proxy.get_all(Some(player_iface()).into()) else {
        return false;
    };
    let dbus = fdo::DBusProxy::new(conn).ok();
    let owner = dbus
        .as_ref()
        .and_then(|d| d.get_name_owner(bus.try_into().ok()?).ok())
        .map(|o| o.to_string())
        .unwrap_or_default();
    let known = players().get(bus).filter(|p| p.owner == owner).cloned();
    // Introspected once per owner, off the UI thread (this is the media
    // thread). A reload that misses Volume keeps the last one: the slider
    // does not blink out on a track change.
    let (volume_rw, identity, desktop, app, pid) = match &known {
        Some(p) => (p.volume_rw, p.identity.clone(), p.desktop.clone(), p.app.clone(), p.pid),
        None => {
            let root = proxy
                .get_all(Some(InterfaceName::from_static_str_unchecked(ROOT_IFACE)).into())
                .unwrap_or_default();
            let desktop = prop_str(&root, "DesktopEntry").unwrap_or_default();
            let app = super::apps::entry(&desktop, &short_name(bus)).map(|(id, _, icon)| (id, icon));
            let pid = dbus.and_then(|d| d.get_connection_unix_process_id(bus.try_into().ok()?).ok()).unwrap_or(0);
            (introspect_volume(conn, bus), prop_str(&root, "Identity").unwrap_or_default(), desktop, app, pid)
        }
    };
    if let Some(v) = known.as_ref().and_then(|p| p.props.get("Volume")).filter(|_| !props.contains_key("Volume")) {
        if let Ok(v) = v.try_clone() {
            props.insert("Volume".into(), v);
        }
    }
    players().insert(
        bus.to_string(),
        Player {
            bus: bus.to_string(),
            owner,
            pid,
            name: short_name(bus),
            props: Arc::new(props),
            volume_rw,
            identity,
            desktop,
            app,
        },
    );
    true
}

/// A player that took its name and did not answer for it yet (it was
/// starting, as at login): asked again after these waits.
const AGAIN: [Duration; 4] = [Duration::from_millis(300), Duration::from_secs(1), Duration::from_secs(3), Duration::from_secs(10)];

fn load_later(conn: &'static Connection, bus: String) {
    thread::spawn(move || {
        for wait in AGAIN {
            thread::sleep(wait);
            if players().contains_key(&bus) {
                return;
            }
            if load_player(conn, &bus) {
                super::sound::came();
                publish();
                return;
            }
        }
    });
}

/// Of `names` (each with who has it), the players of `sender` that are not
/// in `known`.
fn unknown_of<'a>(names: &'a [(String, String)], known: &HashSet<String>, sender: &str) -> Vec<&'a str> {
    let new = |(name, owner): &'a (String, String)| {
        (owner == sender && name.starts_with(PREFIX) && !is_mirror(name) && !known.contains(name)).then_some(name.as_str())
    };
    names.iter().filter_map(new).collect()
}

/// Senders on the path of the players that have no player (a mirror).
static OTHERS: Mutex<Option<HashSet<String>>> = Mutex::new(None);

/// Something a player would say came from `sender`, which has none here: it
/// took its name while the names were being read, or after and without
/// answering. Its players are taken now. True if there is a new one.
fn adopt(conn: &Connection, sender: &str) -> bool {
    let others = || OTHERS.lock().unwrap_or_else(|e| e.into_inner());
    if others().as_ref().is_some_and(|o| o.contains(sender)) {
        return false;
    }
    let Ok(dbus) = fdo::DBusProxy::new(conn) else { return false };
    let owner = |name: &str| dbus.get_name_owner(name.try_into().ok()?).ok().map(|o| o.to_string());
    let names: Vec<(String, String)> = dbus
        .list_names()
        .unwrap_or_default()
        .iter()
        .filter(|n| n.as_str().starts_with(PREFIX))
        .filter_map(|n| Some((n.to_string(), owner(n.as_str())?)))
        .collect();
    let known: HashSet<String> = players().keys().cloned().collect();
    let new = unknown_of(&names, &known, sender);
    if new.is_empty() {
        let mut o = others();
        let o = o.get_or_insert_with(HashSet::new);
        if o.len() > 64 {
            o.clear();
        }
        o.insert(sender.to_owned());
        return false;
    }
    new.into_iter().fold(false, |any, name| load_player(conn, name) || any)
}

#[derive(Clone, Debug, Default)]
pub struct Owner {
    pub bus: String,
    pub name: String,
    pub desktop: String,
    pub identity: String,
    pub pid: u32,
    pub playing: bool,
}

pub fn owners() -> Vec<Owner> {
    let of = |p: &Player| Owner {
        bus: p.bus.clone(),
        name: p.name.clone(),
        desktop: p.desktop.clone(),
        identity: p.identity.clone(),
        pid: p.pid,
        playing: prop_str(&p.props, "PlaybackStatus").as_deref() == Some("Playing"),
    };
    players().values().map(of).collect()
}

pub fn start() {
    thread::spawn(|| {
        let conn = match Connection::session() {
            Ok(c) => c,
            Err(e) => {
                eprintln!("nosbar: media: {e}");
                return;
            }
        };
        let conn = CONN.get_or_init(|| conn);
        // Listening before looking: a player that comes while the names
        // are read (everything starts at once at login) is not missed.
        let names = name_signals(conn);
        if let Ok(dbus) = fdo::DBusProxy::new(conn) {
            for name in dbus.list_names().unwrap_or_default() {
                let name = name.as_str();
                if name.starts_with(PREFIX) && !load_player(conn, name) && !is_mirror(name) {
                    load_later(conn, name.to_owned());
                }
            }
        }
        publish();
        thread::spawn(move || watch_properties(conn));
        thread::spawn(move || positions_loop(conn));
        if let Some(names) = names {
            watch_names(conn, names);
        }
    });
}

fn name_signals(conn: &'static Connection) -> Option<MessageIterator> {
    // Only the players: every program that comes or goes is one of these.
    let rule = MatchRule::builder()
        .msg_type(MessageType::Signal)
        .sender("org.freedesktop.DBus")
        .and_then(|b| b.member("NameOwnerChanged")?.arg0ns(PREFIX.trim_end_matches('.')))
        .map(|b| b.build())
        .ok()?;
    MessageIterator::for_match_rule(rule, conn, None).ok()
}

fn watch_names(conn: &'static Connection, signals: MessageIterator) {
    for msg in signals.flatten() {
        let Ok((name, _, new)) = msg.body().deserialize::<(String, String, String)>() else { continue };
        if !name.starts_with(PREFIX) {
            continue;
        }
        if !new.is_empty() {
            if !load_player(conn, &name) && !is_mirror(&name) {
                load_later(conn, name.clone());
            }
            super::sound::came();
        } else {
            players().remove(&name);
        }
        publish();
    }
}

fn watch_properties(conn: &'static Connection) {
    let rule = MatchRule::builder()
        .msg_type(MessageType::Signal)
        .path(MPRIS_PATH)
        .map(|b| b.build());
    let Ok(rule) = rule else { return };
    let Ok(iter) = MessageIterator::for_match_rule(rule, conn, None) else {
        return;
    };
    for msg in iter.flatten() {
        let header = msg.header();
        match header.member().map(|m| m.as_str()) {
            Some("PropertiesChanged") => {}
            // Moved by the player itself or by someone else.
            Some("Seeked") => {
                wake_positions();
                continue;
            }
            _ => continue,
        }
        let Some(sender) = header.sender().map(|s| s.to_string()) else {
            continue;
        };
        let bus = players()
            .values()
            .find(|p| p.owner == sender)
            .map(|p| p.bus.clone());
        match bus {
            Some(bus) => {
                load_player(conn, &bus);
                publish();
            }
            None if adopt(conn, &sender) => {
                super::sound::came();
                publish();
            }
            None => {}
        }
    }
}

/// Someone shows the position: only then is it asked every second.
static WATCHED: AtomicBool = AtomicBool::new(true);

pub fn watch_positions(on: bool) {
    if WATCHED.swap(on, Ordering::Relaxed) != on && on {
        wake_positions();
    }
}

fn positions_loop(conn: &'static Connection) {
    loop {
        // Remember the generation before sampling so a racing signal cannot
        // be lost before the following wait.
        let generation = *POSITION_WAKE.0.lock().unwrap_or_else(|e| e.into_inner());
        let snapshot: Vec<Player> = players().values().cloned().collect();
        let playing = snapshot
            .iter()
            .any(|p| prop_str(&p.props, "PlaybackStatus").as_deref() == Some("Playing"));
        let mut out = serde_json::Map::new();
        for p in &snapshot {
            let pos = props_proxy(conn, &p.bus)
                .ok()
                .and_then(|pr| pr.get(player_iface(), "Position").ok())
                .and_then(|v| as_i64(&v))
                .map(|us| us as f64 / 1e6)
                .unwrap_or(0.0);
            let at = clock();
            let length = track_length(&metadata(&p.props)).round();
            // Two windows of a browser share the short name, not the bus name.
            out.insert(
                p.bus.clone(),
                json!({
                    "exact": pos,
                    "at": at,
                    "playing": prop_str(&p.props, "PlaybackStatus").as_deref() == Some("Playing"),
                    "rate": prop_f64(&p.props, "Rate").filter(|r| *r > 0.0).unwrap_or(1.0),
                    "length": length,
                }),
            );
            out.insert(
                p.name.clone(),
                json!({
                    "position": pos.round(),
                    "positionStr": length_str(pos),
                    "length": length,
                    "lengthStr": length_str(length),
                }),
            );
        }
        crate::bus::publish("media_positions", &Value::Object(out));
        let guard = POSITION_WAKE.0.lock().unwrap_or_else(|e| e.into_inner());
        if playing && WATCHED.load(Ordering::Relaxed) {
            drop(
                POSITION_WAKE
                    .1
                    .wait_timeout_while(guard, Duration::from_secs(1), |g| *g == generation)
                    .unwrap_or_else(|e| e.into_inner()),
            );
        } else {
            drop(
                POSITION_WAKE
                    .1
                    .wait_while(guard, |g| *g == generation)
                    .unwrap_or_else(|e| e.into_inner()),
            );
        }
    }
}

fn find_bus(name: &str) -> Option<Player> {
    let map = players();
    if name == "preferred" || name.is_empty() {
        let shown = shown(&map);
        return preferred_index(&shown).and_then(|i| shown.get(i)).map(|p| (*p).clone());
    }
    map.values().find(|p| p.bus == name || p.name == name).cloned()
}

/// Bring the player forward: its application when there is one (GNOME gives
/// it the focus), else MPRIS's Raise.
fn raise(conn: &Connection, p: &Player) -> Result<(), String> {
    if p.app.as_ref().is_some_and(|(id, _)| super::apps::command(&["launch", id]).is_ok()) {
        return Ok(());
    }
    conn.call_method(Some(p.bus.as_str()), MPRIS_PATH, Some(ROOT_IFACE), "Raise", &())
        .map(|_| ())
        .map_err(|e| e.to_string())
}

pub fn command(args: &[&str]) -> Result<(), String> {
    let conn = CONN.get().ok_or("media: no D-Bus session")?;
    let (name, cmd, arg) = match args {
        [n, c] => (*n, *c, None),
        [n, c, a] => (*n, *c, Some(*a)),
        _ => return Err("player: expected <name> <command> [arg]".into()),
    };
    let p = find_bus(name).ok_or("player: no such player")?;
    let call = |method: &str| -> Result<(), String> {
        conn.call_method(
            Some(p.bus.as_str()),
            MPRIS_PATH,
            Some(PLAYER_IFACE),
            method,
            &(),
        )
        .map(|_| ())
        .map_err(|e| e.to_string())
    };
    let set = |prop: &str, value: ZValue| -> Result<(), String> {
        props_proxy(conn, &p.bus)
            .and_then(|pr| {
                pr.set(player_iface(), prop, &value)
                    .map_err(zbus::Error::from)
            })
            .map_err(|e| e.to_string())
    };
    let number = || {
        arg.and_then(|a| a.parse::<f64>().ok())
            .ok_or("player: missing number")
    };
    match cmd {
        "play-pause" => call("PlayPause"),
        "next" | "up" => call("Next"),
        "prev" | "down" => call("Previous"),
        "shuffle" => set(
            "Shuffle",
            ZValue::Bool(!prop_bool(&p.props, "Shuffle").unwrap_or(false)),
        ),
        "loop" => {
            let next = match prop_str(&p.props, "LoopStatus").as_deref() {
                Some("None") => "Track",
                Some("Track") => "Playlist",
                _ => "None",
            };
            set("LoopStatus", ZValue::from(next))
        }
        "volume" => set("Volume", ZValue::F64((number()? / 100.0).clamp(0.0, 1.0))),
        "position" => {
            // Some players give the id as text.
            let track = track_id(&metadata(&p.props))
                .and_then(|t| zbus::zvariant::OwnedObjectPath::try_from(t).ok())
                .ok_or("player: track has no id")?;
            let us = (number()? * 1e6) as i64;
            conn.call_method(
                Some(p.bus.as_str()),
                MPRIS_PATH,
                Some(PLAYER_IFACE),
                "SetPosition",
                &(track, us),
            )
            .map_err(|e| e.to_string())?;
            wake_positions();
            Ok(())
        }
        "raise" => raise(conn, &p),
        "like" | "saved" if p.name == LIKES => {
            let track = track_id(&metadata(&p.props)).ok_or("player: track has no id")?;
            ask_liked(track, cmd == "like");
            Ok(())
        }
        other => Err(format!("player: unknown command {other}")),
    }
}

#[cfg(test)]
mod tests {
    use super::{unknown_of, HashSet};
    use super::{
        any_playing, is_idle, is_mirror, keep_real, parse_saved, pick_preferred, position_at, volume_writable, Player, Seen,
        Track,
    };
    use std::collections::{BTreeMap, HashMap};
    use std::sync::Arc;
    use zbus::zvariant::{OwnedValue, Value as ZValue};

    fn player(name: &str, identity: &str, desktop: &str) -> Player {
        Player { name: name.into(), identity: identity.into(), desktop: desktop.into(), ..Player::default() }
    }

    /// At login the bar and the player start in the same second: what the
    /// bar did not see come is taken when it first says something.
    #[test]
    fn a_player_nobody_saw_come_is_taken_when_it_speaks() {
        let names: Vec<(String, String)> = [
            ("org.mpris.MediaPlayer2.spotifast", ":1.112"),
            ("org.mpris.MediaPlayer2.playerctld", ":1.300"),
            ("org.mpris.MediaPlayer2.brave.instance1", ":1.200"),
            ("org.gnome.Shell", ":1.112"),
        ]
        .map(|(n, o)| (n.to_owned(), o.to_owned()))
        .into();
        let known = |n: &[&str]| n.iter().map(|n| n.to_string()).collect::<HashSet<_>>();
        assert_eq!(unknown_of(&names, &known(&[]), ":1.112"), ["org.mpris.MediaPlayer2.spotifast"]);
        assert!(unknown_of(&names, &known(&["org.mpris.MediaPlayer2.spotifast"]), ":1.112").is_empty());
        assert!(unknown_of(&names, &known(&[]), ":1.300").is_empty(), "a mirror is no player");
        assert!(unknown_of(&names, &known(&[]), ":1.999").is_empty());
    }

    #[test]
    fn mirrors_and_copies_of_a_player_are_left_out() {
        assert!(is_mirror("org.mpris.MediaPlayer2.playerctld"));
        assert!(!is_mirror("org.mpris.MediaPlayer2.spotifast"));
        assert!(!is_mirror("org.mpris.MediaPlayer2.brave.instance2308026"));

        // What the session bus showed: playerctld reports spotifast's
        // identity, Brave its own browser's.
        assert!(Seen::of(&player("spotifast", "Spotifast", "spotifast")).own);
        assert!(!Seen::of(&player("playerctld", "Spotifast", "spotifast")).own);
        assert!(Seen::of(&player("brave", "Brave Origin", "chromium-browser")).own);
        assert!(Seen::of(&player("mpv", "", "")).own);
        assert!(!Seen::of(&player("someproxy", "", "")).own);

        let track = |id: &str, title: &str| Track { id: id.into(), title: title.into(), artist: vec!["A".into()], length: 200 };
        let seen = |p: Player, status: &str, track: Track| Seen { track, status: status.into(), ..Seen::of(&p) };
        let real = |status: &str, t: Track| seen(player("spotifast", "Spotifast", "spotifast"), status, t);
        let copy = |status: &str, t: Track| seen(player("someproxy", "Spotifast", "spotifast"), status, t);
        let id = "/spotifast/Track/t1";
        // A copy that repeats the player's identity, track and state goes,
        // whatever order the bus names come in.
        assert_eq!(keep_real(&[copy("Playing", track(id, "Uno")), real("Playing", track(id, "Uno"))]), [false, true]);
        assert_eq!(keep_real(&[real("Paused", track(id, "Uno")), copy("Paused", track(id, ""))]), [true, false]);
        // No id: title, artist and length.
        assert_eq!(keep_real(&[real("Playing", track("", "Uno")), copy("Playing", track("", "Uno"))]), [true, false]);
        let mut longer = track("", "Uno");
        longer.length = 201;
        assert_eq!(keep_real(&[real("Playing", track("", "Uno")), copy("Playing", longer)]), [true, true]);

        // When in doubt both stay. Another state: the one that plays is
        // never the one that goes.
        assert_eq!(keep_real(&[real("Paused", track(id, "Uno")), copy("Playing", track(id, "Uno"))]), [true, true]);
        assert_eq!(keep_real(&[real("Playing", track(id, "Uno")), copy("Paused", track(id, "Uno"))]), [true, true]);
        // An independent player that only shares the track id.
        let other = seen(player("someproxy", "Otro", "otro"), "Playing", track(id, "Uno"));
        assert_eq!(keep_real(&[real("Paused", track(id, "Uno")), other]), [true, true]);
        // "NoTrack" says nothing; another track stays; two real ones stay.
        let none = "/org/mpris/MediaPlayer2/TrackList/NoTrack";
        assert_eq!(keep_real(&[real("Playing", track(none, "Uno")), copy("Playing", track(none, "Dos"))]), [true, true]);
        assert_eq!(keep_real(&[real("Playing", track(id, "Uno")), copy("Playing", track("/b/2", "Dos"))]), [true, true]);
        assert_eq!(keep_real(&[real("Playing", track(id, "Uno")), real("Playing", track(id, "Uno"))]), [true, true]);
    }

    #[test]
    fn playing_counts_every_real_player() {
        let with = |status: &str| Player {
            props: Arc::new(HashMap::from([(
                "PlaybackStatus".to_string(),
                OwnedValue::try_from(ZValue::from(status)).unwrap(),
            )])),
            ..Player::default()
        };
        let map = |s: &[&str]| s.iter().enumerate().map(|(i, s)| (i.to_string(), with(s))).collect::<BTreeMap<_, _>>();
        assert!(any_playing(&map(&["Paused", "Playing"])));
        assert!(!any_playing(&map(&["Paused", "Stopped"])));
        assert!(!any_playing(&map(&[])));
    }

    #[test]
    fn the_volume_slider_needs_a_writable_volume() {
        let xml = |access: &str| {
            format!(
                r#"<node><interface name="org.mpris.MediaPlayer2"><property name="Volume" type="d" access="readwrite"/></interface>
                <interface name="org.mpris.MediaPlayer2.Player"><property name="Rate" type="d" access="readwrite"/>
                <property name="Volume" type="d" access="{access}"><annotation name="x" value="y"/></property>
                <property name="Position" type="x" access="read"/></interface></node>"#
            )
        };
        assert!(volume_writable(&xml("readwrite")));
        assert!(volume_writable(&xml("write")));
        assert!(!volume_writable(&xml("read")));
        // Volume on another interface does not count.
        let other = r#"<node><interface name="org.mpris.MediaPlayer2"><property name="Volume" type="d" access="readwrite"/></interface>
            <interface name="org.mpris.MediaPlayer2.Player"><property name="Rate" type="d" access="readwrite"/></interface></node>"#;
        assert!(!volume_writable(other));
        assert!(!volume_writable(""));
    }

    #[test]
    fn the_position_runs_only_while_it_plays() {
        let at = |playing: bool, rate: f64, now: u64| {
            let e = serde_json::json!({"exact": 10.5, "at": 1000, "playing": playing, "rate": rate, "length": 12.0});
            position_at(&e, now)
        };
        assert_eq!(at(true, 1.0, 1000), Some(10.5));
        assert_eq!(at(true, 1.0, 1500), Some(11.0));
        assert_eq!(at(true, 2.0, 1500), Some(11.5));
        assert_eq!(at(true, 1.0, 9000), Some(12.0));
        assert_eq!(at(false, 1.0, 9000), Some(10.5));
        // A sample from after `now` (another thread) does not go back.
        assert_eq!(at(true, 1.0, 900), Some(10.5));
        assert_eq!(position_at(&serde_json::Value::Null, 5), None);
    }

    #[test]
    fn the_saved_column_of_spotifast() {
        let row = |saved: &str| format!("a\tb\tc\td\te\tf\tg\th\ti\tj\t{saved}\tk\n");
        assert_eq!(parse_saved(&row("yes")), Some(true));
        assert_eq!(parse_saved(&row("no")), Some(false));
        assert_eq!(parse_saved(&row("")), None);
        assert_eq!(parse_saved("nothing is playing"), None);
        assert_eq!(parse_saved(""), None);
    }

    #[test]
    fn idle_players_are_hidden() {
        assert!(is_idle("Stopped", None));
        assert!(is_idle("Stopped", Some(" ")));
        assert!(is_idle("", None));
        assert!(!is_idle("Stopped", Some("Song")));
        assert!(!is_idle("Paused", None));
        assert!(!is_idle("Playing", None));
    }

    #[test]
    fn preferred_player_order() {
        let ps = [("firefox", true), ("mpv", false), ("spotify", false)];
        assert_eq!(pick_preferred(&ps, "spotify", None), Some(2));
        assert_eq!(pick_preferred(&ps, "MPV", None), Some(1));
        // Not running or automatic: the one that plays, else the first.
        assert_eq!(pick_preferred(&ps, "vlc", None), Some(0));
        assert_eq!(pick_preferred(&ps, "", None), Some(0));
        assert_eq!(pick_preferred(&[("mpv", false), ("vlc", true)], "", None), Some(1));
        assert_eq!(pick_preferred(&[("mpv", false), ("vlc", false)], " ", None), Some(0));
        assert_eq!(pick_preferred(&[], "spotify", None), None);
        // Pausing the one shown does not bring another; the next one to play does.
        assert_eq!(pick_preferred(&[("mpv", false), ("vlc", false)], "", Some(1)), Some(1));
        assert_eq!(pick_preferred(&[("mpv", true), ("vlc", true)], "", Some(1)), Some(1));
        assert_eq!(pick_preferred(&[("mpv", true), ("vlc", false)], "", Some(1)), Some(0));
        assert_eq!(pick_preferred(&[("mpv", false)], "", Some(1)), Some(0));
    }

    #[test]
    fn garbage_of_a_player() {
        for text in crate::garbage::texts_like("<node><interface name=\"org.mpris.MediaPlayer2.Player\"><property name=\"Volume\" type=\"d\" access=\"readwrite\"/></interface></node>", 300) {
            volume_writable(&text);
            parse_saved(&text);
        }
    }
}
