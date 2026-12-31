//! Every shortcut there is right now, as the page shows them: the topic
//! `shortcuts` with the ones that go together in one entry (Super+1…0,
//! left and right) and what the mouse and the touchpad do.
//!
//! `KNOWN` gives an entry its place, its short name and its example. What
//! is not there still shows, with the name of its schema and the example of
//! its group: a new shortcut only needs a line in `KNOWN` for its own.

use serde_json::Value;

use super::super::super::settings_p3::shortcut_name;
use super::super::super::State;
use super::super::kit::{items, vbool, vstr};
use super::scenes::{Kind, Level, Scene, Shot, Switch};
use crate::services::input_gnome::pretty;
use crate::settings as cfg;

pub const SUPER: u8 = 1;
pub const CTRL: u8 = 2;
pub const ALT: u8 = 4;
pub const SHIFT: u8 = 8;
/// In the order they are written.
pub const MODS: [(u8, &str); 4] = [(SUPER, "Super"), (CTRL, "Ctrl"), (ALT, "Alt"), (SHIFT, "Shift")];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Group {
    Bar,
    Workspaces,
    Windows,
    Shots,
    /// The window of the recordings (`studio`).
    Recorder,
    Levels,
    System,
    Own,
    Mouse,
}
impl Group {
    pub const ALL: [Group; 9] =
        [Group::Bar, Group::Workspaces, Group::Windows, Group::Shots, Group::Recorder, Group::Levels, Group::System, Group::Own, Group::Mouse];
    pub fn name(self) -> &'static str {
        let (es, en) = match self {
            Self::Bar => ("Barra y menús", "Bar and menus"),
            Self::Workspaces => ("Workspaces", "Workspaces"),
            Self::Windows => ("Ventanas", "Windows"),
            Self::Shots => ("Capturas", "Screenshots"),
            Self::Recorder => ("Grabadora", "Recorder"),
            Self::Levels => ("Sonido y brillo", "Sound and brightness"),
            Self::System => ("Sistema", "System"),
            Self::Own => ("Personalizados", "Custom"),
            Self::Mouse => ("Mouse y gestos", "Mouse and gestures"),
        };
        cfg::tr(es, en)
    }
}

/// What is pressed, or moved, besides the modifiers.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Press {
    /// As `pretty` writes it.
    Key(String),
    /// Where the pointer goes.
    Place(Spot),
    Mouse(Button),
    /// Three fingers on the touchpad.
    Swipe(Swipe),
    /// The corner of the screen.
    Corner,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Button {
    Left,
    Middle,
    Right,
    Wheel,
    /// Left, held while it moves.
    Drag,
    DragRight,
}
/// A part of the bar, or of what it opens.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Spot {
    Workspaces,
    Notch,
    Controls,
    Bell,
    Tray,
    /// An application of the launcher.
    App,
    /// The side of the screen.
    Edge,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Swipe {
    Sides,
    Up,
}

/// One way to run an entry. Its keys are the one for each of the things it
/// does (`at` 0 is left, 1 is right…), not all of them at once.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Way {
    pub mods: u8,
    pub keys: Vec<(usize, Press)>,
    /// They follow each other: the first and the last say it.
    pub run: bool,
    /// The same backwards.
    pub back: bool,
}
impl Way {
    /// `at` of what is there but is not pressed: where the pointer goes.
    pub const ASIDE: usize = usize::MAX;

    /// Only its key for `at`.
    pub fn only(&self, at: usize) -> Self {
        let keys: Vec<_> = self.keys.iter().filter(|(n, _)| *n == at).cloned().collect();
        Self { keys: if keys.is_empty() { self.keys.first().cloned().into_iter().collect() } else { keys }, run: false, ..self.clone() }
    }
}

/// A combination and which of the things its entry does it is for.
#[derive(Clone, Debug, PartialEq)]
pub struct Combo {
    pub mods: u8,
    pub key: String,
    pub at: usize,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    /// The first of its ids, the same while the page is open.
    pub id: String,
    pub group: Group,
    pub name: String,
    pub ways: Vec<Way>,
    /// Every combination that runs it, also the ones `ways` leaves out.
    pub combos: Vec<Combo>,
    pub scene: Scene,
    /// Keys most keyboards don't have: only when they are looked for.
    pub rare: bool,
    /// Its name in Ajustes → Teclado, if it can be changed there.
    pub setting: Option<String>,
    /// What it is looked for by, besides the keys.
    words: String,
}

#[cfg(test)]
impl Entry {
    pub fn words_have(&self, w: &str) -> bool {
        self.words.contains(w)
    }
}

// ---------------------------------------------------------------- the table

#[derive(Clone, Copy)]
struct Known {
    /// `group/key` of each thing it does. `#` is 1 to 12.
    ids: &'static [&'static str],
    /// The ones that do it backwards.
    back: &'static [&'static str],
    group: Group,
    /// Short, in Spanish and in English.
    name: (&'static str, &'static str),
    /// One of a `#` with a key that is not its number.
    one: (&'static str, &'static str),
    scene: Scene,
    rare: bool,
}
const fn e(group: Group, ids: &'static [&'static str], es: &'static str, en: &'static str, scene: Scene) -> Known {
    Known { ids, back: &[], group, name: (es, en), one: ("", ""), scene, rare: false }
}
impl Known {
    const fn back(self, back: &'static [&'static str]) -> Self {
        Self { back, ..self }
    }
    const fn one(self, es: &'static str, en: &'static str) -> Self {
        Self { one: (es, en), ..self }
    }
    const fn rare(self) -> Self {
        Self { rare: true, ..self }
    }
    /// Its ids with the numbers.
    fn all(&self) -> Vec<String> {
        self.ids
            .iter()
            .flat_map(|id| if id.contains('#') { (1..=12).map(|n| id.replace('#', &n.to_string())).collect() } else { vec![(*id).to_owned()] })
            .collect()
    }
}

use Group as G;
/// In the order of the page.
const KNOWN: &[Known] = &[
    e(G::Bar, &["nuestros/lanzador"], "Lanzador", "Launcher", Scene::Notch(Kind::Launcher)),
    e(G::Bar, &["nuestros/tablero"], "Tablero", "Dashboard", Scene::Notch(Kind::Dash)),
    e(G::Bar, &["nuestros/avisos"], "Notificaciones", "Notifications", Scene::Notch(Kind::Alerts)),
    e(G::Bar, &["nuestros/portapapeles"], "Portapapeles", "Clipboard", Scene::Notch(Kind::Clipboard)),
    e(G::Bar, &["nuestros/emoji"], "Emoji", "Emoji", Scene::Notch(Kind::Emoji)),
    e(G::Bar, &["nuestros/notas"], "Notas", "Notes", Scene::Notch(Kind::Notes)),
    e(G::Bar, &["nuestros/herramientas"], "Herramientas", "Tools", Scene::Notch(Kind::Tools)),
    e(G::Bar, &["nuestros/fondos"], "Fondos", "Wallpapers", Scene::Notch(Kind::Wallpapers)),
    e(G::Bar, &["nuestros/teclas"], "Atajos", "Shortcuts", Scene::Notch(Kind::Keys)),
    e(G::Bar, &["nuestros/barra"], "Barra arriba o al lado", "Bar on top or side", Scene::Turn),
    e(G::Bar, &["nuestros/ajustes"], "Ajustes", "Settings", Scene::Settings),
    e(G::Bar, &["nuestros/apagado"], "Menú de apagado", "Power menu", Scene::Notch(Kind::Power)),
    // Workspaces
    e(G::Workspaces, &["wm/switch-to-workspace-#"], "Ir al workspace", "Go to workspace", Scene::Go { to: 3, take: false })
        .one("Ir al workspace", "Go to workspace"),
    e(G::Workspaces, &["wm/move-to-workspace-#"], "Ventana al workspace", "Window to workspace", Scene::Go { to: 3, take: true })
        .one("Ventana al workspace", "Window to workspace"),
    e(G::Workspaces, &["nuestros/mandar-#"], "Mandar ventana sin ir", "Send window, stay here", Scene::Go { to: 3, take: true })
        .one("Mandar ventana sin ir", "Send window, stay here"),
    e(G::Workspaces, &["wm/switch-to-workspace-left", "wm/switch-to-workspace-right"], "Workspace de al lado", "Next workspace", Scene::Side { take: false }),
    e(G::Workspaces, &["wm/move-to-workspace-left", "wm/move-to-workspace-right"], "Ventana al lado", "Window to next", Scene::Side { take: true }),
    e(G::Workspaces, &["wm/switch-to-workspace-last"], "Último workspace", "Last workspace", Scene::Go { to: 5, take: false }),
    e(G::Workspaces, &["wm/move-to-workspace-last"], "Ventana al último", "Window to last", Scene::Go { to: 5, take: true }),
    e(G::Workspaces, &["nuestros/espacios"], "Vista de workspaces", "Workspace switcher", Scene::Spaces),
    e(G::Workspaces, &["raton/super", "shell/toggle-overview"], "Vista general", "Overview", Scene::Overview),
    e(G::Workspaces, &["shell/shift-overview-down", "shell/shift-overview-up"], "Vista general y apps", "Overview and apps", Scene::Apps),
    e(G::Workspaces, &["shell/toggle-application-view"], "Todas las apps", "All apps", Scene::Apps),
    // Windows
    e(G::Windows, &["wm/switch-applications"], "Cambiar de app", "Switch app", Scene::Switch(Switch::Apps)).back(&["wm/switch-applications-backward"]),
    e(G::Windows, &["wm/switch-windows"], "Cambiar de ventana", "Switch window", Scene::Switch(Switch::Windows)).back(&["wm/switch-windows-backward"]),
    e(G::Windows, &["wm/switch-group"], "Ventanas de la misma app", "Windows of the same app", Scene::Switch(Switch::Same)).back(&["wm/switch-group-backward"]),
    e(G::Windows, &["wm/close"], "Cerrar", "Close", Scene::Close),
    e(G::Windows, &["wm/minimize"], "Minimizar", "Minimize", Scene::Minimize),
    e(G::Windows, &["wm/maximize"], "Maximizar", "Maximize", Scene::Maximize),
    e(G::Windows, &["wm/unmaximize"], "Restaurar", "Restore", Scene::Restore),
    e(G::Windows, &["wm/toggle-fullscreen"], "Pantalla completa", "Full screen", Scene::Full),
    e(G::Windows, &["mutter/toggle-tiled-left", "mutter/toggle-tiled-right"], "Mitad de la pantalla", "Half the screen", Scene::Half),
    e(G::Windows, &["nuestros/mosaico"], "Modo mosaico", "Tiling", Scene::Tile),
    e(
        G::Windows,
        &["nuestros/mosaico-foco-izquierda", "nuestros/mosaico-foco-derecha", "nuestros/mosaico-foco-arriba", "nuestros/mosaico-foco-abajo"],
        "Pasar a otra ventana",
        "Focus another window",
        Scene::Focus,
    ),
    e(
        G::Windows,
        &["nuestros/mosaico-mover-izquierda", "nuestros/mosaico-mover-derecha", "nuestros/mosaico-mover-arriba", "nuestros/mosaico-mover-abajo"],
        "Mover ventana",
        "Move tile",
        Scene::Swap,
    ),
    e(
        G::Windows,
        &["nuestros/mosaico-ancho-menos", "nuestros/mosaico-ancho-mas", "nuestros/mosaico-alto-menos", "nuestros/mosaico-alto-mas"],
        "Cambiar tamaño",
        "Resize tile",
        Scene::Stretch,
    ),
    e(G::Windows, &["nuestros/mosaico-soltar"], "Soltar del mosaico", "Float window", Scene::Float),
    e(G::Windows, &["nuestros/acomodo"], "Acomodo de las ventanas", "Window layout", Scene::Tile),
    e(G::Windows, &["nuestros/girar"], "Girar la división", "Turn the split", Scene::Stretch),
    e(G::Windows, &["nuestros/regresar"], "Traer la minimizada", "Restore minimized", Scene::Restore),
    e(
        G::Windows,
        &["wm/move-to-monitor-left", "wm/move-to-monitor-right", "wm/move-to-monitor-up", "wm/move-to-monitor-down"],
        "A otro monitor",
        "To next monitor",
        Scene::Monitor,
    ),
    e(G::Windows, &["wm/toggle-maximized"], "Maximizar y restaurar", "Maximize and restore", Scene::Maximized),
    e(G::Windows, &["wm/begin-move"], "Mover con las flechas", "Move with arrow keys", Scene::Move { mouse: false }),
    e(G::Windows, &["wm/begin-resize"], "Tamaño con las flechas", "Resize with arrow keys", Scene::Size { mouse: false }),
    e(G::Windows, &["wm/activate-window-menu"], "Menú de la ventana", "Window menu", Scene::Menu),
    e(G::Windows, &["wm/cycle-windows"], "Recorrer ventanas", "Cycle windows", Scene::Switch(Switch::Direct)).back(&["wm/cycle-windows-backward"]),
    e(G::Windows, &["wm/cycle-group"], "Recorrer las de la app", "Cycle app windows", Scene::Switch(Switch::Direct)).back(&["wm/cycle-group-backward"]),
    e(G::Windows, &["shell/switch-to-application-#"], "App del dock", "Dock app", Scene::Dock { new: false }).one("App del dock", "Dock app"),
    e(G::Windows, &["shell/open-new-window-application-#"], "Otra ventana del dock", "New dock window", Scene::Dock { new: true })
        .one("Otra ventana del dock", "New dock window"),
    // Screenshots
    e(G::Shots, &["shell/show-screenshot-ui"], "Región", "Region", Scene::Shot(Shot::Region)),
    e(G::Shots, &["shell/screenshot-window"], "Ventana", "Window", Scene::Shot(Shot::Window)),
    e(G::Shots, &["shell/screenshot"], "Pantalla completa", "Entire screen", Scene::Shot(Shot::Screen)),
    e(G::Shots, &["nuestros/captura"], "Barra de captura", "Capture bar", Scene::Shot(Shot::Bar)),
    e(G::Shots, &["shell/show-screen-recording-ui"], "Grabar la pantalla", "Record screen", Scene::Shot(Shot::Record)),
    // Sound and brightness
    e(G::Levels, &["medios/volume-down", "medios/volume-up"], "Volumen", "Volume", Scene::Level(Level::Volume)),
    e(G::Levels, &["medios/volume-down-precise", "medios/volume-up-precise"], "Volumen fino", "Volume, fine steps", Scene::Level(Level::Fine)),
    e(G::Levels, &["medios/volume-mute"], "Silenciar", "Mute", Scene::Level(Level::Mute)),
    e(G::Levels, &["medios/mic-mute"], "Silenciar el micrófono", "Mute microphone", Scene::Level(Level::Mic)),
    e(G::Levels, &["shell/screen-brightness-down", "shell/screen-brightness-up"], "Brillo", "Brightness", Scene::Level(Level::Light)),
    e(G::Levels, &["medios/keyboard-brightness-down", "medios/keyboard-brightness-up"], "Luz del teclado", "Keyboard light", Scene::Level(Level::Keys)),
    e(G::Levels, &["medios/play"], "Reproducir o pausar", "Play or pause", Scene::Level(Level::Play)),
    e(G::Levels, &["medios/previous", "medios/next"], "Canción anterior o siguiente", "Previous or next track", Scene::Level(Level::Track)),
    e(G::Levels, &["medios/pause"], "Pausar", "Pause", Scene::Level(Level::Play)).rare(),
    e(G::Levels, &["medios/stop"], "Parar la música", "Stop music", Scene::Level(Level::Play)).rare(),
    e(G::Levels, &["medios/playback-random"], "Orden aleatorio", "Shuffle", Scene::Some(G::Levels)).rare(),
    e(G::Levels, &["medios/playback-repeat"], "Repetir la música", "Repeat music", Scene::Some(G::Levels)).rare(),
    e(G::Levels, &["medios/playback-rewind", "medios/playback-forward"], "Atrasar o adelantar", "Seek", Scene::Level(Level::Track)).rare(),
    e(G::Levels, &["medios/volume-down-quiet", "medios/volume-up-quiet"], "Volumen sin sonido", "Volume, silently", Scene::Level(Level::Volume)).rare(),
    e(G::Levels, &["medios/volume-mute-quiet"], "Silenciar sin sonido", "Mute, silently", Scene::Level(Level::Mute)).rare(),
    e(G::Levels, &["shell/screen-brightness-down-monitor", "shell/screen-brightness-up-monitor"], "Brillo de este monitor", "This monitor's brightness", Scene::Level(Level::Light)).rare(),
    e(G::Levels, &["shell/screen-brightness-cycle"], "Recorrer el brillo", "Cycle brightness", Scene::Level(Level::Light)).rare(),
    e(G::Levels, &["shell/screen-brightness-cycle-monitor"], "Recorrer el brillo de este monitor", "Cycle this monitor's brightness", Scene::Level(Level::Light)).rare(),
    e(G::Levels, &["medios/keyboard-brightness-toggle"], "Prender la luz del teclado", "Toggle keyboard light", Scene::Level(Level::Keys)).rare(),
    // System
    e(G::System, &["medios/screensaver"], "Bloquear", "Lock", Scene::Lock),
    e(G::System, &["medios/logout"], "Cerrar sesión", "Log out", Scene::Logout),
    e(G::System, &["wm/switch-input-source"], "Cambiar de teclado", "Switch layout", Scene::Layout).back(&["wm/switch-input-source-backward"]),
    e(G::System, &["medios/home"], "Archivos", "Files", Scene::Open(Kind::Files)),
    e(G::System, &["wm/panel-run-dialog"], "Ejecutar un comando", "Run a command", Scene::Run),
    e(G::System, &["medios/control-center"], "Ajustes de GNOME", "GNOME Settings", Scene::Settings),
    e(G::System, &["mutter/switch-monitor"], "Modo de pantallas", "Display mode", Scene::Displays),
    e(G::System, &["mutter/rotate-monitor"], "Girar la pantalla", "Rotate screen", Scene::Some(G::System)).rare(),
    e(G::System, &["medios/rotate-video-lock"], "Rotación automática", "Automatic rotation", Scene::Some(G::System)),
    e(G::System, &["shell/toggle-message-tray"], "Notificaciones de GNOME", "GNOME notifications", Scene::Some(G::System)),
    e(G::System, &["shell/toggle-quick-settings"], "Ajustes rápidos", "Quick settings", Scene::Some(G::System)),
    e(G::System, &["wayland/switch-to-session-#"], "Ir a una consola", "Go to a console", Scene::Console).one("Ir a la consola", "Go to console"),
    e(G::System, &["ibus/hotkey"], "Emoji de IBus", "IBus emoji", Scene::Notch(Kind::Emoji)),
    e(G::System, &["ibus/unicode-hotkey"], "Escribir un código Unicode", "Type a Unicode code", Scene::Some(G::System)),
    e(G::System, &["medios/magnifier"], "Lupa", "Magnifier", Scene::Zoom),
    e(G::System, &["medios/magnifier-zoom-out", "medios/magnifier-zoom-in"], "Aumento de la lupa", "Magnifier zoom", Scene::Zoom),
    e(G::System, &["medios/screenreader"], "Lector de pantalla", "Screen reader", Scene::Some(G::System)),
    e(G::System, &["medios/on-screen-keyboard"], "Teclado en pantalla", "On-screen keyboard", Scene::Some(G::System)),
    e(G::System, &["wm/switch-panels"], "Recorrer los paneles", "Switch panels", Scene::Some(G::System)).back(&["wm/switch-panels-backward"]),
    e(G::System, &["wm/cycle-panels"], "Recorrer los paneles sin vista", "Cycle panels", Scene::Some(G::System)).back(&["wm/cycle-panels-backward"]),
    e(G::System, &["wayland/restore-shortcuts"], "Recuperar los atajos", "Restore shortcuts", Scene::Some(G::System)),
    e(G::System, &["mutter/cancel-input-capture"], "Soltar el teclado y el mouse", "Release keyboard and mouse", Scene::Some(G::System)),
    e(G::System, &["medios/help"], "Ayuda", "Help", Scene::Some(G::System)),
    e(G::System, &["medios/touchpad-toggle"], "Prender o apagar el touchpad", "Toggle touchpad", Scene::Some(G::System)).rare(),
    // The mouse and the touchpad
    e(G::Mouse, &["raton/workspaces"], "Cambiar de workspace", "Switch workspace", Scene::Wheel(Spot::Workspaces)),
    e(G::Mouse, &["raton/notch"], "Volumen", "Volume", Scene::Wheel(Spot::Notch)),
    e(G::Mouse, &["raton/notch-cancion"], "Cambiar de canción", "Change track", Scene::WheelTrack),
    e(G::Mouse, &["raton/controles"], "Volumen", "Volume", Scene::Wheel(Spot::Controls)),
    e(G::Mouse, &["raton/abrir"], "Tablero", "Dashboard", Scene::Click(Spot::Notch)),
    e(G::Mouse, &["raton/campana"], "No molestar", "Do not disturb", Scene::Click(Spot::Bell)),
    e(G::Mouse, &["raton/bandeja"], "Menú del ícono", "Icon menu", Scene::Click(Spot::Tray)),
    e(G::Mouse, &["raton/bandeja-central"], "Otra acción del ícono", "Secondary icon action", Scene::TrayMiddle),
    e(G::Mouse, &["raton/bandeja-acomodar"], "Acomodar la bandeja", "Arrange the tray", Scene::TrayDrag),
    e(G::Mouse, &["raton/lanzador"], "Acciones de la app", "App actions", Scene::Click(Spot::App)),
    e(G::Mouse, &["raton/mover"], "Mover ventana", "Move window", Scene::Move { mouse: true }),
    e(G::Mouse, &["raton/tamano"], "Cambiar de tamaño", "Resize window", Scene::Size { mouse: true }),
    e(G::Mouse, &["raton/orilla"], "Mitad de la pantalla", "Half the screen", Scene::Edge),
    e(G::Mouse, &["raton/esquina"], "Vista general", "Overview", Scene::Corner),
    e(G::Mouse, &["raton/gesto-lados"], "Workspace de al lado", "Next workspace", Scene::Swipe { up: false }),
    e(G::Mouse, &["raton/gesto-arriba"], "Vista general", "Overview", Scene::Swipe { up: true }),
];

/// GNOME has them but they do nothing: its workspaces are in a row.
const NOTHING: &[&str] =
    &["wm/switch-to-workspace-up", "wm/switch-to-workspace-down", "wm/move-to-workspace-up", "wm/move-to-workspace-down"];

/// They only open GNOME's activities view: with it off, neither do they.
const OVERVIEW: &[&str] =
    &["raton/super", "raton/esquina", "raton/gesto-arriba", "shell/toggle-overview", "shell/shift-overview-down", "shell/shift-overview-up"];

/// The ones that are easy to mix up, shown together. An entry is in the
/// first set with another one of it on the page.
const ALIKE: &[&[&str]] = &[
    &["wm/switch-to-workspace-1", "wm/move-to-workspace-1"],
    &["wm/switch-to-workspace-left", "wm/move-to-workspace-left"],
    &["wm/switch-to-workspace-last", "wm/move-to-workspace-last"],
    &["shell/show-screenshot-ui", "shell/screenshot-window", "shell/screenshot"],
    &["nuestros/espacios", "wm/switch-applications", "wm/switch-group"],
    &["wm/switch-applications", "wm/switch-windows", "wm/switch-group"],
    &["wm/minimize", "wm/close"],
    &["wm/maximize", "wm/toggle-fullscreen"],
    &["nuestros/mosaico-foco-izquierda", "nuestros/mosaico-mover-izquierda", "nuestros/mosaico-ancho-menos"],
    &["shell/switch-to-application-1", "shell/open-new-window-application-1"],
    &["medios/volume-down", "medios/volume-down-precise"],
    &["medios/screensaver", "medios/logout"],
    &["raton/mover", "raton/tamano"],
    &["raton/gesto-lados", "raton/gesto-arriba"],
];

/// The entries to show with `i`, itself among them, in the order of `ALIKE`.
pub fn alike(all: &[Entry], i: usize) -> Vec<usize> {
    let Some(id) = all.get(i).map(|e| e.id.as_str()) else { return Vec::new() };
    ALIKE
        .iter()
        .filter(|set| set.contains(&id))
        .map(|set| set.iter().filter_map(|id| all.iter().position(|e| e.id == *id)).collect::<Vec<_>>())
        .find(|set| set.len() > 1)
        .unwrap_or_else(|| vec![i])
}

// ---------------------------------------------------------------- keys

/// "Super+Shift+3" → its modifiers and "3". "Super+," and "Super++" too.
pub fn combo(text: &str) -> (u8, String) {
    let (mut mods, mut rest) = (0, text.trim());
    'next: loop {
        for (bit, name) in MODS {
            if rest == name {
                return (mods | bit, String::new());
            }
            if let Some(r) = rest.strip_prefix(name).and_then(|r| r.strip_prefix('+')) {
                (mods, rest) = (mods | bit, r);
                continue 'next;
            }
        }
        return (mods, rest.to_owned());
    }
}
fn combos(keys: &str) -> Vec<(u8, String)> {
    keys.split(", ").filter(|k| !k.is_empty()).map(combo).collect()
}

/// The name `combo` gives to the key of this keysym.
pub fn name_of(sym: u32) -> Option<String> {
    let name = xkbcommon::xkb::keysym_get_name(sym.into());
    (!name.is_empty() && name != "NoSymbol").then(|| super::other::key(&name))
}

/// The key has a picture on it and no letter: volume, music.
pub fn media(key: &str) -> bool {
    const WORDS: &[&str] = &["Audio ", "Mon Brightness", "Kbd ", "Display", "Keyboard", "Touchpad", "Calculator", "WLAN", "Bluetooth", "RFKill"];
    WORDS.iter().any(|w| key.starts_with(w)) || super::caps::pictured(key)
}

// ---------------------------------------------------------------- what there is

/// A shortcut as it comes: its id, its name in Ajustes, its combinations.
struct Bind {
    id: String,
    name: String,
    words: String,
    keys: Vec<(u8, Press)>,
    /// Ajustes → Teclado can change it.
    edit: bool,
}

/// There is a list of shortcuts to show.
pub fn available(st: &State) -> bool {
    crate::session::full() || !items(&st.topic("shortcuts")["bindings"]).is_empty()
}

/// A row of the topic. `edit`: Ajustes can give it other keys.
fn bind(b: &Value, edit: bool) -> Option<Bind> {
    if b["id"].is_string() {
        let (_, name) = shortcut_name(b);
        let words = format!("{} {}", vstr(b, "command"), vstr(b, "es"));
        let keys = combos(vstr(b, "keys")).into_iter().map(|(m, k)| (m, Press::Key(k))).collect();
        return Some(Bind { id: vstr(b, "id").into(), name, words, keys, edit });
    }
    // i3 and Hyprland: a command, in no mode but the usual one.
    if !matches!(vstr(b, "mode"), "" | "default") {
        return None;
    }
    let command = vstr(b, "command");
    let id = super::other::id(command).unwrap_or_else(|| format!("personal/{command}"));
    let keys = combos(vstr(b, "keys")).into_iter().map(|(m, k)| (m, Press::Key(super::other::key(&k)))).collect();
    Some(Bind { id, name: super::other::name(command), words: command.into(), keys, edit: false })
}

fn binds(st: &State) -> Vec<Bind> {
    let topic = st.topic("shortcuts");
    // GNOME has not said yet: what the mouse does alone would come first.
    if topic.is_null() {
        return Vec::new();
    }
    let mut out: Vec<Bind> = items(&topic["bindings"]).iter().filter_map(|b| bind(b, true)).collect();
    out.extend(items(&topic["fixed"]).iter().filter_map(|b| bind(b, false)));
    out.extend(mouse(st, topic));
    // Of i3 the same command on several keys is one entry.
    let mut one: Vec<Bind> = Vec::with_capacity(out.len());
    for b in out {
        match one.iter_mut().find(|o| o.id == b.id) {
            Some(o) => o.keys.extend(b.keys),
            None => one.push(b),
        }
    }
    one
}

/// What the bar and GNOME do with the mouse and the touchpad.
fn mouse(st: &State, topic: &Value) -> Vec<Bind> {
    let mut out = Vec::new();
    let mut add = |id: &str, mods: u8, keys: Vec<Press>| {
        let keys = keys.into_iter().map(|k| (mods, k)).collect();
        out.push(Bind { id: format!("raton/{id}"), name: String::new(), words: String::new(), keys, edit: false });
    };
    let on = |place: Spot, button: Button| vec![Press::Place(place), Press::Mouse(button)];
    let track = cfg::with(|s| s.s("notch.scroll")) == "track";
    if super::super::on() {
        add("workspaces", 0, on(Spot::Workspaces, Button::Wheel));
        add(if track { "notch-cancion" } else { "notch" }, 0, on(Spot::Notch, Button::Wheel));
        if track {
            add("controles", 0, on(Spot::Controls, Button::Wheel));
        }
        add("abrir", 0, on(Spot::Notch, Button::Left));
        add("campana", 0, on(Spot::Bell, Button::Right));
        add("bandeja", 0, on(Spot::Tray, Button::Right));
        add("bandeja-central", 0, on(Spot::Tray, Button::Middle));
        add("bandeja-acomodar", 0, on(Spot::Tray, Button::Drag));
        add("lanzador", 0, on(Spot::App, Button::Right));
    }
    let gnome = &topic["mouse"];
    if !gnome.is_object() {
        return out;
    }
    let (held, _) = combo(&pretty(&format!("{}x", vstr(gnome, "mouse-button-modifier"))));
    if held > 0 {
        let right = vbool(gnome, "resize-with-right-button");
        add("mover", held, vec![Press::Mouse(Button::Drag)]);
        add("tamano", held, vec![Press::Mouse(if right { Button::DragRight } else { Button::Middle })]);
    }
    if vbool(gnome, "edge-tiling") {
        add("orilla", 0, vec![Press::Mouse(Button::Drag), Press::Place(Spot::Edge)]);
    }
    if vbool(gnome, "enable-hot-corners") {
        add("esquina", 0, vec![Press::Corner]);
    }
    if !vstr(gnome, "overlay-key").is_empty() {
        add("super", 0, vec![Press::Key("Super".into())]);
    }
    if st.topic("input")["touchpad"].is_object() {
        add("gesto-lados", 0, vec![Press::Swipe(Swipe::Sides)]);
        add("gesto-arriba", 0, vec![Press::Swipe(Swipe::Up)]);
    }
    out
}

/// All of them, by group and in the order of `KNOWN`.
pub fn entries(st: &State) -> Vec<Entry> {
    let mut left = binds(st);
    if !overview() {
        left.retain(|b| !OVERVIEW.contains(&b.id.as_str()));
    }
    let mut out: Vec<Entry> = Vec::new();
    for k in KNOWN {
        let mut take = |id: &str| {
            let is = |b: &Bind| b.id == id || b.id.strip_suffix("-static") == Some(id);
            let mut found: Option<Bind> = None;
            while let Some(i) = left.iter().position(is) {
                let b = left.remove(i);
                match &mut found {
                    Some(f) => f.keys.extend(b.keys),
                    None => found = Some(b),
                }
            }
            found
        };
        let binds: Vec<Option<Bind>> = k.all().iter().map(|id| take(id)).collect();
        let back: Vec<Option<Bind>> = k.back.iter().map(|id| take(id)).collect();
        out.extend(known(k, &binds, &back));
    }
    for b in left.into_iter().filter(|b| !NOTHING.contains(&b.id.as_str())) {
        out.extend(unknown(b));
    }
    out.iter_mut().for_each(without_overview);
    // Nothing yet of the bar's: the list has not come.
    if !out.is_empty() {
        out.extend(recorder());
    }
    out.sort_by_key(|e| e.group);
    out
}

/// Of the ids of what the recorder's window does, which has keys of its own.
pub const RECORDER: &str = "grabadora/";

fn recorder() -> Vec<Entry> {
    use crate::studio::keys as own;
    let keys = own::Keys::read(cfg::current().s(own::SETTING).as_str());
    let of = |a: &own::Action| {
        let c = keys.of(*a)?;
        let mods = [(own::SUPER, SUPER), (own::CTRL, CTRL), (own::ALT, ALT), (own::SHIFT, SHIFT)];
        let mods = mods.iter().filter(|m| c.mods & m.0 != 0).fold(0, |all, m| all | m.1);
        let key = name_of(c.sym)?;
        Some(Entry {
            id: format!("{RECORDER}{}", a.id()),
            group: Group::Recorder,
            name: a.name().to_owned(),
            ways: vec![Way { mods, keys: vec![(0, Press::Key(key.clone()))], ..Way::default() }],
            combos: vec![Combo { mods, key, at: 0 }],
            scene: Scene::Some(Group::Recorder),
            rare: false,
            setting: Some(a.name().to_owned()),
            words: format!("editor video {}", a.group().name()),
        })
    };
    own::Action::ALL.iter().filter_map(of).collect()
}

/// The activities view of GNOME can open.
fn overview() -> bool {
    cfg::with(|s| s.b("windows.overview"))
}
/// Without it, the applications are the ones of the launcher.
fn without_overview(e: &mut Entry) {
    if e.id == "shell/toggle-application-view" && !overview() {
        e.scene = Scene::Notch(Kind::Launcher);
    }
}

/// The row of the topic does something there is an example of.
pub fn works(b: &Value) -> bool {
    let id = vstr(b, "id");
    matches!(vstr(b, "mode"), "" | "default") && !NOTHING.contains(&id) && (overview() || !OVERVIEW.contains(&id))
}

/// A row of the topic on its own, with its keys and its part of the example:
/// "left" of the one that goes to the sides. Without keys, one with nothing
/// written on it is pressed.
pub fn one(b: &Value) -> Option<Entry> {
    let mut b = bind(b, true).filter(|_| works(b))?;
    if b.keys.is_empty() {
        b.keys.push((0, Press::Key(String::new())));
    }
    let id = b.id.strip_suffix("-static").unwrap_or(&b.id).to_owned();
    let find = |k: &'static Known| {
        let at = k.all().iter().position(|i| *i == id);
        at.map(|at| (k, at, false)).or_else(|| Some((k, k.back.iter().position(|i| *i == id)?, true)))
    };
    let Some((k, at, back)) = KNOWN.iter().find_map(find) else { return unknown(b) };
    let mut b = Some(b);
    let mut only = |its: bool, n: usize| (0..n).map(|i| if its && i == at { b.take() } else { None }).collect::<Vec<_>>();
    let (binds, backwards) = (only(!back, k.all().len()), only(back, k.back.len()));
    let mut e = known(k, &binds, &backwards).into_iter().next()?;
    if let Scene::Go { take, .. } = k.scene {
        if k.ids[0].contains('#') {
            e.scene = Scene::Go { to: at.min(9) as u8 + 1, take };
        }
    }
    without_overview(&mut e);
    Some(e)
}

/// The keys of an id worth a look: not the keypad's twin of another one, nor
/// a media key again with a modifier.
fn shown(b: &Bind) -> Vec<(u8, Press)> {
    let of = |k: &Press| if let Press::Key(k) = k { k.clone() } else { String::new() };
    let bare = |k: &str| b.keys.iter().any(|(m, o)| *m == 0 && of(o) == k);
    let keypad = |k: &str| k.starts_with("KP ");
    let only = b.keys.iter().all(|(_, k)| keypad(&of(k)));
    b.keys.iter().filter(|(m, k)| (only || !keypad(&of(k))) && !(*m > 0 && media(&of(k)) && bare(&of(k)))).cloned().collect()
}

/// The ways to run what `binds` do: one key of each with the same modifiers.
fn ways(binds: &[Option<Bind>]) -> Vec<Way> {
    let mut out: Vec<(usize, Way)> = Vec::new();
    for (at, b) in binds.iter().enumerate() {
        // With the mouse it is all one: where, and what is done there.
        if let Some(b) = b.as_ref().filter(|b| b.keys.iter().any(|(_, k)| !matches!(k, Press::Key(_)))) {
            let keys = b.keys.iter().map(|(_, k)| (if matches!(k, Press::Place(_)) { Way::ASIDE } else { at }, k.clone())).collect();
            out.push((usize::MAX, Way { mods: b.keys[0].0, keys, ..Way::default() }));
            continue;
        }
        let mut seen: Vec<u8> = Vec::new();
        for (mods, key) in b.as_ref().map(shown).unwrap_or_default() {
            let turn = seen.iter().filter(|m| **m == mods).count();
            seen.push(mods);
            match out.iter_mut().find(|(t, w)| *t == turn && w.mods == mods) {
                Some((_, w)) => w.keys.push((at, key)),
                None => out.push((turn, Way { mods, keys: vec![(at, key)], ..Way::default() })),
            }
        }
    }
    let mut out: Vec<Way> = out.into_iter().map(|(_, w)| w).collect();
    // The key with a picture is one more way: the other ones say it.
    let pictured = |w: &Way| w.keys.iter().all(|(_, k)| matches!(k, Press::Key(k) if media(k)));
    if out.iter().any(|w| !pictured(w)) {
        out.retain(|w| !pictured(w));
    }
    out
}

/// `keys` cut where they stop being one after another.
fn runs(w: Way) -> Vec<Way> {
    let mut out: Vec<Way> = Vec::new();
    for (at, key) in w.keys {
        match out.last_mut().filter(|o| o.keys.last().is_some_and(|(n, _)| n + 1 == at)) {
            Some(o) => o.keys.push((at, key)),
            None => out.push(Way { keys: vec![(at, key)], mods: w.mods, ..Way::default() }),
        }
    }
    for o in &mut out {
        o.run = o.keys.len() > 2;
    }
    out
}

fn known(k: &Known, binds: &[Option<Bind>], back: &[Option<Bind>]) -> Vec<Entry> {
    let numbered = k.ids[0].contains('#');
    let ids = k.all();
    let mut ways = ways(binds);
    let mut loose: Vec<Way> = Vec::new();
    if numbered {
        let is = |at: usize, key: &Press| matches!(key, Press::Key(key) if *key == ((at + 1) % 10).to_string() || *key == format!("F{}", at + 1));
        let (mut row, mut rest) = (Vec::new(), Vec::new());
        for w in ways {
            let (a, b): (Vec<_>, Vec<_>) = w.keys.into_iter().partition(|(at, key)| is(*at, key));
            for (keys, to) in [(a, &mut row), (b, &mut rest)] {
                if !keys.is_empty() {
                    to.push(Way { keys, mods: w.mods, ..Way::default() });
                }
            }
        }
        ways = row.into_iter().flat_map(runs).collect();
        loose = rest.into_iter().flat_map(|w| w.keys.into_iter().map(move |key| Way { mods: w.mods, keys: vec![key], ..Way::default() })).collect();
    }
    let mut combos: Vec<Combo> = Vec::new();
    for (at, b) in binds.iter().chain(back).enumerate() {
        let at = if at < binds.len() { at } else { 0 };
        for (mods, key) in b.iter().flat_map(|b| &b.keys) {
            if let Press::Key(key) = key {
                combos.push(Combo { mods: *mods, key: key.clone(), at });
            }
        }
    }
    // Super+Tab and Super+Shift+Tab are one of ours: the second goes back.
    if k.scene == Scene::Spaces {
        for i in 1..ways.len() {
            ways[i].back = ways[..i].iter().any(|w| w.keys == ways[i].keys && w.mods | SHIFT == ways[i].mods);
        }
    }
    // Backwards is the same with Shift: once is enough.
    let first = ways.first().cloned();
    for w in self::ways(back).into_iter().take(1) {
        let same = first.as_ref().is_some_and(|f| f.keys == w.keys && f.mods | SHIFT == w.mods);
        if same || first.is_none() {
            ways.push(Way { back: true, ..w });
        }
    }
    let has: Vec<&Bind> = binds.iter().flatten().filter(|b| !b.keys.is_empty()).collect();
    let words = |of: &[&Bind]| of.iter().map(|b| format!("{} {}", b.name, b.words)).collect::<Vec<_>>().join(" ");
    let name = |(es, en): (&'static str, &'static str)| cfg::tr(es, en).to_owned();
    let mut out = Vec::new();
    if !ways.is_empty() {
        out.push(Entry {
            id: ids[0].clone(),
            group: k.group,
            name: name(k.name),
            combos: combos.iter().filter(|c| !loose.iter().any(|w| w.mods == c.mods && w.keys[0].1 == Press::Key(c.key.clone()))).cloned().collect(),
            ways,
            scene: k.scene,
            rare: k.rare,
            setting: setting(&has),
            words: format!("{} {} {}", k.name.0, k.name.1, words(&has)),
        });
    }
    for w in loose {
        let (at, Press::Key(key)) = &w.keys[0] else { continue };
        let Some(b) = binds[*at].as_ref() else { continue };
        let old = out.iter_mut().skip(1).find(|e: &&mut Entry| e.id == ids[*at]);
        let combo = Combo { mods: w.mods, key: key.clone(), at: *at };
        if let Some(e) = old {
            e.combos.push(combo);
            e.ways.push(w);
            continue;
        }
        // Its series could be empty: then this is not the second one.
        out.push(Entry {
            id: if out.is_empty() { ids[0].clone() } else { ids[*at].clone() },
            group: k.group,
            name: format!("{} {}", name(k.one), at + 1),
            combos: vec![combo],
            scene: match k.scene {
                Scene::Go { take, .. } => Scene::Go { to: *at as u8 + 1, take },
                s => s,
            },
            rare: k.rare,
            setting: setting(&[b]),
            words: format!("{} {} {}", k.one.0, k.one.1, words(&[b])),
            ways: vec![w],
        });
    }
    // Two of them with the same id would be one for the page.
    for i in 1..out.len() {
        if out[..i].iter().any(|e| e.id == out[i].id) {
            out[i].id.push('+');
        }
    }
    out
}

/// What the ids of an entry are called in Ajustes: what they share, so
/// looking for it there finds all of them.
fn setting(of: &[&Bind]) -> Option<String> {
    let first = of.iter().find(|b| b.edit)?;
    let mut shared = first.name.as_str();
    for b in of.iter().filter(|b| b.edit) {
        let n = shared.char_indices().zip(b.name.chars()).find(|((_, a), b)| a != b).map_or(shared.len().min(b.name.len()), |((i, _), _)| i);
        shared = shared.get(..n).unwrap_or(shared);
    }
    let shared = shared.trim_end();
    Some(if shared.chars().count() < 4 { first.name.clone() } else { shared.to_owned() })
}

/// One without a line in `KNOWN`.
fn unknown(b: Bind) -> Option<Entry> {
    let ways = ways(&[Some(Bind { keys: b.keys.clone(), id: String::new(), name: String::new(), words: String::new(), edit: false })]);
    if ways.is_empty() {
        return None;
    }
    let (from, key) = b.id.split_once('/').unwrap_or(("", &b.id));
    let group = match from {
        "nuestros" => Group::Bar,
        "personal" => Group::Own,
        "wm" if key.contains("workspace") => Group::Workspaces,
        "wm" | "mutter" => Group::Windows,
        _ if key.contains("volume") || key.contains("brightness") || key.contains("playback") => Group::Levels,
        _ => Group::System,
    };
    let scene = if group == Group::Own { Scene::Open(Kind::of(&b.name, &b.words)) } else { Scene::Some(group) };
    let press = |k: &Press| if let Press::Key(k) = k { Some(k.clone()) } else { None };
    Some(Entry {
        combos: b.keys.iter().filter_map(|(mods, k)| Some(Combo { mods: *mods, key: press(k)?, at: 0 })).collect(),
        rare: ways.iter().all(|w| w.keys.iter().all(|(_, k)| matches!(k, Press::Key(k) if media(k)))),
        setting: b.edit.then(|| b.name.clone()),
        words: format!("{} {}", b.name, b.words),
        name: b.name,
        id: b.id,
        group,
        ways,
        scene,
    })
}

// ---------------------------------------------------------------- looking for one

pub fn fold(s: &str) -> String {
    s.chars()
        .flat_map(char::to_lowercase)
        .map(|c| match c {
            'á' | 'à' => 'a',
            'é' => 'e',
            'í' => 'i',
            'ó' => 'o',
            'ú' | 'ü' => 'u',
            c => c,
        })
        .collect()
}

/// Every word of `query` is in the name, or is one of its keys: "super 3",
/// "super+shift", "ventana".
pub fn matches(e: &Entry, query: &str) -> bool {
    let words = fold(&format!("{} {} {}", e.name, e.words, e.group.name()));
    let key = |w: &str| {
        e.combos.iter().any(|c| {
            MODS.iter().any(|(bit, name)| c.mods & bit > 0 && fold(name) == w)
                || super::caps::names(&c.key).iter().any(|n| {
                    let n = fold(n);
                    // One letter is a key, not a piece of its name.
                    if w.chars().count() == 1 { n == w } else { n.split(' ').any(|p| p.starts_with(w)) || n == w }
                })
        })
    };
    let mut words_of = query.split(|c: char| c.is_whitespace()).flat_map(|w| if w == "+" || w.is_empty() { vec![w] } else { w.split('+').collect() });
    words_of.all(|w| {
        let w = fold(w);
        w.is_empty() || key(&w) || (w.chars().count() > 1 && words.contains(&w))
    })
}

/// The entry a combination runs, and which of its things.
pub fn pressed(all: &[Entry], mods: u8, key: &str) -> Option<(usize, usize)> {
    all.iter().enumerate().find_map(|(i, e)| {
        let c = e.combos.iter().find(|c| c.mods == mods && c.key == key)?;
        Some((i, c.at))
    })
}
