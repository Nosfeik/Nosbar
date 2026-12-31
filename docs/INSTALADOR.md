# Instalar nosbar

*[In English](INSTALL.md)*

nosbar corre en **GNOME 51** y en **Hyprland 0.57 o más nuevo**, en x86_64. En otro escritorio no corre, y el instalador te lo dice antes de tocar algo. Estas son las distribuciones que traen esas versiones (yo la uso en Arch):

| | GNOME | Hyprland |
|---|---|---|
| Arch y derivadas | Sí | Sí |
| Debian testing | Sí | Sí |
| openSUSE Tumbleweed | Sí | Sí |
| Fedora 45 | Sí | Hyprland no está en sus repositorios |
| Ubuntu 26.10 | Sí | Trae la 0.56 |
| Debian 13, Ubuntu 26.04 | Traen un GNOME más viejo | Igual |

## Compilándola

No hay paquetes: se compila en tu máquina. Necesitas Rust y unos 5 GB de memoria libres.

```bash
git clone https://github.com/Nosfeik/Nosbar ~/Nosbar
~/Nosbar/instalar
```

Abre una ventana. Desde la terminal son `gnome/instalar.sh` y `hyprland/instalar.sh`. Se puede poner en los dos. Para actualizar, `git pull` y otra vez.

| Opción | Qué hace |
|---|---|
| `--ver` | Dice qué haría, sin tocar nada |
| `--sin-compilar` | Usa el binario que ya esté en `shell/target/release` |
| `--ajuste=notch.bar_position=left` | Empieza con un ajuste ya puesto. Se puede repetir |
| `--sin-atajos` | Le deja a GNOME los atajos que chocan. Nada más en el de GNOME |

Al terminar cierra sesión y vuelve a entrar, porque GNOME nada más busca extensiones nuevas al empezar. En Hyprland falta una cosa que sí pide root, la entrada de la pantalla de inicio, y ahí te sale el comando.

## Qué revisa

Lo **necesario** es poco: el escritorio, `gjs`, `libxkbcommon`, `fontconfig` y herramientas que casi siempre ya están. Sin eso no sigue.

Lo **opcional** sale con lo que hace cada cosa, por ejemplo `gpu-screen-recorder` para grabar la pantalla o `tesseract` para copiar el texto de una captura. Sin ellas la barra funciona y nada más falta esa parte.

Lo necesario que falte sale con el nombre de su paquete en tu distribución (Arch, Debian, Ubuntu, Fedora, openSUSE y las que salen de ellas). No instala nada de eso, y las fuentes tampoco: nada más te lo dice.

## Qué escribe

Todo en tu usuario: el binario en `~/.local/lib/nosbar`, el comando `nosbar` en `~/.local/bin`, y la extensión o la sesión. Si algo ya existía guarda cómo estaba, en `~/.local/state/nosbar`. Tus ajustes de nosbar no los pisa. En GNOME además apaga las extensiones que duplica y le quita los atajos que chocan, y también eso lo regresa.

## Quitarla

```bash
gnome/desinstalar.sh       # o hyprland/desinstalar.sh
```

Deja todo como estaba. Se quedan tus ajustes, tus notas y tu historial, en `~/.config/nosbar`, `~/.local/share/nosbar` y `~/.local/state/nosbar`. También sirve desde una TTY.

## Más

- Lo de cada escritorio: [GNOME](GNOME.md) y [Hyprland](HYPRLAND.md).
- La ventana del instalador por dentro: [`instalador/`](../instalador/LEEME.md).
- La barra de antes, para i3: [I3.md](I3.md).
