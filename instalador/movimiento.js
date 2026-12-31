// Movimiento con el reloj de cuadros de GTK, sin más bibliotecas. Sin animaciones en el sistema (o
// con menos movimiento) todo llega de una vez a donde iba.
import Gtk from 'gi://Gtk?version=4.0';

export const sale = t => 1 - (1 - t) ** 3;
// La de la barra (ui/morph.rs): frena suave y se pasa tantito.
export const rebota = t => {
    const u = 1 - t;
    return 1 - u ** 4 + 1.4 * u ** 3 * (1 - u) ** 2;
};
export const entre = (a, b, t) => a + (b - a) * t;
export const tope = (v, a = 0, b = 1) => Math.min(b, Math.max(a, v));

export function quieto() {
    const s = Gtk.Settings.get_default();
    return !s.gtk_enable_animations || s.gtk_interface_reduced_motion === Gtk.ReducedMotion?.REDUCE;
}

// Lleva un número de 0 a 1 en el tiempo que se le diga, de uno en uno.
export class Movimiento {
    constructor(widget) {
        this._widget = widget;
    }

    // cada(valor, tiempo) en cada cuadro; se cumple al llegar (true) o si otro lo interrumpe (false).
    ir(cada, {ms = 240, curva = sale, espera = 0} = {}) {
        this.parar();
        if (quieto() || !this._widget.get_mapped()) {
            cada(1, 1);
            return Promise.resolve(true);
        }
        cada(curva(0), 0);
        return new Promise(fin => {
            this._fin = fin;
            let empezo = 0;
            this._id = this._widget.add_tick_callback((_w, reloj) => {
                empezo ||= reloj.get_frame_time();
                const t = tope(((reloj.get_frame_time() - empezo) / 1000 - espera) / ms);
                if (t < 1) {
                    cada(curva(t), t);
                    return true;
                }
                this._id = 0;
                this._fin = null;
                cada(1, 1);
                fin(true);
                return false;
            });
        });
    }

    parar() {
        if (this._id)
            this._widget.remove_tick_callback(this._id);
        this._id = 0;
        const fin = this._fin;
        this._fin = null;
        fin?.(false);
    }
}
