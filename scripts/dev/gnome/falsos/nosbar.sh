#!/bin/bash
# nosbar con los servicios de arranca.sh en vez de los de la máquina.
R=$XDG_RUNTIME_DIR
export DBUS_SYSTEM_BUS_ADDRESS=unix:path=$R/sistema PATH=$R/bin:$PATH
# Otra máquina (EQUIPO, equipos.sh): nada más sus programas.
[ -d "$R/equipo/bin" ] && PATH=$R/bin:$R/equipo/bin
# Las sesiones de Claude, las de claude.py: ninguna mientras no se pongan.
export CLAUDE_CONFIG_DIR=$R/claude; mkdir -p "$R/claude/sessions"
# Sin otro proceso en medio (bwrap se queda de papá): captura.js reconoce la ventana de selección por
# el pid de la barra, y con otro la dejaba como una ventana cualquiera, debajo de la barra.
export NOSBAR_REAL=$(cat "$R/../bin-real") ENERGIA=$R/energia NOSBAR_ENLACES=$R/enlaces
exec unshare --map-current-user --mount --keep-caps sh -c '
    mount --bind "$ENERGIA" /sys/class/power_supply
    while read -r de a; do [ -e "$a" ] && mount --bind "$de" "$a"; done < "$ENERGIA/../equipo/ata"
    exec setpriv --ambient-caps -all --inh-caps -all "$NOSBAR_REAL" "$@"' nosbar "$@"
