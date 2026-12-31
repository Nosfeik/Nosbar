#!/bin/bash
# Deja GNOME como estaba antes de instalar.sh: extensiones, atajos, binario y archivos. Tu
# configuración, notas e historial se quedan.
set -Eeuo pipefail
aqui=$(cd "$(dirname "$(readlink -f "$0")")" && pwd)
# shellcheck source-path=SCRIPTDIR
source "$aqui/instalacion-comun.sh"

[[ $# = 0 ]] || { echo "$(di uso usage): $0" >&2; exit 2; }
[[ -e $estado/rutas ]] || fallar "No hay nada que regresar: falta $estado/rutas." "Nothing to undo: $estado/rutas is not there."
trap 'di "No terminó. Lo guardado sigue en $estado; vuelve a correrlo." "It did not finish. What was kept is still in $estado; run it again." >&2' ERR

paso "pasos|apagar atajos archivos ventanas"
paso "paso|apagar"
# Al apagarse, la extensión cierra la barra y regresa el panel de GNOME.
extensiones regresar
for _ in {1..25}; do
  [[ $(barra) ]] || break
  sleep .2
done
paso "paso|atajos"
"$aqui/quitar-atajos.sh"

paso "paso|archivos"
regresar_archivos "$extension"
paso "paso|ventanas"
# De los que también escriben otros nada más se quita nuestra línea y se regresan los nombres de los
# colores que tapaban a los del tema (services/windows/theme.rs, que revisa que esto esté aquí). El
# estilo es de todos los escritorios: se va con el último.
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
fi
rm -f -- "${kitty%/*}/nosbar-GNOME.conf"

cerrar_estado extensiones.json sin-atajos
paso "fin|listo"
di "Listo, todo quedó como antes." "Done, everything is as it was."
