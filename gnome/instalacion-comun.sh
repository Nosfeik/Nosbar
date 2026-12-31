# Lo que comparten instalar.sh y desinstalar.sh, los de aquí y los de los otros escritorios ($aqui:
# la carpeta de quien lo llama; $escritorio: cuál es, si no es GNOME).
# shellcheck shell=bash disable=SC2016,SC2034,SC2154
comun=$(dirname "$(readlink -f "${BASH_SOURCE[0]}")")
repo=$(dirname "$comun")
escritorio=${escritorio:-gnome}
uuid=nosbar@nosfeik
datos=${XDG_DATA_HOME:-$HOME/.local/share}
config=${XDG_CONFIG_HOME:-$HOME/.config}
# El binario va aparte, donde lo busca la extensión (puente.js), y es uno para todos los
# escritorios; en el PATH queda nosbar.sh, que en i3 sigue usando el de siempre.
bin=$HOME/.local/lib/nosbar/nosbar
comando=$HOME/.local/bin/nosbar
extension=$datos/gnome-shell/extensions/$uuid
assets=$HOME/.config/eww/assets
fuentes=$datos/fonts/nosbar
# De dónde sale nosbar. Del repo se compila; de un paquete ya armado (packaging/armar, que deja un
# VERSION) nada se compila; y del sistema (packaging/al-sistema, que además deja en `sistema` la ruta del
# binario) ni se copia: lo de la persona apunta a lo que ya puso el paquete de la distribución.
armado='' sistema='' nuevo=$repo/shell/target/release/nosbar
# Una copia del instalador, para poder quitarlo aunque ya no esté la carpeta de donde salió.
copia=${bin%/*}/instalador
orden=$HOME/.local/bin/nosbar-setup
if [[ -e $repo/VERSION ]]; then
  armado=1 nuevo=$repo/bin/nosbar
  if [[ -e $repo/sistema ]]; then
    sistema=$(< "$repo/sistema") nuevo=$sistema
  elif [[ ! -e $nuevo ]]; then
    nuevo=$bin
  fi
fi
# Con su propio nombre por escritorio: en i3 no existe y kitty ni lo busca.
kitty=$config/kitty/kitty.conf
incluye='globinclude nosbar-${XDG_CURRENT_DESKTOP}.conf'
# rutas: lo que puso el instalador. antes/: lo que había en cada una. extensiones.json: las que
# estaban prendidas. settings.toml: una copia.
# compartidas: las que ya había puesto otro escritorio, que es quien sabe qué había antes.
estados=${XDG_STATE_HOME:-$HOME/.local/state}/nosbar
estado=$estados/instalacion-$escritorio
# Quien compila o prueba lo puede traer en "memory": así no se guardaría nada.
unset GSETTINGS_BACKEND

# shellcheck source=../instalador/revisar.sh
source "$repo/instalador/revisar.sh"

fallar() { # español, inglés
  di "$@" >&2
  exit 1
}

# Para el instalador con ventana (instalador/): en qué paso va, en un renglón que empieza con \036.
# Desde la terminal no sale nada.
paso() {
  [[ ! ${NOSBAR_PASOS-} ]] || printf '\036%s\n' "$*"
}

# Uno a la vez.
exec 9< "$comun/instalacion-comun.sh"
flock -n 9 || fallar "Ya hay otro corriendo." "Another one is already running."

# GNOME y GTK le creen al índice de la carpeta de íconos mientras la carpeta no sea más nueva, y poner
# uno en scalable/apps no la cambia: uno que no esté en el índice sale como el engrane genérico.
refrescar_iconos() {
  local carpeta=$datos/icons/hicolor
  [[ -e $carpeta/icon-theme.cache ]] || return 0
  # Sin quién lo rehaga, con la carpeta más nueva ya no le hacen caso.
  gtk-update-icon-cache -qtf "$carpeta" 2>/dev/null || touch "$carpeta"
}

extensiones() {
  gjs -m "$aqui/extensiones.js" "$1" "$estado/extensiones.json"
}

# La barra que abrió la extensión desde ese binario, o la que cuida `nosbar session` si se le dice.
# El editor también puede ser hijo de GNOME, pero lleva argumentos.
barra() { # [quién la abre]
  local p suyo quien=${1:-gnome-shell}
  suyo=$(readlink -f "$bin")
  for p in $(pgrep -u "$UID" -x nosbar); do
    if [[ $(readlink "/proc/$p/exe") =~ ^"$suyo"(\ \(deleted\))?$ && $(tr -cd '\0' < "/proc/$p/cmdline" | wc -c) = 1 &&
      $(cat "/proc/$(padre "$p")/comm") = "$quien" ]]; then
      echo "$p"
    fi
  done 2>/dev/null
}

padre() {
  awk '/^PPid:/ {print $2}' "/proc/$1/status"
}

# ---------------------------------------------------------------- los otros escritorios

# El estado de los otros que también están instalados.
otros() {
  local e
  for e in "$estados"/instalacion-*/rutas; do
    [[ ! -e $e || $e = "$estado/rutas" ]] || echo "${e%/rutas}"
  done
}

# Quién más puso esa ruta.
de_otro() {
  local e
  while IFS= read -r e; do
    if grep -qxF -- "$1" "$e/rutas"; then
      echo "$e"
      return
    fi
  done < <(otros)
}

# Lo que había antes en esa ruta se lo queda el otro, para cuando él la quite. Eso lo sabe quien llegó
# primero: el que llegó después la tiene en compartidas (gnome/instalar.sh de antes no la apuntaba).
heredar() { # ruta, estado del otro
  local ruta=$1 otro=$2
  if grep -qsxF -- "$ruta" "$otro/compartidas"; then
    grep -vxF -- "$ruta" "$otro/compartidas" > "$otro/compartidas.nuevo" || true
    mv -f -- "$otro/compartidas.nuevo" "$otro/compartidas"
    [[ -s $otro/compartidas ]] || rm -- "$otro/compartidas"
  elif [[ $escritorio = gnome ]] || grep -qsxF -- "$ruta" "$estado/compartidas"; then
    return 0
  fi
  rm -rf -- "$otro/antes$ruta"
  if [[ -e $estado/antes$ruta || -L $estado/antes$ruta ]]; then
    mkdir -p "$(dirname "$otro/antes$ruta")"
    cp -a -- "$estado/antes$ruta" "$otro/antes$ruta"
  fi
}

# ---------------------------------------------------------------- poner

# Guarda, una sola vez, lo que había en esa ruta.
apartar() {
  grep -qxF -- "$1" "$estado/rutas" && return
  local antes=$estado/antes$1
  if [[ $(de_otro "$1") ]]; then
    echo "$1" >> "$estado/compartidas"
  elif [[ -e $1 || -L $1 ]]; then
    mkdir -p "$(dirname "$antes")"
    rm -rf -- "$antes"
    cp -a -- "$1" "$antes"
  fi
  echo "$1" >> "$estado/rutas"
}

archivo() { # permisos origen destino
  apartar "$3"
  # El que ya está igual no se toca: así se sabe si la barra abierta es de otro.
  if [[ ! -L $3 ]] && cmp -s -- "$2" "$3"; then
    chmod "$1" "$3"
    return
  fi
  mkdir -p "$(dirname "$3")"
  install -m "$1" -- "$2" "$3.nuevo"
  mv -fT -- "$3.nuevo" "$3"
}

enlace() { # a dónde, destino
  apartar "$2"
  mkdir -p "$(dirname "$2")"
  if [[ -d $2 && ! -L $2 ]]; then rm -rf -- "$2"; fi
  ln -sfnT -- "$1" "$2.nuevo"
  mv -fT -- "$2.nuevo" "$2"
}

# De un jalón: la sesión abierta sigue leyendo lo de la carpeta vieja.
carpeta() { # origen destino
  apartar "$2"
  mkdir -p "$(dirname "$2")"
  if [[ ! -L $2 ]] && diff -rq "$1" "$2" >/dev/null 2>&1; then
    rm -rf -- "$1"
  elif [[ -e $2 || -L $2 ]]; then
    # No todos los sistemas de archivos pueden, ni todos los mv.
    if ! mv --exchange -T -- "$1" "$2" 2>/dev/null; then
      rm -rf -- "$2.viejo"
      mv -T -- "$2" "$2.viejo"
      mv -T -- "$1" "$2"
      rm -rf -- "$2.viejo"
    fi
    rm -rf -- "$1"
  else
    mv -T -- "$1" "$2"
  fi
}

# Lo que va aparte: el editor de imágenes y, si no hay, el avatar y los íconos de apagado.
aplicaciones=$comun/aplicaciones

poner_aplicaciones() {
  local a copia
  [[ -d $aplicaciones ]] || return 0
  # Los íconos primero: con el .desktop se entera el escritorio, y ahí los busca.
  for a in "$aplicaciones"/*.svg; do
    [[ -e $a ]] || continue
    archivo 644 "$a" "$datos/icons/hicolor/scalable/apps/${a##*/}"
  done
  refrescar_iconos
  copia=$(mktemp)
  for a in "$aplicaciones"/*.desktop; do
    [[ -e $a ]] || continue
    # Con la ruta completa: en el PATH puede salir el de i3.
    sed "s|^\(Try\)\?Exec=nosbar|\1Exec=$bin|" "$a" > "$copia"
    archivo 644 "$copia" "$datos/applications/${a##*/}"
  done
  rm "$copia"
  refrescar_aplicaciones
}

refrescar_aplicaciones() {
  if command -v update-desktop-database >/dev/null && [[ -d $datos/applications ]]; then
    update-desktop-database -q "$datos/applications" || true
  fi
}

poner_assets() {
  local tmp=$HOME/.config/eww/.assets.nuevo
  # Los que puso otro escritorio también son de éste: se van con el último.
  if [[ -e $assets ]]; then
    [[ ! $(de_otro "$assets") ]] || apartar "$assets"
    return 0
  fi
  rm -rf -- "$tmp"
  mkdir -p "$tmp/powermenu"
  cp "$repo/eww/assets/avatar.png" "$tmp/"
  cp "$repo"/eww/assets/powermenu/*.png "$tmp/powermenu/"
  carpeta "$tmp" "$assets"
}

compilar() {
  (cd "$repo/shell" && "${NOSBAR_CARGO:-cargo}" build --release --bin nosbar)
}

# El binario y el comando. En la copia de la persona, el binario es el del paquete.
poner_barra() {
  if [[ $sistema ]]; then
    enlace "$sistema" "$bin"
  else
    archivo 755 "$nuevo" "$bin"
  fi
  archivo 755 "$comun/nosbar.sh" "$comando"
}

# Lo que nada más trae un paquete ya armado: las fuentes que casi ninguna distribución tiene, cada una si
# hace falta, y la copia del instalador.
poner_paquete() {
  local f familia tmp hubo=
  [[ $armado ]] || return 0
  if [[ ! $sistema ]]; then
    while IFS='|' read -r f familia _; do
      [[ $f && $f != \#* && -e $repo/fuentes/$f ]] || continue
      # La que ya puso éste se actualiza; la que puso la persona o su distribución se queda.
      # shellcheck disable=SC2143
      [[ ! $(fc-list ":family=$familia" file | grep -vF -- "$fuentes/") ]] || continue
      archivo 644 "$repo/fuentes/$f" "$fuentes/$f"
      hubo=1
    done < "$repo/fuentes/lista"
    [[ ! $hubo ]] || fc-cache "$fuentes" || true
  fi
  if [[ $repo -ef $copia ]]; then
    apartar "$copia"
  else
    tmp=${copia%/*}/.instalador.nuevo
    rm -rf -- "$tmp"
    mkdir -p "$tmp"
    cp -RL "$repo"/{VERSION,install,instalar,instalador,gnome,hyprland,eww,fuentes} "$tmp/"
    carpeta "$tmp" "$copia"
  fi
  [[ $sistema ]] || enlace "../lib/nosbar/instalador/install" "$orden"
}

# Lo que pondría poner_paquete, para --ver.
ver_paquete() {
  [[ $armado ]] || return 0
  [[ $sistema || ! -e $repo/fuentes/lista ]] || di "Pongo en $fuentes las fuentes que falten" "Would add the missing fonts to $fuentes"
  if [[ $repo -ef $copia ]]; then return 0; fi
  if [[ $sistema ]]; then ver_rutas "$copia"; else ver_rutas "$copia" "$orden"; fi
}
ver_rutas() {
  local r
  for r in "$@"; do
    if [[ -e $r || -L $r ]]; then di "Reemplazo $r" "Would replace $r"; else di "Pongo $r" "Would add $r"; fi
  done
}

# kitty se queda sin su barra cuando apagas los títulos; el archivo lo escribe la barra
# (services/windows.rs) y aquí nada más se incluye.
poner_kitty() {
  [[ -e $kitty ]] || return 0
  apartar "$kitty"
  if ! grep -qxF -- "$incluye" "$kitty"; then
    [[ ! $(tail -c1 "$kitty") ]] || echo >> "$kitty"
    echo "$incluye" >> "$kitty"
  fi
}

# ---------------------------------------------------------------- los ajustes

toml=$config/nosbar/settings.toml

puesto() { # sección y clave de settings.toml, sin prender gjs
  sed -n "/^\[$1\]/,/^\[/s/^$2 *= *\"\(.*\)\".*/\1/p" "$toml" 2>/dev/null || true
}

# Los de cuando se llamaba aylur-shell: la barra los copia al abrir si no hay settings.toml
# (services::util::adopt_old_files), entonces no hay que escribirle uno antes.
viejos() {
  local d
  [[ ! -e $toml ]] || return 1
  for d in "$config" "$datos" "${XDG_STATE_HOME:-$HOME/.local/state}"; do
    [[ ! -d $d/aylur-shell ]] || return 0
  done
  return 1
}

poner_ajustes() {
  local a
  ((${#ajustes[@]})) || return 0
  if [[ $(barra; barra nosbar-session) ]]; then
    # Abierta, el archivo lo escribe ella.
    for a in "${ajustes[@]}"; do "$bin" settings set "${a%%=*}" "${a#*=}"; done
  elif viejos; then
    di "Se quedan los ajustes de aylur-shell." "The settings of aylur-shell stay."
  else
    gjs -m "$comun/ajustes.js" poner "$toml" "${ajustes[@]}"
  fi
}

# ---------------------------------------------------------------- quitar

# Deja como estaba todo lo de rutas que esté entre las que se le dicen; las de otro escritorio se quedan.
regresar_archivos() { # patrones de ruta
  local ruta otro p
  while IFS= read -r ruta; do
    # Nada más lo que pone instalar.sh, diga lo que diga la lista.
    for p in "$bin" "$comando" "$assets" "$copia" "$orden" "$fuentes/?*" "$datos/applications/?*" "$datos/icons/hicolor/?*" "$@"; do
      # shellcheck disable=SC2053
      [[ $ruta = $p ]] || continue
      otro=$(de_otro "$ruta")
      # El que llegó después y encontró el avatar ya puesto no lo apuntó.
      if [[ ! $otro && $ruta = "$assets" ]]; then
        otro=$(otros | head -n1)
        [[ ! $otro ]] || echo "$ruta" >> "$otro/rutas"
      fi
      if [[ $otro ]]; then
        heredar "$ruta" "$otro"
        break
      fi
      rm -rf -- "$ruta"
      if [[ -e $estado/antes$ruta || -L $estado/antes$ruta ]]; then
        cp -a -- "$estado/antes$ruta" "$ruta"
      fi
      break
    done
  done < "$estado/rutas"
  refrescar_iconos
}

# Lo último: las carpetas que quedaron vacías y lo guardado.
cerrar_estado() { # lo demás que haya que borrar de $estado
  [[ ! -d $fuentes ]] || rmdir --ignore-fail-on-non-empty "$fuentes"
  rmdir --ignore-fail-on-non-empty "${bin%/*}" "$HOME/.config/eww" 2>/dev/null || true
  refrescar_aplicaciones
  rm -rf -- "$estado/antes" "$estado/compartidas" "${@/#/$estado/}"
  if [[ -e $estado/settings.toml ]] && ! cmp -s "$estado/settings.toml" "$toml"; then
    di "Tu settings.toml se queda como está; el de antes de instalar es $estado/settings.toml" \
      "Your settings.toml stays as it is; the one from before installing is $estado/settings.toml"
  else
    rm -f -- "$estado/settings.toml"
  fi
  rm -- "$estado/rutas"
  rmdir --ignore-fail-on-non-empty "$estado" "$estados"
}
