import Clutter from 'gi://Clutter';
import GObject from 'gi://GObject';
import St from 'gi://St';

import * as Main from 'resource:///org/gnome/shell/ui/main.js';
import {
    WINDOW_ANIMATION_TIME, WORKSPACE_SPACING, WorkspaceBackground,
} from 'resource:///org/gnome/shell/ui/workspaceAnimation.js';

const {EASE_OUT_CUBIC} = Clutter.AnimationMode;
const vertical = () => global.workspace_manager.layout_rows === -1;

// Los espacios de un monitor uno junto al otro, con copias vivas de sus ventanas y el fondo quieto:
// como el cambio de GNOME (cambio.js), que solo sabe del monitor principal. `progreso` es cuál se ve,
// contando desde el primero de `indices`.
const Tira = GObject.registerClass({
    Properties: {
        'progreso': GObject.ParamSpec.double('progreso', null, null, GObject.ParamFlags.READWRITE, -Infinity, Infinity, 0),
    },
}, class NosbarTira extends St.Widget {
    constructor(reparto, monitor, indices, progreso) {
        const {x, y, width, height} = monitor;
        // Reactive: lo que se ve son copias, y un clic le llegaría a la ventana de abajo.
        super({style_class: 'workspace-animation', clip_to_allocation: true, reactive: true, x, y, width, height});
        this.indices = indices;
        this.monitor = monitor.index;
        const aire = WORKSPACE_SPACING * St.ThemeContext.get_for_stage(global.stage).scale_factor;
        this.paso = (vertical() ? height : width) + aire;
        this.add_child(new WorkspaceBackground(null, monitor));
        this._caja = new Clutter.Actor();
        this.add_child(this._caja);
        const grupos = new Map(indices.map((n, i) => {
            const lejos = i * this.paso;
            const grupo = new Clutter.Actor({
                width, height, clip_to_allocation: true, x: vertical() ? 0 : lejos, y: vertical() ? lejos : 0,
            });
            this._caja.add_child(grupo);
            return [n, grupo];
        }));
        for (const actor of global.get_window_actors()) {
            const win = actor.meta_window;
            const grupo = grupos.get(reparto.indice(win));
            if (!grupo || !win.showing_on_its_workspace())
                continue;
            const clon = new Clutter.Clone({source: actor, x: actor.x - x, y: actor.y - y});
            actor.connectObject('destroy', () => clon.destroy(), this);
            grupo.add_child(clon);
        }
        this.progreso = progreso;
    }

    get progreso() {
        return this._progreso ?? 0;
    }

    set progreso(p) {
        this._progreso = p;
        const lejos = -Math.round(p * this.paso);
        if (vertical())
            this._caja.y = lejos;
        else
            this._caja.x = lejos;
        this.notify('progreso');
    }

    // El que más se ve.
    get cerca() {
        return this.indices[Math.clamp(Math.round(this.progreso), 0, this.indices.length - 1)];
    }

    // Los que se alcanzan a ver, y qué tan recorridos van.
    get corte() {
        const p = Math.clamp(this.progreso, 0, this.indices.length - 1);
        const primero = Math.floor(p);
        return {indices: this.indices.slice(primero, Math.ceil(p) + 1), avance: p - primero};
    }
});

// El cambio de espacio de un monitor que no es el principal, con teclas y con el gesto. Solo existe
// algo mientras se mueve.
export class Deslizador {
    // `alPasar`: cambió el que más se ve a medio gesto.
    constructor(reparto, alPasar) {
        this._reparto = reparto;
        this._alPasar = alPasar;
        this._tira = null;
    }

    get activo() {
        return this._tira !== null;
    }

    // Por dónde va el gesto, o null.
    get viendo() {
        return this._tira?.gesto ? this._tira.cerca : null;
    }

    _poner(monitor, indices, progreso) {
        const tira = new Tira(this._reparto, monitor, indices, progreso);
        Main.uiGroup.insert_child_above(tira, global.window_group);
        // Acomodada de una vez, para que ni una grabación la agarre sin sus ventanas.
        tira.get_allocation_box();
        global.compositor.disable_unredirect();
        return tira;
    }

    _quitar(tira) {
        if (!tira)
            return;
        if (this._tira === tira)
            this._tira = null;
        global.compositor.enable_unredirect();
        tira.remove_all_transitions();
        tira.destroy();
    }

    // Todo de golpe a su lugar.
    cortar() {
        this._quitar(this._tira);
    }

    // De `de` a `a`; `cambio` pone y quita las ventanas de verdad, debajo. Uno que llega a la mitad de
    // otro sigue desde donde iba.
    va(monitor, de, a, cambio) {
        const antes = this._tira;
        let {indices, avance} = antes ? antes.corte : {indices: [de], avance: 0};
        if (!indices.includes(a)) {
            const despues = a > Math.max(...indices);
            indices = despues ? [...indices, a] : [a, ...indices];
            avance += despues ? 0 : 1;
        }
        const tira = this._poner(monitor, indices, avance);
        this._quitar(antes);
        this._tira = tira;
        cambio();
        this._llevar(tira, indices.indexOf(a), WINDOW_ANIMATION_TIME, () => {});
    }

    _llevar(tira, progreso, duration, listo) {
        tira.ease_property('progreso', progreso, {
            duration, mode: EASE_OUT_CUBIC,
            onComplete: () => {
                if (this._tira !== tira)
                    return;
                listo();
                this._quitar(tira);
            },
        });
    }

    // ---------------------------------------------- el gesto de tres dedos

    empieza(tracker, monitor, indices, actual) {
        if (this._tira?.gesto) {
            this._tira.remove_all_transitions();
        } else {
            this.cortar();
            this._tira = this._poner(monitor, indices, indices.indexOf(actual));
            this._tira.gesto = true;
            let cerca = actual;
            const tira = this._tira;
            tira.connect('notify::progreso', () => {
                if (tira.cerca !== cerca) {
                    cerca = tira.cerca;
                    this._alPasar();
                }
            });
        }
        const {paso, indices: hay, progreso} = this._tira;
        tracker.orientation = vertical() ? Clutter.Orientation.VERTICAL : Clutter.Orientation.HORIZONTAL;
        tracker.confirmSwipe(paso, hay.map((_, i) => i), progreso, hay.indexOf(this._tira.cerca));
    }

    avanza(progreso) {
        if (this._tira)
            this._tira.progreso = progreso;
    }

    acaba(duration, progreso, listo) {
        const tira = this._tira;
        if (!tira)
            return;
        const cual = Math.clamp(Math.round(progreso), 0, tira.indices.length - 1);
        this._llevar(tira, cual, duration, () => listo(tira.indices[cual]));
    }
}
