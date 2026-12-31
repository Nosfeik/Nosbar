//! The devices: the user's own, what a search finds, and the question of one
//! that pairs.

use serde_json::Value;

use super::*;

const MOUSE: &str = "\u{e33a}";
const PAD: &str = "\u{e26e}";
const PHONE: &str = "\u{e1e0}";
const LAPTOP: &str = "\u{e586}";
const WATCH: &str = "\u{e4e6}";
const PRINTER: &str = "\u{e3dc}";
const PLUGGED: &str = "\u{eb5a}"; // plugs-connected
const VISIBLE: &str = "\u{e0f2}"; // broadcast
const AIRPLANE: &str = "\u{e002}";

pub fn device_icon(icon: &str) -> &'static str {
    match icon {
        i if i.starts_with("audio-head") => k::g::HEADPHONES,
        i if i.starts_with("audio") => k::g::SPEAKER_HIFI,
        "input-mouse" | "input-tablet" => MOUSE,
        "input-keyboard" => k::g::KEYBOARD,
        "input-gaming" => PAD,
        "phone" => PHONE,
        "computer" => LAPTOP,
        "watch" => WATCH,
        i if i.starts_with("printer") => PRINTER,
        _ => k::g::BLUETOOTH,
    }
}

fn battery(percent: i64) -> &'static str {
    match percent {
        80.. => k::g::BATTERY_FULL,
        50..=79 => "\u{e0c2}",
        20..=49 => "\u{e0c6}",
        _ => "\u{e0c4}",
    }
}

/// In a few words, for its row; `p2::bt_error_text` says it whole.
pub fn wrong(code: &str) -> &'static str {
    match code {
        "page_timeout" | "attempt_failed" | "timeout" => tr("No responde", "Not responding"),
        "refused" => tr("Rechazó la conexión", "Connection refused"),
        "key_missing" => tr("Hay que emparejarlo de nuevo", "Needs to be paired again"),
        "auth_failed" => tr("El código no coincide", "Wrong code"),
        "auth_canceled" => tr("Cancelado", "Canceled"),
        "in_progress" => tr("Ocupado", "Busy"),
        _ => tr("No se pudo", "Something went wrong"),
    }
}

/// Its sound output: the name, and whether it is the one in use.
fn output<'a>(st: &'a State, address: &str) -> Option<(&'a str, bool)> {
    let a = st.topic("audio_devices");
    let id = address.replace(':', "_");
    let sink = k::items(&a["sinks"]).iter().map(|s| k::vstr(s, "name")).find(|n| n.starts_with("bluez_output") && n.contains(&id))?;
    Some((sink, k::vstr(a, "default_sink") == sink))
}

/// The one that is connected is the chosen one of the list, as a network is.
/// With two or more none is: each is something that is on.
fn connected(b: &Value) -> Is {
    let many = k::items(&b["devices"]).iter().filter(|d| d["connected"] == true).count() > 1;
    if many { ON } else { IN_USE }
}

/// What a device is while there is `is` of the accent of one that is on among others that are: the
/// accent comes under words that are read already, and it goes before the row is the one in use
/// again. `alone`: it is on, and is the only one or was.
fn among(is: Is, alone: bool) -> Is {
    match is {
        Is::On(t) if t <= 0.0 => if_so(alone, IN_USE),
        _ => is,
    }
}

fn device(st: &State, b: &Value, d: &Value) -> Element<Msg> {
    let address = k::vstr(d, "address");
    let on = d["connected"] == true;
    let paired = d["paired"] == true;
    let id = format!("bt-{address}");
    let error = &b["error"];
    let says = if b["busy"].as_str() == Some(address) {
        Some(Says::Doing(match k::vstr(b, "doing") {
            "pair" => tr("Emparejando", "Pairing"),
            "disconnect" => tr("Desconectando", "Disconnecting"),
            "connect" => tr("Conectando", "Connecting"),
            _ => tr("Un momento", "One moment"),
        }))
    } else if error["address"].as_str() == Some(address) {
        let code = k::vstr(error, "code");
        Some(Says::Wrong(wrong(code), p2::bt_error_text(code).to_owned()))
    } else {
        None
    };
    let mut end = Vec::new();
    if let Some(p) = d["battery"].as_i64() {
        let parts = vec![small(battery(p)), k::label(format!("{p}%"), size::SMALL, FontWeight::Bold)];
        end.push(ui::row(parts).spacing(size::BETWEEN).valign(Align::Center));
    }
    // BlueZ also remembers some that never paired.
    let known = paired || d["class"] == "known";
    if !paired {
        end.push(p::dimmed(small(k::g::PLUS)));
    }
    let word = if on { "disconnect" } else if paired { "connect" } else { "pair" };
    let go = run(&["bluetooth", word, address]);
    let mut more = Vec::new();
    if known {
        let (icon, text) = match word {
            "disconnect" => (super::wifi::UNPLUG, tr("Desconectar", "Disconnect")),
            "connect" => (PLUGGED, tr("Conectar", "Connect")),
            _ => (k::g::PLUS, tr("Emparejar", "Pair")),
        };
        more.push(choice(format!("go-{id}"), icon, text, Vec::new(), go.clone()));
        if let Some((sink, false)) = output(st, address).filter(|_| on) {
            let text = tr("Usar como salida", "Use as output");
            more.push(choice(format!("out-{id}"), k::g::SPEAKER, text, Vec::new(), run(&["sound", "output", sink])));
        }
        let trusted = d["trusted"] == true;
        more.push(auto(&id, trusted, run(&["bluetooth", if trusted { "untrust" } else { "trust" }, address])));
        more.push(forget(st, &id, &["bluetooth", "forget", address]));
    }
    let icon = k::glyph(device_icon(k::vstr(d, "icon")), size::ROW_ICON);
    let click = b["busy"].is_null().then_some(go);
    let (many, first) = (connected(b) == ON, model(st).first.as_deref() == Some(address));
    let from = on && (first || !many);
    let is = among(turns_on(st, &id, on && many, from), from);
    let is = if many && on || model(st).parting { is } else { if_so(on, IN_USE) };
    entry(st, Row { id, icon, name: k::vstr(d, "name").to_owned(), says, end, is, up: on && first, under: !on, from, click, more })
}

/// The question of a device that pairs: its name, the code, yes and no.
fn question(st: &State, r: &Value) -> Option<Element<Msg>> {
    let id = r["id"].as_u64()?;
    let ids = id.to_string();
    let name = Some(k::vstr(r, "name")).filter(|n| !n.is_empty()).unwrap_or(k::vstr(r, "address"));
    let kind = k::vstr(r, "kind");
    let no = other(st, k::g::X, run(&["bluetooth", "agent", "reject", &ids]), tr("Cancelar", "Cancel"));
    let yes = |tip| go(st, k::g::CHECK, Some(run(&["bluetooth", "agent", "accept", &ids])), tip);
    let head = |end: Vec<Element<Msg>>| {
        let name = vec![k::glyph(k::g::BLUETOOTH, size::ROW_ICON), p::row_name(name)];
        let mut out = vec![ui::row(name).spacing(size::AIR).expand(true).with(|s| s.padding.left = size::AIR - 4.0)];
        out.extend(end);
        ui::row(out).spacing(size::BETWEEN).with(|s| s.height = Some(size::MAIN))
    };
    let code = |c: &str| {
        // In threes, as phones show it.
        let half = if c.len() == 6 && c.is_ascii() { format!("{} {}", &c[..3], &c[3..]) } else { c.to_owned() };
        k::label(half, 28.0, FontWeight::Bold).halign(Align::Center)
    };
    let rows = match kind {
        "confirm" => vec![head(vec![no, yes(tr("Emparejar", "Pair"))]), code(k::vstr(r, "code"))],
        "show_passkey" | "show_pin" => vec![head(vec![no]), code(k::vstr(r, "code"))],
        "service" => vec![head(vec![no, yes(tr("Permitir", "Allow"))]), p::dimmed(k::body(k::vstr(r, "service"))).halign(Align::Center)],
        "passkey" | "pin" => {
            let draft = p2::bt_code_draft(id);
            let send = (!draft.trim().is_empty()).then_some(Msg::Submit(p2::BT_CODE));
            let hint = if kind == "pin" { "PIN" } else { tr("Código", "Code") };
            let input = ui::input(p2::BT_CODE, draft, hint, |v| Msg::Input(p2::BT_CODE, v), send.clone());
            vec![head(vec![no]), field(st, input, vec![go(st, k::g::CHECK, send, tr("Emparejar", "Pair"))])]
        }
        _ => vec![head(vec![no, yes(tr("Emparejar", "Pair"))])],
    };
    Some(ui::column(rows).spacing(size::BETWEEN).transition("bt-question").with(|s| {
        s.radius = Radius::all(size::BOX_R + size::LINE + 4.0);
        if crate::theme::is_glass() {
            // A card, with the air that its line took.
            s.fill(crate::ui::Fill::well(k::thick()));
            s.padding = Edges::all(4.0 + size::LINE);
        } else {
            s.border_width = size::LINE;
            s.border_color = Some(k::accent());
            s.padding = Edges::all(4.0);
        }
        s.margin.bottom = size::BETWEEN - size::ROWS;
    }))
}

/// Others can find this computer, by its name.
fn visible(st: &State, b: &Value) -> Element<Msg> {
    let on = b["discoverable"] == true;
    let name = k::label(tr("Visible", "Visible"), size::NAME, FontWeight::Bold).valign(Align::Center);
    let alias = k::label(if on { k::vstr(b, "alias") } else { "" }, size::SMALL, FontWeight::Normal);
    let cells = vec![k::glyph(VISIBLE, size::ROW_ICON), name, p::dimmed(alias).valign(Align::Center).expand(true), p::switch("notch/bt-visible", on, true)];
    let msg = run(&["bluetooth", "discoverable", if on { "off" } else { "on" }]);
    p::row(ground(st), Is::Plain, size::MAIN, cells, msg).key("bt-visible").transition("bt-visible")
}

/// Why there is no list. None = there is.
fn blank(b: &Value) -> Option<(&'static str, &'static str)> {
    match () {
        _ if b.is_null() => Some((k::g::BLUETOOTH, tr("Buscando", "Scanning"))),
        _ if b["error"]["address"].is_null() && b["error"].is_object() && b["powered"] != true => {
            Some((k::g::BLUETOOTH_SLASH, tr("No se pudo encender", "Couldn't turn on")))
        }
        _ if b["blocked"] == true => Some((AIRPLANE, tr("Bloqueado", "Blocked"))),
        _ if b["available"] == false => Some((k::g::BLUETOOTH_SLASH, tr("Sin adaptador", "No adapter"))),
        _ if b["powered"] != true => Some((k::g::BLUETOOTH_SLASH, tr("Apagado", "Off"))),
        _ => None,
    }
}

pub(super) fn parts(st: &State) -> Parts {
    let b = st.topic("bluetooth");
    let over = question(st, &b["request"]);
    if let Some((icon, text)) = blank(b) {
        return Parts { over, rows: Rows::Blank(icon, text), under: None };
    }
    let all = steady(k::items(&b["devices"]), |d| k::vstr(d, "address"), &model(st).order, model(st).over);
    let (mut mine, mut others): (Vec<&Value>, Vec<&Value>) = all.into_iter().partition(|d| d["paired"] == true);
    // One that connects goes up to its place; beside another, once it has the accent.
    mine.sort_by_key(|d| d["connected"] != true || model(st).joining.iter().any(|j| j == k::vstr(d, "address")));
    others.retain(|d| d["unnamed"] != true || d["connected"] == true || d["class"] == "known");
    let mut rows: Vec<Element<Msg>> = mine.iter().map(|d| device(st, b, d)).collect();
    if !others.is_empty() {
        let mut name = part(tr("Disponibles", "Available"));
        name.transition_under = true;
        rows.push(name);
    }
    rows.extend(others.iter().map(|d| device(st, b, d)));
    if rows.is_empty() {
        let text = if busy(b) { tr("Buscando", "Scanning") } else { tr("Sin dispositivos", "No devices") };
        rows.push(k::empty(k::g::BLUETOOTH, text).transition("nets-blank").with(|s| s.min_height = Some(BLANK)));
    }
    rows.push(visible(st, b));
    Parts { over, rows: Rows::List(rows), under: None }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// A full accent says which one of several: there is one at most.
    #[test]
    fn two_connected_are_two_things_on() {
        let b = |on: [bool; 3]| json!({"devices": on.map(|c| json!({"connected": c}))});
        assert_eq!([[false, false, true], [true, false, true], [true; 3]].map(|on| connected(&b(on))), [IN_USE, ON, ON]);
    }

    /// The device that was alone keeps its row, and the one that joins it is the row that it was:
    /// what it goes up from. One that lets go has the accent for a while, and then nothing of it.
    #[test]
    fn a_device_that_joins_is_the_same_row() {
        let mut st = crate::views::ShellApp::new().st;
        let b = |on: [bool; 3]| json!({"powered": true, "available": true, "devices": on.iter().enumerate().map(|(i, c)| json!({"address": format!("{i}"), "name": "d", "paired": true, "connected": c})).collect::<Vec<_>>()});
        st.topics.insert("bluetooth", b([false; 3]));
        super::super::enter(&mut st, List::Bluetooth, POP);
        let mut comes = |on: [bool; 3]| {
            st.topics.insert("bluetooth", b(on));
            let out = super::super::topic(&mut st, "bluetooth");
            let (first, parting) = (model(&st).first.clone(), model(&st).parting);
            // Beside another it waits where it is for its accent.
            assert_eq!(model(&st).joining.len(), usize::from(out.iter().any(|m| matches!(m, Msg::Arm(id, _) if *id == JOINS))));
            assert_eq!(super::super::timer(&mut st, JOINS).len(), usize::from(first.is_some() && !parting && on.iter().filter(|c| **c).count() > 1));
            assert!(model(&st).joining.is_empty() && super::super::timer(&mut st, JOINS).is_empty());
            (first, parting, out.iter().any(|m| matches!(m, Msg::Arm(id, _) if *id == PARTS)), super::super::timer(&mut st, PARTS).len())
        };
        assert_eq!(comes([false, true, false]), (Some("1".into()), false, false, 0));
        assert_eq!(comes([true, true, false]), (Some("1".into()), false, false, 0));
        assert_eq!(comes([false, true, false]), (Some("1".into()), true, true, 1));
        // The first one lets go: the other one is as it was.
        assert_eq!(comes([false, true, true]), (Some("1".into()), false, false, 0));
        assert_eq!(comes([false, false, true]), (None, true, true, 1));
        assert_eq!(comes([false; 3]), (None, false, false, 0));
        assert_eq!([among(Is::On(0.0), true), among(Is::On(0.0), false), among(Is::On(0.4), true)], [IN_USE, Is::Plain, Is::On(0.4)]);
    }

    #[test]
    fn batteries_have_their_icon() {
        assert_eq!(battery(100), k::g::BATTERY_FULL);
        assert_eq!(battery(5), "\u{e0c4}");
    }

    #[test]
    fn each_state_says_why_there_is_no_list() {
        let says = |v: Value| blank(&v).map(|b| b.1);
        assert_eq!(says(json!({"available": true, "powered": true})), None);
        assert_eq!(says(json!({"available": true, "powered": false})), Some(tr("Apagado", "Off")));
        assert_eq!(says(json!({"available": false})), Some(tr("Sin adaptador", "No adapter")));
        // Some radios leave the bus while they are blocked.
        assert_eq!(says(json!({"available": false, "blocked": true})), Some(tr("Bloqueado", "Blocked")));
        let failed = json!({"available": true, "powered": false, "error": {"code": "blocked", "address": null}});
        assert_eq!(says(failed), Some(tr("No se pudo encender", "Couldn't turn on")));
    }

    #[test]
    fn the_output_of_a_device_is_the_one_with_its_address() {
        let mut st = crate::views::ShellApp::new().st;
        st.topics.insert("audio_devices", json!({"default_sink": "alsa", "sinks": [{"name": "alsa"}, {"name": "bluez_output.AA_BB.1"}]}));
        assert_eq!(output(&st, "AA:BB"), Some(("bluez_output.AA_BB.1", false)));
        assert_eq!(output(&st, "AA:CC"), None);
    }
}
