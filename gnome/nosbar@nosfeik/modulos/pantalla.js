import Gio from 'gi://Gio';
import GLib from 'gi://GLib';

import * as Main from 'resource:///org/gnome/shell/ui/main.js';
import {InjectionManager} from 'resource:///org/gnome/shell/extensions/extension.js';
import {ModalDialog} from 'resource:///org/gnome/shell/ui/modalDialog.js';
import {loadInterfaceXML} from 'resource:///org/gnome/shell/misc/fileUtils.js';

import {despues} from './fondo.js';

const ColorProxy = Gio.DBusProxy.makeProxyWrapper(loadInterfaceXML('org.gnome.SettingsDaemon.Color'));

// Tema, acento, fondo, luz nocturna y brillo. El que manda es GNOME: aquí se le cuenta a Rust
// cómo están (temas `tema`, `fondo`, `luz` y `brillo`, cada que cambian, sin importar quién) y
// se escribe lo que él pide. Los monitores los lleva Rust directo con Mutter; de este lado nada
// más se contesta el diálogo de GNOME cuando el cambio ya se confirmó en la barra.
export default class Pantalla {
    constructor(ext) {
        this._ext = ext;
        this._pendientes = new Set();
        this._iface = new Gio.Settings({schema_id: 'org.gnome.desktop.interface'});
        this._fondo = new Gio.Settings({schema_id: 'org.gnome.desktop.background'});
        this._luz = new Gio.Settings({schema_id: 'org.gnome.settings-daemon.plugins.color'});

        const tema = () => this._avisar('tema');
        this._iface.connectObject('changed::accent-color', tema, 'changed::color-scheme', () => {
            this._ponerGtk();
            tema();
        }, this);
        const fondo = () => this._avisar('fondo');
        this._fondo.connectObject('changed::picture-uri', fondo, 'changed::picture-uri-dark', fondo, this);
        this._luz.connectObject('changed', () => this._avisar('luz'), this);
        this._color = new ColorProxy(Gio.DBus.session, 'org.gnome.SettingsDaemon.Color', '/org/gnome/SettingsDaemon/Color',
            // Puede contestar ya después de `destroy()`.
            () => this._ext && this._avisar('luz'), null, Gio.DBusProxyFlags.DO_NOT_AUTO_START);
        this._color.connectObject('g-properties-changed', () => this._avisar('luz'), this);
        global.backend.get_monitor_manager().connectObject('notify::night-light-supported', () => this._avisar('luz'), this);
        // La escala global se crea y se quita según haya o no un panel con brillo.
        Main.brightnessManager.connectObject('changed', () => this._escala(), this);
        this._escala();

        this._parches = new InjectionManager();
        const p = ext.puente;
        p.atender('tema.poner', ({oscuro, acento}) => {
            if (oscuro !== undefined && oscuro !== this._oscuro()) {
                // El mismo fundido de toda la pantalla que hace el botón de GNOME.
                Main.layoutManager.screenTransition.run();
                this._iface.set_string('color-scheme', oscuro ? 'prefer-dark' : 'prefer-light');
            }
            if (acento !== undefined)
                despues('acento', () => this._iface?.set_string('accent-color', acento));
        });
        p.atender('tema.gtk', temas => {
            this._gtk = temas;
            this._ponerGtk();
        });
        p.atender('fondo.poner', ({uri, oscuro = uri}) => {
            this._fondo.set_string('picture-uri', uri);
            this._fondo.set_string('picture-uri-dark', oscuro);
            if (this._fondo.get_string('picture-options') === 'none')
                this._fondo.set_string('picture-options', 'zoom');
        });
        p.atender('luz.poner', cambio => this._ponerLuz(cambio));
        p.atender('brillo.poner', ({nivel, callado}) => this._brillo(e => (e.value = nivel / 100), callado));
        p.atender('brillo.paso', ({sube}) => this._brillo(e => sube ? e.stepUp() : e.stepDown(), false));
        p.atender('monitores.aceptar', () => this._aceptarMonitores());

        for (const t of ['tema', 'fondo', 'luz'])
            this._avisar(t);
    }

    // Varios cambios seguidos salen juntos.
    _avisar(que) {
        this._pendientes.add(que);
        this._idle ||= GLib.idle_add(GLib.PRIORITY_DEFAULT, () => {
            this._idle = 0;
            const lista = [...this._pendientes];
            this._pendientes.clear();
            for (const t of lista)
                this._ext.puente.publicar(t, this[`_${t}Datos`]());
            return GLib.SOURCE_REMOVE;
        });
    }

    _oscuro() {
        return this._iface.get_string('color-scheme') === 'prefer-dark';
    }

    // GTK3 no sabe de claro y oscuro: lo que siguen sus apps abiertas es el nombre del tema, así que
    // hay uno por modo. Los escribe la barra (services/windows/theme.rs), que avisa cuando ya están.
    _ponerGtk() {
        const nombre = this._gtk?.[this._oscuro() ? 'oscuro' : 'claro'];
        if (nombre && nombre !== this._iface.get_string('gtk-theme'))
            this._iface.set_string('gtk-theme', nombre);
    }

    _temaDatos() {
        return {oscuro: this._oscuro(), acento: this._iface.get_string('accent-color')};
    }

    _fondoDatos() {
        return {claro: this._fondo.get_string('picture-uri'), oscuro: this._fondo.get_string('picture-uri-dark')};
    }

    // gsd toma un horario que empieza y acaba a la misma hora como el día completo: así se dice
    // "siempre". El horario que había se guarda aparte y regresa al salir de ahí.
    _siempre() {
        return this._luz.get_double('night-light-schedule-from') === this._luz.get_double('night-light-schedule-to');
    }

    _horario() {
        if (this._siempre())
            return this._ext.settings.get_value('luz-horario').deepUnpack();
        return ['from', 'to'].map(k => this._luz.get_double(`night-light-schedule-${k}`));
    }

    _luzDatos() {
        const s = this._luz;
        const [desde, hasta] = this._horario();
        let modo = 'schedule';
        if (!s.get_boolean('night-light-enabled'))
            modo = 'off';
        else if (s.get_boolean('night-light-schedule-automatic'))
            modo = 'auto';
        else if (this._siempre())
            modo = 'on';
        return {
            modo, desde, hasta,
            temp: s.get_uint('night-light-temperature'),
            activa: this._color.NightLightActive ?? false,
            hay: global.backend.get_monitor_manager().night_light_supported,
        };
    }

    _ponerLuz({modo, temp, desde, hasta}) {
        const s = this._luz;
        if (temp !== undefined)
            s.set_uint('night-light-temperature', temp);
        const antes = this._horario();
        const horario = [desde ?? antes[0], hasta ?? antes[1]];
        modo ??= this._luzDatos().modo;
        this._ext.settings.set_value('luz-horario', new GLib.Variant('(dd)', horario));
        s.set_double('night-light-schedule-from', horario[0]);
        s.set_double('night-light-schedule-to', modo === 'on' ? horario[0] : horario[1]);
        s.set_boolean('night-light-schedule-automatic', modo === 'auto');
        s.set_boolean('night-light-enabled', modo !== 'off');
    }

    _escala() {
        this._global?.disconnectObject(this);
        this._global = Main.brightnessManager.globalScale;
        this._global?.connectObject('notify::value', () => this._avisar('brillo'), this);
        this._avisar('brillo');
    }

    _brilloDatos() {
        return this._global ? {nivel: Math.round(this._global.value * 100)} : null;
    }

    // `callado`: sin el aviso en pantalla (se está arrastrando un control).
    _brillo(fn, callado) {
        const bm = Main.brightnessManager;
        if (!bm.globalScale)
            throw new Error('no hay una pantalla con brillo');
        if (callado)
            bm._showOSD = () => {};
        try {
            fn(bm.globalScale);
        } finally {
            if (callado)
                delete bm._showOSD;
        }
    }

    // El diálogo de GNOME para conservar los monitores se contesta solo si aparece en los
    // siguientes 5 s. Su clase no se exporta: se reconoce por el `shellwm` que lleva.
    _aceptarMonitores() {
        this._dejarDeAceptar();
        const yo = this;
        this._parches.overrideMethod(ModalDialog.prototype, 'open', original => function (...args) {
            if (!this._wm?.complete_display_change)
                return original.call(this, ...args);
            yo._dejarDeAceptar();
            this._onSuccess();
            this.destroy();
            return true;
        });
        this._espera = GLib.timeout_add_seconds(GLib.PRIORITY_DEFAULT, 5, () => {
            this._espera = 0;
            this._parches.clear();
            return GLib.SOURCE_REMOVE;
        });
    }

    _dejarDeAceptar() {
        if (this._espera)
            GLib.source_remove(this._espera);
        this._espera = 0;
        this._parches.clear();
    }

    destroy() {
        if (this._idle)
            GLib.source_remove(this._idle);
        this._dejarDeAceptar();
        for (const m of ['tema.poner', 'tema.gtk', 'fondo.poner', 'luz.poner', 'brillo.poner', 'brillo.paso', 'monitores.aceptar'])
            this._ext.puente.dejar(m);
        global.backend.get_monitor_manager().disconnectObject(this);
        this._global?.disconnectObject(this);
        Main.brightnessManager.disconnectObject(this);
        for (const o of [this._iface, this._fondo, this._luz, this._color])
            o.disconnectObject(this);
        this._iface = this._fondo = this._luz = this._color = this._global = this._ext = null;
    }
}
