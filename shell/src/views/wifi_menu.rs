//! Quick settings → Wi-Fi: the network list inside the same panel.
//!
//! A click on the «Red» tile or on the bar's network icon shows it
//! (`Msg::WifiMenu(true)`, `Msg::WifiList`); a right click on either turns
//! the radio on or off (`wifi toggle`). The back arrow or Escape go back to
//! the quick controls. Pages, rows and the password field move with view
//! transitions (`ui::transition`): every row is named `wifi-<ssid>`. While it is on screen the network service keeps the lists fresh
//! (`network::watch_menu`). A click on a network runs `wifi connect SSID`:
//! saved and open networks connect at once, a new secured one asks for the
//! password inline. The field is the one of Ajustes → Red
//! (`settings_p2::PASSWORD`, same buffer, same submit), so the password only
//! lives on the UI thread until it goes to `network::connect_with_password`.

use std::cell::Cell;
use std::time::Instant;

use super::qsnoti::{button, label, ph, run};
use super::{settings_p2, Msg, State};
use crate::settings::tr;
use crate::theme::{self, fg};
use crate::ui::{self, Align, Edges, Element, FontWeight, Kind, Radius, Style};
use serde_json::Value;

/// What it is called where a menu goes by its name (`notch::instead`).
pub(super) const NAME: &str = "wifi_menu";
/// `State::ui` key: the list is shown instead of the quick controls. It
/// starts with the window name, so reopening quick settings resets it.
pub(super) const OPEN: &str = "quicksettings_wifi";
/// `State::ui` key: the password shows in clear while it holds the number
/// of the current prompt (`prompt_number`), so a new prompt starts hidden.
const EYE: &str = "quicksettings_wifi_eye";

// Phosphor-Bold, checked against the font's GSUB ligatures.
const BACK: &str = "\u{e058}"; // arrow-left
const SCAN: &str = "\u{e094}"; // arrows-clockwise
const LOCK: &str = "\u{e2fa}";
const CHECK: &str = "\u{e182}";
const WARNING: &str = "\u{e4e0}";
const DISCONNECT: &str = "\u{eb56}"; // plugs
const EYE_ON: &str = "\u{e220}";
const EYE_OFF: &str = "\u{e224}";
const WIFI_SLASH: &str = "\u{e4f2}";
const WIFI: &str = "\u{e4ea}";
/// wifi-none, -low, -medium, -high.
const LEVELS: [&str; 4] = ["\u{e4f0}", "\u{e4ec}", "\u{e4ee}", "\u{e4ea}"];

/// One turn of the scan icon.
const TURN_MS: f32 = 900.0;

thread_local! {
    /// The scan icon turns: (since, scan ended at). It finishes its turn
    /// once the scan is over.
    static SPIN: Cell<Option<(Instant, Option<Instant>)>> = const { Cell::new(None) };
    /// The list was on screen at the last `sync`.
    static WATCHING: Cell<bool> = const { Cell::new(false) };
    /// (a prompt was open at the last view, prompts seen so far).
    static PROMPT: Cell<(bool, i64)> = const { Cell::new((false, 0)) };
    /// SSIDs in the order the open list shows them (`steady`).
    static ORDER: std::cell::RefCell<Vec<String>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// The networks in the order the list already shows: a scan that comes
/// in while it is open does not reorder the rows under the pointer. New
/// ones go at the end and gone ones leave; the list sorts again (by the
/// service: the active one first, then by signal) the next time it opens.
pub(super) fn steady(nets: &[Value]) -> Vec<&Value> {
    let ssid = |n: &Value| n["ssid"].as_str().unwrap_or("").to_owned();
    ORDER.with(|o| {
        let mut order = o.borrow_mut();
        let mut out: Vec<&Value> = order.iter().filter_map(|s| nets.iter().find(|n| ssid(n) == *s)).collect();
        out.extend(nets.iter().filter(|n| !order.contains(&ssid(n))));
        *order = out.iter().map(|n| ssid(n)).collect();
        out
    })
}

/// Number of the password prompt on screen: it goes up each time one opens.
fn prompt_number(open: bool) -> i64 {
    PROMPT.with(|p| {
        let (was, n) = p.get();
        let n = if open && !was { n + 1 } else { n };
        p.set((open, n));
        n
    })
}

/// The list is on screen: quick settings is open on it.
pub(super) fn is_open(st: &State) -> bool {
    st.open.contains("quicksettings") && st.ui(OPEN) != 0
}

/// The radio is off (known from the last `wifi` topic) and no cable is in
/// use: the bar icon and the «Red» tile say so.
pub(super) fn radio_off(st: &State) -> bool {
    st.topic("wifi")["enabled"] == false && st.topic("sys")["network"]["type"] != "wired"
}

/// Angle of the scan icon at `now`, None when still. Viewed every frame
/// meanwhile (`App::animating`).
fn spin_angle(scanning: bool, now: Instant) -> Option<f32> {
    SPIN.with(|c| {
        let s = match (c.get(), scanning) {
            (None, true) => Some((now, None)),
            (Some((since, None)), false) => Some((since, Some(now))),
            (Some((since, Some(_))), true) => Some((since, None)),
            (s, _) => s,
        };
        let turns = |t: Instant| t.saturating_duration_since(s.map_or(now, |s| s.0)).as_secs_f32() * 1000.0 / TURN_MS;
        let angle = s.and_then(|(_, end)| {
            let t = turns(now);
            let done = end.is_some_and(|e| t >= turns(e).ceil().max(1.0));
            (!done).then(|| {
                let a = t.fract() * 360.0;
                // 90° and 270° lay text out vertically: step over them.
                if (a - 90.0).abs() < 1.0 || (a - 270.0).abs() < 1.0 { a + 2.0 } else { a }
            })
        });
        c.set(if angle.is_some() { s } else { None });
        angle
    })
}

/// The scan icon is turning (or finishing its turn) on the list.
pub(super) fn spinning(st: &State) -> bool {
    is_open(st) && ui::transition::motion() == ui::transition::Motion::Full && SPIN.with(|c| c.get().is_some())
}

/// Wake the network service while the list is on screen and let it sleep
/// after; leaving also drops a pending password prompt and what was typed.
pub(super) fn sync(open: bool) {
    if WATCHING.with(|w| w.replace(open)) == open {
        return;
    }
    ORDER.with(|o| o.borrow_mut().clear());
    watch_service(open);
    if !open {
        settings_p2::password_draft(false);
    }
}

#[cfg(not(test))]
fn watch_service(on: bool) {
    crate::services::network::watch_menu(on);
    // The pildora page also lists the sound outputs (`audio_devices`).
    if crate::theme::pildora() {
        crate::services::sound::watch(crate::services::sound::Viewer::Menu, on);
    }
}

#[cfg(test)]
thread_local! {
    pub(super) static WATCH_CALLS: std::cell::RefCell<Vec<bool>> = const { std::cell::RefCell::new(Vec::new()) };
}

#[cfg(test)]
fn watch_service(on: bool) {
    WATCH_CALLS.with(|c| c.borrow_mut().push(on));
}

/// Escape on quick settings with the list open: first the password prompt
/// goes, then the list. None = the panel closes as usual.
pub(super) fn escape(window: &str, st: &State) -> Option<Msg> {
    if window != "quicksettings" || st.ui(OPEN) == 0 {
        return None;
    }
    Some(if st.topic("wifi")["need_password"].is_string() {
        run(&["wifi", "cancel"])
    } else {
        Msg::WifiMenu(false)
    })
}

/// What a row is doing right now.
#[derive(Debug, PartialEq)]
enum Doing {
    Nothing,
    Connecting,
    Disconnecting,
    /// Its last action failed (the error goes in the tooltip).
    Failed(String),
    /// Waiting for its password.
    Asking,
}

fn doing(n: &Value, w: &Value) -> Doing {
    let ssid = n["ssid"].as_str().unwrap_or("");
    let uuid = n["uuid"].as_str().filter(|u| !u.is_empty());
    let is = |k: &str| w[k].as_str().is_some_and(|v| v == ssid || Some(v) == uuid);
    if w["need_password"].as_str() == Some(ssid) {
        Doing::Asking
    } else if w["busy"].as_str() == Some(ssid) {
        Doing::Connecting
    } else if uuid.is_some() && w["busy"].as_str() == uuid {
        Doing::Disconnecting
    } else if is("failed") {
        Doing::Failed(w["error"].as_str().unwrap_or("").to_string())
    } else {
        Doing::Nothing
    }
}

fn level(signal: i64) -> &'static str {
    LEVELS[match signal {
        s if s >= 67 => 3,
        s if s >= 40 => 2,
        s if s >= 15 => 1,
        _ => 0,
    }]
}

fn bold(el: Element<Msg>) -> Element<Msg> {
    el.with(|s| s.font_weight = Some(FontWeight::Bold))
}

/// Square icon button; None = shown dimmed and inert.
fn icon_button(icon: &str, msg: Option<Msg>, key: &str, tip: &str) -> Element<Msg> {
    square(ph(icon, 16.0), msg, false, key, tip)
}

/// `icon_button` with any glyph; `busy`: inert without dimming (it moves).
fn square(glyph: Element<Msg>, msg: Option<Msg>, busy: bool, key: &str, tip: &str) -> Element<Msg> {
    let glyph = glyph.halign(Align::Center).expand(true);
    let size = |s: &mut Style| {
        s.width = Some(34.0);
        s.height = Some(34.0);
    };
    let b = match msg {
        Some(m) => button(glyph, false, 11.0, m).with(size),
        None => ui::row(vec![glyph]).with(|s| {
            size(s);
            s.radius = Radius::all(11.0);
            s.background = Some(theme::widget_bg());
            if !busy {
                s.opacity = 0.4;
            }
        }),
    };
    b.key(key).valign(Align::Center).tooltip(tip)
}

fn header(w: &Value) -> Element<Msg> {
    let scanning = w["scanning"].as_bool().unwrap_or(false);
    let can_scan = w["enabled"].as_bool().unwrap_or(false) && !scanning;
    let scan = match spin_angle(scanning, ui::transition::now()) {
        Some(angle) => {
            let mut glyph = ph(SCAN, 16.0);
            if let Kind::Text { angle: a, .. } = &mut glyph.kind {
                *a = angle;
            }
            square(glyph, None, true, "qs_wifi_scan", tr("Buscando…", "Scanning…"))
        }
        None => icon_button(
            SCAN,
            can_scan.then(|| run(&["wifi", "scan"])),
            "qs_wifi_scan",
            tr("Buscar redes", "Scan"),
        ),
    };
    ui::row(vec![
        icon_button(BACK, Some(Msg::WifiMenu(false)), "qs_wifi_back", tr("Volver", "Back")),
        bold(label("Wi-Fi", 15.0)).valign(Align::Center).expand(true),
        scan,
    ])
    .spacing(10.0)
}

/// Big muted icon and one line, where the list would be.
fn empty(glyph: &str, text: &str) -> Element<Msg> {
    ui::column(vec![ph(glyph, 40.0), label(text, 14.0).halign(Align::Center)])
        .key("qs_wifi_empty")
        .spacing(12.0)
        .halign(Align::Center)
        .valign(Align::Center)
        .with(|s| {
            s.color = Some(fg().transparentize(0.35));
            s.min_height = Some(140.0);
        })
}

/// Password field, eye and Connect under the network that asked for it.
fn password_row(st: &State, prompt: i64) -> Element<Msg> {
    use settings_p2::PASSWORD;
    let draft = settings_p2::password_draft(true);
    let ok = draft.chars().count() >= 8;
    let show = st.ui(EYE) == prompt;
    let field = ui::input(
        PASSWORD,
        draft,
        tr("Contraseña", "Password"),
        |v| Msg::Input(PASSWORD, v),
        ok.then_some(Msg::Submit(PASSWORD)),
    )
    .masked(!show)
    .style(theme::button(false, 11.0).0)
    .with(|s| s.padding = Edges::vh(8.0, 12.0))
    .expand(true)
    .valign(Align::Center);
    let eye = icon_button(
        if show { EYE_OFF } else { EYE_ON },
        Some(Msg::SetUi(EYE, if show { 0 } else { prompt })),
        "qs_wifi_eye",
        if show { tr("Ocultar", "Hide") } else { tr("Mostrar", "Show") },
    );
    let text = bold(label(tr("Conectar", "Connect"), 12.5)).halign(Align::Center).expand(true);
    let connect = button(text, true, 11.0, Msg::Submit(PASSWORD))
        .key("qs_wifi_connect")
        .with(|s| {
            s.height = Some(34.0);
            s.padding = Edges::vh(0.0, 12.0);
        })
        .valign(Align::Center);
    let connect = if ok {
        connect
    } else {
        let mut c = connect.with(|s| s.opacity = 0.4);
        c.on_click = None;
        c.hover = None;
        c.pressed = None;
        c
    };
    ui::row(vec![field, eye, connect])
        .spacing(6.0)
        .with(|s| s.padding = Edges::trbl(2.0, 10.0, 10.0, 10.0))
}

fn network(st: &State, w: &Value, n: &Value, prompt: i64) -> Element<Msg> {
    let ssid = n["ssid"].as_str().unwrap_or("");
    let uuid = n["uuid"].as_str().unwrap_or("");
    let active = n["active"].as_bool().unwrap_or(false);
    let busy = !w["busy"].is_null();
    let now = doing(n, w);
    let dim = fg().transparentize(0.5);

    let name = label(ssid, 13.5);
    let mut text = vec![if active { bold(name) } else { name }];
    let state = match now {
        Doing::Connecting => Some(tr("Conectando…", "Connecting…")),
        Doing::Disconnecting => Some(tr("Desconectando…", "Disconnecting…")),
        _ => None,
    };
    if let Some(s) = state {
        text.push(label(s, 11.0).with(|s| s.color = Some(dim)));
    }
    let mut row = vec![
        ph(level(n["signal"].as_i64().unwrap_or(0)), 18.0).valign(Align::Center),
        ui::column(text).spacing(2.0).valign(Align::Center).expand(true),
    ];
    if n["secure"].as_bool().unwrap_or(false) {
        row.push(ph(LOCK, 13.0).valign(Align::Center).with(|s| s.color = Some(dim)));
    }
    if let Doing::Failed(e) = &now {
        row.push(
            ph(WARNING, 15.0)
                .valign(Align::Center)
                .with(|s| s.color = Some(theme::readable_text(theme::red())))
                .key(format!("qs_wifi_failed_{ssid}"))
                .tooltip(e.clone()),
        );
    } else if active {
        row.push(
            ph(CHECK, 15.0)
                .valign(Align::Center)
                .with(|s| s.color = Some(theme::readable_text(theme::accent()))),
        );
    }
    if active && !uuid.is_empty() && !busy {
        row.push(icon_button(
            DISCONNECT,
            Some(run(&["wifi", "disconnect", uuid])),
            &format!("qs_wifi_down_{ssid}"),
            tr("Desconectar", "Disconnect"),
        ));
    }
    let asking = now == Doing::Asking;
    let click = if asking {
        Some(run(&["wifi", "cancel"]))
    } else if !active && !busy {
        Some(run(&["wifi", "connect", ssid]))
    } else {
        None
    };
    let mut head = ui::row(row)
        .spacing(10.0)
        .key(format!("qs_wifi_net_{ssid}"))
        .with(|s| {
            s.padding = Edges::vh(7.0, 10.0);
            s.radius = Radius::all(12.0);
            s.min_height = Some(46.0);
        });
    if let Some(m) = click {
        head = head
            .hover(Style { background: Some(theme::hover()), ..Style::new() })
            .pressed(Style { background: Some(fg().transparentize(0.76)), ..Style::new() })
            .on_click(m);
    }
    let mut item = vec![head];
    if asking {
        item.push(password_row(st, prompt));
    }
    ui::column(item)
        .spacing(4.0)
        .with(|s| {
            s.radius = Radius::all(12.0);
            if active || asking {
                s.background = Some(theme::button_bg());
            }
        })
        .transition(format!("wifi-{ssid}"))
}

/// The panel's content while the list is open: header and networks.
pub(super) fn view(st: &State) -> Vec<Element<Msg>> {
    let w = st.topic("wifi");
    let asking = w["need_password"].is_string();
    if !asking {
        // Prompt gone (cancelled, sent, closed): drop what was typed.
        settings_p2::password_draft(false);
    }
    let prompt = prompt_number(asking);
    let nets = w["networks"].as_array().map(Vec::as_slice).unwrap_or(&[]);
    let body = if w.is_null() || (nets.is_empty() && w["scanning"] == true) {
        empty(WIFI, tr("Buscando…", "Scanning…"))
    } else if !w["available"].as_bool().unwrap_or(false) {
        empty(WIFI_SLASH, tr("No hay un adaptador Wi-Fi", "No Wi-Fi adapter"))
    } else if !w["enabled"].as_bool().unwrap_or(false) {
        empty(WIFI_SLASH, tr("Wi-Fi apagado", "Wi-Fi is off"))
    } else if nets.is_empty() {
        empty(WIFI_SLASH, tr("No se ven redes", "No networks in range"))
    } else {
        ui::column(steady(nets).into_iter().take(40).map(|n| network(st, w, n, prompt)).collect()).spacing(4.0)
    };
    vec![header(w), ui::scroll("quicksettings_wifi_list", body).expand(true)]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::Kind;
    use crate::views::{popups, BarPos, ShellApp};
    use serde_json::json;
    use std::collections::{HashMap, HashSet};

    fn wifi() -> Value {
        json!({"available": true, "enabled": true, "device": "wlan0", "scanning": false,
               "busy": null, "error": null, "failed": null, "need_password": null,
               "networks": [
                   {"ssid": "Casa", "signal": 89, "secure": true, "active": true, "saved": true, "uuid": "u1"},
                   {"ssid": "Oficina", "signal": 60, "secure": true, "active": false, "saved": true, "uuid": "u2"},
                   {"ssid": "Cafe libre", "signal": 40, "secure": false, "active": false, "saved": false, "uuid": null},
                   {"ssid": "Vecino 5G", "signal": 20, "secure": true, "active": false, "saved": false, "uuid": null}]})
    }

    fn state() -> State {
        State {
            pos: BarPos::Left,
            screen: crate::ui::Screen { width: 560, height: 780 },
            topics: HashMap::from([
                ("sys", json!({"network": {"type": "wifi", "ssid": "Casa", "style": "high"}})),
                ("volume", json!({"level": 37, "muted": false, "mute": {"state": "off"}})),
                ("notifications", json!({"dnd": {"enabled": false}, "notifications": []})),
                ("wifi", wifi()),
            ]),
            open: HashSet::from(["quicksettings"]),
            launcher_query: String::new(),
            clipboard_query: String::new(),
            notch: Default::default(),
            ui: HashMap::from([(OPEN, 1)]),
        }
    }

    fn walk<'a>(el: &'a Element<Msg>, out: &mut Vec<&'a Element<Msg>>) {
        out.push(el);
        match &el.kind {
            Kind::Box { children, .. } | Kind::Overlay { children } => children.iter().for_each(|c| walk(c, out)),
            Kind::Scroll { child, .. } => walk(child, out),
            _ => {}
        }
    }

    fn find<'a>(el: &'a Element<Msg>, key: &str) -> Option<&'a Element<Msg>> {
        let mut all = vec![];
        walk(el, &mut all);
        all.into_iter().find(|e| e.key.as_deref() == Some(key))
    }

    fn has_text(el: &Element<Msg>, expected: &str) -> bool {
        let mut all = vec![];
        walk(el, &mut all);
        all.iter().any(|e| matches!(&e.kind, Kind::Text { text, .. } if text == expected))
    }

    fn inputs(el: &Element<Msg>) -> usize {
        let mut all = vec![];
        walk(el, &mut all);
        all.iter().filter(|e| matches!(e.kind, Kind::Input { .. })).count()
    }

    fn field(el: &Element<Msg>) -> &Kind<Msg> {
        let mut all = vec![];
        walk(el, &mut all);
        let input = all.into_iter().find(|e| matches!(e.kind, Kind::Input { .. }));
        &input.expect("password field").kind
    }

    fn runs(msg: &Option<Msg>) -> Vec<String> {
        match msg {
            Some(Msg::Run(a)) => a.clone(),
            other => panic!("expected a command, got {other:?}"),
        }
    }

    #[test]
    fn rows_connect_disconnect_and_mark_the_current_one() {
        let st = state();
        let el = popups::quicksettings(&st);
        // The quick controls are gone, the list is in their place.
        assert!(find(&el, "qs_network").is_none() && find(&el, "qs_settings").is_none());
        assert!(matches!(find(&el, "qs_wifi_back").unwrap().on_click, Some(Msg::WifiMenu(false))));
        assert_eq!(runs(&find(&el, "qs_wifi_scan").unwrap().on_click), ["wifi", "scan"]);
        // The current network: no click on the row, a check and Disconnect.
        let casa = find(&el, "qs_wifi_net_Casa").unwrap();
        assert!(casa.on_click.is_none() && has_text(casa, CHECK));
        assert_eq!(runs(&find(&el, "qs_wifi_down_Casa").unwrap().on_click), ["wifi", "disconnect", "u1"]);
        // Others connect by SSID (the service decides: saved, open or password).
        for ssid in ["Oficina", "Cafe libre", "Vecino 5G"] {
            let row = find(&el, &format!("qs_wifi_net_{ssid}")).unwrap();
            assert_eq!(runs(&row.on_click), ["wifi", "connect", ssid]);
            assert!(find(&el, &format!("qs_wifi_down_{ssid}")).is_none());
        }
        assert!(has_text(find(&el, "qs_wifi_net_Vecino 5G").unwrap(), LOCK));
        assert!(!has_text(find(&el, "qs_wifi_net_Cafe libre").unwrap(), LOCK));
        assert_eq!(inputs(&el), 0);
    }

    #[test]
    fn connecting_and_failure_show_on_the_row() {
        crate::i18n::install(false);
        let mut st = state();
        st.topics.get_mut("wifi").unwrap()["busy"] = json!("Oficina");
        let el = popups::quicksettings(&st);
        let row = find(&el, "qs_wifi_net_Oficina").unwrap();
        assert!(has_text(row, "Conectando…"));
        // Nothing else starts meanwhile.
        assert!(find(&el, "qs_wifi_net_Cafe libre").unwrap().on_click.is_none());
        assert!(find(&el, "qs_wifi_down_Casa").is_none());

        let w = st.topics.get_mut("wifi").unwrap();
        w["busy"] = Value::Null;
        w["error"] = json!("Connection activation failed");
        w["failed"] = json!("Oficina");
        let el = popups::quicksettings(&st);
        let warn = find(&el, "qs_wifi_failed_Oficina").unwrap();
        assert_eq!(warn.tooltip.as_deref(), Some("Connection activation failed"));
        assert!(!has_text(&el, "Connection activation failed"));
        assert!(find(&el, "qs_wifi_failed_Casa").is_none());
        // Failed rows can be tried again.
        assert_eq!(runs(&find(&el, "qs_wifi_net_Oficina").unwrap().on_click), ["wifi", "connect", "Oficina"]);

        // A failed disconnect is reported by UUID.
        let w = st.topics.get_mut("wifi").unwrap();
        w["failed"] = json!("u1");
        assert!(find(&popups::quicksettings(&st), "qs_wifi_failed_Casa").is_some());
        st.topics.get_mut("wifi").unwrap()["busy"] = json!("u1");
        assert!(has_text(&popups::quicksettings(&st), "Desconectando…"));
    }

    #[test]
    fn new_secured_network_asks_for_the_password_inline() {
        let mut st = state();
        st.topics.get_mut("wifi").unwrap()["need_password"] = json!("Vecino 5G");
        settings_p2::set_password("corta".into());
        let el = popups::quicksettings(&st);
        assert_eq!(inputs(&el), 1);
        let row = find(&el, "qs_wifi_net_Vecino 5G").unwrap();
        assert_eq!(runs(&row.on_click), ["wifi", "cancel"]);
        match field(&el) {
            Kind::Input { key, value, masked, on_submit, on_change, .. } => {
                assert_eq!(&**key, settings_p2::PASSWORD);
                assert_eq!(value, "corta");
                assert!(*masked);
                // Under 8 characters nothing is sent.
                assert!(on_submit.is_none());
                assert!(matches!(on_change("x".into()), Msg::Input(settings_p2::PASSWORD, _)));
            }
            _ => panic!("expected the password input"),
        }
        assert!(find(&el, "qs_wifi_connect").unwrap().on_click.is_none());
        assert!(matches!(find(&el, "qs_wifi_eye").unwrap().on_click, Some(Msg::SetUi(EYE, 1))));

        settings_p2::set_password("correcta123".into());
        st.ui.insert(EYE, 1);
        let el = popups::quicksettings(&st);
        assert!(matches!(find(&el, "qs_wifi_eye").unwrap().on_click, Some(Msg::SetUi(EYE, 0))));
        match field(&el) {
            Kind::Input { masked, on_submit, .. } => {
                assert!(!*masked);
                assert!(matches!(on_submit, Some(Msg::Submit(settings_p2::PASSWORD))));
            }
            _ => panic!("expected the password input"),
        }
        assert!(matches!(find(&el, "qs_wifi_connect").unwrap().on_click, Some(Msg::Submit(settings_p2::PASSWORD))));

        // Prompt gone: the field goes and what was typed is wiped.
        st.topics.get_mut("wifi").unwrap()["need_password"] = Value::Null;
        assert_eq!(inputs(&popups::quicksettings(&st)), 0);
        assert_eq!(settings_p2::password_draft(true), "");

        // The next prompt starts hidden even though the eye was left open.
        st.topics.get_mut("wifi").unwrap()["need_password"] = json!("Cafe libre");
        let el = popups::quicksettings(&st);
        assert!(matches!(field(&el), Kind::Input { masked: true, .. }));
        assert!(matches!(find(&el, "qs_wifi_eye").unwrap().on_click, Some(Msg::SetUi(EYE, 2))));
    }

    #[test]
    fn empty_states() {
        crate::i18n::install(false);
        let mut st = state();
        for (wifi, text) in [
            (Value::Null, "Buscando…"),
            (json!({"available": false}), "No hay un adaptador Wi-Fi"),
            (json!({"available": true, "enabled": false}), "Wi-Fi apagado"),
            (json!({"available": true, "enabled": true, "networks": []}), "No se ven redes"),
            (json!({"available": true, "enabled": true, "scanning": true, "networks": []}), "Buscando…"),
        ] {
            st.topics.insert("wifi", wifi);
            let el = popups::quicksettings(&st);
            assert!(has_text(find(&el, "qs_wifi_empty").unwrap(), text), "{text}");
        }
        // Scan is inert while off or scanning.
        st.topics.insert("wifi", json!({"available": true, "enabled": false}));
        assert!(find(&popups::quicksettings(&st), "qs_wifi_scan").unwrap().on_click.is_none());
    }

    #[test]
    fn escape_steps_back_before_closing() {
        let mut st = state();
        st.topics.get_mut("wifi").unwrap()["need_password"] = json!("Vecino 5G");
        assert!(matches!(escape("quicksettings", &st), Some(Msg::Run(a)) if a == ["wifi", "cancel"]));
        st.topics.get_mut("wifi").unwrap()["need_password"] = Value::Null;
        assert!(matches!(escape("quicksettings", &st), Some(Msg::WifiMenu(false))));
        st.ui.remove(OPEN);
        assert!(escape("quicksettings", &st).is_none());
        assert!(escape("calendar", &st).is_none());
    }

    fn calls() -> Vec<bool> {
        WATCH_CALLS.with(|c| std::mem::take(&mut *c.borrow_mut()))
    }

    #[test]
    fn opening_and_closing_wakes_the_service_once() {
        use crate::ui::App;
        let mut app = ShellApp::new();
        app.bar_open = true;
        calls();
        // Right click on the bar's icon: the panel opens on the list.
        app.update(Msg::WifiMenu(true));
        assert!(app.st.open.contains("quicksettings") && is_open(&app.st));
        app.windows();
        app.update(Msg::WifiMenu(true));
        assert_eq!(calls(), [true]);
        // Back arrow.
        app.update(Msg::WifiMenu(false));
        assert!(app.st.open.contains("quicksettings") && !is_open(&app.st));
        assert_eq!(calls(), [false]);
        // Right click on the tile, then Escape twice: list, then panel.
        app.update(Msg::WifiMenu(true));
        app.on_escape("quicksettings");
        assert!(app.st.open.contains("quicksettings") && !is_open(&app.st));
        app.on_escape("quicksettings");
        app.windows();
        assert!(!app.st.open.contains("quicksettings"));
        assert_eq!(calls(), [true, false]);
        // Closing the panel from the list (click outside, another popup).
        for close in [Msg::Close("quicksettings"), Msg::Toggle("calendar")] {
            app.update(Msg::WifiMenu(true));
            app.update(close);
            app.windows();
            assert!(!is_open(&app.st));
            assert_eq!(calls(), [true, false]);
        }
        // Reopening quick settings shows the quick controls again.
        app.update(Msg::WifiMenu(true));
        app.update(Msg::Close("quicksettings"));
        app.update(Msg::Toggle("quicksettings"));
        app.windows();
        assert!(app.st.open.contains("quicksettings") && !is_open(&app.st));
        assert_eq!(calls(), [true, false]);
    }

    fn transition(fx: &[crate::ui::Effect]) -> Option<ui::Transition> {
        fx.iter().find_map(|f| match f {
            crate::ui::Effect::Transition { window, transition } if window == "quicksettings" => {
                Some(transition.clone())
            }
            _ => None,
        })
    }

    #[test]
    fn the_bar_icon_opens_and_closes_the_list_with_transitions() {
        use crate::ui::{App, Side, Transition};
        let mut app = ShellApp::new();
        app.bar_open = true;
        app.st.topics.insert("wifi", wifi());
        // Closed: the icon opens the panel on the list, out of the bar.
        let fx = app.update(Msg::WifiList);
        assert!(is_open(&app.st));
        assert_eq!(transition(&fx), Some(Transition::nudge(Side::Left, 24.0).stagger(25)));
        // On the list: the icon closes it, back into the bar.
        let fx = app.update(Msg::WifiList);
        assert!(!app.st.open.contains("quicksettings"));
        assert_eq!(transition(&fx), Some(Transition::nudge(Side::Right, 24.0).ms(160)));
        // On the quick controls: the list slides in, the back arrow out.
        app.update(Msg::Toggle("quicksettings"));
        let fx = app.update(Msg::WifiList);
        assert!(is_open(&app.st));
        assert_eq!(transition(&fx), Some(Transition::slide(Side::Right).on("qs-page").stagger(25)));
        let fx = app.update(Msg::WifiMenu(false));
        assert_eq!(transition(&fx), Some(Transition::slide(Side::Left).on("qs-page")));
        // The «Red» tile opens it the same way.
        let el = crate::views::popups::quicksettings(&app.st);
        let tile = find(&el, "qs_network").unwrap().on_click.clone().unwrap();
        let fx = app.update(tile);
        assert_eq!(transition(&fx), Some(Transition::slide(Side::Right).on("qs-page").stagger(25)));
        // A password prompt opening on the list: rows move (named), a fade.
        let mut w = wifi();
        w["need_password"] = json!("Vecino 5G");
        app.on_topic("wifi", &w);
        assert_eq!(transition(&app.take_effects()), Some(Transition::fade().stagger(20)));
        // Nothing visible changed (a signal level): no transition.
        w["networks"][1]["signal"] = json!(61);
        app.on_topic("wifi", &w);
        assert_eq!(transition(&app.take_effects()), None);
        // With the top bar it comes down from it.
        app.update(Msg::Close("quicksettings"));
        app.st.pos = BarPos::Top;
        let fx = app.update(Msg::WifiList);
        assert_eq!(transition(&fx), Some(Transition::nudge(Side::Top, 24.0).stagger(25)));
        // Escape steps back from the list: the page slides back.
        w["need_password"] = Value::Null;
        app.on_topic("wifi", &w);
        app.take_effects();
        let fx = app.on_escape("quicksettings");
        assert_eq!(transition(&fx), Some(Transition::slide(Side::Left).on("qs-page")));
    }

    #[test]
    fn rows_and_the_page_are_named_for_transitions() {
        let el = popups::quicksettings(&state());
        let mut all = vec![];
        walk(&el, &mut all);
        let names: Vec<&str> = all.iter().filter_map(|e| e.transition.as_deref()).collect();
        assert_eq!(names, ["qs-page", "wifi-Casa", "wifi-Oficina", "wifi-Cafe libre", "wifi-Vecino 5G"]);
    }

    #[test]
    fn the_scan_icon_turns_while_scanning_and_finishes_its_turn() {
        use crate::ui::transition::set_now;
        use crate::ui::App;
        use std::time::Duration;
        let mut app = ShellApp::new();
        app.bar_open = true;
        app.update(Msg::WifiMenu(true));
        app.st.topics.insert("wifi", wifi());
        let t0 = Instant::now();
        set_now(Some(t0));
        popups::quicksettings(&app.st);
        // Idle: nothing asks for frames.
        assert!(!app.animating("quicksettings"));
        let angle = |app: &ShellApp| {
            let el = popups::quicksettings(&app.st);
            let scan = find(&el, "qs_wifi_scan").unwrap();
            let mut all = vec![];
            walk(scan, &mut all);
            all.iter().find_map(|e| match &e.kind {
                Kind::Text { angle, .. } => Some(*angle),
                _ => None,
            })
        };
        app.st.topics.get_mut("wifi").unwrap()["scanning"] = json!(true);
        assert_eq!(angle(&app), Some(0.0));
        assert!(app.animating("quicksettings") && !app.animating("calendar"));
        set_now(Some(t0 + Duration::from_millis(225)));
        assert!((angle(&app).unwrap() - 90.0 - 2.0).abs() < 0.5, "steps over 90°");
        // Inert but not dimmed while it turns.
        let el = popups::quicksettings(&app.st);
        let scan = find(&el, "qs_wifi_scan").unwrap();
        assert!(scan.on_click.is_none() && scan.style.opacity == 1.0);
        // Scan over at 1.2 turns: it goes on to the end of the second turn.
        app.st.topics.get_mut("wifi").unwrap()["scanning"] = json!(false);
        set_now(Some(t0 + Duration::from_millis(1080)));
        assert!(angle(&app).unwrap() > 0.0);
        set_now(Some(t0 + Duration::from_millis(1750)));
        assert!(app.animating("quicksettings"));
        set_now(Some(t0 + Duration::from_millis(1801)));
        assert_eq!(angle(&app), Some(0.0));
        assert!(!app.animating("quicksettings"));
        // Closing the list stops it too.
        app.st.topics.get_mut("wifi").unwrap()["scanning"] = json!(true);
        popups::quicksettings(&app.st);
        app.update(Msg::WifiMenu(false));
        assert!(!app.animating("quicksettings"));
        set_now(None);
    }

    /// Frames of the quick settings transitions: `target/wifi-anim/*.png`.
    /// `scripts/dev/cargo-prueba test --release --lib wifi_menu::tests::transition_frames -- --ignored`.
    #[test]
    #[ignore = "writes review PNGs"]
    fn transition_frames() {
        use crate::ui::transition::preview;
        use crate::ui::{Side, Transition};
        let out = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("target/wifi-anim");
        std::fs::create_dir_all(&out).unwrap();
        let mut st = state();
        let list = popups::quicksettings(&st);
        st.ui.remove(OPEN);
        let controls = popups::quicksettings(&st);
        let ms = [0, 30, 60, 100, 160, 400];
        for composited in [true, false] {
            let cases: [(&str, Option<&Element<Msg>>, &Element<Msg>, Transition); 2] = [
                ("open", None, &list, Transition::nudge(Side::Left, 24.0).stagger(25)),
                ("page", Some(&controls), &list, Transition::slide(Side::Right).on("qs-page").stagger(25)),
            ];
            for (name, old, new, t) in cases {
                for (pm, m) in preview(old, new, 560, 780, &t, composited, &ms).iter().zip(ms) {
                    pm.save_png(out.join(format!("{name}-{}-{m:03}.png", if composited { "cm" } else { "x" }))).unwrap();
                }
            }
        }
    }

    /// Review PNGs, dark and light, in English plus
    /// the Spanish list: `target/wifi-menu/*.png`. Changes the global theme:
    /// `scripts/dev/cargo-prueba test --lib wifi_menu::tests::render -- --ignored`.
    #[test]
    #[ignore = "changes the global theme and writes review PNGs"]
    fn render_review_pngs() {
        use crate::settings::{Settings, Val};
        use crate::theme::{self, Theme};
        let out = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("target/wifi-menu");
        let mut st = state();
        let before = theme::current();
        theme::set(Theme::Dark);
        ui::render_to_png(&popups::quicksettings(&st), 560, 780, &out.join("dark-list-es.png")).unwrap();
        let mut en = Settings::builtin();
        en.set("general.language", Val::Str("en".into())).unwrap();
        crate::settings::install(en);
        for th in [Theme::Dark, Theme::Light] {
            theme::set(th);
            let name = th.as_str();
            let shot = |st: &State, what: &str| {
                ui::render_to_png(&popups::quicksettings(st), 560, 780, &out.join(format!("{name}-{what}.png"))).unwrap();
            };
            st.topics.insert("wifi", wifi());
            shot(&st, "list");
            st.topics.get_mut("wifi").unwrap()["busy"] = json!("Oficina");
            shot(&st, "connecting");
            let w = st.topics.get_mut("wifi").unwrap();
            w["busy"] = Value::Null;
            w["error"] = json!("No se pudo conectar. ¿La contraseña es correcta?");
            w["failed"] = json!("Oficina");
            shot(&st, "error");
            let w = st.topics.get_mut("wifi").unwrap();
            w["error"] = Value::Null;
            w["failed"] = Value::Null;
            w["need_password"] = json!("Vecino 5G");
            settings_p2::set_password("secreto123".into());
            shot(&st, "password");
            st.topics.get_mut("wifi").unwrap()["need_password"] = Value::Null;
            st.topics.insert("wifi", json!({"available": true, "enabled": true, "scanning": true, "networks": []}));
            shot(&st, "scanning");
            st.ui.remove(OPEN);
            st.topics.insert("wifi", wifi());
            shot(&st, "panel");
            st.ui.insert(OPEN, 1);
        }
        theme::set(before);
        crate::settings::install(Settings::builtin());
    }
}
