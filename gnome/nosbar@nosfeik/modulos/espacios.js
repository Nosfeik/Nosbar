import Gio from 'gi://Gio';
import GLib from 'gi://GLib';
import Meta from 'gi://Meta';
import Shell from 'gi://Shell';
import St from 'gi://St';

import * as Main from 'resource:///org/gnome/shell/ui/main.js';

const TIPOS = [Meta.WindowType.NORMAL, Meta.WindowType.DIALOG, Meta.WindowType.MODAL_DIALOG];
// Lo que cambia junto se manda junto, y nunca más seguido que esto (ms).
const PASO = 40;
// Los títulos solo salen en los tooltips.
const PASO_TITULO = 1000;
const LADO_ICONO = 64;
const GENERICO = 'application-x-executable';

const todos = () => Array.from({length: global.workspace_manager.n_workspaces},
    (_, i) => global.workspace_manager.get_workspace_by_index(i));

// Las que están en todos los espacios (fijas, o en un monitor sin espacios) no son de ninguno.
export const cuenta = (ext, win) => ext.reparto.indice(win) >= 0 && !win.skip_taskbar &&
    TIPOS.includes(win.get_window_type()) && !win.is_attached_dialog() && !ext.ventanas.esMia(win);

// Los índices de los que tienen ventanas, y el actual, de los que tocan a ese monitor (reparto.js). Si
// GNOME los pone y quita solo, también el vacío del final, que es por donde se llega a uno nuevo.
export function ocupados(ext, monitor = Main.layoutManager.primaryIndex) {
    const {reparto} = ext;
    const lista = todos();
    const [a, b] = reparto.rango(monitor);
    const nuevo = Meta.prefs_get_dynamic_workspaces() ? lista.length - 1 : -1;
    return [...lista.keys()].slice(a, b).filter(i => reparto.seVe(lista[i]) || i === nuevo ||
        lista[i].list_windows().some(w => reparto.indice(w) === i && cuenta(ext, w)));
}

// Áreas de trabajo y ventanas: tema 'espacios', que Rust convierte en `wm` (services/gnome_wm.rs).
//   {activo, llenos: [conector], foco: conector, vista, monitores?: [{salida, activo, de, a}],
//    espacios: [{n, ventanas: [{id, app, clase, instancia, nombre, icono, xid, titulo, atencion}], ultima}]}
export default class Espacios {
    constructor(ext) {
        this._ext = ext;
        this._iconos = new Map();
        this._titulos = new Map();
        this._mandado = '';
        this._ultimo = 0;
        this._tema = new St.IconTheme();
        this._tracker = Shell.WindowTracker.get_default();

        const wm = global.workspace_manager;
        this._visto = wm.get_active_workspace_index();
        this._ajuste = Main.createWorkspacesAdjustment(null);
        this._ajuste.connectObject('notify::value', () => this._desliza(), this);

        wm.connectObject(
            'active-workspace-changed', () => this._cambioActivo(),
            'workspace-added', () => this._vigilarEspacios(),
            'workspace-removed', () => this._vigilarEspacios(),
            'workspaces-reordered', () => this._cambioActivo(),
            this);
        global.display.connectObject(
            'window-created', (_d, win) => this._vigilar(win),
            'notify::focus-window', () => this._pronto(),
            'in-fullscreen-changed', () => this._pronto(),
            'window-demands-attention', () => this._pronto(),
            'window-marked-urgent', () => this._pronto(),
            'window-entered-monitor', () => this._pronto(),
            this);
        // También lo avisa con cada cambio de título, así que no corre prisa.
        this._tracker.connectObject('tracked-windows-changed', () => this._luego(), this);
        Main.overview.connectObject(
            'showing', () => this._pronto(),
            'hiding', () => this._pronto(),
            this);
        Main.layoutManager.connectObject('monitors-changed', () => this._pronto(), this);
        ext.reparto.connectObject('cambio', () => this._pronto(), 'pasa', () => this._pronto(), this);
        Shell.AppSystem.get_default().connectObject('installed-changed', () => this._olvidar(), this);
        St.TextureCache.get_default().connectObject('icon-theme-changed', () => this._olvidar(), this);

        this._espacios = new Set();
        this._vigilarEspacios();
        for (const win of global.display.list_all_windows())
            this._vigilar(win);

        ext.puente.atender('espacios', () => this._leer());
        ext.puente.atender('espacio', a => this._ir(a));
        ext.puente.atender('ventana', ({id}) => this._activar(id));
    }

    destroy() {
        for (const m of ['espacios', 'espacio', 'ventana'])
            this._ext.puente.dejar(m);
        for (const id of [this._espera, this._lento]) {
            if (id)
                GLib.source_remove(id);
        }
        this._espera = this._lento = 0;
        for (const win of this._titulos.keys())
            win.disconnectObject(this);
        for (const ws of this._espacios)
            ws.disconnectObject(this);
        for (const o of [this._ajuste, global.workspace_manager, global.display, this._tracker, Main.overview,
            Main.layoutManager, Shell.AppSystem.get_default(), St.TextureCache.get_default()])
            o.disconnectObject(this);
        this._ext.reparto.disconnectObject(this);
        this._ajuste = this._tema = this._ext = null;
        this._titulos.clear();
        this._iconos.clear();
        this._espacios.clear();
    }

    _vigilarEspacios() {
        const vivos = new Set(todos());
        for (const ws of this._espacios) {
            if (!vivos.has(ws))
                ws.disconnectObject(this);
        }
        for (const ws of vivos) {
            if (!this._espacios.has(ws))
                ws.connectObject('window-added', () => this._pronto(), 'window-removed', () => this._pronto(), this);
        }
        this._espacios = vivos;
        this._cambioActivo();
    }

    _vigilar(win) {
        if (this._titulos.has(win))
            return;
        this._titulos.set(win, '');
        const pronto = () => this._pronto();
        win.connectObject(
            'notify::title', () => this._cambioTitulo(win),
            'notify::wm-class', pronto,
            'notify::gtk-application-id', pronto,
            'notify::skip-taskbar', pronto,
            'notify::on-all-workspaces', pronto,
            'notify::demands-attention', pronto,
            'notify::urgent', pronto,
            'unmanaging', () => {
                win.disconnectObject(this);
                this._titulos.delete(win);
                this._pronto();
            },
            this);
    }

    _cambioActivo() {
        this._visto = global.workspace_manager.get_active_workspace_index();
        this._saltando = Math.abs(this._ajuste.value - this._visto) > 0.01;
        this._pronto();
    }

    // Con el gesto de tres dedos GNOME cambia de espacio hasta que acaba la animación. Aquí el
    // actual es el que ya se ve más, así la píldora se mueve con los dedos y no medio segundo después.
    _desliza() {
        const {value} = this._ajuste;
        const cambio = Main.wm._workspaceAnimation._switchData;
        // Con teclas o un clic ya se avisó a cuál va. Al armar la animación GNOME pone el valor en el
        // nuevo, lo regresa y luego lo recorre: seguirlo haría que la píldora fuera y volviera.
        if (cambio?.inProgress) {
            this._saltando = false;
            return;
        }
        if (this._saltando) {
            this._saltando = Math.abs(value - global.workspace_manager.get_active_workspace_index()) > 0.01;
            return;
        }
        // El gesto se salta los vacíos: esos no se ven pasar.
        const grupo = cambio?.baseMonitorGroup;
        const n = grupo ? grupo.findClosestWorkspace(grupo.progress).index() : Math.round(value);
        if (n < 0 || n === this._visto)
            return;
        this._visto = n;
        this._pronto();
    }

    // Muchos programas animan el principio del título (⠋ ⠙ ⠹): eso ni se enseña ni cuenta.
    _titulo(win) {
        return (win.get_title() ?? '').replace(/^[^\p{L}\p{N}~/([{"'«¿¡.$#]+/u, '').slice(0, 200);
    }

    _cambioTitulo(win) {
        if (this._titulo(win) !== this._titulos.get(win))
            this._luego();
    }

    _luego() {
        if (this._espera || this._lento)
            return;
        this._lento = GLib.timeout_add(GLib.PRIORITY_LOW, PASO_TITULO, () => {
            this._lento = 0;
            this._pronto();
            return GLib.SOURCE_REMOVE;
        });
    }

    _pronto() {
        if (this._espera)
            return;
        const falta = Math.max(0, this._ultimo + PASO - GLib.get_monotonic_time() / 1000);
        this._espera = GLib.timeout_add(GLib.PRIORITY_DEFAULT, falta, () => {
            this._espera = 0;
            this._ultimo = GLib.get_monotonic_time() / 1000;
            this._mandar();
            return GLib.SOURCE_REMOVE;
        });
    }

    _mandar() {
        const datos = this._leer();
        const texto = JSON.stringify(datos);
        if (texto === this._mandado)
            return;
        this._mandado = texto;
        this._ext.puente.publicar('espacios', datos);
    }

    _leer() {
        const {display} = global;
        const foco = display.focus_window;
        const {reparto} = this._ext;
        const llenos = Main.layoutManager.monitors.map(m => m.index).filter(i => display.get_monitor_in_fullscreen(i));
        const en = foco?.get_monitor() ?? reparto.actual();
        const datos = {
            activo: this._visto + 1,
            llenos: llenos.map(i => this._conector(i)),
            foco: this._conector(en),
            vista: Main.overview.visibleTarget,
            espacios: todos().map((ws, i) => this._espacio(ws, i + 1)),
        };
        // Con un espacio en cada monitor, el actual es el de donde anda el usuario.
        if (reparto.activo) {
            datos.monitores = reparto.monitores.map(({i, n}) => {
                const [a, b] = reparto.rango(i);
                const visto = i === Main.layoutManager.primaryIndex ? this._visto : n;
                if (i === en)
                    datos.activo = visto + 1;
                return {salida: this._conector(i), activo: visto + 1, de: a + 1, a: b};
            });
        }
        return datos;
    }

    _espacio(ws, n) {
        // Viene de la más reciente a la más vieja, y también trae las de otros espacios que piden
        // atención.
        const recientes = global.display.get_tab_list(Meta.TabList.NORMAL_ALL, ws)
            .filter(w => this._ext.reparto.indice(w) === n - 1 && cuenta(this._ext, w));
        const orden = [...recientes].sort((a, b) => a.get_stable_sequence() - b.get_stable_sequence());
        return {n, ventanas: orden.map(w => this._ventana(w)), ultima: orden.indexOf(recientes[0])};
    }

    _ventana(win) {
        const app = this._tracker.get_window_app(win);
        const clase = win.get_wm_class() ?? '';
        const conDesktop = app && !app.is_window_backed();
        const titulo = this._titulo(win);
        this._titulos.set(win, titulo);
        const v = {
            id: win.get_id(),
            app: conDesktop ? app.get_id().replace(/\.desktop$/, '') : clase || app?.get_id() || `${win.get_id()}`,
            clase,
            instancia: win.get_wm_class_instance() ?? '',
            nombre: app?.get_name() || clase,
            titulo,
        };
        v.icono = this._icono(v.app, app, [clase, v.instancia]);
        // GNOME ya no lee el ícono que traen las ventanas de X11 (Java, por ejemplo): lo lee Rust.
        if (!conDesktop && win.get_client_type() === Meta.WindowClientType.X11 && v.icono === this._icono('', null, []))
            v.xid = parseInt(win.get_description(), 16) || 0;
        if (win.demands_attention || win.urgent)
            v.atencion = true;
        return v;
    }

    // El archivo del ícono con el que GNOME enseña la app.
    _icono(id, app, clases) {
        let archivo = this._iconos.get(id);
        if (archivo !== undefined)
            return archivo;
        const gicon = app?.get_icon();
        archivo = '';
        if (gicon && !(app.is_window_backed() && gicon.to_string() === GENERICO))
            archivo = this._archivo(gicon);
        for (const c of clases.filter(c => c)) {
            for (const nombre of [c, c.toLowerCase()])
                archivo ||= this._archivo(new Gio.ThemedIcon({name: nombre}));
        }
        archivo ||= this._archivo(new Gio.ThemedIcon({name: GENERICO}));
        this._iconos.set(id, archivo);
        return archivo;
    }

    _archivo(gicon) {
        if (gicon instanceof Gio.FileIcon)
            return gicon.get_file().get_path() ?? '';
        return this._tema.lookup_by_gicon(gicon, LADO_ICONO, St.IconLookupFlags.FORCE_REGULAR)?.get_filename() ?? '';
    }

    _olvidar() {
        this._tema = new St.IconTheme();
        this._iconos.clear();
        this._pronto();
    }

    // El conector del monitor (eDP-1, HDMI-A-1...), como lo conoce Rust.
    _conector(indice) {
        const logico = global.backend.get_monitor_manager().get_logical_monitors().find(l => l.get_number() === indice);
        return logico?.get_monitors()[0]?.get_connector() ?? '';
    }

    _ir({n, modo}) {
        const wm = global.workspace_manager;
        const ahora = global.get_current_time() || global.display.get_current_time_roundtrip();
        let ws = n <= wm.n_workspaces ? wm.get_workspace_by_index(n - 1) : null;
        if (!ws) {
            if (!Meta.prefs_get_dynamic_workspaces())
                throw new Error(`there is no workspace ${n}`);
            // GNOME siempre deja uno vacío al final; si todavía no lo pone, se agrega.
            ws = wm.get_workspace_by_index(wm.n_workspaces - 1);
            if (ws.list_windows().some(w => !w.is_on_all_workspaces()))
                ws = wm.append_new_workspace(false, ahora);
        }
        const {reparto} = this._ext;
        if (modo === 'switch') {
            Main.wm.actionMoveWorkspace(ws);
            return;
        }
        let win = global.display.focus_window;
        if (win && this._ext.ventanas.esMia(win))
            win = this._ext.ventanas.anterior;
        if (!win || reparto.indice(win) < 0)
            return;
        if (reparto.activo)
            reparto.mandar(win, ws.index(), modo === 'move');
        else if (modo === 'move')
            Main.wm.actionMoveWindow(win, ws);
        else
            win.change_workspace(ws);
    }

    _activar(id) {
        const win = global.display.list_all_windows().find(w => w.get_id() === id);
        if (!win)
            throw new Error(`there is no window ${id}`);
        Main.activateWindow(win);
        this._ext.reparto.conTeclado(win.get_monitor());
    }
}
