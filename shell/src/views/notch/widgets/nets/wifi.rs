//! The networks: the cable, the one in use, the rest by signal, and the VPNs.

use serde_json::Value;

use super::*;

const NONE: &str = "\u{e4f0}";
pub(super) const UNPLUG: &str = k::g::PLUGS;

pub fn level(signal: i64) -> &'static str {
    match signal {
        67.. => k::g::WIFI,
        40..=66 => k::g::WIFI_MEDIUM,
        15..=39 => k::g::WIFI_LOW,
        _ => NONE,
    }
}

/// A `level` over the whole fan, so a weak one is not a lost dot.
pub fn fan(level: &str, size: f32) -> Element<Msg> {
    let part = |g: &str| k::glyph(g, size);
    // Under all of it there is nothing to see, and on glass it would leave its shade.
    let rest = (level != k::g::WIFI || !crate::theme::is_glass()).then(|| part(k::g::WIFI).with(|s| s.opacity = 0.28));
    ui::overlay(rest.into_iter().chain([part(level)]).collect()).valign(Align::Center)
}

fn network(st: &State, w: &Value, n: &Value) -> Element<Msg> {
    let (ssid, uuid) = (k::vstr(n, "ssid"), k::vstr(n, "uuid"));
    let active = n["active"] == true;
    let saved = n["saved"] == true && !uuid.is_empty();
    let is = |key: &str| w[key].as_str().is_some_and(|v| v == ssid || (!uuid.is_empty() && v == uuid));
    let asking = w["need_password"].as_str() == Some(ssid);
    let id = format!("wifi-{ssid}");
    let says = match () {
        _ if is("busy") && active => Some(Says::Doing(tr("Un momento", "One moment"))),
        _ if is("busy") => Some(Says::Doing(tr("Conectando", "Connecting"))),
        _ if is("failed") && !active => Some(Says::Wrong(tr("No se pudo conectar", "Couldn't connect"), k::vstr(w, "error").to_owned())),
        _ => None,
    };
    let mut end = Vec::new();
    if n["secure"] == true && !active {
        // A saved one has its key already.
        let icon = if n["saved"] == true { k::g::KEY } else { k::g::LOCK_SIMPLE };
        end.push(p::dimmed(small(icon)));
    }
    let click = match (asking, active, w["busy"].is_null()) {
        (true, ..) => Some(run(&["wifi", "cancel"])),
        (_, true, _) if saved => Some(act(Act::More(id.clone()))),
        (_, false, true) => Some(run(&["wifi", "connect", ssid])),
        _ => None,
    };
    let mut more = Vec::new();
    if saved && !asking {
        if active {
            more.push(choice(format!("drop-{id}"), UNPLUG, tr("Desconectar", "Disconnect"), Vec::new(), run(&["wifi", "disconnect", uuid])));
        }
        let on = n["auto"] == true;
        more.push(auto(&id, on, run(&["wifi", "autoconnect", uuid, if on { "off" } else { "on" }])));
        more.push(forget(st, &id, &["wifi", "forget", uuid]));
    }
    let icon = fan(level(n["signal"].as_i64().unwrap_or(0)), size::ROW_ICON);
    let head = entry(st, Row { id: id.clone(), icon, name: ssid.to_owned(), says, end, is: if_so(active, IN_USE), up: active, under: false, from: false, click, more });
    if !asking {
        return head;
    }
    let draft = p2::password_draft(true);
    let send = (draft.chars().count() >= 8).then_some(Msg::Submit(p2::PASSWORD));
    let eye = model(st).eye;
    let input = ui::input(p2::PASSWORD, draft, tr("Contraseña", "Password"), |v| Msg::Input(p2::PASSWORD, v), send.clone())
        .masked(!eye);
    let (icon, tip) = if eye { (k::g::EYE_SLASH, tr("Ocultar", "Hide")) } else { (k::g::EYE, tr("Mostrar", "Show")) };
    let end = vec![other(st, icon, act(Act::Eye), tip), go(st, k::g::CHECK, send, tr("Conectar", "Connect"))];
    ui::column(vec![head, field(st, input, end).transition("wifi-password")]).spacing(size::ROWS)
}

/// The cable, while the network goes by it.
fn cable(st: &State) -> Option<Element<Msg>> {
    let iface = k::vstr(&st.topic("sys")["network"], "iface");
    super::super::quick::wired(st).then(|| {
        let end = vec![k::label(iface, size::SMALL, FontWeight::Normal).valign(Align::Center)];
        let icon = k::glyph(k::g::ETHERNET, size::ROW_ICON);
        entry(st, Row { id: "net-cable".into(), icon, name: "Ethernet".into(), says: None, end, is: IN_USE, up: true, under: false, from: false, click: None, more: Vec::new() })
    })
}

fn vpn(st: &State, v: &Value, c: &Value) -> Element<Msg> {
    let (name, uuid) = (k::vstr(c, "name"), k::vstr(c, "uuid"));
    let on = c["active"] == true;
    let says = match () {
        _ if v["busy"].as_str() == Some(uuid) && on => Some(Says::Doing(tr("Desconectando", "Disconnecting"))),
        _ if v["busy"].as_str() == Some(uuid) => Some(Says::Doing(tr("Conectando", "Connecting"))),
        _ if st.topic("wifi")["failed"].as_str() == Some(uuid) => {
            Some(Says::Wrong(tr("No se pudo conectar", "Couldn't connect"), k::vstr(v, "error").to_owned()))
        }
        _ => None,
    };
    let click = v["busy"].is_null().then(|| run(&["vpn", if on { "down" } else { "up" }, uuid]));
    // More than one can be on at once.
    let icon = k::glyph(k::ic::VPN, size::ROW_ICON).with(|s| s.color = (on && !crate::theme::is_glass()).then(k::accent_glyph));
    let id = format!("vpn-{uuid}");
    let is = turns_on(st, &id, on, false);
    entry(st, Row { id, icon, name: name.to_owned(), says, end: Vec::new(), is, up: false, under: false, from: false, click, more: Vec::new() })
}

/// The VPNs NetworkManager has, under the networks however many there are.
fn vpns(st: &State) -> Option<Element<Msg>> {
    let v = st.topic("vpn");
    let all = k::items(&v["connections"]);
    let rows: Vec<Element<Msg>> = all.iter().map(|c| vpn(st, v, c)).collect();
    let line = k::hline().with(|s| s.margin = Edges::trbl(size::BETWEEN, size::ENDS, 0.0, size::ENDS));
    let rows = ui::column(rows).rows().spacing(size::ROWS).with(|s| s.padding.top = size::ROWS + size::BETWEEN);
    // The first ones; the rest scroll. The menu says so with half a row, the
    // dashboard with whole ones and the bar at the side.
    let (key, gap) = ("notch/nets/vpn", ui::whole(size::ROWS));
    let step = ui::whole(ROW) + gap;
    let tall = |shown: f32| Some(ui::whole(size::ROWS + size::BETWEEN) + shown * step - if shown.fract() == 0.0 { gap } else { 0.0 });
    let list = if ground(st) == Over::Window {
        let shown = if all.len() > 3 { 2.5 } else { all.len() as f32 };
        ui::scroll_bar(key, rows, Color::TRANSPARENT, k::line()).with(|s| s.height = tall(shown))
    } else {
        super::super::rolls(key, rows).with(|s| s.height = tall(all.len().min(2) as f32))
    };
    (!all.is_empty()).then(|| ui::column(vec![line, list]).transition("nets-vpns"))
}

pub(super) fn parts(st: &State) -> Parts {
    let w = st.topic("wifi");
    if !w["need_password"].is_string() {
        // Cancelled, sent or closed: what was typed goes.
        p2::password_draft(false);
    }
    let nets = k::items(&w["networks"]);
    let over = cable(st);
    let rows = if w["available"] == false {
        // Only what is plugged in, or nothing at all.
        if over.is_some() { Rows::Nothing } else { Rows::Blank(k::g::WIFI_X, tr("Sin conexión", "No connection")) }
    } else if w["enabled"] != true && !w.is_null() {
        Rows::Blank(k::g::WIFI_SLASH, tr("Apagado", "Off"))
    } else if nets.is_empty() {
        let text = if busy(w) || w.is_null() { tr("Buscando", "Scanning") } else { tr("Sin redes", "No networks") };
        Rows::Blank(k::g::WIFI, text)
    } else {
        let mut rows = steady(nets, |n| k::vstr(n, "ssid"), &model(st).order, model(st).over);
        // The one in use goes first, also when it is another one.
        rows.sort_by_key(|n| n["active"] != true);
        Rows::List(rows.into_iter().take(40).map(|n| network(st, w, n)).collect())
    };
    Parts { over, rows, under: vpns(st) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn levels_have_their_icon() {
        assert_eq!(level(100), k::g::WIFI);
        assert_eq!(level(40), k::g::WIFI_MEDIUM);
        assert_eq!(level(15), k::g::WIFI_LOW);
        assert_eq!(level(0), NONE);
    }
}
