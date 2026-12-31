//! The shortcuts of a GNOME session, for the tests: `id|keys|name|name in
//! Spanish` (`dump shortcuts`).

use serde_json::{json, Value};

const BINDINGS: &str = r#"nuestros/ajustes|Super+,|Ajustes|
nuestros/apagado|Super+Shift+Q|Apagado|
nuestros/avisos|Super+N|Avisos|
nuestros/barra|Super+Shift+B|Barra|
nuestros/captura|Super+Shift+S|Captura|
nuestros/emoji|Super+.|Emoji|
nuestros/espacios|Super+Tab, Super+Shift+Tab|Espacios|
nuestros/fondos|Super+Shift+,|Fondos|
nuestros/herramientas|Super+Shift+A|Herramientas|
nuestros/lanzador|Super+D|Lanzador|
nuestros/notas|Super+Shift+N|Notas|
nuestros/portapapeles|Super+V|Portapapeles|
nuestros/tablero|Super+A|Tablero|
nuestros/teclas|Super+/|Teclas|
personal/custom0/|Super+G|Web Browser|
personal/custom3/|Super+Enter|Terminal|
shell/open-new-window-application-1|Super+Ctrl+1|Open a new instance of application 1|Abrir una nueva instancia de la aplicación 1
shell/open-new-window-application-2|Super+Ctrl+2|Open a new instance of application 2|Abrir una nueva instancia de la aplicación 2
shell/open-new-window-application-3|Super+Ctrl+3|Open a new instance of application 3|Abrir una nueva instancia de la aplicación 3
shell/open-new-window-application-4|Super+Ctrl+4|Open a new instance of application 4|Abrir una nueva instancia de la aplicación 4
shell/open-new-window-application-5|Super+Ctrl+5|Open a new instance of application 5|Abrir una nueva instancia de la aplicación 5
shell/open-new-window-application-6|Super+Ctrl+6|Open a new instance of application 6|Abrir una nueva instancia de la aplicación 6
shell/open-new-window-application-7|Super+Ctrl+7|Open a new instance of application 7|Abrir una nueva instancia de la aplicación 7
shell/open-new-window-application-8|Super+Ctrl+8|Open a new instance of application 8|Abrir una nueva instancia de la aplicación 8
shell/open-new-window-application-9|Super+Ctrl+9|Open a new instance of application 9|Abrir una nueva instancia de la aplicación 9
shell/screen-brightness-cycle|Mon Brightness Cycle|Screen brightness cycle|Ciclo de brillo de la pantalla
shell/screen-brightness-cycle-monitor|Shift+Mon Brightness Cycle|Screen brightness cycle on current monitor|Screen brightness cycle on current monitor
shell/screen-brightness-down|Mon Brightness Down|Screen brightness down|Bajar el brillo de la pantalla
shell/screen-brightness-down-monitor|Shift+Mon Brightness Down|Screen brightness down on current monitor|Bajar el brillo de la pantalla actual
shell/screen-brightness-up|Mon Brightness Up|Screen brightness up|Subir el brillo de la pantalla
shell/screen-brightness-up-monitor|Shift+Mon Brightness Up|Screen brightness up on current monitor|Subir el brillo de la pantalla actual
shell/screenshot|Shift+Print|Take a screenshot|Hacer una captura de pantalla
shell/screenshot-window|Alt+Print|Take a screenshot of a window|Capturar una ventana
shell/shift-overview-down|Super+Alt+Down|Shift between overview states|Cambiar entre estados de la vista general
shell/shift-overview-up|Super+Alt+Up|Shift between overview states|Cambiar entre estados de la vista general
shell/show-screen-recording-ui|Ctrl+Alt+Shift+R|Record a screencast interactively|Grabar la pantalla de manera interactiva
shell/show-screenshot-ui|Print, Super+S|Take a screenshot interactively|Hacer una captura de pantalla de manera interactiva
shell/toggle-message-tray|Super+M|Toggle the visibility of the notification list|Cambiar la visibilidad de la lista de notificaciones
shell/toggle-overview||Open the overview|La vista general
wm/activate-window-menu|Alt+Space|Activate the window menu|Activar el menú de la ventana
wm/begin-move|Alt+F7|Move window|Mover la ventana
wm/begin-resize|Alt+F8|Resize window|Redimensionar la ventana
wm/close|Alt+F4, Super+Q|Close window|Cerrar la ventana
wm/cycle-group|Alt+F6|Switch windows of an app directly|Cambiar entre ventanas de una aplicación directamente
wm/cycle-group-backward|Alt+Shift+F6|Reverse switch windows of an app directly|Invertir el cambio entre ventanas de una aplicación directamente
wm/cycle-panels|Ctrl+Alt+Esc|Switch system controls directly|Cambiar entre controles del sistema directamente
wm/cycle-panels-backward|Ctrl+Alt+Shift+Esc|Reverse switch system controls directly|Invertir el cambio entre controles del sistema directamente
wm/cycle-windows|Alt+Esc|Switch windows directly|Cambiar entre ventanas directamente
wm/cycle-windows-backward|Alt+Shift+Esc|Reverse switch windows directly|Invertir el cambio entre ventanas directamente
wm/maximize|Super+Up|Maximize window|Maximizar la ventana
wm/minimize|Super+H, Super+C|Minimize window|Minimizar la ventana
wm/move-to-monitor-down|Super+Shift+Down|Move window to the next monitor below|Mover la ventana a la pantalla de abajo
wm/move-to-monitor-left|Super+Shift+Left|Move window to the next monitor on the left|Mover la ventana a la pantalla de la izquierda
wm/move-to-monitor-right|Super+Shift+Right|Move window to the next monitor on the right|Mover la ventana a la pantalla de la derecha
wm/move-to-monitor-up|Super+Shift+Up|Move window to the next monitor above|Mover la ventana a la pantalla de arriba
wm/move-to-workspace-1|Super+Shift+1, Super+Shift+Home|Move window to workspace 1|Mover la ventana al área de trabajo 1
wm/move-to-workspace-10|Super+Shift+0|Move window to workspace 10|Mover la ventana al área de trabajo 10
wm/move-to-workspace-2|Super+Shift+2|Move window to workspace 2|Mover la ventana al área de trabajo 2
wm/move-to-workspace-3|Super+Shift+3|Move window to workspace 3|Mover la ventana al área de trabajo 3
wm/move-to-workspace-4|Super+Shift+4|Move window to workspace 4|Mover la ventana al área de trabajo 4
wm/move-to-workspace-5|Super+Shift+5|Move window to workspace 5|Mover la ventana al área de trabajo 5
wm/move-to-workspace-6|Super+Shift+6|Move window to workspace 6|Mover la ventana al área de trabajo 6
wm/move-to-workspace-7|Super+Shift+7|Move window to workspace 7|Mover la ventana al área de trabajo 7
wm/move-to-workspace-8|Super+Shift+8|Move window to workspace 8|Mover la ventana al área de trabajo 8
wm/move-to-workspace-9|Super+Shift+9|Move window to workspace 9|Mover la ventana al área de trabajo 9
wm/move-to-workspace-down|Ctrl+Alt+Shift+Down|Move window one workspace down|Bajar la ventana un área de trabajo
wm/move-to-workspace-last|Super+Shift+End|Move window to last workspace|Mover la ventana a la última área de trabajo
wm/move-to-workspace-left|Super+Shift+Page Up, Super+Shift+KP Prior, Super+Alt+Shift+Left, Ctrl+Alt+Shift+Left|Move window one workspace to the left|Mover la ventana un área de trabajo a la izquierda
wm/move-to-workspace-right|Super+Shift+Page Down, Super+Shift+KP Next, Super+Alt+Shift+Right, Ctrl+Alt+Shift+Right|Move window one workspace to the right|Mover la ventana un área de trabajo a la derecha
wm/move-to-workspace-up|Ctrl+Alt+Shift+Up|Move window one workspace up|Subir la ventana un área de trabajo
wm/panel-run-dialog|Alt+F2|Show the run command prompt|Mostrar el elemento «ejecutar comando»
wm/switch-applications|Alt+Tab|Switch applications|Cambiar entre aplicaciones
wm/switch-applications-backward|Alt+Shift+Tab|Reverse switch applications|Invertir el cambio entre ventanas
wm/switch-group|Super+`, Alt+`|Switch windows of an application|Cambiar entre ventanas de una aplicación
wm/switch-group-backward|Super+Shift+`, Alt+Shift+`|Reverse switch windows of an application|Invertir el cambio entre ventanas de una aplicación
wm/switch-input-source|Super+Space, Keyboard|Switch input source|Cambiar fuente de entrada
wm/switch-input-source-backward|Super+Shift+Space, Shift+Keyboard|Switch input source backward|Cambiar a la fuente de entrada anterior
wm/switch-panels|Ctrl+Alt+Tab|Switch system controls|Cambiar entre controles del sistema
wm/switch-panels-backward|Ctrl+Alt+Shift+Tab|Reverse switch system controls|Invertir el cambio entre controles del sistema
wm/switch-to-workspace-1|Super+1, Super+Home|Switch to workspace 1|Cambiar al área de trabajo 1
wm/switch-to-workspace-10|Super+0|Switch to workspace 10|Cambiar al área de trabajo 10
wm/switch-to-workspace-2|Super+2|Switch to workspace 2|Cambiar al área de trabajo 2
wm/switch-to-workspace-3|Super+3|Switch to workspace 3|Cambiar al área de trabajo 3
wm/switch-to-workspace-4|Super+4|Switch to workspace 4|Cambiar al área de trabajo 4
wm/switch-to-workspace-5|Super+5|Switch to workspace 5|Cambiar al área de trabajo 5
wm/switch-to-workspace-6|Super+6|Switch to workspace 6|Cambiar al área de trabajo 6
wm/switch-to-workspace-7|Super+7|Switch to workspace 7|Cambiar al área de trabajo 7
wm/switch-to-workspace-8|Super+8|Switch to workspace 8|Cambiar al área de trabajo 8
wm/switch-to-workspace-9|Super+9|Switch to workspace 9|Cambiar al área de trabajo 9
wm/switch-to-workspace-down|Ctrl+Alt+Down|Switch to workspace below|Cambiar al área de trabajo de abajo
wm/switch-to-workspace-last|Super+End|Switch to last workspace|Cambiar a la última área de trabajo
wm/switch-to-workspace-left|Super+Page Up, Super+KP Prior, Super+Alt+Left, Ctrl+Alt+Left|Switch to workspace left|Cambiar al área de trabajo de la izquierda
wm/switch-to-workspace-right|Super+Page Down, Super+KP Next, Super+Alt+Right, Ctrl+Alt+Right|Switch to workspace right|Cambiar al área de trabajo de la derecha
wm/switch-to-workspace-up|Ctrl+Alt+Up|Switch to workspace above|Cambiar al área de trabajo de arriba
wm/switch-windows||Switch windows|Cambiar entre ventanas
wm/toggle-fullscreen|Super+F|Toggle fullscreen mode|Cambiar el modo a pantalla completa
wm/toggle-maximized|Alt+F10|Toggle maximization state|Cambiar el estado de maximización
wm/unmaximize|Super+Down, Alt+F5|Restore window|Restaurar la ventana
mutter/cancel-input-capture|Super+Shift+Esc|Cancel any active input capture session|Cancelar cualquier sesión de captura de entrada activa
mutter/rotate-monitor|Rotate Windows|Rotates the built-in monitor configuration|Rota la configuración del monitor empotrado
mutter/switch-monitor|Super+P, Display|Switch monitor configurations|Cambiar la configuración del monitor
mutter/toggle-tiled-left|Super+Left|View split on left|Ver división a la izquierda
mutter/toggle-tiled-right|Super+Right|View split on right|Ver división a la derecha
wayland/restore-shortcuts|Super+Esc|Re-enable shortcuts|Volver a activar los atajos
wayland/switch-to-session-1|Ctrl+Alt+F1|Switch to VT 1|Cambiar al VT 1
wayland/switch-to-session-10|Ctrl+Alt+F10|Switch to VT 10|Cambiar al VT 10
wayland/switch-to-session-11|Ctrl+Alt+F11|Switch to VT 11|Cambiar al VT 11
wayland/switch-to-session-12|Ctrl+Alt+F12|Switch to VT 12|Cambiar al VT 12
wayland/switch-to-session-2|Ctrl+Alt+F2|Switch to VT 2|Cambiar al VT 2
wayland/switch-to-session-3|Ctrl+Alt+F3|Switch to VT 3|Cambiar al VT 3
wayland/switch-to-session-4|Ctrl+Alt+F4|Switch to VT 4|Cambiar al VT 4
wayland/switch-to-session-5|Ctrl+Alt+F5|Switch to VT 5|Cambiar al VT 5
wayland/switch-to-session-6|Ctrl+Alt+F6|Switch to VT 6|Cambiar al VT 6
wayland/switch-to-session-7|Ctrl+Alt+F7|Switch to VT 7|Cambiar al VT 7
wayland/switch-to-session-8|Ctrl+Alt+F8|Switch to VT 8|Cambiar al VT 8
wayland/switch-to-session-9|Ctrl+Alt+F9|Switch to VT 9|Cambiar al VT 9
medios/control-center|Super+I|Launch settings|Lanzar configuración
medios/help|Super+F1|Launch help browser|Lanzar el visor de ayuda
medios/home|Super+E|Home folder|Carpeta personal
medios/logout|Ctrl+Alt+Delete|Log out|Salir de la sesión
medios/magnifier|Super+Alt+8|Toggle magnifier|Conmutar el magnificador
medios/magnifier-zoom-in|Super+Alt+=|Magnifier zoom in|Ampliación de la magnificación
medios/magnifier-zoom-out|Super+Alt+-|Magnifier zoom out|Reducción de la magnificación
medios/on-screen-keyboard||Toggle on-screen keyboard|Conmutar el teclado en pantalla
medios/screenreader|Super+Alt+S|Toggle screen reader|Conmutar el lector de pantalla
medios/screensaver|Super+L|Lock screen|Bloquear la pantalla
ibus/hotkey|Super+;|Emoji shortcut keys for gtk_accelerator_parse|
ibus/unicode-hotkey|Ctrl+Shift+U|Unicode shortcut keys for gtk_accelerator_parse|"#;

const FIXED: &str = r#"medios/volume-up-static|Audio Raise Volume, Ctrl+Audio Raise Volume|Volume up|Subir el volumen
medios/volume-down-static|Audio Lower Volume, Ctrl+Audio Lower Volume|Volume down|Bajar el volumen
medios/volume-up-precise-static|Shift+Audio Raise Volume, Ctrl+Shift+Audio Raise Volume|Precise volume up|Subida precisa del volumen
medios/volume-down-precise-static|Shift+Audio Lower Volume, Ctrl+Shift+Audio Lower Volume|Precise volume down|Bajada precisa del volumen
medios/volume-mute-static|Audio Mute|Volume mute/unmute|Silenciar/activar volumen
medios/mic-mute-static|Audio Mic Mute|Microphone mute/unmute|Silenciar/Activar el micrófono
medios/play-static|Audio Play, Ctrl+Audio Play|Play (or play/pause)|Reproducir (o reproducir/pausar)
medios/pause-static|Audio Pause|Pause playback|Pausar la reproducción
medios/next-static|Audio Next, Ctrl+Audio Next|Next track|Pista siguiente
medios/previous-static|Audio Prev, Ctrl+Audio Prev|Previous track|Pista anterior
medios/keyboard-brightness-up-static|Kbd Brightness Up|Keyboard brightness up|Subir el brillo del teclado
medios/keyboard-brightness-down-static|Kbd Brightness Down|Keyboard brightness down|Bajar el brillo del teclado
medios/calculator-static|Calculator|Launch calculator|Lanzar la calculadora
medios/power-static|Power Off|Power button|Botón de encendido
medios/screensaver-static|Screen Saver|Lock screen|Bloquear la pantalla
medios/battery-status-static|Battery|Show battery status|Mostrar el estado de la batería
medios/control-center-static|Tools|Launch settings|Lanzar configuración
medios/eject-static|Eject|Eject|Expulsar
medios/email-static|Mail|Launch email client|Lanzar el cliente de correo-e
medios/hibernate-static|Suspend, Hibernate|Hibernate button|Botón de hibernación
medios/home-static|Explorer|Home folder|Carpeta personal
medios/keyboard-brightness-toggle-static|Kbd Light On Off|Keyboard brightness toggle|Conmutar el brillo del teclado
medios/media-static|Audio Media|Launch media player|Lanzar el reproductor multimedia
medios/playback-forward-static|Audio Forward|Skip forward in current track|Avanzar en la pista actual
medios/playback-random-static|Audio Random Play|Toggle random playback mode|Conmutar el modo de reproducción aleatoria
medios/playback-repeat-static|Audio Repeat|Toggle repeat playback mode|Conmutar el modo de repetición de la reproducción
medios/playback-rewind-static|Audio Rewind|Skip backward in current track|Retroceder en la pista actual
medios/rfkill-bluetooth-static|Bluetooth|Bluetooth RF kill|Apagar RF Bluetooth
medios/rfkill-static|WLAN, UWB, RFKill|RF kill|Apagar RF
medios/rotate-video-lock-static|Super+O, Rotation Lock Toggle|Toggle automatic screen orientation|Conmutar automáticamente la orientación de la pantalla
medios/search-static|Search|Search|Buscar
medios/stop-static|Audio Stop|Stop playback|Detener la reproducción
medios/suspend-static|Sleep|Suspend button|Botón de suspensión
medios/touchpad-off-static|Touchpad Off|Switch touchpad off|Desactivar el panel táctil
medios/touchpad-on-static|Touchpad On|Switch touchpad on|Activar el panel táctil
medios/touchpad-toggle-static|Touchpad Toggle, Super+Ctrl+Touchpad Toggle|Magnifier zoom out|Reducción de la magnificación
medios/volume-down-quiet-static|Alt+Audio Lower Volume, Ctrl+Alt+Audio Lower Volume|Quiet volume down|Bajar volumen silenciosamente
medios/volume-mute-quiet-static|Alt+Audio Mute|Quiet volume mute/unmute|Silenciar o no el volumen silenciosamente
medios/volume-up-quiet-static|Alt+Audio Raise Volume, Ctrl+Alt+Audio Raise Volume|Quiet volume up|Subir volumen silenciosamente
medios/www-static|WWW|Launch web browser|Lanzar navegador web"#;

fn rows(text: &str) -> Vec<Value> {
    text.lines()
        .map(|l| {
            let c: Vec<&str> = l.splitn(4, '|').collect();
            json!({"id": c[0], "keys": c[1], "command": c[2], "es": (!c[3].is_empty()).then_some(c[3]), "mode": "default"})
        })
        .collect()
}

/// The topic `shortcuts`.
pub fn shortcuts() -> Value {
    json!({
        "bindings": rows(BINDINGS),
        "fixed": rows(FIXED),
        "mouse": {"overlay-key": "Super", "edge-tiling": true, "mouse-button-modifier": "<Super>", "resize-with-right-button": true, "enable-hot-corners": true},
        "capture": null,
        "clash": null,
    })
}
