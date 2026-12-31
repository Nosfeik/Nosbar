import Clutter from 'gi://Clutter';
import Cogl from 'gi://Cogl';
import GLib from 'gi://GLib';
import GObject from 'gi://GObject';
import Meta from 'gi://Meta';
import Shell from 'gi://Shell';
import St from 'gi://St';

import * as Background from 'resource:///org/gnome/shell/ui/background.js';
import * as Main from 'resource:///org/gnome/shell/ui/main.js';

import {alApretar, taparHastaSoltar} from '../apretar.js';
import {cuenta, ocupados} from './espacios.js';

const TECLA = 'espacios';
const MODOS = Shell.ActionMode.NORMAL | Shell.ActionMode.OVERVIEW;
const {ModifierType: Mod} = Clutter;
// Shift no cuenta: nada más dice para dónde.
const MODIFICADORES = Mod.CONTROL_MASK | Mod.MOD1_MASK | Mod.SUPER_MASK | Mod.MOD4_MASK;

// Lo que mide cada vista, como parte del ancho del monitor, y cuántas caben en una fila.
const ANCHO = 0.17;
const FILA = 5;
const JUNTO = 12;
const RADIO = 14;
const ICONO = 20;
const ICONOS = 5;
const TARDA = 180;
// Si Super se suelta antes de esto (µs), sin haber escogido otro, se queda abierto.
const TOQUE = 250000;

const {EASE_OUT_CUBIC} = Clutter.AnimationMode;

// Una ventana maximizada llega a las esquinas, y St no recorta en redondo.
// Clutter pinta en un cuadro con 2 px de más antes y 1 después.
const Redondo = GObject.registerClass(
class NosbarRedondo extends Clutter.ShaderEffect {
    constructor(ancho, alto, radio) {
        super();
        this.set_uniform_float('lado', 2, [ancho, alto]);
        this.set_uniform_float('radio', 1, [radio]);
    }

    vfunc_get_static_snippet() {
        return Cogl.Snippet.new(Cogl.SnippetHook.FRAGMENT, 'uniform vec2 lado; uniform float radio;\n', `
            vec2 p = cogl_tex_coord_in[0].xy * (lado + 3.0) - 2.0;
            p = max(abs(p - 0.5 * lado) - 0.5 * lado + radio, 0.0);
            cogl_color_out *= clamp(radio + 0.5 - length(p), 0.0, 1.0);`);
    }
});

// Un espacio en chico: el fondo y sus ventanas vivas, que las pinta el compositor sin copiarlas.
const Vista = GObject.registerClass(
class NosbarVista extends St.Button {
    constructor(ext, espacio, monitor, ancho) {
        const escala = ancho / monitor.width;
        const alto = Math.round(monitor.height * escala);
        super({style_class: 'nosbar-vista', can_focus: false, accessible_name: `${espacio.index() + 1}`});
        this.espacio = espacio;

        const caja = new St.BoxLayout({orientation: Clutter.Orientation.VERTICAL});
        this.set_child(caja);
        const pantalla = new St.Widget({
            width: ancho, height: alto, clip_to_allocation: true,
            layout_manager: new Clutter.FixedLayout(),
        });
        caja.add_child(pantalla);

        const fondo = new Meta.BackgroundGroup();
        fondo.set_scale(escala, escala);
        pantalla.add_child(fondo);
        this._fondo = new Background.BackgroundManager({
            container: fondo, monitorIndex: monitor.index, controlPosition: false,
        });
        pantalla.add_effect(new Redondo(ancho, alto, RADIO * St.ThemeContext.get_for_stage(global.stage).scale_factor));

        const ventanas = new Clutter.Actor({scale_x: escala, scale_y: escala});
        pantalla.add_child(ventanas);
        const apps = new Set();
        const tracker = Shell.WindowTracker.get_default();
        for (const actor of global.get_window_actors()) {
            const win = actor.meta_window;
            if (ext.reparto.indice(win) !== espacio.index())
                continue;
            if (win.showing_on_its_workspace() && win.get_monitor() === monitor.index) {
                const clon = new Clutter.Clone({source: actor, x: actor.x - monitor.x, y: actor.y - monitor.y});
                actor.connectObject('destroy', () => clon.destroy(), this);
                ventanas.add_child(clon);
            }
            if (cuenta(ext, win))
                apps.add(tracker.get_window_app(win));
        }

        const pie = new St.BoxLayout({style_class: 'nosbar-vista-pie', x_align: Clutter.ActorAlign.CENTER, x_expand: true});
        caja.add_child(pie);
        // Como en la barra: el fantasma está en el de ahora.
        const actual = ext.reparto.seVe(espacio);
        pie.add_child(new St.Label({
            text: actual ? '\u{e62a}' : `${espacio.index() + 1}`, y_align: Clutter.ActorAlign.CENTER,
            style_class: actual ? 'nosbar-vista-fantasma' : null,
        }));
        for (const app of [...apps].filter(a => a).slice(0, ICONOS))
            pie.add_child(app.create_icon_texture(ICONO));

        this.connect('destroy', () => this._fondo.destroy());
    }
});

// La ventanita con todos, encima de lo que haya.
const Panel = GObject.registerClass({
    Signals: {'listo': {}},
}, class NosbarCambiador extends St.Widget {
    constructor(ext, atras, mascara) {
        super({name: 'nosbar-cambiador', reactive: true, layout_manager: new Clutter.FixedLayout()});
        this._mascara = mascara;
        this._hora = GLib.get_monotonic_time();
        this.add_constraint(new Clutter.BindConstraint({source: global.stage, coordinate: Clutter.BindCoordinate.ALL}));
        // Ya puesto: si no, St no sabe cuánto mide cada cosa.
        Main.uiGroup.add_child(this);

        // Con espacios en cada monitor, los de donde anda el usuario. En un tercero no hay.
        const {reparto} = ext;
        this._repartidos = reparto.activo;
        const {monitors, primaryIndex} = Main.layoutManager;
        const aqui = reparto.actual();
        const monitor = monitors[reparto.activo && !reparto.visto(aqui) ? primaryIndex : aqui];
        const {scaleFactor} = St.ThemeContext.get_for_stage(global.stage);
        const lista = ocupados(ext, reparto.activo ? monitor.index : undefined).map(i => global.workspace_manager.get_workspace_by_index(i));
        const ancho = Math.round(monitor.width * ANCHO);
        this._caja = new St.Widget({
            style_class: 'nosbar-cambiador', reactive: true, layout_manager: new Clutter.BinLayout(),
        });
        this.add_child(this._caja);
        // Debajo de las vistas: así se desliza de una a otra sin tapar nada.
        const dentro = new Clutter.Actor({layout_manager: new Clutter.FixedLayout()});
        this._caja.add_child(dentro);
        this._marco = new St.Widget({style_class: 'nosbar-vista-marco'});
        dentro.add_child(this._marco);

        this._vistas = lista.map((ws, n) => {
            const v = new Vista(ext, ws, monitor, ancho);
            dentro.add_child(v);
            alApretar(v);
            v.connect('clicked', () => this._ir(n));
            v.connect('notify::hover', () => v.hover && this._movido && this.escoger(n));
            return v;
        });
        const [, w] = this._vistas[0].get_preferred_width(-1);
        const [, h] = this._vistas[0].get_preferred_height(w);
        const paso = JUNTO * scaleFactor;
        const porFila = lista.length > FILA ? Math.ceil(lista.length / 2) : lista.length;
        this._porFila = porFila;
        // La segunda fila, si le falta uno, va al centro.
        const falta = (porFila - lista.length % porFila) % porFila;
        this._vistas.forEach((v, n) => {
            const fila = Math.floor(n / porFila);
            v.set_position((n % porFila + (fila ? falta / 2 : 0)) * (w + paso), fila * (h + paso));
            v.set_size(w, h);
        });
        this._marco.set_size(w, h);

        const [, cw] = this._caja.get_preferred_width(-1);
        const [, ch] = this._caja.get_preferred_height(cw);
        this._caja.set_position(
            Math.round(monitor.x + (monitor.width - cw) / 2), Math.round(monitor.y + (monitor.height - ch) / 2));
        this._caja.set_pivot_point(0.5, 0.5);

        const actual = lista.findIndex(ws => reparto.seVe(ws));
        this._n = actual;
        this.escoger(actual + (atras ? -1 : 1), false);

        const teclas = new Clutter.KeyController();
        teclas.connect('key-press', () => {
            this._tecla(teclas.get_key()[1], teclas.get_state()[1]);
            return Clutter.EVENT_STOP;
        });
        teclas.connect('modifier-change', () => {
            this._solto(teclas.get_state()[1]);
            return Clutter.EVENT_STOP;
        });
        this.add_action(teclas);
        this.connect('captured-event', (_a, e) => this._evento(e));
    }

    abrir() {
        // Sin atajos: el Tab que sigue tiene que llegar aquí.
        this._grab = Main.pushModal(this);
        this._caja.set({opacity: 0, scale_x: 0.96, scale_y: 0.96});
        this._caja.ease({opacity: 255, scale_x: 1, scale_y: 1, duration: TARDA, mode: EASE_OUT_CUBIC});
        // Se pudo soltar Super antes de tener el teclado.
        this._solto(global.get_pointer()[2]);
    }

    escoger(n, animado = true) {
        const total = this._vistas.length;
        this._n = (n + total) % total;
        const v = this._vistas[this._n];
        this._vistas.forEach(o => (o === v ? o.add_style_pseudo_class('selected') : o.remove_style_pseudo_class('selected')));
        this._marco.ease({x: v.x, y: v.y, duration: animado ? TARDA : 0, mode: EASE_OUT_CUBIC});
    }

    cerrar() {
        if (this._yendo)
            return;
        this._yendo = true;
        taparHastaSoltar();
        Main.popModal(this._grab);
        this.reactive = false;
        this.emit('listo');
        this._caja.ease({
            opacity: 0, scale_x: 0.96, scale_y: 0.96, duration: TARDA * 0.7, mode: EASE_OUT_CUBIC,
            onComplete: () => this.destroy(),
        });
    }

    _ir(n = this._n) {
        if (this._yendo)
            return;
        const {espacio} = this._vistas[n];
        this.cerrar();
        Main.overview.hide();
        Main.wm.actionMoveWorkspace(espacio);
    }

    _evento(e) {
        switch (e.type()) {
        case Clutter.EventType.MOTION:
            this._movido = true;
            return Clutter.EVENT_PROPAGATE;
        case Clutter.EventType.SCROLL:
            this._rueda(e);
            return Clutter.EVENT_STOP;
        case Clutter.EventType.BUTTON_PRESS:
        case Clutter.EventType.TOUCH_BEGIN:
            if (this._caja.contains(global.stage.get_event_actor(e)))
                return Clutter.EVENT_PROPAGATE;
            this.cerrar();
            return Clutter.EVENT_STOP;
        default:
            return Clutter.EVENT_PROPAGATE;
        }
    }

    // Al soltar Super se va al escogido; con un toque corto se queda para escoger con calma.
    _solto(estado) {
        if (!this._mascara || estado & this._mascara)
            return;
        this._mascara = 0;
        if (this._cambio || GLib.get_monotonic_time() - this._hora > TOQUE)
            this._ir();
    }

    // El touchpad manda pedacitos: uno se mueve cada vez que juntan un paso.
    _rueda(e) {
        const {UP, DOWN, LEFT, RIGHT, SMOOTH} = Clutter.ScrollDirection;
        const rumbo = e.get_scroll_direction();
        if (rumbo === SMOOTH) {
            const [dx, dy] = e.get_scroll_delta();
            this._junto = (this._junto ?? 0) + (Math.abs(dx) > Math.abs(dy) ? dx : dy);
            if (Math.abs(this._junto) < 1)
                return;
            this._mover(Math.sign(this._junto));
            this._junto = 0;
        } else if (!(e.get_flags() & Clutter.EventFlags.FLAG_POINTER_EMULATED)) {
            this._mover({[UP]: -1, [LEFT]: -1, [DOWN]: 1, [RIGHT]: 1}[rumbo] ?? 0);
        }
    }

    _mover(cuanto) {
        this._cambio = true;
        this.escoger(this._n + cuanto);
    }

    _tecla(sim, estado) {
        const n = sim >= Clutter.KEY_0 && sim <= Clutter.KEY_9 ? sim - Clutter.KEY_0 || 10 : 0;
        const directo = n ? this._vistas.findIndex(v => v.espacio.index() === n - 1) : -1;
        if (directo >= 0) {
            this._ir(directo);
            return;
        }
        // Uno del otro monitor.
        if (n && this._repartidos && n <= global.workspace_manager.n_workspaces) {
            this.cerrar();
            Main.wm.actionMoveWorkspace(global.workspace_manager.get_workspace_by_index(n - 1));
            return;
        }
        switch (sim) {
        case Clutter.KEY_Tab:
            this._mover(estado & Mod.SHIFT_MASK ? -1 : 1);
            break;
        case Clutter.KEY_ISO_Left_Tab:
        case Clutter.KEY_Left:
            this._mover(-1);
            break;
        case Clutter.KEY_Right:
            this._mover(1);
            break;
        case Clutter.KEY_Up:
        case Clutter.KEY_Down: {
            const a = this._n + (sim === Clutter.KEY_Up ? -this._porFila : this._porFila);
            if (a >= 0 && a < this._vistas.length)
                this._mover(a - this._n);
            break;
        }
        case Clutter.KEY_Return:
        case Clutter.KEY_KP_Enter:
        case Clutter.KEY_ISO_Enter:
        case Clutter.KEY_space:
            this._ir();
            break;
        case Clutter.KEY_Escape:
            this.cerrar();
            break;
        }
    }
});

// Super+Tab: los espacios ocupados con lo que tienen adentro. Con Super apretado, Tab los recorre y
// al soltar se va al escogido.
export default class Cambiador {
    constructor(ext) {
        this._ext = ext;
        Main.wm.addKeybinding(TECLA, ext.settings, Meta.KeyBindingFlags.NONE, MODOS,
            (_d, _w, _e, atajo) => this._abrir(atajo));
        ext.puente.atender('cambiador', () => this._abrir(null));
        // Con la vista de actividades apagada (vista.js), esto es lo que se le parece.
        ext.puente.atender('overview', () => ext.settings.get_boolean('vista') ? Main.overview.toggle() : this._abrir(null));
        Main.sessionMode.connectObject('updated', () => this._panel?.cerrar(), this);
        Main.layoutManager.connectObject('monitors-changed', () => this._panel?.cerrar(), this);
    }

    _abrir(atajo) {
        if (this._panel || !Main.sessionMode.hasWorkspaces || Main.sessionMode.isLocked)
            return;
        const mascara = atajo?.get_mask() ?? 0;
        // El mismo con Shift va para atrás; si es el único que hay, así lo quiso.
        const atras = mascara & Mod.SHIFT_MASK
            && this._ext.settings.get_strv(TECLA).some(t => !/<shift>/i.test(t));
        const panel = new Panel(this._ext, atras, mascara & MODIFICADORES);
        this._panel = panel;
        panel.connect('listo', () => (this._panel = null));
        panel.abrir();
    }

    destroy() {
        this._panel?.cerrar();
        Main.wm.removeKeybinding(TECLA);
        this._ext.puente.dejar('cambiador');
        this._ext.puente.dejar('overview');
        Main.sessionMode.disconnectObject(this);
        Main.layoutManager.disconnectObject(this);
        this._ext = null;
    }
}
