//! Why something could not be done. The errors are said in English where they
//! happen, because the log has them too; whoever typed a command, or reads the
//! notification, has them from here in their language.

use super::english;

/// (Spanish, English), with a hole for what changes. The first one that fits.
const SAID: &[(&str, &str)] = &[
    ("nosbar ya está corriendo ({})", "already running ({})"),
    ("nosbar no está corriendo ({}): {}", "daemon not running ({}): {}"),
    ("nosbar no está corriendo", "daemon not running"),
    ("nosbar se cerró sin contestar", "daemon closed without a reply"),
    ("la barra dejó de contestar", "UI reply channel closed"),
    ("respuesta inesperada: {}", "unexpected reply: {}"),
    ("se esperaba una lista JSON de textos: {}", "expected a JSON array of strings: {}"),
    ("no se puede quitar {}: {}", "cannot remove {}: {}"),
    ("no se puede abrir {}: {}", "cannot bind {}: {}"),
    ("no existe el comando {}", "unknown command: {}"),
    ("no existe el tema {}", "unknown topic {}"),
    ("{} todavía no tiene valor", "topic {} has no value yet"),
    ("no existe la ventana {}", "unknown window {}"),
    ("ajustes: no existe la sección {}", "settings: unknown section {}"),
    ("ajustes: no existe {}", "settings: unknown key {}"),
    ("ajustes: {} no puede ser {}", "settings: invalid value for {}: {}"),
    ("no hay un preset {}", "no preset {}"),
    ("bar: la posición es left, top, right o bottom", "bar: position must be 'left', 'top', 'right' or 'bottom'"),
    ("uso: {}", "usage: {}"),
    ("no se entiende {}\nuso: {}", "unknown argument {}\nusage: {}"),
    ("{}: no se entiende {}\nuso: {}", "{}: unknown argument {}\nusage: {}"),
    ("{}: falta el valor", "{}: missing value"),
    ("rec: a {} le falta el valor", "rec: {} needs a value"),
    ("rec: --quick no tiene {}", "rec: --quick has no {}"),
    ("rec: no hay una cámara {}", "rec: no camera {}"),
    ("ya se está grabando", "already recording"),
    ("no se está grabando", "not recording"),
    ("no se grabó nada", "nothing was recorded"),
    ("la grabadora se cerró", "the recorder died"),
    ("la grabadora ya había parado", "the recorder already stopped"),
    ("la grabadora no contestó", "the recorder did not answer"),
    ("la grabadora no tiene micrófono", "the recorder has no microphone"),
    ("la grabadora solo funciona en GNOME y Hyprland", "recorder: only on GNOME and Hyprland"),
    ("{}: no es una grabación", "{}: not a recording"),
    ("{}: no tiene sonido", "{}: no sound in it"),
    ("{}: no está instalado", "{}: not installed"),
    ("{}: no está en la papelera", "{}: not in the trash"),
    ("{}: ya está ahí", "{}: it is there"),
    ("{}: no está", "{}: not there"),
    ("{}: no dio imagen", "{}: no picture"),
    ("{}: no hay nada que grabar ahí", "{}: nothing to record there"),
    ("la cámara se detuvo: {}", "camera: {}"),
    ("el portapapeles no contestó", "the clipboard thread did not answer"),
    ("no se pudo usar el portapapeles", "could not take the clipboard"),
    ("no hay una terminal", "no terminal found"),
    ("no hay Wi-Fi", "no Wi-Fi device"),
    ("no hay un monitor principal aquí", "no primary output here"),
    ("esa ventana ya no está", "that window is gone"),
    ("se conectó, pero no es una salida de sonido", "connected, but it is not an output"),
    ("la selección está vacía", "empty selection"),
    ("no hay nada seleccionado", "empty window"),
    ("bluetooth: no hay adaptador", "bluetooth: no adapter"),
    ("bluetooth: no existe el dispositivo {}", "bluetooth: unknown device {}"),
    ("brightness: esta pantalla no tiene control de brillo", "brightness: no backlight device"),
    ("clipboard: esa copia no está", "clipboard: no such entry"),
    ("clipboard: ese archivo no está", "clipboard: no such file"),
    ("clipboard: no hay nada que abrir", "clipboard: nothing to open"),
    ("display: ese modo no existe", "display: no such mode"),
    ("keyboard: esa distribución no está", "keyboard: no such layout"),
    ("apps: no hay una aplicación {}", "apps: no such application {}"),
    ("apps: {} no tiene {}", "apps: {} has no {}"),
    ("power: no existe el perfil {}", "power: unknown profile {}"),
    ("player: ese reproductor no está", "player: no such player"),
    ("player: no existe el comando {}", "player: unknown command {}"),
    ("sound: ninguna salida se llama así; hay: default, {}", "sound: no single output called that; there are: default, {}"),
    ("sound: {} no está sonando", "sound: {} is not playing"),
    ("outputs: no hay un monitor {}", "outputs: no output {}"),
    ("outputs: {} no tiene {}", "outputs: {} has no {}"),
    ("outputs: no hay monitores", "outputs: no outputs"),
    ("outputs: todavía no hay datos", "outputs: no data yet"),
    ("outputs: esa escala no se puede", "outputs: scale out of range"),
    ("rule: {} no tiene ninguna", "rule: none for {}"),
    ("screenshot: ya hay una captura en curso", "screenshot: already taking one"),
    ("wallpaper: {} no es un archivo", "wallpaper: {} is not a file"),
    ("wallpaper: ese número no está", "wallpaper: no such index"),
    ("wallpaper: no hay otra imagen", "wallpaper: no other image"),
    ("vpn: no hay un túnel", "vpn: no tunnel"),
    ("target: no hay ninguno", "target: none pinned"),
    ("target: no es una IP ni un nombre: {}", "target: not an IP or a host name: {}"),
    ("updates: aquí no hay un gestor de paquetes conocido", "updates: no package manager known here"),
    ("session: ya hay una abierta", "a session is already running"),
    ("session: no hay ninguna abierta", "session: none running"),
    ("GNOME: la extensión no contesta", "GNOME: the helper extension is not there"),
    ("no es una tecla: {}", "not a key: {}"),
    ("display: RandR no está disponible", "display: RandR not available"),
    ("GNOME: {} no contestó", "GNOME: no answer to {}"),
    ("GNOME: no hay una pantalla", "GNOME: no monitor"),
    ("GNOME: no hay una ventana", "GNOME: no window"),
    ("input: necesita X11", "input: requires X11 (state: Hyprland)"),
    ("player: falta el número", "player: missing number"),
    ("player: la canción no dice cuál es", "player: track has no id"),
    ("media: no hay sesión de D-Bus", "media: no D-Bus session"),
    ("notify: {} no es un id", "notify: {} is not an id"),
    ("outputs: {} no tomó el cambio", "outputs: {} did not take"),
    ("outputs: Hyprland no mostró {}", "outputs: Hyprland did not show {}"),
    ("outputs: no se pueden leer los monitores", "outputs: cannot read the outputs"),
    ("sound: ese número no es de una aplicación", "sound: bad stream index"),
    ("session: ya hay una barra corriendo sin sesión", "session: a bar is already running without one"),
    ("no se pudo copiar", "the clipboard child did not start"),
    ("notch: aquí no hay atajos que mostrar", "notch: no shortcuts to show here"),
    ("dock: aquí no hay", "dock: not here"),
    ("switcher: ese monitor ya no está", "switcher: that monitor is gone"),
    ("switcher: Hyprland todavía no dice nada", "switcher: Hyprland has said nothing yet"),
    ("{}: solo en GNOME", "{}: only on GNOME"),
    ("{}: solo en Hyprland", "{}: only on Hyprland"),
    ("{}: no contestó", "{}: no answer"),
    ("{}: no contestó", "{}: timeout"),
    ("{}: el servicio no está corriendo", "{}: service not running"),
    ("{}: el servicio no está corriendo", "{}: not running"),
    ("{}: el servicio se detuvo", "{}: service stopped"),
    ("{}: se esperaba un número", "{}: expected a number"),
    ("{}: {} lleva un número", "{}: {} expects a number"),
    ("{}: se esperaba {}", "{}: expected {}"),
    ("{}: {} lleva {}", "{}: {} expects {}"),
];

/// An error of the bar as whoever typed the command reads it.
pub fn said(error: &str) -> String {
    if english() {
        return error.to_owned();
    }
    translated(error).unwrap_or_else(|| error.to_owned())
}

/// In Spanish, if it is known.
pub(super) fn translated(error: &str) -> Option<String> {
    SAID.iter().find_map(|(es, en)| {
        let mut out = (*es).to_owned();
        for part in holes(en, error)? {
            out = super::with(&out, &part);
        }
        Some(out)
    })
}

/// What fills the holes of `phrase` in `text`; `None`: it is another phrase.
fn holes<'a>(phrase: &str, text: &'a str) -> Option<Vec<&'a str>> {
    let mut parts = phrase.split("{}");
    let mut rest = text.strip_prefix(parts.next()?)?;
    let parts: Vec<&str> = parts.collect();
    let mut out = Vec::new();
    for (i, part) in parts.iter().enumerate() {
        // The last piece ends the text.
        let at = if i + 1 == parts.len() { rest.strip_suffix(part)?.len() } else { rest.find(part)? };
        if at == 0 {
            return None;
        }
        out.push(&rest[..at]);
        rest = &rest[at + part.len()..];
    }
    rest.is_empty().then_some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_error_in_the_language_of_who_typed() {
        let es = |e: &str| translated(e).unwrap_or_default();
        assert_eq!(es("unknown command: frob the bar"), "no existe el comando frob the bar");
        assert_eq!(es("volume: expected up|down|set N"), "volume: se esperaba up|down|set N");
        assert_eq!(es("volume: expected a number"), "volume: se esperaba un número");
        assert_eq!(es("daemon not running (/run/user/1000/nosbar.sock): No such file"), "nosbar no está corriendo (/run/user/1000/nosbar.sock): No such file");
        assert_eq!(es("settings: invalid value for bar.size: huge"), "ajustes: bar.size no puede ser huge");
        assert_eq!(es("lock: unknown argument --x\nusage: nosbar lock"), "lock: no se entiende --x\nuso: nosbar lock");
        // What is not of ours stays as it is.
        crate::i18n::install(false);
        assert_eq!(said("/tmp/x: Permission denied (os error 13)"), "/tmp/x: Permission denied (os error 13)");
        crate::i18n::install(true);
        assert_eq!(said("usage: dump <topic>"), "usage: dump <topic>");
        // Two phrases never have other holes, and none is behind one that takes it first.
        for (es, en) in SAID {
            assert_eq!(es.matches("{}").count(), en.matches("{}").count(), "{en}");
            let text = en.replace("{}", "x");
            let first = SAID.iter().find(|(_, e)| holes(e, &text).is_some()).unwrap();
            assert_eq!(first.0, *es, "{en}");
        }
    }
}
