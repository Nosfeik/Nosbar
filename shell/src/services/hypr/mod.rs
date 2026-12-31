//! What GNOME's extension does (gnome/nosbar@nosfeik), done in this process
//! on Hyprland: the second end of `services/gnome.rs`. Same method and topic
//! names, same JSON (docs/GNOME.md), so views and services don't change.
//!
//! One file per part of it, each with an `init` that registers what it has:
//!
//! ```ignore
//! pub fn init() {
//!     // Rust asks (`gnome::call`, `gnome::send`, `nosbar gnome ventana …`).
//!     super::serve("ventana", |a| {
//!         let id = a["id"].as_u64().ok_or("ventana: id")?;
//!         focus(id).map(|()| Value::Null)
//!     });
//!     // Rust is told (`gnome::subscribe`, `gnome::last`).
//!     std::thread::spawn(|| listen(|on| super::publish("bloqueada", json!(on))));
//! }
//! ```
//!
//! `init` runs at start, before the other services and the UI: it registers
//! and starts threads, it doesn't wait for anything. A method whose protocol
//! is missing is not registered: `gnome::serves` is then false and callers
//! keep the way they had without it.
//!
//! What a handler can count on:
//! * it never runs on the UI thread, and may block;
//! * `a` is the JSON the caller sent (`null` with none);
//! * of one family (what is before the dot) the ones that came first start
//!   first, and a `send` has ended when the next one of its family starts;
//! * a `call` that takes long holds nobody up: it has a thread of its own.
//!   Its caller gives up after 5 s (`gnome::call`) or what it says.

use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{sync_channel, SyncSender};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use super::gnome;

pub mod apps;
pub mod aspecto;
pub mod atajos;
pub mod avisos;
pub mod captura;
pub mod cliente;
pub mod config;
pub mod dock;
pub mod espacios;
pub mod fondo;
pub mod grabadora;
pub mod portapapeles;
pub mod privacidad;
pub mod reglas;
pub mod sesion;
pub mod vistas;

pub type Reply = Result<Value, String>;
type Handler = dyn Fn(&Value) -> Reply + Send + Sync;

static RUNNING: AtomicBool = AtomicBool::new(false);

/// The daemon runs on Hyprland: every part registers what it has. First of
/// `services::start_all`.
pub fn init() {
    RUNNING.store(true, Ordering::Release);
    serve("vivo", |_| {
        crate::supervisor::beat();
        Ok(Value::Null)
    });
    serve("metodos", |_| Ok(json!(methods())));
    // The compositor first: the others ask it.
    config::init();
    espacios::init();
    vistas::init();
    atajos::init();
    aspecto::init();
    reglas::init();
    dock::init();
    captura::init();
    grabadora::init();
    privacidad::init();
    avisos::init();
    sesion::init();
    portapapeles::init();
    apps::init();
    fondo::init();
}

/// `init` ran: there is a second end.
pub fn running() -> bool {
    RUNNING.load(Ordering::Acquire)
}

// ---------------------------------------------------------------- who has what

/// Every method of the extension that Hyprland needs, by the file that has
/// it, whether it is written yet or not.
pub const METHODS: &[(&str, &[&str])] = &[
    ("mod", &["vivo", "metodos"]),
    ("espacios", &["monitor", "ventana", "espacios", "espacio", "espacios.repartir"]),
    ("vistas", &["cambiador", "overview"]),
    ("dock", &["dock"]),
    ("captura", &["captura.abrir", "captura.puesta", "captura.barra", "captura.flecha", "captura.cerrar", "captura.directa", "captura.copiar", "captura.texto", "captura.grabando"]),
    ("grabadora", &["grabadora.empieza", "grabadora.marco", "grabadora.teclas", "grabadora.tapa", "grabadora.termina"]),
    ("atajos", &["atajos.lista", "atajos.capturar", "atajos.poner", "atajos.reemplazar", "atajos.cancelar", "atajos.restablecer", "atajos.mudos"]),
    ("aspecto", &["aspecto", "colores", "tema.gtk"]),
    ("reglas", &["reglas.poner"]),
    ("privacidad", &["privacidad.ver", "privacidad.parar"]),
    ("avisos", &["bandeja.token", "agenda.ver", "agenda.fin"]),
    ("sesion", &["sesion.juego", "tema.poner", "luz.poner"]),
    ("portapapeles", &["copiar", "pegar", "abrir"]),
    ("apps", &["apps.abrir", "apps.correr", "apps.web", "apps.copiar", "apps.fijar"]),
    ("fondo", &["fondo.poner", "fondo.entrada"]),
];

/// The ones Hyprland has no use for, and why. Nobody has to write them.
pub const NOT_HERE: &[(&str, &str)] = &[
    ("vista.poner", "GNOME's activities"),
    ("mosaico.poner", "Hyprland tiles by itself: `windows.layout`"),
    ("osd.listo", "the OSD is ours: pulse.rs, brightness.rs"),
    ("sesion.confirmado", "systemctl and hl.dsp.exit ask nothing"),
    ("sesion.inactividad", "idle/wayland.rs"),
    ("monitores.aceptar", "outputs/hypr.rs"),
    ("contorno", "the dock is ours: notch/contour.rs"),
    ("brillo.poner", "brightnessctl"),
    ("brillo.paso", "brightnessctl"),
    ("entrada.poner", "input_hypr.rs"),
    ("teclado.activar", "keyboard.rs"),
    ("teclado.siguiente", "keyboard.rs"),
    ("teclado.lista", "input_hypr.rs"),
    ("libre", "only GNOME greets in front of everything: welcome.rs"),
];

/// The topics, by the file that publishes them.
pub const TOPICS: &[(&str, &[&str])] = &[
    ("espacios", &["primario", "ventana"]),
    ("dock", &["dock", "apps.fijas"]),
    ("captura", &["captura.imagen"]),
    ("grabadora", &["grabadora.puntero", gnome::KEYS]),
    ("atajos", &["atajos", "atajos.super"]),
    ("privacidad", &["privacidad"]),
    ("avisos", &["agenda", "semana", "osd"]),
    ("sesion", &["bloqueada", "tema", "luz"]),
    ("portapapeles", &["clip"]),
    ("apps", &["apps.iconos", "apps.abiertas"]),
    ("fondo", &["fondo"]),
];

fn listed(table: &[(&str, &[&str])], name: &str) -> bool {
    // The tests' own.
    name.starts_with("prueba.") || table.iter().any(|(_, names)| names.contains(&name))
}

// ---------------------------------------------------------------- the seam

#[derive(Default)]
struct Table {
    methods: Mutex<HashMap<&'static str, Arc<Handler>>>,
    /// What is waiting, by family. A family is here while a thread sees to it.
    waiting: Mutex<BTreeMap<String, VecDeque<Order>>>,
}

struct Order {
    method: String,
    f: Arc<Handler>,
    args: Value,
    /// None: nobody waits for it.
    reply: Option<SyncSender<Reply>>,
}

fn table() -> &'static Table {
    static T: OnceLock<Table> = OnceLock::new();
    T.get_or_init(Table::default)
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// Answer `method` from here on (the last one registered wins).
pub fn serve(method: &'static str, f: impl Fn(&Value) -> Reply + Send + Sync + 'static) {
    debug_assert!(listed(METHODS, method), "{method} is not in METHODS");
    lock(&table().methods).insert(method, Arc::new(f));
}

/// For the tests: these are answered, in this thread only and by nobody.
#[cfg(test)]
pub fn pretend(names: &[&'static str]) {
    PRETENDED.set(names.to_vec());
}

#[cfg(test)]
thread_local! {
    static PRETENDED: std::cell::RefCell<Vec<&'static str>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// Somebody answers `method` in this process.
pub fn has(method: &str) -> bool {
    #[cfg(test)]
    if PRETENDED.with_borrow(|p| p.contains(&method)) {
        return true;
    }
    lock(&table().methods).contains_key(method)
}

/// The names of what is answered here, in order.
pub fn methods() -> Vec<&'static str> {
    let mut all: Vec<_> = lock(&table().methods).keys().copied().collect();
    all.sort_unstable();
    all
}

/// Tell a topic, as the extension does: kept as the last value and given to
/// whoever subscribed, on this thread. Not while holding a lock their
/// handlers may want, and one topic always from the same thread: two at once
/// have no order.
pub fn publish(topic: &str, data: Value) {
    debug_assert!(listed(TOPICS, topic), "{topic} is not in TOPICS");
    gnome::told(topic, data);
}

/// `gnome::call_for` of a method of here. None: nobody has it, and there is
/// no second end at all.
pub(super) fn call(method: &str, args: &Value, wait: Duration) -> Option<Reply> {
    let (tx, rx) = sync_channel(1);
    if !order(method, args, Some(tx)) {
        return running().then(|| Err(format!("Hyprland: no {method} here")));
    }
    Some(rx.recv_timeout(wait).unwrap_or_else(|_| Err(format!("Hyprland: no answer to {method}"))))
}

/// `gnome::send`. False: this is not its end.
pub(super) fn send(method: &str, args: &Value) -> bool {
    if order(method, args, None) {
        return true;
    }
    if running() {
        // Who sent it should have asked (`gnome::serves`).
        eprintln!("nosbar: Hyprland: no {method} here");
    }
    running()
}

fn order(method: &str, args: &Value, reply: Option<SyncSender<Reply>>) -> bool {
    let Some(f) = lock(&table().methods).get(method).cloned() else { return false };
    let family = method.split('.').next().unwrap_or(method).to_owned();
    let order = Order { method: method.into(), f, args: args.clone(), reply };
    let mut waiting = lock(&table().waiting);
    if let Some(queue) = waiting.get_mut(&family) {
        queue.push_back(order);
        return true;
    }
    waiting.insert(family.clone(), VecDeque::from([order]));
    drop(waiting);
    let name = family.clone();
    if let Err(e) = std::thread::Builder::new().name("hypr".into()).spawn(move || serve_all(&name)) {
        // Whoever waits is told by its channel closing.
        lock(&table().waiting).remove(&family);
        eprintln!("nosbar: Hyprland: {method}: {e}");
    }
    true
}

/// The orders of a family, one after the other, until there are none.
fn serve_all(family: &str) {
    loop {
        let next = {
            let mut waiting = lock(&table().waiting);
            match waiting.get_mut(family).and_then(VecDeque::pop_front) {
                Some(o) => o,
                None => {
                    waiting.remove(family);
                    return;
                }
            }
        };
        match next.reply {
            None => {
                if let Err(e) = (next.f)(&next.args) {
                    eprintln!("nosbar: {}: {e}", next.method);
                }
            }
            Some(tx) => {
                let (f, args) = (next.f, next.args);
                // One that waits (for a key, for a drag) holds up nobody.
                let _ = std::thread::Builder::new().name("hypr call".into()).spawn(move || {
                    let _ = tx.send(f(&args));
                });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::channel;

    #[test]
    fn what_is_sent_ends_before_the_next_of_its_family_starts() {
        let (tx, rx) = channel();
        let slow = tx.clone();
        serve("prueba.lento", move |a| {
            std::thread::sleep(Duration::from_millis(20));
            let _ = slow.send(a["n"].as_i64());
            Ok(Value::Null)
        });
        serve("prueba.luego", move |a| {
            let _ = tx.send(a["n"].as_i64());
            Ok(json!("ya"))
        });
        assert!(send("prueba.lento", &json!({"n": 1})) && send("prueba.lento", &json!({"n": 2})));
        assert_eq!(call("prueba.luego", &json!({"n": 3}), Duration::from_secs(5)), Some(Ok(json!("ya"))));
        assert_eq!(rx.try_iter().collect::<Vec<_>>(), [Some(1), Some(2), Some(3)]);
    }

    #[test]
    fn a_call_that_waits_holds_nobody_up() {
        let (free, held) = channel::<()>();
        let held = Mutex::new(held);
        serve("prueba.espera", move |_| {
            let _ = lock(&held).recv();
            Ok(Value::Null)
        });
        serve("prueba.rapido", |_| Ok(json!(1)));
        let waits = std::thread::spawn(|| call("prueba.espera", &Value::Null, Duration::from_secs(5)));
        std::thread::sleep(Duration::from_millis(20));
        assert_eq!(call("prueba.rapido", &Value::Null, Duration::from_secs(5)), Some(Ok(json!(1))));
        free.send(()).unwrap();
        assert_eq!(waits.join().unwrap(), Some(Ok(Value::Null)));
        // And its caller gives up when it said.
        assert!(matches!(call("prueba.espera", &Value::Null, Duration::from_millis(20)), Some(Err(e)) if e.contains("no answer")));
    }

    /// Nobody has it: without a second end the pipe's own error comes, as always.
    #[test]
    fn a_method_nobody_has_is_not_from_here() {
        assert!(!has("prueba.nada") && !send("prueba.nada", &Value::Null));
        assert_eq!(call("prueba.nada", &Value::Null, Duration::from_secs(1)), None);
    }

    /// What the extension has, read from its files: `atender('x'` and the
    /// topics of `publicar('x'` and `avisar('x'`.
    fn of_the_extension(marks: &[&str]) -> Vec<String> {
        fn files(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
            for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
                match e.path() {
                    p if p.is_dir() => files(&p, out),
                    p if p.extension().is_some_and(|x| x == "js") => out.push(p),
                    _ => {}
                }
            }
        }
        let mut all = Vec::new();
        files(&std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../gnome/nosbar@nosfeik"), &mut all);
        let mut names: Vec<String> = Vec::new();
        for text in all.iter().filter_map(|p| std::fs::read_to_string(p).ok()) {
            for mark in marks {
                names.extend(text.split(mark).skip(1).filter_map(|r| r.split_once('\'')).map(|(n, _)| n.to_owned()));
            }
        }
        names.sort();
        names.dedup();
        names
    }

    #[test]
    fn every_method_and_topic_of_the_extension_has_a_place_here() {
        let methods = of_the_extension(&["atender('"]);
        assert!(methods.len() > 50, "{methods:?}");
        for m in &methods {
            let (ours, not) = (listed(METHODS, m), NOT_HERE.iter().any(|(n, _)| n == m));
            assert!(ours != not, "{m}: in METHODS or in NOT_HERE, one of them");
        }
        // Those have another way here, or no use (docs/HYPRLAND.md).
        let elsewhere = ["espacios", "avisos", "avisos.dnd", "brillo", "entrada.teclado", "entrada.ajustes", "sesion.inactividad", "reglas"];
        for t in of_the_extension(&["publicar('", "avisar('"]) {
            assert!(listed(TOPICS, &t) != elsewhere.contains(&t.as_str()), "{t}");
        }
    }

    #[test]
    fn a_name_has_one_owner() {
        for table in [METHODS, TOPICS] {
            let mut seen = std::collections::HashSet::new();
            assert!(table.iter().flat_map(|(_, names)| *names).all(|n| seen.insert(n)));
        }
    }
}
