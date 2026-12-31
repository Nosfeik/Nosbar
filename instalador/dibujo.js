// Lo que se dibuja a mano: el fantasma, su hilo, los íconos y nosbar en chiquito.
import GObject from 'gi://GObject';
import Graphene from 'gi://Graphene';
import Gsk from 'gi://Gsk?version=4.0';
import Gtk from 'gi://Gtk?version=4.0';

import {ICONOS} from './iconos.js';
import {Movimiento, entre, rebota, tope} from './movimiento.js';

const LLENO = Gsk.FillRule.WINDING;
export const punto = (x, y) => new Graphene.Point({x, y});
export const caja = (x, y, w, h) => new Graphene.Rect().init(x, y, w, h);
export function redonda(x, y, w, h, r) {
    const forma = new Gsk.RoundedRect();
    forma.init_from_rect(caja(x, y, w, h), Math.min(r, w / 2, h / 2));
    return forma;
}
export function rellena(s, x, y, w, h, r, color) {
    const p = new Gsk.PathBuilder();
    p.add_rounded_rect(redonda(x, y, w, h, r));
    s.append_fill(p.to_path(), LLENO, color);
}
const circulo = (p, x, y, r) => p.add_circle(punto(x, y), r);

// ---------------------------------------------------------------- el fantasma

// El de Phosphor en su cuadro de 256, como lo pinta la barra (widgets/draw.rs): los ojos ven a donde
// va, y al moverse se le mece la orilla. ojos: 'abiertos', 'felices' o 'tache'.
export function fantasma(s, {x, y, t, mira = [0, 0], onda = 0, fase = 0, estira = 0, ojos = 'abiertos'}, color) {
    s.save();
    s.translate(punto(x, y));
    s.scale(t / 256 * (1 - estira * 0.6), t / 256 * (1 + estira));
    s.translate(punto(-128, -128));
    const p = new Gsk.PathBuilder();
    const orilla = i => (i % 2 ? 216 : 192) + 9 * onda * Math.sin(fase + i * 1.9);
    p.move_to(40, 216);
    p.line_to(40, 120);
    p.cubic_to(40, 71.4, 79.4, 32, 128, 32);
    p.cubic_to(176.6, 32, 216, 71.4, 216, 120);
    p.line_to(216, 216);
    [186.7, 157.3, 128, 98.7, 69.3].forEach((px, i) => p.line_to(px, orilla(i)));
    p.close();
    const trazo = new Gsk.Stroke(24);
    trazo.set_line_join(Gsk.LineJoin.ROUND);
    trazo.set_line_cap(Gsk.LineCap.ROUND);
    s.append_stroke(p.to_path(), trazo, color);
    const o = new Gsk.PathBuilder();
    for (const cx of [100, 156]) {
        const [ox, oy] = [cx + 16 * mira[0], 116 + 18 * mira[1]];
        if (ojos === 'felices') {
            o.move_to(ox - 17, oy + 8);
            o.quad_to(ox, oy - 22, ox + 17, oy + 8);
        } else if (ojos === 'tache') {
            for (const d of [-1, 1]) {
                o.move_to(ox - 13, oy - 13 * d);
                o.line_to(ox + 13, oy + 13 * d);
            }
        } else {
            circulo(o, ox, oy, 16);
        }
    }
    if (ojos === 'abiertos') {
        s.append_fill(o.to_path(), LLENO, color);
    } else {
        const fino = new Gsk.Stroke(ojos === 'felices' ? 16 : 13);
        fino.set_line_cap(Gsk.LineCap.ROUND);
        fino.set_line_join(Gsk.LineJoin.ROUND);
        s.append_stroke(o.to_path(), fino, color);
    }
    s.restore();
}

// Uno solo para toda la ventana: va encima de todo y salta de un lugar a otro. Un ancla es una
// función que dice dónde le toca ahora ({x, y, t}: el centro y el tamaño); si el ancla se mueve, la sigue.
export const Fantasma = GObject.registerClass(class NosbarFantasma extends Gtk.Widget {
    constructor(aspecto) {
        super({can_target: false, accessible_role: Gtk.AccessibleRole.PRESENTATION});
        this._aspecto = aspecto;
        this._mov = new Movimiento(this);
        this._ojos = new Movimiento(this);
        this._fiesta = new Movimiento(this);
        this._k = this._t = 1;
        this._mira = [0, 0];
        this.ojos = 'abiertos';
        this.tono = 'acento';
        aspecto.alCambiar(() => this.queue_draw());
    }

    // salto: qué tanto se levanta en el camino.
    ir(ancla, {ms = 420, salto = 0, espera = 0, tono = 'acento', ojos = 'abiertos'} = {}) {
        this._de = this._ya;
        this._ancla = ancla;
        this._salto = salto;
        this.ojos = ojos;
        this.tono = tono;
        return this._mov.ir((k, t) => {
            this._k = this._de ? k : 1;
            this._t = t;
            this.queue_draw();
        }, {ms, espera, curva: rebota});
    }

    // Voltea a ver, de -1 a 1 en cada eje. Mientras camina ve a donde va.
    ver(x, y, ms = 160) {
        const [a, b] = this._mira;
        if (Math.abs(a - x) + Math.abs(b - y) < 0.02)
            return;
        this._ojos.ir(k => {
            this._mira = [entre(a, x, k), entre(b, y, k)];
            this.queue_draw();
        }, {ms});
    }

    // Una sola vez, al terminar: los puntos que se fue comiendo.
    fiesta() {
        this._fiesta.ir((_k, t) => {
            this._puntos = t < 1 ? t : 0;
            this.queue_draw();
        }, {ms: 900});
    }

    get lugar() {
        return this._ya;
    }

    vfunc_snapshot(s) {
        const meta = this._ancla?.();
        if (!meta)
            return;
        const {_de: de, _k: k, _t: t} = this;
        const viaja = de && t < 1;
        const ya = viaja ? {x: entre(de.x, meta.x, k), y: entre(de.y, meta.y, k), t: entre(de.t, meta.t, k)} : {...meta};
        this._ya = {...ya};
        const aire = viaja ? Math.sin(Math.PI * t) : 0;
        ya.y -= this._salto * aire;
        const lejos = viaja ? tope(Math.hypot(meta.x - de.x, meta.y - de.y) / 60) : 0;
        const mira = viaja && lejos ? [entre(this._mira[0], Math.sign(meta.x - de.x) * tope(Math.abs(meta.x - de.x) / 30), aire),
            entre(this._mira[1], Math.sign(meta.y - de.y) * tope(Math.abs(meta.y - de.y) / 60), aire)] : this._mira;
        const {tonos} = this._aspecto;
        if (this._puntos) {
            const u = this._puntos;
            const p = new Gsk.PathBuilder();
            for (let i = 0; i < 14; i++) {
                const a = i / 14 * 2 * Math.PI + 0.22, r = ya.t * (0.55 + 0.75 * (1 - (1 - u) ** 3) * (i % 2 ? 1 : 0.78));
                const g = (i % 3 ? 3 : 4.5) * (1 - u ** 2);
                if (g > 0.2)
                    circulo(p, ya.x + r * Math.cos(a), ya.y + r * Math.sin(a), g);
            }
            s.append_fill(p.to_path(), LLENO, tonos.acento);
        }
        fantasma(s, {...ya, mira, onda: aire * lejos, fase: t * 14, estira: 0.1 * aire * tope(this._salto / 12), ojos: this.ojos}, tonos[this.tono]);
    }
});

// ---------------------------------------------------------------- el hilo

// Las medidas de un nivel delgado de la barra (widgets/draw.rs).
const BLOQUE = 32, FANTASMA = 26, ATRAS = 4, LINEA = 4, DETRAS = 36, BOLITA = 5, ULTIMA = 15.5, CADA = 14, MORDIDA = 4;

// La línea llega hasta el fantasma y adelante van los puntos que le faltan. Cuando no se sabe cuánto
// falta no hay línea: camina de punto en punto, uno por segundo, y se regresa al llegar a la orilla.
export const Hilo = GObject.registerClass(class NosbarHilo extends Gtk.Widget {
    constructor(aspecto) {
        super({hexpand: true, accessible_role: Gtk.AccessibleRole.PROGRESS_BAR});
        this._aspecto = aspecto;
        this._mov = new Movimiento(this);
        this._raya = new Movimiento(this);
        this._v = 0;
        this._desde = 0;
        this.mira = 1;
        aspecto.alCambiar(() => this.queue_draw());
    }

    vfunc_measure(eje) {
        return eje === Gtk.Orientation.HORIZONTAL ? [120, 480, -1, -1] : [BLOQUE, BLOQUE, -1, -1];
    }

    get valor() {
        return this._v;
    }

    _a(v, ms) {
        const de = this._v;
        this.mira = v >= de ? 1 : -1;
        return this._mov.ir(k => {
            this._v = entre(de, v, k);
            this.queue_draw();
            this.alMover?.();
        }, {ms});
    }

    // Va en v, de 0 a 1.
    mide(v, ms = 320) {
        if (this.suelto) {
            this.suelto = false;
            this._raya.ir(k => {
                this._desde = Math.min(this._desde, 1 - k);
                this.queue_draw();
            }, {ms: 400});
        }
        this.update_property([Gtk.AccessibleProperty.VALUE_NOW], [v]);
        return this._a(tope(v), ms);
    }

    // Ya no se puede medir: la línea se recoge.
    suelta() {
        this.suelto = true;
        this._sentido = this._v > 0.5 ? -1 : 1;
        this.reset_property(Gtk.AccessibleProperty.VALUE_NOW);
        this._raya.ir(k => {
            this._desde = Math.max(this._desde, k);
            this.queue_draw();
        }, {ms: 500});
    }

    // Al siguiente punto.
    paso() {
        const largo = this.get_width();
        const uno = CADA / Math.max(1, largo - BLOQUE);
        if (this._v + this._sentido * uno > 1.001 || this._v + this._sentido * uno < -0.001)
            this._sentido *= -1;
        this._a(tope(this._v + this._sentido * uno), 260);
    }

    // El centro del fantasma, de este widget.
    get centro() {
        const hasta = BLOQUE + (this.get_width() - BLOQUE) * this._v;
        return {x: hasta - ATRAS - FANTASMA / 2, y: this.get_height() / 2, t: FANTASMA};
    }

    vfunc_snapshot(s) {
        const {tonos} = this._aspecto, w = this.get_width(), y = this.get_height() / 2;
        const {x} = this.centro, medio = FANTASMA / 2 - FANTASMA * 28 / 256;
        const p = new Gsk.PathBuilder();
        for (let d = w - ULTIMA; d > BOLITA; d -= CADA) {
            // Se los va comiendo, y atrás nada más vuelven a salir cuando anda suelto.
            const lejos = Math.abs(d - x) - medio - MORDIDA;
            const g = BOLITA / 2 * tope(lejos / 6) * (d > x ? 1 : tope(this._desde * w / Math.max(1, x)));
            if (g > 0.1)
                circulo(p, d, y, g);
        }
        s.append_fill(p.to_path(), LLENO, tonos.texto3);
        const fin = x + ATRAS + FANTASMA / 2 - DETRAS, ini = fin * this._desde;
        if (fin - ini >= LINEA)
            rellena(s, ini, y - LINEA / 2, fin - ini, LINEA, LINEA / 2, tonos.acento);
    }
});

// ---------------------------------------------------------------- íconos

const trazos = new Map();
export const Icono = GObject.registerClass(class NosbarIcono extends Gtk.Widget {
    constructor(nombre, tam = 20, clase = '') {
        super({css_name: 'icono', valign: Gtk.Align.CENTER, halign: Gtk.Align.CENTER, accessible_role: Gtk.AccessibleRole.PRESENTATION});
        this._tam = tam;
        this.nombre = nombre;
        if (clase)
            this.add_css_class(clase);
    }

    set nombre(n) {
        this._nombre = n;
        this.queue_draw();
    }

    vfunc_measure() {
        return [this._tam, this._tam, -1, -1];
    }

    vfunc_snapshot(s) {
        const n = this._nombre, c = this.get_color();
        const lado = this.get_width() / 256;
        if (n === 'fantasma') {
            fantasma(s, {x: this.get_width() / 2, y: this.get_height() / 2, t: this.get_width()}, c);
            return;
        }
        if (n === 'punto') {
            const p = new Gsk.PathBuilder();
            circulo(p, 128 * lado, 128 * lado, BOLITA / 2);
            s.append_fill(p.to_path(), LLENO, c);
            return;
        }
        if (!trazos.has(n))
            trazos.set(n, Gsk.Path.parse(ICONOS[n]));
        s.save();
        s.scale(lado, lado);
        s.append_fill(trazos.get(n), LLENO, c);
        s.restore();
    }
});

// ---------------------------------------------------------------- nosbar en chiquito

// Pegado a la orilla de arriba, con las uniones hacia los lados: el notch y las piezas de la barra.
// lados: en cuáles lleva unión ('izq', 'der').
export function colgado(x, y, w, h, r, union, lados = ['izq', 'der']) {
    const p = new Gsk.PathBuilder(), q = Math.SQRT1_2;
    const [izq, der] = [lados.includes('izq'), lados.includes('der')];
    if (izq) {
        p.move_to(x - union, y);
        p.conic_to(x, y, x, y + union, q);
    } else {
        p.move_to(x, y);
    }
    if (izq) {
        p.line_to(x, y + h - r);
        p.conic_to(x, y + h, x + r, y + h, q);
    } else {
        p.line_to(x, y + h);
    }
    if (der) {
        p.line_to(x + w - r, y + h);
        p.conic_to(x + w, y + h, x + w, y + h - r, q);
        p.line_to(x + w, y + union);
        p.conic_to(x + w, y, x + w + union, y, q);
    } else {
        p.line_to(x + w, y + h);
        p.line_to(x + w, y);
    }
    p.close();
    return p.to_path();
}

// La barra en la orilla de w×h: `sale` de 0 (escondida) a 1. Las piezas son las de siempre: el
// workspace en uso con el fantasma, los demás, y lo del otro lado.
export function barra(s, {w, h, donde, sale, tonos}) {
    if (sale <= 0)
        return;
    const g = 34, r = 16, u = 14;
    const arriba = donde === 'top';
    s.save();
    if (donde === 'right') {
        s.translate(punto(w, 0));
        s.scale(-1, 1);
    }
    // De lado es la misma, acostada: x corre hacia abajo.
    const largo = arriba ? w : h;
    s.translate(punto(arriba ? 0 : -g * (1 - sale), arriba ? -g * (1 - sale) : 0));
    const lleno = (camino, c) => s.append_fill(camino, LLENO, c);
    const pieza = (x, ancho, lados) => {
        if (arriba) {
            lleno(colgado(x, 0, ancho, g, r, u, lados), tonos.fondo);
            return;
        }
        s.save();
        // Voltea x por y.
        s.rotate(90);
        s.scale(1, -1);
        lleno(colgado(x, 0, ancho, g, r, u, lados), tonos.fondo);
        s.restore();
    };
    const en = (a, b) => arriba ? [a, b] : [b, a];
    const puntos = (de, n, c, paso = 13) => {
        const p = new Gsk.PathBuilder();
        for (let i = 0; i < n; i++)
            circulo(p, ...en(de + i * paso, g / 2), BOLITA / 2);
        lleno(p.to_path(), c);
    };
    pieza(0, 118, ['der']);
    pieza(largo - 92, 92, ['izq']);
    const [fx, fy] = en(20, g / 2);
    rellena(s, fx - 11, fy - 11, 22, 22, 8, tonos.acento);
    fantasma(s, {x: fx, y: fy, t: 15}, tonos.sobre);
    puntos(44, 5, tonos.texto3);
    puntos(largo - 72, 3, tonos.texto);
    const [cx, cy] = en(largo - 24, g / 2);
    rellena(s, cx - (arriba ? 8 : 4), cy - (arriba ? 4 : 8), arriba ? 16 : 8, arriba ? 8 : 16, 4, tonos.acento);
    s.restore();
}

// La pantalla con la barra de ese lado, como en Ajustes → Barra.
export const Vista = GObject.registerClass(class NosbarVista extends Gtk.Widget {
    constructor(donde, aspecto) {
        super({hexpand: true, accessible_role: Gtk.AccessibleRole.PRESENTATION});
        this._donde = donde;
        this._aspecto = aspecto;
        aspecto.alCambiar(() => this.queue_draw());
    }

    vfunc_measure(eje) {
        return eje === Gtk.Orientation.HORIZONTAL ? [56, 128, -1, -1] : [80, 80, -1, -1];
    }

    // Donde se para el fantasma: en medio de la pantalla.
    get centro() {
        const [x, y, w, h] = this._pantalla();
        return {x: x + w / 2, y: y + h / 2, t: Math.min(30, h * 0.5)};
    }

    _caja() {
        const w = Math.min(this.get_width(), 128), h = w * 0.625;
        return [(this.get_width() - w) / 2, (this.get_height() - h) / 2, w, h];
    }

    _pantalla() {
        const [x, y, w, h] = this._caja(), b = 4, g = 10;
        const [a, i, d] = ['top', 'left', 'right'].map(l => this._donde === l ? g : b);
        return [x + i, y + a, w - i - d, h - a - b];
    }

    vfunc_snapshot(s) {
        const {tonos} = this._aspecto;
        const [x, y, w, h] = this._caja();
        rellena(s, x, y, w, h, 9, tonos.fondo);
        rellena(s, ...this._pantalla(), 5, tonos.boton);
        // Las tres piezas, sobre la orilla.
        const c = tonos.texto2, g = 6;
        const [largo, ini] = this._donde === 'top' ? [w, x] : [h, y];
        const [corta, notch] = [largo * 0.17, largo * (this._donde === 'top' ? 0.28 : 0.2)];
        for (const [de, l] of [[ini + 4, corta], [ini + (largo - notch) / 2, notch], [ini + largo - corta - 4, corta]]) {
            if (this._donde === 'top')
                rellena(s, de, y + 2, l, g, 3, c);
            else
                rellena(s, this._donde === 'left' ? x + 2 : x + w - g - 2, de, g, l, 3, c);
        }
    }
});
