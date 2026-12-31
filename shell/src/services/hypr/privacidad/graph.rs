//! PipeWire's objects, as `pw-dump --monitor` writes them, and who takes
//! from what: a stream (`Stream/Input/…`) linked to a source.

use serde_json::Value;
use std::collections::BTreeMap;

use super::super::super::apps;
use super::super::super::recorder::take::level::LISTENER;
use super::super::super::screenshot::record;

/// They only show how loud it is.
const METERS: [&str; 2] = ["org.gnome.VolumeControl", "org.PulseAudio.pavucontrol"];

const PORTAL: &str = "xdg-desktop-portal-hyprland";

#[derive(Default)]
struct Node {
    class: String,
    name: String,
    camera: bool,
    /// A filter or a loop of PipeWire itself: who uses it has its own.
    inner: bool,
    running: bool,
    muted: bool,
    level: Option<f64>,
    client: u64,
    app: Client,
}

#[derive(Clone, Default)]
struct Client {
    name: String,
    binary: String,
    id: String,
    pid: u32,
    /// The app as the portal knows it: only one in a sandbox has it, whose
    /// process number is another one out here.
    sandboxed: String,
}

struct Link {
    from: u64,
    to: u64,
}

#[derive(Default)]
pub struct Graph {
    nodes: BTreeMap<u64, Node>,
    clients: BTreeMap<u64, Client>,
    links: BTreeMap<u64, Link>,
    /// The microphone in use, by its name.
    mic: String,
}

/// A program that takes from a microphone, a camera or the screen.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct User {
    pub pid: u32,
    pub binary: String,
    /// Of one in a sandbox (`org.mozilla.firefox`).
    pub app_id: String,
    /// What it calls itself (Electron's say "Chromium").
    called: String,
}

/// If the microphone in use is silenced.
#[derive(Clone, Debug, PartialEq)]
pub struct Mute {
    pub node: String,
    pub on: bool,
    /// 0 to 1.
    pub level: Option<f64>,
}

impl User {
    pub fn of_process(pid: u32) -> Self {
        let read = |f: &str| std::fs::read_to_string(format!("/proc/{pid}/{f}")).unwrap_or_default().trim().to_owned();
        let binary = std::fs::read_link(format!("/proc/{pid}/exe")).ok().and_then(|p| Some(p.file_name()?.to_str()?.to_owned()));
        Self { pid, binary: binary.unwrap_or_default(), called: read("comm"), ..Self::default() }
    }

    pub fn records(&self) -> bool {
        super::RECORDERS.contains(&self.binary.as_str())
    }

    /// As its menu entry calls it.
    pub fn name(&self) -> String {
        // The views know these two by their names.
        if let Some(own) = [record::PROGRAM, LISTENER].into_iter().find(|n| self.binary == *n || self.called == *n) {
            return own.into();
        }
        let entry = |s: &str| (!s.is_empty()).then(|| apps::for_window(s, "")).flatten().map(|(name, _)| name);
        entry(&self.app_id).or_else(|| entry(&self.binary)).or_else(|| entry(&self.called)).unwrap_or_else(|| if self.called.is_empty() { self.binary.clone() } else { self.called.clone() })
    }
}

fn text(v: &Value, key: &str) -> String {
    v[key].as_str().unwrap_or("").to_owned()
}
/// A number, as one or as text.
fn number(v: &Value) -> u64 {
    v.as_u64().or_else(|| v.as_str()?.parse().ok()).unwrap_or(0)
}

fn client(props: &Value) -> Client {
    let binary = text(props, "application.process.binary");
    Client {
        name: text(props, "application.name"),
        binary: binary.rsplit('/').next().unwrap_or("").to_owned(),
        id: text(props, "application.id"),
        pid: number(&props["application.process.id"]) as u32,
        sandboxed: text(props, "pipewire.access.portal.app_id"),
    }
}

impl Graph {
    pub fn take(&mut self, changes: &[Value]) {
        for o in changes {
            let Some(id) = o["id"].as_u64() else { continue };
            let info = &o["info"];
            match o["type"].as_str().and_then(|t| t.rsplit(':').next()) {
                Some("Node") if info.is_object() => {
                    let new = self.node(self.nodes.get(&id), info);
                    self.nodes.insert(id, new);
                }
                Some("Client") if info.is_object() => {
                    self.clients.insert(id, client(&info["props"]));
                }
                Some("Link") if info.is_object() => {
                    self.links.insert(id, Link { from: number(&info["output-node-id"]), to: number(&info["input-node-id"]) });
                }
                Some("Metadata") => {
                    let mic = o["metadata"].as_array().into_iter().flatten().rev().find(|m| m["key"] == "default.audio.source");
                    if let Some(mic) = mic {
                        self.mic = text(&mic["value"], "name");
                    }
                }
                Some(_) => {}
                // Gone.
                None => {
                    self.nodes.remove(&id);
                    self.clients.remove(&id);
                    self.links.remove(&id);
                }
            }
        }
    }

    fn node(&self, old: Option<&Node>, info: &Value) -> Node {
        let props = &info["props"];
        let volume = info["params"]["Props"].as_array().into_iter().flatten().find(|p| p["mute"].is_boolean());
        let loudest = volume.and_then(|p| p["channelVolumes"].as_array()?.iter().filter_map(Value::as_f64).reduce(f64::max));
        Node {
            class: text(props, "media.class"),
            name: text(props, "node.name"),
            camera: props["media.role"] == "Camera",
            inner: !props["node.link-group"].is_null(),
            running: info["state"] == "running",
            muted: volume.map_or(old.is_some_and(|o| o.muted), |p| p["mute"] == true),
            // The scale people see is the cube root of it.
            level: loudest.map(f64::cbrt).or(old.and_then(|o| o.level)),
            client: number(&props["client.id"]),
            app: client(props),
        }
    }

    /// Who takes from the sources that are `of`, now. (Not by its class: some
    /// that take video say "Stream/Input/Unknown".)
    fn users(&self, of: impl Fn(&Node) -> bool) -> Vec<User> {
        let mut all: Vec<User> = Vec::new();
        for (id, n) in self.nodes.iter().filter(|(_, n)| n.class.starts_with("Stream/Input/") && n.running && !n.inner) {
            let feeds = |l: &Link| l.to == *id && self.nodes.get(&l.from).is_some_and(&of);
            if !self.links.values().any(feeds) {
                continue;
            }
            let user = self.user(n);
            if !METERS.contains(&n.app.id.as_str()) && !all.contains(&user) {
                all.push(user);
            }
        }
        all
    }

    /// A stream of video may say nothing of its program: its client does.
    fn user(&self, n: &Node) -> User {
        let its = self.clients.get(&n.client).cloned().unwrap_or_default();
        let or = |a: &str, b: &str| if a.is_empty() { b.to_owned() } else { a.to_owned() };
        User {
            pid: if !its.sandboxed.is_empty() { 0 } else if n.app.pid > 0 { n.app.pid } else { its.pid },
            app_id: its.sandboxed.clone(),
            binary: or(&n.app.binary, &its.binary),
            called: or(&n.app.name, &or(&its.name, &n.name)),
        }
    }

    /// Not who takes what the speakers play, nor from one that is silenced.
    pub fn of_microphones(&self) -> Vec<User> {
        self.users(|s| s.class.starts_with("Audio/") && !s.class.starts_with("Audio/Sink") && !s.muted)
    }
    pub fn of_cameras(&self) -> Vec<User> {
        self.users(|s| s.camera && s.class == "Video/Source")
    }
    /// What the portal of Hyprland gives.
    pub fn of_screens(&self) -> Vec<User> {
        let portal = |s: &Node| s.class == "Video/Source" && self.clients.get(&s.client).is_some_and(|c| c.binary == PORTAL);
        self.users(portal)
    }

    pub fn mute(&self) -> Option<Mute> {
        let n = self.nodes.values().find(|n| n.name == self.mic && !self.mic.is_empty())?;
        Some(Mute { node: n.name.clone(), on: n.muted, level: n.level })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn node(id: u64, state: &str, props: Value, mute: bool) -> Value {
        json!({"id": id, "type": "PipeWire:Interface:Node", "info": {"state": state, "props": props, "params": {"Props": [{"mute": mute, "channelVolumes": [0.125, 0.125]}, {}]}}})
    }
    fn link(id: u64, from: u64, to: u64) -> Value {
        json!({"id": id, "type": "PipeWire:Interface:Link", "info": {"output-node-id": from, "input-node-id": to, "state": "active", "props": {}}})
    }
    fn called(users: &[User]) -> Vec<&str> {
        users.iter().map(|u| u.called.as_str()).collect()
    }

    #[test]
    fn who_takes_from_a_microphone_that_sounds() {
        let app = |name: &str| json!({"media.class": "Stream/Input/Audio", "application.name": name, "application.process.id": "77", "application.process.binary": "/opt/z/zoom"});
        let mic = json!({"media.class": "Audio/Source", "node.name": "mic"});
        let mut g = Graph::default();
        g.take(&[
            node(1, "running", mic.clone(), false),
            node(2, "running", json!({"media.class": "Audio/Sink", "node.name": "speakers"}), false),
            node(3, "running", app("Zoom"), false),
            node(4, "running", app("Bars"), false),
            node(5, "suspended", app("Waits"), false),
            node(6, "running", json!({"media.class": "Stream/Input/Audio", "application.name": "Meter", "application.id": "org.PulseAudio.pavucontrol"}), false),
            node(7, "running", json!({"media.class": "Stream/Input/Audio", "node.name": "echo", "node.link-group": "x"}), false),
            // Bars draws what the speakers play.
            link(10, 1, 3),
            link(11, 1, 3),
            link(12, 2, 4),
            link(13, 1, 5),
            link(14, 1, 6),
            link(15, 1, 7),
            json!({"id": 9, "type": "PipeWire:Interface:Metadata", "metadata": [{"key": "default.audio.source", "value": {"name": "mic"}}]}),
        ]);
        assert_eq!(g.of_microphones(), [User { pid: 77, binary: "zoom".into(), called: "Zoom".into(), app_id: String::new() }]);
        assert_eq!(g.mute(), Some(Mute { node: "mic".into(), on: false, level: Some(0.5) }));
        g.take(&[node(1, "running", mic, true)]);
        assert!(g.of_microphones().is_empty() && g.mute().unwrap().on);
        // Something else of it changes, with no word of its volume.
        g.take(&[json!({"id": 1, "type": "PipeWire:Interface:Node", "info": {"state": "idle", "props": {"media.class": "Audio/Source", "node.name": "mic"}, "params": {}}})]);
        assert!(g.mute().unwrap().on);
        g.take(&[json!({"id": 1, "info": null})]);
        assert_eq!(g.mute(), None);
    }

    #[test]
    fn who_sees_the_camera_and_the_screen() {
        let mut g = Graph::default();
        let takes = |client: u64| json!({"media.class": if client == 20 { "Stream/Input/Unknown" } else { "Stream/Input/Video" }, "node.name": "take", "client.id": client});
        g.take(&[
            json!({"id": 20, "type": "PipeWire:Interface:Client", "info": {"props": {"application.name": "Meet", "application.process.id": 5}}}),
            json!({"id": 21, "type": "PipeWire:Interface:Client", "info": {"props": {"application.name": "Boxed", "application.process.id": 2, "pipewire.access.portal.app_id": "org.box.App"}}}),
            json!({"id": 22, "type": "PipeWire:Interface:Client", "info": {"props": {"application.process.binary": "xdg-desktop-portal-hyprland"}}}),
            node(1, "running", json!({"media.class": "Video/Source", "node.name": "x", "client.id": 22}), false),
            node(2, "running", json!({"media.class": "Video/Source", "node.name": "v4l2_input", "media.role": "Camera"}), false),
            node(3, "running", takes(20), false),
            node(4, "running", takes(21), false),
            link(10, 1, 3),
            link(11, 2, 4),
        ]);
        assert_eq!((called(&g.of_screens()), called(&g.of_cameras())), (vec!["Meet"], vec!["Boxed"]));
        assert_eq!((g.of_screens()[0].pid, g.of_cameras()[0].pid), (5, 0));
        g.take(&[json!({"id": 10, "info": null})]);
        assert!(g.of_screens().is_empty());
    }
}
