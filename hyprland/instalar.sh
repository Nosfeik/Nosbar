#!/bin/bash
# Instala nosbar en Hyprland: el binario (el mismo de GNOME), la configuración de la sesión y lo que la
# abre desde la pantalla de inicio. Se puede correr otra vez para actualizar; desinstalar.sh deja todo
# como estaba antes de la primera. De ~/.config/hypr nada más toca hyprland-nosbar.lua.
#   instalar.sh                   compila e instala
#   instalar.sh --sin-compilar    usa el binario de shell/target/release que ya esté
#   instalar.sh --ver             nada más dice qué haría
#   instalar.sh --ajuste=CLAVE=VALOR   un ajuste de la barra desde el principio, como
#                                 notch.bar_position=left; se puede repetir
#   instalar.sh --revisar         lo que hay y lo que falta, para otro programa (instalador/)
# NOSBAR_CARGO: el cargo que se usa para compilar.
set -Eeuo pipefail
aqui=$(cd "$(dirname "$(readlink -f "$0")")" && pwd)
# shellcheck source-path=SCRIPTDIR
source "$aqui/instalacion-comun.sh"

compilar=1
[[ ! $armado ]] || compilar=
ver='' solo_revisar='' ajustes=()
for a in "$@"; do
  case $a in
    --sin-compilar) compilar= ;;
    --ver) ver=1 ;;
    --ajuste=?*.?*=?*) ajustes+=("${a#*=}") ;;
    --revisar) solo_revisar=1 ;;
    *) echo "$(di uso usage): $0 [--sin-compilar] [--ver] [--ajuste=CLAVE=VALOR] [--revisar]" >&2; exit 2 ;;
  esac
done
[[ $EUID != 0 ]] || fallar "Córrelo con tu usuario, sin sudo." "Run it as your user, without sudo."

# ---------------------------------------------------------------- lo que hace falta

# La lista es la de todos los escritorios (instalador/requisitos).
cosas() {
  # shellcheck disable=SC2086
  requisitos hyprland ${compilar:+compilar}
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
  v=$(version_de hyprland)
  sirve hyprland "$v" || fallar "Necesita Hyprland 0.57 o más nuevo, y tienes ${v:-otro}." "It needs Hyprland 0.57 or newer, and you have ${v:-another}."
}

# Lo mismo que revisar, para quien lo pinte (instalador/LEEME.md): un renglón por cosa, sin parar en la
# primera que falte.
contar() {
  local v
  echo "instalado|$(hay test -e "$estado/rutas")"
  echo "idioma|$(puesto general language)"
  echo "acento|$(gsettings get org.gnome.desktop.interface accent-color 2>/dev/null | tr -d "'")|$(puesto notch accent)"
  v=$(version_de hyprland)
  [[ ! $v ]] || echo "version|$(hay sirve hyprland "$v")|Hyprland $v"
  cosas | para_ventana
  if ! viejos; then
    gjs -m "$comun/ajustes.js" leer "$toml" notch.bar_position=top notch.accent=system | sed 's/^/ajuste|/;s/=/|/'
  fi
}

# ---------------------------------------------------------------- poner

poner_sesion() {
  local a copia bak
  # Por si acaso, como con GNOME: esto lo escribe la barra al abrir (services/windows.rs).
  for a in "$config"/gtk-{3,4}.0/gtk.css; do
    [[ ! -e $a ]] || apartar "$a"
  done
  poner_kitty
  if [[ -e $entrada ]] && ! grep -qxF -- "$entrada" "$estado/rutas" && ! cmp -s -- "$aqui/entrada.lua" "$entrada"; then
    bak=$entrada.bak-$(date +%Y%m%d%H%M)
    cp -p -- "$entrada" "$bak"
    echo "$bak" > "$estado/respaldo"
    di "Guardé $entrada en $bak" "Kept $entrada as $bak"
  fi
  for a in "${generados[@]}"; do apartar "$a"; done
  escribir_config >/dev/null
  archivo 644 "$aqui/entrada.lua" "$entrada"
  archivo 755 "$aqui/rescate.sh" "$rescate"
  archivo 644 "$aqui/nosbar-rescate.service" "$unidad"
  archivo 644 "$aqui/portales.conf" "$portales"
  if [[ -e $tipos_gnome ]]; then
    apartar "$tipos"
    mkdir -p "${tipos%/*}"
    ln -sfnT "$tipos_gnome" "$tipos"
  fi
  apartar "$quiere"
  mkdir -p "${quiere%/*}"
  ln -sfnT "../${unidad##*/}" "$quiere"
  recargar_unidades
  copia=$(mktemp)
  sed "s|@entrada@|$entrada|" "$aqui/hyprland-nosbar.desktop" > "$copia"
  archivo 644 "$copia" "$acceso"
  rm "$copia"
}

# ---------------------------------------------------------------- todo junto

if [[ $solo_revisar ]]; then
  contar
  exit
fi

revisar

como_entrar() {
  di "Falta la entrada en la pantalla de inicio de sesión. Es lo único que pide root:" \
    "The entry of the login screen is missing. It is the only thing that needs root:"
  echo "  sudo install -Dm644 '$acceso' '$accesos/${acceso##*/}'"
}

if [[ $ver ]]; then
  if [[ $compilar ]]; then
    di "Compilo en release" "Would build it in release"
  else
    [[ -x $nuevo ]] || di "No hay binario en $nuevo" "There is no binary at $nuevo"
  fi
  ver_rutas "$bin" "$comando" "$entrada" "$rescate" "$unidad" "$quiere" "$portales" "$tipos" "$acceso"
  di "Pongo las aplicaciones en $datos/applications" "Would add its apps to $datos/applications"
  [[ -e $assets ]] || di "Pongo $assets" "Would add $assets"
  ver_paquete
  di "Escribo la configuración de la sesión en $generada; user.lua es tuyo y no lo toco" \
    "Would write the session's config in $generada; user.lua is yours and stays"
  di "La barra escribe $config/gtk-{3,4}.0/nosbar.css y los importa en gtk.css, y pone sus temas en $datos/themes/nosbar-*" \
    "The bar writes $config/gtk-{3,4}.0/nosbar.css and imports them in gtk.css, and adds its themes in $datos/themes/nosbar-*"
  [[ ! -e $kitty ]] || grep -qxF -- "$incluye" "$kitty" || di "Agrego a $kitty: $incluye" "Would add to $kitty: $incluye"
  for a in "${ajustes[@]}"; do di "Pongo ${a%%=*} en ${a#*=}" "Would set ${a%%=*} to ${a#*=}"; done
  hay_acceso || como_entrar
  exit
fi

pasos=(${compilar:+compilar} barra aplicaciones)
((${#ajustes[@]} == 0)) || pasos+=(ajustes)
pasos+=(sesion)
paso "pasos|${pasos[*]}"
if [[ $compilar ]]; then
  paso "paso|compilar"
  compilar
fi
[[ -x $nuevo ]] || fallar "No hay binario en $nuevo." "There is no binary at $nuevo."
"$nuevo" help >/dev/null || fallar "Ese binario no corre." "That binary does not run."

paso "paso|barra"
trap 'di "No terminó. $aqui/desinstalar.sh deja todo como estaba." "It did not finish. $aqui/desinstalar.sh puts everything back." >&2' ERR
mkdir -p "$estado"
if [[ ! -e $estado/rutas ]]; then
  [[ ! -e $toml ]] || cp "$toml" "$estado/settings.toml"
  gsettings get org.gnome.desktop.interface gtk-theme > "$estado/gtk-theme" 2>/dev/null || true
  : > "$estado/rutas"
fi
poner_barra
poner_paquete
paso "paso|aplicaciones"
poner_aplicaciones
poner_assets
((${#ajustes[@]} == 0)) || paso "paso|ajustes"
poner_ajustes
paso "paso|sesion"
poner_sesion

# Dentro de esta sesión, la configuración la lee Hyprland solo y la barra se vuelve a abrir. Para
# entrar la primera vez hay que salir de la que esté abierta.
corre=$(barra nosbar-session)
if [[ $corre ]]; then
  [[ $(readlink "/proc/$corre/exe") != *" (deleted)" ]] || "$bin" session restart
  paso "fin|al-dia"
  di "Listo, la barra ya está al día." "Done, the bar is up to date."
elif hay_acceso; then
  paso "fin|sesion"
  di "Listo. Cierra sesión y al entrar escoge «Hyprland (nosbar)»." "Done. Log out and choose \"Hyprland (nosbar)\" when you log in."
else
  como_entrar
  paso "fin|entrada"
  di "Listo. Con esa entrada puesta, cierra sesión y al entrar escoge «Hyprland (nosbar)»." "Done. With that entry in place, log out and choose \"Hyprland (nosbar)\" when you log in."
fi
