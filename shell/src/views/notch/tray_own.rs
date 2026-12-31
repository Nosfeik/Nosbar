//! The bar's own icons among the tray's: Wi-Fi, Bluetooth and the sound. They
//! are items of the `tray` topic like the programs' (`gather`), called "wifi",
//! "bluetooth" and "sound" in `app`, so whatever hides, lists or moves icons
//! does it with these too. What they do is their own: a click opens their menu
//! and a right click turns the radio on and off, or mutes. The wheel over the
//! sound's is the volume.

use serde_json::{json, Value};

use super::super::{Msg, State};
use super::kit::{self as k, vstr};
use super::widgets::nets::{self, List};
use super::{bar, bar_tray, outputs, pop_tray, tray_drag, Act as Notch, Pop};
use crate::services::tray::Action;
use crate::settings::tr;
use crate::ui::{Align, Edges, Element, Font};

/// Their `service`: no program of the bus is called like this.
const SERVICE: &str = "nosbar";
/// blueman's applet: ours is there in its place while there is an adapter.
const BLUEMAN: &str = "blueman";

/// A filled one: Phosphor's outline is lost at this size.
const SHIELD: &str = "\u{f132}";
const BLUE: &str = "\u{f294}";

/// The fan grows while it connects.
const STEP: &str = "notch/tray_own/step";
const STEP_MS: u64 = 320;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Own {
    Wifi,
    Bluetooth,
    Sound,
}

impl Own {
    /// In the bar's order.
    pub const ALL: [Own; 3] = [Own::Wifi, Own::Bluetooth, Own::Sound];

    fn app(self) -> &'static str {
        match self {
            Self::Wifi => "wifi",
            Self::Bluetooth => "bluetooth",
            Self::Sound => "sound",
        }
    }
    fn title(self) -> &'static str {
        match self {
            Self::Wifi => "Wi-Fi",
            Self::Bluetooth => "Bluetooth",
            Self::Sound => tr("Sonido", "Sound"),
        }
    }
    fn pop(self) -> Pop {
        match self {
            Self::Wifi => Pop::Wifi,
            Self::Bluetooth => Pop::Bluetooth,
            Self::Sound => Pop::Sound,
        }
    }
    /// `bar_tray::key` of its item.
    fn key(self) -> String {
        format!("{SERVICE}/{}", self.app())
    }
    /// The one with this `bar_tray::key`.
    pub fn of(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|o| o.key() == key)
    }
}

/// It is one of ours, and takes no room from the programs'.
pub fn is(item: &Value) -> bool {
    vstr(item, "service") == SERVICE
}
/// The same for the `app` of an item.
pub fn named(app: &str) -> bool {
    Own::ALL.iter().any(|o| o.app() == app)
}

#[derive(Default)]
pub struct Model {
    /// Icons of programs that ours stand for.
    away: Vec<Value>,
    step: u32,
    stepping: bool,
}

// ---------------------------------------------------------------- what they show

/// An icon: its glyph and how it is drawn (`picture`), and what it says.
#[derive(Default)]
struct Look {
    glyph: &'static str,
    /// Over a pale fan: it is a signal.
    fan: bool,
    dim: bool,
    /// On its corner: the traffic goes by a VPN, the output by Bluetooth.
    mark: &'static str,
    tip: String,
    /// How it is: the icon moves when that changes, and not with the signal.
    is: i64,
}

fn look(st: &State, own: Own) -> Option<Look> {
    match own {
        Own::Wifi => wifi(st),
        Own::Bluetooth => bluetooth(st),
        Own::Sound => sound(st),
    }
}

fn wifi(st: &State) -> Option<Look> {
    let (w, net) = (st.topic("wifi"), &st.topic("sys")["network"]);
    let wired = net["type"] == "wired";
    // The other side bars have an icon for it already.
    if !bar_tray::pill() || w.is_null() || w["available"] == false && !wired {
        return None;
    }
    let vpns: Vec<&str> = k::items(&st.topic("vpn")["connections"]).iter().filter(|c| c["active"] == true).map(|c| vstr(c, "name")).collect();
    let mut look = match () {
        _ if wired => Look { glyph: k::g::ETHERNET, tip: "Ethernet".into(), is: 4, ..Look::default() },
        _ if w["enabled"] != true => Look { glyph: k::g::WIFI_SLASH, dim: true, tip: tr("Wi-Fi apagado", "Wi-Fi off").into(), ..Look::default() },
        _ if w["connecting"] == true => {
            let glyph = [k::g::WIFI_LOW, k::g::WIFI_MEDIUM, k::g::WIFI][st.notch.tray_own.step as usize % 3];
            Look { glyph, fan: true, tip: tr("Conectando", "Connecting").into(), is: 2, ..Look::default() }
        }
        _ if net["type"] == "wifi" => {
            let glyph = match vstr(net, "style") {
                "high" => k::g::WIFI,
                "medium" => k::g::WIFI_MEDIUM,
                _ => k::g::WIFI_LOW,
            };
            Look { glyph, fan: true, tip: vstr(net, "ssid").to_owned(), is: 3, ..Look::default() }
        }
        _ => Look { glyph: k::g::WIFI_X, dim: true, tip: tr("Sin conexión", "No connection").into(), is: 1, ..Look::default() },
    };
    look.mark = if vpns.is_empty() { "" } else { SHIELD };
    for name in vpns {
        look.tip += &format!(" · {name}");
    }
    Some(look)
}

fn bluetooth(st: &State) -> Option<Look> {
    let b = st.topic("bluetooth");
    if List::Bluetooth.on(st).is_none() || b.is_null() {
        return None;
    }
    let on: Vec<&Value> = k::items(&b["devices"]).iter().filter(|d| d["connected"] == true).collect();
    let busy = matches!(vstr(b, "doing"), "connect" | "pair");
    let (glyph, dim) = match () {
        _ if b["powered"] != true => (k::g::BLUETOOTH_SLASH, true),
        _ if busy => ([k::g::BLUETOOTH, k::g::BLUETOOTH_CONNECTED][st.notch.tray_own.step as usize % 2], false),
        _ if on.is_empty() => (k::g::BLUETOOTH, false),
        _ => (k::g::BLUETOOTH_CONNECTED, false),
    };
    let said = |d: &&Value| match d["battery"].as_i64() {
        Some(p) => format!("{} · {p}%", vstr(d, "name")),
        None => vstr(d, "name").to_owned(),
    };
    let tip = match () {
        _ if b["powered"] != true => tr("Bluetooth apagado", "Bluetooth off").into(),
        _ if on.is_empty() => "Bluetooth".into(),
        _ => on.iter().map(said).collect::<Vec<_>>().join(", "),
    };
    let is = if dim { 0 } else if busy { 1 } else { 2 + on.len() as i64 };
    Some(Look { glyph, dim, tip, is, ..Look::default() })
}

/// The output in use, by what it is.
fn sound(st: &State) -> Option<Look> {
    let v = st.topic("volume");
    let out = &v["output"];
    // A microphone alone has its menu too.
    if out.is_null() && v["mute"]["level"].is_null() {
        return None;
    }
    if out.is_null() || v["muted"] == true {
        let said = if out.is_null() { Own::Sound.title() } else { tr("Silenciado", "Muted") };
        return Some(Look { glyph: k::g::SPEAKER_X, dim: true, tip: said.into(), is: 1, ..Look::default() });
    }
    let glyph = outputs::icon(out);
    let mark = if out["bluetooth"] == true && glyph != k::g::BLUETOOTH { BLUE } else { "" };
    // Only the lists know what a monitor is called.
    let named = k::items(&st.topic("audio_devices")["sinks"]).iter().find(|d| out["kind"] == "hdmi" && d["name"] == out["id"]);
    let name = named.map_or(vstr(out, "name"), |d| vstr(d, "description"));
    let tip = format!("{name} · {:.0}%", v["level"].as_f64().unwrap_or(0.0));
    Some(Look { glyph, mark, tip, ..Look::default() })
}

/// The picture of an item of ours, `size` px. None: it isn't.
pub fn picture(icon: &Value, size: f32) -> Option<Element<Msg>> {
    let glyph = Some(vstr(icon, "glyph")).filter(|g| !g.is_empty())?;
    let mark = vstr(icon, "mark");
    // Bluetooth's is thin, and goes beside a smaller icon and not over it.
    let (own, part, wide, out, under) =
        if mark == BLUE { ((size * 0.9).round(), 0.6, size + 5.0, -2.0, -1.0) } else { (size, 0.5, size, -3.5, -2.5) };
    let e = if icon["fan"] == true { nets::fan(glyph, own) } else { k::glyph(glyph, own) };
    let e = e.with(|s| s.opacity = if icon["dim"] == true { 0.55 } else { 1.0 });
    let e = e.tells(format!("own/{}", vstr(icon, "own")), icon["is"].as_i64().unwrap_or(0));
    if mark.is_empty() {
        return Some(e);
    }
    let mark = k::glyph(mark, (size * part).round()).halign(Align::End).valign(Align::End).with(|s| {
        s.font = Some(Font::Nerd);
        s.margin = Edges::trbl(0.0, out, under, 0.0);
    });
    let e = e.halign(Align::Start);
    Some(crate::ui::overlay(vec![e, mark]).halign(Align::Center).valign(Align::Center).with(|s| {
        s.width = Some(wide);
        s.height = Some(size);
    }))
}

/// Put them in the `tray` topic, after the programs': at that end of the
/// pill they stay still when a program comes or goes.
fn gather(st: &mut State, fresh: bool) {
    let ours: Vec<(Own, Look)> = Own::ALL.into_iter().filter(|_| super::on()).filter_map(|o| Some((o, look(st, o)?))).collect();
    let m = &mut st.notch.tray_own;
    let away = std::mem::take(&mut m.away);
    let mut items: Vec<Value> = k::items(&st.topic("tray")["items"]).iter().filter(|i| !is(i)).cloned().collect();
    if !fresh {
        items.extend(away);
    }
    if ours.iter().any(|(o, _)| *o == Own::Bluetooth) {
        let (gone, left) = items.into_iter().partition(|i| vstr(i, "app") == BLUEMAN);
        (st.notch.tray_own.away, items) = (gone, left);
    }
    items.extend(ours.into_iter().map(|(o, l)| {
        json!({
            "service": SERVICE, "path": format!("/{}", o.app()), "id": o.app(), "app": o.app(), "title": o.title(), "tip": l.tip,
            "status": "Active", "attention": false, "icon": {"glyph": l.glyph, "fan": l.fan, "dim": l.dim, "mark": l.mark, "own": o.app(), "is": l.is},
        })
    }));
    if !st.topic("tray")["items"].is_null() || !items.is_empty() {
        st.topics.insert("tray", json!({ "items": items }));
    }
}

/// Before any other piece sees the topic.
pub fn topic(st: &mut State, name: &str) -> Vec<Msg> {
    if !matches!(name, "tray" | "wifi" | "vpn" | "bluetooth" | "sys" | "volume") {
        return Vec::new();
    }
    gather(st, name == "tray");
    if name != "tray" {
        // The one in the hand may be gone, or there is another one.
        tray_drag::topic(st, "tray");
    }
    step(st)
}
/// The bar is another one: it may have an icon of its own.
pub fn bar_changed(st: &mut State) {
    gather(st, false);
}

fn step(st: &mut State) -> Vec<Msg> {
    let on = st.topic("wifi")["connecting"] == true || matches!(vstr(st.topic("bluetooth"), "doing"), "connect" | "pair");
    let m = &mut st.notch.tray_own;
    if !on || m.stepping {
        return Vec::new();
    }
    m.stepping = true;
    vec![Msg::Arm(STEP, STEP_MS)]
}
pub fn timer(st: &mut State, id: &str) -> Vec<Msg> {
    if id != STEP {
        return Vec::new();
    }
    let m = &mut st.notch.tray_own;
    (m.stepping, m.step) = (false, m.step + 1);
    gather(st, false);
    step(st)
}

// ---------------------------------------------------------------- what they do

/// The piece of the bar the menu of one of them hangs from: its icon, or the
/// arrow it is behind. None = `p` is no menu of ours.
pub fn anchor(st: &State, p: Pop) -> Option<String> {
    let own = Own::ALL.into_iter().find(|o| o.pop() == p)?;
    let key = own.key();
    Some(match own {
        _ if bar_tray::split(st).0.iter().any(|i| bar_tray::key(i) == key) => format!("tray-{key}"),
        Own::Wifi if !bar_tray::pill() => "network".into(),
        _ => "tray".into(),
    })
}

/// What hangs from an icon of the tray, or from its arrow.
pub fn hung(st: &State, p: Pop) -> Option<String> {
    if p == Pop::Tray { Some(pop_tray::anchor(st)) } else { anchor(st, p) }
}

/// The open popup hangs from an icon of the pill and not from its arrow.
pub fn on_icon(st: &State) -> bool {
    super::pop(st).and_then(|p| hung(st, p)).is_some_and(|at| at.starts_with("tray-"))
}

/// A click on the icon `key`, or the wheel. None = it is a program's.
pub fn click(st: &mut State, key: &str, action: &Action) -> Option<Vec<Msg>> {
    let own = Own::of(key)?;
    Some(match action {
        Action::Activate => super::update(st, Notch::Pop(own.pop())),
        Action::Scroll(by) if own == Own::Sound => vec![bar::volume(*by > 0)],
        _ => Vec::new(),
    })
}

/// The right one.
pub fn flip(st: &State, key: &str) -> Option<Vec<Msg>> {
    let list = match Own::of(key)? {
        Own::Wifi => List::Wifi,
        Own::Bluetooth => List::Bluetooth,
        Own::Sound => return Some(vec![Msg::Run(vec!["volume".into(), "mute-toggle".into()])]),
    };
    let own = list.word();
    // A cable alone has nothing to turn off.
    let has = st.topic(own)["available"] != false || st.topic(own)["blocked"] == true;
    let word = if list.on(st) == Some(true) { "off" } else { "on" };
    Some(if has { vec![Msg::Run(vec![own.into(), word.into()])] } else { Vec::new() })
}
