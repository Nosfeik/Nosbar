import Gio from 'gi://Gio';
import GLib from 'gi://GLib';
import GnomeDesktop from 'gi://GnomeDesktop';
import Shell from 'gi://Shell';
import St from 'gi://St';

import * as AppFavorites from 'resource:///org/gnome/shell/ui/appFavorites.js';
import * as Util from 'resource:///org/gnome/shell/misc/util.js';

const ahora = () => global.get_current_time() || global.display.get_current_time_roundtrip();

// Abre apps con su token de activación y dice cuáles están abiertas y cuáles fijas en el dock. Lo que abre la shell tiene
// foco, animación y su propio scope de systemd, y no se muere si se reinicia la barra.
export default class Apps {
    constructor(ext) {
        this._puente = ext.puente;
        this._sistema = Shell.AppSystem.get_default();
        this._sistema.connectObject('app-state-changed', () => this._publicarAbiertas(), this);
        this._fijas = AppFavorites.getAppFavorites();
        this._fijas.connectObject('changed', () => this._publicarFijas(), this);
        this._interfaz = new Gio.Settings({schema_id: 'org.gnome.desktop.interface'});
        this._interfaz.connectObject('changed::icon-theme', () => this._publicarIconos(), this);
        this._metodos = {
            'apps.abrir': a => this._abrir(a),
            'apps.correr': ({argv}) => Util.trySpawn(argv),
            // Los públicos sacan su propio aviso.
            'apps.fijar': ({id, fija}) => fija ? this._fijas._addFavorite(id, -1) : this._fijas._removeFavorite(id),
            'apps.web': ({uri}) => this._web(uri),
            'apps.copiar': ({texto}) => St.Clipboard.get_default().set_text(St.ClipboardType.CLIPBOARD, texto),
        };
        for (const [metodo, fn] of Object.entries(this._metodos))
            this._puente.atender(metodo, fn);
        this._publicarIconos();
        this._publicarAbiertas();
        this._publicarFijas();
    }

    _publicarFijas() {
        this._puente.publicar('apps.fijas', Object.keys(this._fijas.getFavoriteMap()));
    }

    _publicarIconos() {
        this._puente.publicar('apps.iconos', this._interfaz.get_string('icon-theme'));
    }

    _publicarAbiertas() {
        const ids = this._sistema.get_running().map(app => app.get_id()).sort();
        const texto = ids.join();
        if (texto === this._abiertas)
            return;
        this._abiertas = texto;
        this._puente.publicar('apps.abiertas', ids);
    }

    // `argv` es la misma app como comando: para las de terminal (GLib no conoce kitty) y para
    // las recién instaladas, que la shell todavía no ve.
    _abrir({id, como, accion, terminal, argv}) {
        const app = this._sistema.lookup_app(id);
        const abierta = app && app.state !== Shell.AppState.STOPPED;
        if (!app || (terminal && (accion || como === 'ventana' || !abierta)))
            Util.trySpawn(argv);
        else if (accion)
            app.launch_action(accion, ahora(), -1);
        else if (como === 'ventana' && abierta)
            app.open_new_window(-1);
        else
            app.activate_full(-1, ahora());
    }

    _web(uri) {
        const [esquema] = uri.split(':');
        const info = Gio.AppInfo.get_default_for_uri_scheme(esquema);
        if (!info)
            throw new Error(`nadie abre ${esquema}`);
        const contexto = global.create_app_launch_context(ahora(), -1);
        info.launch_uris_as_manager([uri], contexto,
            GLib.SpawnFlags.SEARCH_PATH | GLib.SpawnFlags.DO_NOT_REAP_CHILD, null, (_info, pid) => {
                GnomeDesktop.start_systemd_scope(info.get_id() ?? 'navegador', pid, null, null, null, () => {});
                GLib.child_watch_add(GLib.PRIORITY_DEFAULT, pid, () => {});
            });
    }

    destroy() {
        this._sistema.disconnectObject(this);
        this._interfaz.disconnectObject(this);
        this._fijas.disconnectObject(this);
        for (const metodo of Object.keys(this._metodos))
            this._puente.dejar(metodo);
        this._interfaz = this._fijas = this._sistema = this._puente = null;
    }
}
