//! A screencast portal of our own, for one program and one recording.
//!
//! gpu-screen-recorder takes a PipeWire stream (with the frames on the GPU)
//! only from `org.freedesktop.portal.ScreenCast`. The desktop's asks the user
//! what to share each time and has started without its GNOME side after a
//! boot. The stream is Mutter's, asked for directly (`cast.rs`), so the
//! recorder gets a private session bus with nothing on it but the four
//! methods it calls, which hand that stream over.

use std::collections::HashMap;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};

use zbus::blocking::{connection::Builder, Connection};
use zbus::object_server::SignalContext;
use zbus::zvariant::{ObjectPath, OwnedFd, OwnedObjectPath, OwnedValue, Value};
use zbus::{fdo, interface};

const DESKTOP: &str = "/org/freedesktop/portal/desktop";
/// The only client there is.
const CLIENT: &str = ":1.1";

/// The part of the message bus a client talks to.
#[derive(Default)]
struct Bus {
    /// Who hears that it asked for a name, and gets its connection.
    named: Option<Mutex<Sender<Connection>>>,
}

#[interface(name = "org.freedesktop.DBus")]
impl Bus {
    fn hello(&self) -> &str {
        CLIENT
    }
    fn add_match(&self, _rule: &str) {}
    fn remove_match(&self, _rule: &str) {}
    fn request_name(&self, #[zbus(connection)] conn: &zbus::Connection, _name: &str, _flags: u32) -> u32 {
        if let Some(tx) = &self.named {
            let _ = tx.lock().unwrap_or_else(|e| e.into_inner()).send(conn.clone().into());
        }
        1
    }
    fn get_name_owner(&self, name: &str) -> String {
        name.into()
    }
    fn name_has_owner(&self, name: &str) -> bool {
        name == "org.freedesktop.portal.Desktop"
    }
}

struct ScreenCast {
    node: Arc<AtomicU32>,
}

type Options = HashMap<String, OwnedValue>;

fn text(options: &Options, key: &str) -> String {
    options.get(key).and_then(|v| v.downcast_ref::<&str>().ok()).unwrap_or("x").to_owned()
}

/// Every method answers with the path of a request, whose signal has the
/// result.
async fn answer(ctxt: &SignalContext<'_>, options: &Options, results: HashMap<&str, Value<'_>>) -> fdo::Result<OwnedObjectPath> {
    let who = CLIENT.trim_start_matches(':').replace('.', "_");
    let path = format!("{DESKTOP}/request/{who}/{}", text(options, "handle_token"));
    let path = ObjectPath::try_from(path).map_err(|e| fdo::Error::InvalidArgs(e.to_string()))?;
    ctxt.connection()
        .emit_signal(Some(CLIENT), &path, "org.freedesktop.portal.Request", "Response", &(0u32, results))
        .await?;
    Ok(path.into())
}

#[interface(name = "org.freedesktop.portal.ScreenCast")]
impl ScreenCast {
    async fn create_session(&self, #[zbus(signal_context)] ctxt: SignalContext<'_>, options: Options) -> fdo::Result<OwnedObjectPath> {
        let session = format!("{DESKTOP}/session/1_1/{}", text(&options, "session_handle_token"));
        answer(&ctxt, &options, HashMap::from([("session_handle", Value::from(session))])).await
    }

    async fn select_sources(&self, #[zbus(signal_context)] ctxt: SignalContext<'_>, _session: OwnedObjectPath, options: Options) -> fdo::Result<OwnedObjectPath> {
        answer(&ctxt, &options, HashMap::new()).await
    }

    async fn start(&self, #[zbus(signal_context)] ctxt: SignalContext<'_>, _session: OwnedObjectPath, _parent: &str, options: Options) -> fdo::Result<OwnedObjectPath> {
        let streams = vec![(self.node.load(Ordering::Relaxed), HashMap::from([("source_type", Value::from(1u32))]))];
        answer(&ctxt, &options, HashMap::from([("streams", Value::from(streams))])).await
    }

    fn open_pipe_wire_remote(&self, _session: OwnedObjectPath, _options: Options) -> fdo::Result<OwnedFd> {
        let path = pipewire_socket(|k| std::env::var_os(k).map(PathBuf::from));
        let s = UnixStream::connect(&path).map_err(|e| fdo::Error::Failed(format!("{}: {e}", path.display())))?;
        Ok(std::os::fd::OwnedFd::from(s).into())
    }

    #[zbus(property, name = "version")]
    fn version(&self) -> u32 {
        5
    }
    /// Hidden, embedded or as metadata.
    #[zbus(property)]
    fn available_cursor_modes(&self) -> u32 {
        7
    }
    /// Monitors and windows.
    #[zbus(property)]
    fn available_source_types(&self) -> u32 {
        3
    }
}

/// Where libpipewire would connect.
fn pipewire_socket(var: impl Fn(&str) -> Option<PathBuf>) -> PathBuf {
    let set = |k: &str| var(k).filter(|p| !p.as_os_str().is_empty());
    let name = set("PIPEWIRE_REMOTE").unwrap_or_else(|| "pipewire-0".into());
    if name.is_absolute() {
        return name;
    }
    set("PIPEWIRE_RUNTIME_DIR").or_else(|| set("XDG_RUNTIME_DIR")).unwrap_or_else(|| "/run".into()).join(name)
}

/// Up while the recorder runs. Its libraries look for the session bus too
/// (PipeWire, for its real time priority): each connection is served.
pub struct Portal {
    path: PathBuf,
    node: Arc<AtomicU32>,
    open: Arc<Mutex<Option<Vec<Connection>>>>,
}

fn locked(open: &Mutex<Option<Vec<Connection>>>) -> std::sync::MutexGuard<'_, Option<Vec<Connection>>> {
    open.lock().unwrap_or_else(|e| e.into_inner())
}

impl Portal {
    /// A private bus at `path` that gives `node` to who asks.
    pub fn open(path: &Path, node: u32) -> Result<Self, String> {
        let node = Arc::new(AtomicU32::new(node));
        let given = node.clone();
        Self::serving(path, move |s| serve(s, given.clone())).map(|mut p| {
            p.node = node;
            p
        })
    }

    /// From now on it is this one. The recorder asks again when the one it
    /// has ends.
    pub fn give(&self, node: u32) {
        self.node.store(node, Ordering::Relaxed);
    }

    /// One with nothing on it but itself, for a program that offers
    /// something there (`share.rs`): `named` gets the connection that asks
    /// for a name.
    pub fn empty(path: &Path, named: Sender<Connection>) -> Result<Self, String> {
        Self::serving(path, move |s| {
            Builder::unix_stream(s)
                .server(zbus::Guid::generate())?
                .p2p()
                .serve_at("/org/freedesktop/DBus", Bus { named: Some(Mutex::new(named.clone())) })?
                .build()
        })
    }

    fn serving(path: &Path, serve: impl Fn(UnixStream) -> zbus::Result<Connection> + Send + 'static) -> Result<Self, String> {
        let _ = std::fs::remove_file(path);
        let listener = UnixListener::bind(path).map_err(|e| format!("{}: {e}", path.display()))?;
        let open = Arc::new(Mutex::new(Some(Vec::new())));
        let kept = open.clone();
        std::thread::Builder::new()
            .name("recorder portal".into())
            .spawn(move || {
                for stream in listener.incoming() {
                    // Closed meanwhile: this was the one that wakes it.
                    if locked(&kept).is_none() {
                        return;
                    }
                    match stream.map_err(zbus::Error::from).and_then(&serve) {
                        Ok(c) => locked(&kept).iter_mut().for_each(|all| all.push(c.clone())),
                        Err(e) => eprintln!("nosbar: recorder portal: {e}"),
                    }
                }
            })
            .map_err(|e| e.to_string())?;
        Ok(Self { path: path.to_owned(), node: Arc::default(), open })
    }

    /// For `DBUS_SESSION_BUS_ADDRESS`.
    pub fn address(&self) -> String {
        format!("unix:path={}", self.path.display())
    }
}

impl Drop for Portal {
    fn drop(&mut self) {
        locked(&self.open).take();
        let _ = UnixStream::connect(&self.path);
        let _ = std::fs::remove_file(&self.path);
    }
}

fn serve(stream: UnixStream, node: Arc<AtomicU32>) -> zbus::Result<Connection> {
    Builder::unix_stream(stream)
        .server(zbus::Guid::generate())?
        .p2p()
        .serve_at("/org/freedesktop/DBus", Bus::default())?
        .serve_at(DESKTOP, ScreenCast { node })?
        .build()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_socket_of_pipewire() {
        let at = |vars: &[(&str, &str)]| {
            let vars: Vec<(String, PathBuf)> = vars.iter().map(|(k, v)| (k.to_string(), PathBuf::from(v))).collect();
            pipewire_socket(|k| vars.iter().find(|(n, _)| n == k).map(|(_, v)| v.clone()))
        };
        assert_eq!(at(&[("XDG_RUNTIME_DIR", "/run/user/1000")]), Path::new("/run/user/1000/pipewire-0"));
        assert_eq!(at(&[("XDG_RUNTIME_DIR", "/r"), ("PIPEWIRE_REMOTE", "pw-9")]), Path::new("/r/pw-9"));
        assert_eq!(at(&[("XDG_RUNTIME_DIR", "/r"), ("PIPEWIRE_REMOTE", "/t/pw")]), Path::new("/t/pw"));
        assert_eq!(at(&[("XDG_RUNTIME_DIR", "/r"), ("PIPEWIRE_RUNTIME_DIR", "/p"), ("PIPEWIRE_REMOTE", "")]), Path::new("/p/pipewire-0"));
    }

    /// The conversation gpu-screen-recorder has, as a client.
    #[test]
    fn hands_the_stream_over() {
        use zbus::blocking::MessageIterator;
        let (ours, theirs) = UnixStream::pair().unwrap();
        let server = std::thread::spawn(move || serve(ours, Arc::new(AtomicU32::new(42))).unwrap());
        let c = Builder::unix_stream(theirs).p2p().build().unwrap();
        let _server = server.join().unwrap();
        let name: String = c
            .call_method(Some("org.freedesktop.DBus"), "/org/freedesktop/DBus", Some("org.freedesktop.DBus"), "Hello", &())
            .unwrap()
            .body()
            .deserialize()
            .unwrap();
        assert_eq!(name, CLIENT);
        let rule = zbus::MatchRule::builder().msg_type(zbus::MessageType::Signal).member("Response").unwrap().build();
        let mut signals = MessageIterator::for_match_rule(rule, &c, Some(8)).unwrap();
        let call = |method: &str, body: &dyn Fn(&str) -> zbus::Result<zbus::Message>| body(method).unwrap();
        let options = |t: &str| HashMap::from([("handle_token".to_string(), Value::from(t.to_owned())), ("session_handle_token".to_string(), Value::from("s"))]);
        let (dest, iface) = (Some("org.freedesktop.portal.Desktop"), Some("org.freedesktop.portal.ScreenCast"));
        let made: OwnedObjectPath =
            call("CreateSession", &|m| c.call_method(dest, DESKTOP, iface, m, &(options("t1"),))).body().deserialize().unwrap();
        assert_eq!(made.as_str(), format!("{DESKTOP}/request/1_1/t1"));
        let msg = signals.next().unwrap().unwrap();
        assert_eq!(msg.header().path().unwrap().as_str(), made.as_str());
        let session = ObjectPath::try_from(format!("{DESKTOP}/session/1_1/s")).unwrap();
        call("Start", &|m| c.call_method(dest, DESKTOP, iface, m, &(&session, "", options("t2"))));
        let msg = signals.next().unwrap().unwrap();
        type Streams = Vec<(u32, HashMap<String, OwnedValue>)>;
        let body = msg.body();
        let (code, mut found): (u32, HashMap<String, OwnedValue>) = body.deserialize().unwrap();
        let streams: Streams = found.remove("streams").unwrap().try_into().unwrap();
        assert_eq!((code, streams[0].0), (0, 42));
    }
}
