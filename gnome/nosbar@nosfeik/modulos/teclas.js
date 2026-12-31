import Clutter from 'gi://Clutter';
import Gio from 'gi://Gio';
import GLib from 'gi://GLib';
import Meta from 'gi://Meta';
import Shell from 'gi://Shell';
import St from 'gi://St';

import * as Main from 'resource:///org/gnome/shell/ui/main.js';

import {taparHastaSoltar} from '../apretar.js';
import {Atajos} from '../atajos.js';

// Tecla del schema -> comando de nosbar.
const COMANDOS = {
    lanzador: ['toggle', 'app_launcher'],
    portapapeles: ['toggle', 'clipboard'],
    tablero: ['notch', 'dash'],
    avisos: ['toggle', 'quicksettings'],
    ajustes: ['settings', 'toggle'],
    apagado: ['toggle', 'powermenu'],
    emoji: ['notch', 'emoji'],
    fondos: ['toggle', 'wallpapers'],
    notas: ['notch', 'notes'],
    herramientas: ['notch', 'tools'],
    mosaico: ['tiling', 'toggle'],
    teclas: ['notch', 'keys'],
    barra: ['bar', 'toggle'],
};

const {ModifierType: Mod} = Clutter;
const SOLTAR = 10;
// Con Ctrl+Alt las F son del sistema (cambian de consola) y GNOME no las suelta.
const NO_SIRVE = /^(Shift|Control|Alt|Meta|Super|Hyper)_[LR]$|^ISO_|^(Caps|Num|Scroll)_Lock$|^Mode_switch$|Switch_VT_/;
// Sin Ctrl, Alt o Super nada más se aceptan teclas que no escriben.
const SUELTAS = /^(F\d+|XF86.*|Print|Pause|Scroll_Lock|Menu)$/;
// De dónde sale lo del mouse y de la tecla Super sola, que no son atajos para GNOME.
const RATON = [
    ['org.gnome.mutter', ['overlay-key', 'edge-tiling']],
    ['org.gnome.desktop.wm.preferences', ['mouse-button-modifier', 'resize-with-right-button']],
    ['org.gnome.desktop.interface', ['enable-hot-corners']],
];

// Los atajos de la barra, y la lista de todos para Ajustes, donde también se cambian.
export default class Teclas {
    constructor(ext) {
        this._ext = ext;
        for (const [tecla, palabras] of Object.entries(COMANDOS)) {
            Main.wm.addKeybinding(tecla, ext.settings, Meta.KeyBindingFlags.IGNORE_AUTOREPEAT,
                Shell.ActionMode.NORMAL | Shell.ActionMode.OVERVIEW, () => {
                    Main.overview.hide();
                    ext.puente.comando(...palabras);
                });
        }
        const p = ext.puente;
        p.atender('atajos.lista', () => this._contar());
        p.atender('atajos.capturar', a => this._capturar(a));
        p.atender('atajos.poner', ({id, tecla}) => this._poner(id, tecla));
        p.atender('atajos.reemplazar', () => this._reemplazar());
        p.atender('atajos.cancelar', () => {
            this._soltar();
            this._choque = null;
            this._contar();
        });
        p.atender('atajos.restablecer', ({id}) => this._atajos?.restablecer(id));
        p.atender('atajos.mudos', ({si}) => this._callar(si));
        p.connectObject('murio', () => {
            this._soltar();
            this._callar(false);
        }, this);
    }

    // Con la página de las teclas abierta, un atajo no hace nada: le llega a ella, que enseña cuál
    // es. Nada más mientras tenga el teclado, y las consolas (Ctrl+Alt+F3) siguen sirviendo.
    _callar(si) {
        const {window_manager: wm, display} = global;
        if (!si === !this._mudos)
            return;
        if (this._mudos) {
            wm.disconnect(this._mudos);
            this._mudos = 0;
            return;
        }
        this._mudos = wm.connect('filter-keybinding', (_wm, atajo) => {
            const nombre = atajo.get_name(), win = display.focus_window;
            if (Main.modalCount || nombre.startsWith('switch-to-session-') ||
                !this._ext.ventanas.mias.some(([w, {name}]) => w === win && name === 'notch'))
                return false;
            // De Super sola la página nada más ve cuando baja: Mutter se queda con el resto.
            if (nombre === 'overlay-key')
                this._ext.puente.avisar('atajos.super', true);
            return true;
        });
    }

    // Se leen hasta que Ajustes los pide.
    _contar() {
        if (!this._atajos) {
            this._atajos = new Atajos(this._ext.settings);
            this._atajos.alCambiar(() => this._pronto(), this);
            this._raton = new Map(RATON.map(([esquema, llaves]) => [new Gio.Settings({schema_id: esquema}), llaves]));
            for (const s of this._raton.keys())
                s.connectObject('changed', () => this._pronto(), this);
        }
        const todos = this._atajos.lista();
        const lista = fijo => todos.filter(a => !a.fijo === !fijo).map(({id, nombre, teclas}) => ({id, nombre, teclas}));
        this._ext.puente.publicar('atajos', {
            bindings: lista(false),
            // Las teclas que el teclado ya trae (volumen, música): Ajustes no las cambia.
            fijos: lista(true),
            raton: Object.fromEntries([...this._raton].flatMap(([s, llaves]) => llaves.map(l => [l, s.get_value(l).deepUnpack()]))),
            captura: this._captura?.id ?? null,
            choque: this._choque ?? null,
        });
    }

    _pronto() {
        this._idle ||= GLib.idle_add(GLib.PRIORITY_DEFAULT_IDLE, () => {
            this._idle = 0;
            this._contar();
            return GLib.SOURCE_REMOVE;
        });
    }

    // Se queda con el teclado hasta que llega una combinación que sirva. Escape o un clic lo
    // dejan como estaba y Retroceso lo deja sin tecla. base: lo que escribe cada tecla sin Shift
    // en la distribución de ahora, que aquí no hay cómo preguntarlo.
    _capturar({id, base}) {
        this._atajos ?? this._contar();
        this._atajos.teclas(id);
        this._soltar();
        this._choque = null;
        const capa = new St.Widget({reactive: true, width: global.stage.width, height: global.stage.height});
        Main.uiGroup.add_child(capa);
        const grab = Main.pushModal(capa, {actionMode: Shell.ActionMode.NONE});
        this._captura = {id, base: base ?? {}, capa, grab};
        capa.connect('key-press-event', (_, e) => {
            this._tecla(e);
            return Clutter.EVENT_STOP;
        });
        capa.connect('button-press-event', () => {
            taparHastaSoltar();
            this._terminar(null);
            return Clutter.EVENT_STOP;
        });
        this._captura.limite = GLib.timeout_add_seconds(GLib.PRIORITY_DEFAULT, SOLTAR, () => {
            this._captura.limite = 0;
            this._terminar(null);
            return GLib.SOURCE_REMOVE;
        });
        this._contar();
    }

    _tecla(e) {
        const estado = e.get_state();
        let mods = estado & (Mod.SHIFT_MASK | Mod.CONTROL_MASK | Mod.MOD1_MASK);
        if (estado & (Mod.SUPER_MASK | Mod.MOD4_MASK))
            mods |= Mod.SUPER_MASK;
        // Con Shift llega la mayúscula o el signo de arriba, y GNOME guarda la tecla sola.
        let sim = this._captura.base[e.get_key_code()] ?? Clutter.keyval_to_lower(e.get_key_symbol());
        if (sim === Clutter.KEY_ISO_Left_Tab)
            sim = Clutter.KEY_Tab;
        const nombre = Meta.accelerator_name(0, sim);
        if (!nombre || NO_SIRVE.test(nombre))
            return;
        if (!mods && sim === Clutter.KEY_Escape)
            this._terminar(null);
        else if (!mods && sim === Clutter.KEY_BackSpace)
            this._terminar('');
        else if (mods & ~Mod.SHIFT_MASK || SUELTAS.test(nombre))
            this._terminar(Meta.accelerator_name(mods, sim));
    }

    // null: no cambia nada.
    _terminar(tecla) {
        const id = this._captura?.id;
        this._soltar();
        if (id && tecla !== null)
            this._poner(id, tecla);
        this._contar();
    }

    // Con choque no cambia nada: Ajustes pregunta si se la quita al otro.
    _poner(id, tecla) {
        this._atajos ?? this._contar();
        const con = tecla ? this._atajos.choques(tecla, id) : [];
        this._choque = con.length ? {id, tecla, con: con.map(({id: otro, nombre}) => ({id: otro, nombre}))} : null;
        if (this._choque)
            this._contar();
        else
            this._atajos.asignar(id, tecla);
        return this._choque;
    }

    _reemplazar() {
        const c = this._choque;
        if (!c)
            return;
        this._choque = null;
        for (const {id} of c.con)
            this._atajos.quitar(id, c.tecla);
        this._atajos.asignar(c.id, c.tecla);
        this._contar();
    }

    _soltar() {
        const c = this._captura;
        this._captura = null;
        if (!c)
            return;
        if (c.limite)
            GLib.source_remove(c.limite);
        Main.popModal(c.grab);
        c.capa.destroy();
    }

    destroy() {
        this._soltar();
        this._callar(false);
        if (this._idle)
            GLib.source_remove(this._idle);
        this._atajos?.soltar(this);
        for (const s of this._raton?.keys() ?? [])
            s.disconnectObject(this);
        for (const m of ['lista', 'capturar', 'poner', 'reemplazar', 'cancelar', 'restablecer', 'mudos'])
            this._ext.puente.dejar(`atajos.${m}`);
        this._ext.puente.disconnectObject(this);
        for (const tecla of Object.keys(COMANDOS))
            Main.wm.removeKeybinding(tecla);
        this._ext = this._atajos = this._raton = null;
    }
}
