import Clutter from 'gi://Clutter';
import GdkPixbuf from 'gi://GdkPixbuf';
import Gio from 'gi://Gio';
import GLib from 'gi://GLib';
import Meta from 'gi://Meta';
import Shell from 'gi://Shell';
import St from 'gi://St';

import * as Main from 'resource:///org/gnome/shell/ui/main.js';

const {SELECTION_CLIPBOARD: CLIPBOARD} = Meta.SelectionType;
const {DEFAULT: PRIORIDAD} = GLib;

const MAX_TEXTO = 8 << 20;
const MAX_HTML = 512 << 10;
const MAX_IMAGEN = 64 << 20;

const TEXTO = ['text/plain;charset=utf-8', 'UTF8_STRING', 'text/plain', 'STRING'];
// Cualquier otra imagen se guarda como PNG, que es lo que toda app sabe pegar.
const IMAGEN = /^image\/(jpeg|webp|avif|jxl|heic|heif|bmp|x-bmp|x-ms-bmp|tiff|gif|svg\+xml)$/i;

// Lo ponen KeePassXC, Firefox y otros en las contraseñas.
const MARCAS = ['x-kde-passwordmanagerhint', 'application/x-secret'];
const APPS_SECRETAS = /keepass|bitwarden|1password|proton.?pass|enpass|world\.secrets|seahorse|gcr-prompter/i;
const NAVEGADORES = /zen|firefox|librewolf|waterfox|floorp|chrom|brave|vivaldi|opera|edge/i;
// La bóveda en su propia ventana, y las ventanas privadas.
const TITULOS_SECRETOS = /bitwarden|1password|keepass|proton pass|private browsing|navegación privada|inprivate|incognito|incógnito/i;
const TERMINALES = /kitty|alacritty|ghostty|wezterm|\bfoot|ptyxis|console|terminal|konsole|xterm|tilix|terminator/i;

// Más que esto y la ventana ya no va a tomar el teclado.
const ESPERA_FOCO = 1500;
// Lo que tarda la app en enterarse de que tiene el teclado y de lo nuevo que hay para pegar.
const ESPERA_PEGAR = 40;

const promesa = (inicio, fin) => new Promise((res, rej) => inicio((s, r) => {
    try {
        res(fin(s, r));
    } catch (e) {
        rej(e);
    }
}));
const espera = ms => new Promise(res => GLib.timeout_add(PRIORIDAD, ms, () => {
    res();
    return GLib.SOURCE_REMOVE;
}));
const clase = win => `${win?.get_wm_class() ?? ''} ${win?.get_gtk_application_id() ?? ''}`;

// Historial del portapapeles: solo la shell puede leerlo en segundo plano, volver a ponerlo y
// mandar el Ctrl+V. El historial vive en Rust (services/clipboard). El contenido no pasa por
// aquí: Mutter lo escribe en un archivo de $XDG_RUNTIME_DIR y por el puente va su nombre.
export default class Portapapeles {
    constructor(ext) {
        this._ext = ext;
        this._n = 0;
        this._carpeta = Gio.File.new_for_path(GLib.build_filenamev([GLib.get_user_runtime_dir(), 'nosbar-clip']));
        GLib.mkdir_with_parents(this._carpeta.get_path(), 0o700);

        this._seleccion = global.display.get_selection();
        this._seleccion.connectObject('owner-changed', (_s, tipo, fuente) => {
            if (tipo === CLIPBOARD)
                this._cambio(fuente);
        }, this);
        Main.sessionMode.connectObject('updated', () => this._bloqueo(), this);

        const {puente} = ext;
        // Si el proceso se reinicia, lo que sigue copiado vuelve al historial, salvo que al
        // copiarlo se haya dejado fuera.
        puente.connectObject('arranco', () => {
            if (this._apto)
                this._leer(this._seleccion.get_mimetypes(CLIPBOARD), true);
        }, this);
        puente.atender('copiar', a => this._copiar(a));
        puente.atender('pegar', a => this._pegar(a));
        puente.atender('abrir', a => this._abrir(a));
    }

    destroy() {
        const {puente} = this._ext;
        for (const metodo of ['copiar', 'pegar', 'abrir'])
            puente.dejar(metodo);
        puente.disconnectObject(this);
        Main.sessionMode.disconnectObject(this);
        this._seleccion.disconnectObject(this);
        this._cancel?.cancel();
        if (this._huerfano)
            GLib.source_remove(this._huerfano);
        this._teclado = this._ext = null;
    }

    // Con la pantalla bloqueada ni se guarda ni se enseña.
    _bloqueo() {
        if (!Main.sessionMode.isLocked)
            return;
        this._cancel?.cancel();
        this._ext.puente.comando('notch', 'close');
    }

    _cambio(fuente) {
        if (!fuente) {
            // La app dueña se cerró. Si Mutter tenía copia la publica enseguida, en esta misma
            // vuelta: es lo de siempre, no algo nuevo.
            this._huerfano ||= GLib.idle_add(GLib.PRIORITY_HIGH, () => {
                this._huerfano = 0;
                return GLib.SOURCE_REMOVE;
            });
            return;
        }
        // En memoria: lo puso la shell (una captura de pantalla) o es esa copia de Mutter.
        const memoria = fuente instanceof Meta.SelectionSourceMemory;
        if (memoria && this._huerfano)
            return;
        const tipos = fuente.get_mimetypes();
        this._apto = this._propio || !this._secreto(tipos, memoria);
        if (this._propio)
            return;
        this._cancel?.cancel();
        if (this._apto)
            this._leer(tipos, memoria);
    }

    _secreto(tipos, memoria) {
        if (Main.sessionMode.isLocked || tipos.some(t => MARCAS.includes(t.toLowerCase())))
            return true;
        const win = global.display.focus_window;
        if (memoria || !win)
            return false;
        if (APPS_SECRETAS.test(clase(win)))
            return true;
        if (!NAVEGADORES.test(clase(win)))
            return false;
        // Las extensiones del navegador no marcan lo que copian, pero su ventanita sigue abierta
        // en ese momento. Un menú contextual ya se cerró para cuando cambia el dueño.
        return TITULOS_SECRETOS.test(win.get_title() ?? '') || global.get_window_actors().some(({meta_window: w}) =>
            w.get_window_type() === Meta.WindowType.DROPDOWN_MENU && w.get_transient_for() === win &&
            w.get_frame_rect().height > 120);
    }

    // Pide lo que haga falta de lo que ofrece la app y le pasa los archivos a Rust.
    async _leer(tipos, memoria) {
        if (Main.sessionMode.isLocked || !this._ext.puente.vivo || !tipos.length)
            return;
        const hay = lista => lista.map(b => tipos.find(t => t.toLowerCase() === b.toLowerCase())).find(Boolean);
        const hora = Math.floor(Date.now() / 1000);
        const texto = hay(TEXTO);
        const imagen = hay(['image/png']) ?? tipos.find(t => IMAGEN.test(t));
        const html = hay(['text/html']);
        const uris = hay(['text/uri-list']);
        const pedir = [];
        if (uris)
            pedir.push(['uris', uris, MAX_HTML]);
        if (texto)
            pedir.push(['texto', texto, MAX_TEXTO]);
        else if (imagen)
            pedir.push(['imagen', imagen, MAX_IMAGEN]);
        if (html)
            pedir.push(['html', html, MAX_HTML]);

        const cancel = this._cancel = new Gio.Cancellable();
        const partes = {};
        try {
            for (const [parte, tipo, max] of pedir) {
                const ruta = await this._bajar(tipo, max, cancel);
                if (ruta)
                    partes[parte] = ruta;
            }
            // Lo que falta ya no depende de la app: se termina aunque se copie otra cosa.
            if (partes.imagen && IMAGEN.test(imagen))
                partes.imagen = await this._aPng(partes.imagen);
            if (Object.keys(partes).length)
                this._ext?.puente.avisar('clip', {...partes, hora, memoria});
        } catch (e) {
            for (const parte of ['uris', 'texto', 'imagen', 'html'])
                this._borrar(partes[parte]);
            if (!cancel.is_cancelled())
                console.error(`nosbar: portapapeles: ${e.message}`);
        }
    }

    _nuevo() {
        return this._carpeta.get_child(`t-${GLib.get_monotonic_time()}-${++this._n}`);
    }

    _borrar(ruta) {
        if (ruta)
            Gio.File.new_for_path(ruta).delete_async(PRIORIDAD, null, null);
    }

    // De la app a un archivo, en partes y sin detener la shell. Null si pasa del máximo.
    async _bajar(tipo, max, cancel) {
        const archivo = this._nuevo();
        const ruta = archivo.get_path();
        try {
            const salida = await promesa(
                cb => archivo.create_async(Gio.FileCreateFlags.PRIVATE, PRIORIDAD, cancel, cb),
                (_f, r) => archivo.create_finish(r));
            await promesa(
                cb => this._seleccion.transfer_async(CLIPBOARD, tipo, max + 1, salida, cancel, cb),
                (s, r) => s.transfer_finish(r));
            const tam = salida.tell();
            await promesa(cb => salida.close_async(PRIORIDAD, null, cb), (s, r) => s.close_finish(r));
            if (tam <= max)
                return ruta;
        } catch (e) {
            this._borrar(ruta);
            throw e;
        }
        this._borrar(ruta);
        return null;
    }

    async _aPng(ruta) {
        const archivo = this._nuevo();
        try {
            const entrada = await promesa(
                cb => Gio.File.new_for_path(ruta).read_async(PRIORIDAD, null, cb),
                (f, r) => f.read_finish(r));
            const pixbuf = await promesa(
                cb => GdkPixbuf.Pixbuf.new_from_stream_async(entrada, null, cb),
                (_s, r) => GdkPixbuf.Pixbuf.new_from_stream_finish(r));
            const salida = await promesa(
                cb => archivo.create_async(Gio.FileCreateFlags.PRIVATE, PRIORIDAD, null, cb),
                (_f, r) => archivo.create_finish(r));
            await promesa(
                cb => pixbuf.save_to_streamv_async(salida, 'png', [], [], null, cb),
                (_s, r) => GdkPixbuf.Pixbuf.save_to_stream_finish(r));
            await promesa(cb => salida.close_async(PRIORIDAD, null, cb), (s, r) => s.close_finish(r));
            return archivo.get_path();
        } catch (e) {
            this._borrar(archivo.get_path());
            throw e;
        } finally {
            this._borrar(ruta);
        }
    }

    // Pone algo en el portapapeles: `texto`, o el contenido de `archivo` con su `tipo`. `quita`:
    // el archivo era solo para esto.
    async _copiar({texto, archivo, tipo, quita}) {
        let bytes;
        if (archivo) {
            [bytes] = await promesa(
                cb => Gio.File.new_for_path(archivo).load_bytes_async(null, cb),
                (f, r) => f.load_bytes_finish(r));
            if (quita)
                this._borrar(archivo);
        } else {
            bytes = new GLib.Bytes(new TextEncoder().encode(texto ?? ''));
        }
        if (Main.sessionMode.isLocked)
            return;
        // Lo que se estaba leyendo ya no es lo de ahora, y esto no se vuelve a guardar.
        this._cancel?.cancel();
        this._propio = true;
        try {
            St.Clipboard.get_default().set_content(St.ClipboardType.CLIPBOARD, tipo ?? TEXTO[0], bytes);
        } finally {
            this._propio = false;
        }
    }

    // Pega en la ventana que tenía el teclado antes de abrir el popup. Con `texto` o `archivo`
    // los copia primero; `terminal` es lo que se pega si esa ventana es una terminal.
    async _pegar({terminal, ...que} = {}) {
        const {ventanas} = this._ext;
        const foco = global.display.focus_window;
        const win = ventanas.anterior ?? (foco && !ventanas.esMia(foco) ? foco : null);
        const enTerminal = TERMINALES.test(clase(win));
        if (enTerminal && terminal !== undefined)
            que = {texto: terminal};
        if (que.texto !== undefined || que.archivo)
            await this._copiar(que);
        if (!win || !await this._conFoco(win))
            return;
        await espera(ESPERA_PEGAR);
        if (global.display.focus_window !== win || Main.actionMode !== Shell.ActionMode.NORMAL)
            return;
        // Las imágenes en la terminal van con Ctrl+V: así las toman los programas que las aceptan.
        const imagen = que.tipo?.startsWith('image/');
        this._teclas(enTerminal && !imagen
            ? [Clutter.KEY_Control_L, Clutter.KEY_Shift_L, Clutter.KEY_v]
            : [Clutter.KEY_Control_L, Clutter.KEY_v]);
    }

    // Espera a que se cierre el popup y la ventana recupere el teclado.
    async _conFoco(win) {
        const tiene = () => global.display.focus_window === win;
        if (tiene())
            return true;
        const marca = {};
        let reloj = 0;
        await new Promise(res => {
            global.display.connectObject('notify::focus-window', () => tiene() && res(), marca);
            reloj = GLib.timeout_add(PRIORIDAD, ESPERA_FOCO, () => {
                reloj = 0;
                res();
                return GLib.SOURCE_REMOVE;
            });
        });
        global.display.disconnectObject(marca);
        if (reloj)
            GLib.source_remove(reloj);
        return tiene();
    }

    _teclas(teclas) {
        this._teclado ??= global.stage.get_context().get_backend().get_default_seat()
            .create_virtual_device(Clutter.InputDeviceType.KEYBOARD_DEVICE);
        const manda = (tecla, estado) => this._teclado.notify_keyval(GLib.get_monotonic_time(), tecla, estado);
        teclas.forEach(t => manda(t, Clutter.KeyState.PRESSED));
        teclas.reverse().forEach(t => manda(t, Clutter.KeyState.RELEASED));
    }

    // Abre un archivo o un enlace con su programa, que así nace con el teclado.
    _abrir({uri}) {
        if (GLib.getenv('NOSBAR_HEADLESS_TEST')) {
            console.log(`nosbar: abrir ${uri}`);
            return;
        }
        Gio.AppInfo.launch_default_for_uri_async(uri, global.create_app_launch_context(0, -1), null, null);
    }
}
