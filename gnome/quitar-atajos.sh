#!/bin/bash
# Le regresa a GNOME los atajos que le quitó instalar-atajos.sh.
set -euo pipefail
aqui=$(cd "$(dirname "$(readlink -f "$0")")" && pwd)
# shellcheck source-path=SCRIPTDIR
source "$aqui/atajos-comun.sh"
correr regresar
