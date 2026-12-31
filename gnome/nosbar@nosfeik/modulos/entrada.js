import Clutter from 'gi://Clutter';
import Gio from 'gi://Gio';
import GLib from 'gi://GLib';

import {getInputSourceManager} from 'resource:///org/gnome/shell/ui/status/keyboard.js';

// Cómo se llama en nosbar cada distribución: us(intl) es us+intl de GNOME, y las de ibus
// se quedan con su nombre.
const aCodigo = (tipo, id) => tipo === 'xkb' ? id.replace(/^([^+]+)\+(.+)$/, '$1($2)') : id;
const aFuente = codigo => ['xkb', codigo.replace(/^([^(]+)\((.+)\)$/, '$1+$2')];

const MAX = 4;

// Distribuciones, Bloq Mayús y los ajustes de teclado y touchpad. Lo que vale es lo que tiene
// GNOME: aquí nada más se lee, y se escribe cuando lo piden desde la barra.
export default class Entrada {
    constructor(ext) {
        this._ext = ext;
        this._fuentes = new Gio.Settings({schema_id: 'org.gnome.desktop.input-sources'});
        this._teclado = new Gio.Settings({schema_id: 'org.gnome.desktop.peripherals.keyboard'});
        this._touchpad = new Gio.Settings({schema_id: 'org.gnome.desktop.peripherals.touchpad'});
        this._gestor = getInputSourceManager();
        this._seat = global.stage.get_context().get_backend().get_default_seat();
        this._mapa = this._seat.get_keymap();

        const estado = () => this._pronto('_estado');
        const ajustes = () => this._pronto('_ajustes');
        for (const [obj, senal, fn] of [
            [this._gestor, 'sources-changed', estado],
            [this._gestor, 'current-source-changed', estado],
            [this._mapa, 'state-changed', estado],
            [this._fuentes, 'changed::xkb-options', ajustes],
            [this._teclado, 'changed', ajustes],
            [this._touchpad, 'changed', ajustes],
            [this._seat, 'device-added', ajustes],
            [this._seat, 'device-removed', ajustes],
        ])
            obj.connectObject(senal, fn, this);

        const p = ext.puente;
        p.atender('teclado.activar', ({i}) => this._activar(i));
        p.atender('teclado.siguiente', () => this._siguiente());
        p.atender('teclado.lista', a => this._lista(a));
        p.atender('entrada.poner', a => this._poner(a));
        this._estado();
        this._ajustes();
    }

    // Varias señales llegan juntas (agregar una distribución son tres): se cuenta una vez.
    _pronto(que) {
        this._ids ??= new Map();
        if (this._ids.has(que))
            return;
        this._ids.set(que, GLib.idle_add(GLib.PRIORITY_DEFAULT, () => {
            this._ids.delete(que);
            this[que]();
            return GLib.SOURCE_REMOVE;
        }));
    }

    _estado() {
        const fuentes = Object.values(this._gestor.inputSources).sort((a, b) => a.index - b.index);
        const actual = this._gestor.currentSource;
        this._ext.puente.publicar('entrada.teclado', {
            layouts: fuentes.map(f => ({code: aCodigo(f.type, f.id), name: f.displayName, i: f.index})),
            actual: actual ? actual.index : 0,
            caps: this._mapa.get_caps_lock_state(),
            num: this._mapa.get_num_lock_state(),
        });
    }

    _ajustes() {
        const raton = this._seat.list_devices().find(d => d.get_device_type() === Clutter.InputDeviceType.TOUCHPAD_DEVICE);
        this._ext.puente.publicar('entrada.ajustes', {
            opciones: this._fuentes.get_strv('xkb-options'),
            delay: this._teclado.get_uint('delay'),
            intervalo: this._teclado.get_uint('repeat-interval'),
            touchpad: raton ? {
                name: raton.get_device_name(),
                tap: this._touchpad.get_boolean('tap-to-click'),
                natural: this._touchpad.get_boolean('natural-scroll'),
                speed: this._touchpad.get_double('speed'),
            } : null,
        });
    }

    _activar(i) {
        const fuente = this._gestor.inputSources[i];
        if (!fuente)
            throw new Error('no hay esa distribución');
        fuente.activate(true);
    }

    _siguiente() {
        const indices = Object.keys(this._gestor.inputSources).map(Number).sort((a, b) => a - b);
        if (indices.length < 2)
            return;
        const en = indices.indexOf(this._gestor.currentSource?.index ?? -1);
        this._activar(indices[(en + 1) % indices.length]);
    }

    // Cambia la lista de GNOME. {poner: [códigos]} deja esas y conserva las de ibus.
    _lista({agregar, quitar, subir, poner}) {
        const lista = this._fuentes.get_value('sources').deepUnpack();
        const igual = (a, b) => a[0] === b[0] && a[1] === b[1];
        if (agregar !== undefined) {
            const nueva = aFuente(agregar);
            if (nueva[0] === 'xkb' && !this._gestor._xkbInfo.get_layout_info(nueva[1])[0])
                throw new Error('no hay esa distribución');
            if (lista.length < MAX && !lista.some(f => igual(f, nueva)))
                lista.push(nueva);
        } else if (quitar !== undefined) {
            if (lista.length > 1)
                lista.splice(quitar, 1);
        } else if (subir > 0 && subir < lista.length) {
            [lista[subir - 1], lista[subir]] = [lista[subir], lista[subir - 1]];
        } else if (poner?.length) {
            const otras = lista.filter(([tipo]) => tipo !== 'xkb');
            lista.splice(0, lista.length, ...poner.map(aFuente), ...otras);
        }
        this._fuentes.set_value('sources', new GLib.Variant('a(ss)', lista));
    }

    // Nada más las llaves que vengan.
    _poner({opciones, delay, intervalo, tap, natural, speed}) {
        if (opciones !== undefined)
            this._fuentes.set_strv('xkb-options', opciones);
        if (delay !== undefined)
            this._teclado.set_uint('delay', delay);
        if (intervalo !== undefined)
            this._teclado.set_uint('repeat-interval', intervalo);
        if (tap !== undefined)
            this._touchpad.set_boolean('tap-to-click', tap);
        if (natural !== undefined)
            this._touchpad.set_boolean('natural-scroll', natural);
        if (speed !== undefined)
            this._touchpad.set_double('speed', speed);
    }

    destroy() {
        for (const id of this._ids?.values() ?? [])
            GLib.source_remove(id);
        for (const obj of [this._gestor, this._mapa, this._fuentes, this._teclado, this._touchpad, this._seat])
            obj.disconnectObject(this);
        for (const m of ['teclado.activar', 'teclado.siguiente', 'teclado.lista', 'entrada.poner'])
            this._ext.puente.dejar(m);
        this._ext = this._gestor = this._mapa = this._seat = null;
        this._fuentes = this._teclado = this._touchpad = null;
    }
}
