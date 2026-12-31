# nosbar: reescritura sin eww

Objetivo: reemplazar **eww + bar-daemon** por un solo binario Rust (`nosbar`) que dibuja
la barra y todas las ventanas directamente sobre X11 o Wayland (en GNOME, con la extensión: `docs/GNOME.md`; en Hyprland, `docs/HYPRLAND.md`),
con el mismo look que el SCSS de Aylur.
La prioridad es rendimiento en una VM de VirtualBox sin aceleración 3D: poca RAM, CPU en
reposo casi cero, sin GTK, sin procesos auxiliares, sin JSON entre procesos para la UI.

## Stack

| Pieza | Crate | Por qué |
|---|---|---|
| Conexión X11, ventanas, eventos, EWMH, MIT-SHM | `x11rb` (RustConnection) | Rust puro, ya se usa en bar-daemon |
| Raster | `tiny-skia` | CPU, rápido, antialiasing, rounded rects |
| Texto | `cosmic-text` | shaping, fallback de fuentes (Nerd Fonts) |
| SVG (iconos de apps) | `resvg` / `usvg` | |
| Imágenes (wallpapers, carátulas, iconos PNG) | `image` (jpeg, png) | |
| Teclado (input de texto en launcher/clipboard) | `xkbcommon` (feature `x11`) | keysyms → texto |

Nada de gtk, glib, cairo, winit ni wgpu.

## Layout del crate

```
shell/
  src/main.rs         CLI: `nosbar` (daemon) | `nosbar <comando ...>` (cliente IPC)
  src/bus.rs          servicios → UI (reemplaza hub.rs). CONTRATO.
  src/ipc.rs          socket unix: mismos comandos que bar-daemon (sin `listen`)
  src/lock/           `nosbar lock`: lockscreen en su propio proceso (X, PAM, fondo).
  src/services/       módulos portados de bar-daemon/src (sys, i3, pulse, pulse_ffi,
                      notifications, media, apps, clipboard, display, keyboard,
                      wallpaper, util). eww.rs desaparece. Nuevo: screenshot/
                      (capturas: overlay, edición, dueño del portapapeles).
  src/ui/
    element.rs        API declarativa (Element, Style, builders). CONTRATO.
    mod.rs            trait App, WindowSpec, Effect, run(). CONTRATO.
    (resto)           motor: x11 backend, layout, paint, texto, imágenes, input. Libre.
  src/views/          barra (vbar/hbar), popups y ventanas. Construyen Elements.
  src/theme.rs        paleta en ejecución y medidas constantes del SCSS de Aylur.
```

## Modelo

Estilo Elm, un solo hilo de UI:

1. Los servicios corren en sus hilos (igual que en bar-daemon) y llaman
   `bus::publish(topic, &serde_json::Value)`. Mismos topics y mismo JSON que hoy, así que el
   port de servicios es casi copiar y pegar.
2. `bus` deduplica, guarda el último valor y despierta el loop de la UI (eventfd/pipe).
3. El loop llama `App::on_topic`, luego `App::view(window)` para cada ventana abierta cuyo
   contenido pudo cambiar, hace layout + paint con tiny-skia y sube el buffer con
   MIT-SHM `PutImage` (fallback a `PutImage` normal).
4. Clicks/scroll/teclas producen `Msg` del App → `App::update` → `Vec<Effect>`.
5. Los comandos IPC (`nosbar toggle calendar`, binds de i3) llegan por `bus` como
   `Inbound::Command` y el App los convierte en `Msg`.

Reglas de rendimiento:
- Cero polling en la UI. El loop duerme en `poll()` sobre el fd de X11 y el fd del bus.
  Único timer permitido: animaciones activas y el cursor del input.
- Redibujar solo ventanas abiertas y solo si su `view` cambió (comparar el árbol con el
  anterior o un hash), y subir solo el rectángulo dañado cuando sea práctico.
- Caches: glifos/layout de texto, imágenes decodificadas y escaladas por (ruta, tamaño),
  SVG rasterizado por (ruta, tamaño).
- Ventanas cerradas = destruidas (no unmapped con buffers vivos), salvo la barra.
- Release con `opt-level = 3`, `lto = "fat"`, `codegen-units = 1`, `panic = "abort"`.

## Procesos hijos

La barra bloquea SIGINT/SIGTERM/SIGHUP en todos sus hilos (`services/shutdown.rs`) y, si arranca
en background, trae SIGINT/SIGQUIT ignorados. Exec conserva las dos cosas y std solo regresa
SIGPIPE, así que todo hijo (apps del launcher, `Effect::Spawn`, nmcli, pactl, xrandr, el hook
`on-theme`, gpu-screen-recorder, `screenshot edit`...) sale de `services::util::command(program)`
en lugar de `Command::new`: un `pre_exec` deja la máscara vacía y las señales 1–31 en SIG_DFL.
`util::spawn`/`spawn_with_stdin`/`run` ya lo usan. El test `every_child_goes_through_command`
falla si queda un `Command::new` en `src/` fuera de `util.rs`. `Effect::Spawn` usa `util::spawn`
con `sh -c` y no un `&`, porque sh arranca esos jobs con SIGINT/SIGQUIT ignorados.

## Ventanas (equivalencias con eww/yuck/windows.yuck)

| Nombre | Tipo X11 | Notas |
|---|---|---|
| `bar_left` / `bar_top` / `bar_right` / `bar_bottom` | dock, override-redirect | solo en el monitor principal; i3 deja el hueco con gaps por workspace (ver Pantallas) |
| `calendar`, `media`, `quicksettings`, `display`, `keyboard` | override-redirect, ventana recortada al panel + InputOnly exterior | click fuera = cerrar; el panel se pega al lado de la barra |
| `notifications_popup`, `osd`, `lock_osd` | override-redirect, sin input en la zona transparente | |
| `powermenu`, `app_launcher`, `clipboard`, `wallpapers`, `rog` | managed, `_NET_WM_WINDOW_TYPE_DIALOG`, recortado al panel, con foco de teclado | i3/config ya los flota sin borde; `wallpapers` se pega a la barra y se cierra con click fuera |

Transparencia: mantengo ARGB32 y colormap propio. Detecto el compositor por `_NET_WM_CM_S<screen>`
y sigo cambios con XFixes, sin sondeo. Sin compositor recorto cada panel con SHAPE
(alfa 255, sin márgenes translúcidos); el raster es idéntico con y sin compositor,
incluidas sombras inset, de texto y de hijos sobre el panel opaco. Las esquinas
antialias requieren mezcla y quedan fuera de SHAPE.
En VM quito picom: Xorg pasa de ~318 ms a ~3 ms por apertura/cierre de popup.

## Motor (`src/ui/`)

`layout.rs` (medir + colocar), `paint.rs` (tiny-skia), `text.rs` (cosmic-text, caché de
shaping y de pixmaps por color), `images.rs` (imágenes/SVG/iconos por ruta+tamaño), `icons.rs` (los iconos
propios, como glifos), `style.rs`
(hover/pressed + herencia de texto), `hash.rs` (huella del frame), `keys.rs` (xkbcommon),
`x11.rs` (ventanas, eventos, subida). `src/lib.rs` expone `bus` y `ui` para los ejemplos;
`main.rs` los importa en la raíz, así que `crate::ui` sigue funcionando en el binario.

Semántica de tamaños (como GTK3 + eww):
- `margin` fuera del borde; `padding` y `border_width` dentro.
- `min_width`/`min_height` son de la caja de contenido (CSS de GTK); `width`/`height`
  (`:width` de eww) y `max_*` son de la caja con borde.
- `Align::Fill` (default de las cajas) estira aunque haya `width`; para un tamaño fijo usar
  `Start`/`Center`/`End`. Solo `max_*` limita un `Fill`.
- Un `Box` no estira a sus hijos en el eje principal salvo `expand` (un `button` de GTK es un
  bin: si se imita con `row(vec![hijo])`, poner `hijo.expand(true)`).
- Hover/pressed: solo pisan los campos `Some`/no-default; `opacity` solo si no es 1.0 ni 0.0.
  `:hover` aplica al elemento bajo el puntero y a sus ancestros.
- `content_rects` (elementos con fondo, sombra exterior, handler o que no son contenedores)
  define la región de entrada de los overlays `click_through` y qué cuenta como "afuera".

Rendimiento: cada ventana conserva el árbol, layout, huellas por elemento y canvas RGBA/BGRA.
El diff invalida los subárboles con estilo/geometría cambiados, incluyendo su área anterior;
une rectángulos cercanos y vuelve al frame completo si superan el 40% del viewport o 16 regiones.
La pintura conserva el origen de rasterización y recorta escrituras con una máscara reutilizable;
los blits enteros usan límites de rectángulo y no una máscara de cobertura. Cada región se sube
por separado con MIT-SHM, o PutImage con un buffer de empaquetado reutilizable (`NOSBAR_NO_SHM=1`).
Expose sólo repite los píxeles ya guardados. Las fuentes, sombras expandidas (LRU de 8 MiB),
geometría vectorial (512 entradas), rasters de texto e imágenes y capas temporales tienen caché.
El blink reutiliza el layout si no hay otro cambio pendiente.

Los popups se disponen en las coordenadas originales del monitor, pero la ventana y los buffers
sólo abarcan la tinta del panel, con sus sombras. Eventos y regiones Shape se trasladan al mismo
espacio de layout. Una ventana InputOnly cubre el monitor detrás del panel para cerrar por clic
exterior. Los overlays toman el teclado mientras están abiertos para Escape; los diálogos
siguen administrados y enfocados por i3. Tras MapNotify se restaura su posición para convivir
con la regla heredada `move position 0 0`. El oscurecimiento del powermenu usa una ventana de
color uniforme con `background_pixel`, sin canvas ni segmento SHM de tamaño monitor.

Diagnóstico: `NOSBAR_RENDER_TIMINGS=1` imprime tiempos de view/hash, layout/damage, pintura,
subida y área dañada; en las transiciones, cada paso de 0.2 ms o más (líneas `step`: input,
topics, view, layout, fotos, present y cuando el sistema despierta tarde al loop), con el reloj
de `NOSBAR_FRAMETIMES`. `tools/transition_timeline.py` junta los dos alrededor de una
transición de `transition_bench.py`. `tools/bench_round2.py` mide el daemon bajo Xvfb 2560×1600 a 1.6×;
`NOSBAR_BENCH_CHECKS=1` añade capturas, foco, Escape y clic exterior en ambas posiciones.
`round2_parity` genera fixtures de todos los paneles a 1× y 1.6×; el test `ui::damage`
compara transiciones parciales y ventanas recortadas con repintados completos.

## Transiciones (`ui/transition.rs`)

Más o menos como la View Transitions API. La app pide una transición para el próximo cambio de una
ventana y el motor anima entre la foto vieja y la nueva. La vista no lleva estado de animación.

```rust
// Antes (o junto con) el cambio de estado que mueve la vista:
fx.push(Effect::Transition {
    window: "quicksettings".into(),
    transition: Transition::slide(Side::Right).on("qs-page").stagger(25),
});

// En la vista, los elementos con nombre:
ui::column(paginas).transition("qs-page");           // el grupo que se desliza
fila.transition(format!("wifi-{ssid}"));             // FLIP + crossfade entre fotos
```

- `Transition::fade()`: crossfade (plus-lighter) de toda la vista. Sin compositor, X no muestra
  alpha parcial, así que el fade se ve como un corte en el último frame.
- `Transition::slide(Side)`: la vista nueva entra desde ese lado y la vieja sale por el otro.
  Con `.on(nombre)` se mueve solo ese elemento (las páginas); el resto se queda o hace crossfade.
- `Transition::nudge(Side, px)`: abrir/cerrar un popup. Se desplaza `px` y hace fade, o, sin
  compositor, se desliza desde el borde de la barra.
- `.stagger(ms)`: las filas con nombre que entran aparecen escalonadas (máximo 8 pasos).
  `.ms(ms)` cambia la duración (200 ms por default; ease-out cúbica).
- `.resize(nombre)`: ese elemento con nombre (una caja con fondo, sombra y esquinas) cambia de
  tamaño como nine-slice en vez de escalar la foto: las esquinas se quedan y el centro se estira.
  Sirve para el panel que crece o se encoge mientras su contenido se desliza (el menú de la
  bandeja, la barra de captura). Una caja más angosta que sus dos esquinas (una pill) crece
  desde su columna de en medio.
- Elementos con el mismo nombre en las dos fotos hacen FLIP (rect interpolado) + crossfade. Los
  que solo existen de un lado hacen fade y siguen el movimiento de su grupo.
- Un elemento con nombre que entra o sale del viewport de su scroll (sigue en el árbol, pero
  recortado) se desliza hasta su lugar en vez de aparecer o desaparecer de golpe.
- `.unclipped()` en un nudge de abrir/cerrar: la ventana viaja con el contenido en vez de
  recortarlo en su borde (un diálogo en medio de la pantalla, no uno que sale de la barra).
- Los que salen conservan su lugar en el orden viejo: se pintan justo encima del elemento que
  estaba antes que ellos y se queda (un botón que sale se ve sobre la barra que lo contenía).
- La ventana cubre la unión del rect viejo y el nuevo durante la transición (el tamaño se
  interpola) y la entrada ya le pega al layout nuevo. Cerrar una ventana con transición pendiente
  la libera (sin input, se desmapea al final); reabrirla a medias la recupera y al desmaparla
  recupera su input shape para cuando se reuse.
- Un cambio a media transición arranca desde el frame que se está viendo, sin saltos. Los
  elementos con nombre siguen desde el rect, la foto y la opacidad que tienen en ese momento
  (`Anim::freeze`, abajo): con tres cambios de workspace seguidos el indicador sigue
  deslizándose en vez de reiniciar, y dos cambios de página seguidos en Ajustes no hacen
  parpadear el sidebar (lo que iba entrando con la página queda dentro de su foto, encima).
- Los elementos con nombre que cambian de lugar se pintan encima de los que se quedan (el
  indicador del workspace pasa por encima de los demás botones).
- `App::animating(window)`: la vista cambia sola con `transition::now()` (el spinner de escaneo).
  Mientras regrese `true` el motor pide `view` en cada frame. Lo normal es que regrese `false`.
- Ajustes → Animaciones: apagadas = `Motion::Off` (el efecto se ignora y el cambio es
  instantáneo); movimiento reducido o batería baja = `Motion::Reduced` (todo es fade y nada
  se mueve). `views::set_motion` lo actualiza al cambiar ajustes o batería.
- Solo aplica a popups y overlays. Las ventanas `Normal` (el editor) ignoran el efecto.
- `ui::tween::value("<ventana>/<id>", objetivo, ms)`: un número que se desliza hacia su
  objetivo (sliders, medidores). La primera vez salta; con animaciones apagadas o reducidas
  también. `ui::tween::touch(id)` lo deja seguir al puntero sin glide mientras se arrastra.
  `ui::tween::moving(ventana)` entra en `App::animating`, así que solo hay frames mientras algo
  se desliza.

Costo: sin transición no hay ticks. `FrameClock` (60 fps, `NOSBAR_FPS` entre 30 y 240) solo
agenda un frame mientras algo se mueve. Las fotos son una capa raíz + una por elemento con nombre.
La composición copia en vez de mezclar cuando puede, hace crossfade solo en la región de la raíz
que cambió (en una pasada, sin buffer intermedio) y reutiliza el buffer del frame. Cada frame se
sube como un solo rect (el bbox): picom xrender con `use-damage` dejaba parches viejos con muchos
rects chicos.

Los frames salen al paso del reloj aunque la vista cambie a media transición (hover, el cursor,
texto que se escribe, una lista que llega). En el turno de un frame, `present_due` saca primero
los frames que tocan en todas las ventanas (también las que se cierran), con lo que cada
transición ya tiene; después va lo demás: el cambio de una vista (vuelve a tomar layout y fotos,
~7 ms en Ajustes), una transición que empieza o termina (se pinta desde cero) y una ventana que
se va. El cambio se ve en el siguiente frame, no en uno extra fuera del reloj, y si llega entre
frames y no alcanza a estar antes del siguiente (según lo que costó el último, `Win::rebuild`),
espera a que salga. Una transición nueva (un clic a otra página) no espera: su primer frame sale
en cuanto está. El cursor de texto no parpadea mientras su ventana anima. Antes, un parpadeo o un
hover justo antes de un frame lo atrasaba 4-8 ms (el cambio de página interrumpido de Ajustes
llegaba a 22-25 ms) y el final de la transición de una ventana atrasaba el frame de otra.

Las fotos sin escalar se mezclan (source-over, crossfade plus-lighter, fade) con loops propios,
dos canales por multiplicación y por renglón, sin buffer intermedio. tiny-skia manda cualquier
patrón a su pipeline de floats aunque no escale: en Ajustes (1472×1024 a 1.6) eran 30-90 ms por
frame y quedaron en ~5 ms. Por eso lo que no escala se mueve en pixeles enteros, y un FLIP cuyo
ancho cambia menos de 2 px no escala la foto.

Primer consumidor: quick settings y el menú de Wi-Fi (`views::QsShape`). Abrir/cerrar hace nudge
desde la barra, controles ↔ lista hace slide de `qs-page`, las filas entran escalonadas, la fila de
contraseña se abre con fade y la lista que llega del escaneo hace fade. picom no anima
`quicksettings` (regla en `profiles/laptop/picom.conf` y en `REDUCED_MOTION`) para no duplicar.

Los demás popups (`views/popup_motion.rs`) comparan una forma chica de cada ventana después de
cada cambio y piden la transición:
- Calendario, media y la bandeja salen de la barra (nudge 24) y regresan a ella; el menú de
  apagado y ROG suben 16 px en su lugar. Cerrar dura 160 ms.
- Calendario: los días (`cal-days`) se deslizan por mes (derecha/izquierda) o por año
  (abajo/arriba). Las pills del sistema hacen glide de su nivel.
- Media: canción nueva = la info (`media-info-<player>`) entra de la derecha, o de la izquierda
  si fue «anterior»; la portada hace crossfade. El volumen hace glide.
- Quick settings fuera de la lista de Wi-Fi: los tiles hacen crossfade (las notificaciones
  `qs-note-<id>`, `qs-group-<id>` se recorren con FLIP); los sliders hacen glide. Si solo cambió la
  lista de notificaciones, la transición es la de `osd_motion::bell_list` (abajo).
- Menú de apagado: la confirmación (`power-page`) entra como página y el panel no cambia de
  tamaño. Menú de la bandeja: los submenús son páginas (`tray-menu-page`) y el panel hace
  `resize`. ROG: crossfade de sus cambios y glide de sus sliders.
- picom tampoco anima estas ventanas (misma regla de arriba).

La barra, la bandeja y Ajustes (`views/bar_motion.rs`) hacen lo mismo con `Shapes`:
- Barra: cualquier cambio visible (workspaces, indicadores, bandeja, media, modo, grabación,
  módulos de Ajustes) es un fade donde cada parte tiene nombre: el indicador del workspace activo
  (`ws-active`) se desliza al nuevo, los workspaces que aparecen o se van (`ws-<id>`) hacen fade,
  los indicadores (`ind-*`) hacen crossfade y lo de abajo se recorre con FLIP cuando entra o
  sale la media. El reloj, el tiempo de grabación y las tasas de red no cuentan (cambian solos).
  Otra posición o tamaño es otra ventana: sin transición. El chevron de la bandeja cambia sin
  fade al abrirla (el popup se crea en esos mismos frames).
- Bandeja (`systray`): sale de la barra (nudge 16) y regresa; los íconos que entran o salen
  (`tray-item-<id>`) hacen fade, los demás se recorren y el panel (`systray-panel`) hace `resize`.
- Ajustes (`settings`): abre con nudge 16 desde abajo y las filas escalonadas; cambiar de página
  desliza `settings-page` 40 px desde abajo si la nueva está más abajo en la lista y desde arriba
  si está más arriba; el resaltado del sidebar (`settings-nav-hl`) se desliza al nuevo; buscar es
  un fade donde las filas (`settings-row-<id>`) que siguen se recorren y las demás entran o salen.
- picom no anima `settings` ni `systray` (regla en `profiles/laptop/picom.conf` y en
  `REDUCED_MOTION`). La barra es dock: picom nunca la animó.
- El lockscreen no usa el motor (proceso aparte, ver Lockscreen) y se queda sin animar.

OSD y notificaciones (`views/osd_motion.rs` decide la transición de cada cambio):
- `osd`: entra 16 px desde su borde (volumen y brillo por la derecha, el perfil por abajo) y
  sale al revés. El nivel hace glide (`ui::tween`, llave `osd/level`; al abrir o cambiar de
  tipo se olvida y sale tal cual). Cambiar entre volumen y brillo, o silenciar, hace fade.
- `lock_osd`: sube 16 px, al cerrar se hunde y cambiar Bloq Mayús hace fade.
- Toasts (`note-<id>`): salen de la barra y regresan a ella al descartarlos; los de abajo se
  recorren con FLIP.
- La lista de la campana (el scroll `qs-notes`, desde `QsShape` cuando solo cambian las
  notificaciones): las tarjetas nuevas entran desde la izquierda escalonadas, descartar una se va
  a la derecha con fade + FLIP del resto y «Borrar» las saca en turno; «Nada por aquí»
  (`qs-empty`) entra al final.
- En `views/osd.rs` cada osd va dentro de una caja transparente que llega al borde de la
  pantalla: así la ventana incluye ese margen y el movimiento no se corta en el aire.
- picom no anima `osd`, `lock_osd` ni `notifications_popup` (mismas reglas que quicksettings).

Agregados al motor para eso:
- `.stagger_out(ms)`: los elementos con nombre que salen se van en turno, `ms` aparte, y los
  que entran esperan a que el último vaya a la mitad.
- Interrumpir congela lo que se ve (`Anim::freeze`): los elementos con nombre siguen desde
  donde están y la raíz hace fade en su lugar. Reabrir una ventana mientras cierra corre la
  apertura desde el punto que coincide con lo que se ve (`Anim::reverse`), sin doble imagen.
- Una pila de tarjetas sin panel (raíz transparente) no se recorta al tamaño interpolado.
- Sin compositor, un elemento con nombre sin nada opaco debajo (un toast) se mueve entero en vez
  de desaparecer de golpe; con compositor hace fade.
- Las animaciones de vista (`App::animating`, los glides de `ui::tween`) salen en
  `NOSBAR_FRAMETIMES` como transición `view` (si a la vez corre una transición, el frame
  lo cuenta ella).
- Un elemento con nombre que no pinta nada (el scroll de la lista) no guarda foto, y un
  crossfade ya resuelto es un solo draw: la lista bajó de ~12 a ~6 ms por frame.

Herramientas (`views/tools_motion.rs`, como `QsShape`): launcher, portapapeles, wallpapers,
pantalla, teclado y la barra de captura. Los diálogos del centro suben 16 px al abrir y bajan al
cerrar (`.unclipped()`); los demás salen de la barra y la de captura baja del borde de arriba.
Lo que llega mientras abren (la lista, las miniaturas) se va con la apertura en vez de cortarla.
Filtrar, borrar o fijar mueve las filas (FLIP) y las nuevas entran escalonadas. La selección del
teclado y lo activo (modo de pantalla, layout, wallpaper, foto/video) son cajas aparte, detrás de
las filas o encima del grid, que se deslizan de una fila a otra. Las listas también ponen la fila
de arriba del viewport (margen negativo de una fila), así que al hacer scroll las filas se
deslizan. La barra de captura hace `resize` cuando video agrega el audio. picom no anima esas
ventanas (misma regla y `REDUCED_MOTION`).

Medición:
- `NOSBAR_FRAMETIMES=<archivo>` agrega una línea JSON por evento (`start`, `frame`, `end`)
  con ventana, transición, tiempo, progreso, µs de pintura y subida y tamaño. Sin la variable no
  se abre nada. Mientras algo se mueve, `late` dice cuándo el sistema despertó tarde al loop
  (más de 1 ms después de lo pedido): ese frame llegó tarde sin trabajo de la barra.
- `NOSBAR_KEYS=<dir>` escribe `<dir>/<ventana>.json` con el rect en pantalla de cada `key`
  después de pintar (para que los scripts den clic sin coordenadas fijas).
- `tools/transition_bench.py` levanta su propia sesión (Xvfb, dbus privado, i3, `nmcli`/`iw`
  falsos de `tools/fake_nmcli.py`, `brightnessctl` de `tools/fake_brightnessctl.py`, settings
  copiados), corre el escenario (`--scenario wifi|osd|notes`; `notes` usa `notify-send` en el
  dbus de la sesión) y reporta por
  transición: duración real vs esperada, frames, intervalo máximo y p95, frames tirados y CPU
  durante la transición, y `late_wake_ms` (lo más tarde que el sistema despertó a la barra en
  ella). También reporta la CPU en idle y si hubo frames en idle. Sale ≠ 0 si un
  p95 pasa de 20 ms, si algún frame pasa de 50 ms, si hubo frames en idle o si la CPU en idle
  supera la de `--baseline` (más `--idle-tolerance`); una falla de p95 dice si en esa transición
  el sistema despertó tarde a la barra.
- Pasos de un escenario: `click`, `key`, `type`, `cmd` (comando IPC a la barra), `spawn`
  (`tools/<script>` mientras dure la sesión, o un comando con nombre), `signal` y `stop` (a un
  `spawn` con nombre), `sh` (un comando en la sesión, p. ej. `notify-send` o `i3-msg`) y
  `settle` (espera y luego hasta que no haya frames un rato: en `wifi`, `services/sys.rs` guarda
  la respuesta de `iw` 10 s y la señal vuelve al indicador hasta 12 s después de prender el
  radio, un cambio real; el idle se mide después). El
  escenario `popups` usa `tools/fake_mpris.py` (reproductor MPRIS con portadas) y
  `tools/fake_tray.py` (ícono SNI con dbusmenu y submenú) en el bus privado. `bar` y `settings`
  usan `tools/fake_bar_services.py` (íconos de bandeja que entran con SIGUSR1 y salen con
  SIGUSR2, y un reproductor que cambia play/pausa con SIGUSR1); `bar-off` y `settings-off` son
  los mismos con las animaciones apagadas.

```sh
cd shell
systemd-run --user --scope -q -p MemoryMax=1500M -p CPUQuota=200% \
  python3 tools/transition_bench.py --display 97 --theme dark \
    --baseline /ruta/a/nosbar-de-main --runtime-link /tmp/xs97 --out /tmp/bench
# --picom: compositor xrender en la sesión (fades reales); --picom-config <archivo>
# --record video.mp4: graba bar + panel en H.264 (los números grabando no sirven para comparar)
#   --record-size WxH y --record-origin X,Y: solo esa región (p. ej. el panel de Ajustes)
# --warm-thumbnails: copia las miniaturas de wallpapers del cache real; sin ellas abrir Ajustes
#   decodifica todos los wallpapers otra vez (~1.5 s de CPU en dos hilos, también en main)
```

## Capturas (`services/screenshot/`)

`nosbar screenshot region|full` reemplaza a `i3/scripts/take_edit_copy.sh` (maim, slop,
ImageMagick, xclip y notify-send) sin procesos auxiliares. Mismo resultado: la original en
`~/Pictures/Screenshots/originals/Screenshot_<fecha>.png` (`_2`, `_3`... si ya hay una de ese
segundo) y la editada (marco #292929, esquinas,
sombra, píldora con el icono U+F446 y el nombre en Hack Nerd Font; `WATERMARK_TEXT` cambia el
nombre) en `~/Pictures/Screenshots/`, copiada al CLIPBOARD y con la notificación «Captura
copiada» (miniatura, Abrir/Carpeta).

Ajustes → Otros cambia la marca de agua, la carpeta y el formato del nombre (strftime;
`/` y caracteres de control se vuelven `-`, sin puntos al inicio; uno inválido usa el default).
`originals/` sigue dentro de la carpeta elegida y el sufijo `_2`, `_3` también. La marca sale de
`--watermark`/`WATERMARK_TEXT`, si no de Ajustes y si no es el nombre del usuario. Con los defaults el archivo
y los píxeles son los mismos de siempre.

- `capture.rs`: `GetImage` del root completo (pantalla congelada) y el monitor bajo el puntero
  (RandR) para `full`.
- `overlay.rs`: ventana override-redirect del tamaño del root con la imagen congelada; velo
  negro 45% fuera de la selección, píxeles reales dentro y borde blanco de ~1.5 px; píldora
  `W × H` (vista de `ui`, `render_pixmap_scaled`) junto al puntero. Sólo se compone y sube el
  área que cambia (MIT-SHM). Soltar = capturar; Escape, clic derecho o un clic sin arrastrar
  (< 4 px) cancela. En el daemon, antes de agarrar teclado y puntero le pide a la UI
  `close-all` (por `bus::command`, sin bloquearla): un popup o diálogo abierto tiene el grab
  del teclado y sin esto Escape no llegaba. La pantalla ya se capturó, así que se ven en la
  imagen congelada. Igual con o sin compositor; picom tiene una regla para su clase
  `nosbar-screenshot` (sin sombra/fade/animación).
- `edit.rs`: el marco en Rust puro (buffers RGB, texto con cosmic-text), con las mismas medidas y escalado
  `k` del script y sus rarezas de ImageMagick (`label:`, `-shadow`, `roundrectangle`). El test
  `compose_matches_the_imagemagick_golden` lo compara con la salida del script viejo.
- `owner.rs`: dueño del CLIPBOARD (`TARGETS`, `TIMESTAMP`, `image/png`, INCR en trozos de
  256 KiB) en su propio hilo y conexión X. Ese hilo también toma la selección, con un timestamp
  real del servidor (append de 0 bytes a una propiedad propia, como dice ICCCM; es lo que
  regresa `TIMESTAMP`), e ignora un `SelectionClear` con número de secuencia anterior a su
  `SetSelectionOwner`: uno viejo en cola ya no borra el PNG recién puesto. El historial (`clipboard.rs`) lo ve como cualquier
  otro dueño vía XFixes y guarda la imagen; están en hilos distintos, nadie espera a nadie.
- Flujo: el cliente manda el comando por el socket; el daemon lo corre en su hilo
  `screenshot` (nunca el de la UI) y responde cuando terminó o se canceló. Sin daemon, el
  cliente hace todo y deja un hijo `nosbar screenshot --serve-clipboard <png>` sirviendo
  el portapapeles hasta que otro copie algo; la notificación va por D-Bus a quien la atienda
  (sin botones).
- Notificación interna: `notifications::post_local` marca `local:true`; sólo esas pueden
  llevar acciones `xdg-open:<ruta>`, que se abren con xdg-open al hacer clic.

### Barra de captura (`snip.rs`, `views/snip.rs`)

`nosbar screenshot bar` (Super+Shift+S) corre una sesión en el hilo `screenshot`: captura la
raíz, lee las ventanas visibles del árbol de i3 (`windows.rs`: el workspace que muestra cada salida,
la pestaña abierta, flotantes encima y fullscreen primero) y los monitores (RandR), mapea el overlay
y luego pide a la UI `snip-open`, así el popup `snip` (overlay `click_through`, en el monitor del
puntero) queda arriba del overlay. El overlay sólo agarra el teclado (Escape, y Super+Shift+S, que
con el teclado agarrado i3 ya no ve): los clics sobre la barra llegan a la UI y los de fuera al
overlay. La UI empuja foto/video, modo y audio con
`snip::configure`/`fire`/`cancel`, que despiertan el `poll` de la sesión por un pipe. `Picker` es la
lógica sin X (rectángulo, ventana bajo el puntero, monitor, lazo); `lasso.rs` hace la máscara con
tiny-skia (nonzero, antialias) y el PNG RGBA. Al terminar la sesión manda `snip-close`; si algo más
cierra el popup (otro popup, `close-all`), `check_closed` cancela la sesión.

- Foto: `Screenshot_<fecha>.png` en la carpeta de capturas, sin marco, y `current_exe() screenshot
  edit <png>` aparte. Si no arranca o sale con error en menos de 3 s, se copia (dueño del
  CLIPBOARD) y se notifica.
- Video (`record.rs`): `gpu-screen-recorder -w region` sobre la selección recortada al monitor que
  más cubre y con lados pares, mp4/h264/aac, `-a default_output|default_input` en una sola pista
  según la bocina y el micrófono. Lo lanza y vigila el hilo `recorder` (PR_SET_PDEATHSIG = SIGINT:
  si la barra muere el video se cierra bien), que publica `recording` `{active, elapsed}` cada
  segundo; `screenshot record stop` (clic en la pastilla roja o Super+Shift+S) manda SIGINT y espera
  el archivo. Como todo hijo, sale de `util::command`, así que SIGINT no le llega bloqueado ni
  ignorado (ver «Procesos hijos»); si no, nunca pararía. gsr codifica en la GPU del monitor capturado (una AMD integrada, por VAAPI).

## Lockscreen (`lock/`)

`nosbar lock` es su propio proceso (el mismo binario, no el daemon; en `ps` se llama
`nosbar-lock`). Lo lanza `profiles/laptop/bin/lock`, que usan Super+L, xss-lock y el bloqueo por
inactividad de la barra. Sale con 0 sólo al desbloquear; con cualquier otra cosa (no pudo agarrar
teclado o puntero, error de X, panic, señal) el script corre `i3lock -n -e -f -c 171717`, así que
la sesión nunca se queda abierta; si i3lock tampoco puede (sale con 1 si no agarra el teclado)
el script lo reintenta ~10 s. Si se cae hay un hueco de ~100 ms hasta que i3lock tapa la
pantalla. El único otro 0 es «ya hay un lock»: un flock en `$XDG_RUNTIME_DIR`, que tiene que ser
del usuario y sin escritura para otros (si no, error e i3lock; nunca `/tmp`). Sólo el proceso que
bloquea se llama `nosbar-lock`. `--render-preview OUT.png` dibuja la pantalla en un PNG sin tocar
el display.

- `x.rs`: ventana override-redirect del tamaño del root (clase `nosbar-lock`, picom le
  quita sombra, blur, fade y transparencia), primero de color sólido y luego con el fondo. Antes
  de agarrar teclado y puntero manda `close-all` a la barra; reintenta 3 s y si no puede sale con
  error. Se vuelve a subir con VisibilityNotify y cuando otra ventana se mapea o se apila, se
  vuelve a mapear si alguien la quita. Si la raíz crece (un monitor nuevo) o alguien la mueve o la
  achica, vuelve a tapar toda la raíz al momento; el layout y el fondo se rehacen 250 ms después.
  Si alguien la destruye o le cambia el padre sale con error (i3lock). Las teclas pasan
  por xkbcommon con el grupo del evento; Super+Space cambia de layout (bajo el grab i3 no lo ve)
  y las otras opciones de `keyboard.switch` son de XKB y funcionan solas. Las teclas XF86 se
  ignoran salvo las de medios (reproductor en el proceso, volumen por IPC). La UI (reloj, fecha,
  avatar, campo, estado, medios) va en el monitor bajo el puntero; los demás sólo el fondo. Sólo
  se redibuja el bloque que cambió.
- `pam.rs`: libpam con dlopen, servicio `i3lock` (el mismo de i3lock y su faillock). Autentica en
  un hilo aparte; la UI nunca espera. Los mensajes de PAM (p. ej. «account locked» de faillock)
  salen bajo el campo. Sin `pam_acct_mgmt`, como i3lock: `/etc/pam.d/i3lock` sólo tiene `auth` y
  su `account` cae en `other` (pam_deny), o sea que nunca desbloquearía.
- `state.rs`: la contraseña en un buffer fijo con mlock (sin munlock: la página la comparten otros
  buffers) que se borra (escrituras volátiles) al mandarla, al limpiar y al salir; nunca se loguea.
  El proceso no es dumpable (sin core dumps ni ptrace). Desde el tercer fallo espera 1, 2, 4… s
  (máx. 60) con cuenta regresiva; el campo tiembla, se pone rojo y se limpia.
- `background.rs`: el wallpaper (`~/.config/wallpaper`), nunca una captura: miniatura de 480 px
  con blur, oscurecida (o aclarada en tema claro) según su brillo y con viñeta, en caché en
  `~/.cache/bar-daemon/lock/`. Se arma en un hilo.
- xss-lock `--transfer-sleep-lock`: logind no suspende hasta que se cierra el fd del sleep lock.
  El script se lo queda hasta que el lockscreen avisa por un fifo (`--ready-fd`) que ya tapó la
  pantalla y tiene el grab; si sale antes, lo hereda i3lock. Así se suspende con la pantalla
  tapada y sin esperar los 5 s de `InhibitDelayMaxSec`.
- Pendiente: no bloquea el cambio de VT (Ctrl+Alt+F*); Ctrl+Alt+Backspace (si está
  `terminate:ctrl_alt_bksp` en `/etc/X11/xorg.conf.d/00-keyboard.conf`) mata X y con eso la sesión.
  No expone nada (GDM vuelve al greeter, como el botón de encendido) y i3lock tampoco lo quita;
  quitarlo es decisión del usuario (borrar la opción o `Option "DontZap" "true"`). Contra otra app
  del mismo usuario ningún lock de X11 aguanta: puede matar el lock y cada i3lock, o leer las
  teclas con XInput2. Una notificación de la barra puede asomarse un frame antes de que el
  lockscreen se vuelva a subir.

## Referencia visual

El look a igualar era el de la barra de eww. El SCSS de Aylur (`eww/scss/`) era la
fuente de verdad para colores, radios, paddings y tamaños de fuente; ya está traducido en
`src/theme.rs` y no está en el repo, igual que el yuck y `bar-daemon/`. En `shell/reference/topics/`
hay un valor de ejemplo de cada topic, que usan los ejemplos y las pruebas.

## HiDPI (X11)

Al arrancar se resuelve una sola escala global: `NOSBAR_SCALE` si existe,
si no `Xft.dpi` de `RESOURCE_MANAGER` en la raíz X11 dividido entre 96, y por
último 1.0. Se limita a [1, 4]; valores inválidos/no finitos usan 1.0.
Por ejemplo, `NOSBAR_SCALE=1.6 nosbar`; con `Xft.dpi: 154` se obtiene
154/96 automáticamente. Cambios posteriores de DPI requieren reiniciar.

Las vistas y `WindowSpec` conservan unidades lógicas. `ui/scale.rs` convierte
cada árbol nuevo (incluidos hover/pressed) a píxeles físicos antes del layout,
redondeando las longitudes después de multiplicar. A 1.0 la conversión es una
identidad para conservar también el tratamiento CSS anterior de fracciones.
El contexto escala la fuente heredada, tamaños intrínsecos de imágenes y
medidas internas de sliders/inputs; texto, SVG, imágenes y sombras se rasterizan
directamente a su tamaño físico. No se amplía un framebuffer de 1x.

X11 convierte grosor de docks y rectángulos de overlays/dialogs; los overlays
sin rectángulo se disponen sobre el monitor físico y recortan su ventana al contenido. `Screen` para
las vistas es el tamaño lógico redondeado. Punteros/eventos, nodos de layout,
regiones Shape y detección de clicks fuera comparten coordenadas físicas.
Tooltips se miden escalados y se colocan desde el puntero físico. Los gaps de
i3 usan la misma escala y constantes que el dock: 85/56 a 1.6.

`render_to_png` y `render_to_png_at` mantienen el render determinista de 1x;
`render_to_png_scaled` acepta un árbol y tamaño lógicos, una escala explícita
y un puntero físico para comprobar HiDPI sin X11. Los colores, opacidades,
fracciones de progreso/posición de imagen, ángulos y tiempos no se escalan.

## Tema en ejecución

`theme.rs` conserva `Theme::{Dark, Light}` en un `AtomicU8`, con oscuro por defecto.
Las vistas consultan funciones de color al construir el árbol; las medidas siguen
siendo constantes. El hilo UI es el único que cambia el tema. El arranque lee
`$XDG_CACHE_HOME/bar-daemon/theme` antes de iniciar servicios y ventanas (un archivo
inexistente o inválido usa oscuro) y luego manda `bar.theme` de `settings.toml`. El caché
es una copia para `theme-mono apply`, escrita con archivo temporal y rename: si no se puede
escribir se avisa en el log y el tema cambia igual.

`theme dark|light|toggle` usa el mismo socket IPC y la cola de comandos UI que las
ventanas. El botón pequeño «Modo oscuro» de quicksettings envía `Msg::ThemeToggle`;
encendido significa oscuro, con indicador de luna/sol. Ambos caminos producen
`Effect::Repaint`: se reconstruyen todos los árboles abiertos, se repinta y sube el
frame completo, y se retira el tooltip anterior. Se conservan ventanas, foco,
selecciones y temporizadores. Los rasters de texto y sombras incluyen sus colores
en la clave; las curvas SVG de ROG también incluyen la paleta en su nombre de caché.

De dónde salen las reglas (archivos de los dotfiles de Aylur):

- `eww/scss/colors_{dark,light}.scss`: charm oscuro y GNOME claro; en claro,
  fondo `#fff`, texto, hover y texto sobre acento `#1f1f1f`.
- `eww/scss/{variables,common}.scss` y `widgets/`, `windows/`:
  mezclas y transparentize, fondos de botones y widgets, bordes de popover,
  floating_widget, sombras, text-shadow y troughs. Las fórmulas se conservan en ambos
  temas, incluidos los bordes blancos de opacidad mínima. `darkened` cambia de sombra
  interior oscura a fondo blanco al 50% sobre la carátula; powermenu elige `light-*.png`.
- `.config/ags/scss/{variables,common,light,dark}.scss`: distinción entre
  color de texto del panel y `$shader_fg` (fondo en claro, primer plano en oscuro),
  y capa translúcida clara de `shader`. Las vistas actuales de media usan el mixin
  `darkened` de eww; `shader_fg()` conserva la regla AGS para capas shader.
- `.config/ags/modules/darkmode.js` y
  `.config/ags/layouts/widgets/quicksettings.js`: botón pequeño, estado activo =
  oscuro e indicador luna/sol. No se importan las medidas AGS, que son distintas.

Para texto donde la paleta heredada deja acentos pálidos o alfa ilegible sobre blanco,
`readable_text` conserva el matiz y reduce luminosidad hasta contraste WCAG de 4.5
contra `#cfcfcf` (hover sobre widget claro); también cumple sobre blanco. Se aplica
solo a la herencia de texto y placeholders, sin alterar rellenos ni bordes. En oscuro
es una identidad exacta, incluido alfa. Los fondos, sombras y opacidades siguen el SCSS.
Las muestras RGB del teclado representan colores del hardware y no cambian con el tema.

Validación sin conexión al X de la sesión:

```sh
cd shell
cargo build --release -j6
cargo build --release --examples -j6
../scripts/dev/cargo-prueba test -j6
DISPLAY= target/release/examples/rog --shots
DISPLAY= target/release/examples/round2_parity --light
```

`round2_parity --light` fija el tema en el proceso del ejemplo, usa caché propia y
escribe `target/light-parity/{1,1.6}/{Left,Top}-*.png`, con datos de launcher y
notificaciones de prueba. Sin `--light` sigue generando los fixtures oscuros en
`target/round2-parity/`. Las comparaciones oscuras deben ser idénticas, salvo la
adición intencional del toggle en quicksettings; las capturas históricas no se editan.
`tests/theme_runtime.rs` comprueba comandos, persistencia, restauración, repintado y
errores de caché en un proceso aislado. Las pruebas de contraste no modifican el global.

## Ajustes (`settings.rs`, `views/settings.rs`)

`settings.rs` es el modelo: `DEFS` declara cada clave (`seccion.nombre`, tipo,
rango o opciones, default). Capas: defaults del código, luego
`profiles/<perfil>/nosbar.toml` (se encuentra siguiendo el symlink
`~/.config/i3-local/profile.conf`) y encima `~/.config/nosbar/settings.toml`,
que solo guarda lo que difiere del default. El parser es un subconjunto tolerante de
TOML: una línea mala se ignora y se registra, el resto se usa. Escritura atómica
(temporal + rename). Sin settings.toml se migran la posición y el tema de los caches
viejos de `bar-daemon`.

`views/settings.rs` es la vista: `SECTIONS` (categorías del menú) y `ENTRIES` (una
fila por ajuste, con su control declarado en `Ctl`). La búsqueda filtra `ENTRIES` en
los dos idiomas. El panel se abre centrado en el monitor donde está el puntero:
`App::on_pointer_monitor` le pide al motor que lo disponga sobre ese monitor (RandR) en
vez del principal, y `placement` lo centra sin tapar la barra y lo encoge en monitores
chicos. `ShellApp::update_settings` guarda y `apply_settings` aplica en vivo
lo que vive fuera de las vistas (posición, tamaño, tema, acento, gestos, i3, picom).

Lo que toca i3 se escribe en `~/.config/i3-local/zz-nosbar-settings.conf` (gap de la
barra, gap 0 en los workspaces del monitor sin barra y, con «Todo en el monitor
principal», la salida de los workspaces) cada vez que se abre la barra o cambian los
monitores, y si cambió se hace `reload` de i3.

## Pantallas (`services/outputs.rs`, `services/screens.rs`)

La escala por monitor es un transform de RandR `D / s`. `D` es `Xft.dpi / 96`
redondeado al preset más cercano si está a menos de 1 % (154/96 = 1.604 → 1.6) y un
transform a menos de 1 % de 1 se aplica como `1x1` (sin filtro). Sin eso una pantalla
de 2560x1600 quedaba con 1.0025 bilinear (2567x1604) y borrosa. `ui/scale.rs` no se toca: el
`i3_factor` de la barra tiene que seguir igual al `logical_px` de i3.

`display.outputs` guarda un layout por conjunto de salidas (`|` entre ellos; `+p` al
final marca la principal; las cadenas viejas se leen igual). Al arrancar y cada vez
que cambia el conjunto de salidas conectadas (`hotplug_plan`, función pura):

- Si hay un layout guardado para esas salidas se aplica con `--primary`, corrigiendo
  transforms casi correctos y costuras de menos de 1 % entre monitores.
- Un monitor desconocido se extiende a la derecha del que está más a la derecha, con
  su modo preferido y escala 1, y se guarda (`save_seq`).
- Una salida desconectada que X deja con su CRTC (pantalla fantasma) se apaga con
  `--off`. Si era la principal, la laptop pasa a serlo.

Las salidas de un sink de PRIME (`prime_sink_outputs`: las de los providers de RandR
después del primero, como el HDMI de una NVIDIA en modo híbrido) solo aceptan la escala D,
sin transform: el xserver recorta cualquier transform ahí (el pixmap compartido es del
tamaño del modo; xserver MR !567 sigue abierto). `clamp_sinks` las pone en D en
`hotplug_plan` y antes de cada `xrandr`; el layout guardado se reescribe con D,
`outputs scale` rechaza otra escala y Ajustes no muestra la escala de esas salidas.

La barra se abre solo en la principal (RandR primary); el motor escucha también
OUTPUT/CRTC change de RandR, así que al cambiar la principal la barra se mueve.
Ajustes → Pantalla tiene un botón «Principal» por monitor (`outputs primary NAME`). Con autohide, la
barra se esconde solo si el workspace visible de su monitor tiene una ventana en
fullscreen (o hay una global), sin importar dónde esté el foco (`wm.bar_fullscreen`,
`i3::bar_fullscreen`); el no molestar por fullscreen sigue el workspace enfocado.

i3 no tiene gaps por salida: el include lleva el gap global y `workspace N gaps left 0`
(o `top`) para los workspaces que viven en el monitor sin barra (`screens::off_bar`).
i3 los aplica al crear el workspace y en `reload` (también a los que ya existen);
`gaps ... all set` borraría esos valores, por eso ya no se usa salvo sin include.

Workspaces (Ajustes → «Todo en el monitor principal» apagado, el default): 1–5 en la
salida interna (prefijo `eDP`/`LVDS`/`DSI`) y 6–10 en la externa, sin nombres en el
config de i3 porque cambian con el MUX. `screens::placement` (pura) mueve con
`[con_id=N] move workspace to output` (no cambia foco ni lo visible) en cada evento
`output` de i3 y al crearse un workspace en el lado equivocado (reglas `for_window`,
`--move`), y hace que el externo muestre el 6–10 más bajo en vez del 11 que inventa
i3 (si ya tiene ventanas lo renombra). `nosbar workspace N` crea un 1–10 que no
existe en su lado con `focus output` antes. Al desconectar, i3 pasa los workspaces a
la laptop solo. Los efectos de picom
generan `~/.config/nosbar/picom.conf` (el picom.conf del perfil más reglas al
final de `rules`) y se recargan con `SIGUSR1`. Para revisar con picom el archivo que
genera el test: `NOSBAR_PICOM_DUMP=/tmp/x.conf scripts/dev/cargo-prueba test --lib picom_rules`.

## Ajustes de servicios (`services/prefs.rs`)

`crate::settings` vive en el hilo de la UI; capturas, clima, reproductor y wallpaper corren en
sus hilos. La UI les pasa una copia (`prefs::update`) al arrancar y en cada cambio, y sólo se
despierta al servicio cuyo valor cambió (por canal, sin bloquear la UI). Antes de eso, o en el
cliente `nosbar screenshot` sin daemon, el primer `prefs::get` lee el archivo de ajustes.

- Clima: ciudad vacía = la de la zona horaria de la máquina. Otra ciudad pasa por la
  API de geocoding de Open-Meteo (con curl, como el pronóstico); «Ciudad, País» o «Ciudad,
  Estado» elige entre homónimos. El campo guarda al teclear, así que el hilo espera 1.2 s sin
  cambios antes de buscar. Las coordenadas se guardan junto al clima en `weather.json`; el caché
  sólo se usa si es de la misma ciudad. Si no existe: `{"error":"not_found","query":...}` (la
  tarjeta se oculta) y no reintenta hasta otro cambio o `weather refresh`.
- Reproductor: `media.preferred` es el elegido si está abierto, si no el que suena, si no el
  primero. Default `spotify` (lo de antes); vacío = automático.
- Wallpaper: carpeta (default `~/.config/wallpapers`), rotación cada N minutos al siguiente por
  nombre (hilo `wallpaper`, que duerme en su canal; con rotación apagada no despierta) y acento:
  `dominant.rs` vota cada píxel de una copia de 64 px por el más cercano de los 8 acentos del tema
  (por tono, peso saturación × valor) y una imagen casi gris da `mono`. Se ajusta a la paleta en vez
  de usar el color crudo para no romper el contraste del texto sobre acento. El topic
  `wallpaper_accent` lo lleva a la UI, que lo usa en lugar de Barra → Acento mientras el ajuste esté
  encendido.

## Íconos de apps en los workspaces (`services/wsicons.rs`)

Ajustes → Workspaces → Indicadores: un workspace ocupado que no es el enfocado muestra el
ícono de la última app que tuvo el foco ahí (el enfocado sigue con el fantasma y los vacíos con
el círculo). `i3.rs` publica en `wm` las ventanas de cada workspace en orden del árbol (`apps`:
clase, instancia, título, id) y `top`, la que tuvo el foco al último, siguiendo las listas `focus`
de i3 (sirve también al arrancar la barra). El tooltip lista esas ventanas (nombre de la app o
clase, y título recortado).

El hilo `wsicons` busca el ícono: el .desktop de la clase (`apps::for_window`: StartupWMClass,
nombre del archivo o el programa del Exec) y su ícono en el tema, o un ícono que se llame como la
clase; si no hay, `_NET_WM_ICON`; si tampoco, la barra deja el anillo. Lo decodifica, lo escala al
tamaño en píxeles de la barra (escala × tamaño de la barra), lo pasa a gris si toca (luminancia en
una rampa que termina en el color del texto) y lo escribe como PNG en
`$XDG_RUNTIME_DIR/nosbar/wsicons/`; la UI sólo carga ese archivo ya a tamaño. El topic
`wsicons` lleva nombres e íconos por clave (`clase|px|color` o `clase|px|grey-rrggbb`). La vista
pide lo que le falta con `wsicons::want` (no bloquea). Se vuelve a dibujar si cambia
`_NET_WM_ICON` (PropertyNotify), si cambian los .desktop (se revisa al abrirse una ventana) o si
una ventana nueva trae el ícono que faltaba. El estilo Nerd Font usa un mapa fijo de clases a
glifos en `views/bar.rs`.
