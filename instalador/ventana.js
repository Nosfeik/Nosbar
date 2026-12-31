// La ventana del instalador: el fantasma, la mesa y el paso de una página a otra. GJS y GTK4, nada
// más, y sin saber del escritorio: lo que cambia entre uno y otro está en escritorios/.
import Gdk from 'gi://Gdk?version=4.0';
import Gio from 'gi://Gio';
import GLib from 'gi://GLib';
import Gtk from 'gi://Gtk?version=4.0';

import {Aspecto} from './aspecto.js';
import {escritorios} from './escritorios/indice.js';
import {correr, revisar} from './guion.js';
import {Amplia, Mesa} from './mesa.js';
import {quieto} from './movimiento.js';
import {Inicio, SinModulo} from './paginas.js';
import {boton, fila} from './piezas.js';
import {di, hablar} from './textos.js';

const AQUI = Gio.File.new_for_uri(import.meta.url).get_parent().get_path();

// Los comandos de un escritorio, pero de mentiras.
function simulado(modulo, simula) {
    const guion = que => ({argv: [`${AQUI}/simulacro`, que], entorno: {SIMULA: simula, ESCRITORIO: modulo.id}});
    const con = (que, {argv}) => ({...guion(que), argv: [...guion(que).argv, ...argv.slice(1)]});
    return {
        ...modulo,
        revisar: () => guion('revisar'),
        instalar: (...a) => con('instalar', modulo.instalar(...a)),
        desinstalar: () => guion('desinstalar'),
        ultimo: como => modulo.ultimo?.(como) && {...modulo.ultimo(como), argv: ['true']},
    };
}

class Instalador {
    constructor(opciones) {
        this._opciones = opciones;
        this.raiz = GLib.path_get_dirname(AQUI);
        this.elegido = {};
    }

    async abrir(alSalir) {
        const o = this._opciones, entorno = n => GLib.getenv(n);
        const todos = (await escritorios()).map(e => o.simular ? simulado(e, o.simula) : e);
        const modulo = todos.find(e => o.escritorio ? e.id === o.escritorio : e.detecta(entorno));
        this.escritorio = modulo;
        // Los que se pueden escoger al empezar: cada uno es otra sesión, y da igual en cuál se esté.
        this.escritorios = todos.filter(e => e === modulo || e.esta()).sort((a, b) => a.nombre.localeCompare(b.nombre));
        this._alSalir = alSalir;
        if (modulo)
            this._revisar();
        // Ya puesto, habla como la barra; si no, como la sesión.
        hablar(o.idioma || (this.revision?.instalado && !o.simular ? this.revision.idioma || 'en' : ''));

        const w = this.ventana = new Gtk.Window({title: 'nosbar', default_width: 860, default_height: 540});
        // Sin barra de título: la figura la pone la mesa, que también sirve para mover la ventana.
        w.set_titlebar(new Gtk.Box({visible: false}));
        this.aspecto = new Aspecto(w.get_display(), {sistema: this.revision?.acento, sinPreferencia: modulo?.sinPreferencia});
        if (this.revision?.instalado && this.revision.propio)
            this.aspecto.ponAcento(this.revision.propio);
        const cerrar = boton({nombre: di('cerrar'), icono: 'tache', clase: 'suelto', solo: true, tam: 16}, () => this.pedirCerrar());
        this.mesa = new Mesa(this.aspecto, cerrar);
        this.fantasma = this.mesa.fantasma;
        w.child = new Gtk.WindowHandle({child: fila([this.mesa], '', {layout_manager: new Amplia()})});
        const ajustes = Gtk.Settings.get_default();
        const calma = () => quieto() ? w.add_css_class('quieto') : w.remove_css_class('quieto');
        ajustes.connect('notify::gtk-enable-animations', calma);
        ajustes.connect('notify::gtk-interface-reduced-motion', calma);
        calma();
        w.connect('close-request', () => {
            if (this.enCurso) {
                this.enCurso.atras();
                return true;
            }
            this._acabar();
            return true;
        });

        const teclas = new Gtk.EventControllerKey({propagation_phase: Gtk.PropagationPhase.CAPTURE});
        teclas.connect('key-pressed', (_t, tecla) => {
            if (tecla !== Gdk.KEY_Escape)
                return false;
            this.pagina.atras?.();
            return true;
        });
        w.add_controller(teclas);
        const raton = new Gtk.EventControllerMotion();
        raton.connect('motion', (_r, x, y) => this._seguir(x, y));
        raton.connect('leave', () => this.pagina.mira && !quieto() && this.fantasma.ver(0, 0, 300));
        this.mesa.add_controller(raton);

        this.mesa.donde = this.donde;
        const nombre = o.escritorio || (entorno('XDG_CURRENT_DESKTOP') ?? '').split(':')[0];
        this.ir(modulo ? new Inicio(this) : new SinModulo(this, nombre));
        // Cuando se sepa de qué lado está, se acomoda ahí.
        this.revision?.todo.then(() => {
            this.mesa.donde = this.donde;
            this.mesa.queue_draw();
        }, () => {});
        w.present();
    }

    _revisar() {
        this.revision = revisar(this.escritorio.revisar(this.raiz));
    }

    // Otro de los que hay en la máquina.
    cambiar(escritorio) {
        this.escritorio = escritorio;
        this.elegido = {};
        this._revisar();
        this.ir(new Inicio(this), 0);
    }

    // Vuelve a revisar y regresa a la página que se le diga.
    otraVez(pagina, sentido = 1) {
        this._revisar();
        this.ir(pagina(), sentido);
    }

    // De qué lado va la barra.
    get donde() {
        const lado = this.elegido.posicion ?? this.revision?.ajustes[this.escritorio.ajustes?.posicion];
        return ['left', 'right'].includes(lado) ? lado : 'top';
    }

    // Lo que se escogió y no es lo que ya está.
    ajustes() {
        const {ajustes = {}} = this.escritorio, {revision, elegido} = this;
        return ['posicion', 'acento'].filter(k => elegido[k] !== undefined && elegido[k] !== revision.ajustes[ajustes[k]])
            .map(k => [ajustes[k], elegido[k]]);
    }

    ir(pagina, sentido = 1) {
        this.pagina?.deja?.();
        this.pagina = pagina;
        this.mesa.poner(pagina, sentido);
        if (pagina.enseña !== undefined && !pagina._quitado)
            this.mesa.ensenar(pagina.enseña);
        if (pagina._quitado)
            this.mesa.ensenar(false);
        this.fantasma.ver(0, 0);
        this.fantasma.ir(pagina.ancla, pagina.camino);
        pagina.foco?.grab_focus();
        pagina.entra?.();
    }

    // El fantasma grande sigue al puntero.
    _seguir(x, y) {
        const l = this.fantasma.lugar;
        if (!this.pagina.mira || !l || quieto())
            return;
        const [dx, dy] = [x - l.x, y - l.y], lejos = Math.hypot(dx, dy) || 1;
        const cuanto = Math.min(1, lejos / 160);
        this.fantasma.ver(dx / lejos * cuanto, dy / lejos * cuanto, 90);
    }

    duerme(ms) {
        return new Promise(r => GLib.timeout_add(GLib.PRIORITY_DEFAULT, ms, () => (r(), GLib.SOURCE_REMOVE)));
    }

    pedirCerrar() {
        this.ventana.close();
    }

    cerrar() {
        this._acabar();
    }

    alFinal({argv}) {
        try {
            correr(argv);
        } catch (e) {
            console.error(e.message);
        }
        this._acabar();
    }

    _acabar() {
        this.pagina.deja?.();
        this.mesa.vaciar();
        this.ventana.destroy();
        this._alSalir();
    }
}

export const abrir = (opciones, alSalir) => new Instalador(opciones).abrir(alSalir);
