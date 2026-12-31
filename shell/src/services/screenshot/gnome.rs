//! The capture's `Desk` on GNOME Shell: the helper extension freezes the
//! screen the moment the key is pressed and keeps it on the GPU under our
//! selection windows; its pixels arrive as PNGs
//! (gnome/…/modulos/captura.js, the methods `captura.*` of docs/GNOME.md).

use std::path::{Path, PathBuf};
use std::sync::{Arc, Once};

use serde_json::{json, Value};

use super::edit::Rgb;
use super::freeze::{frames, take_png, Desk, End, Frozen, Pixels, Pointer, Screen, Taken, Window};
use super::pane::{Panes, Scene};
use crate::services::gnome;

pub struct Extension;

fn temp(name: &str) -> PathBuf {
    let dir = std::env::var_os("XDG_RUNTIME_DIR").map_or_else(std::env::temp_dir, PathBuf::from);
    dir.join(format!("nosbar-captura-{}-{name}.png", std::process::id()))
}

/// The monitors' pixels as they arrive, decoded off the session's thread.
fn listen() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        gnome::subscribe("captura.imagen", |v| {
            let Some(number) = v["numero"].as_u64() else { return };
            let out = v["out"].as_str().unwrap_or_default().to_owned();
            let (path, error) = (v["ruta"].as_str().map(PathBuf::from), v["error"].as_str().map(str::to_owned));
            std::thread::spawn(move || {
                let frame = match path {
                    Some(p) => read_rgb(&p).map(Arc::new),
                    None => Err(error.unwrap_or_default()),
                };
                frames().put(number, out, frame);
            });
        });
    });
}

fn read_rgb(path: &Path) -> Result<Rgb, String> {
    let img = take_png(path)?.into_rgb8();
    Ok(Rgb { w: img.width(), h: img.height(), data: img.into_raw() })
}

fn window(path: &Path, v: &Value) -> Window {
    Window { pixels: Pixels::File(path.into()), size: (v["w"].as_f64(), v["h"].as_f64()), shadowed: true }
}

fn pointer(v: &Value) -> Option<Pointer> {
    Some(Pointer {
        pixels: Pixels::File(v["ruta"].as_str()?.into()),
        at: (v["x"].as_f64()?, v["y"].as_f64()?),
        size: (v["w"].as_f64()?, v["h"].as_f64()?),
    })
}

impl Desk for Extension {
    fn ready(&self) {
        listen();
    }

    fn open(&self, clean: bool, clear: bool) -> Result<Frozen, String> {
        let v = gnome::call("captura.abrir", json!({"limpio": clean, "claro": clear}))?;
        Frozen::parse(&v).ok_or_else(|| "GNOME: unexpected answer to captura.abrir".into())
    }

    /// The extension puts the frozen screen in them (`shown`).
    fn panes(&self, frozen: &Frozen, scene: Scene) -> Result<Panes, String> {
        Panes::open(frozen.places.clone(), scene)
    }

    fn shown(&self) -> Result<(), String> {
        gnome::call("captura.puesta", Value::Null).map(drop)
    }

    fn bar(&self, show: bool) {
        gnome::send("captura.barra", json!({"ver": show}));
    }

    fn arrow(&self, _: &mut Panes, show: bool) {
        gnome::send("captura.flecha", json!({"ver": show}));
    }

    /// The extension takes the windows off the screen; ours end after it.
    fn close(&self, _panes: Panes, end: End) -> Result<Taken, String> {
        let path = temp("ventana");
        let asked = end.window.map_or(Value::Null, |id| json!({"id": id, "ruta": path}));
        let v = gnome::call("captura.cerrar", json!({"ventana": asked, "flecha": end.arrow, "espera": end.wait}))?;
        Ok(Taken { window: end.window.map(|_| window(&path, &v["ventana"])), arrow: pointer(&v["flecha"]) })
    }

    fn let_go(&self) {
        gnome::send("captura.cerrar", Value::Null);
    }

    /// Its key froze the screen before we heard of it.
    fn pressed_again(&self) {
        self.let_go();
    }

    fn window(&self, id: Option<u64>) -> Result<(Window, f32), String> {
        let path = temp("ventana");
        let mut ask = json!({"que": "ventana", "ruta": path});
        if let Some(id) = id {
            ask["id"] = id.into();
        }
        let v = gnome::call("captura.directa", ask)?;
        Ok((window(&path, &v), v["escala"].as_f64().unwrap_or(1.0) as f32))
    }

    fn screen(&self, out: Option<&str>, arrow: bool) -> Result<Screen, String> {
        let path = temp("pantalla");
        let mut ask = json!({"que": "pantalla", "ruta": path, "flecha": arrow});
        if let Some(out) = out {
            ask["out"] = out.into();
        }
        let v = gnome::call("captura.directa", ask)?;
        Ok(Screen {
            pixels: read_rgb(&path)?,
            arrow: pointer(&v["flecha"]),
            at: (v["x"].as_f64().unwrap_or(0.0), v["y"].as_f64().unwrap_or(0.0)),
            scale: v["escala"].as_f64().unwrap_or(1.0) as f32,
        })
    }

    fn copy_file(&self, path: &Path) -> Result<(), String> {
        gnome::call("captura.copiar", json!({"ruta": path, "tipo": "image/png"})).map(drop)
    }

    fn copy_text(&self, text: &str) -> Result<(), String> {
        gnome::call("captura.texto", json!({"texto": text})).map(drop)
    }
}
