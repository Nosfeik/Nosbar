//! The events of the calendars where there is no GNOME Shell to ask: its
//! reader of them is a service of its own (`gnome-shell-calendar-server`,
//! started by the bus), and this keeps what it says as GNOME Shell does.
//! Without it there are no events and nothing else changes.

use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::sync::Mutex;
use zbus::blocking::{Connection, MessageIterator, Proxy};
use zbus::zvariant::OwnedValue;

const NAME: &str = "org.gnome.Shell.CalendarServer";
const PATH: &str = "/org/gnome/Shell/CalendarServer";
/// As many as the extension sends.
const MOST: usize = 400;

type Raw = (String, String, i64, i64, std::collections::HashMap<String, OwnedValue>);

/// Title, from and to, by id: `calendar\nevent\nrepetition`.
type Events = BTreeMap<String, (String, i64, i64)>;

struct Open {
    bus: Connection,
    range: (i64, i64),
    events: Events,
}

static OPEN: Mutex<Option<Open>> = Mutex::new(None);

fn open() -> std::sync::MutexGuard<'static, Option<Open>> {
    OPEN.lock().unwrap_or_else(|e| e.into_inner())
}

/// Follow what there is between two moments, from now on.
pub fn follow(from: i64, to: i64) -> Result<(), String> {
    let known = open().as_ref().map(|o| o.bus.clone());
    let bus = match known {
        Some(bus) => bus,
        None => start((from, to)).map_err(|e| format!("calendars: {e}"))?,
    };
    if let Some(o) = open().as_mut().filter(|o| o.range != (from, to)) {
        (o.range, o.events) = ((from, to), Events::new());
    }
    let ask = Proxy::new(&bus, NAME, PATH, NAME).and_then(|p| p.call::<_, _, ()>("SetTimeRange", &(from, to, true)));
    ask.map_err(|e| {
        leave();
        format!("calendars: {e}")
    })
}

pub fn leave() {
    let was = open().take();
    if let Some(o) = was {
        let _ = o.bus.close();
    }
}

fn start(range: (i64, i64)) -> zbus::Result<Connection> {
    let bus = Connection::session()?;
    let rule = zbus::MatchRule::builder().msg_type(zbus::message::Type::Signal).sender(NAME)?.interface(NAME)?.build();
    let heard = MessageIterator::for_match_rule(rule, &bus, Some(64))?;
    *open() = Some(Open { bus: bus.clone(), range, events: Events::new() });
    let ours = bus.unique_name().map(|n| n.to_string());
    std::thread::Builder::new().name("calendars".into()).spawn(move || {
        for m in heard.flatten() {
            let list = {
                let mut open = open();
                // Closed, or closed and opened again: that one has its own.
                let Some(o) = open.as_mut().filter(|o| o.bus.unique_name().map(|n| n.to_string()) == ours) else { return };
                if !take(&mut o.events, &m) {
                    continue;
                }
                between(&o.events, o.range)
            };
            crate::services::hypr::publish("agenda", list);
        }
    })?;
    Ok(bus)
}

/// What a signal changes. False: nothing.
fn take(events: &mut Events, m: &zbus::Message) -> bool {
    let h = m.header();
    let body = m.body();
    match h.member().map(|m| m.as_str()) {
        Some("EventsAddedOrUpdated") => body.deserialize::<Vec<Raw>>().is_ok_and(|new| {
            put(events, new.into_iter().map(|(id, title, from, to, _)| (id, title, from, to)).collect());
            true
        }),
        Some("EventsRemoved") => body.deserialize::<Vec<String>>().is_ok_and(|ids| ids.iter().fold(false, |any, id| drop_of(events, id) | any)),
        Some("ClientDisappeared") => body.deserialize::<String>().is_ok_and(|calendar| drop_of(events, &format!("{calendar}\n"))),
        _ => false,
    }
}

fn drop_of(events: &mut Events, start: &str) -> bool {
    let before = events.len();
    events.retain(|id, _| !id.starts_with(start));
    events.len() != before
}

/// One that repeats comes with all of its days: the ones it had go.
fn put(events: &mut Events, new: Vec<(String, String, i64, i64)>) {
    let mut whole: Vec<String> = new
        .iter()
        .filter(|(id, ..)| !id.ends_with('\n'))
        .filter_map(|(id, ..)| id.rfind('\n').map(|at| id[..=at].to_owned()))
        .collect();
    whole.dedup();
    for start in whole {
        drop_of(events, &start);
    }
    events.extend(new.into_iter().map(|(id, title, from, to)| (id, (title, from, to))));
}

fn between(events: &Events, (from, to): (i64, i64)) -> Value {
    let mut list: Vec<_> = events.values().filter(|(_, a, b)| *b > from && *a < to).collect();
    list.sort_by_key(|(_, a, b)| (*a, *b));
    list.iter().take(MOST).map(|(title, from, to)| json!({"title": title, "from": from, "to": to})).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn events_are_kept_as_gnome_shell_keeps_them() {
        let mut all = Events::new();
        let one = |id: &str, title: &str, from| (id.to_owned(), title.to_owned(), from, from + 10);
        put(&mut all, vec![one("work\nmeet\n", "Meet", 200), one("work\ngym\n1", "Gym", 100), one("work\ngym\n2", "Gym", 300), one("home\ncake\n", "Cake", 900)]);
        assert_eq!(
            between(&all, (105, 310)),
            json!([{"title": "Gym", "from": 100, "to": 110}, {"title": "Meet", "from": 200, "to": 210}, {"title": "Gym", "from": 300, "to": 310}])
        );
        // The one that repeats moved: its other days are not left behind.
        put(&mut all, vec![one("work\ngym\n3", "Gym", 400)]);
        assert_eq!(all.len(), 3);
        assert!(drop_of(&mut all, "work\nmeet\n") && !drop_of(&mut all, "work\nmeet\n"));
        // Its calendar went away.
        assert!(drop_of(&mut all, "work\n"));
        assert_eq!(between(&all, (0, 1000)).as_array().map(Vec::len), Some(1));
    }
}
