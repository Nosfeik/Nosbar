# Gestos de touchpad (X11)

`services/gestures.rs` abre una conexión X independiente, negocia XI 2.4 con
`XIQueryVersion` y toma un **grab pasivo** de `XI_GestureSwipeBegin` en cada root
(`XIAllMasterDevices`, `XIAnyModifier`, modo async en ambos lados, así que nada se
congela). Con el grab, Xorg entrega todos los swipes a nosbar aunque el
puntero esté sobre una app que selecciona gestos en sus propias ventanas (Qt:
Telegram). Si otro cliente ya tiene ese grab, cae a una selección en root y lo
registra una vez en el log.

Efecto secundario: los swipes con otro número de dedos tampoco llegan a las
aplicaciones. Los pinch no se tocan.

`NOSBAR_GESTURES=0` desactiva el servicio al arrancar. Sin XI 2.4 (VM, Xorg
viejo) termina silenciosamente, sin sondeo periódico.

## Reconocimiento

Solo tres dedos (`FINGERS = 3`). Acumula `delta_unaccel_x` firmado y el recorrido
vertical absoluto (XI FP16.16 → unidades libinput). Al terminar exige
`abs(dx) >= 300` y `abs(dx) >= 1.5 * recorrido_vertical`, y emite como máximo un
comando por gesto, en End y si no fue cancelado. Los dispositivos se siguen por
`(deviceid, sourceid)`.

Izquierda (dedos hacia la izquierda) va hacia adelante y derecha hacia atrás.
Con **Ajustes → Workspaces → Saltar workspaces vacíos** (`workspaces.skip_empty`,
encendido por default) el destino se elige como en GNOME:

- Adelante: el siguiente workspace con ventanas. Después del último ocupado, el
  vacío que sigue (uno nuevo), y de ahí ya no avanza.
- Atrás: el anterior con ventanas; si no hay, no hace nada.
- Nunca abre uno nuevo arriba de `workspaces.count`, pero los ocupados arriba del
  límite (que la barra sí muestra) cuentan.

Apagado, es el workspace **adyacente por número**, como el swipe de Hyprland
(`N+1` / `N-1`, i3 lo crea si está vacío). En los dos casos se limita a 1..10 y en
workspaces con nombre no hace nada. Las ventanas por workspace salen del árbol de
i3 (las mismas que pintan los círculos ocupados de la barra).

El cambio pasa por `services/workspace.rs`: `nosbar workspace swipe_next|swipe_prev`
hace exactamente lo mismo que el gesto (sirve para probarlo sin touchpad, también
con `--dry-run`). `workspace next|prev` (Super+X/Z) sigue visitando todos los
números. Antes de cambiar marca las ventanas con `_NOSBAR_WS_DIR` para que picom
haga el slide hacia el lado del gesto.

## Umbral

Medido con `libinput debug-events` en un touchpad de 147,5 mm de
ancho: un swipe de 74 mm suma unas 745 unidades no aceleradas, ~10 unidades/mm.
300 unidades son ~30 mm. El cálculo anterior a partir del descriptor HID (1452,
un cuarto del ancho a 1000 dpi) resultó demasiado alto en la práctica.

## Pruebas

`shell/tools/fake-swipe.py` crea con uinput un touchpad virtual que clona
el que le digas (`libinput list-devices` dice cuál es) y hace swipes reales de 3 dedos
(libinput los reconoce como `GESTURE_SWIPE_*`). Necesita `python-evdev` y root:

```sh
sudo python3 shell/tools/fake-swipe.py /dev/input/event9 left right
```

Resultado en una laptop (i3 4.25, Xorg 21.1, xf86-input-libinput) con la barra
instalada:

| Puntero sobre | left | right |
|---|---|---|
| Una app de Qt (ws 7) | 7 → 8 | 8 → 7 |
| Workspace vacío (ws 3) | 3 → 4 | 4 → 3 |

`examples/gesture_probe.rs` imprime los eventos crudos y el comando que se
enviaría, sin enviarlo. Como solo un cliente puede tener el grab, arrancar la
barra con `NOSBAR_GESTURES=0` antes de usarlo.

`scripts/dev/cargo-prueba test` cubre acumulación, umbral, dirección, workspace destino con límites,
rechazo vertical, cancelación, número de dedos, aislamiento por dispositivo, la
máscara XI y la conversión FP16.16.
