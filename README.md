<p align="center">
  <img src="docs/img/fantasma.svg" width="96" alt="El fantasma de nosbar">
</p>

<h1 align="center">nosbar</h1>

<p align="center">Mi barra para GNOME y Hyprland, escrita en Rust.</p>

<p align="center">
  <img src="https://img.shields.io/badge/GNOME_Shell-51-3f86f0?style=for-the-badge&logo=gnome&logoColor=white&labelColor=1b1c1f" alt="GNOME Shell 51">
  <img src="https://img.shields.io/badge/Wayland-3f86f0?style=for-the-badge&logo=wayland&logoColor=white&labelColor=1b1c1f" alt="Wayland">
  <img src="https://img.shields.io/badge/Rust-3f86f0?style=for-the-badge&logo=rust&logoColor=white&labelColor=1b1c1f" alt="Rust">
  <a href="LICENSE"><img src="https://img.shields.io/badge/licencia-CC_BY--NC_4.0-3f86f0?style=for-the-badge&labelColor=1b1c1f" alt="Licencia CC BY-NC 4.0"></a>
</p>

> **Esta es mi barra personal.** La publico tal cual, por si a alguien le sirve o le da ideas. No le doy soporte ni la mantengo para nadie más: no hay releases ni paquetes, y puede cambiar o romperse cuando yo cambie mi escritorio. Si la usas, es bajo tu criterio. Las ideas son bienvenidas en Issues, pero no prometo contestar ni hacerlas.
>
> *This is my personal bar, published as is. No support, no releases, no promises. Use it at your own risk.*

---

<p align="center">
  <img src="docs/img/tablero.png" width="100%" alt="La barra arriba, con el tablero abierto">
</p>

<p align="center">
  <img src="docs/img/lateral.png" width="49%" alt="La barra de lado, con el tablero">
  <img src="docs/img/claro.png" width="49%" alt="La barra de lado en tema claro">
  <img src="docs/img/lanzador.png" width="49%" alt="El lanzador">
  <img src="docs/img/atajos.png" width="49%" alt="La página de los atajos">
  <img src="docs/img/fondos.png" width="49%" alt="La página de fondos">
  <img src="docs/img/ajustes.png" width="49%" alt="Ajustes">
</p>

## Instalación

```bash
git clone https://github.com/Nosfeik/Nosbar ~/Nosbar
~/Nosbar/instalar
```

Abre una ventana que revisa lo que tienes, te deja escoger los atajos y compila la barra. De qué lado va y el acento te los pregunta la barra la primera vez que abre. Se pone en tu usuario (no pide `sudo`). Al terminar cierra sesión y vuelve a entrar, porque GNOME nada más busca extensiones nuevas al empezar.

> [!IMPORTANT]
> Necesitas GNOME Shell 51, `cargo`, `gjs`, GTK4 y las herramientas de GLib (`glib-compile-schemas` y `gi-compile-repository`). Yo la uso en Arch. El instalador no instala paquetes: revisa qué programas y fuentes te faltan y te lo dice.

Desde la terminal es `gnome/instalar.sh`, que hace lo mismo sin ventana.

| Comando | Qué hace |
|---|---|
| `./instalar --simular` | Abre la ventana y hace como que instala, para verla |
| `gnome/instalar.sh --ver` | Dice qué haría, sin tocar nada |
| `gnome/instalar.sh --sin-compilar` | Usa el binario que ya esté en `shell/target/release` |
| `gnome/desinstalar.sh` | Deja GNOME como estaba |

Para actualizar, `git pull` y otra vez `./instalar`. Ahí mismo se desinstala.

### ¿Le mueve algo a mi GNOME?

Sí, y guarda cómo estaba para regresarlo:

- La barra toma el lugar del panel de GNOME.
- Le quita a GNOME los atajos que chocan con los de abajo. `gnome/instalar-atajos.sh ver` te dice cuáles son.
- Apaga AppIndicator, porque la bandeja ya viene en la barra.
- Apaga la vista de actividades, así que `Super` solo ya no la abre. Si la usas, se prende en Ajustes → Ventanas.
- Con dos monitores y un número fijo de workspaces, los reparte: del 1 al 5 en el principal y del 6 al 10 en el otro. Se quita en Ajustes → Workspaces.
- Si tienes Dash to Dock o Blur my Shell, les cambia unos ajustes para que se vean como lo demás.
- Le pone su estilo a las ventanas de GTK y le agrega una línea a `kitty.conf`.

`gnome/desinstalar.sh` regresa todo eso y te deja tu configuración, tus notas y tu historial. También sirve desde una TTY.

## Qué es

Un solo binario en Rust con la barra, los menús, las notificaciones, los editores de capturas y de video y los servicios que usan. No lleva GTK ni Qt, la interfaz la dibuja el código de este repo con [tiny-skia](https://github.com/linebender/tiny-skia). GNOME no deja que un programa cualquiera ponga una barra, entonces una extensión la arranca, le da su lugar en la pantalla y hace lo que solo puede hacer la shell, como los atajos, el mosaico o congelar la pantalla para una captura.

La barra va arriba, con el notch en medio, o de lado. Es una a la vez y se cambia con `Super + Shift + B`.

## Qué trae

**En el notch**

- **Tablero:** notificaciones, reproductor, brillo, sonido y los interruptores de Wi-Fi, Bluetooth, tema oscuro, luz nocturna, cafeína, modo juego, mosaico y no molestar.
- **Lanzador:** abre apps y busca entre las ventanas abiertas. También hace cuentas y conversiones (`15% de 80`, `10 km a mi`), corre comandos con `>` y busca en la web.
- **Portapapeles:** texto, enlaces, imágenes y archivos. Lo que fijas se queda, y lo que copias de un gestor de contraseñas no se guarda.
- **Emoji:** se busca en español o en inglés y se pega en la ventana donde estabas.
- **Notas:** son archivos Markdown en una carpeta, así que se pueden abrir también desde Obsidian.
- **Fondos:** filtro por color, rotación automática y transiciones (cortina, ola, círculo, persianas, pixeles y otras).
- **Sistema:** procesador, memoria, GPU, discos, sensores y procesos.
- **Pendientes:** un kanban de tres columnas.
- **ROG:** perfil, límite de carga, luz del teclado y curvas de los ventiladores. Solo sale en laptops ASUS con `asusd`.
- **Herramientas:** captura, grabación, la lista de tus grabaciones, selector de color y copiar el texto de la pantalla. Las capturas tienen su editor, para recortar, poner flechas y texto, o censurar.
- **Atajos:** todos los que hay puestos, cada uno con un ejemplo animado.

**En la barra**

- Workspaces: círculos, puntos, números, kanji, un glifo de la app que tienen o su ícono. El actual lleva el fantasma, el acento o una línea, y los vacíos se pueden esconder.
- Reloj con calendario (salen los eventos de GNOME), clima, pomodoro, temporizador y cronómetro.
- La IP de tu VPN sale sola al conectarla, junto con el target que hayas fijado: un clic copia cualquiera de los dos y con clic derecho se cambia el target.
- Wi-Fi con VPN, Bluetooth, y sonido con volumen por app.
- Bandeja: los íconos se acomodan arrastrándolos.
- Batería, y aviso cuando algo usa el micrófono, la cámara o la pantalla.
- En Arch, las actualizaciones pendientes, también las del AUR. La barra no instala nada: abre la terminal con el comando.
- Sesiones de Claude Code: cuántas corren y cuáles te están esperando.

**En el escritorio**

- Los avisos y el volumen salen del notch.
- `Super + Tab` enseña los workspaces con sus ventanas.
- Mosaico: las ventanas se reparten solas el espacio. Viene apagado.
- Todas las ventanas con las mismas esquinas y los botones en una cápsula.
- El dock con la misma figura que el notch, y con su página en Ajustes. Necesita [Dash to Dock](https://github.com/micheleg/dash-to-dock).
- Los menús y los diálogos de GNOME con los colores de la barra.

El fantasma marca dónde andas: el workspace en uso, la fila escogida en el lanzador, el fondo puesto y hasta dónde van el volumen y el brillo. Los íconos son propios, más de 250, y se mueven al pasarles el puntero. Donde no hay uno propio sale el de Phosphor.

**Grabadora**

Se graba desde la barra de captura (`Super + Shift + S`), en la parte de video. Puede salir directo a un archivo o quedar para editar, y así graba la pantalla, una ventana o una región, con el sonido del sistema, el micrófono y la webcam. Los controles van en el notch y no salen en el video. Se detiene ahí o con la misma tecla, y se abre su editor.

<p align="center">
  <img src="docs/img/grabadora.png" width="100%" alt="El editor de la grabadora, con dos zooms puestos y la webcam en una esquina">
</p>

<p align="center">
  <img src="docs/img/formatos.png" width="100%" alt="La misma grabación en Reels, apilada, ajustada y llenando el cuadro, y en YouTube">
</p>

- **Zooms:** se ponen solos donde hiciste clic. Para agregar otro das clic en su carril o aprietas `Z`, y mientras grabas `Ctrl + Alt + Z` deja uno marcado.
- **Línea de tiempo:** cortar, cambiar la velocidad, tapar una parte con blur y agregar texto, flechas, imágenes, sonidos u otra grabación.
- **Imagen:** el fondo, el margen, las esquinas y la sombra, y cómo se ven el puntero y los clics.
- **Webcam:** en círculo o en cuadro redondeado, con un halo que desenfoca lo que queda alrededor.
- **Micrófono:** si se satura mientras grabas, le baja el volumen solo, y en el editor le quita el ruido. Las dos cosas se pueden apagar.
- **Subtítulos:** los saca Whisper de lo que dices, en español o en inglés, sin mandar el audio a ningún lado. El modelo se baja la primera vez que los pides.
- **Formatos:** el original, Reels, cuadrado, Feed, YouTube y YouTube 4K, en MP4 o GIF. En los que cambian de forma la grabación se ajusta o llena el cuadro, y en Reels, Feed y cuadrado también se puede apilar con la webcam.

Las grabaciones para editar y lo que exportas quedan en la carpeta `Nosbar` de tus videos. Para volver a abrirlas está la Grabadora, en el lanzador o en Herramientas, y con qué empieza cada una se escoge en Ajustes → Grabadora. Necesita `ffmpeg` y [gpu-screen-recorder](https://git.dec05eba.com/gpu-screen-recorder/about/).

## Atajos

| Atajo | Qué hace |
|---|---|
| `Super + D` | Lanzador |
| `Super + A` | Tablero, siempre en el inicio |
| `Super + N` | Notificaciones |
| `Super + V` | Portapapeles |
| `Super + .` | Emoji |
| `Super + Shift + N` | Notas |
| `Super + Shift + A` | Herramientas |
| `Super + Shift + S` | Barra de captura, para foto o video |
| `Impr Pant` | Captura de una región |
| `Shift + Impr Pant` | Captura de la pantalla completa |
| `Alt + Impr Pant` | Captura de la ventana activa |
| `Ctrl + Shift + Alt + R` | Barra de captura, ya en video |
| `Ctrl + Alt + Z` | Marca un zoom, nada más mientras grabas para editar |
| `Super + Shift + ,` | Fondos |
| `Super + ,` | Ajustes |
| `Super + /` | Todos los atajos |
| `Super + Tab` | Workspaces |
| `Super + Shift + B` | Cambia la barra de arriba a un lado |
| `Super + Shift + Q` | Menú de apagado |
| `Super + Y` | Prende o apaga el mosaico |

Con el mosaico prendido:

| Atajo | Qué hace |
|---|---|
| `Super + flechas` | Pasa a la ventana de ese lado |
| `Super + Shift + flechas` | Mueve la ventana |
| `Super + Ctrl + flechas` | Le cambia el tamaño |
| `Super + T` | La suelta del mosaico, o la regresa |

Con el mouse: la rueda sobre los workspaces los cambia y sobre el notch mueve el volumen. Clic derecho en la campana es no molestar, y en el notch o en una parte vacía de la barra abre Ajustes.

Los del teclado se cambian en Ajustes → Teclado y touchpad. El editor de la grabadora tiene los suyos: `F1` los enseña y ahí mismo se cambian.

## Configuración

Casi todo se mueve desde Ajustes: el orden de las piezas de la barra, el tema, los colores (los de nosbar o los de Midnight), el acento (el de GNOME, el del fondo o uno fijo), las esquinas y el margen de las ventanas, el dock, las animaciones, las reglas de los avisos. Viene en inglés, y en español con Ajustes → General → Idioma (o `nosbar settings set general.language es`; con `auto` sigue al sistema). De lado, la barra tiene cuatro estilos, Nosbar, Aylur, Midnight y Píldora, y ese nada más se cambia desde la terminal.

Lo que cambies queda en `~/.config/nosbar/settings.toml`. También se puede desde la terminal, el comando queda en `~/.local/bin`:

```bash
nosbar bar left                      # la barra a la izquierda (o top, right)
nosbar settings set bar.style aylur  # el estilo de la barra de lado (nosbar, midnight, pildora)
nosbar theme toggle                  # claro u oscuro
nosbar notch kanban                  # abre una página del notch
nosbar settings set windows.gap 4    # cambia un ajuste
nosbar rule Firefox 2 stay           # abre en el workspace 2 sin llevarte; `nosbar rule Calculadora float` la deja flotando
nosbar rec library                   # tus grabaciones
nosbar target set 192.0.2.10         # fija el target de la barra (o target clear)
nosbar help                          # lo demás
```

## Si algo no jala

Si la barra truena al entrar, la extensión lo intenta varias veces y si no puede te deja el panel de GNOME. Aquí sale por qué:

```bash
journalctl --user -b -t gnome-shell -g nosbar
```

Cómo funciona por dentro viene en [`docs/GNOME.md`](docs/GNOME.md), y lo del binario en [`shell/ARCHITECTURE.md`](shell/ARCHITECTURE.md). Las pruebas se corren desde `shell/` con `../scripts/dev/cargo-prueba test`, porque un `cargo test` normal puede cambiarte tus propios ajustes.

## En Hyprland

La misma barra corre también en Hyprland. Se instala como otra sesión, así que no le mueve nada a GNOME ni a la configuración de Hyprland que ya tengas. Necesitas la 0.57 o más nueva, porque la configuración va en Lua.

```bash
~/Nosbar/instalar                # en la primera página escoges Hyprland
~/Nosbar/hyprland/instalar.sh    # o desde la terminal
```

Al terminar cierra sesión y al entrar escoge **Hyprland (nosbar)**. La primera vez falta agregar esa entrada a la pantalla de inicio, que es lo único que pide `sudo`, y ahí mismo te sale el comando.

Trae lo mismo que en GNOME, con los mismos atajos y los mismos ajustes: el notch, el lanzador, `Super + Tab`, las capturas, la grabadora con su editor y el candado. El dock lo dibuja la barra, así que ahí no necesitas Dash to Dock. Lo que sí cambia:

- El mosaico es el de Hyprland y siempre está prendido. En Ajustes → Ventanas escoges cómo acomoda.
- Las ventanas no llevan la cápsula de los botones, porque eso solo lo podría dibujar un plugin. La que estás usando tiene un borde con el acento y se cierra con `Super + Q`.
- `Super + H` guarda la ventana y `Super + Shift + H` la regresa. También con un clic en el dock.
- Si grabas la pantalla completa, los controles y la webcam se van al otro monitor. Con uno solo nada más queda un punto, porque ahí todo lo que está en la pantalla sale en el video.

La configuración de Hyprland la escribe la barra en `~/.config/nosbar/hyprland`, y si quieres agregarle algo tuyo va en `user.lua`, en esa misma carpeta: se lee al final y nosbar no lo toca. Se quita con `hyprland/desinstalar.sh`.

Si la barra se cae se vuelve a abrir sola, y si el que truena es Hyprland regresa con esta misma configuración. Cómo está hecho y qué hace diferente viene en [`docs/HYPRLAND.md`](docs/HYPRLAND.md).

## En i3

Antes de GNOME la barra era para i3 en X11. Eso sigue aquí, y cómo se pone viene en [`docs/I3.md`](docs/I3.md).

## Créditos y licencias

- [Aylur](https://github.com/Aylur/dotfiles/tree/eww) (CC BY-NC 4.0): la barra empezó como un port de su rama `eww`. De ahí vienen uno de los estilos de la barra de lado, parte de los atajos de i3 y la carpeta de íconos del menú de apagado, casi todos de Adwaita.
- [Adwaita](https://gitlab.gnome.org/GNOME/adwaita-icon-theme), de GNOME (CC BY-SA 3.0 o LGPL-3.0): los íconos de bloquear, cerrar sesión, reiniciar y apagar de ese estilo, con otro color.
- [Ambxst](https://github.com/Axenide/Ambxst), de Axenide: la idea de meter los menús en un notch, los prefijos del lanzador y la de la bandeja. El código es aparte.
- [Recordly](https://github.com/webadderallorg/Recordly) (AGPL-3.0): la idea de la grabadora, con los zooms en los clics y su editor. No lleva código suyo.
- [Midnight](https://github.com/refact0r/midnight-discord) (MIT), de refact0r: los colores del estilo con ese nombre.
- [Dash to Dock](https://github.com/micheleg/dash-to-dock): en GNOME el dock es el suyo, aquí nada más cambia cómo se ve. No viene incluido.
- [Phosphor Icons](https://phosphoricons.com) (MIT): los íconos que no son propios, y de ahí sale el fantasma.
- [Noto Sans CJK](https://github.com/notofonts/noto-cjk), de Adobe y Google (OFL 1.1): los números del 一 al 十.
- [Unicode CLDR](https://cldr.unicode.org) (Unicode-3.0): los nombres de los emojis.
- [hyprland-protocols](https://github.com/hyprwm/hyprland-protocols) (BSD-3-Clause): tres protocolos de Wayland.
- [Whisper](https://github.com/openai/whisper) (MIT): los subtítulos, con los modelos que publica [whisper.cpp](https://github.com/ggml-org/whisper.cpp) (MIT).
- [nnnoiseless](https://github.com/jneem/nnnoiseless) (BSD-3-Clause), que es RNNoise en Rust, y [DeepFilterNet](https://github.com/Rikorose/DeepFilterNet) (MIT o Apache-2.0): lo que le quita el ruido al micrófono.
- [MediaPipe](https://github.com/google-ai-edge/mediapipe) (Apache-2.0): el modelo que separa a la persona del fondo en la cámara.
- [Open-Meteo](https://open-meteo.com): el clima.

Licencia: [CC BY-NC 4.0](LICENSE), la misma del repo de Aylur. La extensión de GNOME (`gnome/nosbar@nosfeik/`) y los scripts que cargan sus módulos van aparte, con GPL-2.0-or-later, y lo de otros que dice arriba sigue con su propia licencia. Va sin ninguna garantía y no se puede usar con fines comerciales.
