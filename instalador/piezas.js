// Las piezas con las que se arman las páginas.
import GObject from 'gi://GObject';
import Gsk from 'gi://Gsk?version=4.0';
import Gtk from 'gi://Gtk?version=4.0';

import {Icono, punto} from './dibujo.js';
import {di} from './textos.js';

const {HORIZONTAL, VERTICAL} = Gtk.Orientation;

export const clases = (w, ...c) => {
    c.filter(Boolean).forEach(x => w.add_css_class(x));
    return w;
};
export const llamar = (w, nombre) => w.update_property([Gtk.AccessibleProperty.LABEL], [nombre]);

function pila(orientacion, hijos, clase = '', mas = {}) {
    const b = new Gtk.Box({orientation: orientacion, ...mas});
    hijos.filter(Boolean).forEach(h => b.append(h));
    return clases(b, ...clase.split(' '));
}
export const fila = (hijos, clase, mas) => pila(HORIZONTAL, hijos, clase, mas);
export const columna = (hijos, clase, mas) => pila(VERTICAL, hijos, clase, mas);

// Una fila que da vuelta cuando ya no cabe. parejos: en columnas iguales, y si no caben todas, en dos
// renglones. (La FlowBox de GTK se queda con Tab.)
const Vueltas = GObject.registerClass(class NosbarVueltas extends Gtk.LayoutManager {
    _lugares(widget, ancho) {
        const hijos = [...widget].map(w => [w, w.measure(HORIZONTAL, -1)[1], w.measure(VERTICAL, -1)[1]]);
        const {parejos, aire} = this;
        if (parejos) {
            const lado = Math.max(...hijos.map(h => h[1])), alto = Math.max(...hijos.map(h => h[2]));
            const columnas = ancho < 0 || lado * hijos.length <= ancho ? hijos.length : Math.ceil(hijos.length / 2);
            const cada = ancho < 0 ? lado : ancho / columnas;
            return {
                lugares: hijos.map(([w, a, b], i) => [w, (i % columnas) * cada + (cada - a) / 2, Math.floor(i / columnas) * (alto + aire), a, b]),
                alto: Math.ceil(hijos.length / columnas) * (alto + aire) - aire, angosto: lado * Math.ceil(hijos.length / 2), ancho: lado * hijos.length,
            };
        }
        let x = 0, y = 0, alto = 0;
        const lugares = hijos.map(([w, a, b]) => {
            if (x && ancho >= 0 && x + a > ancho)
                [x, y] = [0, y + alto + aire];
            const l = [w, x, y, a, b];
            x += a + aire;
            alto = Math.max(alto, b);
            return l;
        });
        return {lugares, alto: y + alto, angosto: Math.max(...hijos.map(h => h[1])), ancho: hijos.reduce((n, h) => n + h[1] + aire, -aire)};
    }

    vfunc_get_request_mode() {
        return Gtk.SizeRequestMode.HEIGHT_FOR_WIDTH;
    }

    vfunc_measure(widget, eje, para) {
        const {alto, angosto, ancho} = this._lugares(widget, eje === VERTICAL ? para : -1);
        return eje === VERTICAL ? [alto, alto, -1, -1] : [angosto, ancho, -1, -1];
    }

    vfunc_allocate(widget, ancho) {
        for (const [w, x, y, a, b] of this._lugares(widget, ancho).lugares)
            w.allocate(a, b, -1, new Gsk.Transform().translate(punto(Math.round(x), y)));
    }
});
export function vueltas(hijos, {parejos = false, aire = 6} = {}) {
    const b = fila(hijos);
    b.layout_manager = Object.assign(new Vueltas(), {parejos, aire});
    return b;
}

export const texto = (label, clase = '', mas = {}) =>
    clases(new Gtk.Label({label, xalign: 0, ellipsize: 3, ...mas}), ...clase.split(' '));

// Con texto, con ícono, o los dos. El que lleva solo el ícono dice su nombre al lector de pantalla.
export function boton({nombre, icono, clase = '', solo = false, tam = 20, Tipo = Gtk.Button, ...mas}, alUsar) {
    const cara = [icono && new Icono(icono, tam), !solo && new Gtk.Label({label: nombre})].filter(Boolean);
    const b = clases(new Tipo({child: fila(cara, '', {halign: Gtk.Align.CENTER, valign: Gtk.Align.CENTER}), ...mas}), ...clase.split(' '));
    if (solo) {
        llamar(b, nombre);
        b.tooltip_text = nombre;
    }
    if (alUsar)
        b.connect('clicked', () => alUsar(b));
    return b;
}

export const isla = (...botones) => fila(botones, 'isla');
export const regresar = fn => boton({nombre: di('atras'), icono: 'atras', clase: 'redondo', solo: true}, fn);

export function rollo(child, mas = {}) {
    return new Gtk.ScrolledWindow({
        child, hscrollbar_policy: Gtk.PolicyType.NEVER, propagate_natural_height: true, propagate_natural_width: true,
        min_content_height: 90, vexpand: true, ...mas,
    });
}

// Varios botones de los que se escoge uno: con Tab se llega al escogido y con las flechas se cambia.
export function escoger(botones, cual, alCambiar) {
    let escogido = cual;
    const pon = i => {
        escogido = i;
        botones.forEach((b, j) => {
            b.active = i === j;
            b.focusable = i === j || i < 0 && j === 0;
        });
    };
    botones.forEach((b, i) => {
        b.connect('clicked', () => {
            const otro = i !== escogido;
            pon(i);
            if (otro)
                alCambiar(i);
        });
        const teclas = new Gtk.EventControllerKey();
        teclas.connect('key-pressed', (_t, tecla) => {
            const paso = {0xff51: -1, 0xff52: -1, 0xff53: 1, 0xff54: 1}[tecla];
            if (!paso)
                return false;
            const j = (i + paso + botones.length) % botones.length;
            pon(j);
            botones[j].grab_focus();
            alCambiar(j);
            return true;
        });
        b.add_controller(teclas);
    });
    pon(cual);
}
