#!/bin/sh
# Va en ~/.local/bin/nosbar. En GNOME y en Hyprland corre el que puso instalar.sh; en i3, el
# siguiente del PATH, que es el que ya usaba.
nuevo=$HOME/.local/lib/nosbar/nosbar
case ${XDG_CURRENT_DESKTOP-} in
  *GNOME* | *Hyprland*) ;;
  *)
    # El PATH puede traer esta carpeta repetida: se reconoce por el archivo, no por la ruta.
    set -f
    IFS=:
    for d in $PATH; do
      otro=${d:-.}/nosbar
      if [ -f "$otro" ] && [ -x "$otro" ] && ! [ "$otro" -ef "$0" ]; then
        exec "$otro" "$@"
      fi
    done
    ;;
esac
exec "$nuevo" "$@"
