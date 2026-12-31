//! Pildora: the network page of quick settings. `quicksettings` puts these
//! rows in its card in place of the controls: Wi-Fi (with the password
//! prompt inline), the paired Bluetooth devices and the audio outputs.
//! Same messages, keys and row names (`wifi-<ssid>`) as the other styles,
//! so the page and its rows move the same way.

use serde_json::Value;

use super::super::{settings_p2, Msg, State};
use super::kit::{self, items, run, vbool, vstr};
use super::tokens as t;
use super::widgets as w;
use crate::settings::tr;
use crate::ui::{self, Align, Edges, Element, FontWeight, Radius};

/// `State::ui` key: show the password in clear (starts with the window name,
/// so reopening quick settings hides it again).
const EYE_KEY: &str = "quicksettings_wifi_eye_pl";
const ROW_H: f32 = 48.0;
const LIST_MAX: f32 = 5.0 * ROW_H + 4.0 * 4.0;

/// Rows of the page; `quicksettings` puts them in its card.
pub fn view(st: &State) -> Vec<Element<Msg>> {
    let wifi = st.topic("wifi");
    let asking = wifi["need_password"].is_string();
    if !asking {
        // Prompt gone (cancelled, sent, closed): drop what was typed.
        settings_p2::password_draft(false);
    }
    let mut rows = vec![header(wifi), networks(st, wifi)];
    if let Some(bt) = bluetooth(st) {
        rows.push(bt);
    }
    if let Some(out) = outputs(st) {
        rows.push(out);
    }
    rows
}

/// Back, the title, scan and the radio switch.
fn header(wifi: &Value) -> Element<Msg> {
    let enabled = vbool(wifi, "enabled");
    let scanning = vbool(wifi, "scanning");
    let scan = w::circle_button(
        "qs_wifi_scan",
        kit::ARROW_CLOCKWISE,
        36.0,
        t::ICON_SMALL,
        scanning.then(t::accent_soft),
        if enabled && !scanning { run(&["wifi", "scan"]) } else { Msg::SetUi("qs_wifi_noop", 0) },
    )
    .tooltip(if scanning { tr("Buscando…", "Scanning…") } else { tr("Buscar redes", "Scan") });
    ui::row(vec![
        w::circle_button("qs_wifi_back", kit::ARROW_LEFT, 36.0, t::ICON, None, Msg::WifiMenu(false)),
        w::line("Wi-Fi", t::TITLE, FontWeight::Medium).valign(Align::Center).expand(true).with(|s| s.margin.left = 4.0),
        scan,
        switch("qs_wifi_radio", if enabled { w::WIFI } else { w::WIFI_SLASH }, enabled, run(&["wifi", "toggle"])),
    ])
    .spacing(8.0)
}

/// On = accent pill, off = surface circle (the 12a's rule), 36 px tall.
fn switch(key: &'static str, glyph: &str, on: bool, msg: Msg) -> Element<Msg> {
    let (fill, ink) = if on { (t::accent(), t::on_accent()) } else { (t::surface(), t::text()) };
    ui::row(vec![w::icon(glyph, t::ICON_SMALL).expand(true)])
        .with(|s| {
            s.width = Some(if on { 56.0 } else { 36.0 });
            s.height = Some(36.0);
            s.radius = Radius::all(18.0);
            s.background = Some(fill);
            s.color = Some(ink);
        })
        .valign(Align::Center)
        .on_click(msg)
        .key(key)
        .transition(format!("{key}-pill"))
}

/// Title of a section with an optional control at the end.
fn section(title: &str, end: Option<Element<Msg>>) -> Element<Msg> {
    let mut children = vec![kit::dim(w::line(title, t::BODY, FontWeight::Medium)).valign(Align::Center).expand(true)];
    children.extend(end);
    ui::row(children).with(|s| {
        s.padding = Edges::trbl(4.0, 0.0, 0.0, 4.0);
        s.min_height = Some(28.0);
    })
}

/// A row of the page: icon, text (and a line under it), what goes at the
/// end. `on` = the one in use (accent-soft).
fn item(key: String, glyph: &str, text: &str, sub: Option<&str>, end: Vec<Element<Msg>>, on: bool) -> Element<Msg> {
    let mut texts = vec![w::line(text, t::BODY, if on { FontWeight::Medium } else { FontWeight::Normal })];
    if let Some(sub) = sub.filter(|s| !s.is_empty()) {
        texts.push(kit::dim(w::line(sub, t::TINY, FontWeight::Normal)));
    }
    let mut children = vec![
        w::icon(glyph, t::ICON).valign(Align::Center),
        ui::column(texts).spacing(1.0).valign(Align::Center).expand(true),
    ];
    children.extend(end.into_iter().map(|e| e.valign(Align::Center)));
    ui::row(children).spacing(12.0).key(key).with(|s| {
        s.min_height = Some(ROW_H - 8.0);
        s.padding = Edges::vh(4.0, 12.0);
        s.radius = Radius::all(kit::ROW_RADIUS);
        if on {
            s.background = Some(t::accent_soft());
        }
    })
}

fn clickable(e: Element<Msg>, msg: Option<Msg>) -> Element<Msg> {
    match msg {
        Some(m) => kit::row_states(e).on_click(m),
        None => e,
    }
}

fn level(signal: i64) -> &'static str {
    match signal {
        s if s >= 67 => w::WIFI,
        s if s >= 40 => w::WIFI_MEDIUM,
        s if s >= 15 => w::WIFI_LOW,
        _ => kit::WIFI_NONE,
    }
}

fn networks(st: &State, wifi: &Value) -> Element<Msg> {
    let nets = items(&wifi["networks"]);
    let empty = |glyph: &str| kit::empty(glyph).key("qs_wifi_empty").with(|s| s.min_height = Some(120.0));
    if wifi.is_null() || (nets.is_empty() && vbool(wifi, "scanning")) {
        return empty(w::WIFI);
    }
    if !vbool(wifi, "available") || !vbool(wifi, "enabled") || nets.is_empty() {
        return empty(w::WIFI_SLASH);
    }
    let busy = !wifi["busy"].is_null();
    let rows = super::super::wifi_menu::steady(nets).into_iter().take(40).map(|n| network(st, wifi, n, busy)).collect();
    let list = ui::column(rows).spacing(4.0);
    let h = (nets.len().min(40) as f32 * (ROW_H + 4.0)).min(LIST_MAX);
    ui::scroll("quicksettings_wifi_list", list).with(|s| s.max_height = Some(h.max(ROW_H)))
}

fn network(st: &State, wifi: &Value, n: &Value, busy: bool) -> Element<Msg> {
    let ssid = vstr(n, "ssid");
    let uuid = vstr(n, "uuid");
    let active = vbool(n, "active");
    let is = |k: &str| wifi[k].as_str().is_some_and(|v| v == ssid || (!uuid.is_empty() && v == uuid));
    let asking = wifi["need_password"].as_str() == Some(ssid);
    let state = if wifi["busy"].as_str() == Some(ssid) {
        Some(tr("Conectando…", "Connecting…"))
    } else if !uuid.is_empty() && wifi["busy"].as_str() == Some(uuid) {
        Some(tr("Desconectando…", "Disconnecting…"))
    } else {
        None
    };
    let mut end = Vec::new();
    if vbool(n, "secure") {
        end.push(kit::dim(w::icon(w::LOCK, t::ICON_SMALL)));
    }
    if is("failed") {
        end.push(
            w::icon(kit::WARNING, t::ICON_SMALL)
                .key(format!("qs_wifi_failed_{ssid}"))
                .tooltip(vstr(wifi, "error").to_owned()),
        );
    } else if active && !uuid.is_empty() && !busy {
        end.push(
            w::circle_button(format!("qs_wifi_down_{ssid}"), kit::PLUGS, 32.0, t::ICON_SMALL, None, run(&["wifi", "disconnect", uuid]))
                .tooltip(tr("Desconectar", "Disconnect")),
        );
    }
    let click = if asking {
        Some(run(&["wifi", "cancel"]))
    } else if !active && !busy {
        Some(run(&["wifi", "connect", ssid]))
    } else {
        None
    };
    let signal = n["signal"].as_i64().unwrap_or(0);
    let head = clickable(item(format!("qs_wifi_net_{ssid}"), level(signal), ssid, state, end, active), click);
    let mut col = vec![head];
    if asking {
        col.push(password(st));
    }
    ui::column(col).spacing(4.0).transition(format!("wifi-{ssid}"))
}

/// Password field, eye and Connect under the network that asked for it.
fn password(st: &State) -> Element<Msg> {
    use settings_p2::PASSWORD;
    let draft = settings_p2::password_draft(true);
    let ok = draft.chars().count() >= 8;
    let show = st.ui(EYE_KEY) != 0;
    let field = ui::input(PASSWORD, draft, tr("Contraseña", "Password"), |v| Msg::Input(PASSWORD, v), ok.then_some(Msg::Submit(PASSWORD)))
        .masked(!show)
        .with(|s| {
            s.height = Some(40.0);
            s.padding = Edges::vh(0.0, 16.0);
            s.radius = Radius::all(20.0);
            s.background = Some(t::surface());
            s.font_size = Some(t::BODY);
        })
        .valign(Align::Center)
        .expand(true);
    let eye = w::circle_button(
        "qs_wifi_eye",
        if show { kit::EYE_SLASH } else { kit::EYE },
        40.0,
        t::ICON_SMALL,
        None,
        Msg::SetUi(EYE_KEY, if show { 0 } else { 1 }),
    );
    let mut connect = kit::pill_button("qs_wifi_connect", None, tr("Conectar", "Connect"), true, Msg::Submit(PASSWORD));
    if !ok {
        connect = connect.with(|s| s.opacity = 0.4);
        connect.on_click = None;
        connect.hover = None;
        connect.pressed = None;
    }
    ui::row(vec![field, eye, connect]).spacing(6.0).with(|s| s.padding = Edges::trbl(0.0, 0.0, 4.0, 0.0))
}

/// Paired devices (connected first) and the adapter's switch. None without
/// an adapter.
fn bluetooth(st: &State) -> Option<Element<Msg>> {
    let bt = st.topic("bluetooth");
    if !vbool(bt, "available") {
        return None;
    }
    let powered = vbool(bt, "powered");
    let switch = switch(
        "qs_wifi_bt_power",
        if powered { w::BLUETOOTH } else { w::BLUETOOTH_SLASH },
        powered,
        run(&["bluetooth", if powered { "off" } else { "on" }]),
    );
    let mut rows = vec![section("Bluetooth", Some(switch))];
    if powered {
        let busy = vstr(bt, "busy");
        let mut devs: Vec<&Value> = items(&bt["devices"]).iter().filter(|d| vbool(d, "paired") || vbool(d, "connected")).collect();
        devs.sort_by_key(|d| !vbool(d, "connected"));
        for d in devs.into_iter().take(4) {
            let addr = vstr(d, "address");
            let connected = vbool(d, "connected");
            let glyph = match vstr(d, "icon") {
                i if i.contains("audio") || i.contains("headset") || i.contains("headphone") => kit::HEADPHONES,
                i if i.contains("input") || i.contains("keyboard") || i.contains("mouse") => kit::KEYBOARD,
                _ => kit::BLUETOOTH_CONNECTED,
            };
            let sub = if busy == addr {
                Some(tr("Conectando…", "Connecting…").to_owned())
            } else {
                d["battery"].as_i64().filter(|_| connected).map(|b| crate::i18n::percent(b as f64))
            };
            let row = item(format!("qs_wifi_bt_{addr}"), glyph, vstr(d, "name"), sub.as_deref(), Vec::new(), connected);
            let op = if connected { "disconnect" } else { "connect" };
            rows.push(clickable(row, busy.is_empty().then(|| run(&["bluetooth", op, addr]))).transition(format!("bt-{addr}")));
        }
    }
    Some(ui::column(rows).spacing(4.0))
}

/// The sound outputs; the default one in accent-soft.
fn outputs(st: &State) -> Option<Element<Msg>> {
    let a = st.topic("audio_devices");
    let sinks = items(&a["sinks"]);
    if sinks.is_empty() {
        return None;
    }
    let default = vstr(a, "default_sink");
    let mut rows = vec![section(tr("Salida de audio", "Sound output"), None)];
    for d in sinks.iter().take(4) {
        let name = vstr(d, "name");
        let on = name == default;
        let glyph = if vbool(d, "bluetooth") { kit::HEADPHONES } else { kit::SPEAKER_HIFI };
        let text = match vstr(d, "description") {
            "" => name,
            desc => desc,
        };
        let row = item(format!("qs_wifi_out_{name}"), glyph, text, None, Vec::new(), on);
        rows.push(clickable(row, (!on).then(|| run(&["sound", "output", name]))));
    }
    Some(ui::column(rows).spacing(4.0))
}
