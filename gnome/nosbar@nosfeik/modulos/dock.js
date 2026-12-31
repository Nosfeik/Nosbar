import Clutter from 'gi://Clutter';
import Gio from 'gi://Gio';
import GLib from 'gi://GLib';
import GObject from 'gi://GObject';
import St from 'gi://St';

import {DashItemContainer} from 'resource:///org/gnome/shell/ui/dash.js';
import {InjectionManager} from 'resource:///org/gnome/shell/extensions/extension.js';
import {ExtensionState} from 'resource:///org/gnome/shell/misc/extensionUtils.js';
import * as Main from 'resource:///org/gnome/shell/ui/main.js';

import {alApretar} from '../apretar.js';

// Lo mismo que el notch abierto (frame.rs), saliendo de la orilla del dock; la sombra es la de
// kit.rs. Los márgenes que le hacen lugar están en estilo.css.
const RADIO = 28;
const UNION = 16;
const LUGAR = 10;
const DIFUSA = 4.5;
const DASH_TO_DOCK = 'dash-to-dock@micxgx.gmail.com';
const AJUSTES = 'org.gnome.shell.extensions.dash-to-dock';
// Los `click-action` con los que un clic en una app abierta y sin el foco nada más la trae.
const ENFOCAN = /^(cycle-windows|focus-)/;
// Lo que tarda en irse de una orilla y en llegar a la otra.
const SALE = 140;
const ENTRA = 240;
const QUIETA = 50;
// Del dock a la etiqueta de una app.
const ETIQUETA = 10;
// `State` de Dash to Dock.
const [ESCONDIDO, SALIENDO, AFUERA] = [0, 1, 2];

// La orilla de cada dock, por su clase; `giro` la lleva a donde el de abajo tiene la suya.
const ORILLAS = {
    bottom: {lado: St.Side.BOTTOM, giro: 0},
    left: {lado: St.Side.LEFT, giro: Math.PI / 2},
    right: {lado: St.Side.RIGHT, giro: -Math.PI / 2},
};
const orilla = dock => Object.keys(ORILLAS).find(o => dock.has_style_class_name(o));
const ajustes = () => Main.extensionManager.lookup(DASH_TO_DOCK)?.stateObj?.getSettings(AJUSTES);
// Los procesos de una app, nunca el de la shell. La papelera y los discos no son una: sus ventanas
// son de Archivos.
const YO = new Gio.Credentials().get_unix_pid();
const procesos = app => app.location ? [] : app.get_pids().filter(pid => pid > 1 && pid !== YO);

const Figura = GObject.registerClass(
class NosbarDockFigura extends St.DrawingArea {
    _init(lado) {
        super._init({x_expand: true, y_expand: true});
        this.lado = lado;
    }

    // El dash no crece por ella: lo cubre, más el lugar de la sombra hacia adentro.
    vfunc_get_preferred_width() {
        return [0, 0];
    }

    vfunc_get_preferred_height() {
        return [0, 0];
    }

    vfunc_allocate(caja) {
        const lugar = LUGAR * escala();
        if (this.lado === 'left')
            caja.x2 += lugar;
        else if (this.lado === 'right')
            caja.x1 -= lugar;
        else
            caja.y1 -= lugar;
        super.vfunc_allocate(caja);
    }
});

// El botón que fija el dock, en `dock-fixed` de Dash to Dock: ahí se queda para la otra sesión.
// Suelto, el dock solo sale al llevar el puntero a la orilla (intellihide lo apaga instalar.sh).
class Fijar {
    constructor(dash, lado) {
        this._icono = new St.Label({
            text: '\u{e3e2}', x_align: Clutter.ActorAlign.CENTER, y_align: Clutter.ActorAlign.CENTER,
        });
        this._icono.set_pivot_point(0.5, 0.5);
        this._boton = new St.Button({
            style_class: 'nosbar-fijar', toggle_mode: true, can_focus: true, child: this._icono,
            x_align: Clutter.ActorAlign.CENTER, y_align: Clutter.ActorAlign.CENTER,
        });
        // El botón cambia al apretarlo y el dock al soltarlo: Dash to Dock se quita y se vuelve a poner,
        // y si es con el botón abajo pierde de vista el puntero y se esconde con él encima.
        const conf = ajustes();
        const fijar = () => conf.set_boolean('dock-fixed', this._boton.checked);
        conf.bind('dock-fixed', this._boton, 'checked', Gio.SettingsBindFlags.GET);
        alApretar(this._boton, fijar);
        // Con el teclado no hay qué soltar.
        this._boton.connect('clicked', () => this._boton.pressed || fijar());
        this._icono.rotation_angle_z = this._giro();
        this._boton.connect('notify::checked', () => {
            this._icono.ease({
                rotation_angle_z: this._giro(), duration: 200, mode: Clutter.AnimationMode.EASE_OUT_QUAD,
            });
            this._decir();
        });

        // Como las apps: la etiqueta sale igual que las suyas.
        this._lugar = new DashItemContainer();
        // En el dock que ocupa toda la orilla, junto a los íconos y no a medio camino.
        this._lugar.set({x_expand: false, y_expand: false});
        this._lugar.add_style_class_name('nosbar-fijar-lugar');
        this._lugar.setChild(this._boton);
        this._lugar.showLabel = () => {
            const {label} = this._lugar;
            // Al fijar el dock todavía no tiene su lugar, y la etiqueta quedaría en NaN: esto se lo da.
            this._lugar.get_allocation_box();
            dash._showAppsIcon.showLabel.call(this._lugar);
            // El botón es más chico que las apps: a la misma distancia del dock que las suyas.
            const [x, y] = dash.get_transformed_position();
            const aire = ETIQUETA * escala();
            if (lado === 'left')
                label.x = x + dash.width + aire;
            else if (lado === 'right')
                label.x = x - label.width - aire;
            else
                label.y = y - label.height - aire;
        };
        dash._hookUpLabel(this._lugar);
        this._lugar.show(false);
        this._linea = new St.Widget({
            style_class: 'dash-separator',
            x_align: Clutter.ActorAlign.CENTER, y_align: Clutter.ActorAlign.CENTER,
        });
        // Del tamaño de los íconos: si se queda grande, el dock no adelgaza cuando se achican.
        const medir = () => this._linea.set_size(...dash._isHorizontal ? [-1, dash.iconSize] : [dash.iconSize, -1]);
        dash.connectObject('icon-size-changed', medir, this._linea);
        medir();
        dash._dashContainer.insert_child_at_index(this._lugar, 0);
        dash._dashContainer.insert_child_at_index(this._linea, 1);
    }

    destroy() {
        this._lugar.destroy();
        this._linea.destroy();
    }

    // Lo que ocupa a lo largo del dock.
    get largo() {
        const eje = this._lugar.get_parent()?.orientation === Clutter.Orientation.VERTICAL ? 3 : 2;
        return this._lugar.get_preferred_size()[eje] + this._linea.get_preferred_size()[eje];
    }

    nombrar({fijar, soltar}) {
        this._nombres = [fijar, soltar];
        this._decir();
    }

    _decir() {
        const nombre = this._nombres?.[Number(this._boton.checked)];
        if (!nombre)
            return;
        this._lugar.setLabelText(nombre);
        // A la vista: ahora mide otra cosa.
        if (this._lugar.label.visible)
            this._lugar.showLabel();
    }

    _giro() {
        return this._boton.checked ? 0 : 45;
    }
}

const escala = () => St.ThemeContext.get_for_stage(global.stage).scale_factor;

function color(cr, hex, alfa = 1) {
    const n = parseInt(hex.slice(1), 16);
    cr.setSourceRGBA((n >> 16) / 255, (n >> 8 & 255) / 255, (n & 255) / 255, alfa);
}

// Los tamaños que prueba Dash to Dock si no caben, de 4 en 4 como en Ajustes: los suyos brincan de 48
// a 32, y al pedirlos más grandes salían más chicos. Con uno solo es que está fijo.
function deAPoco(tamanos) {
    const [menor, mayor] = [tamanos[0], tamanos.at(-1)];
    const todos = [];
    for (let t = menor; t < mayor; t += 4)
        todos.push(t);
    return [...todos, mayor];
}

// Los márgenes de los íconos a lo largo del dock.
function entre(dash) {
    const {TOP, RIGHT, BOTTOM, LEFT} = St.Side;
    const lados = dash._isHorizontal ? [LEFT, RIGHT] : [TOP, BOTTOM];
    return [...dash._box.get_children(), dash._showAppsIcon].filter(i => i.child && !i.animatingOut && i.get_stage()).reduce((suma, i) => {
        const nodo = i.get_theme_node();
        return suma + lados.reduce((s, l) => s + nodo.get_margin(l), 0);
    }, 0);
}

// Dash to Dock destruye un ícono y deja corriendo la espera de su etiqueta.
function soltarEtiqueta(dash) {
    if (dash._showLabelTimeoutId)
        GLib.source_remove(dash._showLabelTimeoutId);
    dash._showLabelTimeoutId = 0;
}

// El dock de Dash to Dock con el fondo, la sombra y las rayitas de nosbar, en la orilla contraria
// a la barra.
//
// Método 'dock' {lado: 'left' | 'right' | 'bottom', quieto}: a dónde va, y si se queda escondido
// porque de esa orilla está saliendo algo de la barra. Tema 'dock' {lado, ocupa: {monitor: px}, largo}:
// lo que tapa ahí mientras está afuera, y que esta versión sabe ocupar toda la orilla (con la de antes
// la fila de Ajustes no sale: entre instalar y volver a entrar corre el binario nuevo con ella).
export class Dock {
    constructor(ext) {
        this._ext = ext;
        const puente = this._puente = ext.puente;
        this._docks = new Map();
        this._matan = new Map();
        this._cambios = new InjectionManager();
        const grupo = Main.layoutManager.uiGroup;
        grupo.connectObject('child-added', (_g, a) => this._poner(a), this);
        for (const a of grupo.get_children())
            this._poner(a);
        puente.atender('dock', ({lado, quieto}) => {
            this._callar(quieto);
            this._mover(lado);
        });
        // {docks: {monitor: bool}, color, alfa, ms}: en cuáles va la línea de `notch.outline`.
        puente.atender('contorno', c => this._contornear(c));
        puente.connectObject('murio', () => {
            this._callar(false);
            this._contornear({...this._contorno, docks: {}, ms: 0});
        }, this);
        // Antes de cualquier `disable()`: si Dash to Dock se prendió después de nosbar, GNOME lo apaga
        // primero.
        Main.extensionManager.connectObject('extension-state-changed', (_m, {state}) => {
            if (state === ExtensionState.DEACTIVATING)
                this._cerrarMenus();
        }, this);
    }

    destroy() {
        this._puente.dejar('dock');
        this._puente.dejar('contorno');
        this._puente.disconnectObject(this);
        Main.extensionManager.disconnectObject(this);
        this._cerrarMenus();
        this._callar(false);
        if (this._mudanza)
            GLib.source_remove(this._mudanza);
        Main.layoutManager.uiGroup.disconnectObject(this);
        this._cambios.clear();
        this._rayitas();
        for (const item of [...this._matan.values()])
            item.destroy();
        for (const [dash, d] of this._docks) {
            const {dock, figura, linea, fijar} = d;
            this._dejarDeEsperar(dash, d);
            dock.disconnectObject(this);
            dock._box.disconnectObject(this);
            delete dash._adjustIconSize;
            delete dash.resetAppIcons;
            dash.remove_all_transitions();
            dash.set({translation_x: 0, translation_y: 0, opacity: 255});
            dash.disconnectObject(this);
            dash._box?.disconnectObject(this);
            dash.remove_style_class_name('nosbar-dock');
            dash._background.opacity = 255;
            figura.destroy();
            linea.destroy();
            fijar.destroy();
        }
        this._docks.clear();
    }

    pintar(colores) {
        this._colores = colores;
        for (const {figura, fijar} of this._docks.values()) {
            figura.queue_repaint();
            fijar.nombrar(colores);
        }
        this._rayitas();
    }

    _poner(dock) {
        const dash = dock.dash;
        const lado = dock.name === 'dashtodockContainer' ? orilla(dock) : null;
        if (!lado || !dash?._background || this._docks.has(dash))
            return;
        const figura = new Figura(lado);
        figura.connect('repaint', () => this._dibujar(figura));
        // Aparte, para que aparezca y se vaya sin volver a dibujar nada.
        const linea = new Figura(lado);
        linea.connect('repaint', () => this._contorno?.color && this._dibujar(linea, this._contorno));
        linea.opacity = this._conLinea(dock);
        const fijar = new Fijar(dash, lado);
        if (this._colores)
            fijar.nombrar(this._colores);
        const d = {dock, figura, linea, fijar, espera: 0};
        this._docks.set(dash, d);
        dash.insert_child_above(figura, dash._background);
        dash.insert_child_above(linea, figura);
        dash._background.opacity = 0;
        dash.add_style_class_name('nosbar-dock');
        dash.connectObject('destroy', () => {
            this._dejarDeEsperar(dash, d);
            this._docks.delete(dash);
        }, this);
        // La cuenta de cuánto pueden medir los íconos no sabe del botón, de lo que hay entre ellos ni de
        // las uniones (de orilla a orilla sí: ahí su lugar es relleno).
        dash._adjustIconSize = () => {
            const antes = [dash._maxWidth, dash._maxHeight];
            const uniones = dock.has_style_class_name('extended') ? 0 : 2 * (UNION + LUGAR) * escala();
            const menos = fijar.largo + uniones + entre(dash);
            const quedan = antes.map(v => v < 0 ? v : Math.max(0, v - menos));
            // Mide el primero. Recién hecho todavía no trae las clases con las que pierde su relleno (St
            // las pone después), y salían más chicos de lo que cabe.
            const primero = dash._box.get_first_child()?.child;
            for (const clase of ['first-child', 'last-child'])
                primero?.add_style_pseudo_class(clase);
            const tamanos = dash._availableIconSizes;
            [dash._maxWidth, dash._maxHeight] = quedan;
            dash._availableIconSizes = deAPoco(tamanos);
            Object.getPrototypeOf(dash)._adjustIconSize.call(dash);
            dash._availableIconSizes = tamanos;
            [dash._maxWidth, dash._maxHeight] = antes;
        };
        // Con cada hoja de estilo nuestra vuelve a hacer sus íconos.
        dash.resetAppIcons = () => {
            soltarEtiqueta(dash);
            Object.getPrototypeOf(dash).resetAppIcons.call(dash);
        };
        const cambio = () => this._avisar();
        dock.connectObject('notify::dock-state', cambio, 'notify::visible', cambio, 'destroy', cambio, this);
        // En la de afuera, que es `reactive`: la de los íconos no ve los eventos de sus hijos.
        const conf = ajustes();
        dock._box.connectObject('notify::width', cambio, 'captured-event', (_b, e) => this._aprietan(dash, conf, e), this);
        if (this._quieto)
            this._esconder(dock);
        if (this._llega)
            this._llegar(dash, d, lado);
        const apps = () => {
            this._propias(dash);
            this._ampliar(dash);
        };
        dash._box?.connectObject('child-added', apps, this);
        apps();
    }

    _contornear(c) {
        this._contorno = c;
        for (const {dock, linea} of this._docks.values()) {
            linea.queue_repaint();
            linea.ease({opacity: this._conLinea(dock), duration: c.ms, mode: Clutter.AnimationMode.EASE_IN_OUT_QUAD});
        }
    }

    _conLinea(dock) {
        return this._contorno?.docks[this._ext.ventanas.conector(dock.monitorIndex)] ? 255 : 0;
    }

    // Con `linea`, nada más ella, por afuera de la figura.
    _dibujar(figura, linea = null) {
        const cr = figura.get_context();
        if (this._colores) {
            const {fondo, sombra, claro} = this._colores;
            const k = escala();
            let [ancho, alto] = figura.get_surface_size().map(v => v / k);
            const {giro} = ORILLAS[figura.lado];
            cr.scale(k, k);
            // Todo se dibuja con la orilla abajo.
            if (giro) {
                cr.translate(giro > 0 ? ancho : 0, giro > 0 ? 0 : alto);
                cr.rotate(giro);
                [ancho, alto] = [alto, ancho];
            }
            const u = UNION, r = Math.min(RADIO, alto - LUGAR - u), s = LUGAR;
            const ruta = () => {
                cr.newPath();
                cr.moveTo(s, alto);
                cr.arcNegative(s, alto - u, u, Math.PI / 2, 0);
                cr.arc(s + u + r, s + r, r, Math.PI, 1.5 * Math.PI);
                cr.arc(ancho - s - u - r, s + r, r, 1.5 * Math.PI, 2 * Math.PI);
                cr.arcNegative(ancho - s, alto - u, u, Math.PI, Math.PI / 2);
                // Cierra afuera de la pantalla, para que la orilla no traiga sombra.
                cr.lineTo(ancho - s, alto + 2 * s);
                cr.lineTo(s, alto + 2 * s);
                cr.closePath();
            };
            if (linea) {
                ruta();
                color(cr, linea.color, linea.alfa);
                cr.setLineWidth(2);
                cr.strokePreserve();
                cr.setOperator(9 /* DEST_OUT */);
                color(cr, fondo);
                cr.fill();
                cr.$dispose();
                return;
            }
            // De afuera hacia adentro, cada trazo con lo oscuro de la sombra a esa distancia.
            cr.save();
            cr.translate(Math.sin(giro), Math.cos(giro));
            ruta();
            cr.setOperator(1 /* SOURCE */);
            for (let d = s; d > 0; d -= 0.5) {
                color(cr, '#101420', sombra / (1 + Math.exp(1.7 * d / DIFUSA)));
                cr.setLineWidth(2 * d);
                cr.strokePreserve();
            }
            cr.restore();
            ruta();
            if (claro) {
                color(cr, '#101420', 0.1);
                cr.setLineWidth(2);
                cr.strokePreserve();
            }
            color(cr, fondo);
            cr.fill();
        }
        cr.$dispose();
    }

    // A la otra orilla: Dash to Dock hace docks nuevos. El fijo se va y llega deslizándose, con un
    // solo cambio del lugar que aparta; el suelto llega escondido.
    _mover(lado) {
        const orillas = ORILLAS[lado], conf = ajustes();
        if (!orillas || !conf || this._hacia === lado)
            return;
        this._hacia = lado;
        if (this._mudanza)
            GLib.source_remove(this._mudanza);
        this._mudanza = 0;
        const cambiar = () => {
            this._mudanza = 0;
            this._llega = true;
            conf.set_enum('dock-position', orillas.lado);
            return GLib.SOURCE_REMOVE;
        };
        if (conf.get_enum('dock-position') === orillas.lado) {
            this._regresar();
            return;
        }
        const afuera = [...this._docks.values()].filter(({dock}) => dock.mapped && dock.dockState !== ESCONDIDO);
        for (const {dock} of afuera)
            this._deslizar(dock.dash, orilla(dock), 0, 1, SALE);
        if (afuera.length)
            this._mudanza = GLib.timeout_add(GLib.PRIORITY_DEFAULT, SALE * St.Settings.get().slow_down_factor, cambiar);
        else
            cambiar();
    }

    // Se arrepintió a medio camino.
    _regresar() {
        for (const [dash, {dock}] of this._docks) {
            // Si apenas va saliendo, su opacidad todavía es 255.
            if (dash.opacity < 255 || dash.get_transition('opacity'))
                this._deslizar(dash, orilla(dock), null, 0, ENTRA);
        }
    }

    _llegar(dash, d, lado) {
        if (!ajustes().get_boolean('dock-fixed')) {
            d.dock._slider.slide_x = 0;
            return;
        }
        dash.opacity = 0;
        // Cuando ya tenga su tamaño: recién hecho lo cambia varias veces.
        const quieta = () => {
            if (d.espera)
                GLib.source_remove(d.espera);
            d.espera = GLib.timeout_add(GLib.PRIORITY_DEFAULT, QUIETA, () => {
                d.espera = 0;
                dash.disconnectObject(d);
                this._deslizar(dash, lado, 1, 0, ENTRA);
                return GLib.SOURCE_REMOVE;
            });
        };
        dash.connectObject('notify::allocation', quieta, d);
        quieta();
    }

    _dejarDeEsperar(dash, d) {
        if (d.espera)
            GLib.source_remove(d.espera);
        d.espera = 0;
        dash.disconnectObject(d);
    }

    // `de` y `a`: 0 en su lugar, 1 afuera de la pantalla.
    _deslizar(dash, lado, de, a, duration) {
        const fuera = {left: [-1, 0], right: [1, 0], bottom: [0, 1]}[lado];
        const [x, y] = [fuera[0] * dash.width, fuera[1] * dash.height];
        dash.remove_all_transitions();
        if (de !== null)
            dash.set({translation_x: x * de, translation_y: y * de, opacity: de ? 0 : 255});
        dash.ease({
            translation_x: x * a, translation_y: y * a, opacity: a ? 0 : 255,
            duration, mode: a ? Clutter.AnimationMode.EASE_IN_QUAD : Clutter.AnimationMode.EASE_OUT_CUBIC,
        });
    }

    _callar(quieto) {
        this._quieto = Boolean(quieto);
        for (const {dock} of this._docks.values()) {
            if (this._quieto)
                this._esconder(dock);
            else
                delete dock.showDock;
        }
    }

    // El fijo se queda: lo de la barra sale a un lado.
    _esconder(dock) {
        dock.showDock = () => {};
        if (dock.autohideEnabled && !Main.overview.visibleTarget)
            dock.hideDock();
    }

    _avisar() {
        const conf = ajustes();
        if (!conf)
            return;
        const ocupa = {};
        let lado = this._hacia ?? 'bottom';
        for (const {dock} of this._docks.values()) {
            const monitor = this._ext.ventanas.conector(dock.monitorIndex);
            if (!monitor || !dock.visible || ![SALIENDO, AFUERA].includes(dock.dockState))
                continue;
            lado = orilla(dock);
            // Su sombra no cuenta.
            const grueso = lado === 'bottom' ? dock._box.height : dock._box.width;
            ocupa[monitor] = Math.max(0, Math.round(grueso / escala()) - LUGAR);
        }
        const dicho = JSON.stringify({lado, ocupa});
        if (dicho === this._dicho)
            return;
        this._dicho = dicho;
        this._puente.publicar('dock', {lado, ocupa, largo: true});
    }

    // Las rayitas de las ventanas abiertas, redondas: la app en uso con el acento. Si en Dash to
    // Dock se escoge otro indicador, se queda el suyo.
    _propias(dash) {
        if (this._hechas)
            return;
        const suya = this._indicadores(dash).find(i => i.constructor.name === 'RunningIndicatorDashes');
        if (!suya)
            return;
        this._hechas = true;
        const este = this;
        this._cambios.overrideMethod(Object.getPrototypeOf(suya), '_drawIndicator', () => function (cr) {
            const c = este._colores;
            if (!c || !this._source.running)
                return;
            const k = escala();
            const [ancho, alto] = this._area.get_surface_size().map(v => v / k);
            const n = Math.max(1, this._number), grueso = 4, hueco = 3;
            const largo = n === 1 ? 14 : Math.max(grueso, (22 - hueco * (n - 1)) / n);
            let x = (ancho - n * largo - (n - 1) * hueco) / 2 + grueso / 2;
            const y = alto - grueso / 2;
            cr.scale(k, k);
            cr.setLineCap(1 /* ROUND */);
            cr.setLineWidth(grueso);
            color(cr, this._source.focused ? c.acento : c.apagado);
            for (let i = 0; i < n; i++, x += largo + hueco) {
                cr.moveTo(x, y);
                cr.lineTo(x + largo - grueso, y);
            }
            cr.stroke();
        });
        this._rayitas();
    }

    // Una app abierta y sin el foco sale al apretar su ícono: con un toque en el touchpad el «soltó»
    // llega hasta 300 ms después. Si resulta que era para arrastrarla o para su menú, nada más quedó
    // al frente. Abrirla, y lo que se le haga a la que ya está al frente, espera a que se suelte.
    _aprietan(dash, conf, e) {
        if (e.type() !== Clutter.EventType.BUTTON_PRESS)
            return Clutter.EVENT_PROPAGATE;
        this._yaSalio = null;
        if (!this._sabeSoltar)
            return Clutter.EVENT_PROPAGATE;
        const {SHIFT_MASK, CONTROL_MASK} = Clutter.ModifierType;
        if (e.get_button() !== Clutter.BUTTON_PRIMARY || e.get_state() & (SHIFT_MASK | CONTROL_MASK) ||
            Main.overview.visible || !ENFOCAN.test(conf.get_string('click-action')))
            return Clutter.EVENT_PROPAGATE;
        const actor = global.stage.get_event_actor(e);
        const icono = dash._box.get_children().map(c => c.child).find(i => i?.app && i.contains(actor));
        if (icono?.running && !icono.focused && icono.getInterestingWindows().length) {
            icono.activate(Clutter.BUTTON_PRIMARY);
            this._yaSalio = icono;
        }
        return Clutter.EVENT_PROPAGATE;
    }

    // Al menú de las apps le falta cómo matar la que ya no contesta. Dash to Dock no exporta su
    // clase: sale del primero que se abre.
    _ampliar(dash) {
        if (this._ampliado)
            return;
        const icono = dash._box?.get_children().map(c => c.child).find(i => i?.app);
        if (!icono)
            return;
        this._ampliado = true;
        const falta = () => console.warn('nosbar: el menú del dock cambió, se queda sin «Force Quit»');
        let clase = Object.getPrototypeOf(icono);
        while (clase && !Object.hasOwn(clase, 'popupMenu'))
            clase = Object.getPrototypeOf(clase);
        if (!clase) {
            falta();
            return;
        }
        const este = this;
        // La que salió al apretar ya no hace nada al soltar: ahí ya tiene el foco, y pasaría a su
        // siguiente ventana.
        this._cambios.overrideMethod(clase, 'activate', original => function (...args) {
            const salio = este._yaSalio === this && Clutter.get_current_event()?.type() === Clutter.EventType.BUTTON_RELEASE;
            este._yaSalio = null;
            return salio ? undefined : original.apply(this, args);
        });
        this._sabeSoltar = true;
        this._cambios.overrideMethod(clase, 'popupMenu', original => function (...args) {
            const regresa = original.apply(this, args);
            este._cambios.restoreMethod(clase, 'popupMenu');
            const menu = this._menu;
            if (menu?._quitMenuItem && menu._appendMenuItem && menu.update) {
                este._cambios.overrideMethod(Object.getPrototypeOf(menu), 'update', update => function (...a) {
                    este._matar(this);
                    return update.apply(this, a);
                });
                menu.update();
            } else {
                falta();
            }
            return regresa;
        });
    }

    // `update` corre al armar el menú, ya con «Quit» hasta abajo, y cada vez que la app abre o
    // cierra una ventana.
    _matar(menu) {
        const {app} = menu.sourceActor;
        let item = this._matan.get(menu);
        if (!item) {
            item = menu._appendMenuItem(GLib.dgettext('gnome-shell', 'Force Quit'));
            item.connect('activate', () => {
                const pids = procesos(app);
                if (pids.length)
                    Gio.Subprocess.new(['kill', '-KILL', ...pids.map(String)], Gio.SubprocessFlags.NONE);
            });
            item.connect('destroy', () => this._matan.delete(menu));
            this._matan.set(menu, item);
        }
        item.visible = procesos(app).length > 0;
    }

    // Dash to Dock destruye sus íconos sin cerrarles el menú.
    _cerrarMenus() {
        for (const dash of this._docks.keys()) {
            const iconos = (dash._box?.get_children() ?? []).map(c => c.child);
            for (const icono of [...iconos, dash._showAppsIcon]) {
                icono?._menu?.close({animate: false});
                icono?._previewMenu?.close({animate: false});
            }
            // Al cerrarse uno se pide la etiqueta de su ícono.
            soltarEtiqueta(dash);
        }
    }

    _indicadores(dash) {
        return (dash._box?.get_children() ?? []).flatMap(c => c.child?._indicator?._indicators ?? []);
    }

    _rayitas() {
        for (const dash of this._docks.keys())
            this._indicadores(dash).forEach(i => i._area?.queue_repaint());
    }
}
