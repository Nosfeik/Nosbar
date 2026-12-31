// La ventana es una pantalla en chiquito: arriba cuelga el notch con la página, abajo flota la isla
// con los botones, y nosbar aparece en la orilla cuando ya está puesto. El notch y la isla cambian de
// tamaño entre una página y otra. En una ventana más grande (partida a la mitad, completa) la pantalla
// crece un poco y se queda en medio, con su marco.
import GObject from 'gi://GObject';
import Gsk from 'gi://Gsk?version=4.0';
import Gtk from 'gi://Gtk?version=4.0';

import {Fantasma, barra, colgado, punto, redonda, rellena} from './dibujo.js';
import {Movimiento, entre, rebota, sale, tope} from './movimiento.js';

const {HORIZONTAL, VERTICAL} = Gtk.Orientation;
const RADIO = 28, UNION = 18, AIRE = 12, ORILLA = 16;
const PANTALLA = [980, 640], MARCO = 10, CRECE = 1.5;
const TARDA = 380, RESBALA = 28;

// Una figura que enseña una página a la vez y toma su tamaño. La página (t) y el tamaño (u) van cada
// uno por su lado: el contenido puede crecer cuando todavía va entrando.
class Figura {
    constructor(mesa) {
        this._mesa = mesa;
        this._mov = new Movimiento(mesa);
        this._talla = new Movimiento(mesa);
        this.w = this.h = 0;
        this.t = this.u = 1;
    }

    // sentido: 1 si la página nueva entra por la derecha, -1 si se regresa.
    poner(pagina, sentido, antes) {
        this._quitar();
        this.vieja = this.pagina;
        this.vieja?.set_can_target(false);
        this.vieja?.set_can_focus(false);
        this.pagina = pagina;
        this.sentido = sentido;
        this._suyo = this._ultimo;
        pagina.insert_before(this._mesa, antes);
        this._mov.ir((_k, t) => {
            this.t = t;
            this._mesa.queue_draw();
        }, {ms: TARDA}).then(llego => llego && this._quitar());
        this.crecer();
    }

    _quitar() {
        this.vieja?.unparent();
        this.vieja = null;
    }

    // Del tamaño que tiene ahorita al de la página.
    crecer() {
        this._de = [this.w, this.h];
        this._talla.ir((_k, u) => {
            this.u = u;
            this._mesa.queue_allocate();
        }, {ms: TARDA});
    }

    mide(anchoMax, altoMax) {
        const {pagina} = this;
        const w = Math.min(anchoMax, pagina.ancho ?? pagina.measure(HORIZONTAL, -1)[1]);
        const [min, nat] = pagina.measure(VERTICAL, w);
        return [w, Math.max(min, Math.min(altoMax, nat))];
    }

    acomoda(X, W, y, [w, h]) {
        const k = this.u < 1 && this._de[0] ? rebota(this.u) : 1;
        this.w = entre(this._de[0], w, k);
        this.h = entre(this._de[1], h, k);
        this.y = y;
        this._pon(this.pagina, X, W, y, [w, h]);
        if (this.vieja)
            this._pon(this.vieja, X, W, y, this._suyo ?? this._de);
        this._ultimo = [w, h];
    }

    _pon(pagina, X, W, y, [w, h]) {
        const [ancho] = pagina.measure(HORIZONTAL, -1);
        w = Math.max(w, ancho);
        h = Math.max(h, pagina.measure(VERTICAL, w)[0]);
        pagina.allocate(w, h, -1, new Gsk.Transform().translate(punto(Math.round(X + (W - w) / 2), y)));
    }

    // Lo de adentro: se va una y llega la otra, resbalando hacia el mismo lado.
    pinta(s) {
        const dibuja = (pagina, alfa, dx) => {
            if (alfa <= 0)
                return;
            s.save();
            s.translate(punto(dx, 0));
            if (alfa < 1)
                s.push_opacity(alfa);
            this._mesa.snapshot_child(pagina, s);
            if (alfa < 1)
                s.pop();
            s.restore();
        };
        const va = sale(tope(this.t / 0.4)), viene = sale(tope((this.t - 0.2) / 0.8));
        if (this.vieja)
            dibuja(this.vieja, 1 - va, -RESBALA * this.sentido * va);
        dibuja(this.pagina, this.vieja || this.t < 1 ? viene : 1, RESBALA * this.sentido * (1 - viene));
    }
}

// La agranda entera, con todo y letra, cuando sobra lugar.
export const Amplia = GObject.registerClass(class NosbarAmplia extends Gtk.LayoutManager {
    vfunc_measure(widget, eje) {
        return widget.get_first_child().measure(eje, -1);
    }

    vfunc_allocate(widget, ancho, alto) {
        const k = tope(Math.min(ancho / (PANTALLA[0] + 2 * MARCO), alto / (PANTALLA[1] + 2 * MARCO)), 1, CRECE);
        widget.get_first_child().allocate(Math.ceil(ancho / k), Math.ceil(alto / k), -1, new Gsk.Transform().scale(k, k));
    }
});

export const Mesa = GObject.registerClass(class NosbarMesa extends Gtk.Widget {
    constructor(aspecto, cerrar) {
        super({css_name: 'mesa', hexpand: true, vexpand: true, overflow: Gtk.Overflow.HIDDEN});
        this._aspecto = aspecto;
        this.notch = new Figura(this);
        this.isla = new Figura(this);
        this._mov = new Movimiento(this);
        this._sale = 0;
        this.donde = 'top';
        this.cerrar = cerrar;
        cerrar.set_parent(this);
        this.fantasma = new Fantasma(aspecto);
        this.fantasma.set_parent(this);
        aspecto.alCambiar(() => this.queue_draw());
    }

    poner({cuerpo, isla}, sentido = 1) {
        this.notch.poner(cuerpo, sentido, this.isla.pagina ?? this.cerrar);
        this.isla.poner(isla, sentido, this.cerrar);
    }

    cambiaIsla(isla, sentido = 1) {
        this.isla.poner(isla, sentido, this.cerrar);
    }

    // Enseña nosbar en su orilla, o lo guarda.
    ensenar(si, ms = 520) {
        const de = this._sale;
        this._mov.ir(k => {
            this._sale = entre(de, si ? 1 : 0, k);
            this.queue_draw();
        }, {ms});
    }

    // Antes de cerrar: GTK no suelta solo a los hijos de un widget propio.
    vaciar() {
        for (const hijo of [...this])
            hijo.unparent();
    }

    // El centro de algo de la página, para el fantasma.
    lugar(widget, {x, y, t}) {
        const [bien, p] = widget.compute_point(this, punto(x, y));
        return bien && widget.get_width() ? {x: p.x, y: p.y, t} : null;
    }

    vfunc_measure(eje) {
        return eje === HORIZONTAL ? [360, 860, -1, -1] : [420, 560, -1, -1];
    }

    vfunc_size_allocate(ancho, alto) {
        this._marco = ancho > PANTALLA[0] || alto > PANTALLA[1] ? MARCO : 0;
        const W = Math.min(ancho - 2 * this._marco, PANTALLA[0]), H = Math.min(alto - 2 * this._marco, PANTALLA[1]);
        const X = Math.round((ancho - W) / 2), Y = Math.round((alto - H) / 2);
        this._pantalla = [X, Y, W, H];
        const isla = this.isla.mide(W - 2 * ORILLA, 200);
        const notch = this.notch.mide(W - 2 * (ORILLA + UNION), H - isla[1] - AIRE - ORILLA);
        this.notch.acomoda(X, W, Y, notch);
        this.isla.acomoda(X, W, Math.round(Y + this.notch.h + AIRE), isla);
        const [, c] = this.cerrar.measure(HORIZONTAL, -1);
        this.cerrar.allocate(c, c, -1, new Gsk.Transform().translate(punto(Math.round(X + W / 2 + this.notch.w / 2 - c - 16), Y + 20)));
        this.fantasma.allocate(ancho, alto, -1, null);
    }

    vfunc_snapshot(s) {
        const {tonos} = this._aspecto, {notch, isla} = this, [X, Y, W, H] = this._pantalla;
        const radio = this._marco && 24;
        rellena(s, X, Y, W, H, radio, tonos.mesa);
        // Si no cabe junto al notch, no se enseña.
        s.push_rounded_clip(redonda(X, Y, W, H, radio));
        if (this.donde !== 'top' || W - notch.w > 330) {
            s.save();
            s.translate(punto(X, Y));
            barra(s, {w: W, h: H, donde: this.donde, sale: this._sale, tonos});
            s.restore();
        }
        s.pop();
        const de = X + W / 2 - notch.w / 2;
        s.append_fill(colgado(de, Y, notch.w, notch.h, RADIO, UNION), Gsk.FillRule.WINDING, tonos.fondo);
        s.push_rounded_clip(redonda(de, Y - RADIO, notch.w, notch.h + RADIO, RADIO));
        notch.pinta(s);
        s.pop();
        const x = X + W / 2 - isla.w / 2;
        rellena(s, x, isla.y, isla.w, isla.h, isla.h / 2, tonos.fondo);
        s.push_rounded_clip(redonda(x, isla.y, isla.w, isla.h, isla.h / 2));
        isla.pinta(s);
        s.pop();
        this.snapshot_child(this.cerrar, s);
        this.snapshot_child(this.fantasma, s);
    }
});
