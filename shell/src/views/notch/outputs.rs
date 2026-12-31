//! Where it can sound: what the player, the controls and the sound's menu
//! offer, for everything or for an app of its own. `sound.rs` does it and says
//! where each one is (`audio_devices`). The Bluetooth devices that are paired
//! but not connected are there too: one of them is connected first.

use serde_json::Value;

use super::super::{settings_p2 as p2, Msg, State};
use super::kit::{self as k, g, ic};
use super::widgets::nets;
use crate::settings::tr;
use crate::ui::{Align, Element, FontWeight};

/// Before the address of one that is not here, for `sound.rs`.
const AWAY: &str = "bluetooth:";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Is {
    Here,
    Away,
    /// It is being connected.
    Coming,
    /// It could not be; the code of the error.
    Failed,
}

#[derive(Clone, Debug)]
pub struct Choice {
    /// For `sound output` and `sound app-output`.
    pub to: String,
    pub icon: &'static str,
    pub name: String,
    pub is: Is,
}

impl Choice {
    /// Something that is not here yet is pale.
    pub fn pale(&self) -> f32 {
        if matches!(self.is, Is::Away | Is::Failed) { 0.55 } else { 1.0 }
    }
    /// The end of its row: how it goes. None = it is here, or it can be
    /// connected.
    pub fn end(&self, st: &State) -> Option<Element<Msg>> {
        match self.is {
            Is::Here | Is::Away => None,
            Is::Coming => Some(nets::turning(st, 14.0)),
            Is::Failed => {
                let code = k::vstr(&st.topic("bluetooth")["error"], "code");
                let e = k::label(nets::wrong(code), k::SMALL, FontWeight::Normal).valign(Align::Center);
                Some(e.with(|s| s.color = Some(k::red())).tooltip(p2::bt_error_text(code)))
            }
        }
    }
}

pub fn icon(device: &Value) -> &'static str {
    match k::vstr(device, "kind") {
        "headphones" => g::HEADPHONES,
        "hdmi" => ic::SOUND_SCREEN,
        "bluetooth" => g::BLUETOOTH,
        // The laptop's own, which `sound::called` names so: `name` in the
        // volume, `description` in the lists.
        _ if ["description", "name"].iter().any(|is| matches!(k::vstr(device, is), "Bocinas" | "Speakers")) => ic::SOUND_LAPTOP,
        _ => g::SPEAKER_HIFI,
    }
}

fn devices(st: &State) -> &[Value] {
    k::items(&st.topic("audio_devices")["sinks"])
}

/// The device called `name`, or the default one.
fn device<'a>(st: &'a State, name: &str) -> &'a Value {
    let find = |n: &str| devices(st).iter().find(|d| d["name"] == n);
    find(name).or_else(|| find(k::vstr(st.topic("audio_devices"), "default_sink"))).unwrap_or(&Value::Null)
}

/// The paired devices that sound, and are not here.
fn away(st: &State) -> Vec<Choice> {
    let b = st.topic("bluetooth");
    if b["powered"] != true {
        return Vec::new();
    }
    let one = |d: &Value| {
        let address = k::vstr(d, "address");
        let coming = b["busy"] == address && b["doing"] == "connect";
        let sounds = d["paired"] == true && k::vstr(d, "icon").starts_with("audio");
        // Connected, it takes a moment to be an output.
        let id = address.replace(':', "_");
        let here = d["connected"] == true && !coming || devices(st).iter().any(|s| k::vstr(s, "name").contains(&id));
        (sounds && !here && !address.is_empty()).then(|| Choice {
            to: format!("{AWAY}{address}"),
            icon: nets::device_icon(k::vstr(d, "icon")),
            name: k::vstr(d, "name").to_owned(),
            is: match () {
                _ if coming => Is::Coming,
                _ if b["error"]["address"] == address => Is::Failed,
                _ => Is::Away,
            },
        })
    };
    k::items(&b["devices"]).iter().filter_map(one).collect()
}

/// All there is to sound on, the ones that are here first, and which one is
/// in use.
pub fn all(st: &State) -> (Vec<Choice>, Option<usize>) {
    let here = |d: &Value| Choice { to: k::vstr(d, "name").into(), icon: icon(d), name: k::vstr(d, "description").into(), is: Is::Here };
    let now = &st.topic("audio_devices")["default_sink"];
    let at = devices(st).iter().position(|d| d["name"] == *now);
    (devices(st).iter().map(here).chain(away(st)).collect(), at)
}

/// The same for an app: before them, the default one, which follows the
/// system. With a single output that is the one there is. Nothing without
/// any.
pub fn choices(st: &State) -> Vec<Choice> {
    let list = devices(st);
    let Some(first) = list.first() else { return Vec::new() };
    let sink = |d| k::vstr(d, "name").split('#').next().unwrap_or("").to_owned();
    // Two ports of one card are not two outputs.
    let many = list.iter().any(|d| sink(d) != sink(first));
    let default = || Choice { to: "default".into(), icon: icon(device(st, "")), name: tr("Predeterminada", "Default").into(), is: Is::Here };
    many.then(default).into_iter().chain(all(st).0).collect()
}

/// The choice in use. `place`: an app or a player of `audio_devices`.
pub fn chosen(place: &Value, choices: &[Choice]) -> usize {
    let at = |to: &Value| choices.iter().position(|c| *to == c.to.as_str());
    let follows = choices.first().is_some_and(|c| c.to == "default").then_some(0);
    at(&place["output"]).or(follows).or_else(|| at(&place["sink"])).unwrap_or(0)
}

/// The device it sounds on now.
pub fn sounds_on<'a>(st: &'a State, place: &Value) -> &'a Value {
    device(st, k::vstr(place, "sink"))
}

/// Send `who` to one of the choices. `places`, its entries of the topic, say
/// so at once: the service takes a moment to read it all again.
pub fn send(st: &mut State, places: &[String], who: &str, to: &str) -> Msg {
    if let Some(a) = st.topics.get_mut("audio_devices").filter(|_| !to.starts_with(AWAY)) {
        port(a, to);
        let home = a["default_sink"].clone();
        let (output, sink) = if to == "default" { (Value::Null, home) } else { (to.into(), to.into()) };
        for at in places {
            if let Some(p) = a.pointer_mut(at) {
                (p["output"], p["sink"]) = (output.clone(), sink.clone());
            }
        }
    }
    Msg::Run(["sound", "app-output", who, to].map(str::to_owned).to_vec())
}

/// Everything sounds on `to`, or (`input`) that is the microphone.
pub fn prefer(st: &mut State, to: &str, input: bool) -> Msg {
    if let Some(a) = st.topics.get_mut("audio_devices").filter(|_| !to.starts_with(AWAY)) {
        port(a, to);
        a[if input { "default_source" } else { "default_sink" }] = to.into();
    }
    Msg::Run(["sound", if input { "input" } else { "output" }, to].map(str::to_owned).to_vec())
}

/// One card is on one port at a time: what sounds on it goes to this one.
fn port(a: &mut Value, to: &str) {
    let Some((sink, _)) = to.split_once('#') else { return };
    let go = |v: &mut Value, keys: [&str; 2]| {
        for key in keys {
            let same = v[key].as_str().and_then(|v| v.split_once('#')).is_some_and(|(s, _)| s == sink);
            if same {
                v[key] = to.into();
            }
        }
    };
    go(a, ["default_sink", "default_source"]);
    for app in a["apps"].as_array_mut().into_iter().flatten() {
        go(app, ["output", "sink"]);
    }
    for player in a["players"].as_object_mut().into_iter().flat_map(|p| p.values_mut()) {
        go(player, ["output", "sink"]);
    }
}

/// One of them is being connected.
pub fn coming(st: &State) -> bool {
    away(st).iter().any(|c| c.is == Is::Coming)
}

/// What is paired may have changed since the last time somebody looked.
pub fn look(st: &State) -> Option<Msg> {
    let there = st.topic("bluetooth")["available"] != false;
    there.then(|| Msg::Run(vec!["bluetooth".into(), "refresh".into()]))
}

/// The arrows of one that is on its way turn.
pub fn topic(st: &mut State, name: &str) -> Vec<Msg> {
    if name == "bluetooth" { nets::spin(st) } else { Vec::new() }
}
