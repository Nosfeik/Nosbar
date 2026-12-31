#!/bin/bash
# Un ícono que pone el instalador se ve aunque la carpeta ya tuviera un índice de antes:
# gnome/pruebas/iconos.sh [instalar.sh]. Todo pasa en una carpeta temporal. SIN_INDICE=1: sin el
# programa que hace el índice.
set -Eeuo pipefail
aqui=$(cd "$(dirname "$(readlink -f "$0")")/.." && pwd)
instalador=${1:-$aqui/instalar.sh}
tmp=$(mktemp -d)
trap 'rm -rf -- "$tmp"' EXIT
export HOME=$tmp XDG_DATA_HOME=$tmp/share XDG_CONFIG_HOME=$tmp/config XDG_STATE_HOME=$tmp/state
export XDG_DATA_DIRS=/usr/share GSK_RENDERER=cairo GTK_A11Y=none
# shellcheck source-path=SCRIPTDIR/..
source "$aqui/instalacion-comun.sh"
aplicaciones=$aqui/aplicaciones
mkdir -p "$estado"
: > "$estado/rutas"
eval "$(sed -n '/^apartar() {/,/^}/p;/^archivo() {/,/^}/p;/^poner_aplicaciones() {/,/^}/p' "$instalador")"

iconos=$datos/icons/hicolor
mkdir -p "$iconos/scalable/apps"
printf '%s\n' '[Icon Theme]' 'Name=Hicolor' 'Directories=scalable/apps' '[scalable/apps]' 'Size=128' 'MinSize=1' \
  'MaxSize=256' 'Type=Scalable' > "$iconos/index.theme"
cp "$aplicaciones/nosbar-editor.svg" "$iconos/scalable/apps/otro.svg"
gtk-update-icon-cache -qtf "$iconos"
# De hace rato, como en una máquina de verdad: las fechas se comparan por segundos.
touch -d '1 hour ago' "$iconos/icon-theme.cache" "$iconos"

ve() { # los que GTK encuentra, con el índice que haya
  gjs -c "imports.gi.versions.Gtk='4.0'; const {Gtk} = imports.gi;
    const t = new Gtk.IconTheme({search_path: ['$datos/icons']});
    print(['otro', 'nosbar-editor', 'nosbar-recorder'].filter(n => t.has_icon(n)).join(' '))" 2>/dev/null
}
es() {
  [[ $1 = "$2" ]] || { echo "«$1» no es «$2»" >&2; exit 1; }
}
es "$(ve)" otro
[[ ! ${SIN_INDICE-} ]] || gtk-update-icon-cache() { false; }
poner_aplicaciones
es "$(ve)" 'otro nosbar-editor nosbar-recorder'
# El aviso de que hay aplicaciones nuevas es el .desktop: para entonces sus íconos ya están.
for a in editor recorder; do
  [[ ! $iconos/scalable/apps/nosbar-$a.svg -nt $datos/applications/nosbar-$a.desktop ]] ||
    { echo "el ícono de $a llega después de su .desktop" >&2; exit 1; }
done
echo "los íconos se ven"
