#!/bin/bash
# The inside of `sesion NAME arranca`: runs in the session's own mount namespace. Not to be called by hand.
set -e
if [ -z "$NBH_BUS" ]; then
    # Only for the recorder (bin/gpu-screen-recorder): the AMD card's node, under another name. It doesn't encode without it.
    for c in /sys/class/drm/card[0-9]; do
        [ "$(basename "$(readlink -f "$c/device/driver")")" = amdgpu ] || continue
        : > "$T/run/card-amd"; mount --bind "/dev/dri/${c##*/}" "$T/run/card-amd"; echo "${c##*/}" > "$T/run/card-amd.name"; break
    done
    # What this machine has and a test must not reach. Without /run/faillock a password typed wrong at the
    # lock screen of a test does not count against the real account.
    for f in /dev/dri/card* /dev/dri/renderD129 /dev/nvidia* /dev/video* /dev/uinput; do [ -c "$f" ] && mount --bind /dev/null "$f"; done
    for d in "/run/user/$(id -u)" /tmp/.X11-unix "$REAL/Videos" "$REAL/.config/nosbar" "$REAL/.config/hypr" /run/faillock; do [ -d "$d" ] && mount --bind "$T/vacio" "$d"; done
    # The fakes copy their interfaces from the real services; nothing else knows this path.
    : > "$T/run/bus-real"; mount --bind /run/dbus/system_bus_socket "$T/run/bus-real"
    mount --bind "$T/run/dbus" /run/dbus
    mount --bind "$T/run/energia" /sys/class/power_supply
    # Another machine (EQUIPO, ../gnome/falsos/equipos.sh): while things can still be mounted.
    (EQUIPO=${EQUIPO:-suyo}; . "$AQUI/../gnome/falsos/equipos.sh"; equipo)
    while read -r de a; do [ -e "$a" ] && mount --bind "$de" "$a"; done < "$T/run/equipo/ata"
    export NBH_BUS=1; unset REAL
    # This shell stays as the process 1 of the session, which reaps what is left without a parent.
    setpriv --ambient-caps -all --inh-caps -all --no-new-privs dbus-run-session -- bash "$0"
    exit
fi
echo "$DBUS_SESSION_BUS_ADDRESS" > "$T/bus"
BUS_REAL="unix:path=$R/bus-real" "$AQUI/../gnome/falsos/arranca.sh"
mkdir -p "$R/claude/sessions"
mkdir -p "$XDG_CONFIG_HOME/glib-2.0/settings"
printf "[org/gnome/desktop/interface]\ncolor-scheme='prefer-%s'\n" "$ESQUEMA" > "$XDG_CONFIG_HOME/glib-2.0/settings/keyfile"

setsid kwin_wayland --virtual --socket nbh-host --width 640 --height 400 --no-lockscreen --no-global-shortcuts --no-kactivities > "$T/kwin.log" 2>&1 < /dev/null &
for _ in $(seq 100); do [ -S "$R/nbh-host" ] && break; sleep .1; done
WAYLAND_DISPLAY=nbh-host setsid Hyprland -c "$AQUI/prueba.lua" > "$T/hypr.log" 2>&1 < /dev/null &
hypr=$!
for _ in $(seq 100); do
    S=$(ls "$R/hypr" 2>/dev/null | head -1); W=$(cd "$R"; ls -d wayland-[0-9] 2>/dev/null | head -1)
    [ -n "$W" ] && [ -S "$R/hypr/$S/.socket.sock" ] && break
    kill -0 $hypr || exit 1
    sleep .1
done
export HYPRLAND_INSTANCE_SIGNATURE=$S WAYLAND_DISPLAY=$W
dbus-update-activation-environment WAYLAND_DISPLAY HYPRLAND_INSTANCE_SIGNATURE XDG_CURRENT_DESKTOP XDG_SESSION_TYPE PATH
for m in $(tr ';' '\n' <<< "$NBH_MONS" | cut -d' ' -f1); do hyprctl output create headless "$m"; done
for _ in $(seq 50); do hyprctl monitors | grep -q '^Monitor eDP-1' && break; sleep .1; done
hyprctl configerrors
setsid python3 -I "$AQUI/ev.py" sirve > "$T/ev.log" 2>&1 < /dev/null &
echo "$W $S" > "$T/vivo"
[ -n "$SIN_BARRA" ] || hyprctl eval 'nosbar_prueba_arranca()'
if [ -z "$SIN_BARRA" ]; then for _ in $(seq 100); do hyprctl layers | grep -q namespace && break; sleep .1; done; fi
{ hyprctl monitors | grep -A1 '^Monitor'; echo "layers: $(hyprctl layers | grep -oE 'namespace: [^,]*' | sort | uniq -c | tr '\n' ' ')"; } > "$T/listo"
wait $hypr
