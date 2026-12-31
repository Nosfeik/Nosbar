import Gio from 'gi://Gio';
import GLib from 'gi://GLib';

// Los atajos de GNOME, los personalizados y los nuestros en una sola lista: leerlos, ver con
// quién chocan y cambiarlos. Nada de la shell porque también lo corre gjs afuera de ella
// (gnome/atajos.js). Un id es grupo/llave, y el de un personalizado personal/ruta.

const MEDIOS = 'org.gnome.settings-daemon.plugins.media-keys';
const GRUPOS = [
    ['shell', 'org.gnome.shell.keybindings'],
    ['wm', 'org.gnome.desktop.wm.keybindings'],
    ['mutter', 'org.gnome.mutter.keybindings'],
    ['wayland', 'org.gnome.mutter.wayland.keybindings'],
    ['medios', MEDIOS],
    ['ibus', 'org.freedesktop.ibus.panel.emoji'],
];
const LISTAS = 'custom-keybindings';
// Los del mosaico nada más cuentan con el modo prendido, que es cuando hay algo en `mosaico-prestado`.
const MOSAICO = 'mosaico-';
const PRESTADO = 'mosaico-prestado';
// Sigue en el esquema para las sesiones que traen el código de antes, pero ya no abre nada.
const VIEJO = 'tmux';

const MODIFICADORES = {
    shift: 's', control: 'c', ctrl: 'c', ctl: 'c', primary: 'c', alt: 'a', mod1: 'a', super: 'w', mod4: 'w',
};

// La misma combinación escrita de cualquier forma: <Primary><Shift>A y <shift><ctrl>a.
export function normal(tecla) {
    const mods = new Set();
    const letra = tecla.replace(/<([^>]+)>/g, (_, m) => {
        mods.add(MODIFICADORES[m.toLowerCase()] ?? m.toLowerCase());
        return '';
    });
    return letra ? `${[...mods].sort().join('')}|${letra.toLowerCase()}` : '';
}

export class Atajos {
    constructor(nuestros) {
        const fuente = Gio.SettingsSchemaSource.get_default();
        this._grupos = new Map([['nuestros', nuestros]]);
        for (const [grupo, esquema] of GRUPOS) {
            if (fuente.lookup(esquema, true))
                this._grupos.set(grupo, new Gio.Settings({schema_id: esquema}));
        }
        this._personales = new Map();
        this._leerPersonales();
    }

    _leerPersonales() {
        const rutas = this._grupos.get('medios')?.get_strv(LISTAS) ?? [];
        for (const ruta of this._personales.keys()) {
            if (!rutas.includes(ruta))
                this._personales.delete(ruta);
        }
        for (const ruta of rutas) {
            if (this._personales.has(ruta))
                continue;
            const s = new Gio.Settings({schema_id: `${MEDIOS}.custom-keybinding`, path: ruta});
            this._personales.set(ruta, s);
            if (this._aviso)
                s.connectObject('changed', ...this._aviso);
        }
    }

    // [settings, llave] de un id.
    _donde(id) {
        const corte = id.indexOf('/');
        const [grupo, llave] = [id.slice(0, corte), id.slice(corte + 1)];
        const personal = grupo === 'personal' ? this._personales.get(llave) : null;
        if (personal)
            return [personal, 'binding'];
        const s = this._grupos.get(grupo);
        if (llave === LISTAS || !s?.settings_schema.has_key(llave) || s.settings_schema.get_key(llave).get_value_type().dup_string() !== 'as')
            throw new Error(`no hay ${id}`);
        return [s, llave];
    }

    teclas(id) {
        const [s, llave] = this._donde(id);
        return (llave === 'binding' ? [s.get_string(llave)] : s.get_strv(llave)).filter(t => t && t !== 'disabled');
    }

    poner(id, teclas) {
        const [s, llave] = this._donde(id);
        if (llave === 'binding')
            s.set_string(llave, teclas[0] ?? '');
        else
            s.set_strv(llave, teclas);
    }

    // Lo que hay en dconf como texto, o null si es el valor de fábrica.
    crudo(id) {
        const [s, llave] = this._donde(id);
        return s.get_user_value(llave)?.print(true) ?? null;
    }

    regresar(id, crudo, leer) {
        const [s, llave] = this._donde(id);
        if (crudo === null)
            s.reset(llave);
        else
            s.set_value(llave, leer(s.settings_schema.get_key(llave).get_value_type(), crudo));
    }

    restablecer(id) {
        const [s, llave] = this._donde(id);
        s.reset(llave);
    }

    // Todos, también los que no tienen teclas: los nuestros, los personalizados y los de GNOME.
    lista() {
        this._leerPersonales();
        const todos = [];
        const sinMosaico = !this._grupos.get('nuestros').get_string(PRESTADO);
        for (const [grupo, s] of this._grupos) {
            for (const llave of s.settings_schema.list_keys().sort()) {
                if (grupo === 'nuestros' && (llave === VIEJO || sinMosaico && llave.startsWith(MOSAICO)))
                    continue;
                const id = `${grupo}/${llave}`;
                const info = s.settings_schema.get_key(llave);
                if (llave === LISTAS || info.get_value_type().dup_string() !== 'as')
                    continue;
                todos.push({id, nombre: info.get_summary() || llave, teclas: this.teclas(id), fijo: llave.endsWith('-static')});
            }
            if (grupo === 'nuestros') {
                for (const [ruta, p] of this._personales) {
                    const id = `personal/${ruta}`;
                    todos.push({id, nombre: p.get_string('name') || p.get_string('command'), teclas: this.teclas(id)});
                }
            }
        }
        return todos;
    }

    // Quién más usa esa tecla.
    choques(tecla, id, lista = this.lista()) {
        const n = normal(tecla);
        return lista.filter(a => a.id !== id && a.teclas.some(t => normal(t) === n));
    }

    quitar(id, tecla) {
        const n = normal(tecla);
        this.poner(id, this.teclas(id).filter(t => normal(t) !== n));
    }

    // Cambia la primera tecla de un atajo y conserva las demás. Sin tecla, lo deja sin ninguna.
    asignar(id, tecla) {
        const n = tecla ? normal(tecla) : '';
        const otras = this.teclas(id).slice(1).filter(t => normal(t) !== n);
        this.poner(id, tecla ? [tecla, ...otras] : []);
    }

    alCambiar(fn, dueno) {
        this._aviso = [fn, dueno];
        for (const s of [...this._grupos.values(), ...this._personales.values()])
            s.connectObject('changed', fn, dueno);
    }

    soltar(dueno) {
        this._aviso = null;
        for (const s of [...this._grupos.values(), ...this._personales.values()])
            s.disconnectObject(dueno);
    }
}

// ------------------------------------------------------------ lo que pide el mosaico

const leer = (tipo, texto) => GLib.Variant.parse(tipo, texto, null, null);
// Con el mosaico, llevar una ventana a la orilla no la parte a la mitad.
const ORILLAS = ['org.gnome.mutter', 'edge-tiling', 'false'];

// Le quita a los demás las teclas del mosaico. Primero anota lo que había, para poder regresarlo
// aunque la sesión se caiga a la mitad.
export function pedir(nuestros) {
    devolver(nuestros);
    nuestros.set_string(PRESTADO, '{}');
    const atajos = new Atajos(nuestros);
    const lista = atajos.lista();
    const chocan = lista.filter(a => a.id.startsWith(`nuestros/${MOSAICO}`)).flatMap(a => a.teclas.flatMap(tecla =>
        atajos.choques(tecla, a.id, lista).filter(o => !o.id.startsWith('nuestros/')).map(({id}) => [id, tecla])));
    const teclas = Object.fromEntries(chocan.map(([id]) => [id, {antes: atajos.crudo(id)}]));
    const [esquema, llave, valor] = ORILLAS;
    const mutter = new Gio.Settings({schema_id: esquema});
    const orillas = {antes: mutter.get_user_value(llave)?.print(true) ?? null};
    const anotar = () => nuestros.set_string(PRESTADO, JSON.stringify({teclas, orillas}));
    anotar();
    for (const [id, tecla] of chocan) {
        atajos.quitar(id, tecla);
        teclas[id].puesto = atajos.crudo(id);
    }
    mutter.set_value(llave, leer(null, valor));
    orillas.puesto = mutter.get_user_value(llave)?.print(true) ?? null;
    anotar();
}

// Lo que haya cambiado después se queda como esté.
export function devolver(nuestros) {
    const anotado = nuestros.get_string(PRESTADO);
    if (!anotado)
        return;
    const {teclas = {}, orillas} = JSON.parse(anotado);
    const atajos = new Atajos(nuestros);
    const igual = (puesto, hay) => puesto === undefined || puesto === hay;
    for (const [id, {antes, puesto}] of Object.entries(teclas)) {
        try {
            if (igual(puesto, atajos.crudo(id)))
                atajos.regresar(id, antes, leer);
        } catch (e) {
            // Un atajo personalizado que ya no está.
            console.warn(`nosbar: ${id}: ${e.message}`);
        }
    }
    const [esquema, llave] = ORILLAS;
    const mutter = new Gio.Settings({schema_id: esquema});
    if (orillas && igual(orillas.puesto, mutter.get_user_value(llave)?.print(true) ?? null)) {
        if (orillas.antes === null)
            mutter.reset(llave);
        else
            mutter.set_value(llave, leer(null, orillas.antes));
    }
    nuestros.reset(PRESTADO);
}

// ------------------------------------------------- los espacios por monitor (reparto.js)

const EN_EL_PRINCIPAL = ['org.gnome.mutter', 'workspaces-only-on-primary'];
const MONITORES = 'espacios-prestado';

// Mutter tiene que dejar que las ventanas de los demás monitores sean de un espacio.
export function pedirMonitores(nuestros) {
    const [esquema, llave] = EN_EL_PRINCIPAL;
    const mutter = new Gio.Settings({schema_id: esquema});
    if (!nuestros.get_string(MONITORES))
        nuestros.set_string(MONITORES, JSON.stringify({antes: mutter.get_user_value(llave)?.print(true) ?? null}));
    mutter.set_boolean(llave, false);
}

// Regresa cómo quedó. Si alguien lo prendió después, así se queda.
export function devolverMonitores(nuestros) {
    const [esquema, llave] = EN_EL_PRINCIPAL;
    const mutter = new Gio.Settings({schema_id: esquema});
    const anotado = nuestros.get_string(MONITORES);
    if (anotado) {
        const {antes} = JSON.parse(anotado);
        if (antes === null)
            mutter.reset(llave);
        else if (!mutter.get_boolean(llave))
            mutter.set_value(llave, leer(null, antes));
        nuestros.reset(MONITORES);
    }
    return mutter.get_boolean(llave);
}
