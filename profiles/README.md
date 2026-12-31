# Perfiles de i3

`i3/config` es la base. Lo que cambia entre una máquina virtual y un equipo físico (atajos, autostart, picom, DPI) va en un perfil, que i3 carga con el `include ~/.config/i3-local/*.conf` del final de la base. Los enlaces los hace `install.sh --vm` o `install.sh --laptop`, y lo que reemplaza lo guarda en `~/.local/state/nosbar-backup-<fecha>/`.

- `vm/`: VirtualBox, VMware o QEMU, sin picom y con los atajos de Aylur.
- `laptop/`: un equipo físico, con picom y otros atajos.
- `common/`: lo que usan los dos, que es `theme-mono` y los colores de la barra en GTK e íconos.

En GNOME y en Hyprland nada de esto se usa.

## Qué va dónde

| Archivo del repo | Destino | Notas |
|---|---|---|
| `i3/config` | `~/.config/i3/config` | igual en los dos |
| `profiles/<perfil>/i3.conf` | `~/.config/i3-local/profile.conf` | |
| `profiles/<perfil>/bin/` | `~/.config/i3-local/bin` | los configs llaman `~/.config/i3-local/bin/...` |
| `profiles/<perfil>/nosbar.toml` | se queda ahí | la barra lo busca junto al `i3.conf` del perfil: los defaults de Ajustes |
| `profiles/laptop/picom.conf` | `~/.config/picom/picom.conf` | solo laptop |
| `profiles/<perfil>/Xresources` | `~/.Xresources` | se tiene que cargar **antes** de i3, que escala los gaps con `Xft.dpi` al arrancar; en una pantalla HiDPI el DPI se sube aquí y en `xsettingsd.conf` |
| `profiles/<perfil>/xsettingsd.conf` | `~/.config/xsettingsd/xsettingsd.conf` | plantilla de `theme-mono` (DPI y cursor) |
| `profiles/common/bin/theme-mono` | `~/.config/i3-local/theme-mono` | colores de la barra en GTK; si lo corres a mano con la barra abierta, se lo pasa a ella |
| `profiles/common/bin/on-theme` | `~/.config/nosbar/on-theme` | lo corre la barra cuando cambia de tema |
| `profiles/common/bin/session-exec` | `~/.config/i3-local/session-exec` | abre la barra y la terminal con el `session-env` del perfil |
| `profiles/common/themes/*` | `~/.local/share/themes/` | `nosfeik-dark`, `nosfeik-light` y `nosfeik-midnight` (GTK3 y GTK4 sin libadwaita) |
| `profiles/common/icons/nosfeik-grey/index.theme` | `~/.local/share/icons/nosfeik-grey/` | carpeta real; `places/` enlazado a kora-pgrey |
| `~/.xinitrc` (generado) | inicio con `startx` | carga `~/.xprofile`, `~/.Xresources` y los hooks de xinit antes de i3 |

`vm/bin/lock` es un enlace al de `laptop/`. La VM no corre xss-lock: ahí el bloqueo antes de suspender lo hace la barra.

## GTK4 y kitty en una VM

`session-exec` aplica `vm/bin/session-env` a lo que abren la barra, la terminal y los accesos directos del perfil. Va después del inicio del método de entrada del gestor de login: exportar `GTK_IM_MODULE` en `.xprofile` puede impedir que `im-config` lo arranque. Si no hay un daemon tuyo (IBus, Fcitx, UIM, SCIM, Nimf, HIME o gcin) pone `GTK_IM_MODULE=simple`, porque con el `ibus-gtk4` de Kali y sin `ibus-daemon` las apps de GTK4 no llegan a abrir en VirtualBox y truenan en VMware.

En VirtualBox kitty se abre con `vm/bin/kitty`, que exporta `LIBGL_ALWAYS_SOFTWARE=1`: con la aceleración 3D del hipervisor se ven mal las divisiones y los bordes. El instalador también pone un `kitty.desktop` y un `kitty-open.desktop` que lo usan, y los quita si después lo corres con otro perfil.

`bash tests/vm-graphics.sh` prueba esas dos cosas sin servidor gráfico.

## Atajos del perfil laptop

Los de la base (terminal, launcher, portapapeles, Ajustes, wallpapers, workspaces, volumen y capturas con Print) son los mismos en los dos.

| Tecla | Acción |
|---|---|
| Super+E, Super+G | Nautilus, Firefox |
| Super+A, Super+Shift+Q | ajustes rápidos, menú de apagado |
| Super+L | bloquear |
| Super+S, Super+Shift+S | captura de una región, barra de captura (foto o video) |
| Super+Ctrl+Alt+B | reiniciar la barra |
| Super+T, Super+F, Super+Shift+F | flotante, pantalla completa, `tabbed`/`split` |
| Super+flechas, Super+Ctrl+H/J/K/L | foco |
| Super+Shift+flechas, Super+Shift+H/J/K/L | mover la ventana |
| Super+Alt+flechas, Super+Alt+H/J/K/L | cambiar su tamaño |
| Super+Shift+N | modo resize |
| Super+Shift+1…0 | llevar la ventana a otro workspace y seguirla |
| Super+Alt+1…0 | llevarla sin seguirla |
| Super+rueda, Super+Shift+Z/X | workspace ocupado anterior o siguiente |
| Super+Z/X | workspace anterior o siguiente, aunque esté vacío |
| Super+Shift+V, Super+Alt+V | scratchpad: enseñar, mandar |
