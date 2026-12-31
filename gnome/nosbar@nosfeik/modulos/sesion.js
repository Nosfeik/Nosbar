import Gio from 'gi://Gio';
import GLib from 'gi://GLib';
import St from 'gi://St';

import * as Main from 'resource:///org/gnome/shell/ui/main.js';

// Lo que ya se confirmó en la barra -> el tipo con que gnome-session abre el diálogo de GNOME y
// la señal con que espera la respuesta.
const CONFIRMADO = {
    logout: [0, 'ConfirmedLogout'],
    poweroff: [1, 'ConfirmedShutdown'],
    reboot: [2, 'ConfirmedReboot'],
};
const VIGENCIA = 10;
const INHIBE_SALIR = 1;

// Llegan todos los inhibidores, también los de un video o la cafeína, que nada más piden no
// dormir. Uno que no contesta cuenta como que sí impide.
async function alguienImpide(rutas) {
    const impiden = await Promise.all(rutas.map(ruta => new Promise(res => {
        Gio.DBus.session.call('org.gnome.SessionManager', ruta, 'org.gnome.SessionManager.Inhibitor', 'GetFlags',
            null, new GLib.VariantType('(u)'), Gio.DBusCallFlags.NONE, 1000, null, (bus, r) => {
                try {
                    res((bus.call_finish(r).deepUnpack()[0] & INHIBE_SALIR) !== 0);
                } catch {
                    res(true);
                }
            });
    })));
    return impiden.includes(true);
}

// Cerrar sesión sin preguntar dos veces, inactividad y las animaciones del modo juego.
export default class Sesion {
    constructor(ext) {
        this._ext = ext;
        this._idle = new Gio.Settings({schema_id: 'org.gnome.desktop.session'});
        this._bloqueo = new Gio.Settings({schema_id: 'org.gnome.desktop.screensaver'});
        this._idle.connectObject('changed::idle-delay', () => this._contar(), this);
        this._bloqueo.connectObject('changed', () => this._contar(), this);
        ext.puente.connectObject('murio', () => this._juego(false), this);
        ext.puente.atender('sesion.confirmado', ({que}) => this._confirmado(que));
        ext.puente.atender('sesion.inactividad', a => this._poner(a));
        ext.puente.atender('sesion.juego', ({on}) => this._juego(on));
        this._parchar();
        if (GLib.getenv('NOSBAR_HEADLESS_TEST') === '1')
            this._cuidarSesionReal();
        this._contar();
    }

    // gnome-session siempre abre su diálogo para apagar y reiniciar. Si ya se confirmó en la
    // barra se contesta solo; con una app que pide no cerrar sí sale, porque eso no se sabía.
    _parchar() {
        const dialogo = this._dialogo = Main.endSessionDialog;
        if (!dialogo)
            return;
        const original = dialogo.OpenAsync;
        dialogo.OpenAsync = async (parametros, invocacion) => {
            const [tipo, , , inhibidores] = parametros;
            const listo = this._listo;
            this._listo = null;
            if (!listo || listo.tipo !== tipo || GLib.get_monotonic_time() > listo.hasta || await alguienImpide(inhibidores)) {
                original.call(dialogo, parametros, invocacion);
                return;
            }
            invocacion.return_value(null);
            // gnome-session escucha la respuesta hasta que Open regresa.
            this._respuesta = GLib.timeout_add(GLib.PRIORITY_DEFAULT, 150, () => {
                this._respuesta = 0;
                dialogo._dbusImpl.emit_signal(listo.senal, null);
                return GLib.SOURCE_REMOVE;
            });
        };
    }

    _confirmado(que) {
        const [tipo, senal] = CONFIRMADO[que] ?? [];
        if (!senal)
            throw new Error(`no hay ${que}`);
        this._listo = {tipo, senal, hasta: GLib.get_monotonic_time() + VIGENCIA * 1e6};
    }

    _contar() {
        this._ext.puente.publicar('sesion.inactividad', {
            idle: this._idle.get_uint('idle-delay'),
            espera: this._bloqueo.get_uint('lock-delay'),
            bloquea: this._bloqueo.get_boolean('lock-enabled'),
        });
    }

    _poner({idle, espera, bloquea}) {
        if (idle !== undefined)
            this._idle.set_uint('idle-delay', idle);
        if (espera !== undefined)
            this._bloqueo.set_uint('lock-delay', espera);
        if (bloquea !== undefined)
            this._bloqueo.set_boolean('lock-enabled', bloquea);
    }

    // No toca enable-animations: si la extensión se va, GNOME vuelve solo a como estaba.
    _juego(on) {
        if (!!on === !!this._sinAnimar)
            return;
        this._sinAnimar = !!on;
        const st = St.Settings.get();
        if (on)
            st.inhibit_animations();
        else
            st.uninhibit_animations();
    }

    // Una sesión de prueba sin pantalla le habla al logind de verdad: al bloquearla marcaría
    // como bloqueada la sesión del usuario, y se bloquearía cuando él bloquee la suya.
    _cuidarSesionReal() {
        if (!Main.screenShield)
            return;
        Object.defineProperty(Main.screenShield, '_loginSession', {configurable: true, get: () => null, set() {}});
    }

    destroy() {
        this._juego(false);
        if (this._respuesta)
            GLib.source_remove(this._respuesta);
        if (this._dialogo)
            delete this._dialogo.OpenAsync;
        for (const m of ['sesion.confirmado', 'sesion.inactividad', 'sesion.juego'])
            this._ext.puente.dejar(m);
        this._ext.puente.disconnectObject(this);
        this._idle.disconnectObject(this);
        this._bloqueo.disconnectObject(this);
        this._ext = this._idle = this._bloqueo = this._dialogo = this._listo = null;
    }
}
