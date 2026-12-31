# Qué hay en la máquina y qué le falta a nosbar: la distribución, el escritorio y la lista de
# requisitos. Lo usan el instalador del paquete (packaging/install) y los de cada escritorio, por
# instalacion-comun.sh. Aquí nada escribe ni instala.
# shellcheck shell=bash disable=SC2034
revisa=$(dirname "$(readlink -f "${BASH_SOURCE[0]}")")

# ---------------------------------------------------------------- el idioma

# El de la barra si ya está puesta, y si no el del sistema. NOSBAR_IDIOMA (es, en) le gana a los dos.
cual_idioma() {
  local l toml=${XDG_CONFIG_HOME:-$HOME/.config}/nosbar/settings.toml
  l=${NOSBAR_IDIOMA:-$(sed -n '/^\[general\]/,/^\[/s/^language *= *"\(.*\)".*/\1/p' "$toml" 2>/dev/null)} || true
  if [[ $l != @(es|en) ]]; then
    l=${LC_ALL:-${LC_MESSAGES:-${LANG:-}}}
    # LANGUAGE nada más cuenta con un idioma puesto, como en gettext.
    [[ ! ${LANGUAGE-} || $l = @(|C|POSIX|C.*) ]] || l=$LANGUAGE
  fi
  if [[ $l = es* ]]; then echo es; else echo en; fi
}
idioma=$(cual_idioma)
# Para los .js de gnome/.
export NOSBAR_IDIOMA=$idioma
di() { # español, inglés
  if [[ $idioma = es ]]; then printf '%s\n' "$1"; else printf '%s\n' "$2"; fi
}

# ---------------------------------------------------------------- la máquina

de_sistema() { # una clave de os-release
  (
    f=/etc/os-release
    [[ -e $f ]] || f=/usr/lib/os-release
    # shellcheck disable=SC1090
    . "$f" 2>/dev/null || true
    printf '%s\n' "${!1-}"
  )
}

# arch, debian, fedora u opensuse: la familia, que es de donde salen los paquetes. Vacío si es otra.
cual_distro() {
  local d
  for d in $(de_sistema ID) $(de_sistema ID_LIKE); do
    case $d in
      arch | archlinux) echo arch; return ;;
      debian | ubuntu) echo debian; return ;;
      fedora | rhel) echo fedora; return ;;
      opensuse* | suse) echo opensuse; return ;;
    esac
  done
}

instala_con() { # distribución, y algo más si es sin preguntar: el comando, al que nada más le faltan los paquetes
  case $1 in
    arch) echo "sudo pacman -S --needed${2:+ --noconfirm}" ;;
    debian) echo "sudo apt${2:+-get -y} install" ;;
    fedora) echo "sudo dnf${2:+ -y} install" ;;
    opensuse) echo "sudo zypper${2:+ --non-interactive} install" ;;
  esac
}

version_de() { # gnome o hyprland; vacío si no está
  local v=
  case $1 in
    gnome) v=$(gnome-shell --version 2>/dev/null | sed -n 's/^GNOME Shell \([0-9][0-9.]*\).*/\1/p') || true ;;
    hyprland) v=$(Hyprland --version 2>/dev/null | sed -n '1s/^Hyprland v\{0,1\}\([0-9][0-9.]*\).*/\1/p') || true ;;
  esac
  printf '%s\n' "$v"
}

# Las versiones con las que sirve: en GNOME, las que dice la extensión; en Hyprland, desde la 0.57, porque
# la configuración que escribe nosbar es la de Lua de esa.
pide() {
  case $1 in
    gnome) sed -n 's/.*"shell-version" *: *\[\(.*\)\].*/\1/p' "$revisa/../gnome/nosbar@nosfeik/metadata.json" | tr -d '" ' | sed 's/,/, /g' ;;
    hyprland) echo '0.57+' ;;
  esac
}
sirve() { # gnome o hyprland, versión
  case $1 in
    gnome) [[ ", $(pide gnome)," = *", ${2%%.*},"* && $2 ]] ;;
    hyprland) [[ $2 && $(printf '0.57\n%s\n' "$2" | sort -V | head -n1) = 0.57 ]] ;;
  esac
}

# ---------------------------------------------------------------- los requisitos

hay() {
  if "$@" >/dev/null; then echo si; else echo no; fi
}

es_de() { # nvidia, asus, arch
  case $1 in
    nvidia) grep -qsi 0x10de /sys/bus/pci/devices/*/vendor ;;
    asus) grep -qsi asus /sys/class/dmi/id/sys_vendor ;;
    *) [[ $(cual_distro) = "$1" ]] ;;
  esac
}

bibliotecas=(/usr/lib/x86_64-linux-gnu /usr/lib64 /lib64 /usr/lib /lib /usr/local/lib)
trae_fuente() { # si el paquete la trae (fuentes/lista: archivo|familia)
  grep -qsF "|$1|" "$revisa/../fuentes/lista"
}
tiene() { # una prueba de la lista
  local que=${1%%:*} cosa=${1#*:} d
  case $que in
    cmd)
      for d in ${cosa//,/ }; do
        if command -v "$d" >/dev/null; then return 0; fi
      done
      ;;
    lib)
      for d in "${bibliotecas[@]}"; do
        if [[ -e $d/$cosa ]]; then return 0; fi
      done
      ;;
    exe)
      for d in /usr/lib /usr/libexec /usr/local/lib /usr/local/libexec "${bibliotecas[@]}"; do
        if [[ -x $d/$cosa && ! -d $d/$cosa || -x $d/$cosa/$cosa ]]; then return 0; fi
      done
      ;;
    dato | extension)
      [[ $que = dato ]] || cosa=gnome-shell/extensions/$cosa
      while IFS= read -r d; do
        if [[ -e $d/$cosa ]]; then return 0; fi
      done < <(tr : '\n' <<< "${XDG_DATA_HOME:-$HOME/.local/share}:${XDG_DATA_DIRS:-/usr/local/share:/usr/share}")
      ;;
    fuente) trae_fuente "$cosa" || [[ $(fc-list ":family=$cosa" file 2>/dev/null) ]] && return 0 ;;
  esac
  return 1
}

# Para la ventana: de lo necesario nada más el nombre, y de lo que falta el de su paquete.
para_ventana() {
  awk -F'|' 'BEGIN {OFS = "|"} $1 == "necesario" {print $1, $2, $2 == "no" && $6 != "" ? $6 : $3; next} {print $1, $2, $3, $4, $5}'
}

# De los paquetes de una columna, los que esta máquina puede instalar. Nada más en Debian, donde lo que hay
# cambia de una derivada a otra y con un nombre que no esté apt no instala ninguno. Sin nada que decir (las
# listas todavía no se bajan) se cree todo.
conocidos() {
  [[ $1 = debian ]] || return 0
  sed '/^#/d' "$revisa/requisitos" | cut -d'|' -f6 | tr ' ' '\n' | sort -u | sed '/^-*$/d' |
    LC_ALL=C xargs apt-cache madison 2>/dev/null | cut -d'|' -f1 | tr -d ' ' | sort -u || true
}

# Lo que hace falta, uno por renglón: clase|si o no|nombre|para qué|en inglés|paquete|de dónde. El paquete
# va vacío si esa distribución no lo tiene.
requisitos() { # gnome o hyprland, y además compilar o repo
  local para clase prueba nombre arch debian fedora opensuse es en url distro paquete p hay_de
  distro=$(cual_distro)
  hay_de=$(conocidos "$distro")
  while IFS='|' read -r para clase prueba nombre arch debian fedora opensuse es en url; do
    [[ $para && $para != \#* && " todos $* " = *" $para "* ]] || continue
    if [[ $prueba = *+* ]]; then
      es_de "${prueba%%+*}" || continue
      prueba=${prueba#*+}
    fi
    paquete=
    [[ ! $distro ]] || paquete=${!distro}
    paquete=${paquete#-}
    if [[ $hay_de ]]; then
      for p in $paquete; do
        grep -qxF -- "$p" <<< "$hay_de" || paquete=
      done
    fi
    echo "$clase|$(hay tiene "$prueba")|$nombre|$es|$en|$paquete|$url"
  done < "$revisa/requisitos"
}
