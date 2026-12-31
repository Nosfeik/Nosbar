import GLib from 'gi://GLib';
import GObject from 'gi://GObject';
import Meta from 'gi://Meta';
import Mtk from 'gi://Mtk';
import Shell from 'gi://Shell';
import St from 'gi://St';

import * as Main from 'resource:///org/gnome/shell/ui/main.js';
import {TilePreview} from 'resource:///org/gnome/shell/ui/windowManager.js';

import {Arbol, centro, dentro} from '../arbol.js';
import {devolver, pedir} from '../atajos.js';
import {Mudanza} from '../mudanza.js';

// Lo que crece o se encoge una ventana con cada tecla, del área de trabajo.
const PASO = 0.05;
// Una suelta que no tiene otro tamaño, también del área de trabajo.
const SUELTA = [0.6, 0.7];
// Lo que tarda una app en contestar el tamaño que se le pidió; después cuenta el que puso (ms).
const CONTESTA = 400;
// Al conectar o quitar un monitor Mutter reparte las ventanas a su modo un poco después; en ese rato las
// del mosaico no le hacen caso (µs).
const FIRMES = 1500000;
// Y lo que tarda una en regresar a como estaba al apagar (µs).
const LLEGA = 1000000;
// El video flotante de los navegadores, que en Wayland no dice de otra forma lo que es, y la barra de
// Recordly.
const APARTE = /^(picture.in.picture|imagen (en|con) imagen.*|pantalla en pantalla|v[ií]deo flotante|recordly-hud)$/i;

// Las que nacen sueltas y en medio, del tamaño que piden: en un pedazo de la pantalla no se usan. Con la
// tecla de soltar entran al mosaico como cualquiera.
const SUELTAS = new Set(['nosbar-recorder']);

const FLOTAN = [Meta.WindowType.NORMAL, Meta.WindowType.DIALOG, Meta.WindowType.MODAL_DIALOG, Meta.WindowType.UTILITY];
const HACIA = {
    izquierda: Meta.DisplayDirection.LEFT, derecha: Meta.DisplayDirection.RIGHT,
    arriba: Meta.DisplayDirection.UP, abajo: Meta.DisplayDirection.DOWN,
};
const CONTRARIO = {izquierda: 'derecha', derecha: 'izquierda', arriba: 'abajo', abajo: 'arriba'};
// Las orillas que jala cada Meta.GrabOp.
const ORILLAS = [[0x1000, 'izquierda'], [0x2000, 'derecha'], [0x4000, 'abajo'], [0x8000, 'arriba']];
const CAMBIA_TAMANO = 0xf000;

const TECLAS = {
    ...Object.fromEntries(Object.keys(HACIA).flatMap(l => [
        [`mosaico-foco-${l}`, m => m._foco(l)], [`mosaico-mover-${l}`, m => m._mover(l)]])),
    'mosaico-ancho-menos': m => m._crecer(true, -1),
    'mosaico-ancho-mas': m => m._crecer(true, 1),
    'mosaico-alto-menos': m => m._crecer(false, -1),
    'mosaico-alto-mas': m => m._crecer(false, 1),
    'mosaico-soltar': m => m._soltarOVolver(),
};
const REPITEN = /ancho|alto/;

const caja = ({x, y, width, height}) => ({x, y, width, height});
const iguales = (a, b) => !!a && !!b && a.x === b.x && a.y === b.y && a.width === b.width && a.height === b.height;
const mide = (a, b) => a.width === b.width && a.height === b.height;
const llena = win => win.get_maximize_flags() !== 0 || win.is_fullscreen();
const mismo = (a, b) => a?.ws === b.ws && a.salida === b.salida;
const ahora = () => global.get_current_time() || global.display.get_current_time_roundtrip();

// Cómo quedaron acomodadas la última vez, por si se vuelve a prender.
let recuerdo = [];

// Mutter pregunta aquí por cada cambio de lugar de una ventana, así que la app, la shell o quien sea
// que la quiera mover la deja donde le toca. Y las nuevas nacen de su tamaño.
const Restriccion = GObject.registerClass({
    Implements: [Meta.ExternalConstraint],
}, class NosbarMosaicoRestriccion extends GObject.Object {
    vfunc_constrain(win, info) {
        const r = this.lugar?.(win, info.new_rect);
        if (r)
            info.set_rect(new Mtk.Rectangle(r));
        return false;
    }
});

// El modo mosaico: las ventanas de cada espacio y monitor se reparten solas el área de trabajo, cada
// nueva en la mitad de la que tenía el foco (arbol.js), y se deslizan a su lugar (mudanza.js). Lo
// prende Rust (`windows.tiling`) con `mosaico.poner`; apagado no hay ni una señal conectada.
//
// Una ficha por ventana. `vista`: ya salió. `lugar`: el árbol donde está, o null si flota.
// `destino`: a dónde va, mientras llega. `casa`: el que tenía en un monitor que se fue. `suelta`: la
// soltó el usuario. `nocabe`: flota porque no hay dónde. `antes`: cómo estaba al prender.
export default class Mosaico {
    constructor(ext) {
        this._ext = ext;
        this._mudanza = new Mudanza();
        // Las que van de regreso a como estaban, por si se vuelve a prender antes de que lleguen.
        this._regresos = new WeakMap();
        // Si la sesión pasada se cerró con el modo prendido, las teclas siguen prestadas.
        devolver(ext.settings);
        ext.puente.atender('mosaico.poner', ({si}) => this._poner(!!si));
        ext.mosaico = this;
    }

    destroy() {
        this._ext.puente.dejar('mosaico.poner');
        this._apagar();
        this._mudanza.destroy();
        this._ext.mosaico = this._ext = null;
    }

    _poner(si) {
        if (si === !!this._fichas)
            return;
        if (si)
            this._prender();
        else
            this._apagar();
    }

    // ------------------------------------------------------ prender y apagar

    _prender() {
        const {settings} = this._ext;
        this._fichas = new Map();
        this._lugares = recuerdo;
        recuerdo = [];
        this._usos = this._firmes = 0;
        this._restriccion = new Restriccion();
        this._restriccion.lugar = (win, pide) => this._restringe(win, pide);

        this._pedirTeclas();
        settings.connectObject('changed', (_s, llave) => TECLAS[llave] && this._pedirTeclas(), this);
        for (const [llave, fn] of Object.entries(TECLAS)) {
            Main.wm.addKeybinding(llave, settings,
                REPITEN.test(llave) ? Meta.KeyBindingFlags.NONE : Meta.KeyBindingFlags.IGNORE_AUTOREPEAT,
                Shell.ActionMode.NORMAL, () => fn(this));
        }

        global.display.connectObject(
            'window-created', (_d, win) => this._conocer(win),
            'notify::focus-window', () => this._cambioFoco(),
            'workareas-changed', () => this._pronto(),
            'window-entered-monitor', () => this._pronto(),
            'grab-op-begin', (_d, win, op) => this._agarra(win, op),
            'grab-op-end', () => this._suelta(),
            this);
        global.workspace_manager.connectObject('active-workspace-changed', () => this._mudanza.destroy(), this);
        this._ext.reparto.connectObject('antes', () => this._mudanza.destroy(), 'cambio', () => this._pronto(), this);
        Main.overview.connectObject('showing', () => this._mudanza.destroy(), this);
        Main.layoutManager.connectObject('monitors-changed', () => {
            this._firmes = GLib.get_monotonic_time() + FIRMES;
            // La que no se dejó pudo estar nada más ocupada: en otra pantalla se le vuelve a pedir.
            for (const f of this._fichas.values())
                f.terca = null;
            this._pronto();
        }, this);

        const ventanas = global.display.list_all_windows()
            .sort((a, b) => b.get_user_time() - a.get_user_time());
        for (const win of ventanas)
            this._conocer(win, true);
        const vivas = new Set(ventanas.map(w => w.get_id()));
        this._lugares.forEach(l => l.arbol.podar(vivas));
        this._cambioFoco();
        this._ordenar();
        this._ext.aspecto.enMosaico(true);
    }

    _apagar() {
        if (!this._fichas)
            return;
        this._ext.aspecto.enMosaico(false);
        this._agarre?.f.win.disconnectObject(this._agarre);
        this._agarre = this._jalon = null;
        this._vista?.destroy();
        this._vista = null;
        for (const t of ['_revisa', '_despues']) {
            if (this[t])
                GLib.source_remove(this[t]);
            this[t] = 0;
        }
        if (this._luego)
            global.compositor.get_laters().remove(this._luego);
        this._luego = 0;
        for (const o of [global.display, global.workspace_manager, Main.overview, Main.layoutManager, this._ext.settings, this._ext.reparto])
            o.disconnectObject(this);
        for (const llave of Object.keys(TECLAS))
            Main.wm.removeKeybinding(llave);
        // Al cerrar sesión las teclas se quedan prestadas y las ventanas donde están.
        const {acabando} = this._ext;
        if (!acabando)
            devolver(this._ext.settings);

        for (const l of this._lugares)
            l.area = null;
        recuerdo = this._lugares.filter(l => !l.arbol.vacio);
        this._restriccion.lugar = null;
        for (const f of this._fichas.values()) {
            f.win.disconnectObject(this);
            f.win.remove_external_constraint(this._restriccion);
        }
        if (!acabando) {
            for (const f of this._fichas.values())
                this._comoAntes(f);
        }
        this._fichas = this._lugares = this._restriccion = null;
    }

    _pedirTeclas() {
        pedir(this._ext.settings);
    }

    // De regreso a su tamaño y su lugar. Las que se abrieron con el modo prendido se quedan donde están.
    _comoAntes({win, antes, movida}) {
        if (!antes || !movida || !win.get_compositor_private() || win.is_fullscreen())
            return;
        this._regresos.set(win, {antes, hasta: GLib.get_monotonic_time() + LLEGA});
        if (antes.llena) {
            if (!win.is_maximized())
                win.maximize();
            return;
        }
        if (win.is_maximized())
            return;
        // En otro monitor, en el mismo punto de aquél.
        const {monitors} = Main.layoutManager;
        const [de, a] = [monitors[antes.monitor], monitors[win.get_monitor()]];
        const [dx, dy] = de && a ? [a.x - de.x, a.y - de.y] : [0, 0];
        this._llevar(win, {...antes.caja, x: antes.caja.x + dx, y: antes.caja.y + dy}, true);
    }

    // ------------------------------------------------------------- ventanas

    _conocer(win, vista = false) {
        const {cliente} = this._ext.puente;
        if (win.is_override_redirect() ||
            cliente && win.get_client_type() === Meta.WindowClientType.WAYLAND && cliente.owns_window(win))
            return;
        const f = {win, id: win.get_id(), vista, lugar: null, celda: null, uso: 0, suelta: this._naceSuelta(win)};
        this._fichas.set(win, f);
        if (vista) {
            f.uso = win.get_user_time();
            this._usos = Math.max(this._usos, f.uso);
            const regreso = this._regresos.get(win);
            f.antes = regreso?.hasta > GLib.get_monotonic_time() ? regreso.antes
                : {caja: caja(win.get_frame_rect()), llena: win.is_maximized(), monitor: win.get_monitor()};
        }
        const pronto = () => this._pronto();
        win.connectObject(
            'configure', (_w, config) => config.get_is_initial() && this._nace(f, config),
            // En X11 no avisa, pero ya se sabe todo de ella desde que nace.
            'shown', () => this._salio(f),
            'workspace-changed', pronto,
            'notify::on-all-workspaces', pronto,
            'notify::minimized', () => {
                this._mudanza.deja(win);
                this._pronto();
            },
            'notify::above', pronto,
            'notify::resizeable', pronto,
            'notify::window-type', pronto,
            'notify::title', () => APARTE.test(win.get_title() ?? '') && this._pronto(),
            'notify::fullscreen', () => this._cambioLlena(f),
            'notify::maximized-horizontally', () => this._cambioLlena(f),
            'notify::maximized-vertically', () => this._cambioLlena(f),
            'size-changed', () => this._cambioTamano(f),
            'raised', () => this._subio(f),
            'unmanaging', () => this._seFue(f),
            this);
        win.add_external_constraint(this._restriccion);
    }

    _seFue(f) {
        f.win.disconnectObject(this);
        this._fichas.delete(f.win);
        if (this._agarre?.f === f)
            this._suelta();
        // También en los monitores que ahora no están.
        for (const l of this._lugares) {
            if (l.arbol.tiene(f.id)) {
                l.arbol.quitar(f.id);
                l.sucio = true;
            }
        }
        this._pronto();
    }

    // Antes de su primer cuadro: que nazca de su tamaño. Lo demás se acomoda cuando sale, porque
    // hasta entonces no se sabe si se deja cambiar de tamaño.
    _nace(f, config) {
        if (f.win.get_client_type() === Meta.WindowClientType.X11) {
            global.compositor.get_laters().add(Meta.LaterType.BEFORE_REDRAW, () => {
                if (this._fichas?.get(f.win) === f)
                    this._salio(f);
                return GLib.SOURCE_REMOVE;
            });
        }
        // En Wayland apenas aquí se sabe de qué app es.
        f.suelta ||= !f.vista && this._naceSuelta(f.win);
        if (f.vista || config.get_is_fullscreen() || !this._va(f))
            return;
        const lugar = this._lugar(this._destino(f), false);
        const medidas = this._medidas(lugar);
        if (!medidas)
            return;
        const arbol = lugar.arbol.copia();
        // Las que vienen en camino también cuentan.
        const juntas = [...this._fichas.values()].filter(o => o.nace && mismo(o.nace.lugar, lugar));
        juntas.forEach((o, i) => arbol.acomodar(o.id, juntas[i - 1]?.id ?? lugar.foco, medidas));
        if (!arbol.acomodar(f.id, juntas.at(-1)?.id ?? lugar.foco, medidas))
            return;
        const celda = arbol.colocar(medidas).get(f.id);
        f.nace = {lugar, celda};
        f.pedidas = [celda];
        config.set_maximize_flags(0);
        config.set_position(celda.x, celda.y);
        config.set_size(celda.width, celda.height);
    }

    _salio(f) {
        if (f.vista) {
            // Escondida, a lo mejor ni pintó el tamaño que se le pidió: el tiempo cuenta desde ahora.
            if (f.pedido) {
                f.pedido = GLib.get_monotonic_time() / 1000;
                this._volverARevisar();
            }
            return;
        }
        f.vista = true;
        const nacio = f.nace;
        delete f.nace;
        if (nacio)
            f.destino = nacio.lugar;
        this._ext.reparto.conocer(f.win, nacio?.lugar.ws?.index());
        this._ordenar();
        if (nacio && f.lugar)
            this._ext.reparto.mover(f.win, this._indice(f.lugar));
        // Era de tamaño fijo, o no cupo: que no se quede en la esquina de su lugar.
        if (nacio && !f.lugar)
            this._centrar(f, f.nocabe ? null : f.win.get_frame_rect());
        else if (f.suelta && !llena(f.win))
            this._centrar(f, f.win.get_frame_rect());
    }

    _cambioTamano(f) {
        // Con varios pedidos seguidos, el que llega puede ser el de antes: el último sigue en camino.
        const r = f.win.get_frame_rect();
        f.contesto ||= !f.pedidas?.slice(0, -1).some(p => mide(p, r));
        // Cambió sola, o contestó a algo de antes de estar aquí.
        if (f.lugar && f.celda && !f.pedido && !iguales(f.win.get_frame_rect(), this._donde(f))) {
            f.lugar.sucio = true;
            this._pronto();
        }
    }

    _cambioLlena(f) {
        const {win, lugar} = f;
        this._mudanza.deja(win);
        if (lugar) {
            lugar.sucio = true;
            // Mutter la regresa a donde recuerda, y a veces es la esquina de otro monitor.
            if (!llena(win) && this._indice(lugar) === win.get_monitor())
                f.destino = lugar;
        }
        // La que se destapa al jalarla del título se sigue llevando en la mano.
        if (this._jalon?.win === win && !llena(win))
            this._agarra(win, this._jalon.op);
        this._pronto();
    }

    // Si la ventana va en el mosaico.
    _va({win, suelta, lugar}) {
        if (suelta || win.minimized || win.get_window_type() !== Meta.WindowType.NORMAL || win.get_transient_for() ||
            win.is_above() || win.skip_taskbar || APARTE.test(win.get_title() ?? ''))
            return false;
        // Fija en todos los espacios. En un monitor sin espacios todas dicen que sí.
        if (this._ext.reparto.indice(win) < 0 && this._espacio(win.get_monitor()))
            return false;
        // Maximizada o en pantalla completa todas dicen que no.
        return llena(win) ? !!lugar || win.can_maximize() : win.resizeable;
    }

    // En qué espacio y monitor le toca.
    _destino(f) {
        const {win, lugar} = f;
        if (f.vista) {
            // Con espacios en cada monitor, el suyo dice en cuál va, aunque todavía no llegue.
            const {reparto} = this._ext;
            const suyo = reparto.indice(win);
            const i = reparto.monitorDe(suyo) >= 0 ? reparto.monitorDe(suyo) : win.get_monitor();
            const salida = this._ext.ventanas.conector(i);
            if (reparto.activo)
                return {ws: this._espacio(i, this._ws(suyo)), salida};
            const ws = this._espacio(i, win.get_workspace());
            // En camino a otro monitor, o en pantalla completa en el de junto.
            const de = f.destino ?? (win.is_fullscreen() ? lugar : null);
            return de && de.salida !== salida && this._vivo(de) ? {ws: de.ws, salida: de.salida} : {ws, salida};
        }
        // Una nueva sale en el monitor del puntero, como en GNOME, o en el del foco si se acaba de
        // cambiar con el teclado.
        const {reparto} = this._ext;
        const [x, y] = global.get_pointer();
        const t = reparto.teclado;
        let i = t && t.x === x && t.y === y && t.i < global.display.get_n_monitors() ? t.i : global.display.get_current_monitor();
        if (!reparto.activo)
            return {ws: this._espacio(i, win.get_workspace()), salida: this._ext.ventanas.conector(i)};
        const n = reparto.deNueva(win, i);
        i = n < 0 ? i : reparto.monitorDe(n);
        return {ws: this._espacio(i, this._ws(n)), salida: this._ext.ventanas.conector(i)};
    }

    _ws(n) {
        return n < 0 ? undefined : global.workspace_manager.get_workspace_by_index(n);
    }

    // El que se ve en ese monitor, o `ws`. null: ese monitor no cambia de espacio.
    _espacio(i, ws = undefined) {
        const visto = this._ext.reparto.visto(i);
        return visto && (ws ?? visto);
    }

    // -------------------------------------------------------------- lugares

    _lugar({ws, salida}, guarda = true) {
        let l = this._lugares.find(o => mismo(o, {ws, salida}));
        if (!l) {
            l = {ws, salida, arbol: new Arbol(), foco: null, area: null};
            if (guarda)
                this._lugares.push(l);
        }
        return l;
    }

    // El que se ve en ese monitor.
    _lugarEn(i) {
        return this._lugar({ws: this._espacio(i), salida: this._ext.ventanas.conector(i)}, false);
    }

    _indice({salida}) {
        return salida ? global.backend.get_monitor_manager().get_monitor_for_connector(salida) : -1;
    }

    // Si su monitor sigue ahí. El que pasa a ser el principal, o deja de serlo, ahora sí (o ya no)
    // cambia de espacio: es otro lugar.
    _vivo(lugar) {
        const i = this._indice(lugar);
        const suyo = lugar.ws ? this._ext.reparto.monitorDe(lugar.ws.index()) : -1;
        return i >= 0 && i < global.display.get_n_monitors() && !lugar.ws === !this._espacio(i) && (suyo < 0 || suyo === i);
    }

    _margen() {
        return Math.round(this._ext.aspecto.margen * St.ThemeContext.get_for_stage(global.stage).scale_factor);
    }

    // null: ese monitor ya no está.
    _medidas(lugar) {
        const ws = lugar.ws ?? global.workspace_manager.get_active_workspace();
        if (!this._vivo(lugar) || ws.index() < 0)
            return null;
        return {area: caja(ws.get_work_area_for_monitor(this._indice(lugar))), margen: this._margen(), minimo: id => this._minimo(id)};
    }

    _minimo(id) {
        const f = this._ficha(id);
        if (!f)
            return undefined;
        const {win} = f;
        const [hay, width, height] = win.get_min_size();
        const min = hay && !llena(win)
            ? win.client_rect_to_frame_rect(new Mtk.Rectangle({x: 0, y: 0, width, height})) : f.minimo;
        f.minimo = min;
        return {
            width: Math.max(1, min?.width ?? 1, f.terca?.width ?? 1),
            height: Math.max(1, min?.height ?? 1, f.terca?.height ?? 1),
        };
    }

    _ficha(id) {
        for (const f of this._fichas.values()) {
            if (f.id === id)
                return f;
        }
        return null;
    }

    _uso = id => this._ficha(id)?.uso ?? 0;

    // ------------------------------------------------------------ acomodar

    _pronto() {
        if (this._fichas)
            this._luego ||= global.compositor.get_laters().add(Meta.LaterType.BEFORE_REDRAW, () => {
                this._luego = 0;
                this._ordenar();
                return GLib.SOURCE_REMOVE;
            });
    }

    // Mete y saca del mosaico lo que haga falta y acomoda lo que cambió. Se puede llamar cuando sea.
    _ordenar() {
        // En pleno cambio de espacio se ven copias que ya no siguen a las ventanas.
        if (Main.wm._workspaceAnimation?._switchData || this._ext.reparto.moviendose) {
            this._despues ||= GLib.timeout_add(GLib.PRIORITY_DEFAULT, 40, () => {
                this._despues = 0;
                this._ordenar();
                return GLib.SOURCE_REMOVE;
            });
            return;
        }
        const nuevas = [];
        for (const f of this._fichas.values()) {
            if (!f.vista || f === this._agarre?.f)
                continue;
            // Regresó el monitor de donde venía. Si mientras cambió de espacio, se respeta.
            const casa = f.casa && this._vivo(f.casa) ? f.casa : null;
            if (casa && !this._ext.reparto.activo) {
                const {ws, salida} = casa;
                f.destino = this._lugar({ws: ws && !f.win.is_on_all_workspaces() ? f.win.get_workspace() : ws, salida});
            }
            const va = this._va(f);
            const l = va ? this._lugar(this._destino(f)) : null;
            if (f.lugar && f.lugar !== l)
                this._sacar(f);
            if (casa)
                f.casa = null;
            if (!va)
                f.nocabe = false;
            else if (!f.lugar)
                nuevas.push([f, this._lugar(l)]);
        }
        // Varias a la vez van en cadena, no todas en la del foco.
        const ultimas = new Map();
        for (const [f, l] of nuevas) {
            this._meter(f, l, ultimas.get(l) ?? l.foco);
            if (f.lugar)
                ultimas.set(l, f.id);
        }
        this._lugares = this._lugares.filter(l => {
            // Las que ya no son de aquí (el monitor regresó sin ellas).
            if (this._vivo(l)) {
                const son = new Set(l.arbol.ids.filter(id => this._ficha(id)?.lugar === l));
                if (son.size !== l.arbol.ids.length) {
                    l.arbol.podar(son);
                    l.sucio = true;
                }
            }
            return !l.arbol.vacio && (l.ws?.index() ?? 0) >= 0;
        });
        for (const l of this._lugares)
            this._colocar(l);
        const foco = this._fichas.get(global.display.focus_window);
        if (nuevas.length && foco?.lugar)
            this._destapar(foco);
    }

    _sacar(f) {
        const l = f.lugar;
        f.lugar = f.celda = f.real = null;
        // Su acomodo espera a que regrese.
        if (!this._vivo(l)) {
            f.de = l;
            f.casa ??= l;
            return;
        }
        f.sitio = l.arbol.quitar(f.id);
        l.sucio = true;
    }

    _meter(f, l, junto) {
        const medidas = this._medidas(l);
        // Ya flotaba por eso, y nada cambió.
        if (!medidas || f.nocabe && !l.sucio && iguales(l.area, medidas.area))
            return;
        const de = f.de;
        f.de = null;
        // Las de un monitor que se fue llegan juntas, acomodadas entre ellas como estaban.
        if (de && !l.arbol.tiene(f.id)) {
            const suyas = new Set([...this._fichas.values()].filter(o => (o === f || o.de === de) && !o.lugar &&
                this._va(o) && this._lugar(this._destino(o)) === l).map(o => o.id));
            const grupo = de.arbol.copia().podar(suyas);
            if (!grupo.vacio && l.arbol.acomodar(grupo, junto, medidas)) {
                for (const id of grupo.ids) {
                    const o = this._ficha(id);
                    o.de = null;
                    this._quedo(o, l);
                }
                return;
            }
        }
        if (l.arbol.tiene(f.id) || l.arbol.regresar(f.id, f.sitio, medidas) || l.arbol.acomodar(f.id, junto, medidas))
            this._quedo(f, l);
        else
            f.nocabe = true;
    }

    _quedo(f, l) {
        const {win} = f;
        f.lugar = l;
        f.sitio = null;
        f.nocabe = false;
        l.sucio = true;
        if (win.has_focus() || !l.foco)
            l.foco = f.id;
        // La maximizada se guarda para cuando la maximice el usuario.
        if (win.get_maximize_flags() !== 0 && !f.entro) {
            const actor = win.get_compositor_private();
            if (actor)
                Main.wm.skipNextEffect(actor);
            win.set_unmaximize_flags(Meta.MaximizeFlags.BOTH);
        }
        f.entro = f.movida = true;
    }

    _colocar(l, anima = true) {
        const medidas = this._medidas(l);
        if (!medidas || !l.sucio && iguales(l.area, medidas.area) && l.margen === medidas.margen)
            return;
        // Cambió la pantalla, o una app no se dejó: la última en llegar es la que flota.
        while (!l.arbol.cabe(medidas) && l.arbol.ids.length > 1) {
            const f = l.arbol.ids.map(id => this._ficha(id)).filter(o => o).sort((a, b) => b.id - a.id)[0];
            l.arbol.quitar(f.id);
            f.lugar = f.celda = null;
            f.nocabe = true;
            this._centrar(f);
        }
        l.sucio = false;
        l.area = medidas.area;
        l.margen = medidas.margen;
        for (const [id, celda] of l.arbol.colocar(medidas)) {
            const f = this._ficha(id);
            if (!f || f.lugar !== l)
                continue;
            if (!iguales(f.celda, celda))
                f.real = null;
            f.celda = celda;
            this._aSuCelda(f, anima);
        }
    }

    _aSuCelda(f, anima = true) {
        const {win} = f;
        if (llena(win) || this._agarre?.f === f)
            return;
        const donde = this._donde(f);
        if (iguales(win.get_frame_rect(), donde)) {
            f.destino = null;
            return;
        }
        f.contesto = false;
        f.pedido = GLib.get_monotonic_time() / 1000;
        f.pedidas = [...(f.pedidas ?? []).slice(-3), donde];
        // Pedida desde otro monitor, Mutter la deja de lo que mide ése.
        const i = this._indice(f.lugar);
        this._llevar(win, donde, anima, f.mandada || this._ext.reparto.activo && win.get_monitor() !== i ? i : -1);
        f.mandada = false;
        this._volverARevisar();
    }

    _volverARevisar() {
        this._revisa ||= GLib.timeout_add(GLib.PRIORITY_DEFAULT, CONTESTA, () => {
            this._revisa = 0;
            this._revisar();
            return GLib.SOURCE_REMOVE;
        });
    }

    // Una que no llena su lugar (una terminal que va por renglones) queda en medio de él.
    _donde({celda, real}) {
        if (!real)
            return celda;
        const [x, y] = [celda.width - real.width, celda.height - real.height];
        return {x: celda.x + (x >> 1), y: celda.y + (y >> 1), ...real};
    }

    // `monitor`: a cuál la mandó el usuario. Mutter lo apunta: cuando se vuelve a conectar uno, le regresa
    // las ventanas que tiene apuntadas ahí.
    _llevar(win, r, anima, monitor = -1) {
        const seVe = !Main.overview.visible && win.showing_on_its_workspace() &&
            win.located_on_workspace(global.workspace_manager.get_active_workspace());
        if (anima && seVe)
            this._mudanza.va(win, r);
        else
            this._mudanza.deja(win);
        if (monitor >= 0) {
            this._libre = win;
            this._ext.reparto.mover(win, monitor);
            this._libre = null;
        }
        win.move_resize_frame(false, r.x, r.y, r.width, r.height);
    }

    // Las que no hicieron caso del tamaño. La que ni contestó tiene más tiempo: puede estar ocupada.
    _revisar() {
        const hace = f => GLib.get_monotonic_time() / 1000 - f.pedido;
        for (const f of this._fichas.values()) {
            const {win, celda, lugar} = f;
            if (!f.pedido || !lugar || !celda || llena(win) || this._agarre?.f === f || !win.showing_on_its_workspace() || win.is_hidden())
                continue;
            if (hace(f) < (f.contesto ? 1 : 4) * CONTESTA && !iguales(win.get_frame_rect(), this._donde(f))) {
                this._volverARevisar();
                continue;
            }
            f.pedido = 0;
            f.pedidas = f.destino = null;
            const {width, height} = win.get_frame_rect();
            if (width > celda.width + 1 || height > celda.height + 1) {
                f.terca = {width: width > celda.width + 1 ? width : 1, height: height > celda.height + 1 ? height : 1};
                lugar.sucio = true;
            } else if (width < celda.width - 1 || height < celda.height - 1) {
                f.real = {width, height};
                this._aSuCelda(f);
            }
        }
        this._pronto();
    }

    // ---------------------------------------------------- lo que pide Mutter

    // El lugar que le toca, o null para dejarla donde se pide.
    _restringe(win, pide) {
        const f = this._fichas.get(win);
        if (f?.nace)
            return f.nace.celda;
        if (!f?.lugar || !f.celda || llena(win) || this._libre === win)
            return null;
        const a = this._agarre;
        if (a?.f === f)
            return a.mueve ? null : this._jala(a, pide);
        // El pixel que marcos.js le quita a kitty para que se vuelva a medir: `_cambioTamano` lo regresa.
        if (iguales(this._donde(f), {...caja(pide), height: pide.height + 1}))
            return null;
        const i = this._indice(f.lugar);
        const {display} = global;
        if (i >= 0 && (f.destino === f.lugar || GLib.get_monotonic_time() < this._firmes && this._vivo(f.lugar)))
            return this._donde(f);
        // Se está yendo a otro monitor, o el suyo ya no está ahí.
        if (i < 0 || i >= display.get_n_monitors() || !dentro(display.get_monitor_geometry(i), ...centro(f.celda)))
            return null;
        const [x, y] = centro(pide);
        const otro = Array.from({length: display.get_n_monitors()}, (_, n) => n)
            .find(n => dentro(display.get_monitor_geometry(n), x, y));
        // Cuando cambia el área (el dock, la barra), Mutter empuja al de junto a la que ya no cabe.
        const quieta = otro === undefined || otro === i || !iguales(this._medidas(f.lugar)?.area, f.lugar.area) ||
            this._ext.reparto.empujada(win);
        return quieta ? this._donde(f) : null;
    }

    // ------------------------------------------------------------ el mouse

    _agarra(win, op) {
        const f = this._fichas.get(win);
        this._jalon = f?.lugar && llena(win) ? {win, op} : null;
        if (!f?.lugar || llena(win))
            return;
        const mueve = !(op & CAMBIA_TAMANO) && op !== Meta.GrabOp.KEYBOARD_RESIZING_UNKNOWN;
        this._mudanza.deja(win);
        f.destino = null;
        this._agarre = {f, op, mueve, teclado: !!(op & 0x100), de: caja(win.get_frame_rect())};
        if (mueve)
            win.connectObject('position-changed', () => this._apunta(), this._agarre);
    }

    // Una orilla jalada mueve también a las vecinas. Regresa cómo queda la ventana.
    _jala({f, op}, pide) {
        const {lugar, celda, id} = f;
        const medidas = this._medidas(lugar);
        if (!medidas)
            return celda;
        for (const [bit, lado] of ORILLAS) {
            const donde = {
                izquierda: pide.x, derecha: pide.x + pide.width, arriba: pide.y, abajo: pide.y + pide.height,
            }[lado];
            const era = {
                izquierda: celda.x, derecha: celda.x + celda.width, arriba: celda.y, abajo: celda.y + celda.height,
            }[lado];
            if (op & bit && donde !== era)
                lugar.arbol.jalar(id, lado, donde, medidas);
        }
        f.celda = lugar.arbol.colocar(medidas).get(id);
        if (!iguales(f.celda, celda)) {
            this._jalando ||= global.compositor.get_laters().add(Meta.LaterType.BEFORE_REDRAW, () => {
                this._jalando = 0;
                lugar.sucio = true;
                if (this._fichas)
                    this._colocar(lugar, false);
                return GLib.SOURCE_REMOVE;
            });
        }
        return f.celda;
    }

    // Dónde quedaría la que se lleva en la mano, y lo enseña.
    _apunta() {
        const a = this._agarre;
        const {f} = a;
        const [x, y] = a.teclado ? centro(f.win.get_frame_rect()) : global.get_pointer();
        const i = Main.layoutManager.monitors.findIndex(m => dentro(m, x, y));
        if (i < 0)
            return;
        const lugar = this._lugarEn(i);
        const medidas = this._medidas(lugar);
        const sobre = lugar.arbol.zona(x, y);
        // Entre dos ventanas se queda la última.
        if (!medidas || !sobre && !lugar.arbol.vacio)
            return;
        const era = a.va;
        a.va = null;
        if (lugar.arbol.vacio) {
            a.va = {lugar, celda: medidas.area};
        } else if (sobre.id !== f.id) {
            for (const zona of new Set([sobre.zona, 'centro'])) {
                const arbol = this._soltada(f, lugar, {...sobre, zona});
                if (arbol.cabe(medidas)) {
                    a.va = {lugar, id: sobre.id, zona, celda: arbol.colocar(medidas).get(f.id)};
                    break;
                }
            }
        }
        if (!a.va) {
            this._vista?.close();
        } else if (!iguales(era?.celda, a.va.celda)) {
            this._vista ??= new TilePreview();
            this._vista.open(f.win, new Mtk.Rectangle(a.va.celda), i);
        }
    }

    // El árbol de `lugar` con la ventana suelta ahí.
    _soltada(f, lugar, {id, zona}) {
        const arbol = lugar.arbol.copia();
        if (lugar === f.lugar)
            arbol.soltar(f.id, id, zona);
        else if (zona === 'centro')
            arbol.reemplazar(id, f.id);
        else
            arbol.pegar(f.id, id, zona);
        return arbol;
    }

    _suelta() {
        this._jalon = null;
        const a = this._agarre;
        if (!a)
            return;
        this._agarre = null;
        a.f.win.disconnectObject(a);
        this._vista?.close();
        if (!this._fichas.has(a.f.win) || !a.f.lugar)
            return;
        // Con Escape Mutter la regresa sola a donde estaba.
        if (a.va && !iguales(a.de, a.f.win.get_frame_rect()))
            this._soltar(a.f, a.va);
        a.f.lugar.sucio = true;
        this._ordenar();
    }

    _soltar(f, {lugar, id, zona}) {
        const de = f.lugar;
        f.casa = null;
        if (lugar === de) {
            de.arbol.soltar(f.id, id, zona);
            return;
        }
        if (!this._lugares.includes(lugar))
            this._lugares.push(lugar);
        const otra = id === undefined ? null : this._ficha(id);
        if (zona === 'centro') {
            lugar.arbol.reemplazar(id, f.id);
            de.arbol.reemplazar(f.id, id);
            this._mudar(otra, de);
        } else {
            de.arbol.quitar(f.id);
            if (otra)
                lugar.arbol.pegar(f.id, id, zona);
            else
                lugar.arbol.acomodar(f.id, null, this._medidas(lugar));
        }
        this._mudar(f, lugar);
    }

    // A otro monitor: hasta que Mutter la dé por llegada, su destino es ese.
    _mudar(f, lugar) {
        f.lugar.sucio = lugar.sucio = true;
        f.lugar = f.destino = lugar;
        this._ext.reparto.mudar(f.win, lugar.ws?.index());
        f.mandada = true;
        f.celda = f.real = null;
        if (f.win.has_focus())
            lugar.foco = f.id;
    }

    // ---------------------------------------------------------- el teclado

    // La ventana con el foco. Con un popup de la barra abierto, la que lo tenía.
    _actual() {
        const {ventanas} = this._ext;
        const win = global.display.focus_window;
        return win && ventanas.esMia(win) ? ventanas.anterior : win;
    }

    _cambioFoco() {
        const win = global.display.focus_window;
        const f = win && this._fichas.get(win);
        if (!f)
            return;
        f.uso = ++this._usos;
        if (this._ext.reparto.teclado && win.get_monitor() !== this._ext.reparto.teclado.i && !f.destino)
            this._ext.reparto.teclado = null;
        if (!f.lugar)
            return;
        f.lugar.foco = f.id;
        this._destapar(f);
    }

    // Una maximizada taparía a la que se va a usar.
    _destapar(f) {
        if (llena(f.win) || Main.overview.visible)
            return;
        for (const id of f.lugar.arbol.ids) {
            const {win} = this._ficha(id) ?? {};
            if (win && win !== f.win && win.get_maximize_flags() !== 0 && !win.is_fullscreen())
                win.set_unmaximize_flags(Meta.MaximizeFlags.BOTH);
        }
    }

    // Lo que flota no se esconde detrás del mosaico, que llena todo.
    _subio(f) {
        if (this._subiendo || !f.lugar || llena(f.win))
            return;
        this._subiendo ||= global.compositor.get_laters().add(Meta.LaterType.BEFORE_REDRAW, () => {
            if (this._fichas && f.lugar) {
                const flotan = [...this._fichas.values()].filter(o => o.vista && !o.lugar && !o.win.minimized && !llena(o.win) &&
                    FLOTAN.includes(o.win.get_window_type()) && o.win.get_monitor() === f.win.get_monitor() &&
                    o.win.showing_on_its_workspace()).map(o => o.win);
                for (const win of global.display.sort_windows_by_stacking(flotan))
                    win.raise();
            }
            this._subiendo = 0;
            return GLib.SOURCE_REMOVE;
        });
    }

    _vecino(i, lado) {
        return global.display.get_monitor_neighbor_index(i, HACIA[lado]);
    }

    _foco(lado) {
        const win = this._actual();
        const f = win && this._fichas.get(win);
        const i = win?.get_monitor() ?? global.display.get_current_monitor();
        const l = this._lugarEn(i);
        if (!win) {
            this._activar(l.foco, i);
            return;
        }
        const r = f?.celda ?? win.get_frame_rect();
        const id = l.arbol.vecina(r, lado, this._uso, f?.id);
        const otro = id === null ? this._vecino(i, lado) : i;
        if (id !== null)
            this._activar(id, i);
        else if (otro >= 0)
            this._activar(this._lugarEn(otro).arbol.vecina(r, lado, this._uso), otro);
    }

    _activar(id, i) {
        const f = id === null ? null : this._ficha(id);
        if (!f)
            return;
        const [x, y] = global.get_pointer();
        this._ext.reparto.teclado = {i, x, y};
        f.win.activate(ahora());
    }

    // Cambia de lugar con la de ese lado. En la orilla pasa al otro monitor, y si no hay, se queda con
    // toda esa orilla.
    _mover(lado) {
        const win = this._actual();
        const f = win && this._fichas.get(win);
        if (!f || win.is_fullscreen())
            return;
        f.casa = null;
        const i = win.get_monitor();
        if (!f.lugar) {
            const otro = this._vecino(i, lado);
            if (otro >= 0 && win.allows_move())
                win.move_to_monitor(otro);
            return;
        }
        if (win.get_maximize_flags() !== 0)
            win.set_unmaximize_flags(Meta.MaximizeFlags.BOTH);
        const l = f.lugar;
        const id = l.arbol.vecina(f.celda, lado, this._uso, f.id);
        const otro = id === null ? this._vecino(i, lado) : -1;
        if (otro >= 0) {
            const alla = this._lugarEn(otro);
            const junto = alla.arbol.vecina(f.celda, lado, this._uso);
            const va = {id: junto ?? undefined, zona: CONTRARIO[lado]};
            const medidas = this._medidas(alla);
            if (!medidas || junto !== null && !this._soltada(f, alla, va).cabe(medidas))
                return;
            this._soltar(f, {lugar: alla, ...va});
            const [x, y] = global.get_pointer();
            this._ext.reparto.teclado = {i: otro, x, y};
        } else if (!this._intenta(l, a => id === null ? a.orilla(f.id, lado) : a.intercambiar(f.id, id))) {
            return;
        }
        this._ordenar();
    }

    _crecer(hor, signo) {
        const f = this._fichas.get(this._actual());
        const medidas = f?.lugar && this._medidas(f.lugar);
        if (!medidas || llena(f.win))
            return;
        const pasos = Math.round(medidas.area[hor ? 'width' : 'height'] * PASO) * signo;
        if (this._intenta(f.lugar, a => a.crecer(f.id, hor, pasos, medidas)))
            this._colocar(f.lugar);
    }

    // Cambia el árbol, si todas caben así.
    _intenta(l, fn) {
        const arbol = l.arbol.copia();
        if (fn(arbol) === false || !arbol.cabe(this._medidas(l)))
            return false;
        l.arbol = arbol;
        l.sucio = true;
        return true;
    }

    _naceSuelta(win) {
        return SUELTAS.has(win.get_wm_class()) || !!this._ext.reglas?.de(win)?.flota;
    }

    // Una regla de Ajustes cambió (reglas.js), y esta ya está abierta.
    flotar(win, si) {
        const f = this._fichas?.get(win);
        if (!f || f.suelta === si || llena(win))
            return;
        f.suelta = si;
        f.casa = null;
        this._ordenar();
        if (si)
            this._centrar(f);
    }

    _soltarOVolver() {
        const f = this._fichas.get(this._actual());
        if (!f || f.win.is_fullscreen())
            return;
        if (f.win.get_maximize_flags() !== 0 && (f.lugar || f.suelta))
            f.win.set_unmaximize_flags(Meta.MaximizeFlags.BOTH);
        f.casa = null;
        if (f.lugar) {
            f.suelta = true;
            this._ordenar();
            this._centrar(f);
            f.win.raise();
        } else if (f.suelta) {
            f.suelta = false;
            this._ordenar();
        }
    }

    // En medio de su monitor, con el tamaño que tenía antes del mosaico si no lo llenaba.
    _centrar(f, r = f.antes && !f.antes.llena ? f.antes.caja : null) {
        const {win} = f;
        const area = win.get_work_area_current_monitor();
        const min = this._minimo(f.id);
        const sirve = r && r.width <= area.width * 0.9 && r.height <= area.height * 0.9;
        const [width, height] = (sirve ? [r.width, r.height] : [area.width * SUELTA[0], area.height * SUELTA[1]])
            .map((n, i) => Math.round(Math.max(n, i ? min.height : min.width)));
        f.movida = true;
        this._llevar(win, {
            x: area.x + Math.round((area.width - width) / 2), y: area.y + Math.round((area.height - height) / 2), width, height,
        }, true);
    }
}
