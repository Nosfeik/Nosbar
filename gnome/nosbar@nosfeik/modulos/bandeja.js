import GLib from 'gi://GLib';

import * as Main from 'resource:///org/gnome/shell/ui/main.js';

const ESPERA = 3;

// Un clic en un ícono de la bandeja: la app no recibió ese clic, así que Mutter no la dejaría
// pasar al frente. Aquí se le da un token, y si lo ignora (o abre su ventana sin él) se activa
// la ventana de ese proceso que pida atención.
export default class Bandeja {
    constructor(ext) {
        this._ext = ext;
        ext.puente.atender('bandeja.token', ({pid}) => this._token(pid));
    }

    destroy() {
        this._soltar();
        this._ext.puente.dejar('bandeja.token');
        this._ext = null;
    }

    _token(pid) {
        this._soltar();
        if (pid) {
            const suya = v => v.get_pid() === pid;
            global.display.connectObject(
                'window-demands-attention', (_d, v) => suya(v) && this._activar(v),
                'window-created', (_d, v) => suya(v) && this._activar(v),
                this);
            this._espera = GLib.timeout_add_seconds(GLib.PRIORITY_DEFAULT, ESPERA, () => {
                this._espera = 0;
                this._soltar();
                return GLib.SOURCE_REMOVE;
            });
        }
        return global.create_app_launch_context(0, -1).get_startup_notify_id(null, []);
    }

    _activar(ventana) {
        this._soltar();
        Main.activateWindow(ventana);
    }

    _soltar() {
        global.display.disconnectObject(this);
        if (this._espera)
            GLib.source_remove(this._espera);
        this._espera = 0;
    }
}
