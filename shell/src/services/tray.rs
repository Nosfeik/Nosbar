//! StatusNotifier watcher/host. All remote calls run away from the UI thread.
//!
//! One thread takes the bus's messages in order (`Host::run`). Reading an
//! item asks its program for all of its properties, and a program may be
//! stuck: every read runs in a thread of its own and at most one per item.
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::num::NonZeroU32;
use std::sync::{mpsc, Arc, Mutex, OnceLock};
use std::time::Duration;
use zbus::blocking::{Connection, MessageIterator, Proxy};
use zbus::zvariant::{OwnedValue, Value as ZValue};

use super::tray_icon::{self, Pic};

const WATCHER: &str = "org.kde.StatusNotifierWatcher";
const PATH: &str = "/StatusNotifierWatcher";
const ITEM: &str = "org.kde.StatusNotifierItem";
const DBUSMENU: &str = "com.canonical.dbusmenu";
/// Where Qt and Chromium put their item, and libappindicator its items.
const ITEM_PATH: &str = "/StatusNotifierItem";
const AYATANA: &str = "/org/ayatana/NotificationItem";
/// Between two reads of an item that changes all the time (a spinner).
const PACE: Duration = Duration::from_millis(150);
type Props = HashMap<String, OwnedValue>;
type Pixmaps = Vec<(i32, i32, Vec<u8>)>;
type MenuLayout = (u32, (i32, Props, Vec<OwnedValue>));
type Registry = Arc<Mutex<BTreeMap<String, Item>>>;
static CONNECTION: OnceLock<Connection> = OnceLock::new();
static ITEMS: OnceLock<Registry> = OnceLock::new();

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct Icon {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub theme_path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub png_path: Option<String>,
    /// Ready to draw (overlay included), readable on a dark and on a light
    /// background (`tray_icon::prepare`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dark: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub light: Option<String>,
}
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct Item {
    pub id: String,
    /// The unique name of its connection.
    pub service: String,
    pub path: String,
    pub title: String,
    pub status: String,
    pub icon: Icon,
    /// What to remember it by between sessions: its id, or its program's
    /// name when the id says nothing (every Electron app is
    /// "chrome_status_icon_1").
    #[serde(default)]
    pub app: String,
    /// It asks for attention and has no icon of its own for it.
    #[serde(default)]
    pub attention: bool,
    #[serde(skip)]
    pid: u32,
    /// The well-known name it registered with: Qt drops only this one when
    /// it hides its icon.
    #[serde(skip)]
    name: String,
    #[serde(skip)]
    menu: String,
    #[serde(skip)]
    item_is_menu: bool,
}
impl Item {
    pub fn visible(&self) -> bool {
        self.status != "Passive"
    }
    pub fn key(&self) -> String {
        format!("{}{}", self.service, self.path)
    }
}
fn string(p: &Props, k: &str) -> String {
    p.get(k)
        .and_then(|v| <&str>::try_from(v).ok())
        .unwrap_or("")
        .into()
}
fn boolean(p: &Props, k: &str, default: bool) -> bool {
    p.get(k)
        .and_then(|v| bool::try_from(v).ok())
        .unwrap_or(default)
}
fn integer(p: &Props, k: &str) -> i32 {
    p.get(k).and_then(|v| i32::try_from(v).ok()).unwrap_or(0)
}
fn pixmaps(p: &Props, k: &str) -> Option<Pic> {
    tray_icon::from_pixmaps(Pixmaps::try_from(p.get(k)?.try_clone().ok()?).ok()?)
}
/// SNI pixels are straight alpha, network-order ARGB (including on little endian).
pub fn pixmap_rgba(w: i32, h: i32, bytes: &[u8]) -> Option<Vec<u8>> {
    if w <= 0 || h <= 0 || w > 4096 || h > 4096 {
        return None;
    }
    let len = (w as usize).checked_mul(h as usize)?.checked_mul(4)?;
    if bytes.len() != len {
        return None;
    }
    Some(
        bytes
            .as_chunks::<4>().0.iter()
            .flat_map(|p| [p[1], p[2], p[3], p[0]])
            .collect(),
    )
}
fn item_proxy<'a>(c: &'a Connection, i: &'a Item) -> zbus::Result<Proxy<'a>> {
    Proxy::new(c, i.service.as_str(), i.path.as_str(), ITEM)
}
fn load(c: &Connection, service: &str, path: &str) -> zbus::Result<Item> {
    let bus = zbus::blocking::fdo::DBusProxy::new(c)?;
    let owner = bus.get_name_owner(service.try_into()?)?.to_string();
    let pid = bus.get_connection_unix_process_id(owner.as_str().try_into()?).unwrap_or(0);
    let proxy = Proxy::new(c, owner.as_str(), path, "org.freedesktop.DBus.Properties")?;
    let p: Props = proxy.call("GetAll", &(ITEM,))?;
    drop(proxy);
    let status = string(&p, "Status");
    let theme_path = string(&p, "IconThemePath");
    let named = |k: &str| Some(string(&p, k)).filter(|s| !s.is_empty());
    let picture = |name: &str, pixmap: &str| {
        named(name).and_then(|n| tray_icon::from_name(&n, &theme_path)).or_else(|| pixmaps(&p, pixmap))
    };
    // NeedsAttention: its own icon for it, or the normal one with a dot.
    let special = (status == "NeedsAttention").then(|| (picture("AttentionIconName", "AttentionIconPixmap"), "AttentionIcon"));
    let special = special.and_then(|(pic, k)| pic.map(|pic| (pic, k)));
    let attention = status == "NeedsAttention" && special.is_none();
    let (picture, prefix) = match special {
        Some((pic, k)) => (Some(pic), k),
        None => (picture("IconName", "IconPixmap"), "Icon"),
    };
    let png_path = pixmaps(&p, &format!("{prefix}Pixmap")).and_then(|pic| pic.save());
    let overlay = named("OverlayIconName")
        .and_then(|n| tray_icon::from_name(&n, &theme_path))
        .or_else(|| pixmaps(&p, "OverlayIconPixmap"));
    let (dark, light) = match picture.or_else(|| tray_icon::from_name("application-x-executable", "")) {
        Some(pic) => tray_icon::prepare(pic, overlay),
        None => (None, None),
    };
    // Read ToolTip as well: some clients provide the title only in this struct.
    let tooltip = p
        .get("ToolTip")
        .and_then(|v| v.try_clone().ok())
        .and_then(|v| <(String, Pixmaps, String, String)>::try_from(v).ok())
        .map(|t| t.2)
        .unwrap_or_default();
    let id = string(&p, "Id");
    let program = program(pid);
    let app = if id.is_empty() || id.starts_with("chrome_status_icon") { program } else { id.clone() };
    let title = [string(&p, "Title"), tooltip, app.clone()].into_iter().find(|t| !t.trim().is_empty()).unwrap_or_default();
    let menu = p
        .get("Menu")
        .and_then(|v| <&zbus::zvariant::ObjectPath>::try_from(v).ok())
        .map(ToString::to_string)
        .unwrap_or_default();
    Ok(Item {
        id,
        service: owner,
        path: path.into(),
        title,
        status,
        icon: Icon {
            name: named(&format!("{prefix}Name")),
            theme_path: Some(theme_path.clone()).filter(|s| !s.is_empty()),
            png_path,
            dark,
            light,
        },
        app,
        attention,
        pid,
        name: if service.starts_with(':') { String::new() } else { service.into() },
        menu,
        item_is_menu: boolean(&p, "ItemIsMenu", false),
    })
}
/// The name of a process: its program, or the app an Electron runs.
fn program(pid: u32) -> String {
    let line = std::fs::read(format!("/proc/{pid}/cmdline")).unwrap_or_default();
    let args: Vec<String> = line.split(|b| *b == 0).map(|a| String::from_utf8_lossy(a).into_owned()).collect();
    program_of(&args)
}
fn program_of(args: &[String]) -> String {
    let stem = |p: &str| {
        let p = std::path::Path::new(p);
        let own = p.file_stem().and_then(|n| n.to_str()).unwrap_or("");
        match own {
            "app" | "main" | "index" | "resources" => p.parent().and_then(|d| d.file_name()).and_then(|n| n.to_str()).unwrap_or(own),
            _ => own,
        }
        .to_owned()
    };
    let exe = args.first().map(|a| stem(a)).unwrap_or_default();
    if exe.starts_with("electron") {
        if let Some(app) = args[1..].iter().find(|a| a.contains('/') && !a.starts_with('-')) {
            return stem(app);
        }
    }
    exe
}
/// Always in the same order, whatever order the programs started in.
fn publish(items: &Registry) {
    let mut list: Vec<Item> = items.lock().unwrap().values().cloned().collect();
    list.sort_by_cached_key(|i| (i.app.to_lowercase(), i.key()));
    crate::bus::publish("tray", &json!({ "items": list }));
}
enum Event {
    Register(String, String),
    Loaded(String, Option<Box<Item>>),
    Message(zbus::Message),
}
struct Watcher {
    tx: mpsc::Sender<Event>,
    items: Registry,
}
#[zbus::interface(name = "org.kde.StatusNotifierWatcher")]
impl Watcher {
    fn register_status_notifier_item(
        &self,
        service: String,
        #[zbus(header)] header: zbus::message::Header<'_>,
    ) -> zbus::fdo::Result<()> {
        let sender = header
            .sender()
            .ok_or_else(|| zbus::fdo::Error::InvalidArgs("missing sender".into()))?
            .to_string();
        let (service, path) = if service.starts_with('/') {
            (sender, service)
        } else {
            (service, ITEM_PATH.into())
        };
        self.tx
            .send(Event::Register(service, path))
            .map_err(|e| zbus::fdo::Error::Failed(e.to_string()))
    }
    fn register_status_notifier_host(&self, _service: String) {}
    #[zbus(property)]
    fn registered_status_notifier_items(&self) -> Vec<String> {
        self.items.lock().unwrap().keys().cloned().collect()
    }
    #[zbus(property)]
    fn is_status_notifier_host_registered(&self) -> bool {
        true
    }
    #[zbus(property)]
    fn protocol_version(&self) -> i32 {
        0
    }
    #[zbus(signal)]
    async fn status_notifier_item_registered(
        ctxt: &zbus::SignalContext<'_>,
        service: &str,
    ) -> zbus::Result<()>;
    #[zbus(signal)]
    async fn status_notifier_item_unregistered(
        ctxt: &zbus::SignalContext<'_>,
        service: &str,
    ) -> zbus::Result<()>;
    #[zbus(signal)]
    async fn status_notifier_host_registered(ctxt: &zbus::SignalContext<'_>) -> zbus::Result<()>;
}
pub fn start() {
    std::thread::spawn(|| {
        tray_icon::clean();
        if let Err(e) = serve() {
            eprintln!("nosbar: tray: {e}");
        }
    });
}
/// What the bus sends us: who the watcher is, what it says, and the signals
/// of the registered items (`follow_rules`). Nothing else of the session's
/// traffic wakes this process.
const RULES: [&str; 2] = [
    "type='signal',sender='org.freedesktop.DBus',member='NameOwnerChanged',arg0='org.kde.StatusNotifierWatcher'",
    "type='signal',sender='org.kde.StatusNotifierWatcher',interface='org.kde.StatusNotifierWatcher'",
];
/// An item changes, or its program (or just its name) goes away.
fn follow_rules(service: &str, path: &str) -> [String; 3] {
    [
        format!("type='signal',sender='{service}',path='{path}',interface='{ITEM}'"),
        format!("type='signal',sender='{service}',path='{path}',interface='org.freedesktop.DBus.Properties',member='PropertiesChanged',arg0='{ITEM}'"),
        format!("type='signal',sender='org.freedesktop.DBus',member='NameOwnerChanged',arg0='{service}'"),
    ]
}
/// While its menu is open.
fn menu_rule(i: &Item) -> String {
    format!("type='signal',sender='{}',path='{}',interface='{DBUSMENU}'", i.service, i.menu)
}

fn match_rule(c: &Connection, method: &str, rule: &str) -> zbus::Result<()> {
    c.call_method(Some("org.freedesktop.DBus"), "/org/freedesktop/DBus", Some("org.freedesktop.DBus"), method, &(rule,))
        .map(|_| ())
}
/// The same without waiting: the bus takes our messages in order.
fn send_rule(c: &Connection, method: &str, rule: &str) {
    let msg = zbus::Message::method("/org/freedesktop/DBus", method)
        .and_then(|m| m.destination("org.freedesktop.DBus")?.interface("org.freedesktop.DBus")?.with_flags(zbus::message::Flags::NoReplyExpected)?.build(&(rule,)));
    if let Ok(msg) = msg {
        let _ = c.send(&msg);
    }
}

/// Serial of an introspection sent to look for items → who it went to.
type Probes = Arc<Mutex<HashMap<NonZeroU32, String>>>;

struct Host {
    c: Connection,
    tx: mpsc::Sender<Event>,
    items: Registry,
    /// The watcher is ours (else we follow someone else's).
    own: bool,
    host: String,
    /// Reads in flight; true = it changed meanwhile, read it again.
    busy: HashMap<String, bool>,
    /// Name and path of the items whose signals the bus sends us.
    followed: HashSet<(String, String)>,
    probes: Probes,
}

fn serve() -> zbus::Result<()> {
    let c = Connection::session()?;
    let items = ITEMS.get_or_init(Default::default).clone();
    let (tx, rx) = mpsc::channel();
    c.object_server().at(PATH, Watcher { tx: tx.clone(), items: items.clone() })?;
    for rule in RULES {
        match_rule(&c, "AddMatch", rule)?;
    }
    let probes = Probes::default();
    let (messages, msg_tx, asked) = (MessageIterator::from(&c), tx.clone(), probes.clone());
    std::thread::spawn(move || {
        for msg in messages.flatten() {
            let ours = match msg.message_type() {
                zbus::MessageType::Signal => true,
                zbus::MessageType::MethodReturn | zbus::MessageType::Error => {
                    msg.header().reply_serial().is_some_and(|s| asked.lock().unwrap().contains_key(&s))
                }
                _ => false,
            };
            if ours && msg_tx.send(Event::Message(msg)).is_err() {
                break;
            }
        }
    });
    let host = format!("org.kde.StatusNotifierHost-{}", std::process::id());
    c.request_name(host.as_str())?;
    // In line for the name: with another tray running (GNOME's AppIndicator
    // extension) the bus hands it to us the moment that one leaves.
    let own = c
        .request_name_with_flags(WATCHER, Default::default())
        .is_ok_and(|r| r == zbus::fdo::RequestNameReply::PrimaryOwner);
    let mut h = Host { c, tx, items, own, host, busy: HashMap::new(), followed: HashSet::new(), probes };
    let _ = CONNECTION.set(h.c.clone());
    publish(&h.items);
    if own {
        h.took_over();
    } else {
        h.follow();
    }
    for event in rx {
        h.event(event);
    }
    Ok(())
}

impl Host {
    fn emit(&self, signal: &str, key: Option<&str>) {
        let _ = match key {
            Some(k) => self.c.emit_signal(None::<&str>, PATH, WATCHER, signal, &(k,)),
            None => self.c.emit_signal(None::<&str>, PATH, WATCHER, signal, &()),
        };
    }

    /// The watcher is ours: programs that listen register themselves again.
    /// Not all do, so look for the items that are already there.
    fn took_over(&mut self) {
        self.own = true;
        self.emit("StatusNotifierHostRegistered", None);
        let Ok(names) = zbus::blocking::fdo::DBusProxy::new(&self.c).and_then(|d| Ok(d.list_names()?)) else {
            return;
        };
        let me = self.c.unique_name().map(ToString::to_string).unwrap_or_default();
        for name in names.iter().map(|n| n.as_str()) {
            if name.contains(".StatusNotifierItem-") {
                self.add(name.into(), ITEM_PATH.into());
            } else if name.starts_with(':') && name != me {
                self.probe(name);
            }
        }
    }

    /// Ask `name` for its libappindicator items, without waiting for it.
    fn probe(&self, name: &str) {
        let msg = zbus::Message::method(AYATANA, "Introspect")
            .and_then(|m| m.interface("org.freedesktop.DBus.Introspectable")?.destination(name)?.build(&()));
        if let Ok(msg) = msg {
            self.probes.lock().unwrap().insert(msg.primary_header().serial_num(), name.into());
            let _ = self.c.send(&msg);
        }
    }

    /// Another tray has the watcher: its items are ours too.
    fn follow(&mut self) {
        let Ok(w) = Proxy::new(&self.c, WATCHER, PATH, WATCHER) else { return };
        let _: Result<(), _> = w.call("RegisterStatusNotifierHost", &(&self.host,));
        for s in w.get_property::<Vec<String>>("RegisteredStatusNotifierItems").unwrap_or_default() {
            if let Some((service, path)) = split(&s) {
                self.add(service, path);
            }
        }
    }

    /// An item to show: its signals first, so no change gets lost.
    fn add(&mut self, service: String, path: String) {
        // They go into a match rule.
        if zbus::names::BusName::try_from(service.as_str()).is_err() || zbus::zvariant::ObjectPath::try_from(path.as_str()).is_err() {
            return;
        }
        if self.followed.insert((service.clone(), path.clone())) {
            follow_rules(&service, &path).iter().for_each(|r| send_rule(&self.c, "AddMatch", r));
        }
        self.read(service, path, Duration::ZERO);
    }
    fn unfollow(&mut self, service: &str, path: &str) {
        if self.followed.remove(&(service.into(), path.into())) {
            follow_rules(service, path).iter().for_each(|r| send_rule(&self.c, "RemoveMatch", r));
        }
    }

    /// Read an item in a thread of its own.
    fn read(&mut self, service: String, path: String, wait: Duration) {
        let key = format!("{service}{path}");
        if let Some(again) = self.busy.get_mut(&key) {
            *again = true;
            return;
        }
        self.busy.insert(key.clone(), false);
        let (c, tx) = (self.c.clone(), self.tx.clone());
        std::thread::spawn(move || {
            std::thread::sleep(wait);
            // Some register before their object is there.
            let item = load(&c, &service, &path).or_else(|_| {
                std::thread::sleep(Duration::from_millis(400));
                load(&c, &service, &path)
            });
            let _ = tx.send(Event::Loaded(key, item.ok().map(Box::new)));
        });
    }

    fn remove(&mut self, which: impl Fn(&Item) -> bool) {
        let gone: Vec<Item> = {
            let mut items = self.items.lock().unwrap();
            let gone: Vec<String> = items.iter().filter(|(_, i)| which(i)).map(|(k, _)| k.clone()).collect();
            gone.iter().filter_map(|k| items.remove(k)).collect()
        };
        if gone.is_empty() {
            return;
        }
        for item in &gone {
            self.unfollow(&item.service, &item.path);
            self.unfollow(&item.name, &item.path);
            let key = item.key();
            if self.own {
                self.emit("StatusNotifierItemUnregistered", Some(&key));
            }
            menu_gone(&key);
        }
        publish(&self.items);
    }

    fn event(&mut self, event: Event) {
        match event {
            Event::Register(service, path) => self.add(service, path),
            Event::Loaded(key, item) => {
                let again = self.busy.remove(&key).unwrap_or(false);
                match item {
                    Some(mut item) => {
                        let key = item.key();
                        let old = self.items.lock().unwrap().get(&key).cloned();
                        if item.name.is_empty() {
                            item.name = old.as_ref().map(|o| o.name.clone()).unwrap_or_default();
                        }
                        let (service, path) = (item.service.clone(), item.path.clone());
                        self.items.lock().unwrap().insert(key.clone(), *item);
                        if self.own && old.is_none() {
                            self.emit("StatusNotifierItemRegistered", Some(&key));
                        }
                        publish(&self.items);
                        if again {
                            self.read(service, path, PACE);
                        }
                    }
                    // Its object is gone (or its program): so is its icon.
                    None => {
                        self.remove(|i| i.key() == key || format!("{}{}", i.name, i.path) == key);
                        if let Some((service, path)) = split(&key) {
                            self.unfollow(&service, &path);
                        }
                    }
                }
            }
            Event::Message(msg) => {
                if let Some(serial) = msg.header().reply_serial() {
                    let name = self.probes.lock().unwrap().remove(&serial);
                    let xml = msg.body().deserialize::<String>().unwrap_or_default();
                    if let Some(name) = name {
                        for node in child_nodes(&xml) {
                            self.add(name.clone(), format!("{AYATANA}/{node}"));
                        }
                    }
                    return;
                }
                self.signal(&msg);
            }
        }
    }

    fn signal(&mut self, msg: &zbus::Message) {
        let h = msg.header();
        let member = h.member().map(|m| m.as_str()).unwrap_or("");
        let iface = h.interface().map(|m| m.as_str()).unwrap_or("");
        let sender = h.sender().map(|s| s.as_str()).unwrap_or("");
        let path = h.path().map(|s| s.as_str()).unwrap_or("");
        match (iface, member) {
            ("org.freedesktop.DBus", "NameOwnerChanged") => {
                let Ok((name, old, new)) = msg.body().deserialize::<(String, String, String)>() else { return };
                if name == WATCHER {
                    if Some(new.as_str()) == self.c.unique_name().map(|n| n.as_str()) {
                        self.took_over();
                    } else {
                        self.own = false;
                        if !new.is_empty() {
                            self.follow();
                        }
                    }
                } else if !old.is_empty() && old != new {
                    self.remove(|i| i.service == name || i.name == name);
                }
            }
            (WATCHER, "StatusNotifierItemRegistered") if !self.own => {
                if let Some((service, path)) = msg.body().deserialize::<String>().ok().and_then(|s| split(&s)) {
                    self.add(service, path);
                }
            }
            (WATCHER, "StatusNotifierItemUnregistered") if !self.own => {
                if let Some((name, path)) = msg.body().deserialize::<String>().ok().and_then(|s| split(&s)) {
                    self.remove(|i| (i.service == name || i.name == name) && i.path == path);
                }
            }
            (DBUSMENU, "LayoutUpdated" | "ItemsPropertiesUpdated") => menu_changed(sender, path),
            (ITEM, _) | ("org.freedesktop.DBus.Properties", _) => {
                let key = format!("{sender}{path}");
                if self.items.lock().unwrap().contains_key(&key) {
                    self.read(sender.into(), path.into(), Duration::from_millis(20));
                }
            }
            _ => {}
        }
    }
}

/// ":1.5/StatusNotifierItem" → name and path. Some watchers (GNOME's
/// AppIndicator) give only the name.
fn split(s: &str) -> Option<(String, String)> {
    let n = s.find('/').unwrap_or(s.len());
    let path = if n < s.len() { &s[n..] } else { ITEM_PATH };
    (n > 0).then(|| (s[..n].into(), path.into()))
}

/// `<node name="x"/>` right under the root of an introspection.
fn child_nodes(xml: &str) -> Vec<String> {
    xml.split("<node name=\"").skip(1).filter_map(|s| s.split('"').next()).filter(|n| !n.is_empty() && !n.contains('/')).map(str::to_owned).collect()
}

#[derive(Clone, Debug)]
pub enum Action {
    Activate,
    Secondary,
    Menu(i32),
    Scroll(i32),
    Click(i32),
}
/// Wayland: the last press on one of our surfaces, in the compositor's
/// global logical coordinates (set by the Wayland backend).
static PRESS: std::sync::Mutex<(i32, i32)> = std::sync::Mutex::new((0, 0));

pub fn set_pointer(at: (i32, i32)) {
    *PRESS.lock().unwrap_or_else(|e| e.into_inner()) = at;
}

/// X11: the root pointer, physical screen pixels. Wayland: where the click
/// on the tray icon was (clients can't ask for the pointer).
fn pointer() -> (i32, i32) {
    if crate::session::is_wayland() {
        return *PRESS.lock().unwrap_or_else(|e| e.into_inner());
    }
    use x11rb::connection::Connection as _;
    use x11rb::protocol::xproto::ConnectionExt as _;
    x11rb::connect(None)
        .ok()
        .and_then(|(c, s)| c.query_pointer(c.setup().roots[s].root).ok()?.reply().ok())
        .map(|p| (p.root_x as i32, p.root_y as i32))
        .unwrap_or((0, 0))
}
fn item(key: &str) -> Option<(&'static Connection, Item)> {
    Some((CONNECTION.get()?, ITEMS.get()?.lock().ok()?.get(key).cloned()?))
}
/// GNOME raises a window only with a token of the click that asked for it.
fn allow_focus(c: &Connection, i: &Item) {
    if !super::gnome::serves("bandeja.token") {
        return;
    }
    if let (Ok(Value::String(token)), Ok(p)) = (super::gnome::call("bandeja.token", json!({"pid": i.pid})), item_proxy(c, i)) {
        // Qt and Chromium have it; the extension covers the others by pid.
        let _: Result<(), _> = p.call("ProvideXdgActivationToken", &(token,));
    }
}
/// `live`: a click that is its menu opens the one that follows the program
/// (`tray_tree`, the notch's); the settings are of the UI thread.
pub fn action(key: String, action: Action, live: bool) {
    std::thread::spawn(move || {
        let Some((c, i)) = item(&key) else { return };
        let Ok(p) = item_proxy(c, &i) else { return };
        let (x, y) = pointer();
        match action {
            Action::Activate => {
                allow_focus(c, &i);
                if i.item_is_menu || p.call::<_, _, ()>("Activate", &(x, y)).is_err() {
                    if live {
                        live_menu(c, i.clone());
                    } else {
                        open_menu(c, &i, 0);
                    }
                }
            }
            Action::Secondary => {
                allow_focus(c, &i);
                let _: Result<(), _> = p.call("SecondaryActivate", &(x, y));
            }
            Action::Scroll(delta) => {
                // Plasma's sign, up is positive; libayatana reads it the other way.
                let delta = if i.path.starts_with("/org/ayatana/") { -delta } else { delta };
                let _: Result<(), _> = p.call("Scroll", &(delta, "vertical"));
            }
            Action::Menu(parent) => open_menu(c, &i, parent),
            Action::Click(id) => {
                allow_focus(c, &i);
                if let Ok(m) = menu_proxy(c, &i) {
                    menu_event(&m, id, "clicked");
                }
            }
        }
    });
}
fn menu_proxy<'a>(c: &'a Connection, i: &'a Item) -> zbus::Result<Proxy<'a>> {
    Proxy::new(c, i.service.as_str(), i.menu.as_str(), DBUSMENU)
}
fn menu_event(m: &Proxy<'_>, id: i32, what: &str) {
    let _: Result<(), _> = m.call("Event", &(id, what, ZValue::I32(0), 0u32));
}
/// "Ctrl+Shift+Q" of a dbusmenu `shortcut` (only the first combination).
fn shortcut(p: &Props) -> String {
    let keys = p
        .get("shortcut")
        .and_then(|v| v.try_clone().ok())
        .and_then(|v| Vec::<Vec<String>>::try_from(v).ok())
        .and_then(|v| v.into_iter().next())
        .unwrap_or_default();
    keys.iter()
        .map(|k| match k.as_str() {
            "Control" => "Ctrl",
            "plus" => "+",
            "minus" => "-",
            k => k,
        })
        .map(|k| if k.chars().count() == 1 { k.to_uppercase() } else { k.to_owned() })
        .collect::<Vec<_>>()
        .join("+")
}
fn menu_icon(p: &Props, theme_path: &str) -> (Option<String>, Option<String>) {
    let data = p.get("icon-data").and_then(|v| v.try_clone().ok()).and_then(|v| Vec::<u8>::try_from(v).ok());
    let pic = data
        .and_then(|d| tray_icon::from_png(&d))
        .or_else(|| Some(string(p, "icon-name")).filter(|n| !n.is_empty()).and_then(|n| tray_icon::from_name(&n, theme_path)));
    pic.map(|pic| tray_icon::prepare(pic, None)).unwrap_or_default()
}
fn menu_node(id: i32, p: Props, children: Vec<OwnedValue>, theme_path: &str, depth: usize) -> Value {
    let mut nodes = Vec::new();
    if depth < 16 {
        for child in children {
            if let Ok((id, p, c)) = <(i32, Props, Vec<OwnedValue>)>::try_from(child) {
                nodes.push(menu_node(id, p, c, theme_path, depth + 1));
            }
        }
    }
    let (dark, light) = menu_icon(&p, theme_path);
    json!({
        "id": id,
        "label": string(&p, "label"),
        "separator": string(&p, "type") == "separator",
        "enabled": boolean(&p, "enabled", true),
        "visible": boolean(&p, "visible", true),
        "toggle": string(&p, "toggle-type"),
        "checked": integer(&p, "toggle-state") == 1,
        "submenu": string(&p, "children-display") == "submenu",
        "shortcut": shortcut(&p),
        "alert": matches!(string(&p, "disposition").as_str(), "alert" | "warning"),
        "dark": dark,
        "light": light,
        "children": nodes,
    })
}
fn layout(m: &Proxy<'_>, i: &Item, parent: i32) -> Option<Value> {
    let (_, (id, p, children)): MenuLayout = m.call("GetLayout", &(parent, -1i32, Vec::<String>::new())).ok()?;
    Some(menu_node(id, p, children, i.icon.theme_path.as_deref().unwrap_or(""), 0))
}
fn has_menu(i: &Item) -> bool {
    !i.menu.is_empty() && i.menu != "/"
}
static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
fn next_seq() -> u64 {
    SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}
fn open_menu(c: &Connection, i: &Item, parent: i32) {
    let root = has_menu(i).then(|| menu_proxy(c, i).ok()).flatten().and_then(|m| {
        let _: Result<bool, _> = m.call("AboutToShow", &(parent,));
        layout(&m, i, parent)
    });
    match root {
        Some(root) => crate::bus::publish("tray_menu", &json!({"key": i.key(), "title": i.title, "root": root, "seq": next_seq()})),
        None => context_menu(c, i),
    }
}
fn context_menu(c: &Connection, i: &Item) {
    if let Ok(p) = item_proxy(c, i) {
        let _: Result<(), _> = p.call("ContextMenu", &pointer());
    }
}

// ---------------------------------------------------------------- the open menu

/// The menu on screen: `tray_tree` follows it while it is open, submenus
/// included. `{key, title, root, seq}`, null when it goes away on its own.
struct Live {
    item: Item,
    seq: u64,
    /// Being read; `again` = it changed meanwhile.
    busy: bool,
    again: bool,
}
static LIVE: Mutex<Option<Live>> = Mutex::new(None);

fn live() -> std::sync::MutexGuard<'static, Option<Live>> {
    LIVE.lock().unwrap_or_else(|e| e.into_inner())
}

/// Open the menu of an item and follow it until `menu_close`.
pub fn menu_open(key: String) {
    std::thread::spawn(move || {
        if let Some((c, i)) = item(&key) {
            live_menu(c, i);
        }
    });
}
fn live_menu(c: &Connection, i: Item) {
    if !has_menu(&i) {
        return context_menu(c, &i);
    }
    let Ok(m) = menu_proxy(c, &i) else { return };
    let seq = next_seq();
    let old = live().replace(Live { item: i.clone(), seq, busy: true, again: false });
    send_rule(c, "AddMatch", &menu_rule(&i));
    if let Some(old) = old {
        send_rule(c, "RemoveMatch", &menu_rule(&old.item));
    }
    let _: Result<bool, _> = m.call("AboutToShow", &(0,));
    menu_event(&m, 0, "opened");
    if !read_live(c, seq) {
        menu_close();
        context_menu(c, &i);
    }
}
/// A submenu shows: its program may fill it only now.
pub fn menu_enter(id: i32) {
    std::thread::spawn(move || {
        let Some((i, seq)) = live().as_ref().map(|l| (l.item.clone(), l.seq)) else { return };
        let Some(c) = CONNECTION.get() else { return };
        let Ok(m) = menu_proxy(c, &i) else { return };
        let _: Result<bool, _> = m.call("AboutToShow", &(id,));
        menu_event(&m, id, "opened");
        if live().as_mut().is_some_and(|l| l.seq == seq && !std::mem::replace(&mut l.busy, true)) {
            read_live(c, seq);
        }
    });
}
/// An entry of the open menu was clicked; `close`: and the menu goes away.
/// Its program hears it in that order.
pub fn menu_click(id: i32, close: bool) {
    let item = {
        let mut l = live();
        let item = l.as_ref().map(|l| l.item.clone());
        if close {
            l.take();
        }
        item
    };
    let Some(i) = item else { return };
    std::thread::spawn(move || {
        let Some(c) = CONNECTION.get() else { return };
        allow_focus(c, &i);
        if let Ok(m) = menu_proxy(c, &i) {
            menu_event(&m, id, "clicked");
        }
        if close {
            closed(c, &i);
        }
    });
}
pub fn menu_close() {
    let Some(l) = live().take() else { return };
    std::thread::spawn(move || {
        if let Some(c) = CONNECTION.get() {
            closed(c, &l.item);
        }
    });
}
fn closed(c: &Connection, i: &Item) {
    send_rule(c, "RemoveMatch", &menu_rule(i));
    if let Ok(m) = menu_proxy(c, i) {
        menu_event(&m, 0, "closed");
    }
}
/// Publish the open menu, again while it changes; false = it can't be read.
fn read_live(c: &Connection, seq: u64) -> bool {
    loop {
        let Some(i) = live().as_ref().filter(|l| l.seq == seq).map(|l| l.item.clone()) else { return true };
        let Some(root) = menu_proxy(c, &i).ok().and_then(|m| layout(&m, &i, 0)) else { return false };
        let mut l = live();
        let Some(l) = l.as_mut().filter(|l| l.seq == seq) else { return true };
        crate::bus::publish("tray_tree", &json!({"key": i.key(), "title": i.title, "root": root, "seq": seq}));
        if !std::mem::take(&mut l.again) {
            l.busy = false;
            return true;
        }
    }
}
/// The program changed a menu: read it again if it is the open one.
fn menu_changed(sender: &str, path: &str) {
    let mut l = live();
    let Some(l) = l.as_mut().filter(|l| l.item.service == sender && l.item.menu == path) else { return };
    if std::mem::replace(&mut l.busy, true) {
        l.again = true;
        return;
    }
    let seq = l.seq;
    std::thread::spawn(move || {
        // Programs change several entries at once.
        std::thread::sleep(Duration::from_millis(30));
        if let Some(c) = CONNECTION.get() {
            read_live(c, seq);
        }
    });
}
/// The item of the open menu is gone.
fn menu_gone(key: &str) {
    if live().as_ref().is_some_and(|l| l.item.key() == key) {
        menu_close();
        crate::bus::publish("tray_tree", &Value::Null);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn argb_network_order() {
        assert_eq!(
            pixmap_rgba(2, 1, &[128, 255, 3, 4, 0, 1, 2, 3]),
            Some(vec![255, 3, 4, 128, 1, 2, 3, 0])
        );
    }
    #[test]
    fn reject_bad_pixmaps() {
        for (w, h, b) in [
            (0, 1, vec![]),
            (-1, 1, vec![]),
            (2, 2, vec![0; 15]),
            (i32::MAX, 2, vec![]),
        ] {
            assert!(pixmap_rgba(w, h, &b).is_none());
        }
    }
    #[test]
    fn item_model() {
        let i = Item {
            id: "telegram".into(),
            service: ":1.23".into(),
            path: "/StatusNotifierItem".into(),
            status: "Passive".into(),
            ..Default::default()
        };
        assert!(!i.visible());
        let v = serde_json::to_value(&i).unwrap();
        assert!(v.get("menu").is_none());
        assert_eq!(serde_json::from_value::<Item>(v).unwrap(), i);
    }

    #[test]
    fn programs_have_a_name() {
        let name = |args: &[&str]| program_of(&args.iter().map(|a| a.to_string()).collect::<Vec<_>>());
        assert_eq!(name(&["/usr/bin/Telegram", "--"]), "Telegram");
        assert_eq!(name(&["/usr/lib/electron43/electron", "--no-sandbox", "/usr/lib/vesktop/app.asar"]), "vesktop");
        assert_eq!(name(&["/usr/lib/electron43/electron"]), "electron");
        assert_eq!(name(&[]), "");
    }
    #[test]
    fn finds_libappindicator_items() {
        let xml = r#"<!DOCTYPE node><node><node name="blueman"/><node name="a/b"/><node name="x_1"></node></node>"#;
        assert_eq!(child_nodes(xml), ["blueman", "x_1"]);
        assert_eq!(split(":1.5/a/b"), Some((":1.5".into(), "/a/b".into())));
        assert_eq!(split("org.x"), Some(("org.x".into(), ITEM_PATH.into())));
        assert_eq!(split("/a/b"), None);
    }
}
