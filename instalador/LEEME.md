# El instalador con ventana

Cómo se instala viene en [`docs/INSTALADOR.md`](../docs/INSTALADOR.md); esto es cómo está hecha la ventana. Qué se revisa sale de `requisitos` y `revisar.sh`, que también usa `install`, el de un paquete armado con `packaging/armar`.

`./instalar` abre una ventana en GJS y GTK4 (sin libadwaita) que corre los guiones de cada escritorio. La ventana, `instalador/`, no sabe qué es instalar: eso lo dicen el `instalar.sh` y el `desinstalar.sh` de cada escritorio (`gnome/`, `hyprland/`), que desde la terminal siguen igual. Abre en el de la sesión, y si en la máquina hay varios se escoge en la primera página: el de Hyprland se puede poner desde GNOME, y al revés. Si falta `gjs`, GTK4 o pantalla, `./instalar` lo dice y se sigue con el de la terminal.

```sh
./instalar --simular                       # todo de mentiras (instalador/simulacro), sin tocar nada
./instalar --simular --instalado           # como si ya estuviera puesto
./instalar --simular --falta               # falta algo necesario
./instalar --simular --entrada             # falta la entrada de la pantalla de inicio (Hyprland)
./instalar --simular --fallar=compilar     # truena en ese paso
./instalar --idioma=en --escritorio=gnome  # sin ver el idioma ni el escritorio de la sesión
```

- `ventana.js` junta todo, `paginas.js` son las páginas, `mesa.js` la pantalla en chiquito donde cuelgan (notch, isla y barra) y `dibujo.js` el fantasma, el hilo y los íconos.
- `aspecto.js` pone los colores: claro u oscuro sale del portal (`org.freedesktop.appearance`), si no hay de GTK o de GSettings, y si no, oscuro. Del tema de GTK no toma nada.
- `movimiento.js` lleva las animaciones con el reloj de cuadros. Con las animaciones del sistema apagadas todo llega de una vez.

## Otro escritorio

Es un archivo más en `instalador/escritorios/` (se encuentran solos) y su carpeta con guiones, llamada como `XDG_CURRENT_DESKTOP` en minúsculas (`hyprland/`), que es donde `./instalar` busca el de la terminal. Las páginas no se tocan. El de GNOME, `escritorios/gnome.js`, trae todo, y `escritorios/hyprland.js` es el de una sesión que se escoge al entrar:

| Campo | Qué es |
|---|---|
| `id` | El de `--escritorio=` |
| `nombre` | Cómo se llama en la primera página |
| `esta()` | Si está en la máquina, aunque no sea el de la sesión: con dos o más se escoge |
| `detecta(entorno)` | Si es el de la sesión; `entorno('XDG_CURRENT_DESKTOP')` lee una variable |
| `sinPreferencia` | `claro` u `oscuro`, cuando la persona no ha escogido |
| `revisar(raiz)` | `{argv, entorno}` del guion que dice qué hay y qué falta |
| `ajustes` | En qué ajuste de la barra queda cada opción: `posicion`, `acento`, `idioma`. El que no está no se ofrece; ninguno de los dos los trae, porque los pregunta la barra la primera vez, si no hay `settings.toml` |
| `atajos` | De quién se quedan las teclas si no son de nosbar. Sin él no se pregunta |
| `instalar(raiz, {ajustes, atajos})` | `{argv, entorno}`; `ajustes` son pares `[clave, valor]` y `atajos` dice si se le quitan |
| `desinstalar(raiz)` | `{argv, entorno}` |
| `pasos` | El nombre de cada paso que no esté en `textos.js`, `[español, inglés]` |
| `version`, `avisos` | Qué decir si la versión no sirve y en cada `aviso` |
| `ultimo(como)` | El botón del final: `{nombre, icono, argv}`, o `null` si ya no falta nada |

## Lo que dicen los guiones

**Al revisar** (`--revisar`), un renglón por cosa, separado con `|`. Los tres primeros van siempre y en este orden, porque la ventana los espera para abrir:

```
instalado|si                        si o no
idioma|es                           en el que está la barra; vacío si no se ha puesto
acento|blue|green                   el del sistema y el de la barra
version|si|GNOME 51                 si sirve en esa versión
necesario|no|rust                   sin esto no se sigue; lo que falta va con el nombre de su paquete
programa|si|nmcli|para qué|en inglés
fuente|no|Lexend|para qué|en inglés
aviso|extensiones                   una clave de `avisos`, y un dato si lo lleva
ajuste|notch.bar_position|top       cómo está; el que no sale no se puede escoger
atajo|<Super>v                      una tecla que choca
```

**Al instalar o quitar**, con `NOSBAR_PASOS=1`, los avisos empiezan con el carácter `\036` y lo demás es el registro:

```
pasos|compilar extension barra      los que van a ser, en orden
paso|compilar                       empieza ese
fin|sesion                          cómo terminó (al-dia, sesion, entrada); llega a ultimo(como)
```

Si sale con otra cosa que 0, falló en el último paso que dijo. Cargo corre con `CARGO_TERM_PROGRESS_WHEN=always` y de ahí sale la cuenta de `compilar`; mientras nada más falta `nosbar` no hay cuenta, y se nota: el fantasma camina de punto en punto.
