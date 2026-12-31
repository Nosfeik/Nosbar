import Clutter from 'gi://Clutter';
import GLib from 'gi://GLib';
import Meta from 'gi://Meta';

import {InjectionManager} from 'resource:///org/gnome/shell/extensions/extension.js';
import * as Signals from 'resource:///org/gnome/shell/misc/signals.js';
import * as Main from 'resource:///org/gnome/shell/ui/main.js';
import {WindowManager} from 'resource:///org/gnome/shell/ui/windowManager.js';
import {Workspace} from 'resource:///org/gnome/shell/ui/workspace.js';
import {WorkspaceSwitcherPopup} from 'resource:///org/gnome/shell/ui/workspaceSwitcherPopup.js';
import {
    ExtraWorkspaceView, SecondaryMonitorDisplay, WorkspacesDisplay,
} from 'resource:///org/gnome/shell/ui/workspacesView.js';

import {devolverMonitores, pedirMonitores} from './atajos.js';
import {Deslizador} from './deslizar.js';
import {ocupados} from './modulos/espacios.js';

// Al conectar o quitar un monitor Mutter reparte las ventanas a su modo un poco después: en ese rato el
// espacio de cada una manda sobre el monitor donde quedó (µs).
const FIRMES = 2000000;
// Una ventana cambia de monitor un poco después de que alguien la llevó (µs).
const LLEVADA = 500000;
// La que Mutter insiste en empujar se regresa a lo mucho estas veces seguidas.
const EMPUJONES = 3;

const {LEFT, RIGHT, UP, DOWN} = Meta.MotionDirection;
const {DESKTOP, DOCK} = Meta.WindowType;

const espacios = () => global.workspace_manager;
const espacio = n => espacios().get_workspace_by_index(n);
const ahora = () => global.get_current_time() || global.display.get_current_time_roundtrip();

// Con dos monitores, la primera mitad de los espacios es del principal y la otra del segundo, y cada uno
// enseña el suyo (`workspaces.split`; lo prende Rust con `espacios.repartir`).
//
// Mutter solo tiene un espacio a la vista para todos los monitores. Aquí ese es siempre el del principal.
// Del segundo, el que se ve va pegado en todos los espacios (`stick`), y los escondidos están de verdad en
// el suyo, que nunca se activa: así es Mutter el que los esconde, les quita el foco y no los cuenta en
// Alt+Tab, el dock ni la pantalla completa. Quien active uno de esos (una tecla, el dock, una app que pide
// su ventana) lo que hace es enseñarlo en su monitor.
//
// Apagado, o con un monitor, `activo` es false y todo contesta lo de GNOME.
export class Reparto extends Signals.EventEmitter {
    constructor(ext) {
        super();
        this._ext = ext;
        this.activo = false;
        // El monitor al que se llegó con el teclado, mientras no se mueva el mouse: {i, x, y}.
        this.teclado = null;
        this._recordados = new Map();
        this._vigiladas = new Set();
        this._deslizador = new Deslizador(this, () => this.emit('pasa'));
        ext.puente.atender('espacios.repartir', ({si}) => this._poner(!!si));
    }

    destroy() {
        this._ext.puente.dejar('espacios.repartir');
        if (this._si) {
            // Al cerrar sesión todo se queda como está: la siguiente lo encuentra ya pedido.
            if (this._ext.acabando)
                this._soltar();
            else
                this._poner(false);
        }
        this._ext = null;
    }

    _poner(si) {
        // Mutter se entera un poco después de lo que se le devuelve.
        const enTodos = !si && devolverMonitores(this._ext.settings);
        if (si === !!this._si)
            return;
        this._si = si;
        if (si) {
            // Si no, las del segundo monitor estarían en todos y no habría cómo esconderlas.
            pedirMonitores(this._ext.settings);
            Main.layoutManager.connectObject('monitors-changed', () => this._monitores(), this);
            espacios().connectObject('notify::n-workspaces', () => this._monitores(), this);
            this._monitores(true);
        } else {
            Main.layoutManager.disconnectObject(this);
            espacios().disconnectObject(this);
            this._recoger(enTodos);
            this.emit('cambio');
        }
    }

    // ------------------------------------------------------------ preguntas

    // De cuál espacio es una ventana, desde 0. -1: de ninguno (fija en todos, o en un monitor sin ellos).
    indice(win) {
        const suyo = this._pegadas?.get(win);
        if (suyo !== undefined)
            return suyo;
        return win.is_on_all_workspaces() ? -1 : win.get_workspace()?.index() ?? -1;
    }

    // El que se ve en ese monitor, o null si ahí no hay.
    visto(i) {
        if (this.activo)
            return i === this._otro ? espacio(this._visto) : i === this._primario ? espacios().get_active_workspace() : null;
        const suelto = Meta.prefs_get_workspaces_only_on_primary() && i !== global.display.get_primary_monitor();
        return suelto ? null : espacios().get_active_workspace();
    }

    // En qué monitor va ese espacio. -1: en el que sea.
    monitorDe(n) {
        if (!this.activo || n < 0)
            return -1;
        return n < this._tramo ? this._primario : this._otro;
    }

    // Los de ese monitor: [el primero, uno después del último].
    rango(i) {
        const {n_workspaces: n} = espacios();
        if (!this.activo)
            return [0, n];
        return i === this._otro ? [this._tramo, n] : i === this._primario ? [0, this._tramo] : [0, 0];
    }

    seVe(ws) {
        return ws.active || this.activo && ws.index() === this._visto;
    }

    // Cada monitor con espacios y el que enseña; con el gesto, el que ya se ve más.
    get monitores() {
        if (!this.activo)
            return [];
        return [
            {i: this._primario, n: espacios().get_active_workspace_index()},
            {i: this._otro, n: this._deslizador.viendo ?? this._visto},
        ];
    }

    // El monitor donde anda el usuario: a donde llegó con el teclado, o el del mouse.
    actual() {
        return this.activo && this._conTeclado() ? this.teclado.i : global.display.get_current_monitor();
    }

    _conTeclado() {
        const t = this.teclado;
        const [x, y] = global.get_pointer();
        return !!t && t.x === x && t.y === y && t.i < global.display.get_n_monitors();
    }

    conTeclado(i) {
        const [x, y] = global.get_pointer();
        this.teclado = {i, x, y};
    }

    get moviendose() {
        return this._deslizador.activo;
    }

    // Un cambio de Mutter que no es del principal: no se anima, se corrige solo (`_ajeno`).
    esAjeno(de, a) {
        return this.activo && (this._callado || Math.max(de, a) >= this._tramo);
    }

    // ------------------------------------------------------------- monitores

    _monitores(primera = false) {
        const {monitors, primaryIndex} = Main.layoutManager;
        const {n_workspaces: n} = espacios();
        const otro = monitors.findIndex(m => m.index !== primaryIndex);
        const conector = i => this._ext.ventanas.conector(i);
        const puede = otro >= 0 && n > 1 && !Meta.prefs_get_dynamic_workspaces();
        const son = puede ? `${conector(primaryIndex)} ${conector(otro)} ${n}` : '';
        this._firmes = primera ? 0 : GLib.get_monotonic_time() + FIRMES;
        if (this.activo && son === this._son) {
            this._deslizador.cortar();
            [this._primario, this._otro] = [primaryIndex, otro];
            this._revisarTodas();
            return;
        }
        if (this.activo)
            this._recoger();
        this._son = son;
        if (puede)
            this._separar(primaryIndex, otro, primera);
        this.emit('cambio');
    }

    // Se puede volver a llamar: deja a cada ventana en el monitor de su espacio.
    _separar(primario, otro, primera) {
        const activo = espacios().get_active_workspace_index();
        this._tramo = Math.ceil(espacios().n_workspaces / 2);
        [this._primario, this._otro] = [primario, otro];
        this._salida = this._ext.ventanas.conector(otro);
        const antes = this._recordados.get(this._salida) ?? 0;
        this._visto = activo >= this._tramo ? activo : antes >= this._tramo && antes < espacios().n_workspaces ? antes : this._tramo;
        this._pegadas = new Map();
        this._conocidas = new Set();
        this._pendientes = new Map();
        // Las que una regla ya mandó a un espacio antes de salir, aunque sea el que se ve.
        this._mandadas = new WeakSet();
        // Hasta cuándo se le cree a cada una que cambió de monitor porque alguien quiso.
        this._llevadas = new WeakMap();
        this._empujones = new WeakMap();
        this.activo = true;
        this._cambiarShell();

        const ventanas = this._porUso(global.display.list_all_windows());
        const donde = new Map(ventanas.map(win => [win, {n: this.indice(win), i: win.get_monitor()}]));
        if (activo >= this._tramo)
            this._activar(Math.min(this._principal ?? 0, this._tramo - 1));
        for (const win of ventanas) {
            if (!this._maneja(win))
                continue;
            this._vigilar(win);
            this._conocidas.add(win);
            const {n, i} = donde.get(win);
            if (i >= 0 && i !== primario && i !== otro)
                this._acomodar(win, -1);
            // Las que ya estaban ahí cuando se prendió: hasta ahora no eran de ningún espacio.
            else if (i === otro && n < this._tramo && (primera || n < 0))
                this._acomodar(win, this._visto);
            else if (n >= 0)
                this._acomodar(win, n);
        }
        global.display.connectObject(
            'window-created', (_d, win) => this._vigilar(win),
            'window-entered-monitor', (_d, _i, win) => {
                // Con una tecla de GNOME o con el menú de la ventana.
                if (Clutter.get_current_event() || global.display.is_grabbed())
                    this._llevar(win);
                this._pendiente(win, 'monitor');
            },
            'grab-op-end', (_d, win) => win && this._llevar(win),
            this);
        espacios().connectObject(
            'workspace-switched', (_w, de, a) => this._ajeno(de, a),
            // El que se deja puesto al quitar el monitor.
            'active-workspace-changed', () => this.emit('cambio'),
            this);
    }

    // Todas a su espacio de Mutter, como en un solo monitor. `sueltas`: apagado, las del segundo monitor
    // vuelven a estar en todos.
    _recoger(sueltas = false) {
        if (!this.activo)
            return;
        this._recordados.set(this._salida, this._visto);
        this._principal = espacios().get_active_workspace_index();
        const pegadas = this._porUso([...this._pegadas.keys()], espacios().get_active_workspace()).map(win => [win, this._pegadas.get(win)]);
        const escondidas = sueltas ? this._todas().filter(win => this.indice(win) >= this._tramo && !this._pegadas.has(win)) : [];
        this._soltar();
        for (const [win, n] of pegadas) {
            if (sueltas || n < 0)
                win.unstick();
            else
                win.change_workspace(espacio(n));
        }
        escondidas.forEach(win => win.change_workspace(espacios().get_active_workspace()));
    }

    _soltar() {
        if (!this.activo)
            return;
        this.activo = false;
        this._deslizador.cortar();
        this._cambios.clear();
        if (this._luego)
            global.compositor.get_laters().remove(this._luego);
        this._luego = 0;
        for (const win of this._vigiladas)
            win.disconnectObject(this);
        this._vigiladas.clear();
        global.display.disconnectObject(this);
        // Queda la de cuántos hay, si sigue prendido.
        espacios().disconnectObject(this);
        if (this._si && !this._ext.acabando)
            espacios().connectObject('notify::n-workspaces', () => this._monitores(), this);
        this._pegadas = this._conocidas = this._pendientes = this.teclado = null;
    }

    // ------------------------------------------------------------- ventanas

    _maneja(win) {
        return !win.is_override_redirect() && ![DESKTOP, DOCK].includes(win.get_window_type()) && !this._ext.ventanas.esMia(win);
    }

    _todas() {
        return [...this._vigiladas].filter(win => this._maneja(win));
    }

    // De la que hace más que no se usa a la más reciente. Mutter pone al frente de su lista a cada una que
    // entra a un espacio, así que en este orden se queda igual.
    _porUso(ventanas, ws = null) {
        const recientes = global.display.get_tab_list(Meta.TabList.NORMAL_ALL, ws);
        const lugar = win => (recientes.indexOf(win) + 1 || recientes.length + 1);
        return [...ventanas].sort((a, b) => lugar(b) - lugar(a));
    }

    _vigilar(win) {
        if (this._vigiladas.has(win))
            return;
        this._vigiladas.add(win);
        const espacio_ = () => this._pendiente(win, 'espacio');
        win.connectObject(
            'shown', () => this._salio(win),
            'workspace-changed', espacio_,
            'notify::on-all-workspaces', espacio_,
            // Una presentación o un video piden el monitor donde se ponen en pantalla completa.
            'notify::fullscreen', () => this._llevar(win),
            'notify::minimized', () => win.minimized && this._seQuita(win),
            'unmanaging', () => {
                this._seQuita(win);
                win.disconnectObject(this);
                this._vigiladas.delete(win);
                this._conocidas.delete(win);
                this._pegadas.delete(win);
                this._pendientes.delete(win);
            },
            this);
    }

    // Se cierra o se minimiza: Mutter le daría el foco a la última que se usó, aunque sea del otro monitor.
    _seQuita(win) {
        const n = this.indice(win);
        if (!win.has_focus() || n < 0)
            return;
        global.compositor.get_laters().add(Meta.LaterType.BEFORE_REDRAW, () => {
            if (this.activo && this.seVe(espacio(n)))
                this._enfocar(n, null);
            return GLib.SOURCE_REMOVE;
        });
    }

    // Una que Mutter apenas coloca la pone donde está el mouse, aunque ya se supiera de cuál era.
    _salio(win) {
        const n = this.indice(win);
        if (!this._conocidas.has(win))
            this.conocer(win);
        else if (n >= 0 && this.monitorDe(n) !== win.get_monitor())
            this._sinVuelo(win, () => this._acomodar(win, n));
    }

    // Una que acaba de salir. `n`: el que ya se le había escogido (mosaico.js).
    conocer(win, n = null) {
        if (!this.activo || this._conocidas.has(win) || !this._maneja(win))
            return;
        this._conocidas.add(win);
        // Mutter la pone donde está el mouse, y el usuario pudo llegar a otro monitor con el teclado.
        const i = this._conTeclado() && !win.get_transient_for() ? this.teclado.i : win.get_monitor();
        const suyo = this._pegadas.has(win) || this._mandadas.has(win) ? null : n;
        this._sinVuelo(win, () => this._acomodar(win, suyo ?? this.deNueva(win, i)));
    }

    // GNOME la haría volar de un monitor al otro.
    _sinVuelo(win, fn) {
        const actor = win.get_compositor_private();
        const {_skippedActors: sinVuelo} = Main.wm;
        const ya = sinVuelo.has(actor);
        sinVuelo.add(actor);
        fn();
        if (!ya)
            sinVuelo.delete(actor);
    }

    // De cuál es una nueva que sale en ese monitor: el que se ve ahí, si nadie la mandó a otro.
    deNueva(win, i) {
        if (this._pegadas.has(win))
            return this._pegadas.get(win);
        const n = win.is_on_all_workspaces() ? -1 : win.get_workspace()?.index() ?? -1;
        if (this._mandadas.has(win) && n >= 0)
            return n;
        const madre = win.get_transient_for();
        if (madre && this.indice(madre) >= 0)
            return this.indice(madre);
        if (n >= this._tramo || n >= 0 && !espacio(n).active)
            return n;
        return i === this._otro ? this._visto : i === this._primario ? n : -1;
    }

    // El mosaico se la lleva a otro lugar: de una vez es de ese espacio.
    mudar(win, n) {
        if (this.activo && n !== undefined && this._maneja(win))
            this._acomodar(win, n, false);
    }

    // Al monitor de su espacio: no es que alguien la llevara.
    mover(win, i) {
        this._nuestro(() => win.move_to_monitor(i));
    }

    // Lo pone en ese espacio, a la vista o no, y en su monitor. A la que no ha salido todavía no hay de
    // dónde moverla.
    _acomodar(win, n, mueve = true) {
        this._nuestro(() => {
            if (n === this._visto || n < 0) {
                if (this._pegadas.get(win) !== n || !win.is_on_all_workspaces()) {
                    this._pegadas.set(win, n);
                    win.stick();
                }
            } else {
                this._pegadas.delete(win);
                if (win.is_on_all_workspaces() || win.get_workspace() !== espacio(n))
                    win.change_workspace(espacio(n));
            }
            const i = this.monitorDe(n);
            if (mueve && i >= 0 && this._conocidas.has(win) && win.get_monitor() !== i)
                win.move_to_monitor(i);
        });
    }

    _nuestro(fn) {
        const antes = this._ocupado;
        this._ocupado = true;
        try {
            fn();
        } finally {
            this._ocupado = antes;
        }
    }

    // Alguien más la cambió de espacio (un guion, una regla, el menú de la ventana) o de monitor (el
    // mouse, una tecla). Se ve antes de que Mutter decida qué esconder, para que nada parpadee.
    _pendiente(win, que) {
        if (this._ocupado)
            return;
        // El espacio dice más que el monitor.
        if (this._pendientes.get(win) !== 'espacio')
            this._pendientes.set(win, que);
        this._luego ||= global.compositor.get_laters().add(Meta.LaterType.RESIZE, () => {
            this._luego = 0;
            const van = [...this._pendientes];
            this._pendientes.clear();
            for (const [w, cual] of van) {
                if (this._conocidas?.has(w))
                    this._revisar(w, cual);
                // Una regla la mandó, antes de salir, al que se ve: Mutter no la sacaría nunca.
                else if (this._pegadas && this._vigiladas.has(w) && this._maneja(w) && this.indice(w) === this._visto)
                    this._acomodar(w, this._visto);
            }
            return GLib.SOURCE_REMOVE;
        });
    }

    _llevar(win) {
        this._llevadas.set(win, GLib.get_monotonic_time() + LLEVADA);
    }

    // Si nadie la llevó a ese monitor, fue Mutter: empuja al de junto a la que ya no cabe (cambió la
    // barra, o la app no se dejó encoger). Sigue siendo de su espacio.
    empujada(win) {
        return this.activo && !win.is_fullscreen() && GLib.get_monotonic_time() >= (this._llevadas.get(win) ?? 0);
    }

    _regresar(win, n) {
        const ya = GLib.get_monotonic_time();
        const antes = this._empujones.get(win);
        const seguidas = antes && ya < antes.hasta ? antes.seguidas + 1 : 1;
        this._empujones.set(win, {seguidas, hasta: ya + FIRMES});
        this._sinVuelo(win, () => this._acomodar(win, n, seguidas <= EMPUJONES));
    }

    _revisarTodas() {
        for (const win of this._conocidas)
            this._revisar(win, 'monitor');
    }

    _revisar(win, que) {
        const i = win.get_monitor();
        if (i < 0)
            return;
        const pegada = this._pegadas.has(win);
        const fija = win.is_on_all_workspaces();
        if (que === 'espacio' && pegada !== fija) {
            // La fijó el usuario en el principal: así se queda.
            if (fija && i === this._primario)
                return;
            this._pegadas.delete(win);
            this._acomodar(win, fija ? this.deNueva(win, i) : this.indice(win));
            return;
        }
        const n = this.indice(win);
        if (n >= 0) {
            // Mutter todavía las anda repartiendo, o ya está donde va.
            if (que === 'espacio' || GLib.get_monotonic_time() < this._firmes || this.monitorDe(n) === i) {
                this._acomodar(win, n);
                return;
            }
            if (this.empujada(win)) {
                this._regresar(win, n);
                return;
            }
        } else if (que === 'espacio') {
            return;
        }
        // Llegó a otro monitor: es del que se ve ahí. Una fija en el principal sigue fija.
        const aqui = this.visto(i)?.index() ?? -1;
        if (aqui >= 0 && (pegada || !fija || i === this._otro))
            this._acomodar(win, aqui);
        else if (aqui < 0)
            this._acomodar(win, -1);
    }

    // ------------------------------------------------------- ir y mandar

    // La última que se usó de las que se pueden enfocar.
    _reciente(n) {
        return global.display.get_tab_list(Meta.TabList.NORMAL_ALL, espacio(n))
            .find(w => this.indice(w) === n && !w.minimized &&
                (!this._conocidas.has(w) || this.monitorDe(n) === w.get_monitor())) ?? null;
    }

    // Lo enseña en su monitor y le da el foco. `win`: a cuál.
    ir(n, win = null, anima = true) {
        const i = this.monitorDe(n);
        const va = win ?? this._reciente(n);
        // Antes de cambiar, para que Mutter no le dé el foco a otra mientras.
        if (n >= this._tramo && n !== this._visto)
            this._cambiar(n, va, anima);
        else if (n < this._tramo && !espacio(n).active)
            this._activar(n, va);
        this._enfocar(n, win, va);
        this.conTeclado(i);
        this.emit('cambio');
    }

    // El del principal. Sin `va` Mutter escogería la última de todas, que puede ser del otro monitor.
    _activar(n, va = null) {
        const {activate, activate_with_focus: conFoco} = this._originales;
        this._callado = !this.activo || espacios().get_active_workspace_index() >= this._tramo;
        this._nuestro(() => va ? conFoco.call(espacio(n), va, ahora()) : activate.call(espacio(n), ahora()));
        this._callado = false;
    }

    _enfocar(n, pedida, va = this._reciente(n)) {
        const {display} = global;
        const foco = display.focus_window;
        if (foco && foco === va || !pedida && foco && !this._ext.ventanas.esMia(foco) && this.indice(foco) === n)
            return;
        if (va)
            va.activate(ahora());
        else if (foco && !this._ext.ventanas.esMia(foco))
            display.unset_input_focus(ahora());
    }

    // La del espacio donde anda el usuario, o ninguna si está vacío. false: que escoja Mutter.
    enfocar() {
        const n = this.activo ? this.visto(this.actual())?.index() ?? -1 : -1;
        if (n >= 0)
            this._enfocar(n, null);
        return n >= 0;
    }

    // El del segundo monitor: entran unas y salen otras.
    _cambiar(n, va, anima) {
        const de = this._visto;
        this.emit('antes');
        const cambio = () => {
            const de_ = (k, ws) => this._porUso(this._todas().filter(win => this.indice(win) === k), ws);
            const [entran, salen] = [de_(n, espacio(n)), de_(de, espacios().get_active_workspace())];
            this._visto = n;
            entran.forEach(win => this._acomodar(win, n));
            // El foco pasa antes de esconder a la que lo tenía.
            this._enfocar(n, null, va);
            salen.forEach(win => this._acomodar(win, de));
        };
        const monitor = Main.layoutManager.monitors[this._otro];
        if (anima && monitor && Main.wm._shouldAnimate() && Main.sessionMode.hasWorkspaces)
            this._deslizador.va(monitor, de, n, cambio);
        else
            cambio();
        this._ext.ventanas.cambioEspacio();
        if (Main.overview.visible)
            Main.overview._overview.controls._workspacesDisplay._workspacesViews.forEach(v => v._updateWorkspacesView?.());
    }

    // Lleva una ventana a otro espacio. `sigue`: el usuario va con ella.
    mandar(win, n, sigue) {
        if (!this._maneja(win))
            return;
        const de = this.indice(win);
        const {_workspaceAnimation: anima} = Main.wm;
        if (n !== de) {
            const enfocada = win.has_focus();
            const juntas = [win];
            const suyas = w => w.foreach_transient(o => {
                juntas.push(o);
                return true;
            });
            suyas(win);
            if (sigue && n < this._tramo && de < this._tramo)
                anima.movingWindow = win;
            juntas.forEach(w => this._maneja(w) && this._acomodar(w, n));
            if (enfocada && !sigue && de >= 0)
                this._enfocar(de, null);
        }
        if (sigue) {
            global.display.clear_mouse_mode();
            this.ir(n, win);
        } else {
            this.emit('cambio');
        }
    }

    // El de junto en el monitor donde anda el usuario, sin salirse de los suyos.
    vecino(paso) {
        const i = this.actual();
        const [a, b] = this.rango(i);
        const n = this.visto(i)?.index() ?? -1;
        return espacio(n < 0 ? espacios().get_active_workspace_index() : Math.clamp(n + paso, a, b - 1));
    }

    // Mutter cambió de espacio por su cuenta: una app de X11 pidió su ventana, por ejemplo.
    _ajeno(de, a) {
        if (this._ocupado)
            return;
        const foco = global.display.focus_window;
        const suya = foco && !this._ext.ventanas.esMia(foco) && this.indice(foco) === a ? foco : null;
        if (a >= this._tramo) {
            this._activar(de < this._tramo ? de : 0);
            this.ir(a, suya);
        } else {
            this._enfocar(a, null);
        }
    }

    // ------------------------------------------- lo que cambia de la shell

    _cambiarShell() {
        const este = this;
        const cambios = this._cambios = new InjectionManager();
        const cambia = (clase, nombre, fn) => cambios.overrideMethod(clase.prototype, nombre, fn);
        const {activate, activate_with_focus} = Meta.Workspace.prototype;
        this._originales = {activate, activate_with_focus};
        cambia(WindowManager, 'actionMoveWorkspace', () => ws => Main.sessionMode.hasWorkspaces && este.ir(ws.index()));
        cambia(WindowManager, 'actionMoveWindow', () => (win, ws) => Main.sessionMode.hasWorkspaces && este.mandar(win, ws.index(), true));
        cambia(Meta.Workspace, 'activate', () => function () {
            este.ir(this.index());
        });
        cambia(Meta.Workspace, 'activate_with_focus', () => function (win) {
            // Alt+Tab trae al de ahora la de otro espacio y luego lo cambia.
            const n = este.indice(win);
            este.ir(n < 0 ? this.index() : n, win);
        });
        cambia(Meta.Workspace, 'get_neighbor', original => function (rumbo) {
            const vertical = espacios().layout_rows === -1;
            const paso = (vertical ? {[UP]: -1, [DOWN]: 1} : {[LEFT]: -1, [RIGHT]: 1})[rumbo];
            return this.active && paso ? este.vecino(paso) : original.call(this, rumbo);
        });
        cambia(Meta.Window, 'move_to_monitor', original => function (i) {
            if (!este._ocupado)
                este._llevar(this);
            original.call(this, i);
        });
        for (const nombre of ['change_workspace', 'change_workspace_by_index']) {
            cambia(Meta.Window, nombre, original => function (...de) {
                if (!este._conocidas.has(this))
                    este._mandadas.add(this);
                original.apply(this, de);
            });
        }
        // Los puntitos de GNOME: en el monitor que cambió, y nada más los suyos.
        cambia(WorkspaceSwitcherPopup, '_redisplayAllPopups', () => function () {
            const n = this._activeWorkspaceIndex;
            const [a, b] = este.rango(este.monitorDe(n));
            this.get_children().forEach((p, i) => {
                p.visible = i === este.monitorDe(n);
                p.redisplay(n);
                p._list.get_children().forEach((punto, k) => (k < a || k >= b) && punto.destroy());
            });
        });

        const tracker = Main.wm._workspaceAnimation._swipeTracker;
        cambios.overrideMethod(tracker, 'emit', original => (que, ...de) =>
            this._gesto(tracker, que, de) || original.call(tracker, que, ...de));

        // La vista de actividades: en el segundo monitor, las ventanas del espacio que enseña.
        cambia(SecondaryMonitorDisplay, '_updateWorkspacesView', () => function () {
            this._workspacesView?.destroy();
            this._workspacesView = new ExtraWorkspaceView(this._monitorIndex, this._overviewAdjustment);
            this.add_child(this._workspacesView);
        });
        cambia(SecondaryMonitorDisplay, '_updateThumbnailVisibility', () => function () {
            this._thumbnails.visible = false;
        });
        cambia(Workspace, '_isMyWindow', original => function (win) {
            return original.call(this, win) && (this.metaWorkspace !== null || este.indice(win) === este._visto || este.indice(win) < 0);
        });
        cambia(WorkspacesDisplay, '_switchWorkspaceBegin', original => function (tracker, i) {
            if (i !== este._primario)
                return;
            const confirmSwipe = (lejos, puntos, ...mas) => tracker.confirmSwipe(lejos, puntos.slice(0, este._tramo), ...mas);
            original.call(this, {confirmSwipe}, i);
        });
    }

    // El gesto de tres dedos en el segundo monitor. true: no le toca a GNOME.
    _gesto(tracker, que, [de, a]) {
        if (que === 'begin') {
            this._tomado = de === this._otro;
            const monitor = Main.layoutManager.monitors[de];
            if (this._tomado && monitor) {
                if (this._deslizador.viendo === null)
                    this.emit('antes');
                this._deslizador.empieza(tracker, monitor, ocupados(this._ext, de), this._visto);
            }
            return de !== this._primario;
        }
        if (!this._tomado)
            return false;
        if (que === 'update')
            this._deslizador.avanza(de);
        else if (que === 'end')
            this._deslizador.acaba(de, a, n => n !== this._visto && this.ir(n, null, false));
        return true;
    }
}
