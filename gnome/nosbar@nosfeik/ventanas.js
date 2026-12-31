import Clutter from 'gi://Clutter';
import GLib from 'gi://GLib';
import Meta from 'gi://Meta';
import Shell from 'gi://Shell';

import * as Main from 'resource:///org/gnome/shell/ui/main.js';

import {taparHastaSoltar} from './apretar.js';

// Lo que espera cada cosa, en ms.
const RESPUESTA = 700; // a que Rust cierre un popup tras un clic afuera
const COLGADO = 4000; // más, y se reinicia el proceso
const RELEVO = 4000; // el lugar de las barras, a que llegue el proceso nuevo
const TECLADO = 600; // las teclas de un atajo, a que se abra su popup
const FUNDIDO = 180; // las barras, al entrar a una pantalla completa y al salir

const ESC = Clutter.KEY_Escape;

// Lo que mientras se graba nada más se ve en la pantalla: los controles y la cámara.
const FUERA_DEL_VIDEO = ['notch_rec', 'notch_cam'];

// El ícono de la bandeja que lleva el puntero.
const enLaMano = v => v.datos.name === 'notch_carry';

// Acomoda las ventanas de nosbar. Mutter no tiene layer-shell, así que cada una es un
// toplevel que dice en su título (JSON) qué es y dónde va: 'bar' (barra), 'layer' (popups, avisos)
// o 'tip' (tooltip). Aquí se le pone el tipo, el lugar, el espacio que aparta y el teclado, y se
// saca del grupo de las ventanas a dos capas propias: así la barra sigue en el overview y los
// popups salen sobre todo lo demás.
export class Ventanas {
    constructor(ext) {
        this._ext = ext;
        this._mias = new Map();
        this._huecos = new Map();
        this._tiempos = new Map();
        // actor => si picarlo es como picar la barra: no cierra lo que tenga abierto (vista.js).
        this.propio = null;
        this._capas();
        this._ocultarDeLaShell();

        global.display.connectObject(
            'window-created', (_d, win) => this._llego(win),
            'in-fullscreen-changed', () => this._verTodas(),
            'notify::focus-window', () => this._cambioFoco(),
            'accelerator-activated', (_d, accion) => {
                if (accion === this._escape)
                    this._tecla(ESC, '', 0);
            },
            this);
        global.workspace_manager.connectObject('active-workspace-changed', () => this._fuera(), this);
        Main.layoutManager.connectObject('monitors-changed', () => this._monitores(), this);
        Main.sessionMode.connectObject('updated', () => this._sesion(), this);
        Main.overview.connectObject(
            'showing', () => {
                this._fuera();
                this._verTodas();
            },
            'hiding', () => this._verTodas(),
            'hidden', () => {
                this._verTodas();
                if (!this._esperando)
                    this._soltarTeclas();
            },
            this);
        ext.puente.connectObject(
            'arranco', () => ext.puente.comando('bar', 'default', 'left'),
            'murio', () => this._murio(),
            'rendido', () => {
                this._quitarTiempo('relevo');
                this._sinRelevo();
            },
            'abre', () => {
                this._adelantarTeclado();
                for (const v of this._mias.values())
                    v.picado = false;
            },
            this);
        ext.puente.atender('monitor', () => this.conector());
        // Nada de la shell enfrente: ni su bienvenida ni quien pida una contraseña.
        ext.puente.atender('libre', () => !Main.layoutManager._startingUp && Main.modalCount <= (Main.overview.visible ? 1 : 0));
        this._monitores();
        this._en('relevo', RELEVO, () => this._sinRelevo());
    }

    destroy() {
        this._ext.puente.dejar('monitor');
        this._ext.puente.dejar('libre');
        this._ext.puente.disconnectObject(this);
        Main.overview.disconnectObject(this);
        Main.sessionMode.disconnectObject(this);
        Main.layoutManager.disconnectObject(this);
        global.workspace_manager.disconnectObject(this);
        global.display.disconnectObject(this);
        for (const id of this._tiempos.values())
            GLib.source_remove(id);
        this._tiempos.clear();
        if (this._luego)
            global.compositor.get_laters().remove(this._luego);
        this._soltarTeclas();
        this._cazar(false);
        this._atajoEscape(false);
        // Las ventanas son de Mutter: regresan a su grupo, sin verse, y se van con el proceso.
        for (const [win, v] of this._mias) {
            win.disconnectObject(this);
            v.caja?.destroy();
        }
        this._mias.clear();
        for (const clave of [...this._huecos.keys()])
            this._quitarHueco(clave);
        delete global.get_window_actors;
        delete global.display.get_tab_list;
        this._cazador.destroy();
        this._barras.destroy();
        this._popups.destroy();
        // Al cerrar sesión no: GNOME ya soltó la suya, y la barrera del puntero se volvería a poner.
        if (!this._ext.acabando)
            this._panel();
    }

    // Las ventanas propias abiertas: [Meta.Window, {name, role, out, x, y, w, h, kbd, ...}].
    get mias() {
        return [...this._mias].map(([win, v]) => [win, v.datos]);
    }

    // Donde están: la de las barras y la de los popups.
    get capas() {
        return [this._barras, this._popups];
    }

    esMia(win) {
        return this._mias.has(win);
    }

    // La ventana que tenía el teclado antes de abrir un popup (para pegar en ella).
    get anterior() {
        return this._antes ?? null;
    }

    // ---------------------------------------------------------------- capas

    _capas() {
        const ui = Main.uiGroup;
        // Sin tamaño: si midieran lo que sus hijos taparían los clics de toda la pantalla. Y
        // reactive, porque si no, no ven los eventos de sus hijos.
        const capa = name => new Clutter.Actor({name, reactive: true, width: 0, height: 0});
        // Debajo del escudo del bloqueo y de los menús de la shell, encima del overview.
        this._barras = capa('nosbar-barras');
        ui.insert_child_above(this._barras, Main.layoutManager.overviewGroup);
        // Los diálogos del sistema (contraseñas) quedan arriba.
        this._popups = capa('nosbar-popups');
        ui.insert_child_above(this._popups, global.top_window_group);
        // Con un popup abierto las ventanas no reciben clics, pero el dock y las barras sí.
        this._cazador = new Clutter.Actor({name: 'nosbar-cazador', reactive: true, visible: false});
        this._cazador.add_constraint(new Clutter.BindConstraint({source: ui, coordinate: Clutter.BindCoordinate.ALL}));
        ui.insert_child_above(this._cazador, global.window_group);
        // Mientras GNOME tiene la entrada (el overview, el cambio de espacio) Mutter no le manda
        // nada a las ventanas: a éstas se lo pasamos nosotros.
        for (const c of [this._barras, this._popups])
            c.connect('captured-event', (_a, ev) => this._reenviar(ev));
        this._sesion();
    }

    // Para la shell y las demás extensiones no existen: ni en el selector de ventanas de la
    // captura, ni clonadas en el cambio de espacio, ni para el dock que se esconde solo, ni en
    // Ctrl+Alt+Tab.
    _ocultarDeLaShell() {
        const {display} = global;
        const todas = global.get_window_actors.bind(global);
        const lista = display.get_tab_list.bind(display);
        global.get_window_actors = () => todas().filter(a => !this._mias.has(a.meta_window));
        display.get_tab_list = (...de) => lista(...de).filter(win => !this._mias.has(win));
    }

    _meter(win, v) {
        const actor = win.get_compositor_private();
        if (v.caja || !actor)
            return;
        v.caja = new Clutter.Actor();
        this._delVideo(v);
        // Al cerrar la sesión el shell destruye las capas antes de que Mutter suelte las ventanas. Si
        // se lleva también el actor, Mutter truena al soltarla: se le regresa a su grupo.
        v.caja.connect('destroy', caja => {
            v.caja = null;
            const suyo = caja.get_first_child();
            if (suyo) {
                caja.remove_child(suyo);
                suyo.hide();
                global.window_group.add_child(suyo);
            }
        });
        const capa = v.datos.role === 'bar' ? this._barras : this._popups;
        capa.add_child(v.caja);
        // Lo que lleva el puntero va encima del popup que se abre mientras tanto.
        for (const o of this._mias.values()) {
            if (enLaMano(o) && o.caja?.get_parent() === capa)
                capa.set_child_above_sibling(o.caja, null);
        }
        actor.get_parent()?.remove_child(actor);
        v.caja.add_child(actor);
        this._ver(v);
    }

    // Mientras se graba, los controles de la grabadora, la ventanita de la cámara y los tooltips se
    // ven en la pantalla y no en el video. `efecto` hace uno (modulos/grabadora.js); sin él, como siempre.
    sinVideo(efecto) {
        this._efecto = efecto;
        for (const v of this._mias.values())
            this._delVideo(v);
    }

    _delVideo({caja, datos}) {
        caja?.remove_effect_by_name('nosbar-sin-video');
        if (this._efecto && (FUERA_DEL_VIDEO.includes(datos.name) || datos.role === 'tip'))
            caja?.add_effect_with_name('nosbar-sin-video', this._efecto());
    }

    _ver(v) {
        const {caja} = v;
        if (!caja)
            return;
        const i = this.monitor(v.datos.out)?.index ?? -1;
        const hay = i >= 0 && !v.colgada;
        const llena = hay && v.datos.role === 'bar' && !Main.overview.visibleTarget &&
            global.display.get_monitor_in_fullscreen(i);
        const cambio = v.llena === !llena;
        v.llena = llena;
        if (hay && cambio) {
            if (!caja.visible)
                caja.opacity = 0;
            caja.show();
            caja.ease({
                opacity: llena ? 0 : 255,
                duration: FUNDIDO,
                mode: Clutter.AnimationMode.EASE_OUT_QUAD,
                onComplete: () => (caja.visible = !llena),
            });
        } else if (!hay || !caja.get_transition('opacity')) {
            caja.remove_all_transitions();
            caja.opacity = 255;
            caja.visible = hay && !llena;
        }
    }

    _verTodas() {
        for (const v of this._mias.values())
            this._ver(v);
    }

    // Con la pantalla bloqueada no se ve ni se toca nada, pero el proceso sigue: cierra lo que
    // tenga abierto y no abre nada más, para no quitarle el teclado al candado.
    _sesion() {
        const libre = Main.sessionMode.hasWindows;
        this._ext.puente.publicar('bloqueada', Main.sessionMode.isLocked);
        this._barras.visible = this._popups.visible = libre;
        if (!libre)
            this._soltarTeclas();
        this._cazar();
        this._panel();
    }

    // ------------------------------------------------------------- ventanas

    _llego(win) {
        const {cliente} = this._ext.puente;
        if (!cliente || win.get_client_type() !== Meta.WindowClientType.WAYLAND || !cliente.owns_window(win))
            return;
        // Aquí todavía no tiene título: llega justo después, antes de que se vea. Si no es JSON
        // es una ventana normal (el editor) y se queda como cualquier otra.
        win.connectObject(
            'notify::title', () => this._cambio(win),
            'notify::is-alive', () => {
                if (!win.is_alive)
                    this._ext.puente.matar();
            },
            // Dónde va, antes de que exista del todo: move_frame todavía no se puede.
            'configure', (_w, config) => {
                const v = this._mias.get(win);
                const m = v && this.monitor(v.datos.out);
                if (m && !v.visto)
                    config.set_position(m.x + v.datos.x, m.y + v.datos.y);
            },
            'shown', () => this._seVe(win),
            // Mutter las recorre cuando cambian los monitores o la escala.
            'position-changed', () => {
                const v = this._mias.get(win);
                if (v && !this._acomodando)
                    this._acomodar(win, v);
            },
            'unmanaging', () => this._seFue(win),
            this);
        this._cambio(win);
    }

    _leer(win) {
        try {
            const d = JSON.parse(win.get_title() ?? '');
            return d && typeof d === 'object' && d.role ? d : null;
        } catch {
            return null;
        }
    }

    _cambio(win) {
        const datos = this._leer(win);
        if (!datos)
            return;
        let v = this._mias.get(win);
        const antes = v?.datos;
        // Se había escondido por no contestar, y ya contestó.
        const volvio = v?.colgada;
        if (v) {
            v.datos = datos;
            v.colgada = false;
            // Ya contestó: si se vuelve a abrir es porque lo pidieron otra vez.
            v.picado &&= datos.caza;
        } else {
            // Antes de que se vea: así GNOME no la anima ni la centra.
            v = {datos, caja: null, visto: false, colgada: false, picado: false};
            this._mias.set(win, v);
            win.set_type(Meta.WindowType.DOCK);
            win.hide_from_window_list();
            win.stick();
        }
        this._meter(win, v);
        this._acomodar(win, v);
        if (v.visto && datos.kbd !== antes.kbd) {
            if (datos.kbd)
                this._enfocar(win);
            else
                this._devolver();
        }
        if (v.visto && (datos.caza !== antes.caza || volvio))
            this._cazar();
    }

    _seVe(win) {
        const v = this._mias.get(win);
        if (!v || v.visto)
            return;
        v.visto = true;
        this._meter(win, v);
        this._acomodar(win, v);
        if (v.datos.role === 'bar')
            this._panel();
        if (v.datos.kbd)
            this._enfocar(win);
        if (v.datos.caza || enLaMano(v))
            this._cazar();
    }

    _seFue(win) {
        win.disconnectObject(this);
        const v = this._mias.get(win);
        if (!v)
            return;
        this._mias.delete(win);
        // Mutter destruye su actor en cuanto acaba de soltarla.
        win.connect('unmanaged', () => {
            v.caja?.destroy();
        });
        if (v.datos.role === 'bar')
            this._soltarHueco(v.datos);
        if (v.datos.kbd)
            this._devolver();
        if (v.datos.caza || enLaMano(v))
            this._cazar();
    }

    // El monitor por su conector (eDP-1, HDMI-1...). null si ya no está.
    monitor(salida) {
        const {monitors, primaryMonitor} = Main.layoutManager;
        if (!salida)
            return primaryMonitor;
        return monitors[global.backend.get_monitor_manager().get_monitor_for_connector(salida)] ?? null;
    }

    // El conector de un monitor: donde anda el usuario si no se dice cuál.
    conector(i = this._ext.reparto.actual()) {
        const logico = global.backend.get_monitor_manager().get_logical_monitors().find(m => m.get_number() === i);
        return logico?.get_monitors()[0]?.get_connector() ?? null;
    }

    _monitores() {
        const primario = this.conector(Main.layoutManager.primaryIndex);
        if (primario && primario !== this._primario) {
            this._primario = primario;
            this._ext.puente.publicar('primario', primario);
        }
        for (const [win, v] of this._mias)
            this._acomodar(win, v);
        this._panel();
    }

    _acomodar(win, v) {
        this._ver(v);
        const m = this.monitor(v.datos.out);
        if (!m) {
            // Se desconectó: Rust la cierra o la cambia de lugar.
            if (v.datos.role === 'bar')
                this._quitarHueco(this._clave(v.datos));
            return;
        }
        const {x, y} = v.datos;
        const r = win.get_frame_rect();
        // Antes de que se vea Mutter todavía no la puede mover.
        if (v.visto && (r.x !== m.x + x || r.y !== m.y + y)) {
            this._acomodando = true;
            win.move_frame(true, m.x + x, m.y + y);
            this._acomodando = false;
        }
        // El notch chico va encima, sin apartar nada.
        if (v.datos.role === 'bar' && v.datos.zone)
            this._apartar(v.datos, m);
    }

    // ------------------------------------------------ espacio de las barras

    _clave({name, out}) {
        return `${name}@${out}`;
    }

    // El espacio que apartan las barras: un actor invisible pegado a la orilla.
    _apartar(datos, m) {
        const {edge, zone, x, y, w, h} = datos;
        const clave = this._clave(datos);
        let hueco = this._huecos.get(clave);
        if (!hueco) {
            // Una por monitor: la que va de salida no le quita el lugar a la que llegó después.
            const lados = ['bar_left', 'bar_right', 'bar_top', 'bar_bottom', 'notch_bar'];
            const barras = [...this._mias.values()].filter(v => !v.colgada && v.datos.zone &&
                v.datos.out === datos.out && lados.includes(v.datos.name));
            if (lados.includes(datos.name) && barras.length && barras.at(-1).datos !== datos)
                return;
            hueco = new Clutter.Actor({name: 'nosbar-hueco', opacity: 0});
            // Si cambia con algo en pantalla completa se aplica al salir: Mutter, si no, regresa las
            // maximizadas a su lugar nuevo con el tamaño de antes.
            Main.layoutManager.addChrome(hueco, {affectsStruts: true, trackFullscreen: true});
            this._huecos.set(clave, hueco);
            // Cambió de lado: el lugar de la de antes se suelta en el mismo paso, y las ventanas
            // maximizadas se acomodan una vez y no dos.
            if (lados.includes(datos.name))
                lados.filter(l => l !== datos.name).forEach(name => this._quitarHueco(this._clave({name, out: datos.out})));
        }
        const caja = {
            left: [m.x, m.y + y, zone, h],
            right: [m.x + m.width - zone, m.y + y, zone, h],
            top: [m.x + x, m.y, w, zone],
            bottom: [m.x + x, m.y + m.height - zone, w, zone],
        }[edge];
        hueco.set_position(caja[0], caja[1]);
        hueco.set_size(caja[2], caja[3]);
    }

    _quitarHueco(clave) {
        const hueco = this._huecos.get(clave);
        if (!hueco)
            return;
        this._huecos.delete(clave);
        Main.layoutManager.removeChrome(hueco);
        hueco.destroy();
    }

    // Una barra se fue. Si se cayó el proceso su espacio espera al relevo, para que las ventanas
    // maximizadas no brinquen dos veces.
    _soltarHueco(datos) {
        this._en(`hueco ${this._clave(datos)}`, 200, () => {
            if (this._ext.puente.vivo && !this._hayBarra(datos)) {
                this._quitarHueco(this._clave(datos));
                // La que queda pudo haber regresado mientras ésta llegaba.
                for (const [win, v] of this._mias) {
                    if (v.datos.role === 'bar' && v.datos.out === datos.out && !v.colgada)
                        this._acomodar(win, v);
                }
            }
            this._panel();
        });
    }

    _hayBarra({name, out}) {
        return [...this._mias.values()].some(({datos, colgada}) => !colgada && datos.name === name && datos.out === out);
    }

    _murio() {
        // Mutter puede tardar en soltarlas: de una vez ya no se ven.
        for (const [win, v] of this._mias) {
            v.colgada = true;
            this._ver(v);
            win.disconnectObject(this);
            win.connectObject('unmanaging', () => this._seFue(win), this);
            v.datos.kbd = v.datos.caza = false;
        }
        this._soltarTeclas();
        this._devolver();
        this._cazar();
        this._en('relevo', RELEVO, () => this._sinRelevo());
    }

    // No llegó el proceso nuevo (o ya no se va a intentar): todo queda como en un GNOME sin
    // barra, y se vuelve a esconder en cuanto haya una.
    _sinRelevo() {
        for (const clave of [...this._huecos.keys()]) {
            const [name, out] = clave.split('@');
            if (!this._hayBarra({name, out}))
                this._quitarHueco(clave);
        }
        this._panel();
    }

    // La barra de GNOME se esconde mientras haya una propia o venga en camino, y sale con la
    // pantalla bloqueada.
    _panel() {
        const propia = Main.sessionMode.hasWindows && (this._huecos.size > 0 || this._tiempos.has('relevo'));
        if (propia === !!this._escondido)
            return;
        this._escondido = propia;
        const caja = Main.layoutManager.panelBox;
        Main.layoutManager.untrackChrome(caja);
        if (propia) {
            caja.hide();
            // Su barrera del puntero (orilla derecha del monitor principal) se quedaría ahí, y
            // donde no toca al cambiar los monitores: no deja pasar por arriba al de junto.
            Main.layoutManager._destroyPanelBarrier?.();
        } else {
            caja.show();
            Main.layoutManager._updatePanelBarrier?.();
            Main.layoutManager.trackChrome(caja, {affectsStruts: true, trackFullscreen: true});
        }
    }

    // -------------------------------------------------------------- teclado

    // Mientras un popup tenga el teclado o los clics, el proceso tiene que contestar.
    _vigilar() {
        this._ext.puente.vigilar('popup',
            [...this._mias.values()].some(v => v.visto && !v.colgada && (v.datos.kbd || v.datos.caza)));
    }


    // Da el teclado a un popup y recuerda quién lo tenía.
    _enfocar(win) {
        this._vigilar();
        if (!Main.sessionMode.hasWindows)
            return;
        const antes = global.display.focus_window;
        if (antes && !this._mias.has(antes)) {
            this._antes?.disconnectObject(this._popups);
            this._antes = antes;
            antes.connectObject('unmanaging', () => (this._antes = null), this._popups);
        }
        this._mover(() => win.focus(global.display.get_current_time_roundtrip()));
        this._entregarTeclas();
        Main.overview.hide();
    }

    // Lo regresa a la ventana que lo tenía, o a la que toque si ya no está o quedó en otro
    // espacio. Hasta el siguiente cuadro: en un cambio de popup el otro ya viene en camino y la
    // aplicación no debe enterarse.
    _devolver() {
        this._vigilar();
        if (this._luego)
            return;
        this._luego = global.compositor.get_laters().add(Meta.LaterType.BEFORE_REDRAW, () => {
            this._luego = 0;
            if ([...this._mias.values()].some(v => v.datos.kbd && !v.colgada))
                return GLib.SOURCE_REMOVE;
            const antes = this._antes;
            this._antes = null;
            antes?.disconnectObject(this._popups);
            const actual = global.display.focus_window;
            if (actual && !this._mias.has(actual))
                return GLib.SOURCE_REMOVE;
            const ahora = global.display.get_current_time_roundtrip();
            this._mover(() => {
                if (antes?.showing_on_its_workspace() &&
                    antes.located_on_workspace(global.workspace_manager.get_active_workspace()))
                    antes.focus(ahora);
                else if (!this._ext.reparto.enfocar())
                    global.display.focus_default_window(ahora);
            });
            return GLib.SOURCE_REMOVE;
        });
    }

    _mover(fn) {
        this._moviendo = true;
        fn();
        this._moviendo = false;
    }

    // El usuario se fue a otra ventana (Alt+Tab, el dock, una que se abrió). Al irse el overview
    // el foco regresa solo.
    _cambioFoco() {
        const win = global.display.focus_window;
        if (!this._moviendo && win && !this._mias.has(win) && !Main.overview.visible)
            this._fuera();
    }

    _tecla(sym, txt, mods) {
        this._ext.puente.avisar('ventana', {que: 'tecla', sym, txt, mods});
    }

    // Entre el atajo y el popup pasan unos milisegundos: lo que se teclee ahí es para él y no para
    // la ventana de antes. En el overview, hasta que acabe de irse.
    _adelantarTeclado() {
        if (this._teclas || !this._ext.puente.vivo || !Main.sessionMode.hasWindows ||
            Main.modalCount > (Main.overview.visible ? 1 : 0) || [...this._mias.values()].some(v => v.datos.kbd))
            return;
        const lector = new Clutter.Actor({reactive: true});
        Main.uiGroup.add_child(lector);
        lector.connect('captured-event', (_a, ev) => {
            // Saliendo del overview el popup ya está abierto: que se pueda picar.
            if (ev.type() !== Clutter.EventType.KEY_PRESS)
                return this._reenviar(ev);
            const sym = ev.get_key_symbol();
            const tecla = [sym, ev.get_key_unicode() ?? '', ev.get_state() & 0xff];
            if (this._esperando)
                this._teclas.push(tecla);
            else
                this._tecla(...tecla);
            return Clutter.EVENT_STOP;
        });
        this._teclas = [];
        this._esperando = true;
        this._lector = lector;
        this._modal = Main.pushModal(lector, {actionMode: Main.actionMode});
        this._en('teclado', TECLADO, () => this._esperando && this._soltarTeclas());
    }

    _entregarTeclas() {
        if (!this._teclas)
            return;
        this._esperando = false;
        for (const t of this._teclas.splice(0))
            this._tecla(...t);
        if (!Main.overview.visible)
            this._soltarTeclas();
    }

    _soltarTeclas() {
        this._teclas = null;
        this._esperando = false;
        if (this._modal) {
            Main.popModal(this._modal);
            this._modal = null;
            // popModal() se lo regresa al actor que lo tenía (el overview, aunque ya no esté) y
            // las teclas no llegarían a la ventana con el foco.
            if (!Main.modalCount && global.display.focus_window)
                global.stage.set_key_focus(null);
        }
        this._lector?.destroy();
        this._lector = null;
    }

    // --------------------------------------------------- los clics de afuera

    // Vigila los clics mientras haya un popup que se cierre con ellos.
    _cazar(puede = true) {
        this._vigilar();
        const libre = Main.sessionMode.hasWindows;
        const abiertos = puede && libre ? [...this._mias.values()].filter(v => v.visto && v.datos.caza && !v.colgada) : [];
        this._cazador.visible = abiertos.length > 0;
        if (abiertos.length && !this._ojo) {
            this._ojo = global.stage.connect('captured-event', (_s, ev) => {
                const tipo = ev.type();
                if (tipo === Clutter.EventType.BUTTON_PRESS || tipo === Clutter.EventType.TOUCH_BEGIN) {
                    const actor = global.stage.get_event_actor(ev);
                    if (!actor || !this._barras.contains(actor) && !this._popups.contains(actor) && !this.propio?.(actor))
                        this._fuera();
                    if (actor === this._cazador)
                        taparHastaSoltar();
                }
                return Clutter.EVENT_PROPAGATE;
            });
            Main.overview.hide();
        } else if (!abiertos.length && this._ojo) {
            global.stage.disconnect(this._ojo);
            this._ojo = 0;
        }
        // Uno sin el teclado deja escribir en la aplicación, pero Escape lo cierra. También suelta
        // lo que lleva el puntero.
        const lleva = puede && libre && [...this._mias.values()].some(v => v.visto && enLaMano(v));
        this._atajoEscape((lleva || abiertos.length > 0) && !abiertos.some(v => v.datos.kbd));
        // Se pidió con la pantalla bloqueada: no espera ahí escondido.
        if (puede && !libre)
            this._fuera();
    }

    _atajoEscape(poner) {
        if (poner && !this._escape) {
            this._escape = global.display.grab_accelerator('Escape', Meta.KeyBindingFlags.NONE);
            if (this._escape)
                Main.wm.allowKeybinding(Meta.external_binding_name_for_action(this._escape), Shell.ActionMode.ALL);
        } else if (!poner && this._escape) {
            global.display.ungrab_accelerator(this._escape);
            this._escape = 0;
        }
    }

    // El otro monitor cambió de espacio (reparto.js): como el de Mutter, cierra lo que haya abierto.
    cambioEspacio() {
        this._fuera();
    }

    _abiertos() {
        return [...this._mias].filter(([, v]) => v.visto && v.datos.caza);
    }

    // Le avisa a Rust que cierre el popup. Si no contesta se esconde aquí, para que la pantalla
    // nunca se quede sin poder picarse, y si sigue así se reinicia.
    _fuera() {
        const quienes = this._abiertos();
        if (!quienes.length)
            return;
        this._ext.puente.avisar('ventana', {que: 'fuera'});
        for (const [, v] of quienes)
            v.picado = true;
        const siguen = () => quienes.filter(([win, v]) => this._mias.get(win) === v && v.picado);
        if (this._tiempos.has('colgado'))
            return;
        this._en('colgado', RESPUESTA, () => {
            if (!siguen().length)
                return;
            for (const [, v] of siguen()) {
                v.colgada = true;
                this._ver(v);
            }
            this._cazar();
            this._devolver();
            this._en('colgado', COLGADO, () => {
                if (siguen().length)
                    this._ext.puente.matar();
            });
        });
    }

    // ------------------------------------------------- dentro del overview

    _reenviar(ev) {
        if (ev.type() === Clutter.EventType.BUTTON_PRESS)
            this._ext.puente.pregunta();
        const actor = global.stage.get_event_actor(ev);
        const v = [...this._mias.values()].find(({caja}) => caja && actor && caja.contains(actor));
        // Sin un grab de GNOME Mutter ya se los manda.
        const m = v && global.stage.get_grab_actor() && this.monitor(v.datos.out);
        // Al salir el actor ya es el de afuera.
        if (this._dentro && this._dentro !== v) {
            const {name, out} = this._dentro.datos;
            this._ext.puente.avisar('ventana', {que: 'sale', name, out});
            this._dentro = null;
        }
        if (!m) {
            // Se quedó adentro al acabar el grab: de aquí en adelante la saca Mutter. Un «sale»
            // nuestro después la dejaría sorda con el puntero encima.
            this._dentro = null;
            return Clutter.EVENT_PROPAGATE;
        }
        const [x, y] = ev.get_coords();
        const {name, out} = v.datos;
        const di = (que, mas) => {
            this._dentro = v;
            this._ext.puente.avisar('ventana', {que, name, out, x: x - m.x, y: y - m.y, ...mas});
        };
        switch (ev.type()) {
        case Clutter.EventType.MOTION:
            di('mueve');
            return Clutter.EVENT_PROPAGATE;
        case Clutter.EventType.BUTTON_PRESS:
        case Clutter.EventType.BUTTON_RELEASE:
            di('boton', {boton: ev.get_button(), abajo: ev.type() === Clutter.EventType.BUTTON_PRESS});
            return Clutter.EVENT_STOP;
        case Clutter.EventType.SCROLL: {
            const {UP, DOWN, SMOOTH} = Clutter.ScrollDirection;
            let pasos = {[UP]: -1, [DOWN]: 1}[ev.get_scroll_direction()] ?? 0;
            // El touchpad manda pedacitos. La rueda también, además de los suyos.
            if (ev.get_scroll_direction() === SMOOTH && !ev.is_pointer_emulated()) {
                this._rueda = (this._rueda ?? 0) + ev.get_scroll_delta()[1];
                pasos = Math.trunc(this._rueda);
                this._rueda -= pasos;
            }
            if (pasos)
                di('rueda', {pasos});
            return Clutter.EVENT_STOP;
        }
        }
        return Clutter.EVENT_PROPAGATE;
    }

    // Uno por nombre: el nuevo reemplaza al anterior.
    _en(nombre, ms, fn) {
        this._quitarTiempo(nombre);
        this._tiempos.set(nombre, GLib.timeout_add(GLib.PRIORITY_DEFAULT, ms, () => {
            this._tiempos.delete(nombre);
            fn();
            return GLib.SOURCE_REMOVE;
        }));
    }

    _quitarTiempo(nombre) {
        const id = this._tiempos.get(nombre);
        if (id)
            GLib.source_remove(id);
        this._tiempos.delete(nombre);
    }
}
