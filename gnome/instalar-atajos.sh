#!/bin/bash
# Le quita a GNOME nada más los atajos que chocan con los de nosbar y guarda lo que había.
# Se regresan con quitar-atajos.sh.
#   instalar-atajos.sh       los quita
#   instalar-atajos.sh ver   nada más dice cuáles chocan
set -euo pipefail
aqui=$(cd "$(dirname "$(readlink -f "$0")")" && pwd)
# shellcheck source-path=SCRIPTDIR
source "$aqui/atajos-comun.sh"
case ${1:-instalar} in
  instalar | ver) correr "${1:-instalar}" ;;
  *) echo "$(di uso usage): $0 [ver]" >&2; exit 2 ;;
esac
