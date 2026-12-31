import Gio from 'gi://Gio';
import GLib from 'gi://GLib';
import Meta from 'gi://Meta';

import * as Signals from 'resource:///org/gnome/shell/misc/signals.js';

const REINTENTOS = [500, 1000, 2000, 5000, 10000];
const ESTABLE = 60;
// Mientras se le vigila: cada cuánto se le pregunta si sigue ahí (ms) y cuántas puede dejar sin
// contestar.
const PULSO = 1500;
const FALTAS = 3;
// Mensajes sin leer con los que ya se da por trabado.
const TOPE = 20000;
// Los comandos que abren algo: van con el monitor del puntero.
const ABREN = ['toggle', 'open', 'notch', 'settings'];

// El proceso de un disable() que todavía no acaba: tiene el socket de nosbar.
let saliendo = null;

// El proceso de Rust y la plática con él: una línea de JSON por mensaje, por su stdin y su
// stdout. No va por D-Bus porque ahí pasa el historial del portapapeles y cualquier programa
// de la sesión podría pedirlo.
//
// Señales: 'arranco' (hay proceso nuevo), 'murio', 'rendido' (se cayó demasiadas veces) y
// 'abre' (va un comando que abre un popup).
export class Puente extends Signals.EventEmitter {
    constructor(ext) {
        super();
        this._ext = ext;
        this._metodos = new Map();
        this._ultimos = new Map();
        this._cola = [];
        this._intento = 0;
        this._vigilias = new Set();
        this.cliente = null;
        this.atender('vivo', () => {
            this._listo = true;
            this._faltas = 0;
            this.vigilar('comando', false);
        });
    }

    get vivo() {
        return this.cliente !== null;
    }

    // Lo que la shell le cuenta a Rust. El último valor se guarda y se le repite si reinicia.
    publicar(tema, datos) {
        this._ultimos.set(tema, datos);
        this._mandar({t: tema, d: datos});
    }

    // Algo que pasa una vez: no se repite si el proceso reinicia.
    avisar(tema, datos) {
        this._mandar({t: tema, d: datos});
    }

    // Un comando de nosbar, con las mismas palabras que en la terminal.
    comando(...palabras) {
        // Lo está pidiendo el usuario: no espera al siguiente intento.
        if (!this.vivo && (this.rendido || this._reinicio))
            this.arrancar();
        if (ABREN.includes(palabras[0])) {
            const monitor = this._ext.ventanas.conector();
            if (monitor)
                palabras.push(`--output=${monitor}`);
            this.emit('abre');
        }
        this._mandar({cmd: palabras});
        this.pregunta();
    }

    // Atiende un método que pide Rust. Regresa el resultado, o una promesa.
    atender(metodo, fn) {
        this._metodos.set(metodo, fn);
    }

    dejar(metodo) {
        this._metodos.delete(metodo);
    }

    // No contesta: se mata y vuelve a arrancar solo.
    matar() {
        this.cliente?.get_subprocess().force_exit();
    }

    // Mientras `quien` tenga el teclado, los clics o la pantalla congelada, Rust tiene que
    // contestar: si se traba se reinicia, para que el usuario nunca se quede atorado. Sin nadie
    // que lo pida no corre nada.
    vigilar(quien, si) {
        if (si && this.vivo)
            this._vigilias.add(quien);
        else
            this._vigilias.delete(quien);
        if (!this._vigilias.size) {
            if (this._pulso)
                GLib.source_remove(this._pulso);
            this._pulso = 0;
            return;
        }
        if (this._pulso)
            return;
        this._faltas = 0;
        const latir = () => {
            if (this._faltas++ < FALTAS) {
                this._mandar({vivo: true});
                return GLib.SOURCE_CONTINUE;
            }
            console.error('nosbar: no contesta, se reinicia');
            this._pulso = 0;
            this._vigilias.clear();
            this.matar();
            return GLib.SOURCE_REMOVE;
        };
        this._pulso = GLib.timeout_add(GLib.PRIORITY_DEFAULT, PULSO, latir);
        latir();
    }

    // El usuario le pidió algo: si ya estaba trabado que se note de una vez. Mientras arranca
    // no, que puede tardar.
    pregunta() {
        if (this._listo)
            this.vigilar('comando', true);
    }

    arrancar() {
        if (this._reinicio)
            GLib.source_remove(this._reinicio);
        this._reinicio = 0;
        this.rendido = false;
        if (saliendo) {
            saliendo.then(() => !this._cerrado && this.arrancar());
            return;
        }
        const bin = GLib.getenv('NOSBAR_BIN') ?? GLib.build_filenamev([GLib.get_home_dir(), '.local', 'lib', 'nosbar', 'nosbar']);
        const lanzador = new Gio.SubprocessLauncher({
            flags: Gio.SubprocessFlags.STDIN_PIPE | Gio.SubprocessFlags.STDOUT_PIPE,
        });
        lanzador.setenv('NOSBAR_PUENTE', '1', true);
        lanzador.setenv('XDG_CURRENT_DESKTOP', 'GNOME', true);
        lanzador.setenv('XDG_SESSION_TYPE', 'wayland', true);
        for (const v of ['NOTIFY_SOCKET', 'INVOCATION_ID', 'JOURNAL_STREAM', 'MANAGERPID', 'MANAGERPIDFDID',
            'SYSTEMD_EXEC_PID', 'MEMORY_PRESSURE_WATCH', 'MEMORY_PRESSURE_WRITE', 'GNOME_SETUP_DISPLAY'])
            lanzador.unsetenv(v);
        let cliente;
        try {
            cliente = Meta.WaylandClient.new_subprocess(global.context, lanzador, [bin]);
        } catch (e) {
            console.error(`nosbar: no arrancó ${bin}: ${e.message}`);
            this._volver();
            return;
        } finally {
            // El lanzador se queda con la otra punta de la conexión: sin esto Mutter no se entera
            // de que el proceso murió y sus ventanas se quedan hasta que pase el recolector.
            lanzador.close();
        }
        this.cliente = cliente;
        this._cancel = new Gio.Cancellable();
        this._desde = GLib.get_monotonic_time();
        const proceso = cliente.get_subprocess();
        this._salida = proceso.get_stdin_pipe();
        this._entrada = new Gio.DataInputStream({base_stream: proceso.get_stdout_pipe()});
        this._escribiendo = this._listo = false;
        this._cola = [];
        this._leer(this._entrada, this._cancel);
        this._mandar({vivo: true});
        proceso.wait_async(null, () => this._murio(cliente));
        for (const [t, d] of this._ultimos)
            this._mandar({t, d});
        this.emit('arranco');
    }

    _murio(cliente) {
        if (this.cliente !== cliente)
            return;
        this._soltar();
        this.emit('murio');
        this._volver();
    }

    _volver() {
        if (this._cerrado)
            return;
        if (this._desde && (GLib.get_monotonic_time() - this._desde) / 1e6 > ESTABLE)
            this._intento = 0;
        // Lo que duró aquél no cuenta para el siguiente, que puede ni arrancar.
        this._desde = 0;
        const espera = REINTENTOS[this._intento++];
        if (espera === undefined) {
            console.error('nosbar: se cayó demasiadas veces, se queda la barra de GNOME');
            this._intento = 0;
            this.rendido = true;
            this.emit('rendido');
            return;
        }
        this._reinicio = GLib.timeout_add(GLib.PRIORITY_DEFAULT, espera, () => {
            this._reinicio = 0;
            this.arrancar();
            return GLib.SOURCE_REMOVE;
        });
    }

    _soltar() {
        this._cancel?.cancel();
        this._cancel = this._salida = this._entrada = this.cliente = null;
        this._cola = [];
        for (const quien of [...this._vigilias])
            this.vigilar(quien, false);
    }

    async _leer(entrada, cancel) {
        const decoder = new TextDecoder();
        try {
            for (;;) {
                const [linea] = await new Promise((res, rej) => entrada.read_line_async(GLib.PRIORITY_DEFAULT, cancel, (s, r) => {
                    try {
                        res(s.read_line_finish(r));
                    } catch (e) {
                        rej(e);
                    }
                }));
                if (linea === null)
                    return;
                // Un mensaje malo se pierde él, no los que siguen.
                try {
                    this._recibir(JSON.parse(decoder.decode(linea)));
                } catch (e) {
                    console.error(`nosbar: puente: ${e}`);
                }
            }
        } catch (e) {
            if (!e.matches?.(Gio.IOErrorEnum, Gio.IOErrorEnum.CANCELLED))
                console.error(`nosbar: puente: ${e}`);
        }
    }

    async _recibir({id, m, a}) {
        const {cliente} = this;
        let r;
        try {
            const fn = this._metodos.get(m);
            if (!fn)
                throw new Error(`no hay ${m}`);
            r = {id, ok: await fn(a ?? {}) ?? null};
        } catch (e) {
            r = {id, err: `${e.message ?? e}`};
            if (id === undefined)
                console.error(`nosbar: ${m}: ${e}`);
        }
        // El que lo pidió pudo morirse, y el nuevo cuenta desde cero.
        if (id !== undefined && cliente === this.cliente)
            this._mandar(r);
    }

    _mandar(mensaje) {
        if (!this._salida)
            return;
        let linea = JSON.stringify(mensaje);
        // Un emoji partido a la mitad (por recortar un texto) no es UTF-8 y Rust tiraría todo.
        if (linea.includes('\\ud'))
            linea = JSON.stringify(mensaje, (_k, v) => typeof v === 'string' ? v.toWellFormed() : v);
        this._cola.push(`${linea}\n`);
        if (this._cola.length === TOPE) {
            console.error('nosbar: no lee sus mensajes, se reinicia');
            this.matar();
        }
        this._escribir();
    }

    _escribir() {
        if (this._escribiendo || !this._cola.length || !this._salida)
            return;
        this._escribiendo = true;
        const bytes = new TextEncoder().encode(this._cola.splice(0).join(''));
        const salida = this._salida;
        salida.write_all_async(bytes, GLib.PRIORITY_DEFAULT, this._cancel, (s, r) => {
            try {
                s.write_all_finish(r);
            } catch (e) {
                if (!e.matches?.(Gio.IOErrorEnum, Gio.IOErrorEnum.CANCELLED))
                    console.error(`nosbar: puente: ${e.message}`);
            }
            if (salida !== this._salida)
                return;
            this._escribiendo = false;
            this._escribir();
        });
    }

    destroy() {
        this._cerrado = true;
        if (this._reinicio)
            GLib.source_remove(this._reinicio);
        const proceso = this.cliente?.get_subprocess();
        this._soltar();
        if (proceso) {
            // SIGTERM: Rust regresa a su lugar lo que haya cambiado antes de salir. Tiene 3 s.
            proceso.send_signal(15);
            const plazo = GLib.timeout_add(GLib.PRIORITY_DEFAULT, 3000, () => {
                proceso.force_exit();
                return GLib.SOURCE_CONTINUE;
            });
            saliendo = new Promise(listo => proceso.wait_async(null, () => {
                GLib.source_remove(plazo);
                saliendo = null;
                listo();
            }));
        }
        this._metodos.clear();
        this._ultimos.clear();
    }
}
