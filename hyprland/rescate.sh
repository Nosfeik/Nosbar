#!/bin/sh
# shellcheck disable=SC2015,SC2329
# Cuando Hyprland se cae, start-hyprland lo abre otra vez en modo seguro: con una configuración de
# ejemplo y sin hacerle caso a la que dice la entrada de la sesión. Esto le regresa la de nosbar. Lo corre
# nosbar-rescate.service cada vez que abre un Hyprland; si no es el nuestro o no se cayó, no hace nada.
entrada=${XDG_CONFIG_HOME:-$HOME/.config}/hypr/hyprland-nosbar.lua
nosbar=$HOME/.local/lib/nosbar/nosbar
caidas=$XDG_RUNTIME_DIR/nosbar-caidas

# hasta N cosa…: la intenta cada 0.2 s, N veces.
hasta() {
  veces=$1; shift
  while [ "$veces" -gt 0 ]; do
    "$@" && return
    veces=$((veces - 1))
    sleep .2
  done
  return 1
}
con() { tr '\0' '\n' < "/proc/$pid/cmdline" 2>/dev/null | grep -qxF -e "$1"; }
# Con cuál firma está, y ya contestando: la unidad arranca antes de que Hyprland acabe de abrir.
contesta() {
  for candado in "$XDG_RUNTIME_DIR"/hypr/*/hyprland.lock; do
    { read -r suyo < "$candado"; } 2>/dev/null || continue
    [ "$suyo" = "$pid" ] || continue
    dir=${candado%/*}
    hyprctl -i "${dir##*/}" version >/dev/null 2>&1 && return
  done
  return 1
}
# El aviso del modo seguro. Hyprland no deja cerrarlo como a cualquier ventana.
sin_aviso() {
  hyprctl -i "$firma" clients | grep -q 'class: hyprland-dialog' || return
  hyprctl -i "$firma" eval 'for _, w in ipairs(hl.get_windows()) do
    if w.class == "hyprland-dialog" then hl.dispatch(hl.dsp.window.kill({ window = w })) end
  end' >/dev/null
}
# Si se cayó bloqueado abre bloqueado, pero sin nadie que pida la contraseña.
bloqueo() {
  con --locked || return 0
  hyprctl -i "$firma" eval 'hl.config({ misc = { allow_session_lock_restore = true } })' >/dev/null
  hyprctl -i "$firma" dispatch "hl.dsp.exec_cmd([['$nosbar' lock || hyprlock]])" >/dev/null
}
sin_barra() { ! "$nosbar" session stop 2>/dev/null; }

for pid in $(pgrep -u "$(id -u)" -x Hyprland); do
  con --safe-mode && con "$entrada" && hasta 50 contesta || continue
  firma=${dir##*/}

  # Si con la nuestra se cae y se cae, a la tercera en dos minutos se queda en modo seguro.
  ahora=$(date +%s)
  echo "$ahora" >> "$caidas"
  if [ "$(awk -v desde=$((ahora - 120)) '$1 > desde' "$caidas" | wc -l)" -gt 2 ]; then
    echo "nosbar: Hyprland crashed three times in a row, staying in safe mode" >&2
    bloqueo
    continue
  fi

  # La barra de antes no se queda con el lugar de la nueva.
  hasta 20 sin_barra
  # Es la que lee en modo seguro, y la lee de nuevo si se lo piden.
  printf 'require("%s")\n' "${entrada%.lua}" > "$dir/recoverycfg.lua"
  hyprctl -i "$firma" reload >/dev/null
  bloqueo
  echo "nosbar: Hyprland crashed and was opened again; the report is in ~/.cache/hyprland"
  # Dice que la configuración no se cargó, y ya no es cierto. Tarda un poco en salir.
  hasta 30 sin_aviso
done
exit 0
