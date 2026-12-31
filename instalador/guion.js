// Corre los guiones de cada escritorio y entiende lo que van diciendo (instalador/LEEME.md).
import Gio from 'gi://Gio';

const {NONE} = Gio.SubprocessFlags;
const JUNTOS = Gio.SubprocessFlags.STDOUT_PIPE | Gio.SubprocessFlags.STDERR_MERGE;
Gio._promisify(Gio.InputStream.prototype, 'read_bytes_async');
Gio._promisify(Gio.DataInputStream.prototype, 'read_line_async', 'read_line_finish_utf8');
Gio._promisify(Gio.Subprocess.prototype, 'wait_async');

function lanzar(argv, entorno, banderas) {
    const l = new Gio.SubprocessLauncher({flags: banderas});
    for (const [k, v] of Object.entries(entorno))
        l.setenv(k, v, true);
    return l.spawnv(argv);
}

// Lo que hay y lo que falta. Los tres primeros renglones se leen aquí mismo, porque dicen cómo
// abrir la ventana; lo demás llega en `todo`.
export function revisar({argv, entorno = {}}) {
    const p = lanzar(argv, entorno, Gio.SubprocessFlags.STDOUT_PIPE | Gio.SubprocessFlags.STDERR_PIPE);
    const sale = new Gio.DataInputStream({base_stream: p.get_stdout_pipe()});
    const queja = new Gio.DataInputStream({base_stream: p.get_stderr_pipe()});
    const r = {instalado: false, idioma: '', acento: '', propio: '', cosas: [], ajustes: {}, atajos: []};
    const leer = renglon => {
        const [clase, a = '', b = '', c = '', d = ''] = renglon.split('|');
        switch (clase) {
        case 'instalado': r.instalado = a === 'si'; break;
        case 'idioma': r.idioma = a; break;
        case 'acento': [r.acento, r.propio] = [a, b]; break;
        case 'ajuste': r.ajustes[a] = b; break;
        case 'atajo': r.atajos.push(a); break;
        case 'aviso': r.cosas.push({clase, esta: false, nombre: a, para: [b, b]}); break;
        case 'necesario': case 'version': case 'programa': case 'fuente':
            r.cosas.push({clase, esta: a === 'si', nombre: b, para: [c, d || c]});
        }
    };
    for (let i = 0; i < 3; i++) {
        const [renglon] = sale.read_line_utf8(null);
        if (renglon === null)
            break;
        leer(renglon);
    }
    r.todo = (async () => {
        const errores = [];
        const quejas = (async () => {
            for (let q; ([q] = await queja.read_line_async(0, null)) && q !== null;)
                errores.push(q);
        })();
        for (let q; ([q] = await sale.read_line_async(0, null)) && q !== null;)
            leer(q);
        await Promise.all([quejas, p.wait_async(null)]);
        if (!p.get_successful())
            throw new Error(errores.join('\n') || `${argv[0]}: ${p.get_status()}`);
        return r;
    })();
    // Si nadie la está esperando todavía, el error se guarda para cuando pregunten.
    r.todo.catch(() => {});
    return r;
}

// "Building [====>   ] 124/246: resvg, usvg": lo que ya lleva cargo de lo que son.
const AVANCE = /^\s*(\w+)\s+\[[=> ]*\]\s+(\d+)\/(\d+)(?::\s*(.*))?$/;
// eslint-disable-next-line no-control-regex
const COLORES = /\x1b(\[[0-9;?]*[A-Za-z]|\][^\x07\x1b]*(\x07|\x1b\\))/g;

// Un guion que instala o quita. Avisa con: pasos(lista), paso(id), avance({hechas, todas, nombres}),
// renglon(texto) y fin({bien, como, registro}).
export class Tarea {
    constructor({argv, entorno = {}}, oye) {
        this._oye = oye;
        this.registro = [];
        // En su propio grupo, para poder pararlo con todo y compilador.
        this._p = lanzar(['setsid', ...argv], {
            NOSBAR_PASOS: '1', CARGO_TERM_COLOR: 'never', CARGO_TERM_PROGRESS_WHEN: 'always', CARGO_TERM_PROGRESS_WIDTH: '160', ...entorno,
        }, JUNTOS);
        this._pid = this._p.get_identifier();
        this._leer();
    }

    async _leer() {
        const sale = this._p.get_stdout_pipe(), texto = new TextDecoder();
        let resto = new Uint8Array();
        for (;;) {
            const trozo = (await sale.read_bytes_async(8192, 0, null)).toArray();
            const todo = new Uint8Array(resto.length + trozo.length);
            todo.set(resto);
            todo.set(trozo, resto.length);
            const corte = trozo.length ? Math.max(todo.lastIndexOf(10), todo.lastIndexOf(13)) + 1 : todo.length;
            texto.decode(todo.subarray(0, corte)).split(/[\n\r]/).forEach(r => this._renglon(r));
            resto = todo.slice(corte);
            if (!trozo.length)
                break;
        }
        await this._p.wait_async(null);
        const bien = this._p.get_if_exited() && this._p.get_exit_status() === 0;
        this.acabo = true;
        this._oye.fin?.({bien, parado: !!this._parado, como: this._como, registro: this.registro.join('\n')});
    }

    _renglon(crudo) {
        const r = crudo.replace(COLORES, '').trimEnd();
        if (r.startsWith('\x1e')) {
            const [que, dato = ''] = r.slice(1).split('|');
            if (que === 'pasos')
                this._oye.pasos?.(dato.split(' '));
            else if (que === 'paso')
                this._oye.paso?.(dato);
            else if (que === 'fin')
                this._como = dato;
            return;
        }
        const a = r.match(AVANCE);
        if (a) {
            this._oye.avance?.({hechas: +a[2], todas: +a[3], nombres: (a[4] ?? '').split(',').map(n => n.trim()).filter(n => n && n !== '...')});
        } else if (r.trim()) {
            this.registro.push(r);
            this._oye.renglon?.(r);
        }
    }

    parar() {
        this._parado = true;
        lanzar(['kill', '-TERM', '--', `-${this._pid}`], {}, NONE);
    }
}

export const correr = argv => lanzar(argv, {}, NONE);
