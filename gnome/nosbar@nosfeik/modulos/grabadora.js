import Clutter from 'gi://Clutter';
import Gio from 'gi://Gio';
import GLib from 'gi://GLib';
import GObject from 'gi://GObject';
import Meta from 'gi://Meta';
import Shell from 'gi://Shell';
import St from 'gi://St';

import * as Main from 'resource:///org/gnome/shell/ui/main.js';

import {leer} from '../pixeles.js';

// Cada cuánto se mira el puntero y cada cuánto se le manda a Rust lo que hubo, en ms.
const PASO = 8;
const TANDA = 250;
// Un puntero animado cambia de imagen a cada rato: no se lee más seguido que esto (us).
const FORMA = 60_000;
// La imagen del puntero, reducida a una cuadrícula de este lado.
const LADO = 16;
const BOTONES = Clutter.ModifierType.BUTTON1_MASK | Clutter.ModifierType.BUTTON2_MASK | Clutter.ModifierType.BUTTON3_MASK;

// Tecla del schema -> comando de nosbar. Sin grabar, esas teclas son de los programas.
const TECLAS = {
    marca: ['rec', 'mark'],
    pausa: ['rec', 'pause'],
    // La primera vez pregunta en los controles; la segunda la tira.
    descarta: ['rec', 'discard', '--ask'],
    // Nada más si se graba la cámara: esconde su ventanita o la regresa.
    camara: ['rec', 'camera'],
};
// Lo que hace de una tecla un atajo: Ctrl, Alt o Super. AltGr no, con ese se escribe.
const {CONTROL_MASK, MOD1_MASK, MOD4_MASK} = Clutter.ModifierType;
const COMBINA = CONTROL_MASK | MOD1_MASK | MOD4_MASK;
const SUPER = [0xffeb, 0xffec];
// Las teclas que no escriben nada: Backspace, Tab, Enter, Pausa, Esc, ImpPnt, Insert, Menú, Supr, las
// flechas y sus vecinas (también las del teclado numérico) y las F. Es una lista de lo que sí a
// propósito: lo que no esté aquí no se anota nunca como atajo.
const SUELTAS = [0xff08, 0xff09, 0xfe20, 0xff0d, 0xff8d, 0xff13, 0xff1b, 0xff61, 0xff63, 0xff67, 0xffff];
const noEscribe = k => SUELTAS.includes(k) || (k >= 0xff50 && k <= 0xff57) || (k >= 0xff95 && k <= 0xff9f && k !== 0xff9d) ||
    (k >= 0xffbe && k <= 0xffe0);
// Shift, Ctrl, Bloq Mayús, Alt, Super, AltGr...: solas no son nada.
const modifica = k => (k >= 0xffe1 && k <= 0xffee) || (k >= 0xfe01 && k <= 0xfe13) || k === 0xff7e || k === 0xff7f;
// Los acentos que se aprietan antes de su letra, como se juntan con ella.
const ACENTOS = new Map([[0xfe50, '\u0300'], [0xfe51, '\u0301'], [0xfe52, '\u0302'], [0xfe53, '\u0303'], [0xfe57, '\u0308'], [0xfe5b, '\u0327']]);

const ahora = () => GLib.get_monotonic_time();
// Mutter pinta los monitores en los framebuffers de sus vistas. Para quien graba pinta en otro.
const enPantalla = ctx => {
    const fb = ctx.get_framebuffer();
    return global.stage.peek_stage_views().some(v => v.get_framebuffer() === fb);
};

const SoloEnPantalla = GObject.registerClass({GTypeName: 'NosbarSoloEnPantalla'},
    class extends Clutter.Effect {
        vfunc_paint(nodo, ctx, como) {
            if (enPantalla(ctx))
                super.vfunc_paint(nodo, ctx, como);
        }
    });

const SoloEnVideo = GObject.registerClass({GTypeName: 'NosbarSoloEnVideo'},
    class extends Clutter.Effect {
        vfunc_paint(nodo, ctx, como) {
            if (!enPantalla(ctx))
                super.vfunc_paint(nodo, ctx, como);
        }
    });

// `zona` con las orillas en pixeles enteros del monitor `m` y medidas pares, que con una escala como
// 4/3 no siempre lo son: el video traería una raya oscura en la orilla.
const entera = (zona, m, escala) => {
    const orilla = (v, desde, fin, cada) => {
        for (const d of [0, -1, 1, -2, 2, -3, 3, -4, 4]) {
            const p = (v + d - desde) * escala / cada;
            if (v + d <= fin && p >= 0 && Math.abs(p - Math.round(p)) < 0.01)
                return v + d;
        }
        return v;
    };
    const x = orilla(zona.x, m.x, m.x + m.width, 1), y = orilla(zona.y, m.y, m.y + m.height, 1);
    return {
        x, y,
        w: orilla(zona.x + zona.w, x, m.x + m.width, 2) - x,
        h: orilla(zona.y + zona.h, y, m.y + m.height, 2) - y,
    };
};

// Lo que la grabadora de Rust necesita de la shell: por dónde anda el puntero, qué botones tiene
// apretados y qué forma trae, dónde está la ventana que se graba, y una marca al final que nada más
// sale en el video, para emparejar los relojes. Sin grabar no corre nada.
//
// Los clics que le tocan a una ventana no pasan por la shell, así que el puntero se pregunta cada
// PASO: es lo único que ve todo.
export default class Grabadora {
    constructor(ext) {
        this._ext = ext;
        this._puente = ext.puente;
        this._puente.atender('grabadora.empieza', a => this._empezar(a));
        this._puente.atender('grabadora.marco', ({id}) => marco(this._ventana(id)));
        this._puente.atender('grabadora.teclas', ({modo}) => this._escuchar(modo));
        this._puente.atender('grabadora.tapa', () => this._tapar());
        this._puente.atender('grabadora.termina', () => this._terminar());
        this._puente.connectObject('murio', () => this._terminar(), this);
    }

    destroy() {
        this._terminar();
        this._puente.disconnectObject(this);
        for (const m of ['empieza', 'marco', 'teclas', 'tapa', 'termina'])
            this._puente.dejar(`grabadora.${m}`);
        this._ext = this._puente = null;
    }

    _ventana(id) {
        const win = global.get_window_actors().map(a => a.meta_window).find(w => w.get_id() === id);
        if (!win)
            throw new Error('sin ventana');
        return win;
    }

    // Una `zona` del escritorio, el `id` de una ventana o el conector de un monitor (`salida`, o el
    // del puntero). Con `camara` hay una ventanita que esconder con su atajo.
    _empezar({zona, id, salida, camara}) {
        this._terminar();
        const {monitors} = Main.layoutManager;
        const {ventanas} = this._ext;
        const win = id === undefined ? null : this._ventana(id);
        if (!win && !zona) {
            const m = ventanas.monitor(salida ?? ventanas.conector());
            if (!m)
                throw new Error('sin monitor');
            zona = {x: m.x, y: m.y, w: m.width, h: m.height};
        }
        const i = win?.get_monitor() ?? monitors.findIndex(m => {
            const x = zona.x + zona.w / 2, y = zona.y + zona.h / 2;
            return x >= m.x && y >= m.y && x < m.x + m.width && y < m.y + m.height;
        });
        const escala = i < 0 ? 1 : global.display.get_monitor_scale(i);
        if (zona && i >= 0)
            zona = entera(zona, monitors[i], escala);
        const t = this._toma = {win, zona, puntos: [], cajas: [], formas: [], leida: 0, atajos: []};
        // Con una ventana a pantalla completa Mutter deja de pintar y no hay qué grabar.
        global.compositor.disable_unredirect();
        ventanas.sinVideo(() => new SoloEnPantalla());
        this._rastreador = global.backend.get_cursor_tracker();
        this._rastreador.connectObject(
            'cursor-changed', () => this._forma(),
            'visibility-changed', () => this._forma(),
            this);
        win?.connectObject(
            'position-changed', () => this._caja(),
            'size-changed', () => this._caja(),
            'unmanaging', () => {
                this._mandar();
                this._puente.avisar('grabadora.puntero', {fin: true});
            }, this);
        this._caja();
        this._forma();
        this._mirar();
        this._reloj = GLib.timeout_add(GLib.PRIORITY_DEFAULT, PASO, () => {
            this._mirar();
            return GLib.SOURCE_CONTINUE;
        });
        this._correo = GLib.timeout_add(GLib.PRIORITY_DEFAULT_IDLE, TANDA, () => {
            this._mandar();
            return GLib.SOURCE_CONTINUE;
        });
        for (const [tecla, palabras] of Object.entries(TECLAS)) {
            if (tecla === 'camara' && !camara)
                continue;
            Main.wm.addKeybinding(tecla, this._ext.settings, Meta.KeyBindingFlags.IGNORE_AUTOREPEAT,
                Shell.ActionMode.NORMAL | Shell.ActionMode.OVERVIEW | Shell.ActionMode.POPUP,
                () => {
                    this._propia();
                    this._puente.comando(...palabras);
                });
            t.atajos.push(tecla);
        }
        return {
            escala,
            tema: new Gio.Settings({schema_id: 'org.gnome.desktop.interface'}).get_string('cursor-theme'),
            zona: zona ? [zona.x, zona.y, zona.w, zona.h] : null,
            marco: win && marco(win),
            caja: t.cajas[0]?.slice(1) ?? null,
            // Esta versión la deja fuera del video (ventanas.js): sin esto Rust no la enseña.
            camara: true,
        };
    }

    _terminar() {
        const t = this._toma;
        if (!t)
            return;
        for (const tecla of t.atajos)
            Main.wm.removeKeybinding(tecla);
        this._escuchar('off');
        for (const id of [this._reloj, this._correo])
            GLib.source_remove(id);
        this._mandar();
        this._toma = null;
        this._rastreador.disconnectObject(this);
        this._rastreador = null;
        t.win?.disconnectObject(this);
        t.tapa?.destroy();
        global.compositor.enable_unredirect();
        this._ext.ventanas.sinVideo(null);
    }

    // Nada más lo que cambió.
    _mirar() {
        const t = this._toma;
        if (t.otra)
            this._forma();
        const [punto, mods] = this._rastreador.get_pointer();
        const x = Math.round(punto.x * 10) / 10, y = Math.round(punto.y * 10) / 10, botones = mods & BOTONES;
        if (x === t.x && y === t.y && botones === t.botones)
            return;
        Object.assign(t, {x, y, botones});
        t.puntos.push([ahora(), x, y, botones >> 8]);
    }

    // Qué teclas se anotan: 'off', 'shortcuts' (nada más atajos y las que no escriben) o 'all'. Rust lo
    // dice cuando ya se está grabando, y 'off' en cada pausa. Sin eso no hay nada conectado.
    //
    // A un filtro de Clutter no le llega lo que va a las ventanas: Mutter lo entrega antes. Pero al
    // apretar una tecla le apunta la hora a la ventana que tiene el foco, y en ese momento el evento en
    // curso es la tecla. En el candado, la clave de administrador y los diálogos de la shell no hay
    // ventana con foco, así que lo que se escriba ahí no se ve.
    _escuchar(modo) {
        const t = this._toma;
        if (!t || modo === (t.oido?.modo ?? 'off'))
            return;
        this._mandar();
        if (t.oido) {
            global.display.disconnect(t.oido.foco);
            t.oido.win?.disconnect(t.oido.id);
            // Se quita lo nuestro y queda el de su clase.
            if (t.oido.modo === 'all')
                delete Main.inputMethod.commit;
            t.oido = null;
        }
        if (modo !== 'shortcuts' && modo !== 'all')
            return;
        const oido = t.oido = {modo, lista: [], acento: '', win: null, id: 0, foco: 0};
        const mirar = () => {
            oido.win?.disconnect(oido.id);
            oido.win = global.display.focus_window;
            oido.id = oido.win?.connect('notify::user-time', () => this._tecla()) ?? 0;
        };
        oido.foco = global.display.connect('notify::focus-window', mirar);
        mirar();
        // Lo que IBus arma con varias teclas (á, 你) no vuelve como tecla: se entrega ya escrito.
        if (modo === 'all') {
            Main.inputMethod.commit = function (texto) {
                Object.getPrototypeOf(this).commit.call(this, texto);
                if (oido.win && !enClave())
                    oido.lista.push([ahora(), texto]);
            };
        }
    }

    _tecla() {
        const {oido} = this._toma, e = Clutter.get_current_event();
        if (e?.type() !== Clutter.EventType.KEY_PRESS || Main.sessionMode.isLocked)
            return;
        const k = e.get_key_symbol(), mods = e.get_state();
        // La hora se puede apuntar más de una vez con la misma tecla.
        const cual = `${e.get_time()} ${k}`;
        if (cual === oido.cual)
            return;
        oido.cual = cual;
        const letra = e.get_key_unicode();
        if (noEscribe(k) || SUPER.includes(k) || (mods & COMBINA && !modifica(k))) {
            const repetida = !!(e.get_flags() & Clutter.EventFlags.FLAG_REPEATED);
            if (repetida && k === oido.propia)
                return;
            oido.propia = 0;
            oido.lista.push([ahora(), k, letra ? letra.codePointAt(0) : 0, mods & 0xff, repetida]);
            oido.acento = '';
        } else if (oido.modo === 'all' && !enClave()) {
            if (ACENTOS.has(k)) {
                oido.acento = ACENTOS.get(k);
            } else if (letra && letra >= ' ') {
                oido.lista.push([ahora(), `${letra}${oido.acento}`.normalize('NFC')]);
                oido.acento = '';
            }
        }
    }

    // Esta tecla es un atajo de la grabadora, no de lo que se graba. Se anotó antes de llegar aquí, si
    // había una ventana con foco; las que se repitan mientras siga apretada tampoco cuentan.
    _propia() {
        const oido = this._toma?.oido, e = Clutter.get_current_event();
        if (!oido || !e || oido.cual !== `${e.get_time()} ${e.get_key_symbol()}`)
            return;
        oido.lista.pop();
        oido.propia = e.get_key_symbol();
    }

    // Dónde está lo que se graba de la ventana: su buffer, con la sombra que traiga.
    _caja() {
        const {win, cajas} = this._toma;
        if (!win)
            return;
        const r = win.get_buffer_rect();
        cajas.push([ahora(), r.x, r.y, r.width, r.height]);
        // Quieto, el puntero quedó en otra parte de la ventana.
        this._toma.x = null;
    }

    _forma() {
        const t = this._toma, cuando = ahora();
        t.otra = false;
        if (!this._rastreador.get_pointer_visible()) {
            t.formas.push({t: cuando});
            return;
        }
        const imagen = this._rastreador.get_sprite();
        if (!imagen)
            return;
        if (cuando - t.leida < FORMA) {
            t.otra = true;
            return;
        }
        t.leida = cuando;
        const ancho = imagen.get_width(), alto = imagen.get_height();
        const [hx, hy] = this._rastreador.get_hot();
        leer(imagen, 0, 0, ancho, alto).then(px => {
            t.formas.push({t: cuando, hx: hx / ancho, hy: hy / alto, px: cuadricula(px, ancho, alto)});
        }).catch(e => console.error(`nosbar: grabadora: ${e}`));
    }

    _mandar() {
        const t = this._toma;
        const {puntos, cajas, formas, oido} = t;
        if (oido?.lista.length)
            this._puente.avisar('grabadora.teclas', {teclas: oido.lista.splice(0)});
        if (!puntos.length && !cajas.length && !formas.length)
            return;
        Object.assign(t, {puntos: [], cajas: [], formas: []});
        this._puente.avisar('grabadora.puntero', {puntos, cajas, formas});
    }

    // Tapa lo grabado de un color, nada más en el video. Regresa desde cuándo.
    _tapar() {
        const t = this._toma;
        if (!t)
            throw new Error('no se está grabando');
        const actor = t.win?.get_compositor_private();
        const {x, y, w, h} = t.zona ?? {x: 0, y: 0, w: actor?.width, h: actor?.height};
        t.tapa?.destroy();
        t.tapa = new St.Widget({style: 'background-color: #ff00ff;', x, y, width: w, height: h});
        t.tapa.add_effect(new SoloEnVideo());
        (actor ?? Main.uiGroup).add_child(t.tapa);
        const desde = ahora();
        // Una ventana nada más se vuelve a grabar cuando ella pinta algo.
        actor?.emit('damaged');
        return desde;
    }
}

// El campo dice que lo que se escribe en él es una clave (los programas que lo dicen: GTK, Firefox).
function enClave() {
    const {PASSWORD, PIN} = Clutter.InputContentPurpose;
    return [PASSWORD, PIN].includes(Main.inputMethod.content_purpose);
}

function marco(win) {
    const {x, y, width, height} = win.get_frame_rect();
    return [x, y, width, height];
}

// La imagen en LADO x LADO, dos cifras por cuadro: qué tan opaco y qué tan claro, de 0 a f.
function cuadricula(px, ancho, alto) {
    let r = '';
    for (let j = 0; j < LADO; j++) {
        for (let i = 0; i < LADO; i++) {
            let n = 0, a = 0, luz = 0;
            for (let y = Math.floor(j * alto / LADO); y < Math.max((j + 1) * alto / LADO, Math.floor(j * alto / LADO) + 1) && y < alto; y++) {
                for (let x = Math.floor(i * ancho / LADO); x < Math.max((i + 1) * ancho / LADO, Math.floor(i * ancho / LADO) + 1) && x < ancho; x++) {
                    const k = (y * ancho + x) * 4;
                    n++;
                    a += px[k + 3];
                    luz += px[k + 3] * (px[k] + px[k + 1] + px[k + 2]) / 765;
                }
            }
            r += Math.round(a / n / 17).toString(16) + Math.round(luz / n / 17).toString(16);
        }
    }
    return r;
}
