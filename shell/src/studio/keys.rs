//! What can be done in the recorder's editor, and the keys that do it. The
//! user's own are in `recorder.editor.keys` of the bar's settings
//! (`split=ctrl+k;play=none`), next to every other shortcut: the bar's page
//! of keys shows them too (`views/notch/keys`).

use super::lanes::Lane;
use crate::settings::tr;
use crate::ui::icons as ic;

pub const SETTING: &str = "recorder.editor.keys";

pub const SHIFT: u16 = 0x01;
pub const CTRL: u16 = 0x04;
pub const ALT: u16 = 0x08;
pub const SUPER: u16 = 0x40;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Group {
    Play,
    Edit,
    Add,
    View,
    Library,
}

impl Group {
    pub const ALL: [Group; 5] = [Group::Play, Group::Edit, Group::Add, Group::View, Group::Library];
    pub fn name(self) -> &'static str {
        match self {
            Group::Play => tr("Reproducir", "Play"),
            Group::Edit => tr("Edición", "Editing"),
            Group::Add => tr("Agregar", "Add"),
            Group::View => tr("Ventana", "Window"),
            Group::Library => tr("Grabaciones", "Recordings"),
        }
    }
}

macro_rules! actions {
    ($($name:ident, $id:literal, $group:ident, $es:literal, $en:literal, $icon:expr, $keys:literal;)*) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
        pub enum Action { $($name),* }
        impl Action {
            pub const ALL: &'static [Action] = &[$(Action::$name),*];
            pub fn id(self) -> &'static str { match self { $(Action::$name => $id),* } }
            pub fn group(self) -> Group { match self { $(Action::$name => Group::$group),* } }
            pub fn name(self) -> &'static str { match self { $(Action::$name => tr($es, $en)),* } }
            pub fn icon(self) -> &'static str { match self { $(Action::$name => $icon),* } }
            /// Its keys as they come.
            pub fn keys(self) -> &'static str { match self { $(Action::$name => $keys),* } }
        }
    };
}

actions! {
    Play, "play", Play, "Reproducir o pausar", "Play or pause", "\u{e3d0}", "space";
    FrameBack, "frame-back", Play, "Cuadro anterior", "Previous frame", ic::FRAME_BACK, "left";
    FrameOn, "frame-on", Play, "Cuadro siguiente", "Next frame", ic::FRAME_ON, "right";
    Back, "back", Play, "Atrás un segundo", "Back one second", ic::SECOND_BACK, "shift+left";
    On, "on", Play, "Adelante un segundo", "Forward one second", ic::SECOND_ON, "shift+right";
    Home, "start", Play, "Ir al inicio", "Go to the start", ic::TO_START, "home";
    End, "end", Play, "Ir al final", "Go to the end", ic::TO_END, "end";
    Here, "pick", Edit, "Seleccionar la pieza", "Select item", "\u{e7c8}", "d";
    Before, "pick-before", Edit, "Seleccionar lo anterior", "Select previous", "\u{e058}", "ctrl+left";
    After, "pick-after", Edit, "Seleccionar lo siguiente", "Select next", "\u{e06c}", "ctrl+right";
    LaneUp, "lane-up", Edit, "Carril de arriba", "Track above", "\u{e08e}", "up";
    LaneDown, "lane-down", Edit, "Carril de abajo", "Track below", "\u{e03e}", "down";
    Split, "split", Edit, "Cortar aquí", "Split here", ic::SPLIT, "s";
    TrimStart, "trim-start", Edit, "Quitar lo de antes", "Trim before", ic::TRIM_START, "q";
    TrimEnd, "trim-end", Edit, "Quitar lo de después", "Trim after", ic::TRIM_END, "w";
    Freeze, "freeze", Edit, "Congelar", "Freeze", ic::FREEZE, "h";
    MarkIn, "mark-in", Edit, "Exportar desde aquí", "Export from here", ic::MARK_IN, "shift+i";
    MarkOut, "mark-out", Edit, "Exportar hasta aquí", "Export up to here", ic::MARK_OUT, "shift+o";
    MarkNone, "mark-none", Edit, "Exportar todo", "Export everything", ic::MARK_NONE, "ctrl+shift+i";
    Delete, "delete", Edit, "Borrar", "Delete", "\u{e4a6}", "delete";
    Duplicate, "duplicate", Edit, "Duplicar", "Duplicate", ic::DUPLICATE, "ctrl+d";
    Undo, "undo", Edit, "Deshacer", "Undo", ic::UNDO, "ctrl+z";
    Redo, "redo", Edit, "Rehacer", "Redo", ic::REDO, "ctrl+shift+z";
    Slower, "slower", Edit, "Más lento", "Slower", ic::SLOWER, "comma";
    Faster, "faster", Edit, "Más rápido", "Faster", ic::FASTER, "period";
    Normal, "normal-speed", Edit, "Velocidad normal", "Normal speed", ic::NORMAL_SPEED, "shift+period";
    MoveBack, "move-back", Edit, "Mover antes", "Move earlier", ic::MOVE_BACK, "alt+left";
    MoveOn, "move-on", Edit, "Mover después", "Move later", ic::MOVE_ON, "alt+right";
    Mute, "mute", Edit, "Silenciar", "Mute", ic::MUTE, "x";
    Keep, "keep", Edit, "Conservar", "Keep", ic::ZOOM_KEEP, "k";
    KeepAll, "keep-all", Edit, "Conservar los sugeridos", "Keep suggestions", ic::ZOOM_KEEP_ALL, "shift+k";
    DropAll, "drop-all", Edit, "Quitar los sugeridos", "Remove suggestions", ic::ZOOM_DROP_ALL, "shift+delete";
    Silences, "silences", Edit, "Quitar silencios", "Remove silences", ic::SILENCES, "shift+x";
    CameraRoom, "camera-room", Edit, "Fondo de la cámara", "Camera background", ic::CAMERA_ROOM_BLUR, "shift+b";
    Empty, "empty-lane", Edit, "Vaciar el carril", "Clear track", ic::ZOOM_CLEAR, "ctrl+shift+delete";
    HideKey, "hide-key", Edit, "Ocultar la tecla", "Hide key", super::EYE_OFF, "e";
    DropKeys, "drop-keys", Edit, "Quitar las teclas", "Remove keys", ic::PRESSED_DROP, "ctrl+shift+delete";
    Zoom, "zoom", Add, "Zoom", "Zoom", ic::ZOOM, "z";
    Suggest, "suggest", Add, "Sugerir zooms", "Suggest zooms", ic::ZOOM_SUGGEST, "shift+z";
    Webcam, "camera", Add, "Momento de cámara", "Camera moment", ic::CAMERA_FULL, "v";
    Text, "text", Add, "Texto", "Text", ic::TEXT, "t";
    Arrow, "arrow", Add, "Flecha", "Arrow", ic::ARROW, "a";
    Image, "image", Add, "Imagen", "Image", ic::IMAGE, "i";
    Blur, "blur", Add, "Difuminar", "Blur", ic::BLUR, "b";
    Sound, "sound", Add, "Sonido", "Sound", ic::SOUND_ADD, "m";
    Clip, "clip", Add, "Grabación", "Recording", ic::CLIP_ADD, "c";
    Captions, "captions", Add, "Subtítulos", "Captions", ic::CAPTIONS, "g";
    Looks, "looks", View, "Estilos", "Looks", ic::PRESETS, "l";
    Write, "write", Add, "Escribir subtítulo", "Add a caption", ic::CAPTION_ADD, "shift+g";
    CaptionsFile, "captions-file", Add, "Importar subtítulos", "Import captions", ic::CAPTIONS_FILE, "ctrl+g";
    Export, "export", View, "Exportar", "Export", ic::EXPORT, "ctrl+e";
    Closer, "closer", View, "Acercar la línea", "Zoom in on the timeline", ic::TIMELINE_CLOSER, "ctrl+plus";
    Further, "further", View, "Alejar la línea", "Zoom out on the timeline", ic::TIMELINE_FURTHER, "ctrl+minus";
    Fit, "fit", View, "Ver toda la línea", "Fit the timeline", ic::TIMELINE_FIT, "ctrl+0";
    Panel, "panel", View, "Panel", "Panel", ic::PANEL_OPEN, "f9";
    Sharpness, "preview", View, "Calidad de la vista previa", "Preview quality", ic::PREVIEW, "shift+q";
    Full, "fullscreen", View, "Pantalla completa", "Full screen", ic::FULLSCREEN, "f11";
    Library, "library", View, "Grabaciones", "Recordings", ic::LIBRARY, "ctrl+l";
    Menu, "menu", View, "Menú", "Menu", ic::MENU, "shift+f10";
    Keys, "keys", View, "Atajos", "Shortcuts", ic::SHORTCUTS, "f1";
    Settings, "settings", View, "Ajustes", "Settings", ic::SETTINGS, "ctrl+comma";
    Close, "close", View, "Cerrar", "Close", "\u{e4f6}", "ctrl+w";
    Open, "open", Library, "Abrir", "Open", ic::RECORDING_OPEN, "ctrl+enter";
    AddOpen, "add-open", Library, "Agregar al video abierto", "Add to the open video", ic::CLIP_ADD, "ctrl+shift+a";
    New, "new", Library, "Grabar", "Record", ic::RECORD, "ctrl+n";
    Import, "import", Library, "Importar video", "Import video", ic::IMPORT, "ctrl+o";
    Rename, "rename", Library, "Cambiar nombre", "Rename", ic::RENAME, "f2";
    Mark, "mark", Library, "Seleccionar", "Select", ic::CHECK, "space";
    MarkAll, "mark-all", Library, "Seleccionar todas", "Select all", ic::SELECT_ALL, "ctrl+a";
    MoveTo, "move-to", Library, "Mover a una carpeta", "Move to a folder", ic::MOVE_TO, "ctrl+m";
    Search, "search", Library, "Buscar", "Search", "\u{e30c}", "ctrl+f";
}

impl Action {
    pub fn of(id: &str) -> Option<Action> {
        Self::ALL.iter().copied().find(|a| a.id() == id)
    }

    /// The lanes it takes everything from. They all have the same keys, which
    /// are for the lane of what is picked, and nothing without it.
    pub fn empties(self) -> &'static [Lane] {
        match self {
            Action::DropKeys => &[Lane::Keys],
            Action::Empty => &[Lane::Zooms, Lane::Webcam, Lane::Annots, Lane::Captions, Lane::Sounds],
            _ => &[],
        }
    }
}

/// Keys pressed together.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Chord {
    pub mods: u16,
    pub sym: u32,
}

const NAMES: &[(&str, u32, &str)] = &[
    ("space", 0x20, "Space"),
    ("enter", 0xff0d, "Enter"),
    ("tab", 0xff09, "Tab"),
    ("backspace", 0xff08, "Backspace"),
    ("delete", 0xffff, "Del"),
    ("insert", 0xff63, "Ins"),
    ("home", 0xff50, "Home"),
    ("end", 0xff57, "End"),
    ("pageup", 0xff55, "PgUp"),
    ("pagedown", 0xff56, "PgDn"),
    ("left", 0xff51, "←"),
    ("up", 0xff52, "↑"),
    ("right", 0xff53, "→"),
    ("down", 0xff54, "↓"),
    ("plus", 0x2b, "+"),
    ("minus", 0x2d, "-"),
    ("comma", 0x2c, ","),
    ("period", 0x2e, "."),
    ("semicolon", 0x3b, ";"),
];
const MODS: [(&str, u16, &str); 4] = [("super", SUPER, "Super"), ("ctrl", CTRL, "Ctrl"), ("alt", ALT, "Alt"), ("shift", SHIFT, "Shift")];

/// The same key on the keypad, or its plain name.
fn plain(sym: u32) -> u32 {
    match sym {
        0x41..=0x5a => sym + 0x20,
        0xffb0..=0xffb9 => sym - 0xffb0 + 0x30,
        0xffab | 0x3d => 0x2b,
        0xffad => 0x2d,
        0xff8d => 0xff0d,
        s => s,
    }
}

impl Chord {
    pub fn new(mods: u16, sym: u32) -> Self {
        // The + that is over the =, as the one that has a key.
        let mods = if sym == 0x3d { mods & !SHIFT } else { mods };
        Self { mods: mods & (SHIFT | CTRL | ALT | SUPER), sym: plain(sym) }
    }

    pub fn parse(s: &str) -> Option<Chord> {
        let mut mods = 0;
        let mut parts: Vec<&str> = s.trim().split('+').map(str::trim).collect();
        let key = parts.pop()?.to_lowercase();
        for p in parts {
            mods |= MODS.iter().find(|m| p.eq_ignore_ascii_case(m.0))?.1;
        }
        let sym = match NAMES.iter().find(|n| n.0 == key) {
            Some(n) => n.1,
            None => match key.strip_prefix('f').and_then(|n| n.parse::<u32>().ok()).filter(|n| (1..=12).contains(n)) {
                Some(n) => 0xffbd + n,
                None => {
                    let mut c = key.chars();
                    let one = c.next().filter(|_| c.next().is_none())?;
                    // Latin-1 letters are their own keysym.
                    u32::from(one)
                }
            },
        };
        Some(Chord::new(mods, sym))
    }

    fn key(self, written: bool) -> String {
        if let Some(n) = NAMES.iter().find(|n| n.1 == self.sym) {
            return match n.0 {
                name if written => name,
                // As the editor of a screenshot and the shortcuts of the bar have them.
                "space" => tr("Espacio", "Space"),
                "delete" => tr("Supr", "Del"),
                _ => n.2,
            }
            .into();
        }
        match self.sym {
            0xffbe..=0xffc9 => format!("{}{}", if written { "f" } else { "F" }, self.sym - 0xffbd),
            s => {
                let c = char::from_u32(s).unwrap_or('?');
                if written { c.to_string() } else { c.to_uppercase().collect() }
            }
        }
    }

    /// As it is kept: `ctrl+shift+z`.
    pub fn written(self) -> String {
        let mut s: String = MODS.iter().filter(|m| self.mods & m.1 != 0).map(|m| format!("{}+", m.0)).collect();
        s += &self.key(true);
        s
    }

    /// Its keys as they are read, one by one.
    pub fn caps(self) -> Vec<String> {
        let mods = MODS.iter().filter(|m| self.mods & m.1 != 0).map(|m| m.2.to_owned());
        mods.chain([self.key(false)]).collect()
    }

    pub fn pretty(self) -> String {
        self.caps().join("+")
    }

    /// A modifier alone is no shortcut, and Escape and Tab have their own use.
    pub fn usable(self) -> bool {
        !matches!(self.sym, 0 | 0xffe1..=0xffee | 0xfe03 | 0xff1b | 0xff09 | 0xfe20 | 0xff67) && self.mods & SUPER == 0
    }
}

/// Which keys do each thing.
#[derive(Clone, Debug, PartialEq)]
pub struct Keys(Vec<(Action, Option<Chord>)>);

impl Default for Keys {
    fn default() -> Self {
        Self::read("")
    }
}

impl Keys {
    /// With the user's own over the ones there are.
    pub fn read(own: &str) -> Keys {
        let mut k = Keys(Action::ALL.iter().map(|a| (*a, Chord::parse(a.keys()))).collect());
        for part in own.split(';') {
            let Some((id, keys)) = part.split_once('=') else { continue };
            let Some(a) = Action::of(id.trim()) else { continue };
            match keys.trim() {
                "none" | "" => k.put(a, None),
                keys => {
                    if let Some(c) = Chord::parse(keys) {
                        k.put(a, Some(c));
                    }
                }
            }
        }
        k
    }

    fn put(&mut self, a: Action, c: Option<Chord>) {
        for (b, d) in &mut self.0 {
            if *b == a {
                *d = c;
            } else if c.is_some() && *d == c && together(a, *b) {
                // One key does one thing.
                *d = None;
            }
        }
    }

    pub fn set(&mut self, a: Action, c: Option<Chord>) {
        self.put(a, c);
    }

    pub fn reset(&mut self, a: Action) {
        self.put(a, Chord::parse(a.keys()));
    }

    pub fn of(&self, a: Action) -> Option<Chord> {
        self.0.iter().find(|x| x.0 == a).and_then(|x| x.1)
    }

    pub fn says(&self, a: Action) -> String {
        self.of(a).map(Chord::pretty).unwrap_or_default()
    }

    /// The name of `a` with its keys, for a tooltip.
    pub fn tip(&self, a: Action) -> String {
        self.tip_as(a, a.name())
    }

    /// The same, with the name it has now.
    pub fn tip_as(&self, a: Action, name: &str) -> String {
        match self.of(a) {
            Some(c) => format!("{name}  {}", c.pretty()),
            None => name.to_owned(),
        }
    }

    /// What `c` does, in the library or out of it, with something of `lane`
    /// picked.
    pub fn find(&self, c: Chord, library: bool, lane: Option<Lane>) -> Option<Action> {
        let here = |a: Action| match a.group() {
            Group::Library => library,
            Group::View => true,
            _ if !a.empties().is_empty() => !library && lane.is_some_and(|l| a.empties().contains(&l)),
            _ => !library || matches!(a, Action::Delete | Action::Duplicate),
        };
        self.0.iter().find(|(a, k)| *k == Some(c) && here(*a)).map(|x| x.0)
    }

    /// What differs from the ones there are, as the setting keeps it.
    pub fn written(&self) -> String {
        let own = self.0.iter().filter(|(a, c)| *c != Chord::parse(a.keys()));
        own.map(|(a, c)| format!("{}={}", a.id(), c.map_or("none".into(), Chord::written))).collect::<Vec<_>>().join(";")
    }
}

/// Both can be asked for in the same place.
fn together(a: Action, b: Action) -> bool {
    if !a.empties().is_empty() && !b.empties().is_empty() {
        return a == b;
    }
    let lib = |a: Action| a.group() == Group::Library;
    let both = |a: Action| a.group() == Group::View || matches!(a, Action::Delete | Action::Duplicate);
    lib(a) == lib(b) || both(a) || both(b)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The semicolon was shown as the period.
    #[test]
    fn no_two_keys_are_shown_the_same() {
        let shown: std::collections::HashSet<String> = NAMES.iter().map(|n| Chord::new(0, n.1).key(false)).collect();
        assert_eq!(shown.len(), NAMES.len(), "{shown:?}");
    }

    #[test]
    fn every_action_has_keys_of_its_own() {
        let k = Keys::default();
        for a in Action::ALL {
            let c = k.of(*a).unwrap_or_else(|| panic!("{a:?} has none"));
            assert!(c.usable(), "{a:?}");
            assert_eq!(Chord::parse(&c.written()), Some(c), "{a:?}");
            let library = a.group() == Group::Library;
            assert_eq!(k.find(c, library, a.empties().first().copied()), Some(*a), "{a:?}");
            assert_eq!(Action::of(a.id()), Some(*a));
        }
        assert_eq!(k.written(), "");
    }

    /// Taking everything out of a lane is for the one of what is picked.
    #[test]
    fn all_of_a_lane_goes_only_with_one_of_it_picked() {
        let (k, c) = (Keys::default(), Chord::parse("ctrl+shift+delete").unwrap());
        assert_eq!(k.find(c, false, Some(Lane::Keys)), Some(Action::DropKeys));
        for lane in [None, Some(Lane::Video), Some(Lane::Annots)] {
            assert_ne!(k.find(c, false, lane), Some(Action::DropKeys), "{lane:?}");
        }
        assert_eq!(k.find(c, true, Some(Lane::Keys)), None);
    }

    #[test]
    fn a_key_given_to_another_is_taken_from_the_first() {
        let mut k = Keys::default();
        k.set(Action::Play, Chord::parse("s"));
        assert_eq!((k.of(Action::Split), k.says(Action::Play)), (None, "S".into()));
        assert_eq!(k.written(), "play=s;split=none");
        assert_eq!(Keys::read(&k.written()), k);
        // Back: the other one stays without until it is asked for.
        k.reset(Action::Play);
        k.reset(Action::Split);
        assert_eq!(k, Keys::default());
        // Rubbish changes nothing.
        assert_eq!(Keys::read("nope=ctrl+k;split;play=hyper+q;=;"), Keys::default());
    }

    #[test]
    fn chords_read_the_same_from_any_part_of_the_keyboard() {
        let c = Chord::parse("Ctrl+Shift+Z").unwrap();
        assert_eq!((c, c.pretty()), (Chord::new(SHIFT | CTRL | 0x10, 0x5a), "Ctrl+Shift+Z".into()));
        assert_eq!(Chord::new(CTRL, 0xffab), Chord::parse("ctrl+plus").unwrap());
        assert_eq!(Chord::new(CTRL, 0x3d), Chord::parse("ctrl+plus").unwrap());
        assert_eq!(Chord::parse("f11").map(|c| (c.sym, c.pretty())), Some((0xffc8, "F11".into())));
        assert_eq!((Chord::parse("ctrl+"), Chord::parse(""), Chord::parse("ab")), (None, None, None));
        assert!(!Chord::new(CTRL, 0xffe3).usable() && !Chord::new(0, 0xff1b).usable());
    }
}
