//! GNOME Shell keeps `org.freedesktop.Notifications`: the extension sends
//! what it has (`gnome/…/modulos/avisos.js`, always the whole list) and this
//! mirrors it into the bar's history, which also keeps what GNOME lets go
//! (an app that quit). Closing, opening and the buttons go back to it.

use serde::Deserialize;
use serde_json::{json, Value};
use std::time::Duration;

use super::super::gnome as shell;
use super::{clip, policy, remove, show, trim, wake, with_state, Action, Notification, State, Time, Urgency};

/// A popup GNOME asked for longer ago is old news (the bar just started).
const FRESH_MS: i64 = 15_000;

/// One notification of the topic `avisos`.
#[derive(Default, Deserialize)]
#[serde(default)]
struct Aviso {
    id: u64,
    pide: i64,
    app: String,
    app_id: String,
    icono: String,
    imagen: String,
    simbolo: String,
    titulo: String,
    cuerpo: String,
    marcado: bool,
    urgencia: Urgency,
    acciones: Vec<String>,
    residente: bool,
    transitoria: bool,
    hora: i64,
}

impl Aviso {
    fn into_notification(self, id: u32) -> Notification {
        let time = chrono::DateTime::from_timestamp(self.hora, 0).unwrap_or_default().with_timezone(&chrono::Local);
        let full = |s: String| Some(s).filter(|s| !s.is_empty());
        Notification {
            id,
            app_name: clip(self.app, 256),
            summary: clip(one_line(&self.titulo), 1024),
            body: clip(if self.marcado { plain(&self.cuerpo) } else { self.cuerpo.trim().into() }, 8192),
            actions: self
                .acciones
                .into_iter()
                .enumerate()
                .filter(|(_, label)| !label.is_empty())
                .map(|(index, label)| Action { id: String::new(), label, index })
                .collect(),
            time: Time { hour: time.format("%-H").to_string(), minute: time.format("%M").to_string() },
            timestamp: self.hora,
            image: full(self.imagen).or_else(|| full(self.icono.clone())),
            app_icon: self.icono,
            local: false,
            urgency: self.urgencia,
            resident: self.residente,
            transient: self.transitoria,
            default_action: true,
            app_id: self.app_id,
            symbol: self.simbolo,
            gnome: Some(self.id),
            asked: self.pide,
            sender: None,
        }
    }
}

pub(super) fn start() {
    if !shell::connected() {
        return;
    }
    shell::subscribe("avisos.dnd", |v| {
        let on = v.as_bool().unwrap_or(false);
        with_state(|st| st.dnd = on);
    });
    shell::subscribe("avisos", |v| {
        let now = chrono::Utc::now().timestamp_millis();
        let rings = with_state(|st| apply(st, v, now));
        for id in rings {
            shell::send("avisos.sonar", json!({"id": id}));
        }
        wake();
    });
    shell::subscribe("privacidad", |v| crate::bus::publish("privacy", &privacy(v)));
    // From here on the shell's own banners stay away.
    shell::send("avisos.listo", json!({}));
}

/// The bar's topic `privacy`. Hyprland also says who has the camera and the
/// screen, whose window its pill goes to.
pub(super) fn privacy(v: &Value) -> Value {
    let mut all = json!({"mic": v["micro"], "camera": v["camara"], "screen": v["pantalla"], "recorded": v["graba"], "fullscreen": v["completa"]});
    if v["quien"].is_object() {
        all["by"] = json!({"camera": v["quien"]["camara"], "screen": v["quien"]["pantalla"]});
    }
    all
}

/// Bring the history up to the shell's list. The ids whose popup shows now,
/// for their sound.
fn apply(st: &mut State, v: &Value, now_ms: i64) -> Vec<u64> {
    let mut rings = Vec::new();
    let closed: Vec<u64> = v["cerrados"].as_array().into_iter().flatten().filter_map(Value::as_u64).collect();
    let mut list: Vec<Aviso> = v["lista"].as_array().into_iter().flatten().filter_map(|a| Aviso::deserialize(a).ok()).collect();
    // The ones it has let go of don't come back.
    st.closed.retain(|g| list.iter().any(|a| a.id == *g));
    list.retain(|a| !st.closed.contains(&a.id));
    let live: Vec<u64> = list.iter().map(|a| a.id).collect();
    let gone = |n: &Notification| n.gnome.is_some_and(|g| !live.contains(&g));
    let drop: Vec<u32> = st
        .list
        .iter()
        .filter(|n| gone(n) && (n.transient || n.gnome.is_some_and(|g| closed.contains(&g))))
        .map(|n| n.id)
        .collect();
    for id in drop {
        remove(st, id);
    }
    // Its app quit, or it is from another session: it stays as history.
    for n in st.list.iter_mut().filter(|n| gone(n)) {
        n.gnome = None;
        n.resident = false;
        n.actions.clear();
        n.image = Some(n.app_icon.clone()).filter(|i| !i.is_empty());
    }
    for a in list {
        let (gid, asked) = (a.id, a.pide);
        // GTK's survive a session: the shell gives them another id.
        let old = st.list.iter().position(|n| n.gnome == Some(gid)).or_else(|| {
            st.list.iter().position(|n| {
                n.gnome.is_none() && !n.local && n.timestamp == a.hora && n.app_name == a.app && n.summary == one_line(&a.titulo)
            })
        });
        let (id, before) = match old {
            Some(i) => {
                let (id, before) = (st.list[i].id, st.list[i].asked);
                st.list[i] = a.into_notification(id);
                (id, before)
            }
            None => {
                let id = st.next_id;
                st.next_id += 1;
                st.list.push(a.into_notification(id));
                (id, 0)
            }
        };
        if asked <= before || now_ms - asked > FRESH_MS {
            continue;
        }
        let Some(n) = st.list.iter().find(|n| n.id == id) else { continue };
        let rule = policy::rule_for(&st.cfg.rules, &n.app_name);
        if policy::shows_popup(rule, st.reason(), n.urgency == Urgency::Critical) {
            show(st, id, Duration::from_millis(st.cfg.timeout_ms));
            rings.push(gid);
        }
    }
    trim(st);
    // A transient one that got no popup is over before it starts.
    let unseen: Vec<u32> =
        st.list.iter().filter(|n| n.transient && !st.popups.iter().any(|p| p.id == n.id)).map(|n| n.id).collect();
    expire(st, &unseen);
    for id in unseen {
        remove(st, id);
    }
    rings
}

fn ids(m: &str, ids: &[u64]) {
    if !ids.is_empty() {
        shell::send(m, json!({"ids": ids}));
    }
}
pub(super) fn close(list: &[u64]) {
    ids("avisos.cerrar", list);
}
/// Transient ones whose popup is over, and the ones past the history limit.
pub(super) fn expire(st: &mut State, list: &[u32]) {
    let gone: Vec<u64> = list.iter().filter_map(|id| super::forget(st, *id)).collect();
    ids("avisos.caducar", &gone);
}
pub(super) fn activate(id: u64) {
    shell::send("avisos.activar", json!({"id": id}));
}
pub(super) fn action(id: u64, index: usize) {
    shell::send("avisos.accion", json!({"id": id, "i": index}));
}
/// The user saw the list: the lock screen does not count them any more.
pub(super) fn seen() {
    if shell::connected() {
        shell::send("avisos.vistos", json!({}));
    }
}
pub(super) fn dnd(on: bool) {
    if shell::connected() {
        shell::send("avisos.dnd", json!({"activo": on}));
    }
}

pub(super) fn one_line(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The text of a body with the markup of the notification spec (`<b>`,
/// `<a>`, entities). Anything else that looks like a tag is text.
pub(super) fn plain(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find(['<', '&']) {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        let end = if rest.starts_with('<') { '>' } else { ';' };
        let taken = rest.find(end).and_then(|e| {
            let inside = &rest[1..e];
            let t = if end == '>' { tag(inside)? } else { entity(inside)? };
            Some((t, e + 1))
        });
        let (text, n) = taken.unwrap_or_else(|| (rest[..1].to_owned(), 1));
        out.push_str(&text);
        rest = &rest[n..];
    }
    out.push_str(rest);
    out.trim().into()
}

fn tag(inside: &str) -> Option<String> {
    let name = inside.trim_start_matches('/').split(|c: char| !c.is_ascii_alphanumeric()).next()?;
    match name.to_ascii_lowercase().as_str() {
        "br" | "p" => Some("\n".into()),
        "b" | "i" | "u" | "a" | "img" | "span" | "strong" | "em" => Some(String::new()),
        _ => None,
    }
}

fn entity(name: &str) -> Option<String> {
    let c = match name {
        "amp" => '&',
        "lt" => '<',
        "gt" => '>',
        "quot" => '"',
        "apos" => '\'',
        "nbsp" => ' ',
        _ => {
            let n = name.strip_prefix('#')?;
            let code = match n.strip_prefix(['x', 'X']) {
                Some(hex) => u32::from_str_radix(hex, 16).ok()?,
                None => n.parse().ok()?,
            };
            char::from_u32(code).filter(|c| !c.is_control() || *c == '\n')?
        }
    };
    Some(c.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: i64 = 1_800_000_000_000;

    fn aviso(id: u64, title: &str) -> Value {
        json!({"id": id, "pide": NOW - 100, "app": "Telegram", "app_id": "tg.desktop", "icono": "/i/tg.png",
               "titulo": title, "cuerpo": "a &lt; b", "marcado": true, "urgencia": "normal", "acciones": ["Reply"],
               "hora": 1_799_999_999})
    }
    fn all(list: Vec<Value>, closed: &[u64]) -> Value {
        json!({"lista": list, "cerrados": closed})
    }
    fn popups(st: &State) -> Vec<u32> {
        st.popups.iter().map(|p| p.id).collect()
    }

    #[test]
    fn a_body_loses_its_markup_and_nothing_else() {
        assert_eq!(plain("<b>Hola</b> &amp; <a href=\"x\">liga</a>"), "Hola & liga");
        assert_eq!(plain("uno<br/>dos"), "uno\ndos");
        assert_eq!(plain("a < b && c > d"), "a < b && c > d");
        assert_eq!(plain("Vec<u8> &nope; &#241; &#x1F600;"), "Vec<u8> &nope; ñ 😀");
        assert_eq!(plain("&#0;<"), "&#0;<");
    }

    #[test]
    fn new_ones_pop_up_once_and_updates_stay_in_place() {
        let mut st = State::default();
        assert_eq!(apply(&mut st, &all(vec![aviso(10, "uno"), aviso(11, "dos")], &[]), NOW), [10, 11]);
        assert_eq!(st.list[0].body, "a < b");
        let ids = popups(&st);
        assert_eq!(ids.len(), 2);
        // The same list again: nothing new to show.
        assert!(apply(&mut st, &all(vec![aviso(10, "uno"), aviso(11, "dos")], &[]), NOW).is_empty());
        let mut up = aviso(10, "uno, otra vez");
        up["pide"] = json!(NOW);
        assert_eq!(apply(&mut st, &all(vec![up, aviso(11, "dos")], &[]), NOW), [10]);
        assert_eq!(popups(&st), ids);
        assert_eq!((st.list.len(), st.list[0].summary.as_str()), (2, "uno, otra vez"));
    }

    #[test]
    fn closed_ones_go_and_the_ones_of_an_app_that_quit_stay() {
        let mut st = State::default();
        apply(&mut st, &all(vec![aviso(10, "uno"), aviso(11, "dos")], &[]), NOW);
        apply(&mut st, &all(vec![], &[10]), NOW);
        assert_eq!(st.list.len(), 1);
        let n = &st.list[0];
        assert_eq!((n.summary.as_str(), n.gnome, n.actions.len()), ("dos", None, 0));
        assert_eq!(n.image.as_deref(), Some("/i/tg.png"));
    }

    #[test]
    fn one_closed_here_does_not_come_back_with_a_late_list() {
        let mut st = State::default();
        apply(&mut st, &all(vec![aviso(10, "uno")], &[]), NOW);
        let id = st.list[0].id;
        super::super::close(&mut st, &[id]);
        assert!(apply(&mut st, &all(vec![aviso(10, "uno")], &[]), NOW).is_empty());
        assert!(st.list.is_empty());
    }

    #[test]
    fn the_newest_stay_however_many_gnome_has() {
        let mut st = State::default();
        let many = all((1..=330).map(|id| aviso(id, &format!("n {id}"))).collect(), &[]);
        let newest: Vec<_> = (231..=330).map(Some).collect();
        // It takes a while to let go of the ones that don't fit.
        for _ in 0..3 {
            apply(&mut st, &many, NOW);
            assert_eq!(st.list.iter().map(|n| n.gnome).collect::<Vec<_>>(), newest);
        }
        let ids: Vec<u32> = st.list.iter().map(|n| n.id).collect();
        super::super::close(&mut st, &ids);
        apply(&mut st, &many, NOW);
        assert!(st.list.is_empty(), "cleared once and for all");
        apply(&mut st, &all(vec![], &[]), NOW);
        assert!(st.closed.is_empty());
    }

    #[test]
    fn do_not_disturb_keeps_the_popup_back_but_not_a_critical_one() {
        let mut st = State { dnd: true, ..Default::default() };
        let mut crit = aviso(11, "batería");
        crit["urgencia"] = json!("critical");
        assert_eq!(apply(&mut st, &all(vec![aviso(10, "uno"), crit], &[]), NOW), [11]);
        assert_eq!(st.list.len(), 2);
    }

    #[test]
    fn transient_ones_never_stay() {
        let mut st = State { dnd: true, ..Default::default() };
        let mut t = aviso(10, "uno");
        t["transitoria"] = json!(true);
        apply(&mut st, &all(vec![t.clone()], &[]), NOW);
        assert!(st.list.is_empty());
        st = State::default();
        apply(&mut st, &all(vec![t], &[]), NOW);
        assert_eq!((st.list.len(), st.popups.len()), (1, 1));
        apply(&mut st, &all(vec![], &[]), NOW);
        assert!(st.list.is_empty() && st.popups.is_empty());
    }

    #[test]
    fn the_history_of_the_last_session_is_not_doubled() {
        let mut st = State::default();
        apply(&mut st, &all(vec![aviso(10, "uno")], &[]), NOW);
        // Another session: other ids, and this one was saved by GNOME (GTK).
        let mut again = aviso(99, "uno");
        again["pide"] = json!(0);
        apply(&mut st, &all(vec![again], &[]), NOW);
        assert_eq!(st.list.len(), 1);
        assert_eq!(st.list[0].gnome, Some(99));
    }

    #[test]
    fn any_body_or_list_is_read() {
        let sample = "Hi <b>you</b> &amp; <a href=\"x\">me</a> &#128512; &lt;br/&gt;<br/>é<img src='a'/>";
        for text in crate::garbage::texts_like(sample, 600) {
            plain(&text);
        }
        let mut r = crate::garbage::Rng::new(5);
        for _ in 0..300 {
            let mut v = json!({"dnd": false, "cerrados": [1, 2], "lista": [aviso(1, "a"), aviso(2, "b"), aviso(3, "c")]});
            crate::garbage::mangle(&mut v, &mut r, 6);
            apply(&mut State::default(), &v, NOW);
        }
    }
}
