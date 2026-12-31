# Lo que comparten instalar.sh y desinstalar.sh ($aqui: esta carpeta). Lo de cualquier escritorio está
# en ../gnome/instalacion-comun.sh.
# shellcheck shell=bash disable=SC2034,SC2154
escritorio=hyprland
# shellcheck source-path=SCRIPTDIR source=../gnome/instalacion-comun.sh
source "$aqui/../gnome/instalacion-comun.sh"

lib=${bin%/*}
# La configuración la escribe nosbar (services/hypr/config.rs). user.lua y los atajos (nosbar.json) son
# de la persona y no están en la lista: aquí no se tocan.
generada=$config/nosbar/hyprland
generados=("$generada"/{hyprland,nosbar,nosbar-good}.lua)
escribir_config() {
  "$bin" session config
}
# Lo que abre la entrada de la pantalla de inicio de sesión: así, con la que ya está no hace falta root.
entrada=$config/hypr/hyprland-nosbar.lua
acceso=$lib/hyprland-nosbar.desktop
accesos=${NOSBAR_SESIONES:-/usr/share/wayland-sessions}
# Lo que abre la del paquete de una distribución (packaging/al-sistema), que es la misma para todos.
abre=/usr/lib/nosbar/hyprland-session
# Lo que regresa la configuración de nosbar si Hyprland se cae. No va en ~/.config/systemd/user, que es
# de la persona.
rescate=$lib/hyprland-rescate
unidad=$datos/systemd/user/nosbar-rescate.service
quiere=$datos/systemd/user/hyprland-session.target.wants/nosbar-rescate.service
# Quién contesta en Hyprland lo que piden las aplicaciones: con el de siempre no les llega el acento.
portales=$config/xdg-desktop-portal/hyprland-portals.conf
# Con qué abre cada tipo de archivo. La lista de GNOME nada más cuenta en GNOME, y sin ella aquí las
# carpetas las abre kitty y las imágenes un navegador. Lo que haya escogido la persona va primero.
tipos=$datos/applications/hyprland-mimeapps.list
tipos_gnome=/usr/share/applications/gnome-mimeapps.list

# Si alguna entrada de la pantalla de inicio abre la nuestra.
hay_acceso() {
  local f
  for f in "$accesos"/*.desktop; do
    # Con o sin comillas, y con la ruta o con $HOME.
    # shellcheck disable=SC2016
    sed -n 's/^Exec=//p' "$f" 2>/dev/null | sed "s|\\\\*\\\$HOME|$HOME|g" | grep -qF -e "$entrada" -e "$abre" && return
  done
  return 1
}

# Que systemd vea las unidades de ahora. Sin sesión de systemd las ve al entrar.
recargar_unidades() {
  systemctl --user daemon-reload 2>/dev/null || true
}
