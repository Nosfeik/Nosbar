import Clutter from 'gi://Clutter';
import Cogl from 'gi://Cogl';
import Gio from 'gi://Gio';
import GLib from 'gi://GLib';
import Meta from 'gi://Meta';
import Mtk from 'gi://Mtk';
import Shell from 'gi://Shell';
import St from 'gi://St';

import {InjectionManager} from 'resource:///org/gnome/shell/extensions/extension.js';
import {PressureBarrier} from 'resource:///org/gnome/shell/ui/layout.js';
import * as Main from 'resource:///org/gnome/shell/ui/main.js';
import * as Screenshot from 'resource:///org/gnome/shell/ui/screenshot.js';

// app_id de las ventanas que pone Rust encima de la imagen congelada (su título es el conector
// del monitor).
const VELO = 'dev.nosfeik.Nosbar.Captura';
// El mismo oscuro que pinta Rust: al cambiar uno por otro no se nota.
const OSCURO = 115;
// Si Rust no contesta en este tiempo, la pantalla se descongela sola.
const PACIENCIA = 3000;
// El aviso de la captura que se acaba de tomar no sale en la siguiente.
const AVISOS = ['notifications_popup', 'notch_note'];
const RECIENTE = 10_000_000; // us
const MODOS = Shell.ActionMode.NORMAL | Shell.ActionMode.OVERVIEW | Shell.ActionMode.POPUP | Shell.ActionMode.LOOKING_GLASS;

// Teclas de captura de GNOME que ahora abren lo nuestro.
const DE_GNOME = {
    'show-screenshot-ui': ['screenshot', 'region'],
    'screenshot': ['screenshot', 'full'],
    'screenshot-window': ['screenshot', 'window'],
    'show-screen-recording-ui': ['screenshot', 'bar', 'video'],
};
// Las que congelan la pantalla en cuanto se aprietan.
const CONGELAN = new Set(['bar', 'region']);

// Congela la pantalla, la pone debajo de la ventana de selección de Rust y entrega las imágenes.
//
// La textura de cada monitor se queda en la GPU: verla congelada no cuesta copiar pixeles. A Rust
// le llega después como PNG, mientras el usuario escoge.
export default class Captura {
    constructor(ext) {
        this._ext = ext;
        this._sesion = null;
        this._marco = null;
        const {puente} = ext;
        puente.atender('captura.abrir', a => this._abrir(a));
        puente.atender('captura.puesta', () => this._puesta());
        puente.atender('captura.barra', a => this._barra(a.ver));
        puente.atender('captura.flecha', a => this._flecha(a.ver));
        puente.atender('captura.cerrar', a => this._cerrar(a));
        puente.atender('captura.directa', a => this._directa(a));
        puente.atender('captura.copiar', a => this._copiar(a));
        puente.atender('captura.texto', a => St.Clipboard.get_default().set_text(St.ClipboardType.CLIPBOARD, a.texto));
        puente.atender('captura.grabando', a => this._estaGrabando(a));
        puente.connectObject('murio', () => {
            this._cerrar();
            this._estaGrabando({});
            this._limpiar();
        }, this);
        this._limpiar();
        Main.layoutManager.connectObject('monitors-changed', () => this._cancelar(), this);
        Main.sessionMode.connectObject('updated', () => Main.sessionMode.isLocked && this._cancelar(), this);
        global.display.connectObject(
            'window-created', (_d, win) => this._llego(win),
            'restacked', () => this._barraArriba(),
            this);
        this._teclas();
        // Una selección llega a las orillas: ni la esquina abre la vista general ni sale el dock.
        const captura = this;
        this._cambios = new InjectionManager();
        this._cambios.overrideMethod(PressureBarrier.prototype, '_trigger', suyo => function () {
            if (captura._sesion)
                this._reset();
            else
                suyo.call(this);
        });
    }

    destroy() {
        this._cambios.clear();
        this._cerrar();
        this._estaGrabando({});
        this._limpiar();
        this._ext.puente.disconnectObject(this);
        Main.layoutManager.disconnectObject(this);
        Main.sessionMode.disconnectObject(this);
        global.display.disconnectObject(this);
        for (const m of ['abrir', 'puesta', 'barra', 'flecha', 'cerrar', 'directa', 'copiar', 'texto', 'grabando'])
            this._ext.puente.dejar(`captura.${m}`);
        this._regresarTeclas();
        this._ext = null;
    }

    // -------------------------------------------------------------- teclas

    _teclas() {
        Main.wm.addKeybinding('captura', this._ext.settings, Meta.KeyBindingFlags.IGNORE_AUTOREPEAT,
            MODOS, () => this._tecla(['screenshot', 'bar']));
        for (const [tecla, palabras] of Object.entries(DE_GNOME))
            Main.wm.setCustomKeybindingHandler(tecla, MODOS, () => this._tecla(palabras));
    }

    // GNOME no guarda el que tenía cada tecla, así que se le ponen otra vez los suyos.
    _regresarTeclas() {
        Main.wm.removeKeybinding('captura');
        const todos = Shell.ActionMode.ALL & ~Shell.ActionMode.LOGIN_SCREEN;
        const sinCandado = todos & ~(Shell.ActionMode.LOCK_SCREEN | Shell.ActionMode.UNLOCK_SCREEN);
        const foto = contenido => Screenshot.captureScreenshot(contenido.get_texture(), null, 1, null).catch(logError);
        const suyos = {
            'show-screenshot-ui': [todos, () => Screenshot.showScreenshotUI()],
            'screenshot': [todos, async () => foto((await new Shell.Screenshot().screenshot_stage_to_content())[0])],
            'screenshot-window': [sinCandado, (_d, win) => foto(win.get_compositor_private().paint_to_content(null))],
            'show-screen-recording-ui': [sinCandado, () => Main.screenshotUI.screencast_in_progress
                ? Main.screenshotUI.stopScreencast() : Screenshot.showScreenRecordingUI()],
        };
        for (const [tecla, [modos, fn]] of Object.entries(suyos))
            Main.wm.setCustomKeybindingHandler(tecla, modos, fn);
    }

    // Con la pantalla bloqueada no: la selección iría encima del candado, con el escritorio.
    _conCandado() {
        if (!Main.sessionMode.hasWindows)
            throw new Error('la sesión está bloqueada');
    }

    _tecla(palabras) {
        if (!Main.sessionMode.hasWindows)
            return;
        if (!this._ext.puente.vivo) {
            // Con esto arranca. Si ni así, queda la captura de GNOME.
            this._ext.puente.comando(...palabras);
            if (!this._ext.puente.vivo)
                Screenshot.showScreenshotUI();
            return;
        }
        // Con la captura abierta, o grabando, la tecla es para cerrarla o detener el video.
        if (!this._sesion && !this._grabando && CONGELAN.has(palabras[1])) {
            this._congelar({});
            this._cubrir(OSCURO);
        }
        this._ext.puente.comando(...palabras);
    }

    // -------------------------------------------------------------- congelar

    // La imagen de cada monitor en sus pixeles reales, sin la flecha del mouse.
    _foto(m) {
        const escala = global.display.get_monitor_scale(m.index);
        const contenido = global.stage.paint_to_content(
            new Mtk.Rectangle({x: m.x, y: m.y, width: m.width, height: m.height}),
            escala, null, Clutter.PaintFlag.NO_CURSORS);
        const [, ancho, alto] = contenido.get_preferred_size();
        return {contenido, escala, ancho, alto};
    }

    _conectores() {
        return new Map(global.backend.get_monitor_manager().get_logical_monitors()
            .map(lm => [lm.get_number(), lm.get_monitors()[0]?.get_connector() ?? `${lm.get_number()}`]));
    }

    // Con lo nuestro que estorba fuera de la imagen. `limpio`: sin ningún popup propio (se pidió
    // desde uno de ellos).
    _sinEstorbos(limpio, tomar) {
        const reciente = GLib.get_monotonic_time() - (this._copiado ?? -RECIENTE) < RECIENTE;
        const ocultos = limpio ? this._popups() : reciente ? this._popups(AVISOS) : [];
        for (const a of ocultos)
            a.hide();
        try {
            return tomar();
        } finally {
            for (const a of ocultos)
                a.show();
        }
    }

    _congelar({limpio}) {
        const conectores = this._conectores();
        const monitores = this._sinEstorbos(limpio, () => Main.layoutManager.monitors.map(m => ({
            ...this._foto(m),
            out: conectores.get(m.index),
            x: m.x, y: m.y, w: m.width, h: m.height,
        })));
        const foco = global.display.focus_window;
        this._numero = (this._numero ?? 0) + 1;
        this._sesion = {
            numero: this._numero,
            monitores,
            velos: new Map(),
            // La ventana activa se ve distinta en cuanto pierde el teclado: su imagen se toma ya.
            foco: foco && !this._propia(foco) ? {id: foco.get_id(), contenido: this._contenido(foco)} : null,
            flecha: this._tomarFlecha(),
            // Si se pidió desde un menú nuestro, la que estaba antes de abrirlo.
            antes: foco && !this._propia(foco) ? foco : this._ext.ventanas.anterior,
            plazo: GLib.timeout_add(GLib.PRIORITY_DEFAULT, PACIENCIA, () => {
                this._sesion.plazo = 0;
                this._cancelar();
                return GLib.SOURCE_REMOVE;
            }),
        };
        // Un menú de GNOME se queda con todo el teclado y el mouse: ya salió en la imagen.
        if (Main.actionMode === Shell.ActionMode.POPUP)
            global.stage.get_grab_actor()?._delegate?.close?.(false);
        Main.overview.hide();
    }

    _popups(nombres) {
        return this._ext.ventanas.mias
            .filter(([, d]) => d.role !== 'bar' && d.name !== 'snip' && (!nombres || nombres.includes(d.name)))
            .map(([win]) => win.get_compositor_private())
            .filter(a => a?.visible);
    }

    _propia(win) {
        return this._ext.ventanas.esMia(win) || this._deRust(win);
    }

    _contenido(win) {
        try {
            return win.get_compositor_private().paint_to_content(null);
        } catch {
            return null;
        }
    }

    _tomarFlecha() {
        const r = global.backend.get_cursor_tracker();
        const textura = r.get_sprite();
        if (!textura || !r.get_pointer_visible())
            return null;
        const [x, y] = global.get_pointer();
        const [hx, hy] = r.get_hot();
        return {textura, x, y, hx, hy, escala: r.get_scale()};
    }

    _imagen(m) {
        const a = new Clutter.Actor({content: m.contenido, width: m.w, height: m.h, reactive: false});
        const f = this._sesion.flecha;
        if (f) {
            m.flecha = new Clutter.Actor({
                content: Clutter.TextureContent.new_from_texture(f.textura, null),
                x: f.x - f.hx * f.escala - m.x,
                y: f.y - f.hy * f.escala - m.y,
                width: f.textura.get_width() * f.escala,
                height: f.textura.get_height() * f.escala,
                visible: false,
            });
            a.set_clip_to_allocation(true);
            a.add_child(m.flecha);
        }
        return a;
    }

    // Mientras abre la ventana de Rust, lo mismo que se va a ver con ella.
    _cubrir(oscuro) {
        for (const m of this._sesion.monitores) {
            m.actor = this._imagen(m);
            // Va dentro de la ventana de Rust: si se cae el proceso Mutter destruye las dos.
            m.actor.connect('destroy', () => {
                m.actor = m.flecha = null;
            });
            m.tapa = new Clutter.Actor({x: m.x, y: m.y, width: m.w, height: m.h, reactive: false});
            m.tapa.add_child(m.actor);
            m.tapa.add_child(new Clutter.Actor({
                width: m.w, height: m.h,
                background_color: new Cogl.Color({red: 0, green: 0, blue: 0, alpha: oscuro}),
            }));
            Main.layoutManager.uiGroup.add_child(m.tapa);
        }
    }

    // -------------------------------------------------------------- lo que pide Rust

    async _abrir({limpio, claro}) {
        // El menú que lo pidió se está cerrando, y su botón en la barra apagándose.
        for (let i = 0; limpio && i < 40 && this._ext?.ventanas.mias.some(([, d]) => d.kbd); i++)
            await new Promise(r => GLib.timeout_add(GLib.PRIORITY_DEFAULT, 10, () => (r(), GLib.SOURCE_REMOVE)));
        if (!this._ext)
            throw new Error('la extensión se apagó');
        this._conCandado();
        if (!this._sesion) {
            this._congelar({limpio});
            this._cubrir(claro ? 0 : OSCURO);
        }
        const s = this._sesion;
        const [x, y] = global.get_pointer();
        const espacio = global.workspace_manager.get_active_workspace();
        const ventanas = global.get_window_actors()
            .filter(a => a.visible && !a.is_destroyed())
            .map(a => a.meta_window)
            .filter(w => !this._propia(w) && !w.minimized && w.located_on_workspace(espacio) &&
                ![Meta.WindowType.DESKTOP, Meta.WindowType.DOCK].includes(w.get_window_type()) && !w.is_override_redirect())
            .reverse()
            .map(w => {
                const r = w.get_frame_rect();
                return {id: w.get_id(), x: r.x, y: r.y, w: r.width, h: r.height};
            });
        return {
            numero: s.numero,
            monitores: s.monitores.map(({out, x: mx, y: my, w, h, escala, ancho, alto}) => ({out, x: mx, y: my, w, h, escala, ancho, alto})),
            ventanas,
            puntero: {x, y},
        };
    }

    _deRust(win) {
        return win.get_wm_class() === VELO && win.get_pid() === this._pid();
    }

    _pid() {
        return Number(this._ext.puente.cliente?.get_subprocess()?.get_identifier() ?? -1);
    }

    _llego(win) {
        if (win.get_client_type() !== Meta.WindowClientType.WAYLAND || win.get_pid() !== this._pid())
            return;
        // El app_id llega después de crearla, y antes de que se vea.
        const revisar = () => {
            if (win.get_wm_class() !== VELO)
                return;
            this._velo(win);
            win.disconnect(senal);
        };
        const senal = win.connect('notify::wm-class', revisar);
        revisar();
    }

    // La ventana de selección: sobre todo lo demás, del tamaño de su monitor.
    _velo(win) {
        const s = this._sesion;
        win.set_type(Meta.WindowType.DOCK);
        win.hide_from_window_list();
        win.stick();
        const adoptar = () => {
            const m = s?.monitores.find(i => i.out === win.get_title());
            if (m)
                s.velos.set(win, m);
            return m;
        };
        win.connectObject(
            'notify::title', adoptar,
            'shown', () => {
                const m = adoptar();
                if (!m)
                    return;
                win.make_above();
                win.move_frame(true, m.x, m.y);
                this._alFrente();
                const [x, y] = global.get_pointer();
                if (x >= m.x && x < m.x + m.w && y >= m.y && y < m.y + m.h)
                    win.focus(global.get_current_time() || global.display.get_current_time_roundtrip());
            },
            'unmanaging', () => {
                win.disconnectObject(this);
                s?.velos.delete(win);
            },
            this);
        adoptar();
    }

    // Las ventanas suben por encima de lo que GNOME y otras extensiones ponen sobre ellas (el
    // dock): si no, se quedan con los clics que son para la selección. Si las nuestras viven en
    // su propia capa, esa va arriba, y de ella nada más se deja la barra de captura.
    _alFrente() {
        const s = this._sesion;
        if (!s || s.capas)
            return;
        const {uiGroup} = Main.layoutManager;
        const nuestra = uiGroup.get_children().find(a => a.name === 'nosbar-popups');
        s.capas = [global.window_group, nuestra].filter(Boolean).map(a => [a, a.get_previous_sibling()]);
        for (const [a] of s.capas)
            uiGroup.set_child_above_sibling(a, null);
        for (const m of s.monitores)
            uiGroup.set_child_above_sibling(m.tapa, null);
        s.ocultos = this._popups();
        for (const a of s.ocultos)
            a.hide();
    }

    _aSuLugar({capas, ocultos}) {
        const {uiGroup} = Main.layoutManager;
        for (const [a, abajo] of (capas ?? []).reverse()) {
            if (!abajo)
                uiGroup.set_child_below_sibling(a, null);
            else if (abajo.get_parent() === uiGroup)
                uiGroup.set_child_above_sibling(a, abajo);
        }
        const vivas = new Set(this._ext.ventanas.mias.map(([win]) => win.get_compositor_private()));
        for (const a of ocultos ?? []) {
            if (vivas.has(a))
                a.show();
        }
    }

    // La barra de captura va sobre la selección. Mutter la abre debajo de la ventana que tiene el
    // teclado, y un clic en la selección la vuelve a tapar.
    _barraArriba() {
        if (!this._sesion?.velos.size)
            return;
        let velo = false;
        for (const {meta_window: win} of global.get_window_actors().reverse()) {
            velo ||= this._sesion.velos.has(win);
            if (this._ext.ventanas.mias.some(([w, d]) => w === win && d.name === 'snip')) {
                if (velo)
                    win.raise();
                return;
            }
        }
    }

    // Las ventanas de Rust ya pintaron: la imagen congelada pasa abajo de su contenido, en el
    // mismo cuadro en el que se quitan las tapas.
    _puesta() {
        const s = this._sesion;
        if (!s)
            throw new Error('la captura ya se cerró');
        for (const [win, m] of s.velos) {
            m.tapa.remove_child(m.actor);
            win.get_compositor_private().insert_child_at_index(m.actor, 0);
        }
        for (const m of s.monitores) {
            m.tapa.destroy();
            m.tapa = null;
        }
        if (s.plazo)
            GLib.source_remove(s.plazo);
        s.plazo = 0;
        this._ext.puente.vigilar('captura', true);
        this._mandarImagenes(s);
    }

    // Una por una y con la ventana ya puesta: leer la textura detiene la shell unos milisegundos.
    async _mandarImagenes(s) {
        const {cliente} = this._ext.puente;
        for (const m of s.monitores) {
            const ruta = this._temporal(m.out);
            try {
                await this._png(m.contenido, null, ruta);
                if (!cliente || this._ext?.puente.cliente !== cliente) {
                    GLib.unlink(ruta);
                    return;
                }
                this._ext.puente.avisar('captura.imagen', {numero: s.numero, out: m.out, ruta});
            } catch (e) {
                this._ext?.puente.avisar('captura.imagen', {numero: s.numero, out: m.out, error: `${e.message ?? e}`});
            }
        }
    }

    _temporal(nombre) {
        this._cuenta = (this._cuenta ?? 0) + 1;
        return GLib.build_filenamev([GLib.get_user_runtime_dir(), `nosbar-captura-${nombre}-${this._cuenta}.png`]);
    }

    // Las que nadie recogió: son la pantalla del usuario.
    _limpiar() {
        const dir = Gio.File.new_for_path(GLib.get_user_runtime_dir());
        const hijos = dir.enumerate_children('standard::name', Gio.FileQueryInfoFlags.NOFOLLOW_SYMLINKS, null);
        for (const i of hijos) {
            if (/^nosbar-captura-.*\.png$/.test(i.get_name()))
                GLib.unlink(hijos.get_child(i).get_path());
        }
        hijos.close(null);
    }

    async _png(contenido, zona, ruta) {
        const [x, y, w, h] = zona ?? [0, 0, -1, -1];
        const flujo = Gio.File.new_for_path(ruta).replace(null, false,
            Gio.FileCreateFlags.PRIVATE | Gio.FileCreateFlags.REPLACE_DESTINATION, null);
        try {
            await Shell.Screenshot.composite_to_stream(contenido.get_texture(), x, y, w, h, 1, null, 0, 0, 1, flujo);
        } finally {
            flujo.close(null);
        }
    }

    // La barra de captura estorba mientras se arrastra, y la ventanita de la cámara también.
    _barra(ver) {
        for (const [win, d] of this._ext.ventanas.mias) {
            if (d.name === 'snip' || d.name === 'notch_cam')
                win.get_compositor_private()?.ease({opacity: ver ? 255 : 0, duration: 120, mode: Clutter.AnimationMode.EASE_OUT_QUAD});
        }
    }

    // La flecha del mouse va aparte: se enseña o no, y Rust la pega en la foto si se pidió.
    _flecha(ver) {
        for (const m of this._sesion?.monitores ?? []) {
            if (m.flecha)
                m.flecha.visible = ver;
        }
    }

    async _pngFlecha(f) {
        if (!f)
            return null;
        const ruta = this._temporal('flecha');
        await this._png(Clutter.TextureContent.new_from_texture(f.textura, null), null, ruta);
        return {
            ruta, x: f.x - f.hx * f.escala, y: f.y - f.hy * f.escala,
            w: f.textura.get_width() * f.escala, h: f.textura.get_height() * f.escala,
        };
    }

    // Una ventana con su propia transparencia, aunque otra la tape.
    _ventana({id, ruta}) {
        const s = this._sesion;
        const win = global.get_window_actors().map(a => a.meta_window).find(w => w.get_id() === id);
        const contenido = s?.foco?.id === id && s.foco.contenido ? s.foco.contenido : win && this._contenido(win);
        if (!win || !contenido)
            throw new Error('la ventana ya no está');
        const todo = win.get_buffer_rect(), marco = win.get_frame_rect();
        const [, ancho, alto] = contenido.get_preferred_size();
        const ex = ancho / todo.width, ey = alto / todo.height;
        const x = Math.max(0, Math.round((marco.x - todo.x) * ex)), y = Math.max(0, Math.round((marco.y - todo.y) * ey));
        const w = Math.min(ancho - x, Math.round(marco.width * ex)), h = Math.min(alto - y, Math.round(marco.height * ey));
        // Sin su sombra (es el margen fuera del marco), pero con las esquinas que tenga.
        return this._png(contenido, [x, y, w, h], ruta).then(() => ({w: marco.width, h: marco.height}));
    }

    // Sin selección: el monitor del mouse (o el que se diga), o la ventana activa.
    async _directa({que, out, id, ruta, flecha}) {
        this._conCandado();
        if (que === 'ventana') {
            const win = id === undefined ? this._ventanaActiva()
                : global.get_window_actors().map(a => a.meta_window).find(w => w.get_id() === id);
            if (!win)
                throw new Error('no hay ventana activa');
            return {...await this._ventana({id: win.get_id(), ruta}), escala: global.display.get_monitor_scale(win.get_monitor())};
        }
        const m = out ? this._ext.ventanas.monitor(out) : Main.layoutManager.currentMonitor;
        const {contenido, ancho, alto, escala} = this._sinEstorbos(false, () => this._foto(m));
        const f = flecha ? this._tomarFlecha() : null;
        await this._png(contenido, null, ruta);
        return {out: this._conectores().get(m.index), x: m.x, y: m.y, w: m.width, h: m.height, escala, ancho, alto,
            flecha: await this._pngFlecha(f)};
    }

    _ventanaActiva() {
        const win = global.display.focus_window;
        return win && !this._propia(win) ? win : this._ext.ventanas.anterior;
    }

    // -------------------------------------------------------------- cerrar

    // Rust no contestó, se bloqueó la sesión o cambiaron los monitores.
    _cancelar() {
        if (!this._sesion)
            return;
        this._ext.puente.comando('screenshot', 'snip', 'close');
        this._cerrar();
    }

    // Quita todo de la pantalla y luego entrega lo que falte: la ventana escogida y la flecha del
    // mouse, o con `espera` nada más avisa que ya no se ve nada (para empezar a grabar).
    async _cerrar({ventana, flecha, espera} = {}) {
        const s = this._sesion;
        if (!s)
            return null;
        let foto = null;
        try {
            foto = ventana ? this._ventana(ventana) : null;
        } catch (e) {
            foto = Promise.reject(e);
        }
        const punta = flecha ? this._pngFlecha(s.flecha) : null;
        this._sesion = null;
        this._ext.puente.vigilar('captura', false);
        if (s.plazo)
            GLib.source_remove(s.plazo);
        for (const m of s.monitores) {
            m.tapa?.destroy();
            m.actor?.destroy();
        }
        // Se van ya, aunque Rust tarde en destruirlas.
        for (const win of s.velos.keys())
            win.get_compositor_private()?.hide();
        this._aSuLugar(s);
        this._devolverTeclado(s.antes);
        if (espera)
            await this._siguienteCuadro();
        return {ventana: await foto, flecha: await punta};
    }

    _devolverTeclado(antes) {
        const ahora = global.get_current_time() || global.display.get_current_time_roundtrip();
        const vive = antes && global.get_window_actors().some(a => a.meta_window === antes);
        if (vive && antes.located_on_workspace(global.workspace_manager.get_active_workspace()))
            antes.focus(ahora);
    }

    _siguienteCuadro() {
        return new Promise(listo => {
            let faltan = 2;
            const senal = global.stage.connect('after-paint', () => {
                if (--faltan > 0) {
                    global.stage.queue_redraw();
                    return;
                }
                fin();
            });
            const tope = GLib.timeout_add(GLib.PRIORITY_DEFAULT, 200, () => {
                fin(true);
                return GLib.SOURCE_REMOVE;
            });
            const fin = vencio => {
                global.stage.disconnect(senal);
                if (!vencio)
                    GLib.source_remove(tope);
                listo();
            };
            global.stage.queue_redraw();
        });
    }

    // -------------------------------------------------------------- después

    _copiar({ruta, tipo}) {
        this._copiado = GLib.get_monotonic_time();
        const [, datos] = GLib.file_get_contents(ruta);
        St.Clipboard.get_default().set_content(St.ClipboardType.CLIPBOARD, tipo ?? 'image/png', new GLib.Bytes(datos));
    }

    // Un marco alrededor de la región que se graba: por fuera, así no sale en el video.
    _estaGrabando({si, zona, color}) {
        this._marco?.destroy();
        this._marco = null;
        if (Boolean(si) !== Boolean(this._grabando)) {
            // La misma que en un proyecto (grabadora.js); nunca hay de los dos a la vez.
            if (si)
                Main.wm.addKeybinding('pausa', this._ext.settings, Meta.KeyBindingFlags.IGNORE_AUTOREPEAT, MODOS, () => this._ext.puente.comando('rec', 'pause'));
            else
                Main.wm.removeKeybinding('pausa');
        }
        this._grabando = Boolean(si);
        if (!zona)
            return;
        const g = 2;
        this._marco = new St.Widget({
            style: `border: ${g}px solid ${color}; border-radius: 3px;`,
            reactive: false,
            x: zona.x - g, y: zona.y - g, width: zona.w + 2 * g, height: zona.h + 2 * g,
        });
        Main.layoutManager.addTopChrome(this._marco, {trackFullscreen: false});
    }
}
