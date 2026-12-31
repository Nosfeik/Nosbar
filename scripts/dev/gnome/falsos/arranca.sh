#!/bin/bash
# Los servicios de mentiras de `FALSOS=1 sesion …`: el bus del sistema (sistema.py), un PipeWire
# propio con salidas y micrófonos que no son de nadie (SONIDO=uno: uno de cada uno, como una laptop
# sola; `salida`: nada más unas bocinas; `nada`: ningún servidor de sonido), una batería, `iw` y `curl` que leen archivos y los paquetes de paquetes.sh.
# EQUIPO: la máquina que hacen. `suyo` (si no se dice): una ROG con todo; `portatil`: una laptop cualquiera;
# `escritorio`: una PC de cable, sin nada más que su pantalla y unas bocinas (equipos.sh).
# Todo vive en $XDG_RUNTIME_DIR, que es el de la sesión de prueba.
set -e
AQUI=$(cd "$(dirname "$0")" && pwd); R=$XDG_RUNTIME_DIR
case $R in */gnome-sesion/*/run|/tmp/nbh-*) ;; *) echo "no es una sesión de prueba: $R"; exit 1;; esac
export EQUIPO=${EQUIPO:-suyo}; . "$AQUI/equipos.sh"
espera() { for _ in $(seq 60); do [ -S "$1" ] && return; sleep .05; done; echo "no apareció $1"; exit 1; }

cat > "$R/sistema.conf" <<X
<!DOCTYPE busconfig PUBLIC "-//freedesktop//DTD D-Bus Bus Configuration 1.0//EN" "http://www.freedesktop.org/standards/dbus/1.0/busconfig.dtd">
<busconfig><type>session</type><listen>unix:path=$R/sistema</listen><auth>EXTERNAL</auth>
<policy context="default"><allow send_destination="*" eavesdrop="true"/><allow eavesdrop="true"/><allow own="*"/></policy></busconfig>
X
setsid dbus-daemon --config-file="$R/sistema.conf" --nofork > "$R/sistema.log" 2>&1 < /dev/null &
espera "$R/sistema"
# BUS_REAL: donde quedó el de la máquina, si la sesión lo tapa (hypr/adentro.sh); solo se le leen interfaces.
setsid env ${BUS_REAL:+DBUS_SYSTEM_BUS_ADDRESS="$BUS_REAL"} SIN="$SIN" python3 "$AQUI/sistema.py" "unix:path=$R/sistema" >> "$R/sistema.log" 2>&1 < /dev/null &

# Estos no tienen puertos, así que se llaman como nosbar llamaría a los de una laptop.
mkdir -p "$XDG_CONFIG_HOME/pipewire/pipewire.conf.d" "$XDG_CONFIG_HOME/wireplumber/wireplumber.conf.d"
nodo() { echo "{ factory = adapter args = { factory.name = support.null-audio-sink node.name = \"$1\" node.description = \"$2\" media.class = $3 audio.position = [ FL FR ] object.linger = true $4 } }"; }
cat > "$XDG_CONFIG_HOME/pipewire/pipewire.conf.d/falsos.conf" <<X
context.objects = [
  $(nodo falso.bocinas "Speakers" Audio/Sink "priority.session = 1000")
  $([ -n "$SONIDO" ] || nodo bluez_output.AA_00_00_00_00_01.1 "Headphones" Audio/Sink "device.bus = bluetooth device.form-factor = headset")
  $([ -n "$SONIDO" ] || nodo alsa_output.falso.hdmi-stereo "HDMI monitor" Audio/Sink)
  $([ "$SONIDO" = salida ] || nodo falso.microfono "Internal microphone" Audio/Source/Virtual "priority.session = 2000")
  $([ -n "$SONIDO" ] || nodo falso.microfono2 "USB microphone" Audio/Source/Virtual)
]
X
# Nada de la máquina: ni sus tarjetas, ni su Bluetooth, ni su cámara.
cat > "$XDG_CONFIG_HOME/wireplumber/wireplumber.conf.d/falsos.conf" <<X
wireplumber.profiles = { main = { hardware.audio = disabled, hardware.bluetooth = disabled, hardware.video-capture = disabled } }
X
export PIPEWIRE_REMOTE=$R/pipewire-0 PIPEWIRE_RUNTIME_DIR=$R PULSE_RUNTIME_PATH=$R/pulse DBUS_SYSTEM_BUS_ADDRESS=unix:path=$R/sistema
if [ "$SONIDO" != nada ]; then
setsid env -u PIPEWIRE_REMOTE pipewire > "$R/pipewire.log" 2>&1 < /dev/null &
espera "$R/pipewire-0"
setsid dbus-run-session -- wireplumber > "$R/wireplumber.log" 2>&1 < /dev/null &
setsid pipewire-pulse > "$R/pulse.log" 2>&1 < /dev/null &
espera "$R/pulse/native"
fi

mkdir -p "$R/energia/BAT1" "$R/energia/ACAD" "$R/bin"
( cd "$R/energia/BAT1"; for p in type=Battery present=1 capacity=64 status=Discharging energy_now=57600000 energy_full=87000000 energy_full_design=90000000 power_now=14400000; do echo "${p#*=}" > "${p%%=*}"; done )
# Las interfaces con su dirección (nombre dirección tipo [tap]): sistema.py le pone el túnel de una VPN
# al prenderla, y también se puede escribir a mano para que uno suba o se caiga.
printf '%s\n' 'lo 127.0.0.1 772' 'docker0 172.17.0.1 1' 'wlan0 192.168.1.20 1' > "$R/enlaces"
echo Mains > "$R/energia/ACAD/type"; echo 0 > "$R/energia/ACAD/online"
cat > "$R/bin/iw" <<'X'
#!/bin/sh
printf 'Connected to 02:00:00:00:00:01 (on wlan0)\n\tSSID: Caf\\xc3\\xa9 \\xc3\\x91and\\xc3\\xba\n\tsignal: -58 dBm\n'
X
cat > "$R/bin/curl" <<'X'
#!/bin/sh
for u; do :; done
echo "curl $u" >> "$XDG_RUNTIME_DIR/falsos.log"
case $u in *geocoding*) f=ciudad.json;; *open-meteo*) f=clima.json;; *) f=portada;; esac
[ -s "$XDG_RUNTIME_DIR/$f" ] || exit 7
sal=; while [ $# -gt 0 ]; do [ "$1" = -o ] && sal=$2; shift; done
if [ -n "$sal" ]; then cp "$XDG_RUNTIME_DIR/$f" "$sal"; else cat "$XDG_RUNTIME_DIR/$f"; fi
X
# libnm no le habla a un NetworkManager que no es de root, salvo en un bus de sesión.
cat > "$R/bin/nmcli" <<'X'
#!/bin/sh
DBUS_SESSION_BUS_ADDRESS=$DBUS_SYSTEM_BUS_ADDRESS LIBNM_USE_SESSION_BUS=1 exec /usr/bin/nmcli "$@"
X
chmod +x "$R/bin/iw" "$R/bin/curl" "$R/bin/nmcli"
"$AQUI/paquetes.sh" "${PAQUETES:-nada}"
equipo
for _ in $(seq 60); do grep -q listo "$R/falsos.log" 2>/dev/null && exit 0; sleep .1; done
echo "los servicios de mentiras no arrancaron:"; tail -5 "$R/sistema.log"; exit 1
