// Las páginas del instalador. Ninguna sabe en qué escritorio está: eso lo dice su módulo
// (escritorios/) y lo que contesta su revisión. Cada una trae el `cuerpo`, que va en el notch, su
// `isla`, a dónde se va el fantasma y qué hace Escape.

import GLib from 'gi://GLib';
import Gtk from 'gi://Gtk?version=4.0';

import {COLORES} from './aspecto.js';
import {Hilo, Icono, Vista} from './dibujo.js';
import {Tarea} from './guion.js';
import {quieto} from './movimiento.js';
import {boton, clases, columna, escoger, fila, isla, llamar, regresar, rollo, texto, vueltas} from './piezas.js';
import {di} from './textos.js';

const {CENTER} = Gtk.Align;

function cuerpo(ancho, hijos, mas = {}) {
    const c = columna(hijos, '', {spacing: 16, margin_top: 20, margin_bottom: 24, margin_start: 28, margin_end: 28, ...mas});
    const caja = fila([c]);
    c.hexpand = true;
    caja.ancho = ancho;
    return caja;
}

// El título, con lugar para el fantasma si lo lleva y para el botón de cerrar de la mesa.
const cabeza = (hijos, mas = {}) => fila(hijos, '', {spacing: 12, height_request: 36, margin_end: 32, ...mas});

// ---------------------------------------------------------------- inicio

const GRANDE = 124;

// El fantasma grande y una palabra: así empieza y así termina.
class Cara {
    constructor(app, palabra, {clase = 'marca', tono, ojos, salto = 0} = {}) {
        this.app = app;
        this._hueco = new Gtk.Box({width_request: GRANDE, height_request: GRANDE, halign: CENTER});
        this.palabra = texto(palabra, clase, {xalign: 0.5, wrap: true, justify: Gtk.Justification.CENTER, ellipsize: 0});
        this.cuerpo = cuerpo(440, [this._hueco, this.palabra], {margin_top: 48, margin_bottom: 36, spacing: 12});
        this.camino = {tono, ojos, salto, ms: 560};
    }

    ancla = () => this.app.mesa.lugar(this._hueco, {x: GRANDE / 2, y: GRANDE / 2, t: GRANDE});
    mira = true;
}

export class Inicio extends Cara {
    constructor(app) {
        super(app, 'nosbar');
        const {instalado} = app.revision;
        this.isla = instalado ? isla(
            boton({nombre: di('actualizar'), clase: 'principal'}, () => app.ir(new Revision(app))),
            boton({nombre: di('desinstalar')}, () => app.ir(new Seguro(app)))
        ) : isla(boton({nombre: di('instalar'), clase: 'principal'}, () => app.ir(new Revision(app))));
        this.foco = this.isla.get_first_child();
        this.enseña = instalado;
        const {escritorios} = app;
        if (escritorios.length > 1) {
            const cuales = escritorios.map(e => new Gtk.ToggleButton({label: e.nombre}));
            escoger(cuales, escritorios.indexOf(app.escritorio), i => app.cambiar(escritorios[i]));
            this.cuerpo.get_first_child().append(fila(cuales, 'tramo', {halign: CENTER, margin_top: 8}));
        }
    }

    atras() {
        this.app.cerrar();
    }
}

class Seguro extends Cara {
    constructor(app) {
        super(app, di('seguro'));
        this.isla = isla(regresar(() => this.atras()),
            boton({nombre: di('desinstalar'), clase: 'peligro'}, () => app.ir(new Trabajo(app, 'desinstalar'))));
        this.foco = this.isla.get_first_child();
    }

    atras() {
        this.app.ir(new Inicio(this.app), -1);
    }
}

// En un escritorio sin módulo.
export class SinModulo extends Cara {
    constructor(app, nombre) {
        super(app, di('sinModulo').replace('%s', nombre || di('esteEscritorio')), {clase: 'titulo', tono: 'texto3'});
        this.isla = isla(boton({nombre: di('cerrar'), clase: 'principal'}, () => app.cerrar()));
        this.foco = this.isla.get_first_child();
    }

    atras() {
        this.app.cerrar();
    }
}

// ---------------------------------------------------------------- revisión

const RENGLON = 34;
const PESO = {version: 0, necesario: 1, aviso: 2, programa: 3, fuente: 4};

class Revision {
    constructor(app) {
        this.app = app;
        this._cuenta = texto('', 'tenue fuerte cifra', {margin_top: 5});
        this._lista = columna([], 'lista');
        this._rollo = rollo(this._lista, {max_content_height: RENGLON * 9});
        this.cuerpo = cuerpo(500, [cabeza([new Gtk.Box({width_request: 26}), texto(di('revision'), 'titulo'), this._cuenta]), this._rollo]);
        // Tiene el foco desde el principio, aunque no haga nada hasta que se acabe de revisar.
        this._sigue = boton({nombre: di('sigue'), icono: 'sigue', clase: 'redondo principal espera', solo: true}, () => this._listo && this._seguir());
        this.isla = isla(regresar(() => this.atras()), this._sigue);
        this.foco = this._sigue;
        this.camino = {ms: 460};
    }

    // Junto al título, o en el renglón que va revisando.
    ancla = () => this.app.mesa.lugar(this.cuerpo, {x: 28 + 13, y: this._en === undefined ? 20 + 18 : 20 + 36 + 16 + RENGLON * (this._en + 0.5), t: 26});

    async entra() {
        const {app} = this;
        let r;
        try {
            r = await app.revision.todo;
        } catch (e) {
            app.ir(new Fallo(app, {titulo: di('revision'), registro: e.message, otra: () => app.otraVez(() => new Revision(app))}));
            return;
        }
        // Primero lo que falta, en el orden en que importa.
        const cosas = r.cosas.toSorted((a, b) => a.esta - b.esta || PESO[a.clase] - PESO[b.clase]);
        const revisadas = cosas.filter(c => c.clase !== 'aviso');
        const faltan = cosas.filter(c => c.clase === 'necesario' && !c.esta);
        const iconos = cosas.map((c, i) => this._renglon(c, i));
        this._cuenta.label = `${revisadas.filter(c => c.esta).length}/${revisadas.length}`;
        // El fantasma baja revisando los que se ven; los demás ya quedaron.
        const marca = i => iconos[i]?.marca();
        const ven = Math.min(cosas.length, 9);
        if (!quieto()) {
            await app.duerme(260);
            for (let i = 0; i < ven && app.pagina === this; i++) {
                this._en = i;
                app.fantasma.ver(0, 1);
                app.fantasma.ir(this.ancla, {ms: 90});
                // Se come el punto y deja la marca.
                iconos[i].icono.opacity = 0;
                await app.duerme(i ? 70 : 150);
                marca(i);
            }
        }
        iconos.forEach((_f, i) => marca(i));
        if (app.pagina !== this)
            return;
        // Si falta algo necesario, se queda en su renglón.
        this._en = faltan.length ? 0 : undefined;
        if (faltan.length)
            iconos[0].icono.opacity = 0;
        app.fantasma.ver(faltan.length ? 1 : 0, 0);
        app.fantasma.ir(this.ancla, {ms: 420, tono: faltan.length ? 'rojo' : 'acento'});
        if (faltan.length) {
            this._sigue = boton({nombre: di('otra'), icono: 'otra', clase: 'principal'}, () => app.otraVez(() => new Revision(app)));
            this.isla = isla(regresar(() => this.atras()), this._sigue);
            app.mesa.cambiaIsla(this.isla);
        }
        this._listo = true;
        this._sigue.remove_css_class('espera');
        this._sigue.grab_focus();
    }

    // Uno por cosa: su estado, su nombre y para qué sirve. Regresa quién le pone la marca.
    _renglon({clase, esta, nombre, para}, i) {
        const {escritorio} = this.app;
        const necesario = clase === 'necesario', aviso = clase === 'aviso' || clase === 'version';
        const icono = new Icono('punto', 18, 'apagado');
        const dice = clase === 'aviso' ? di(escritorio.avisos?.[nombre] ?? nombre) : nombre;
        const razon = clase === 'aviso' ? para[0] : clase === 'version' ? esta ? '' : di(escritorio.version ?? 'falta') : di(para);
        const r = fila([
            fila([icono], '', {width_request: 26, halign: CENTER, homogeneous: true}),
            texto(dice, esta || aviso ? 'fuerte' : necesario ? 'fuerte rojo' : 'fuerte'),
            texto(razon, 'tenue', {hexpand: true, ellipsize: 3}),
            !esta && necesario && texto(di('falta'), 'fuerte rojo', {xalign: 1}),
        ], `renglon${i < 9 ? ' entra' : ''}`);
        llamar(r, `${dice}: ${esta ? '✓' : di('falta')}`);
        this._lista.append(r);
        return {icono, marca: () => {
            icono.opacity = 1;
            icono.nombre = esta ? 'palomita' : aviso ? 'aviso' : 'tache';
            icono.remove_css_class('apagado');
            icono.add_css_class(esta ? 'texto' : aviso ? 'amarillo' : necesario ? 'rojo' : 'apagado');
        }};
    }

    _seguir() {
        const {app} = this;
        // Al actualizar no se escoge nada: ya está en Ajustes.
        const hay = !app.revision.instalado && Opciones.sirven(app);
        app.ir(hay ? new Opciones(app) : new Trabajo(app, app.revision.instalado ? 'actualizar' : 'instalar'));
    }

    atras() {
        this.app.ir(new Inicio(this.app), -1);
    }
}

// ---------------------------------------------------------------- opciones

const LADOS = ['top', 'left', 'right'];

class Opciones {
    static sirven({escritorio, revision}) {
        const {posicion, acento} = escritorio.ajustes ?? {};
        return posicion in revision.ajustes || acento in revision.ajustes || escritorio.atajos && revision.atajos.length > 0;
    }

    constructor(app) {
        this.app = app;
        const {escritorio, revision, elegido} = app, {posicion, acento} = escritorio.ajustes ?? {};
        const partes = [];
        const parte = (nombre, w, alLado) => partes.push(columna([
            fila([texto(di(nombre), 'tenue fuerte', {hexpand: true}), alLado]), w,
        ], '', {spacing: 10}));
        if (posicion in revision.ajustes) {
            elegido.posicion ??= revision.ajustes[posicion];
            this._vistas = LADOS.map(l => new Vista(l, app.aspecto));
            const cartas = LADOS.map((l, i) => clases(new Gtk.ToggleButton({
                child: columna([this._vistas[i], new Gtk.Label({label: di(l), css_classes: ['fuerte']})]), hexpand: true,
            }), 'carta'));
            escoger(cartas, LADOS.indexOf(elegido.posicion), i => {
                elegido.posicion = LADOS[i];
                app.fantasma.ir(this.ancla, {ms: 380, salto: 26});
            });
            parte('posicion', fila(cartas, '', {spacing: 10, homogeneous: true}));
        }
        if (acento in revision.ajustes) {
            elegido.acento ??= revision.ajustes[acento];
            const todos = ['system', ...COLORES];
            const muestras = todos.map(c => clases(new Gtk.ToggleButton({halign: CENTER, valign: CENTER, tooltip_text: di(c)}), 'muestra', c));
            const iconos = todos.map(c => new Icono(c === 'system' ? 'sistema' : 'palomita', 18));
            muestras.forEach((m, i) => {
                m.child = iconos[i];
                llamar(m, di(todos[i]));
            });
            const marca = () => iconos.forEach((ic, i) => {
                const este = todos[i] === elegido.acento;
                ic.nombre = todos[i] === 'system' && !este ? 'sistema' : 'palomita';
                ic.opacity = este || todos[i] === 'system' ? 1 : 0;
            });
            escoger(muestras, todos.indexOf(elegido.acento), i => {
                elegido.acento = todos[i];
                app.aspecto.ponAcento(elegido.acento);
                marca();
            });
            marca();
            parte('acento', vueltas(muestras, {parejos: true, aire: 4}));
            app.aspecto.ponAcento(elegido.acento);
        }
        if (escritorio.atajos && revision.atajos.length) {
            elegido.atajos ??= true;
            const quien = ['nosbar', escritorio.atajos].map(label => new Gtk.ToggleButton({label}));
            escoger(quien, elegido.atajos ? 0 : 1, i => (elegido.atajos = i === 0));
            const teclas = deTeclas(revision.atajos).map(label => new Gtk.Label({label, css_classes: ['tecla']}));
            parte('atajos', vueltas(teclas), fila(quien, 'tramo'));
        }
        this._dentro = columna(partes, '', {spacing: 20});
        this._rollo = rollo(this._dentro);
        this.cuerpo = cuerpo(560, [cabeza([texto(di('opciones'), 'titulo')]), this._rollo]);
        this.isla = isla(regresar(() => this.atras()), boton({nombre: di('instalar'), clase: 'principal'}, () => app.ir(new Trabajo(app, 'instalar'))));
        this.foco = this.isla.get_last_child();
        this.camino = {ms: 520, salto: 18};
    }

    // En la pantalla escogida, y escondido si no se ve.
    ancla = () => {
        const v = this._vistas?.[LADOS.indexOf(this.app.elegido.posicion)];
        const a = v ? this.app.mesa.lugar(v, v.centro) : null;
        return a ?? this.app.mesa.lugar(this.cuerpo, {x: this.cuerpo.get_width() - 80, y: 38, t: 26});
    };

    atras() {
        this.app.ir(new Revision(this.app), -1);
    }
}

// Super+V, Super+A, Shift+Super+S → Super V A ⇧S.
function deTeclas(atajos) {
    const suben = {Up: '↑', Down: '↓', Left: '←', Right: '→', period: '.', comma: ',', slash: '/', Print: 'Impr'};
    const nombres = atajos.map(a => {
        const mods = [...a.matchAll(/<(\w+)>/g)].map(m => m[1]), k = a.replace(/<\w+>/g, '');
        const signo = {Shift: '⇧', Control: '⌃', Primary: '⌃', Alt: '⌥'};
        const otros = mods.filter(m => m !== 'Super').map(m => signo[m] ?? `${m} `).join('');
        return {conSuper: mods.includes('Super'), dice: `${otros}${suben[k] ?? (k.length === 1 ? k.toUpperCase() : k)}`};
    });
    return [...nombres.some(n => n.conSuper) ? ['Super'] : [], ...new Set(nombres.map(n => n.dice))];
}

// ---------------------------------------------------------------- instalar, actualizar y quitar

// Lo que ocupa compilar en el hilo; el resto es de los demás pasos.
const COMPILAR = 0.8;
const TITULOS = {instalar: 'instalando', actualizar: 'actualizando', desinstalar: 'desinstalando'};
const reloj = s => `${Math.floor(s / 60)}:${String(Math.floor(s % 60)).padStart(2, '0')}`;

class Trabajo {
    constructor(app, que) {
        this.app = app;
        this._que = que;
        this._tiempo = texto('', 'tenue fuerte cifra', {margin_top: 5, hexpand: true});
        this._ver = boton({nombre: di('registro'), icono: 'registro', clase: 'suelto', solo: true, Tipo: Gtk.ToggleButton});
        this._ver.connect('toggled', () => {
            this._pila.visible_child_name = this._ver.active ? 'registro' : 'pasos';
            this.cuerpo.ancho = this._ver.active ? 680 : 440;
            app.mesa.notch.crecer();
        });
        this._lista = columna([], 'lista');
        [this._registro, this._letras] = registro();
        this._pila = new Gtk.Stack({vhomogeneous: false, hhomogeneous: false, transition_type: Gtk.StackTransitionType.CROSSFADE, transition_duration: 180});
        this._pila.add_named(rollo(this._lista), 'pasos');
        this._registro.min_content_height = 90;
        this._registro.max_content_height = 320;
        this._registro.height_request = -1;
        this._pila.add_named(this._registro, 'registro');
        this.cuerpo = cuerpo(440, [cabeza([texto(di(TITULOS[que]), 'titulo'), this._tiempo, this._ver], {margin_end: 28}), this._pila]);
        this.hilo = new Hilo(app.aspecto);
        this.hilo.alMover = () => app.fantasma.queue_draw();
        llamar(this.hilo, di(TITULOS[que]));
        this.isla = fila([this.hilo], 'isla hilo');
        this.isla.ancho = 560;
        this.foco = this._ver;
        this.camino = {ms: 620, salto: 30};
        this._pasos = new Map();
    }

    ancla = () => {
        const c = this.hilo.centro;
        return this.app.mesa.lugar(this.hilo, c);
    };

    entra() {
        const {app} = this, {escritorio, raiz} = app;
        this._empezo = GLib.get_monotonic_time();
        const guion = this._que === 'desinstalar' ? escritorio.desinstalar(raiz)
            : escritorio.instalar(raiz, {ajustes: this._que === 'instalar' ? app.ajustes() : [], atajos: app.elegido.atajos ?? true});
        this.tarea = new Tarea(guion, {
            pasos: ids => this._poner(ids),
            paso: id => this._paso(id),
            avance: a => this._avance(a),
            renglon: r => this._renglon(r),
            fin: f => this._fin(f),
        });
        app.enCurso = this;
        this._id = GLib.timeout_add(GLib.PRIORITY_DEFAULT, 1000, () => {
            this._tiempo.label = reloj((GLib.get_monotonic_time() - this._empezo) / 1e6);
            // Sin saber cuánto falta, uno por segundo.
            if (this.hilo.suelto && !quieto() && !this._pregunta) {
                this.hilo.paso();
                app.fantasma.ver(this.hilo.mira, 0);
            }
            return GLib.SOURCE_CONTINUE;
        });
        this._tiempo.label = reloj(0);
    }

    _poner(ids) {
        ids.forEach((id, i) => {
            const icono = new Icono('punto', 18, 'apagado');
            const dato = texto('', 'tenue cifra', {hexpand: true, xalign: 1});
            const nombre = texto(di(this.app.escritorio.pasos?.[id] ?? id), 'fuerte apagado');
            const r = fila([icono, nombre, dato], 'renglon entra');
            this._lista.append(r);
            this._pasos.set(id, {i, icono, nombre, dato});
        });
        this.app.mesa.notch.crecer();
    }

    _paso(id) {
        const antes = this._ahora;
        if (antes)
            this._hecho(antes);
        const p = this._pasos.get(id);
        if (!p)
            return;
        this._ahora = p;
        p.id = id;
        p.nombre.remove_css_class('apagado');
        clases(p.icono, 'acento').remove_css_class('apagado');
        // Compilar tiene su propia cuenta, y mientras cargo no la dé (baja cosas, espera) el fantasma
        // anda suelto. Los demás van parejos.
        if (id === 'compilar') {
            this.hilo.suelta();
        } else {
            this.app.mesa.cerrar.sensitive = false;
            this._desde ??= {v: antes?.id === 'compilar' ? COMPILAR : 0, i: p.i};
            const n = this._pasos.size - this._desde.i;
            this.hilo.mide(this._desde.v + (1 - this._desde.v) * (p.i - this._desde.i + 0.5) / n);
        }
    }

    _hecho(p) {
        p.icono.nombre = 'palomita';
        p.icono.remove_css_class('acento');
        p.dato.label = '';
    }

    _avance({hechas, todas, nombres}) {
        if (this._ahora?.id !== 'compilar')
            return;
        const suya = nombres.length > 0 && nombres.every(n => /^nosbar\b/.test(n));
        // Las demás se cuentan; nosbar es una sola pieza y tarda lo que tarda.
        if (suya && hechas > 0) {
            this._ahora.dato.label = 'nosbar';
            if (!this._sola)
                this.hilo.suelta();
            this._sola = true;
        } else if (!this._sola) {
            this._ahora.dato.label = `${nombres[0] ? `${nombres[0].replace(/\(.*/, '')}  ` : ''}${hechas}/${todas}`;
            if (this._quieto())
                this.hilo.mide(COMPILAR * hechas / todas, 220);
        }
        this.app.fantasma.ver(this.hilo.mira, 0);
    }

    // El fantasma ya llegó al hilo.
    _quieto() {
        return GLib.get_monotonic_time() - this._empezo > 6e5;
    }

    _renglon(r) {
        const abajo = this._registro.vadjustment;
        const pegado = abajo.value + abajo.page_size >= abajo.upper - 30;
        this._letras.insert(this._letras.get_end_iter(), `${r}\n`, -1);
        if (pegado)
            GLib.idle_add(GLib.PRIORITY_LOW, () => (abajo.value = abajo.upper, GLib.SOURCE_REMOVE));
    }

    async _fin({bien, parado, como, registro: todo}) {
        const {app} = this;
        this.deja();
        if (this._pregunta)
            this._sinPregunta();
        if (parado) {
            app.otraVez(() => new Inicio(app), -1);
            return;
        }
        if (!bien) {
            const nombre = this._ahora ? di(app.escritorio.pasos?.[this._ahora.id] ?? this._ahora.id) : di(TITULOS[this._que]);
            app.ir(new Fallo(app, {titulo: nombre, registro: todo, otra: () => app.otraVez(() => new Trabajo(app, this._que))}));
            return;
        }
        if (this._ahora)
            this._hecho(this._ahora);
        await this.hilo.mide(1, 420);
        await app.duerme(180);
        app.ir(new Listo(app, this._que, como));
    }

    // Se fue de la página.
    deja() {
        if (this._id)
            GLib.source_remove(this._id);
        this._id = 0;
        this.app.enCurso = null;
        this.app.mesa.cerrar.sensitive = true;
    }

    // Compilando se puede parar, pero pregunta; lo demás dura un momento y se deja terminar.
    atras() {
        if (this._ahora?.id !== 'compilar')
            return;
        if (this._pregunta) {
            this._sinPregunta();
            return;
        }
        const {app} = this;
        const seguir = boton({nombre: di('sigue'), clase: 'principal'}, () => this._sinPregunta());
        const hueco = new Gtk.Box({width_request: 44});
        this._pregunta = isla(hueco, seguir, boton({nombre: di('detener')}, () => this.tarea.parar()));
        app.mesa.cambiaIsla(this._pregunta);
        app.fantasma.ir(() => app.mesa.lugar(hueco, {x: 24, y: hueco.get_height() / 2, t: 26}), {ms: 420, salto: 20});
        seguir.grab_focus();
    }

    _sinPregunta() {
        this._pregunta = null;
        this.app.mesa.cambiaIsla(this.isla, -1);
        this.app.fantasma.ir(this.ancla, {ms: 420, salto: 20});
        this._ver.grab_focus();
    }
}

function registro() {
    const letras = new Gtk.TextBuffer();
    const vista = new Gtk.TextView({
        buffer: letras, editable: false, cursor_visible: false, accepts_tab: false, wrap_mode: Gtk.WrapMode.WORD_CHAR,
        top_margin: 12, bottom_margin: 12, left_margin: 14, right_margin: 14,
    });
    return [clases(rollo(vista, {overflow: Gtk.Overflow.HIDDEN}), 'registro'), letras];
}

// ---------------------------------------------------------------- el final

class Listo extends Cara {
    constructor(app, que, como) {
        const quitado = que === 'desinstalar';
        super(app, di('listo'), {tono: quitado ? 'texto3' : 'acento', ojos: quitado ? 'abiertos' : 'felices', salto: 40});
        const ultimo = quitado ? null : app.escritorio.ultimo?.(como);
        this.isla = ultimo ? isla(
            boton({nombre: di(ultimo.nombre), icono: ultimo.icono, clase: 'principal'}, () => app.alFinal(ultimo)),
            boton({nombre: di('luego')}, () => app.cerrar())
        ) : isla(boton({nombre: di('cerrar'), clase: 'principal'}, () => app.cerrar()));
        this.foco = this.isla.get_first_child();
        this.enseña = !quitado;
        this._quitado = quitado;
    }

    async entra() {
        const {app} = this;
        app.mesa.donde = app.donde;
        if (this._quitado)
            return;
        await app.duerme(quieto() ? 0 : 520);
        app.fantasma.fiesta();
        await app.duerme(2400);
        if (app.pagina === this) {
            app.fantasma.ojos = 'abiertos';
            app.fantasma.queue_draw();
        }
    }

    atras() {
        this.app.cerrar();
    }
}

class Fallo {
    constructor(app, {titulo, registro: todo, otra}) {
        this.app = app;
        const [vista, letras] = registro();
        // Lo último, y si dice dónde está el error, desde ahí; completo va en el botón de copiar.
        const fin = todo.split('\n').slice(-40), error = fin.findIndex(r => /^error/i.test(r));
        letras.set_text((error < 0 ? fin.slice(-14) : fin.slice(error)).join('\n'), -1);
        vista.max_content_height = 300;
        this.cuerpo = cuerpo(640, [cabeza([new Gtk.Box({width_request: 26}), texto(`${di('fallo')}: ${titulo}`, 'titulo')]), vista]);
        this.isla = isla(
            boton({nombre: di('copiar'), icono: 'copiar'}, b => {
                b.get_clipboard().set(todo);
                b.child.get_first_child().nombre = 'palomita';
                b.child.get_last_child().label = di('copiado');
            }),
            boton({nombre: di('reintentar'), icono: 'otra', clase: 'principal'}, otra));
        this.foco = this.isla.get_last_child();
        this.camino = {ms: 560, salto: 20, tono: 'rojo', ojos: 'tache'};
    }

    ancla = () => this.app.mesa.lugar(this.cuerpo, {x: 28 + 13, y: 20 + 18, t: 26});

    atras() {
        this.app.cerrar();
    }
}

