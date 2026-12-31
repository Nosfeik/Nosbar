import Meta from 'gi://Meta';

const ahora = () => global.get_current_time() || global.display.get_current_time_roundtrip();
const llena = win => win.get_maximize_flags() !== 0 || win.is_fullscreen();

// En qué espacio abren las ventanas de cada app y cuáles flotan (Ajustes → Ventanas). Qué dice cada
// regla lo sabe Rust (services/rules.rs), que las manda con 'reglas.poner' al arrancar y en cada cambio:
//   {clases: [...], espacio: 0 o desde 1, queda, flota, ancho, alto (del monitor, o null), mueve, flota_ya}
// Aquí se aplican una vez por ventana, antes de que salga. El tema 'reglas' le dice que hay quien.
export default class Reglas {
    constructor(ext) {
        this._ext = ext;
        this._reglas = [];
        this._vigiladas = new Set();
        ext.reglas = this;
        global.display.connectObject('window-created', (_d, win) => this._llego(win), this);
        ext.puente.atender('reglas.poner', ({reglas}) => this._poner(reglas));
        ext.puente.publicar('reglas', true);
    }

    destroy() {
        this._ext.puente.dejar('reglas.poner');
        global.display.disconnectObject(this);
        for (const win of this._vigiladas)
            win.disconnectObject(this);
        this._vigiladas.clear();
        this._ext.reglas = this._ext = null;
    }

    // La de esa ventana, por como se llama. Los diálogos no tienen: salen donde está su app.
    de(win) {
        if (!this._reglas.length || win.get_window_type() !== Meta.WindowType.NORMAL || win.get_transient_for())
            return null;
        const suyas = [win.get_wm_class(), win.get_wm_class_instance(), win.get_gtk_application_id(), win.get_sandboxed_app_id()]
            .map(c => c?.toLowerCase());
        return this._reglas.find(r => r.clases.some(c => suyas.includes(c))) ?? null;
    }

    _llego(win) {
        if (win.is_override_redirect() || this._ext.ventanas.esMia(win))
            return;
        let regla, foco;
        const aplica = config => {
            if (regla === undefined && (regla = this.de(win))) {
                foco = this._foco(regla);
                this._nace(win, regla, config);
            }
        };
        const fin = () => {
            this._vigiladas.delete(win);
            win.disconnectObject(this);
        };
        this._vigiladas.add(win);
        win.connectObject(
            // En Wayland apenas aquí se sabe de qué app es; en X11 desde que nace.
            'configure', (_w, config) => config.get_is_initial() && aplica(config),
            'shown', () => {
                aplica(null);
                if (regla?.flota && regla.ancho)
                    this._medir(win, regla);
                fin();
                if (foco) {
                    global.compositor.get_laters().add(Meta.LaterType.IDLE, () => {
                        if (win.has_focus() && foco.get_compositor_private())
                            foco.activate(ahora());
                        return false;
                    });
                }
            },
            'unmanaging', fin,
            this);
        if (win.get_client_type() === Meta.WindowClientType.X11)
            aplica(null);
    }

    // Si sale a la vista en el otro monitor sin llevarse al usuario, tampoco se lleva el teclado: a cuál
    // se le regresa.
    _foco({espacio, queda}) {
        const {reparto} = this._ext;
        if (!espacio || !queda || !reparto.activo)
            return null;
        const ws = this._espacio(espacio);
        return reparto.seVe(ws) && reparto.monitorDe(ws.index()) !== reparto.actual() ? global.display.focus_window : null;
    }

    _nace(win, regla, config) {
        if (regla.espacio) {
            const ws = this._espacio(regla.espacio);
            win.change_workspace(ws);
            // El usuario llega antes que la ventana: sale ahí, con el foco, como cualquiera.
            if (!regla.queda)
                this._ir(ws);
        }
        if (config && regla.flota && regla.ancho) {
            const {width, height} = this._caja(win, regla);
            config.set_size(width, height);
        }
    }

    // El que le toca. Si GNOME los pone y quita solo y todavía no hay tantos, el último, que está vacío.
    _espacio(n) {
        const wm = global.workspace_manager;
        return wm.get_workspace_by_index(Math.min(n, wm.n_workspaces) - 1);
    }

    _ir(ws) {
        const {reparto} = this._ext;
        if (reparto.activo)
            reparto.ir(ws.index());
        else if (!ws.active)
            ws.activate(ahora());
    }

    _caja(win, {ancho, alto}) {
        const area = win.get_work_area_current_monitor();
        const [width, height] = [Math.round(area.width * ancho), Math.round(area.height * alto)];
        return {x: area.x + Math.round((area.width - width) / 2), y: area.y + Math.round((area.height - height) / 2), width, height};
    }

    _medir(win, regla) {
        if (llena(win))
            win.set_unmaximize_flags(Meta.MaximizeFlags.BOTH);
        const {x, y, width, height} = this._caja(win, regla);
        win.move_resize_frame(false, x, y, width, height);
    }

    // Lo que acaba de cambiar también le toca a la ventana que ya está, si la app tiene una sola: con
    // varias se quedan donde el usuario las tiene.
    _poner(reglas) {
        this._reglas = reglas;
        for (const regla of reglas.filter(r => r.mueve || r.flota_ya)) {
            const [win, otra] = global.display.list_all_windows().filter(w => !this._ext.ventanas.esMia(w) && this.de(w) === regla);
            if (!win || otra)
                continue;
            if (regla.mueve) {
                const ws = this._espacio(regla.espacio);
                if (this._ext.reparto.activo)
                    this._ext.reparto.mandar(win, ws.index(), false);
                else
                    win.change_workspace(ws);
            }
            if (regla.flota_ya) {
                this._ext.mosaico?.flotar(win, regla.flota);
                if (regla.flota && regla.ancho)
                    this._medir(win, regla);
            }
        }
    }
}
