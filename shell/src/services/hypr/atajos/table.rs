//! The shortcuts there are, with GNOME's ids (`group/key`) and keys: the page
//! of the shortcuts, its groups and its examples know them by those.

/// What a key does.
#[derive(Clone, Copy, Debug)]
pub enum Run {
    /// Words of nosbar.
    Bar(&'static str),
    /// Two of them: the second with Shift, to go back.
    Ways(&'static str, &'static str),
    /// A dispatcher of Hyprland or a function of `session.lua`.
    Lua(&'static str),
    Shell(&'static str),
    /// The session's lock, which is a line that finds one (`idle.rs`).
    Lock,
}

/// Also with the screen locked.
pub const LOCKED: u8 = 1;
/// Again while it is held.
pub const REPEAT: u8 = 2;
/// The keyboard has a key for it: Ajustes doesn't change it.
pub const FIXED: u8 = 4;
/// Only while something is being recorded: the rest of the time these keys
/// are the apps'.
pub const RECORDING: u8 = 8;
/// And with a project,
pub const PROJECT: u8 = 16;
/// or with the camera.
pub const CAMERA: u8 = 32;

#[derive(Clone, Copy, Debug)]
pub struct Cut {
    /// `#` is 1 to 10.
    pub id: &'static str,
    /// In Spanish and in English.
    pub name: (&'static str, &'static str),
    /// `#` is the last digit of the number.
    pub keys: &'static [&'static str],
    /// More keys, only of number 1.
    pub one: &'static [&'static str],
    pub run: Run,
    flags: u8,
}

impl Cut {
    pub fn has(&self, flag: u8) -> bool {
        self.flags & flag != 0
    }
    const fn with(self, flags: u8) -> Self {
        Self { flags, ..self }
    }
    const fn one(self, one: &'static [&'static str]) -> Self {
        Self { one, ..self }
    }
}

const fn c(id: &'static str, es: &'static str, en: &'static str, keys: &'static [&'static str], run: Run) -> Cut {
    Cut { id, name: (es, en), keys, one: &[], run, flags: 0 }
}

use Run::{Bar, Lock, Lua, Shell, Ways};

pub const TABLE: &[Cut] = &[
    // The bar's.
    c("nuestros/lanzador", "Lanzador", "Launcher", &["<Super>d"], Bar("toggle app_launcher")),
    c("nuestros/portapapeles", "Portapapeles", "Clipboard", &["<Super>v"], Bar("toggle clipboard")),
    c("nuestros/captura", "Captura de pantalla", "Screenshot", &["<Shift><Super>s"], Bar("screenshot bar")),
    c("nuestros/tablero", "Tablero", "Dashboard", &["<Super>a"], Bar("notch dash")),
    c("nuestros/avisos", "Notificaciones", "Notifications", &["<Super>n"], Bar("toggle quicksettings")),
    c("nuestros/ajustes", "Ajustes", "Settings", &["<Super>comma"], Bar("settings toggle")),
    c("nuestros/apagado", "Menú de apagado", "Power menu", &["<Shift><Super>q"], Bar("toggle powermenu")),
    c("nuestros/emoji", "Emoji", "Emoji", &["<Super>period"], Bar("notch emoji")),
    c("nuestros/fondos", "Fondos", "Wallpapers", &["<Shift><Super>comma"], Bar("toggle wallpapers")),
    c("nuestros/notas", "Notas", "Notes", &["<Shift><Super>n"], Bar("notch notes")),
    c("nuestros/herramientas", "Herramientas", "Tools", &["<Shift><Super>a"], Bar("notch tools")),
    c("nuestros/teclas", "Atajos", "Shortcuts", &["<Super>slash"], Bar("notch keys")),
    c("nuestros/barra", "Barra arriba o al lado", "Bar on top or side", &["<Shift><Super>b"], Bar("bar toggle")),
    c("nuestros/espacios", "Workspaces", "Workspaces", &["<Super>Tab", "<Shift><Super>Tab"], Ways("switcher next", "switcher prev")),
    // While it records.
    c("nuestros/marca", "Marcar un zoom al grabar", "Mark a zoom while recording", &["<Control><Alt>z"], Bar("rec mark")).with(RECORDING | PROJECT),
    c("nuestros/pausa", "Pausar la grabación", "Pause the recording", &["<Control><Alt>p"], Bar("rec pause")).with(RECORDING),
    c("nuestros/descarta", "Descartar la grabación", "Discard the recording", &["<Control><Alt>BackSpace"], Bar("rec discard --ask")).with(RECORDING | PROJECT),
    c("nuestros/camara", "Ver u ocultar la cámara al grabar", "Toggle camera while recording", &["<Control><Alt>c"], Bar("rec camera")).with(RECORDING | CAMERA),
    // The windows, as in GNOME's tiling.
    c("nuestros/acomodo", "Acomodo de las ventanas", "Window layout", &["<Super>y"], Bar("tiling next")),
    c("nuestros/mosaico-foco-izquierda", "Foco a la izquierda", "Focus left", &["<Super>Left"], Lua(r#"hl.dsp.focus({ direction = "left" })"#)),
    c("nuestros/mosaico-foco-derecha", "Foco a la derecha", "Focus right", &["<Super>Right"], Lua(r#"hl.dsp.focus({ direction = "right" })"#)),
    c("nuestros/mosaico-foco-arriba", "Foco arriba", "Focus up", &["<Super>Up"], Lua(r#"hl.dsp.focus({ direction = "up" })"#)),
    c("nuestros/mosaico-foco-abajo", "Foco abajo", "Focus down", &["<Super>Down"], Lua(r#"hl.dsp.focus({ direction = "down" })"#)),
    c("nuestros/mosaico-mover-izquierda", "Mover a la izquierda", "Move left", &["<Shift><Super>Left"], Lua(r#"hl.dsp.window.move({ direction = "left" })"#)),
    c("nuestros/mosaico-mover-derecha", "Mover a la derecha", "Move right", &["<Shift><Super>Right"], Lua(r#"hl.dsp.window.move({ direction = "right" })"#)),
    c("nuestros/mosaico-mover-arriba", "Mover arriba", "Move up", &["<Shift><Super>Up"], Lua(r#"hl.dsp.window.move({ direction = "up" })"#)),
    c("nuestros/mosaico-mover-abajo", "Mover abajo", "Move down", &["<Shift><Super>Down"], Lua(r#"hl.dsp.window.move({ direction = "down" })"#)),
    c("nuestros/mosaico-ancho-menos", "Ventana más angosta", "Narrower window", &["<Control><Super>Left"], Lua("hl.dsp.window.resize({ x = -60, y = 0, relative = true })")).with(REPEAT),
    c("nuestros/mosaico-ancho-mas", "Ventana más ancha", "Wider window", &["<Control><Super>Right"], Lua("hl.dsp.window.resize({ x = 60, y = 0, relative = true })")).with(REPEAT),
    c("nuestros/mosaico-alto-menos", "Ventana más baja", "Shorter window", &["<Control><Super>Up"], Lua("hl.dsp.window.resize({ x = 0, y = -60, relative = true })")).with(REPEAT),
    c("nuestros/mosaico-alto-mas", "Ventana más alta", "Taller window", &["<Control><Super>Down"], Lua("hl.dsp.window.resize({ x = 0, y = 60, relative = true })")).with(REPEAT),
    c("nuestros/mosaico-soltar", "Ventana flotante", "Float window", &["<Super>t"], Lua(r#"hl.dsp.window.float({ action = "toggle" })"#)),
    c("nuestros/girar", "Girar la división", "Turn the split", &["<Super>j"], Lua("nosbar.turn")),
    c("nuestros/regresar", "Traer la minimizada", "Restore minimized", &["<Shift><Super>h"], Lua("nosbar.restore")),
    // Workspaces.
    c("wm/switch-to-workspace-#", "Ir al workspace", "Go to workspace", &["<Super>#"], Lua("hl.dsp.focus({ workspace = # })")).one(&["<Super>Home"]),
    c("wm/move-to-workspace-#", "Ventana al workspace", "Move window to workspace", &["<Shift><Super>#"], Lua("hl.dsp.window.move({ workspace = # })"))
        .one(&["<Shift><Super>Home"]),
    c("nuestros/mandar-#", "Mandar ventana al workspace", "Send window to workspace", &["<Super><Alt>#"], Lua("hl.dsp.window.move({ workspace = #, follow = false })")),
    c("wm/switch-to-workspace-left", "Workspace de la izquierda", "Workspace on the left", &["<Super>Page_Up", "<Super><Alt>Left", "<Control><Alt>Left"], Bar("workspace prev_on_output")),
    c("wm/switch-to-workspace-right", "Workspace de la derecha", "Workspace on the right", &["<Super>Page_Down", "<Super><Alt>Right", "<Control><Alt>Right"], Bar("workspace next_on_output")),
    c("wm/move-to-workspace-left", "Ventana al workspace de la izquierda", "Move window to workspace on the left", &["<Shift><Super>Page_Up", "<Shift><Super><Alt>Left", "<Shift><Control><Alt>Left"], Bar("workspace prev_on_output --move")),
    c("wm/move-to-workspace-right", "Ventana al workspace de la derecha", "Move window to workspace on the right", &["<Shift><Super>Page_Down", "<Shift><Super><Alt>Right", "<Shift><Control><Alt>Right"], Bar("workspace next_on_output --move")),
    c("wm/switch-to-workspace-last", "Último workspace", "Last workspace", &["<Super>End"], Lua("function() local w = nosbar.last(); if w then hl.dispatch(hl.dsp.focus({ workspace = w })) end end")),
    c("wm/move-to-workspace-last", "Ventana al último workspace", "Move window to last workspace", &["<Shift><Super>End"], Lua("function() local w = nosbar.last(); if w then hl.dispatch(hl.dsp.window.move({ workspace = w })) end end")),
    // Windows.
    c("wm/switch-applications", "Cambiar de ventana", "Switch window", &["<Alt>Tab"], Lua("function() nosbar.recent(1) end")),
    c("wm/switch-applications-backward", "Cambiar de ventana, al revés", "Switch window, backwards", &["<Shift><Alt>Tab"], Lua("function() nosbar.recent(-1) end")),
    c("wm/switch-group", "Ventanas de la misma app", "Windows of the same app", &["<Super>Above_Tab", "<Alt>Above_Tab"], Lua("function() nosbar.recent(1, true) end")),
    c("wm/switch-group-backward", "Ventanas de la misma app, al revés", "Windows of the same app, backwards", &["<Shift><Super>Above_Tab", "<Shift><Alt>Above_Tab"], Lua("function() nosbar.recent(-1, true) end")),
    c("wm/close", "Cerrar la ventana", "Close window", &["<Super>q", "<Alt>F4"], Lua("hl.dsp.window.close()")),
    c("wm/minimize", "Minimizar la ventana", "Minimize window", &["<Super>h", "<Super>c"], Lua("nosbar.minimize")),
    c("wm/toggle-maximized", "Maximizar y restaurar", "Maximize and restore", &["<Alt>F10"], Lua(r#"hl.dsp.window.fullscreen({ mode = "maximized", action = "toggle" })"#)),
    c("wm/toggle-fullscreen", "Pantalla completa", "Full screen", &["<Super>f"], Lua(r#"hl.dsp.window.fullscreen({ mode = "fullscreen", action = "toggle" })"#)),
    c("wm/move-to-monitor-left", "Al monitor de la izquierda", "Move window to monitor on the left", &["<Shift><Control><Super>Left"], Lua(r#"hl.dsp.window.move({ monitor = "l" })"#)),
    c("wm/move-to-monitor-right", "Al monitor de la derecha", "Move window to monitor on the right", &["<Shift><Control><Super>Right"], Lua(r#"hl.dsp.window.move({ monitor = "r" })"#)),
    c("wm/move-to-monitor-up", "Al monitor de arriba", "Move window to monitor above", &["<Shift><Control><Super>Up"], Lua(r#"hl.dsp.window.move({ monitor = "u" })"#)),
    c("wm/move-to-monitor-down", "Al monitor de abajo", "Move window to monitor below", &["<Shift><Control><Super>Down"], Lua(r#"hl.dsp.window.move({ monitor = "d" })"#)),
    // Screenshots.
    c("shell/show-screenshot-ui", "Capturar una región", "Screenshot of a region", &["Print", "<Super>s"], Bar("screenshot region")),
    c("shell/screenshot-window", "Capturar una ventana", "Screenshot of a window", &["<Alt>Print"], Bar("screenshot window")),
    c("shell/screenshot", "Capturar la pantalla", "Screenshot of the screen", &["<Shift>Print"], Bar("screenshot full")),
    c("shell/show-screen-recording-ui", "Grabar la pantalla", "Record screen", &["<Shift><Control><Alt>r"], Bar("screenshot bar video")),
    // The rest of the session.
    c("medios/screensaver", "Bloquear", "Lock", &["<Super>l"], Lock),
    c("medios/logout", "Cerrar sesión", "Log out", &["<Control><Alt>Delete"], Bar("notch ask logout")),
    c("medios/home", "Archivos", "Files", &["<Super>e"], Shell("xdg-open \"$HOME\"")),
    c("wm/switch-input-source", "Cambiar de teclado", "Switch keyboard layout", &["<Super>space", "XF86Keyboard"], Bar("keyboard next")),
    c("mutter/switch-monitor", "Modo de pantallas", "Display mode", &["<Super>p", "XF86Display"], Bar("toggle display")),
    // The keyboard's own keys.
    c("medios/volume-up-static", "Subir el volumen", "Volume up", &["XF86AudioRaiseVolume"], Bar("volume up")).with(LOCKED | REPEAT | FIXED),
    c("medios/volume-down-static", "Bajar el volumen", "Volume down", &["XF86AudioLowerVolume"], Bar("volume down")).with(LOCKED | REPEAT | FIXED),
    c("medios/volume-mute-static", "Silenciar", "Mute", &["XF86AudioMute"], Bar("volume mute-toggle")).with(LOCKED | FIXED),
    c("medios/mic-mute-static", "Silenciar el micrófono", "Mute microphone", &["XF86AudioMicMute"], Bar("volume mic-toggle")).with(LOCKED | FIXED),
    c("medios/play-static", "Reproducir o pausar", "Play or pause", &["XF86AudioPlay"], Bar("player preferred play-pause")).with(LOCKED | FIXED),
    c("medios/pause-static", "Pausar", "Pause", &["XF86AudioPause"], Bar("player preferred play-pause")).with(LOCKED | FIXED),
    c("medios/previous-static", "Canción anterior", "Previous track", &["XF86AudioPrev"], Bar("player preferred prev")).with(LOCKED | FIXED),
    c("medios/next-static", "Canción siguiente", "Next track", &["XF86AudioNext"], Bar("player preferred next")).with(LOCKED | FIXED),
    c("shell/screen-brightness-up", "Subir el brillo", "Brightness up", &["XF86MonBrightnessUp"], Bar("brightness up")).with(LOCKED | REPEAT | FIXED),
    c("shell/screen-brightness-down", "Bajar el brillo", "Brightness down", &["XF86MonBrightnessDown"], Bar("brightness down")).with(LOCKED | REPEAT | FIXED),
    c("medios/keyboard-brightness-up-static", "Más luz del teclado", "Keyboard brightness up", &["XF86KbdBrightnessUp"], Shell("brightnessctl -q -d '*kbd_backlight' set +1")).with(LOCKED | FIXED),
    c("medios/keyboard-brightness-down-static", "Menos luz del teclado", "Keyboard brightness down", &["XF86KbdBrightnessDown"], Shell("brightnessctl -q -d '*kbd_backlight' set 1-")).with(LOCKED | FIXED),
    c("medios/power-static", "Botón de apagado", "Power button", &["XF86PowerOff"], Bar("open powermenu")).with(FIXED),
];
