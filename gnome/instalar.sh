#!/bin/bash
# Instala nosbar en GNOME: el binario, la extensión y los atajos. Se puede correr otra vez
# para actualizar; desinstalar.sh deja todo como estaba antes de la primera.
#   instalar.sh                   compila e instala
#   instalar.sh --sin-compilar    usa el binario de shell/target/release que ya esté
#   instalar.sh --ver             nada más dice qué haría
#   instalar.sh --sin-atajos      le deja a GNOME los atajos que chocan, también al actualizar
#   instalar.sh --ajuste=CLAVE=VALOR   un ajuste de la barra desde el principio, como
#                                 notch.bar_position=left; se puede repetir
#   instalar.sh --revisar         lo que hay y lo que falta, para otro programa (instalador/)
# NOSBAR_CARGO: el cargo que se usa para compilar.
set -Eeuo pipefail
aqui=$(cd "$(dirname "$(readlink -f "$0")")" && pwd)
repo=$(dirname "$aqui")
# shellcheck source-path=SCRIPTDIR
source "$aqui/instalacion-comun.sh"

compilar=1
[[ ! $armado ]] || compilar=
ver='' solo_revisar='' ajustes=()
for a in "$@"; do
  case $a in
    --sin-compilar) compilar= ;;
    --ver) ver=1 ;;
    --sin-atajos) sin_atajos=1 ;;
    --ajuste=?*.?*=?*) ajustes+=("${a#*=}") ;;
    --revisar) solo_revisar=1 ;;
    *) echo "$(di uso usage): $0 [--sin-compilar] [--ver] [--sin-atajos] [--ajuste=CLAVE=VALOR] [--revisar]" >&2; exit 2 ;;
  esac
done
[[ $EUID != 0 ]] || fallar "Córrelo con tu usuario, sin sudo." "Run it as your user, without sudo."
# Si dijiste que los atajos se quedan como están, las actualizaciones también lo respetan.
sin_atajos=${sin_atajos-$([[ ! -e $estado/sin-atajos ]] || echo 1)}

# ---------------------------------------------------------------- lo que hace falta

# La lista es la de todos los escritorios (instalador/requisitos).
cosas() {
  local mas=()
  [[ ! $compilar ]] || mas+=(compilar)
  [[ $armado ]] || mas+=(repo)
  requisitos gnome "${mas[@]}"
}

# La arranca la extensión: con otra al mismo tiempo no abre.
otras() {
  grep -rlsE '^Exec(Start)?=.*nosbar' /etc/xdg/autostart "$config/autostart" "$config/systemd/user" || true
}

revisar() {
  local clase esta p para en paquete v todo faltan=()
  mapfile -t todo < <(cosas)
  while IFS='|' read -r clase esta p para en paquete _; do
    [[ $esta = no ]] || continue
    case $clase:$p in
      necesario:cargo) [[ $ver ]] || fallar "Falta cargo (o usa --sin-compilar)." "cargo is missing (or use --sin-compilar)." ;;
      necesario:*) fallar "Falta $p${paquete:+ (paquete $paquete)}." "$p is missing${paquete:+ (package $paquete)}." ;;
      *) faltan+=("  $p: $(di "$para" "$en")") ;;
    esac
  done < <(printf '%s\n' "${todo[@]}")
  # El del paquete ya lo dijo, y con el nombre de cada paquete.
  if ((${#faltan[@]})) && [[ ! ${NOSBAR_REVISADO-} ]]; then
    di "Te falta (no instalo nada de esto):" "Missing (none of this gets installed):"
    printf '%s\n' "${faltan[@]}"
  fi

  v=$(version_de gnome)
  sirve gnome "$v" || di "Ojo: la extensión no dice que sirva en GNOME ${v%%.*}, no va a cargar." \
    "Careful: the extension does not support GNOME ${v%%.*}, it won't load."
  [[ $(gsettings get org.gnome.shell disable-user-extensions) = false ]] ||
    di "Ojo: tienes apagadas todas las extensiones (disable-user-extensions)." \
      "Careful: all extensions are turned off (disable-user-extensions)."
  otras | sed "s/^/$(di 'Ojo: esto también arranca la barra' 'Careful: this also starts the bar'): /"
}

# Lo mismo que revisar, para quien lo pinte: un renglón por cosa, sin parar en la primera que falte.
# Primero si ya está instalado, el idioma de la barra y los acentos del sistema y de la barra, que es
# lo que se necesita de inmediato.
contar() {
  local v
  echo "instalado|$(hay test -e "$estado/rutas")"
  echo "idioma|$(puesto general language)"
  echo "acento|$(gsettings get org.gnome.desktop.interface accent-color 2>/dev/null | tr -d "'")|$(puesto notch accent)"
  v=$(version_de gnome)
  [[ ! $v ]] || echo "version|$(hay sirve gnome "$v")|GNOME ${v%%.*}"
  cosas | para_ventana
  [[ $(gsettings get org.gnome.shell disable-user-extensions 2>/dev/null) != true ]] || echo "aviso|extensiones"
  otras | sed 's/^/aviso|otra|/'
  [[ $armado ]] || command -v glib-compile-schemas >/dev/null || return 0
  if ! viejos; then
    gjs -m "$aqui/ajustes.js" leer "$toml" notch.bar_position=top notch.accent=system | sed 's/^/ajuste|/;s/=/|/'
  fi
  "$aqui/instalar-atajos.sh" ver | sed 's/ .*//;s/^/atajo|/'
}

# ---------------------------------------------------------------- poner

# Lo de las ventanas lo escribe la barra al abrir (services/windows.rs). Aquí nada más se guarda cómo
# estaba, y el tema de GTK que había, en extensiones.js.
poner_ventanas() {
  local a
  for a in "$config"/gtk-{3,4}.0/gtk.css; do
    [[ ! -e $a ]] || apartar "$a"
  done
  poner_kitty
}

# ---------------------------------------------------------------- todo junto

if [[ $solo_revisar ]]; then
  contar
  exit
fi

revisar

if [[ $ver ]]; then
  if [[ $compilar ]]; then
    di "Compilo en release" "Would build it in release"
  else
    [[ -x $nuevo ]] || di "No hay binario en $nuevo" "There is no binary at $nuevo"
  fi
  ver_rutas "$bin" "$comando" "$extension"
  [[ ! -d $aplicaciones ]] || di "Pongo las aplicaciones en $datos/applications" "Would add its apps to $datos/applications"
  [[ -e $assets ]] || di "Pongo $assets" "Would add $assets"
  ver_paquete
  di "La barra escribe $config/gtk-{3,4}.0/nosbar.css y los importa en gtk.css; en el de GTK3 les cambia el nombre a los colores que tapan a los del tema" \
    "The bar writes $config/gtk-{3,4}.0/nosbar.css and imports them in gtk.css; in the one of GTK3 it renames the colors that hide the theme's"
  di "La barra pone sus temas de GTK, $datos/themes/nosbar-{light,dark} (con Midnight, nosbar-midnight-{light,dark})" \
    "The bar adds its GTK themes, $datos/themes/nosbar-{light,dark} (with Midnight, nosbar-midnight-{light,dark})"
  [[ ! -e $kitty ]] || grep -qxF -- "$incluye" "$kitty" || di "Agrego a $kitty: $incluye" "Would add to $kitty: $incluye"
  extensiones ver
  for a in "${ajustes[@]}"; do di "Pongo ${a%%=*} en ${a#*=}" "Would set ${a%%=*} to ${a#*=}"; done
  [[ $sin_atajos ]] || "$aqui/instalar-atajos.sh" ver | sed "s/^/$(di 'Atajo que le quito a GNOME' 'Shortcut taken from GNOME'): /"
  exit
fi

pasos=(${compilar:+compilar} extension barra aplicaciones ventanas)
((${#ajustes[@]} == 0)) || pasos+=(ajustes)
pasos+=(prender)
[[ $sin_atajos ]] || pasos+=(atajos)
paso "pasos|${pasos[*]}"
if [[ $compilar ]]; then
  paso "paso|compilar"
  compilar
fi
[[ -x $nuevo ]] || fallar "No hay binario en $nuevo." "There is no binary at $nuevo."
"$nuevo" help >/dev/null || fallar "Ese binario no corre." "That binary does not run."

paso "paso|extension"
trap 'di "No terminó. $aqui/desinstalar.sh deja todo como estaba." "It did not finish. $aqui/desinstalar.sh puts everything back." >&2' ERR
mkdir -p "$estado"
if [[ ! -e $estado/rutas ]]; then
  [[ ! -e $toml ]] || cp "$toml" "$estado/settings.toml"
  : > "$estado/rutas"
fi

if [[ ! $sistema ]]; then
  extension_nueva=$datos/gnome-shell/nosbar.nuevo
  rm -rf -- "$extension_nueva"
  mkdir -p "${extension_nueva%/*}"
  cp -R "$aqui/$uuid" "$extension_nueva"
  # Un paquete ya armado los trae.
  if [[ ! $armado ]]; then
    glib-compile-schemas --strict "$extension_nueva/schemas"
    gi-compile-repository "$extension_nueva/mutter/NosbarMutter-1.0.gir" -o "$extension_nueva/mutter/NosbarMutter-1.0.typelib"
  fi
fi

paso "paso|barra"
poner_barra
if [[ $sistema ]]; then
  enlace "$aqui/$uuid" "$extension"
else
  carpeta "$extension_nueva" "$extension"
fi
poner_paquete
paso "paso|aplicaciones"
poner_aplicaciones
poner_assets
paso "paso|ventanas"
poner_ventanas
((${#ajustes[@]} == 0)) || paso "paso|ajustes"
poner_ajustes
paso "paso|prender"
extensiones instalar
[[ $(gsettings get org.gnome.shell enabled-extensions) = *"'$uuid'"* ]] ||
  { di "GNOME no guardó la lista de extensiones." "GNOME did not keep the list of extensions." >&2; false; }
if [[ $sin_atajos ]]; then
  : > "$estado/sin-atajos"
else
  paso "paso|atajos"
  "$aqui/instalar-atajos.sh"
fi

# Si la sesión abierta empezó después de poner esta extensión, ya la trae: basta con volver a abrir
# la barra, y eso lo hace ella sola cuando se cierra. El segundo de más es por el redondeo.
al_dia() {
  local lleva puesta
  corre=$(barra)
  [[ $corre ]] || return 1
  lleva=$(ps -o etimes= -p "$(padre "$corre")")
  puesta=$(($(date +%s) - $(stat -c %Y "$extension")))
  ((lleva <= puesta + 1))
}
if al_dia; then
  [[ $(readlink "/proc/$corre/exe") != *" (deleted)" ]] || kill "$corre"
  paso "fin|al-dia"
  di "Listo, la barra ya está al día." "Done, the bar is up to date."
else
  paso "fin|sesion"
  di "Listo. Cierra sesión y vuelve a entrar para que cargue." "Done. Log out and back in to load it."
fi
