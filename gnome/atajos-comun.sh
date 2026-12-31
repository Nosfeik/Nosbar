# Lo que comparten instalar-atajos.sh y quitar-atajos.sh ($aqui: esta carpeta).
# shellcheck shell=bash disable=SC2154
# shellcheck source=../instalador/revisar.sh
source "$aqui/../instalador/revisar.sh"
correr() {
  local esquemas=$aqui/nosbar@nosfeik/schemas guardado=${XDG_STATE_HOME:-$HOME/.local/state}/nosbar/atajos-gnome.json
  # Un paquete ya armado los trae compilados.
  if [[ -e $aqui/../VERSION && -e $esquemas/gschemas.compiled ]]; then
    gjs -m "$aqui/atajos.js" "$1" "$esquemas" "$guardado"
    return
  fi
  esquemas=$(mktemp -d)
  # shellcheck disable=SC2064
  trap "rm -r '$esquemas'" EXIT
  glib-compile-schemas --targetdir="$esquemas" "$aqui/nosbar@nosfeik/schemas"
  gjs -m "$aqui/atajos.js" "$1" "$esquemas" "$guardado"
}
