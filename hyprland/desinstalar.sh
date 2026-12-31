#!/bin/bash
# Deja todo como estaba antes de instalar.sh. Lo que también usa GNOME se queda mientras esté instalado
# ahí. Tu configuración, tus notas, tu historial, user.lua y tus atajos se quedan.
set -Eeuo pipefail
aqui=$(cd "$(dirname "$(readlink -f "$0")")" && pwd)
# shellcheck source-path=SCRIPTDIR
source "$aqui/instalacion-comun.sh"

[[ $# = 0 ]] || { echo "$(di uso usage): $0" >&2; exit 2; }
[[ -e $estado/rutas ]] || fallar "No hay nada que regresar: falta $estado/rutas." "Nothing to undo: $estado/rutas is not there."
trap 'di "No terminó. Lo guardado sigue en $estado; vuelve a correrlo." "It did not finish. What was kept is still in $estado; run it again." >&2' ERR

paso "pasos|apagar archivos ventanas"
paso "paso|apagar"
if [[ $(barra nosbar-session) ]]; then
  "$bin" session stop || true
  for _ in {1..25}; do
    [[ $(barra nosbar-session) ]] || break
    sleep .2
  done
fi

paso "paso|archivos"
regresar_archivos "$entrada" "$rescate" "$unidad" "$quiere" "$portales" "$acceso" "${generados[@]}"
if [[ -s $estado/respaldo ]]; then
  read -r bak < "$estado/respaldo"
  # Ya regresó a su lugar: la copia con fecha sobra.
  if [[ $bak = "$entrada".bak-* ]] && cmp -s -- "$bak" "$entrada"; then rm -- "$bak"; fi
fi
rmdir --ignore-fail-on-non-empty "$generada" "${quiere%/*}" "${unidad%/*}" "$datos/systemd" "${portales%/*}" "${entrada%/*}" 2>/dev/null || true
recargar_unidades

paso "paso|ventanas"
# De los que también escriben otros nada más se quita nuestra línea y se regresan los nombres de los
# colores que tapaban a los del tema. Lo mismo que en gnome/desinstalar.sh: una prueba de
# services/windows/theme.rs revisa que en los dos estén todos los temas. El estilo es de todos los
# escritorios: se va con el último.
if [[ ! $(otros) ]]; then
  for v in 3 4; do
    css=$config/gtk-$v.0
    [[ ! -e $css/gtk.css ]] || sed -i --follow-symlinks \
      '/^@import url("nosbar\.css");$/d; s/@define-color nosbar_was_/@define-color /' "$css/gtk.css"
    rm -f -- "$css/nosbar.css"
  done
  rm -rf -- "$datos"/themes/nosbar-{light,dark} "$datos"/themes/nosbar-midnight-{light,dark} "$datos"/themes/nosbar-glass-{light,dark} "$datos"/themes/nosbar-own-{a,b}-{light,dark}
  rmdir --ignore-fail-on-non-empty "$datos/themes" 2>/dev/null || true
  [[ ! -e $kitty ]] || sed -i --follow-symlinks '/^globinclude nosbar-/d' "$kitty"
  # El tema de GTK también lo mueve la barra.
  if [[ -s $estado/gtk-theme && $(gsettings get org.gnome.desktop.interface gtk-theme) =~ ^\'nosbar- ]]; then
    if [[ $(< "$estado/gtk-theme") =~ ^\'nosbar- ]]; then
      gsettings reset org.gnome.desktop.interface gtk-theme
    else
      gsettings set org.gnome.desktop.interface gtk-theme "$(< "$estado/gtk-theme")"
    fi
  fi
fi

rm -f -- "${kitty%/*}/nosbar-Hyprland.conf"

cerrar_estado respaldo gtk-theme
if [[ ! -e $entrada && -e $accesos/${acceso##*/} ]] && hay_acceso; then
  di "La entrada de la pantalla de inicio de sesión se quita con:" "The entry of the login screen is removed with:"
  echo "  sudo rm '$accesos/${acceso##*/}'"
fi
paso "fin|listo"
di "Listo, todo quedó como antes." "Done, everything is as it was."
