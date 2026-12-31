# Otras máquinas para `FALSOS=1 EQUIPO=… sesion …`, desde arranca.sh: qué servicios no están (SIN), qué sonido
# hay y, en `equipo`, lo que la barra lee del kernel ($R/equipo/ata: qué va encima de qué, lo monta nosbar.sh),
# los programas que no están instalados y los ajustes de quien nunca ha visto la barra (sesion no copia los del
# usuario).
case $EQUIPO in
suyo) SIN=;;
portatil) SIN="asus"; SONIDO=${SONIDO:-uno};;
escritorio) SIN="red bluetooth asus perfiles"; SONIDO=${SONIDO:-salida};;
*) echo "no hay equipo $EQUIPO: suyo, portatil, escritorio"; exit 1;;
esac

# Lo que casi nadie trae puesto, y en `escritorio` ni lo que sí.
FALTAN_PORTATIL="pacman pacman-conf checkupdates yay paru sudo asusctl supergfxctl rog-control-center nvidia-smi nvidia-settings
spotifast gpu-screen-recorder gpu-screen-recorder-gtk gsr-kms-server tesseract kitty zen-browser zen brightnessctl hyprlock picom rofi eww"
FALTAN_ESCRITORIO="$FALTAN_PORTATIL iw nmcli bluetoothctl rfkill curl ffmpeg ffprobe wl-copy wl-paste xclip grim slurp playerctl powerprofilesctl
notify-send pactl parec pw-cat pw-dump gio-launch-desktop xrandr swaymsg i3-msg"

# pon RUTA VALOR
pon() { mkdir -p "$(dirname "$1")"; echo "$2" > "$1"; }

equipo() {
  # Limpia lo de antes: nada más en la carpeta de una sesión de prueba.
  case $R in */gnome-sesion/*/run|/tmp/nbh-*) ;; *) echo "no es una sesión de prueba: $R"; exit 1;; esac
  local E=$R/equipo S=$R/equipo/sys faltan f i
  # Ya puesto (y montado) por hypr/adentro.sh; falta lo que arranca.sh acaba de escribir.
  if [ -n "$NBH_BUS" ] && [ -s "$E/ata" ]; then
    [ "$EQUIPO" = escritorio ] && rm -rf "$R/energia"/*
    for f in $(cat "$E/faltan"); do rm -f "$R/bin/$f"; done
    return
  fi
  rm -rf "$E"; mkdir -p "$S"; : > "$E/ata"
  [ "$EQUIPO" = suyo ] && return
  mkdir -p "$S"/{backlight,leds,hwmon,video4linux,rfkill,bluetooth,pci,net,dmi}
  pon "$S/dmi/sys_vendor" "Computadoras Genéricas"; pon "$S/dmi/product_name" "Modelo 1"
  # La red es la de la máquina, por donde salga: aquí nada más se dice de qué es.
  i=$(awk '$2 == "00000000" {print $1; exit}' /proc/net/route); i=${i:-eth0}
  mkdir -p "$S/net/$i/device"; pon "$S/net/$i/statistics/rx_bytes" 1840000; pon "$S/net/$i/statistics/tx_bytes" 62000
  case $EQUIPO in
  portatil)
    faltan=$FALTAN_PORTATIL
    mkdir -p "$S/net/$i/wireless" "$S/bluetooth/hci0"
    pon "$S/backlight/intel_backlight/brightness" 600; pon "$S/backlight/intel_backlight/max_brightness" 1000
    pon "$S/hwmon/hwmon0/name" coretemp; pon "$S/hwmon/hwmon0/temp1_input" 47000
    pon "$S/video4linux/video0/name" "Integrated Camera"; pon "$S/video4linux/video0/index" 0
    pon "$S/pci/0000:00:02.0/class" 0x030000; pon "$S/pci/0000:00:02.0/vendor" 0x8086; pon "$S/pci/0000:00:02.0/device" 0x46a6;;
  escritorio)
    faltan=$FALTAN_ESCRITORIO
    rm -rf "$R/energia"; mkdir -p "$R/energia";;
  esac
  for f in backlight leds hwmon video4linux rfkill bluetooth net; do echo "$S/$f /sys/class/$f" >> "$E/ata"; done
  echo "$S/pci /sys/bus/pci/devices" >> "$E/ata"; echo "$S/dmi /sys/class/dmi/id" >> "$E/ata"
  # Todos los programas de la máquina menos esos; los de mentiras que tampoco estarían se van.
  echo $faltan > "$E/faltan"; mkdir -p "$E/bin"; cp -rs /usr/bin/. "$E/bin/" 2>/dev/null
  for f in $faltan; do rm -f "$E/bin/$f" "$R/bin/$f"; done
}
