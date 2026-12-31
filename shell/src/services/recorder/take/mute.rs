//! The microphone out of a take that goes on: what the recorder hears of it
//! is silence, so that what was said is nowhere. Only the recorder's own
//! stream: the microphone is as it was for a call that is open meanwhile.

use serde_json::Value;

use super::level::pactl;

/// The streams of `pid` that listen to a microphone, and if they are muted:
/// the sound of the system is one of its streams too.
fn streams(outputs: &Value, sources: &Value, pid: u32) -> Vec<(u64, bool)> {
    let system = |index: &Value| {
        let s = sources.as_array().into_iter().flatten().find(|s| s["index"] == *index);
        s.is_some_and(|s| s["name"].as_str().is_some_and(|n| n.ends_with(".monitor")))
    };
    let ours = |o: &&Value| o["properties"]["application.process.id"].as_str().and_then(|p| p.parse().ok()) == Some(pid);
    let all = outputs.as_array().into_iter().flatten().filter(ours);
    all.filter(|o| !system(&o["source"])).filter_map(|o| Some((o["index"].as_u64()?, o["mute"] == true))).collect()
}

fn list(what: &str) -> Result<Value, String> {
    serde_json::from_str(&pactl(&["-f", "json", "list", what])?).map_err(|e| format!("pactl: {e}"))
}

/// What `pid` records of a microphone is silence, or no longer.
pub fn set(pid: u32, on: bool) -> Result<(), String> {
    let all = streams(&list("source-outputs")?, &list("sources")?, pid);
    if all.is_empty() {
        return Err("the recorder has no microphone".into());
    }
    for (index, _) in all.into_iter().filter(|(_, muted)| *muted != on) {
        if crate::services::guard::sound_allowed(&format!("mute {on} of stream {index}")) {
            pactl(&["set-source-output-mute", &index.to_string(), if on { "1" } else { "0" }])?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn only_the_microphone_of_the_recorder() {
        let sources = json!([{"index": 1, "name": "out.monitor"}, {"index": 2, "name": "mic"}]);
        let of = |index: u64, source: u64, pid: &str, mute: bool| json!({"index": index, "source": source, "mute": mute, "properties": {"application.process.id": pid}});
        let outputs = json!([of(10, 1, "77", false), of(11, 2, "77", false), of(12, 2, "78", false), of(13, 2, "77", true)]);
        assert_eq!(streams(&outputs, &sources, 77), [(11, false), (13, true)]);
        assert!(streams(&outputs, &sources, 79).is_empty() && streams(&Value::Null, &sources, 77).is_empty());
    }
}
