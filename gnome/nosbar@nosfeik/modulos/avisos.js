import GdkPixbuf from 'gi://GdkPixbuf';
import Gio from 'gi://Gio';
import GLib from 'gi://GLib';
import St from 'gi://St';

import * as Main from 'resource:///org/gnome/shell/ui/main.js';
import {NotificationDestroyedReason as Motivo, Urgency} from 'resource:///org/gnome/shell/ui/messageTray.js';

const URGENCIAS = new Map([[Urgency.LOW, 'low'], [Urgency.CRITICAL, 'critical']]);
// Lado más grande de una imagen: en la barra miden 48 px.
const IMAGEN = 160;
const CERRADOS = 200;

// El número de cada notificación. Vive en el módulo y no en la clase: al apagar y prender la
// extensión siguen siendo las mismas para el historial de Rust. Empieza en la hora para que no
// se repita con los de otra sesión.
const numeros = new WeakMap();
let siguiente = Date.now();

// Las notificaciones de GNOME hacia la barra. El nombre org.freedesktop.Notifications es de la
// shell, así que ella las sigue recibiendo (D-Bus, GTK y las suyas); aquí se le pasan a Rust, que
// las enseña, y de regreso llegan cerrar, abrir y los botones.
//
// Tema 'avisos': {lista: [...], cerrados: [números]}, siempre completo. 'avisos.dnd': bool.
export default class Avisos {
    constructor(ext) {
        this._ext = ext;
        this._vivos = new Map();
        this._cerrados = [];
        this._rutas = new Map();
        this._tray = Main.messageTray;
        this._iconos = new St.IconTheme();
        this._iconos.connectObject('changed', () => {
            this._rutas.clear();
            this._pronto();
        }, this);

        this._carpeta = GLib.build_filenamev([GLib.get_user_runtime_dir(), 'nosbar-avisos']);
        GLib.mkdir_with_parents(this._carpeta, 0o700);
        this._vaciar();

        this._ajustes = new Gio.Settings({schema_id: 'org.gnome.desktop.notifications'});
        this._ajustes.connectObject('changed::show-banners', () => this._noMolestar(), this);
        this._noMolestar();

        this._tray.connectObject(
            'source-added', (_t, fuente) => this._fuente(fuente),
            'source-removed', (_t, fuente) => this._sinFuente(fuente),
            this);
        for (const fuente of this._tray.getSources())
            this._fuente(fuente);
        this._publicar();

        Main.sessionMode.connectObject('updated', () => this._desbloqueo(), this);
        const {puente} = ext;
        puente.connectObject('murio', () => this._letreros(true), this);
        const con = (id, fn) => {
            const n = this._vivos.get(id)?.n;
            if (n)
                fn(n);
        };
        this._metodos = {
            // Rust ya está escuchando: GNOME deja de enseñar sus letreros.
            listo: () => this._letreros(false),
            cerrar: ({ids}) => ids.forEach(id => con(id, n => n.destroy(Motivo.DISMISSED))),
            caducar: ({ids}) => ids.forEach(id => con(id, n => n.destroy(Motivo.EXPIRED))),
            activar: ({id}) => con(id, n => this._abrir(n)),
            accion: ({id, i}) => con(id, n => n.actions[i]?.activate()),
            sonar: ({id}) => con(id, n => n.playSound()),
            vistos: () => this._vivos.forEach(({n}) => (n.acknowledged = true)),
            dnd: ({activo}) => this._ajustes.set_boolean('show-banners', !activo),
        };
        for (const [m, fn] of Object.entries(this._metodos))
            puente.atender(`avisos.${m}`, fn);
    }

    destroy() {
        this._letreros(true);
        for (const m of Object.keys(this._metodos))
            this._ext.puente.dejar(`avisos.${m}`);
        this._ext.puente.disconnectObject(this);
        Main.sessionMode.disconnectObject(this);
        this._tray.disconnectObject(this);
        for (const fuente of this._tray.getSources())
            fuente.disconnectObject(this);
        for (const {n} of this._vivos.values())
            n.disconnectObject(this);
        this._vivos.clear();
        this._ajustes.disconnectObject(this);
        this._iconos.disconnectObject(this);
        if (this._espera)
            GLib.source_remove(this._espera);
        this._vaciar();
        this._ext = null;
    }

    // Los letreros de GNOME: se tapan en el objeto y se destapan borrando lo puesto.
    _letreros(mostrar) {
        if (mostrar) {
            delete this._tray._showNotification;
            return;
        }
        // La llama _updateState cuando ya toca enseñar la primera de la fila.
        this._tray._showNotification = () => {
            this._tray._notificationQueue.shift();
            this._tray.emit('queue-changed');
        };
        // La que GNOME tenía puesta sigue en la barra.
        const puesta = this._tray._notification;
        if (puesta) {
            const v = this._vivos.get(numeros.get(puesta));
            if (v)
                v.pide = Date.now();
            this._tray._expireNotification();
            this._pronto();
        }
    }

    get _nuestros() {
        return Object.hasOwn(this._tray, '_showNotification');
    }

    _noMolestar() {
        this._ext.puente.publicar('avisos.dnd', !this._ajustes.get_boolean('show-banners'));
    }

    _fuente(fuente) {
        fuente.connectObject(
            'notification-added', (_f, n) => this._llego(n),
            'notification-request-banner', (_f, n) => this._pide(n),
            'notify::title', () => this._pronto(),
            'notify::icon', () => this._pronto(),
            this);
        fuente.notifications.forEach(n => this._llego(n));
    }

    // Se fue la app, o le quitaron las notificaciones en Configuración.
    _sinFuente(fuente) {
        fuente.disconnectObject(this);
        for (const [id, v] of this._vivos) {
            if (v.fuente === fuente)
                this._quitar(id, true);
        }
    }

    _llego(n) {
        // Las de GTK se cambian por otra con el mismo nombre: para la barra es la misma.
        const antes = this._relevo?.fuente === n.source && this._relevo.nombre === n.id ? this._relevo : null;
        this._relevo = null;
        let id = numeros.get(n);
        if (!id)
            numeros.set(n, id = antes?.id ?? siguiente++);
        if (this._vivos.has(id))
            return;
        const {imagen = '', gicon = null, vuelta = 0, dicha = false} = antes?.v ?? {};
        this._vivos.set(id, {n, fuente: n.source, pide: 0, imagen, gicon, vuelta, dicha});
        n.connectObject(
            'notify', (_n, p) => this._cambio(id, p.name),
            'action-added', () => this._pronto(),
            'action-removed', () => this._pronto(),
            'destroy', (_n, motivo) => {
                // La shell borra las de una app que se cierra y las más viejas de cada app: esas
                // se quedan en el historial.
                if (motivo === Motivo.REPLACED) {
                    this._relevo = {fuente: n.source, nombre: n.id, id, v: this._vivos.get(id)};
                    n.disconnectObject(this);
                    this._vivos.delete(id);
                    return;
                }
                this._quitar(id, !n.source._inDestruction && (motivo !== Motivo.EXPIRED || n.isTransient));
            },
            this);
        this._imagen(id);
        this._pronto();
    }

    _cambio(id, propiedad) {
        const v = this._vivos.get(id);
        if (propiedad === 'acknowledged') {
            // GNOME ya la enseñó (la barra no estaba).
            if (v.n.acknowledged && !this._nuestros)
                v.pide = 0;
            return;
        }
        if (propiedad === 'gicon')
            this._imagen(id);
        this._pronto();
    }

    _quitar(id, cerrado) {
        const v = this._vivos.get(id);
        if (!v)
            return;
        v.n.disconnectObject(this);
        this._vivos.delete(id);
        this._borrar(v.imagen);
        if (cerrado) {
            this._cerrados.push(id);
            this._cerrados.splice(0, this._cerrados.length - CERRADOS);
        }
        this._pronto();
    }

    // Una app quiere que se vea. No molestar, las reglas y el tiempo los decide Rust; lo que se
    // apagó para esa app en Configuración de GNOME se respeta aquí.
    _pide(n) {
        const v = this._vivos.get(numeros.get(n));
        if (!v || n.acknowledged || n.urgency === Urgency.LOW)
            return;
        if (n.urgency !== Urgency.CRITICAL && n.source.policy._settings?.get_boolean('show-banners') === false)
            return;
        // Con la pantalla bloqueada la enseña el candado, a su modo; aquí sale al desbloquear.
        if (Main.sessionMode.isLocked) {
            v.espera = true;
        } else {
            v.pide = Date.now();
            this._ext.puente.pregunta();
        }
        this._pronto();
    }

    _desbloqueo() {
        if (Main.sessionMode.isLocked)
            return;
        const esperan = [...this._vivos.values()].filter(v => v.espera);
        for (const v of esperan)
            v.espera = false;
        for (const v of esperan.slice(-3)) {
            if (!v.n.acknowledged)
                v.pide = Date.now();
        }
        if (esperan.length)
            this._pronto();
    }

    // Junta los cambios de una vuelta: una notificación nueva avisa seis veces.
    _pronto() {
        this._espera ||= GLib.idle_add(GLib.PRIORITY_DEFAULT_IDLE, () => {
            this._espera = 0;
            this._publicar();
            return GLib.SOURCE_REMOVE;
        });
    }

    _publicar() {
        const lista = [];
        for (const [id, v] of this._vivos) {
            if (v.cargando && !v.dicha)
                continue;
            v.dicha = true;
            lista.push(this._describir(id, v));
            if (v.pide && this._nuestros && this._ajustes.get_boolean('show-banners'))
                v.n.acknowledged = true;
        }
        this._ext.puente.publicar('avisos', {lista, cerrados: this._cerrados});
    }

    _describir(id, {n, fuente, pide, imagen}) {
        const icono = this._icono(fuente.icon);
        const suyo = this._icono(n.gicon);
        return {
            id,
            pide,
            app: corta(fuente.title, 250),
            app_id: fuente.app?.get_id() ?? fuente._app?.get_id() ?? '',
            icono: icono.ruta,
            imagen: imagen || suyo.ruta,
            simbolo: suyo.simbolo || icono.simbolo,
            titulo: corta(n.title, 1000),
            cuerpo: corta(n.body, 8000),
            marcado: n.useBodyMarkup,
            urgencia: URGENCIAS.get(n.urgency) ?? 'normal',
            acciones: n.actions.slice(0, 8).map(a => corta(a.label, 250)),
            residente: n.resident,
            transitoria: n.isTransient,
            hora: n.datetime?.to_unix() ?? 0,
        };
    }

    // Un ícono del tema como archivo, o el nombre si es de los simbólicos (de un solo color).
    _icono(gicon) {
        const nada = {ruta: '', simbolo: ''};
        if (gicon instanceof Gio.FileIcon)
            return {ruta: gicon.get_file().get_path() ?? '', simbolo: ''};
        if (!(gicon instanceof Gio.ThemedIcon))
            return nada;
        const clave = gicon.to_string();
        let r = this._rutas.get(clave);
        if (!r) {
            const info = this._iconos.lookup_by_gicon_for_scale(gicon, 48, 2, St.IconLookupFlags.FORCE_REGULAR);
            const ruta = info?.get_filename() ?? '';
            const simbolico = !ruta || info.is_symbolic();
            r = simbolico ? {ruta: '', simbolo: gicon.get_names()[0]} : {ruta, simbolo: ''};
            this._rutas.set(clave, r);
        }
        return r;
    }

    // La foto que trae la notificación (un avatar, una portada). Las apps mandan pixeles, bytes o
    // un archivo que luego borran: se guarda chica en la carpeta privada de la sesión, en memoria.
    async _imagen(id) {
        const v = this._vivos.get(id);
        const {gicon} = v.n;
        if (gicon === v.gicon || gicon && v.gicon?.equal(gicon))
            return;
        v.gicon = gicon;
        const vuelta = ++v.vuelta;
        const esFoto = gicon && !(gicon instanceof Gio.ThemedIcon) &&
            !(gicon instanceof Gio.FileIcon && gicon.get_file().get_path()?.startsWith('/usr/'));
        let ruta = '';
        if (esFoto) {
            v.cargando = true;
            try {
                const foto = await abrir(gicon);
                ruta = GLib.build_filenamev([this._carpeta, `${id}-${vuelta}.png`]);
                foto.savev(ruta, 'png', [], []);
            } catch {
                ruta = '';
            }
        }
        // Mientras cargaba pudo cerrarse o traer otra.
        if (this._vivos.get(id) !== v || v.vuelta !== vuelta) {
            this._borrar(ruta);
            return;
        }
        v.cargando = false;
        const vieja = v.imagen;
        v.imagen = ruta;
        this._pronto();
        // La barra la sigue usando hasta que le llega la nueva.
        if (vieja)
            GLib.timeout_add_seconds_once(GLib.PRIORITY_LOW, 2, () => this._borrar(vieja));
    }

    _borrar(ruta) {
        if (ruta)
            GLib.unlink(ruta);
    }

    _vaciar() {
        const dir = Gio.File.new_for_path(this._carpeta);
        const hijos = dir.enumerate_children('standard::name', Gio.FileQueryInfoFlags.NOFOLLOW_SYMLINKS, null);
        for (const i of hijos)
            this._borrar(hijos.get_child(i).get_path());
        hijos.close(null);
    }

    // La ventana de la app pasa al frente aunque el clic haya sido en la barra: Mutter solo deja
    // que una app tome el foco si la hora de la petición es de ahora.
    _abrir(n) {
        const app = n.source.app ?? n.source._app;
        Main.overview.hide();
        n.activate();
        const ventana = app?.get_windows()[0];
        if (ventana && !ventana.has_focus())
            Main.activateWindow(ventana, global.display.get_current_time_roundtrip());
    }
}

function corta(texto, largo) {
    return (texto ?? '').slice(0, largo);
}

async function abrir(gicon) {
    let foto = gicon;
    if (!(gicon instanceof GdkPixbuf.Pixbuf)) {
        const flujo = await new Promise((res, rej) => gicon.load_async(IMAGEN, null, (g, r) => {
            try {
                res(g.load_finish(r)[0]);
            } catch (e) {
                rej(e);
            }
        }));
        foto = await new Promise((res, rej) => GdkPixbuf.Pixbuf.new_from_stream_at_scale_async(
            flujo, IMAGEN, IMAGEN, true, null, (_o, r) => {
                try {
                    res(GdkPixbuf.Pixbuf.new_from_stream_finish(r));
                } catch (e) {
                    rej(e);
                }
            }));
        flujo.close_async(GLib.PRIORITY_LOW, null, null);
    }
    const lado = Math.max(foto.width, foto.height);
    if (lado <= IMAGEN)
        return foto;
    const f = IMAGEN / lado;
    return foto.scale_simple(Math.max(1, Math.round(foto.width * f)), Math.max(1, Math.round(foto.height * f)),
        GdkPixbuf.InterpType.BILINEAR);
}
