import Clutter from 'gi://Clutter';
import GLib from 'gi://GLib';
import GObject from 'gi://GObject';
import St from 'gi://St';

import * as Main from 'resource:///org/gnome/shell/ui/main.js';

const DURA = 180;
// Una ventana de Wayland se queda como estaba hasta que manda su cuadro del tamaño nuevo: todas las
// que cambian juntas se esperan para salir a la vez, y la que tarda más sale sola (ms).
const JUNTAS = 90;
const TARDE = 1000;
// La foto tapa un poco del cuadro nuevo, para que no se vean su orilla ni sus esquinas (px).
const COSTURA = 12;

const LADOS = ['x', 'y', 'width', 'height'];
const caja = r => Object.fromEntries(LADOS.map(l => [l, r[l]]));
const mismo = (a, b) => a.width === b.width && a.height === b.height;
const suave = p => 1 - (1 - p) ** 3;

// GNOME ya la está animando (se abre, se maximiza, se minimiza).
function ocupada(actor) {
    const {wm} = Main;
    return [wm._mapping, wm._resizing, wm._resizePending, wm._minimizing, wm._unminimizing, wm._destroying]
        .some(s => s?.has(actor));
}

// Mutter no pinta lo que queda detrás de una ventana opaca, y no se fija en que esté recortada: lo de
// atrás saldría con basura. Con un efecto encima, aunque no haga nada, sí lo pinta.
const NoTapa = GObject.registerClass(class NosbarMudanzaNoTapa extends Clutter.Effect {});

// Lleva las ventanas a su lugar nuevo sin estirarlas: su contenido va siempre a su tamaño y lo que se
// mueve es la orilla. Encima, una foto de cómo estaba se desvanece en el camino, y la que se encoge
// enseña con la misma foto lo que todavía le sobra. Solo trabaja mientras algo se mueve.
export class Mudanza {
    constructor() {
        this._van = new Map();
    }

    destroy() {
        for (const win of [...this._van.keys()])
            this.deja(win);
    }

    // Se llama antes de pedirle a Mutter el lugar nuevo.
    va(win, hasta) {
        const actor = win.get_compositor_private();
        const ajustes = St.Settings.get();
        if (!actor?.visible || !ajustes.enable_animations || ajustes.reducedMotion === St.ReducedMotion?.REDUCE ||
            ocupada(actor)) {
            this.deja(win);
            return;
        }
        const r = caja(win.get_frame_rect());
        let v = this._van.get(win);
        if (!v) {
            v = {win, actor, ve: r, viaje: null, foto: null};
            this._van.set(win, v);
            v.efecto = new NoTapa();
            actor.add_effect(v.efecto);
            const llego = () => this._llego(v);
            win.connectObject('size-changed', llego, 'position-changed', llego, 'unmanaging', () => this.deja(win), this);
            actor.connectObject('destroy', () => this.deja(win), this);
        }
        v.hasta = caja(hasta);
        v.lista = false;
        v.desde = GLib.get_monotonic_time() / 1000;
        if (!v.foto && !mismo(r, hasta))
            this._retratar(v, r);
        this._pintar(v);
        // Con el mismo tamaño Mutter la mueve en el acto.
        this._en(JUNTAS);
    }

    // La deja donde de verdad está.
    deja(win) {
        const v = this._van.get(win);
        if (!v)
            return;
        this._van.delete(win);
        win.disconnectObject(this);
        v.actor.disconnectObject(this);
        if (!v.actor.is_destroyed()) {
            v.foto?.piezas.forEach(p => p.destroy());
            v.actor.remove_effect(v.efecto);
            v.actor.remove_clip();
            v.actor.set_translation(0, 0, 0);
        }
        if (!this._van.size)
            this._parar();
    }

    _parar() {
        this._reloj?.stop();
        this._reloj = null;
        if (this._limite)
            GLib.source_remove(this._limite);
        this._limite = 0;
    }

    _en(ms) {
        this._limite ||= GLib.timeout_add(GLib.PRIORITY_DEFAULT, ms, () => {
            this._limite = 0;
            this._salir();
            return GLib.SOURCE_REMOVE;
        });
    }

    _llego(v) {
        v.lista ||= mismo(v.win.get_frame_rect(), v.hasta);
        this._pintar(v);
        if ([...this._van.values()].every(o => o.lista))
            this._salir();
    }

    // Salen las que ya tienen su cuadro nuevo.
    _salir() {
        const ahora = GLib.get_monotonic_time() / 1000;
        for (const v of [...this._van.values()]) {
            if (v.lista && v.hasta) {
                v.viaje = {de: v.ve, a: v.hasta, t: 0};
                v.hasta = null;
            } else if (v.hasta && ahora - v.desde > TARDE) {
                this.deja(v.win);
            }
        }
        const faltan = [...this._van.values()].some(v => v.hasta);
        if (this._limite)
            GLib.source_remove(this._limite);
        this._limite = 0;
        if (faltan)
            this._en(TARDE / 4);
        if (this._reloj || ![...this._van.values()].some(v => v.viaje))
            return;
        this._reloj = new Clutter.Timeline({actor: global.stage, duration: 60000, repeat_count: -1});
        this._reloj.connect('new-frame', reloj => this._cuadro(reloj.get_delta()));
        this._reloj.start();
    }

    _cuadro(ms) {
        const dura = DURA * St.Settings.get().slow_down_factor;
        for (const v of [...this._van.values()]) {
            if (!v.viaje)
                continue;
            const {de, a} = v.viaje;
            v.viaje.t += ms;
            const p = suave(Math.min(1, v.viaje.t / dura));
            v.ve = Object.fromEntries(LADOS.map(l => [l, de[l] + (a[l] - de[l]) * p]));
            // Con su propio reloj: si cambia de rumbo a medio camino, no vuelve a aparecer.
            if (v.foto)
                v.foto.piezas[0].opacity = 255 * (1 - suave(Math.min(1, (v.foto.t += ms) / dura)));
            if (p >= 1)
                v.viaje = null;
            if (p >= 1 && !v.hasta)
                this.deja(v.win);
            else
                this._pintar(v);
        }
        if (this._reloj && ![...this._van.values()].some(v => v.viaje)) {
            this._reloj.stop();
            this._reloj = null;
        }
    }

    _retratar(v, {width, height}) {
        const content = v.actor.paint_to_content(v.win.get_frame_rect());
        const piezas = Array.from({length: 3}, () => {
            const pieza = new Clutter.Actor({clip_to_allocation: true});
            pieza.add_child(new Clutter.Actor({content, width, height}));
            v.actor.add_child(pieza);
            return pieza;
        });
        v.foto = {width, height, t: 0, piezas};
    }

    // El actor va donde `ve`, recortado a su tamaño por la derecha y por abajo.
    _pintar({actor, win, ve, foto}) {
        const r = win.get_frame_rect();
        const b = win.get_buffer_rect();
        actor.set_translation(ve.x - r.x, ve.y - r.y, 0);
        const [x, y] = [r.x - b.x, r.y - b.y];
        const lejos = 1 << 14;
        const falta = [r.width - ve.width, r.height - ve.height];
        if (falta[0] > 0 || falta[1] > 0) {
            actor.set_clip(-lejos, -lejos, lejos + (falta[0] > 0 ? x + ve.width : lejos),
                lejos + (falta[1] > 0 ? y + ve.height : lejos));
        } else {
            actor.remove_clip();
        }
        if (!foto)
            return;
        const [ancho, alto] = [Math.min(ve.width, foto.width), Math.min(ve.height, foto.height)];
        const [dx, dy] = [r.width - COSTURA, r.height - COSTURA];
        // La que se desvanece, lo que sobra a la derecha y lo que sobra abajo.
        [[0, 0, ancho, alto, true], [dx, 0, ancho - dx, alto, ancho > r.width],
            [0, dy, Math.min(ancho, dx), alto - dy, alto > r.height]].forEach(([px, py, w, h, hay], i) => {
            const pieza = foto.piezas[i];
            pieza.visible = hay;
            if (!hay)
                return;
            pieza.set_position(x + px, y + py);
            pieza.set_size(w, h);
            pieza.get_first_child().set_position(-px, -py);
        });
    }
}
