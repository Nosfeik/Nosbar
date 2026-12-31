// Los colores del notch de nosbar (shell/src/views/notch/kit.rs y theme.rs), en claro y en oscuro.
// Salen de aquí y no del tema de GTK, para que se vea igual en cualquier escritorio.
import Gdk from 'gi://Gdk?version=4.0';
import Gio from 'gi://Gio';
import GLib from 'gi://GLib';
import Gtk from 'gi://Gtk?version=4.0';

const TONOS = {
    oscuro: {
        mesa: '#1d1e21', fondo: '#000000', tarjeta: '#161718', boton: '#242528', encima: '#323438', linea: '#2a2b2f',
        texto: '#dce2ec', texto2: '#8a94b0', texto3: '#5a6178', rojo: '#ff5470', amarillo: '#fde293', sobre: '#08111f',
    },
    claro: {
        mesa: '#dfe2e8', fondo: '#ffffff', tarjeta: '#eff1f4', boton: '#e0e3e9', encima: '#d2d6de', linea: '#d5d9e0',
        texto: '#17191d', texto2: '#555d73', texto3: '#9aa1b3', rojo: '#c01c3f', amarillo: '#8a5d00', sobre: '#ffffff',
    },
};
// notch.accent: en oscuro y en claro.
const ACENTOS = {
    mono: ['#e9ebef', '#17191d'], blue: ['#60a5fa', '#2f6fe0'], teal: ['#3fd0bd', '#0b7d74'], green: ['#6fd98f', '#1a8042'],
    yellow: ['#f7cf5a', '#946500'], orange: ['#fb9f55', '#bd5005'], red: ['#ff7385', '#d32046'], pink: ['#f490c4', '#c2347e'],
    purple: ['#b79af7', '#7a4bd8'], slate: ['#9cabc0', '#56657c'],
};
export const COLORES = Object.keys(ACENTOS);

export const color = texto => {
    const c = new Gdk.RGBA();
    c.parse(texto);
    return c;
};

const APARIENCIA = 'org.freedesktop.appearance';
const PORTAL = ['org.freedesktop.portal.Desktop', '/org/freedesktop/portal/desktop', 'org.freedesktop.portal.Settings'];

export class Aspecto {
    // sinPreferencia: cómo se ve ese escritorio cuando no se ha escogido ni claro ni oscuro.
    constructor(pantalla, {sistema = 'blue', sinPreferencia = 'oscuro'} = {}) {
        this._sistema = sistema in ACENTOS ? sistema : 'blue';
        this._nadie = sinPreferencia;
        this._acento = 'system';
        this._oyen = [];
        this._css = new Gtk.CssProvider();
        const fijo = new Gtk.CssProvider();
        fijo.load_from_file(Gio.File.new_for_uri(import.meta.url).get_parent().get_child('estilo.css'));
        // Le gana al tema y al gtk.css de cada quien.
        for (const p of [fijo, this._css])
            Gtk.StyleContext.add_provider_for_display(pantalla, p, Gtk.STYLE_PROVIDER_PRIORITY_USER + 100);
        this._poner(this._deGtk() ?? this._deGSettings() ?? 'oscuro');
        this._delPortal();
    }

    alCambiar(fn) {
        this._oyen.push(fn);
    }

    get oscuro() {
        return this._modo === 'oscuro';
    }

    // El color de un acento por su nombre; 'system' es el del escritorio.
    acento(nombre) {
        return ACENTOS[nombre === 'system' ? this._sistema : nombre]?.[this.oscuro ? 0 : 1] ?? this.acento('system');
    }

    ponAcento(nombre) {
        this._acento = nombre;
        this._pinta();
    }

    _poner(modo) {
        if (modo === this._modo)
            return;
        this._modo = modo;
        this._pinta();
    }

    _pinta() {
        const tonos = {...TONOS[this._modo], acento: this.acento(this._acento)};
        this._css.load_from_string([
            `window { ${Object.entries(tonos).map(([k, v]) => `--${k}: ${v};`).join(' ')} }`,
            ...['system', ...COLORES].map(c => `.muestra.${c} { --suyo: ${this.acento(c)}; }`),
        ].join('\n'));
        this.tonos = Object.fromEntries(Object.entries(tonos).map(([k, v]) => [k, color(v)]));
        this._oyen.forEach(fn => fn());
    }

    // 1 oscuro, 2 claro, 0 sin preferencia: lo que dice el portal.
    _modoDe(n) {
        return {1: 'oscuro', 2: 'claro'}[n] ?? this._nadie;
    }

    _delPortal() {
        let bus;
        try {
            bus = Gio.DBus.session;
        } catch {
            return;
        }
        const [nombre, ruta, interfaz] = PORTAL;
        bus.signal_subscribe(nombre, interfaz, 'SettingChanged', ruta, APARIENCIA, Gio.DBusSignalFlags.NONE, (...a) => {
            const [, llave, valor] = a[5].deepUnpack();
            if (llave === 'color-scheme')
                this._poner(this._modoDe(valor.deepUnpack()));
        });
        bus.call(nombre, ruta, interfaz, 'ReadOne', new GLib.Variant('(ss)', [APARIENCIA, 'color-scheme']),
            new GLib.VariantType('(v)'), Gio.DBusCallFlags.NONE, 2000, null, (_b, r) => {
                try {
                    this._poner(this._modoDe(bus.call_finish(r).deepUnpack()[0].deepUnpack()));
                } catch {
                    // Sin portal: se queda lo que dijo GTK o GSettings, y se sigue si cambia.
                    this._gs?.connect('changed::color-scheme', () => this._poner(this._deGSettings()));
                }
            });
    }

    _deGtk() {
        const s = Gtk.Settings.get_default(), E = Gtk.InterfaceColorScheme;
        const v = s.gtk_interface_color_scheme;
        return E && {[E.DARK]: 'oscuro', [E.LIGHT]: 'claro', [E.DEFAULT]: this._nadie}[v] || null;
    }

    _deGSettings() {
        const id = 'org.gnome.desktop.interface';
        if (!Gio.SettingsSchemaSource.get_default()?.lookup(id, true)?.has_key('color-scheme'))
            return null;
        this._gs ??= new Gio.Settings({schema_id: id});
        return {'prefer-dark': 'oscuro', 'prefer-light': 'claro'}[this._gs.get_string('color-scheme')] ?? this._nadie;
    }
}
