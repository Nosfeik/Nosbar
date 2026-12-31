//! What is going on right now, shown in the closed notch: a timer, a
//! download, a long task. Whoever runs it says so with `set` and takes it
//! back with `None`; the notch does the rest.
//!
//! Topic `activity`: `{items:[{id, icon, text?, until?, since?, progress?,
//! tint?, run?}]}`, in the order they started.
//! - `icon`: a Phosphor glyph.
//! - `text`: short. Or `until` / `since` (Unix ms): the notch counts down or
//!   up on its own, so nobody has to publish every second.
//! - `progress`: 0..=1.
//! - `tint`: "accent" (default), "red", "green", "yellow" or "pink".
//! - `run`: the command of a click (`["notch","tools"]`).

use serde_json::{json, Value};
use std::sync::Mutex;

static ITEMS: Mutex<Vec<(String, Value)>> = Mutex::new(Vec::new());

/// Show `item` under `id`, replace it, or take it away.
pub fn set(id: &str, item: Option<Value>) {
    let mut items = ITEMS.lock().unwrap_or_else(|e| e.into_inner());
    update(&mut items, id, item);
    let list: Vec<&Value> = items.iter().map(|(_, v)| v).collect();
    crate::bus::publish("activity", &json!({ "items": list }));
}

fn update(items: &mut Vec<(String, Value)>, id: &str, item: Option<Value>) {
    let at = items.iter().position(|(i, _)| i == id);
    match (at, item) {
        (Some(i), Some(v)) => items[i].1 = with_id(id, v),
        (Some(i), None) => drop(items.remove(i)),
        (None, Some(v)) => items.push((id.to_owned(), with_id(id, v))),
        (None, None) => {}
    }
}

fn with_id(id: &str, mut v: Value) -> Value {
    if let Some(o) = v.as_object_mut() {
        o.insert("id".into(), id.into());
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn items_keep_their_place() {
        let mut items = Vec::new();
        update(&mut items, "timer", Some(json!({"icon": "a"})));
        update(&mut items, "copy", Some(json!({"icon": "b"})));
        update(&mut items, "timer", Some(json!({"icon": "c"})));
        assert_eq!(items[0].1, json!({"id": "timer", "icon": "c"}));
        update(&mut items, "timer", None);
        update(&mut items, "timer", None);
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].0, "copy");
    }
}
