//! Weather of one city from Open-Meteo (no API key): now, the next hours and
//! the week, in one request.
//!
//! The city is the one of the time zone unless Ajustes → Clima names another one;
//! that name goes through Open-Meteo's geocoding API ("Ciudad, País" picks
//! among homonyms) and the coordinates are kept in the cache with the
//! weather, so a restart only geocodes again when the city changed.
//!
//! A background thread runs `curl` (already a dependency of the installer, so
//! no HTTP/TLS stack is linked into the binary) on startup, every 15 minutes
//! and on `weather refresh`. After a failure it retries with exponential
//! backoff (30 s → 15 min) and immediately when a default route reappears
//! (`/proc/net/route`, `/proc/net/ipv6_route`, checked every 10 s only while
//! failing). The last good value is cached in `bar-daemon/weather.json` and
//! published at startup; values older than six hours are withdrawn (`null`),
//! which hides the card.

use serde_json::{json, Value};
use std::process::Stdio;
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::i18n::tr;

pub const CITY: &str = "Ciudad de México";
const LATITUDE: f64 = 19.4326;
const LONGITUDE: f64 = -99.1332;

/// Where the weather is for.
#[derive(Debug, Clone, PartialEq)]
pub struct Place {
    /// The text typed in Ajustes ("" = built-in city).
    pub query: String,
    /// City name shown on the card.
    pub name: String,
    /// "Provincia de Córdoba, Argentina" (empty for the built-in city).
    pub region: String,
    pub lat: f64,
    pub lon: f64,
}

impl Place {
    /// The one of an empty setting: where the clock of this machine is.
    pub fn builtin() -> Self {
        static HOME: OnceLock<Place> = OnceLock::new();
        HOME.get_or_init(|| if cfg!(test) { Self::cdmx() } else { zone().and_then(|z| of_zone(&tables(), &z)).unwrap_or_else(Self::nowhere) }).clone()
    }
    fn cdmx() -> Self {
        Self { query: String::new(), name: CITY.into(), region: String::new(), lat: LATITUDE, lon: LONGITUDE }
    }
    /// A clock in UTC says nothing: no weather until somebody writes a city,
    /// and the sun rises at six and sets at six.
    fn nowhere() -> Self {
        Self { query: String::new(), name: String::new(), region: String::new(), lat: 0.0, lon: 0.0 }
    }
    fn known(&self) -> bool {
        !self.name.is_empty()
    }
}

/// What the field of the city has in it while it is empty.
pub fn home_name() -> &'static str {
    static NAME: OnceLock<String> = OnceLock::new();
    NAME.get_or_init(|| Place::builtin().name)
}

/// The name of a city as it is shown.
pub fn city_name(name: &str) -> &str {
    if name == CITY { tr(CITY, "Mexico City") } else { name }
}

/// `America/Mexico_City`: `$TZ`, `/etc/localtime` or `/etc/timezone`.
fn zone() -> Option<String> {
    let env = std::env::var("TZ").ok().map(|z| z.trim_start_matches(':').to_owned());
    let link = || std::fs::canonicalize("/etc/localtime").ok().map(|p| p.to_string_lossy().into_owned());
    // Debian's is a copy, and its name is apart.
    let file = || std::fs::read_to_string("/etc/timezone").ok();
    let name = |s: String| s.rsplit_once("zoneinfo/").map_or(s.clone(), |(_, z)| z.to_owned()).trim().to_owned();
    let read = std::fs::read_link("/etc/localtime").ok().map(|p| p.to_string_lossy().into_owned());
    [env, read].into_iter().flatten().chain(link()).chain(file()).map(name).find(|z| z.contains('/') && !z.starts_with(['/', '.']))
}

fn tables() -> String {
    ["zone.tab", "zone1970.tab"].iter().filter_map(|f| std::fs::read_to_string(format!("/usr/share/zoneinfo/{f}")).ok()).collect()
}

/// The city that names a zone, with the place tzdata's tables give it.
fn of_zone(tables: &str, zone: &str) -> Option<Place> {
    // The words of old times, and of who lives there.
    if zone == "America/Mexico_City" {
        return Some(Place::cdmx());
    }
    let line = tables.lines().filter(|l| !l.starts_with('#')).map(|l| l.split('\t').collect::<Vec<_>>()).find(|f| f.get(2) == Some(&zone))?;
    let (lat, lon) = coordinates(line[1])?;
    let name = zone.rsplit('/').next()?.replace('_', " ");
    Some(Place { query: String::new(), name, region: String::new(), lat, lon })
}

/// ISO 6709: `+1924-09909` or `+404251-0740023`.
fn coordinates(text: &str) -> Option<(f64, f64)> {
    let cut = text.get(1..)?.find(['+', '-'])? + 1;
    let degrees = |s: &str, whole: usize| -> Option<f64> {
        let (sign, digits) = (if s.starts_with('-') { -1.0 } else { 1.0 }, s.get(1..)?);
        let part = |at: usize, long: usize| if digits.len() < at + long { Some(0.0) } else { digits.get(at..at + long)?.parse::<f64>().ok() };
        Some(sign * (part(0, whole)? + part(whole, 2)? / 60.0 + part(whole + 2, 2)? / 3600.0))
    };
    let (lat, lon) = (degrees(&text[..cut], 2)?, degrees(&text[cut..], 3)?);
    (lat.abs() <= 90.0 && lon.abs() <= 180.0).then_some((lat, lon))
}

/// Lowercase without accents, for comparing city names.
fn fold(s: &str) -> String {
    s.trim()
        .to_lowercase()
        .chars()
        .map(|c| match c {
            'á' | 'à' | 'ä' | 'â' => 'a',
            'é' | 'è' | 'ë' | 'ê' => 'e',
            'í' | 'ì' | 'ï' | 'î' => 'i',
            'ó' | 'ò' | 'ö' | 'ô' => 'o',
            'ú' | 'ù' | 'ü' | 'û' => 'u',
            'ñ' => 'n',
            c => c,
        })
        .collect()
}

/// The setting means the built-in city (empty, or its own name).
pub fn is_builtin(query: &str) -> bool {
    query.trim().is_empty() || (is_cdmx(query) && Place::builtin() == Place::cdmx())
}
fn is_cdmx(query: &str) -> bool {
    let q = fold(query);
    q == fold(CITY) || q == "cdmx" || q == "mexico city"
}

pub fn urlencode(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// "Córdoba, España": the name to search and an optional hint
/// (country, country code or state) to choose among the results.
fn split_query(query: &str) -> (String, Option<String>) {
    match query.split_once(',') {
        Some((name, hint)) if !hint.trim().is_empty() => {
            (name.trim().to_string(), Some(hint.trim().to_string()))
        }
        Some((name, _)) => (name.trim().to_string(), None),
        None => (query.trim().to_string(), None),
    }
}

fn geocode_url(query: &str) -> String {
    let (name, hint) = split_query(query);
    let count = if hint.is_some() { 10 } else { 1 };
    format!(
        "https://geocoding-api.open-meteo.com/v1/search?name={}&count={count}&language={}&format=json",
        urlencode(&name),
        tr("es", "en")
    )
}

/// The geocoding answer: Ok(None) = no such city. Err = not a geocoding reply.
pub(crate) fn parse_geocode(body: &str, query: &str) -> Result<Option<Place>, ()> {
    let v: Value = serde_json::from_str(body).map_err(|_| ())?;
    if v.get("error").is_some() || !v.is_object() {
        return Err(());
    }
    let Some(results) = v["results"].as_array() else {
        return Ok(None);
    };
    let (_, hint) = split_query(query);
    // The hint names the country, its code or the state: an exact match
    // first, then a partial one ("andalucia" in "Comunidad Autónoma de Andalucía").
    let hint = hint.map(|h| fold(&h));
    let matches = |r: &Value, partial: bool| match &hint {
        None => true,
        Some(h) => ["country", "country_code", "admin1", "admin2"].iter().any(|k| {
            r[*k].as_str().is_some_and(|f| {
                let f = fold(f);
                f == *h || (partial && h.chars().count() >= 3 && f.contains(h.as_str()))
            })
        }),
    };
    let Some(r) = results
        .iter()
        .find(|r| matches(r, false))
        .or_else(|| results.iter().find(|r| matches(r, true)))
        .or(results.first())
    else {
        return Ok(None);
    };
    let (Some(lat), Some(lon)) = (r["latitude"].as_f64(), r["longitude"].as_f64()) else {
        return Err(());
    };
    let region: Vec<&str> = ["admin1", "country"]
        .iter()
        .filter_map(|k| r[*k].as_str())
        .filter(|f| !f.is_empty())
        .collect();
    Ok(Some(Place {
        query: query.trim().to_string(),
        name: r["name"].as_str().unwrap_or(query).to_string(),
        region: region.join(", "),
        lat,
        lon,
    }))
}

/// The place stored with a cached weather value, if it was for `query`.
fn cached_place(v: &Value, query: &str) -> Option<Place> {
    if is_builtin(query) {
        // Caches from before the setting have no "query": they are this city.
        // The clock may be somewhere else now.
        let home = Place::builtin();
        let same = v["query"].as_str().is_none_or(is_builtin) && v["city"].as_str().is_none_or(|c| c == home.name);
        return Some(home).filter(|h| same && h.known());
    }
    if v["query"].as_str()? != query.trim() {
        return None;
    }
    Some(Place {
        query: query.trim().to_string(),
        name: v["city"].as_str()?.to_string(),
        region: v["region"].as_str().unwrap_or("").to_string(),
        lat: v["lat"].as_f64()?,
        lon: v["lon"].as_f64()?,
    })
}

const INTERVAL: Duration = Duration::from_secs(15 * 60);
const BACKOFF_MIN: Duration = Duration::from_secs(30);
/// Longest single sleep while healthy: monotonic sleeps stop during
/// suspend, so the wall clock is checked at least this often.
const WALL_CHECK: Duration = Duration::from_secs(5 * 60);
const ROUTE_CHECK: Duration = Duration::from_secs(10);
/// Quiet time after the last change of the city before looking it up.
const SETTLE: Duration = Duration::from_millis(1200);
const MAX_AGE_SECS: i64 = 6 * 3600;

/// Glyphs (Nerd Fonts Material Design, nf-md-weather_*).
pub const ICON_SUNNY: &str = "\u{F0599}";
pub const ICON_NIGHT: &str = "\u{F0594}";
pub const ICON_PARTLY_CLOUDY: &str = "\u{F0595}";
pub const ICON_NIGHT_PARTLY_CLOUDY: &str = "\u{F0F31}";
pub const ICON_CLOUDY: &str = "\u{F0590}";
pub const ICON_FOG: &str = "\u{F0591}";
pub const ICON_RAINY: &str = "\u{F0597}";
pub const ICON_POURING: &str = "\u{F0596}";
pub const ICON_SNOWY: &str = "\u{F0598}";
pub const ICON_SNOWY_RAINY: &str = "\u{F067F}";
pub const ICON_LIGHTNING_RAINY: &str = "\u{F067E}";
pub const ICON_HAIL: &str = "\u{F0592}";

/// The `current` block of an Open-Meteo forecast response.
#[derive(Debug, Clone, PartialEq)]
pub struct Current {
    pub temperature: f64,
    pub apparent: f64,
    pub code: u32,
    pub is_day: bool,
}

/// Parse `/v1/forecast?...&current=temperature_2m,apparent_temperature,weather_code,is_day`.
pub fn parse(body: &str) -> Option<Current> {
    let v: Value = serde_json::from_str(body).ok()?;
    let c = &v["current"];
    Some(Current {
        temperature: c["temperature_2m"].as_f64()?,
        apparent: c["apparent_temperature"].as_f64()?,
        code: u32::try_from(c["weather_code"].as_u64()?).ok()?,
        // Open-Meteo sends 1/0; missing means day.
        is_day: c["is_day"].as_i64() != Some(0),
    })
}

/// What comes, for the same topic. `hours`: `[{at, temp, code, is_day,
/// rain}]` from the current one on; `days`: `[{at, code, max, min, rain,
/// sunrise, sunset}]` from today on. Moments are Unix seconds, `rain` its
/// probability in % and `offset` the city's seconds from UTC.
pub fn forecast(body: &str) -> Value {
    let v: Value = serde_json::from_str(body).unwrap_or_default();
    let round = |v: &Value| v.as_f64().map(|t| t.round() as i64);
    let rows = |block: &str, row: &dyn Fn(&Value, usize) -> Value| -> Vec<Value> {
        let b = &v[block];
        let n = b["time"].as_array().map_or(0, Vec::len);
        (0..n).filter(|&i| b["weather_code"][i].is_u64()).map(|i| row(b, i)).collect()
    };
    let hours = rows("hourly", &|b, i| {
        json!({
            "at": b["time"][i],
            "temp": round(&b["temperature_2m"][i]),
            "code": b["weather_code"][i],
            "is_day": b["is_day"][i].as_i64() != Some(0),
            "rain": b["precipitation_probability"][i],
        })
    });
    let days = rows("daily", &|b, i| {
        json!({
            "at": b["time"][i],
            "code": b["weather_code"][i],
            "max": round(&b["temperature_2m_max"][i]),
            "min": round(&b["temperature_2m_min"][i]),
            "rain": b["precipitation_probability_max"][i],
            "sunrise": b["sunrise"][i],
            "sunset": b["sunset"][i],
        })
    });
    json!({ "offset": v["utc_offset_seconds"].as_i64().unwrap_or(0), "hours": hours, "days": days })
}

/// WMO weather interpretation code → description and glyph.
pub fn describe(code: u32, is_day: bool) -> (&'static str, &'static str) {
    let clear = if is_day { ICON_SUNNY } else { ICON_NIGHT };
    let partly = if is_day {
        ICON_PARTLY_CLOUDY
    } else {
        ICON_NIGHT_PARTLY_CLOUDY
    };
    match code {
        0 => (tr("Despejado", "Clear"), clear),
        1 => (tr("Mayormente despejado", "Mostly clear"), partly),
        2 => (tr("Parcialmente nublado", "Partly cloudy"), partly),
        3 => (tr("Nublado", "Cloudy"), ICON_CLOUDY),
        45 => (tr("Niebla", "Fog"), ICON_FOG),
        48 => (tr("Niebla con escarcha", "Freezing fog"), ICON_FOG),
        51 => (tr("Llovizna ligera", "Light drizzle"), ICON_RAINY),
        53 => (tr("Llovizna", "Drizzle"), ICON_RAINY),
        55 => (tr("Llovizna intensa", "Heavy drizzle"), ICON_RAINY),
        56 | 57 => (tr("Llovizna helada", "Freezing drizzle"), ICON_SNOWY_RAINY),
        61 => (tr("Lluvia ligera", "Light rain"), ICON_RAINY),
        63 => (tr("Lluvia", "Rain"), ICON_RAINY),
        65 => (tr("Lluvia intensa", "Heavy rain"), ICON_POURING),
        66 | 67 => (tr("Lluvia helada", "Freezing rain"), ICON_SNOWY_RAINY),
        71 => (tr("Nevada ligera", "Light snow"), ICON_SNOWY),
        73 => (tr("Nevada", "Snow"), ICON_SNOWY),
        75 => (tr("Nevada intensa", "Heavy snow"), ICON_SNOWY),
        77 => (tr("Granizo fino", "Snow grains"), ICON_HAIL),
        80 => (tr("Chubascos ligeros", "Light showers"), ICON_RAINY),
        81 => (tr("Chubascos", "Showers"), ICON_POURING),
        82 => (tr("Chubascos fuertes", "Heavy showers"), ICON_POURING),
        85 | 86 => (tr("Chubascos de nieve", "Snow showers"), ICON_SNOWY),
        95 => (tr("Tormenta", "Thunderstorm"), ICON_LIGHTNING_RAINY),
        96 | 99 => (tr("Tormenta con granizo", "Thunderstorm with hail"), ICON_HAIL),
        _ => (tr("Desconocido", "Unknown"), ICON_CLOUDY),
    }
}

/// The `weather` topic (see services/README.md) for the built-in city.
/// Temperatures are rounded °C.
pub fn topic(c: &Current, updated: i64) -> Value {
    topic_for(c, updated, &Place::builtin())
}

/// `topic` for any place; `query`, `region`, `lat` and `lon` say which.
pub fn topic_for(c: &Current, updated: i64, place: &Place) -> Value {
    let (description, icon) = describe(c.code, c.is_day);
    json!({
        "city": place.name,
        "query": place.query,
        "region": place.region,
        "lat": place.lat,
        "lon": place.lon,
        "temp": c.temperature.round() as i64,
        "feels_like": c.apparent.round() as i64,
        "code": c.code,
        "is_day": c.is_day,
        "description": description,
        "icon": icon,
        "updated": updated,
    })
}

fn url(place: &Place) -> String {
    format!(
        "https://api.open-meteo.com/v1/forecast?latitude={}&longitude={}\
         &current=temperature_2m,apparent_temperature,weather_code,is_day\
         &hourly=temperature_2m,weather_code,is_day,precipitation_probability&forecast_hours=36\
         &daily=weather_code,temperature_2m_max,temperature_2m_min,sunrise,sunset,precipitation_probability_max\
         &forecast_days=7&timeformat=unixtime&timezone=auto",
        place.lat, place.lon
    )
}

fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

fn cache_path() -> std::path::PathBuf {
    super::util::cache_dir().join("weather.json")
}

fn curl(url: &str) -> Option<String> {
    let out = crate::services::util::command("curl")
        .args(["-fsS", "--connect-timeout", "8", "--max-time", "20", url])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    String::from_utf8(out.stdout).ok()
}

/// The topic for `place`, forecast included.
fn fetch(place: &Place) -> Option<Value> {
    let body = curl(&url(place))?;
    let mut v = topic_for(&parse(&body)?, now(), place);
    if let (Some(v), Value::Object(more)) = (v.as_object_mut(), forecast(&body)) {
        v.extend(more);
    }
    Some(v)
}

/// Where `query` is. Err(()) = no answer (offline); Ok(None) = no such city.
fn locate(query: &str) -> Result<Option<Place>, ()> {
    if is_builtin(query) {
        return Ok(Some(Place::builtin()));
    }
    if is_cdmx(query) {
        return Ok(Some(Place { query: query.trim().to_string(), ..Place::cdmx() }));
    }
    let body = curl(&geocode_url(query)).ok_or(())?;
    parse_geocode(&body, query)
}

fn save(v: &Value) {
    let path = cache_path();
    let tmp = path.with_extension("json.tmp");
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if std::fs::write(&tmp, v.to_string()).is_ok() {
        let _ = std::fs::rename(&tmp, &path);
    }
}

/// Cached topic if it is recent enough to show.
fn load_cache() -> Option<Value> {
    let v: Value = serde_json::from_str(&std::fs::read_to_string(cache_path()).ok()?).ok()?;
    let age = now().saturating_sub(v["updated"].as_i64()?);
    (v["temp"].is_i64() && age < MAX_AGE_SECS).then_some(v)
}

/// A default IPv4 or IPv6 route that is up (not via loopback).
pub(super) fn has_default_route() -> bool {
    let v4 = std::fs::read_to_string("/proc/net/route").unwrap_or_default();
    let v4 = v4.lines().skip(1).any(|l| {
        let f: Vec<&str> = l.split_whitespace().collect();
        f.len() > 3
            && f[1] == "00000000"
            && u32::from_str_radix(f[3], 16).is_ok_and(|fl| fl & 1 != 0)
    });
    let v6 = std::fs::read_to_string("/proc/net/ipv6_route").unwrap_or_default();
    let v6 = v6.lines().any(|l| {
        let f: Vec<&str> = l.split_whitespace().collect();
        f.len() == 10
            && f[0] == "00000000000000000000000000000000"
            && f[1] == "00"
            && f[9] != "lo"
            && u32::from_str_radix(f[8], 16).is_ok_and(|fl| fl & 1 != 0)
    });
    v4 || v6
}

fn backoff(failures: u32) -> Duration {
    (BACKOFF_MIN * 2u32.saturating_pow(failures.saturating_sub(1).min(10))).min(INTERVAL)
}

fn trigger() -> &'static Mutex<Option<Sender<()>>> {
    static T: OnceLock<Mutex<Option<Sender<()>>>> = OnceLock::new();
    T.get_or_init(|| Mutex::new(None))
}

fn wake() -> Result<(), String> {
    let guard = trigger().lock().unwrap_or_else(|e| e.into_inner());
    let tx = guard.as_ref().ok_or("weather: service not running")?;
    tx.send(())
        .map_err(|_| "weather: service stopped".to_string())
}

/// Ajustes → Clima changed the city: fetch for the new one now.
pub fn reconfigure() {
    let _ = wake();
}

fn city() -> String {
    super::prefs::get().city.trim().to_string()
}

pub fn start() {
    let (tx, rx) = mpsc::channel();
    *trigger().lock().unwrap_or_else(|e| e.into_inner()) = Some(tx);
    std::thread::spawn(move || {
        let mut query = city();
        let mut last_good = load_cache();
        let mut place = last_good.as_ref().and_then(|v| cached_place(v, &query));
        if place.is_none() {
            // Cached weather of another city.
            last_good = None;
        }
        if let Some(v) = &last_good {
            crate::bus::publish("weather", v);
        }
        let mut failures = 0u32;
        let mut english = crate::i18n::english();
        loop {
            // Repeated clicks while waiting collapse into this one fetch.
            while rx.try_recv().is_ok() {}
            let mut q = city();
            if q != query {
                // The field saves as you type: wait until it settles so
                // "G", "Gu", "Gua"... don't each cost a geocoding request.
                while rx.recv_timeout(SETTLE).is_ok() {}
                q = city();
            }
            if q != query {
                query = q;
                place = None;
                failures = 0;
                if last_good.take().is_some() {
                    crate::bus::publish("weather", &Value::Null);
                }
            }
            // A city that was looked up has its name in the other language.
            if std::mem::replace(&mut english, crate::i18n::english()) != english && !is_builtin(&query) {
                place = None;
            }
            // No city, and none to guess: until somebody writes one.
            if query.is_empty() && !Place::builtin().known() {
                crate::bus::publish("weather", &Value::Null);
                failures = 0;
                match rx.recv() {
                    Ok(()) => continue,
                    Err(_) => return,
                }
            }
            let mut not_found = false;
            if place.is_none() {
                match locate(&query) {
                    Ok(Some(p)) => place = Some(p),
                    Ok(None) => not_found = true,
                    Err(()) => {}
                }
            }
            let fetched = match &place {
                Some(p) => fetch(p),
                None => None,
            };
            match fetched {
                Some(v) => {
                    crate::bus::publish("weather", &v);
                    save(&v);
                    last_good = Some(v);
                    failures = 0;
                }
                None if not_found => {
                    // Typo or unknown city: say so (the card hides) and wait
                    // for another name or a manual refresh, no retries.
                    last_good = None;
                    failures = 0;
                    crate::bus::publish("weather", &json!({ "error": "not_found", "query": query }));
                }
                None => {
                    failures += 1;
                    let stale = last_good
                        .as_ref()
                        .and_then(|v| v["updated"].as_i64())
                        .is_none_or(|t| now().saturating_sub(t) >= MAX_AGE_SECS);
                    if stale {
                        last_good = None;
                        crate::bus::publish("weather", &Value::Null);
                    }
                }
            }
            let ok = failures == 0;
            let wait = if ok { INTERVAL } else { backoff(failures) };
            let due = now() + wait.as_secs() as i64;
            let mut had_route = has_default_route();
            loop {
                let left = due - now();
                if left <= 0 {
                    break;
                }
                let cap = if ok { WALL_CHECK } else { ROUTE_CHECK };
                let step = Duration::from_secs(left as u64).min(cap);
                match rx.recv_timeout(step) {
                    Ok(()) => break,
                    Err(RecvTimeoutError::Timeout) => {}
                    Err(RecvTimeoutError::Disconnected) => std::thread::sleep(step),
                }
                if !ok {
                    let route = has_default_route();
                    if route && !had_route {
                        break;
                    }
                    had_route = route;
                }
            }
        }
    });
}

/// IPC: `weather refresh` fetches now (the card's button).
pub fn command(args: &[&str]) -> Result<(), String> {
    match args {
        ["refresh"] => wake(),
        _ => Err("weather: expected refresh".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = r#"{"latitude":19.4375,"longitude":-99.125,"generationtime_ms":0.05,
        "utc_offset_seconds":-21600,"timezone":"America/Mexico_City","timezone_abbreviation":"GMT-6",
        "elevation":2240.0,"current_units":{"time":"iso8601","interval":"seconds",
        "temperature_2m":"°C","apparent_temperature":"°C","weather_code":"wmo code","is_day":""},
        "current":{"time":"2026-12-04T21:15","interval":900,"temperature_2m":16.6,
        "apparent_temperature":14.4,"weather_code":3,"is_day":0}}"#;

    #[test]
    fn parses_open_meteo_current() {
        crate::i18n::install(false);
        let c = parse(SAMPLE).expect("sample parses");
        assert_eq!(
            c,
            Current {
                temperature: 16.6,
                apparent: 14.4,
                code: 3,
                is_day: false
            }
        );
        let v = topic(&c, 1_800_000_000);
        assert_eq!(v["temp"], 17);
        assert_eq!(v["feels_like"], 14);
        assert_eq!(v["description"], "Nublado");
        assert_eq!(v["icon"], ICON_CLOUDY);
        assert_eq!(v["city"], CITY);
        assert_eq!(v["updated"], 1_800_000_000);
        assert_eq!(cached_place(&v, ""), Some(Place::builtin()));
    }

    #[test]
    fn parses_the_forecast() {
        let v = forecast(
            r#"{"utc_offset_seconds":-21600,
            "hourly":{"time":[1800000000,1800003600,1800007200],"temperature_2m":[16.6,15.2,null],
            "weather_code":[3,61,null],"is_day":[1,0,0],"precipitation_probability":[0,45,null]},
            "daily":{"time":[1799992800],"weather_code":[80],"temperature_2m_max":[24.5],
            "temperature_2m_min":[9.4],"sunrise":[1800018000],"sunset":[1800057600],
            "precipitation_probability_max":[70]}}"#,
        );
        assert_eq!(v["offset"], -21600);
        assert_eq!(v["hours"].as_array().unwrap().len(), 2, "the model's last hours may be empty");
        assert_eq!(v["hours"][1], json!({"at": 1800003600, "temp": 15, "code": 61, "is_day": false, "rain": 45}));
        assert_eq!(v["days"][0]["max"], 25);
        assert_eq!(v["days"][0]["sunset"], 1800057600);
        assert_eq!(forecast("<html>")["days"], json!([]));
    }

    const GEO: &str = r#"{"results":[{"id":3860259,"name":"Córdoba","latitude":-31.4135,
        "longitude":-64.18105,"country_code":"AR","country":"Argentina","admin1":"Provincia de Córdoba",
        "admin2":"Capital"},{"id":2519240,"name":"Córdoba","latitude":37.89155,
        "longitude":-4.77275,"country_code":"ES","country":"España",
        "admin1":"Comunidad Autónoma de Andalucía"}],"generationtime_ms":0.11}"#;

    #[test]
    fn geocoding_picks_the_city_and_homonyms() {
        let p = parse_geocode(GEO, "Córdoba").unwrap().unwrap();
        assert_eq!((p.name.as_str(), p.lat, p.lon), ("Córdoba", -31.4135, -64.18105));
        assert_eq!(p.region, "Provincia de Córdoba, Argentina");
        assert_eq!(p.query, "Córdoba");
        let es = parse_geocode(GEO, " Córdoba, espana ").unwrap().unwrap();
        assert_eq!(es.lon, -4.77275);
        assert_eq!(es.query, "Córdoba, espana");
        assert_eq!(parse_geocode(GEO, "Córdoba, ES").unwrap().unwrap().lat, 37.89155);
        assert_eq!(parse_geocode(GEO, "Córdoba, andalucia").unwrap().unwrap().lat, 37.89155);
        assert_eq!(parse_geocode(GEO, "Córdoba, Provincia").unwrap().unwrap().lat, -31.4135);
        // Unknown hint: the first result.
        assert_eq!(parse_geocode(GEO, "Córdoba, Peru").unwrap().unwrap().lat, -31.4135);
        assert_eq!(parse_geocode(r#"{"generationtime_ms":0.2}"#, "Xyzzy"), Ok(None));
        assert_eq!(parse_geocode(r#"{"results":[]}"#, "Xyzzy"), Ok(None));
        assert!(parse_geocode(r#"{"error":true,"reason":"x"}"#, "a").is_err());
        assert!(parse_geocode("<html>", "a").is_err());
    }

    #[test]
    fn city_queries() {
        assert!(is_builtin(""));
        assert!(is_builtin(" ciudad de mexico "));
        assert!(is_builtin("CDMX"));
        assert!(!is_builtin("Lima"));
        // The city of the clock, with its place in tzdata.
        let table = "#codes\tcoordinates\tTZ\nES\t+4024-00341\tEurope/Madrid\tSpain (mainland)\nUS\t+404251-0740023\tAmerica/New_York\tEastern\n";
        let p = of_zone(table, "Europe/Madrid").unwrap();
        assert_eq!((p.name.as_str(), p.query.as_str()), ("Madrid", ""));
        assert!((p.lat - 40.4).abs() < 0.001 && (p.lon + 3.6833).abs() < 0.001, "{p:?}");
        let p = of_zone(table, "America/New_York").unwrap();
        assert!(p.name == "New York" && (p.lat - 40.7142).abs() < 0.001 && (p.lon + 74.0064).abs() < 0.001, "{p:?}");
        assert_eq!(of_zone("", "America/Mexico_City"), Some(Place::cdmx()), "as it always was");
        assert_eq!(of_zone(table, "Etc/UTC"), None);
        assert!(["", "+", "1924", "+19", "+1924-", "+9924-09909"].iter().all(|t| coordinates(t).is_none() || *t == "+1924-"), "none of them panics");
        assert_eq!(urlencode("San José, CR"), "San%20Jos%C3%A9%2C%20CR");
        assert!(geocode_url("Córdoba, España").contains("name=C%C3%B3rdoba&count=10"));
        assert!(geocode_url("León").contains("name=Le%C3%B3n&count=1&"));
        assert_eq!(split_query("Lima,"), ("Lima".into(), None));
    }

    #[test]
    fn cache_is_only_reused_for_the_same_city() {
        let c = parse(SAMPLE).unwrap();
        let p = parse_geocode(GEO, "Córdoba").unwrap().unwrap();
        let v = topic_for(&c, 1, &p);
        assert_eq!(v["city"], "Córdoba");
        assert_eq!(cached_place(&v, "Córdoba"), Some(p));
        assert_eq!(cached_place(&v, " Córdoba "), cached_place(&v, "Córdoba"));
        assert_eq!(cached_place(&v, "Lima"), None);
        assert_eq!(cached_place(&v, ""), None);
        assert_eq!(cached_place(&json!({"temp": 3}), ""), Some(Place::builtin()));
        assert_eq!(cached_place(&json!({"temp": 3}), "Córdoba"), None);
    }

    #[test]
    fn rejects_errors_and_incomplete_bodies() {
        assert!(parse(r#"{"error":true,"reason":"Latitude must be in range"}"#).is_none());
        assert!(parse(r#"{"current":{"temperature_2m":10.0,"weather_code":0}}"#).is_none());
        assert!(parse("<html>502</html>").is_none());
        assert!(parse(
            r#"{"current":{"temperature_2m":-2.4,"apparent_temperature":-6,"weather_code":71}}"#
        )
        .is_some_and(|c| c.is_day && c.apparent == -6.0));
    }

    #[test]
    fn wmo_mapping() {
        crate::i18n::install(false);
        assert_eq!(describe(0, true), ("Despejado", ICON_SUNNY));
        assert_eq!(describe(0, false), ("Despejado", ICON_NIGHT));
        assert_eq!(
            describe(2, false),
            ("Parcialmente nublado", ICON_NIGHT_PARTLY_CLOUDY)
        );
        assert_eq!(describe(3, true).0, "Nublado");
        assert_eq!(describe(48, true).1, ICON_FOG);
        assert_eq!(describe(65, true), ("Lluvia intensa", ICON_POURING));
        assert_eq!(describe(95, false), ("Tormenta", ICON_LIGHTNING_RAINY));
        assert_eq!(describe(99, true).0, "Tormenta con granizo");
        assert_eq!(describe(42, true), ("Desconocido", ICON_CLOUDY));
        // Every documented WMO code has its own description.
        for code in [
            0, 1, 2, 3, 45, 48, 51, 53, 55, 56, 57, 61, 63, 65, 66, 67, 71, 73, 75, 77, 80, 81, 82,
            85, 86, 95, 96, 99,
        ] {
            assert_ne!(describe(code, true).0, "Desconocido", "code {code}");
        }
    }

    #[test]
    fn backoff_doubles_up_to_the_interval() {
        assert_eq!(backoff(1), Duration::from_secs(30));
        assert_eq!(backoff(2), Duration::from_secs(60));
        assert_eq!(backoff(5), Duration::from_secs(480));
        assert_eq!(backoff(6), INTERVAL);
        assert_eq!(backoff(100), INTERVAL);
    }

    #[test]
    fn any_answer_is_a_forecast_or_nothing() {
        for text in crate::garbage::texts_like(SAMPLE, 400) {
            parse(&text);
            forecast(&text);
            let _ = parse_geocode(&text, &text);
            split_query(&text);
            geocode_url(&text);
        }
    }
}
