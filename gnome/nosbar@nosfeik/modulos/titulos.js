import Clutter from 'gi://Clutter';
import GLib from 'gi://GLib';
import Graphene from 'gi://Graphene';
import Meta from 'gi://Meta';
import St from 'gi://St';

import * as Main from 'resource:///org/gnome/shell/ui/main.js';

import {alApretar, taparHastaSoltar} from '../apretar.js';
import {buscarBotones, PASO} from '../botones.js';

// Las que al quitarles su barra se quedan sin botones: la cápsula les flota en la esquina.
export const SIN_BARRA = ['kitty'];

// Las que pintan sus botones adentro de su propia barra: se les tapan con el color de ahí mismo y
// la cápsula va encima. Medido desde la orilla derecha, en px: de dónde a dónde hay que tapar y a
// qué altura va el centro; `orilla`, si su barra no llega a la de la ventana; `titulo`, lo ancho
// del suyo, si lo escribe al centro. La que los cambia de lugar trae `centros`, las alturas en las que
// pueden andar: se buscan ahí, y si no están (o no son esos) no se tapa nada y la cápsula va suelta.
export const PROPIOS = {
    // Su barra de herramientas, la de la orilla y la fila de pestañas, según cómo la acomoden.
    'ardia': {centros: [30.4, 23.3, 20.6]},
    'com.anthropic.Claude': {tapa: [118, 8], centro: 23},
    'com.microsoft.VSCode': {tapa: [96, 8], centro: 17},
    'md.obsidian.Obsidian': {tapa: [130, 12], centro: 20},
};

// Lo mismo que en las barras de GTK (shell/src/services/windows/gtk4.css).
const CAPSULA = 28;
const ORILLA = 9;
// Lo que se acerca el puntero a la orilla de arriba para que salga la cápsula suelta.
const CERCA = 10;
const ESPERA = 600;
// Cada cuánto se vuelve a leer su color, si la app se está repintando.
const RELEE = 600;
// De los botones que se buscan, desde el centro del primero: lo que se tapa, dónde se lee el color y
// dónde empieza la cápsula.
const TAPA = [-17, 2 * PASO + 7];
const COLOR = -15;
const EMPIEZA = -6;

const BOTONES = {
    minimize: ['window-minimize-symbolic', 'Minimize', w => w.can_minimize(), w => w.minimize()],
    maximize: ['window-maximize-symbolic', 'Maximize', w => w.can_maximize(), w => alternar(w)],
    close: ['window-close-symbolic', 'Close', w => w.can_close(), w => w.delete(global.get_current_time())],
};

function alternar(win) {
    if (win.is_maximized())
        win.unmaximize();
    else if (win.can_maximize())
        win.maximize();
}

// La barra de una ventana que no la trae de GTK, pintada encima de la suya: el color sale de la
// propia ventana. Con `alto` 0 no hay barra: nada más la cápsula, que asoma al acercarse arriba.
export class Titulo {
    constructor(marco) {
        this._marco = marco;
        this._win = marco.win;
        // Acomodados a mano: St regresa los márgenes a los del CSS cada vez que cambia un estilo.
        this.actor = new St.Widget({style_class: 'nosbar-titulo'});
        this._zona = new St.Widget({reactive: true});
        this._texto = new St.Label({style_class: 'nosbar-titulo-texto'});
        this._centro = new St.Bin({child: this._texto, x_align: Clutter.ActorAlign.CENTER});
        this._tapas = [new St.Widget(), new St.Widget()];
        this._capsula = new St.BoxLayout({style_class: 'nosbar-capsula', reactive: true});
        for (const a of [...this._tapas, this._zona, this._centro, this._capsula])
            this.actor.add_child(a);
        marco.actor.add_child(this.actor);

        this._zona.connect('button-press-event', (_a, e) => this._aprieta(e));
        this._zona.connect('motion-event', (_a, e) => this._arrastra(e));
        this._zona.connect('button-release-event', () => this._suelta());
        this._zona.connect('touch-event', (_a, e) => this._toca(e));
        for (const a of [this._zona, this._capsula]) {
            a.track_hover = true;
            a.connect('notify::hover', () => this._cerca());
        }

        this._win.connectObject(
            'notify::title', () => this._escribe(),
            'notify::appears-focused', () => this._foco(),
            'notify::maximized-horizontally', () => this._iconos(),
            'notify::maximized-vertically', () => this._iconos(),
            this);
        marco.preferencias.connectObject('changed::button-layout', () => {
            this._botones();
            marco.cambio();
        }, this);
        marco.actor.connectObject('damaged', () => {
            this.revisar();
            this._relee();
        }, this);
        this._botones();
        this._escribe();
        this._foco();
    }

    destroy() {
        this._win.disconnectObject(this);
        this._marco.preferencias.disconnectObject(this);
        if (!this._marco.actor.is_destroyed())
            this._marco.actor.disconnectObject(this);
        if (this._reloj)
            GLib.source_remove(this._reloj);
        this._olvidaEspera();
        this.actor.destroy();
        this._marco = null;
    }

    // En px desde la esquina de la ventana. Con `propio` (de PROPIOS) la barra es la de la app.
    acomodar({x, y, ancho, alto, radio, texto, propio}) {
        this._centros = propio?.centros;
        this._mide = ancho;
        if (this._centros)
            propio = this._hallado && this._medidas(this._hallado);
        const arriba = propio ? propio.centro - CAPSULA / 2 : alto ? Math.max(0, Math.min(ORILLA, alto - CAPSULA)) : ORILLA;
        const orilla = propio?.orilla ?? ORILLA;
        this.actor.set_position(x, y);
        this._alto = alto;
        this.actor.set_size(ancho, alto || arriba + CAPSULA);
        this._capsula.set_position(propio?.capsula ?? (this._izquierda ? ORILLA : ancho - orilla - this._ancho), arriba);

        for (const t of this._tapas)
            t.visible = false;
        if (propio) {
            const [desde, hasta] = propio.tapa;
            const alta = propio.alta ?? Math.min(propio.centro, CAPSULA / 2 + 4);
            this._tapa(0, ancho - desde, propio.centro - alta, desde - hasta, alta * 2);
            if (propio.titulo && !texto)
                this._tapa(1, (ancho - propio.titulo) / 2, propio.centro - alta, propio.titulo, alta * 2);
            // La app no se entera de que el puntero anda por sus botones; en la mera orilla sí, que
            // de ahí se redimensiona.
            if (this._centros) {
                // Junto tiene otros botones de la app: nada más lo que se tapa.
                this._zona.set_position(ancho - desde, propio.centro - alta);
                this._zona.set_size(desde - hasta, alta * 2);
            } else {
                this._zona.set_position(ancho - desde, 4);
                this._zona.set_size(desde - 4, propio.centro + alta - 4);
            }
        } else if (this._centros) {
            // Lo de arriba puede ser de la app: sale nada más por su esquina.
            this._zona.set_position(this._izquierda ? 0 : ancho - this._ancho - ORILLA * 2, 0);
            this._zona.set_size(this._ancho + ORILLA * 2, CERCA);
        } else {
            this._zona.set_position(0, 0);
            this._zona.set_size(ancho, alto || CERCA);
        }

        // Lo mismo de los dos lados, para que quede al centro de la ventana y no del hueco.
        const lado = this._ancho + ORILLA * 2;
        this._centro.visible = Boolean(alto) && texto && ancho > lado * 2;
        this._centro.set_position(lado, arriba);
        this._centro.set_size(Math.max(0, ancho - lado * 2), CAPSULA);
        this._radio = radio;
        this._propio = propio;
        const flota = !alto && !propio;
        if (this._flota !== flota) {
            this._flota = flota;
            if (flota) {
                this._capsula.add_style_class_name('suelta');
                this._capsula.set({opacity: 0, visible: false});
            } else {
                this._capsula.remove_style_class_name('suelta');
                this._cerca();
            }
        }
        // De dónde se lee el color: junto a lo que se tapa, o la app pegada a su barra.
        // En una terminal la esquina izquierda es del texto y del cursor.
        const lejos = SIN_BARRA.includes(this._win.get_wm_class()) ? ancho - 3 : 3;
        const donde = propio ? [ancho - propio.tapa[0] + 2, propio.centro] : alto ? [lejos, alto + 3] : [30, 5];
        if (`${donde}` !== `${this._donde}`) {
            this._donde = donde;
            this._tinta();
        }
        this._viste();
    }

    // Los que se encontraron, como si vinieran medidos en PROPIOS.
    _medidas({lado, centro}) {
        const x = lado < 0 ? this._mide + lado : lado;
        return {
            tapa: TAPA.map(d => this._mide - x - d),
            centro,
            alta: CAPSULA / 2,
            capsula: x + EMPIEZA,
        };
    }

    // La página va en otra superficie, abajo de la barra de la app. Si se movió hay que volver a
    // buscar, y si quedó en donde está la cápsula, ahí mismo se quita: antes de que se pinte.
    revisar() {
        if (!this._centros)
            return;
        const paginas = this._marco.paginas();
        const clave = paginas.map(p => [p.x, p.y, p.width, p.height].join()).join(' ');
        if (clave === this._paginas)
            return;
        this._paginas = clave;
        // Puede ir recortada, y a su medida de antes.
        this._marco.cambio();
        if (this._hallado && this._encima(this._hallado, paginas))
            this._halla(null);
        this._tinta();
    }

    _encima(hallado, paginas) {
        const {tapa: [desde, hasta], centro, alta, capsula} = this._medidas(hallado);
        const x1 = Math.min(this._mide - desde, capsula);
        const x2 = Math.max(this._mide - hasta, capsula + this._ancho);
        return paginas.some(p => p.x < x2 && p.x + p.width > x1 && p.y < centro + alta && p.y + p.height > centro - alta);
    }

    _halla(hallado) {
        if (`${hallado?.lado} ${hallado?.centro}` === `${this._hallado?.lado} ${this._hallado?.centro}`)
            return;
        this._hallado = hallado;
        this._marco.cambio();
    }

    _tapa(i, x, y, ancho, alto) {
        this._tapas[i].set_position(x, y);
        this._tapas[i].set_size(ancho, alto);
        this._tapas[i].visible = true;
    }

    _botones() {
        this._capsula.destroy_all_children();
        const [izq = '', der = ''] = this._marco.preferencias.get_string('button-layout').split(':');
        const nombres = lado => lado.split(',').filter(n => BOTONES[n]?.[2](this._win));
        const izquierda = nombres(izq);
        this._izquierda = izquierda.length > 0;
        const cuales = this._izquierda ? izquierda : nombres(der);
        for (const n of cuales) {
            const [icono, nombre, , hace] = BOTONES[n];
            const boton = new St.Button({
                style_class: 'nosbar-capsula-boton',
                accessible_name: GLib.dgettext('gnome-shell', nombre),
                child: new St.Icon({icon_name: icono, icon_size: 16}),
            });
            boton.connect('clicked', () => {
                taparHastaSoltar();
                hace(this._win);
            });
            // Cerrar no tiene regreso: se arrepiente uno soltando afuera.
            if (n !== 'close')
                alApretar(boton);
            if (n === 'maximize')
                this._maximizar = boton;
            this._capsula.add_child(boton);
        }
        this._ancho = cuales.length * CAPSULA + 4;
        this._iconos();
        this._cerca();
    }

    _iconos() {
        if (this._maximizar?.get_parent())
            this._maximizar.child.icon_name = this._win.is_maximized() ? 'window-restore-symbolic' : 'window-maximize-symbolic';
    }

    _escribe() {
        this._texto.text = this._win.title ?? '';
    }

    _foco() {
        this._texto.opacity = this._llena;
        this._cerca();
        this._tinta();
    }

    _relee() {
        this._reloj ||= GLib.timeout_add(GLib.PRIORITY_DEFAULT, RELEE, () => {
            this._reloj = 0;
            if (this.actor.mapped)
                this._tinta();
            return GLib.SOURCE_REMOVE;
        });
    }

    async _tinta() {
        let color = null;
        if (!this._donde)
            return;
        try {
            if (this._centros)
                color = await this._buscar();
            color ??= await this._marco?.color(...this._donde);
        } catch (e) {
            console.warn(`nosbar: no pude leer el color de la ventana: ${e}`);
        }
        if (!this._marco || !color || `${color}` === `${this._color}`)
            return;
        this._color = color;
        this._viste();
    }

    // Regresa el color que tienen a un lado, del mismo renglón. Donde está la página, la barra de la app
    // es un hoyo: de lo que traiga la página no se puede confundir.
    async _buscar() {
        const vez = this._vez = (this._vez ?? 0) + 1;
        const antes = this._hallado?.centro;
        for (const centro of [...this._centros].sort((a, b) => (b === antes) - (a === antes))) {
            const renglon = await this._marco.renglon(centro);
            // Se cerró, viene otra búsqueda atrás o está en video: se queda como estaba.
            if (!this._marco || vez !== this._vez || !renglon)
                return null;
            const {px, k} = renglon;
            const x = buscarBotones(px, k);
            if (x < 0)
                continue;
            const ancho = px.length / 4 / k;
            // Medido desde su orilla más cercana: así se queda en su lugar mientras la redimensionan.
            const hallado = {lado: Math.round(x > ancho / 2 ? x - ancho : x), centro};
            // La barra que se asoma encima de la página se queda con los suyos: igual y ya se va.
            if (this._encima(hallado, this._marco.paginas()))
                break;
            this._halla(hallado);
            const i = Math.round((x + COLOR) * k) * 4;
            return [...px.slice(i, i + 4)];
        }
        this._halla(null);
        return null;
    }

    _viste() {
        if (!this._color)
            return;
        const [r, g, b, a] = this._color;
        const oscuro = .299 * r + .587 * g + .114 * b < 128;
        this.actor.remove_style_class_name(oscuro ? 'claro' : 'oscuro');
        this.actor.add_style_class_name(oscuro ? 'oscuro' : 'claro');
        // Un poco de más hacia abajo: con escala fraccionaria la unión cae a la mitad de un pixel y se
        // ve el fondo por la rendija. En una transparente, lo justo para que no se encimen.
        if (this._alto)
            this.actor.height = this._alto + (a === 255 ? 1 : .4);
        const fondo = `background-color: rgba(${r}, ${g}, ${b}, ${a / 255});`;
        this.actor.style = this._flota || this._propio ? null
            : `${fondo} border-radius: ${this._radio}px ${this._radio}px 0 0;`;
        for (const t of this._tapas)
            t.style = fondo;
    }

    // Sin foco, a la mitad: lo que hace libadwaita.
    get _llena() {
        return this._win.appears_focused ? 255 : 128;
    }

    // ---- la cápsula suelta

    _cerca() {
        this._olvidaEspera();
        if (!this._flota) {
            this._capsula.remove_all_transitions();
            this._capsula.set({opacity: this._llena, visible: this._capsula.get_n_children() > 0});
            return;
        }
        if (this._zona.hover || this._capsula.hover) {
            this._capsula.show();
            this._capsula.ease({opacity: 255, duration: 120, mode: Clutter.AnimationMode.EASE_OUT_QUAD});
            return;
        }
        if (!this._capsula.visible)
            return;
        this._espera = GLib.timeout_add(GLib.PRIORITY_DEFAULT, ESPERA, () => {
            this._espera = 0;
            this._capsula.ease({
                opacity: 0,
                duration: 160,
                mode: Clutter.AnimationMode.EASE_OUT_QUAD,
                onComplete: () => this._capsula.hide(),
            });
            return GLib.SOURCE_REMOVE;
        });
    }

    _olvidaEspera() {
        if (this._espera)
            GLib.source_remove(this._espera);
        this._espera = 0;
    }

    // ---- lo que hace una barra

    _aprieta(e) {
        const boton = e.get_button();
        const [x, y] = e.get_coords();
        if (boton === Clutter.BUTTON_SECONDARY)
            return this._accion('action-right-click-titlebar', x, y);
        if (boton === Clutter.BUTTON_MIDDLE)
            return this._accion('action-middle-click-titlebar', x, y);
        if (boton !== Clutter.BUTTON_PRIMARY)
            return Clutter.EVENT_PROPAGATE;
        return this._toma(e);
    }

    // Aquí empieza a moverla; si es el segundo toque, lo que tenga el doble clic.
    _toma(e) {
        const [x, y] = e.get_coords();
        const {doubleClickTime, doubleClickDistance} = global.stage.get_context().get_settings();
        const antes = this._ultimo;
        const t = e.get_time();
        if (antes && t - antes.t < doubleClickTime && Math.hypot(x - antes.x, y - antes.y) < doubleClickDistance) {
            this._ultimo = this._desde = null;
            return this._accion('action-double-click-titlebar', x, y);
        }
        this._ultimo = {x, y, t};
        this._desde = {x, y};
        return Clutter.EVENT_STOP;
    }

    _arrastra(e) {
        if (!this._desde)
            return Clutter.EVENT_PROPAGATE;
        const [x, y] = e.get_coords();
        if (Math.hypot(x - this._desde.x, y - this._desde.y) < Meta.prefs_get_drag_threshold())
            return Clutter.EVENT_STOP;
        const {x: x0, y: y0} = this._desde;
        this._desde = this._ultimo = null;
        if (this._win.allows_move()) {
            const backend = global.stage.get_context().get_backend();
            const sprite = backend.get_sprite(global.stage, e) || backend.get_pointer_sprite(global.stage);
            this._win.begin_grab_op(Meta.GrabOp.MOVING, sprite, e.get_time(), new Graphene.Point({x: x0, y: y0}));
        }
        return Clutter.EVENT_STOP;
    }

    _suelta() {
        this._desde = null;
        return Clutter.EVENT_STOP;
    }

    _toca(e) {
        switch (e.type()) {
        case Clutter.EventType.TOUCH_BEGIN:
            return this._toma(e);
        case Clutter.EventType.TOUCH_UPDATE:
            return this._arrastra(e);
        default:
            return this._suelta();
        }
    }

    _accion(clave, x, y) {
        const win = this._win, accion = this._marco.preferencias.get_string(clave);
        if (accion !== 'menu')
            taparHastaSoltar();
        switch (accion) {
        case 'toggle-maximize':
        case 'toggle-maximize-horizontally':
        case 'toggle-maximize-vertically':
            alternar(win);
            break;
        case 'minimize':
            if (win.can_minimize())
                win.minimize();
            break;
        case 'lower':
            win.lower();
            break;
        case 'menu':
            Main.wm._windowMenuManager.showWindowMenuForWindow(win, Meta.WindowMenuType.WM, {x, y, width: 0, height: 0});
            break;
        }
        return Clutter.EVENT_STOP;
    }
}
