import GLib from 'gi://GLib';

import {InjectionManager} from 'resource:///org/gnome/shell/extensions/extension.js';
import * as Main from 'resource:///org/gnome/shell/ui/main.js';
import {Overview} from 'resource:///org/gnome/shell/ui/overview.js';
import {ControlsState} from 'resource:///org/gnome/shell/ui/overviewControls.js';

const LLAVE = 'vista';

// El de los cuadritos de cada dock.
const botones = () => Main.layoutManager.uiGroup.get_children().map(a => a.dash?.showAppsButton).filter(b => b);

// La vista de actividades de GNOME (las miniaturas, el buscador y todas las apps) viene apagada: la
// prende Rust (`windows.overview`) con `vista.poner`. Se queda en el schema porque al entrar a la
// sesión GNOME la abre antes de que haya quién diga cómo va.
//
// Super, la esquina, los atajos, el botón del dock y D-Bus acaban todos en show(); aparte nada más
// van el gesto y la entrada a la sesión. Lo que pide las apps o buscar abre el lanzador de la barra.
export default class Vista {
    constructor(ext) {
        this._ext = ext;
        this._cambios = new InjectionManager();
        ext.puente.atender('vista.poner', ({si}) => {
            if (si !== ext.settings.get_boolean(LLAVE))
                ext.settings.set_boolean(LLAVE, si);
        });
        ext.settings.connectObject(`changed::${LLAVE}`, () => this._poner(ext.settings.get_boolean(LLAVE)), this);
        this._si = true;
        this._poner(ext.settings.get_boolean(LLAVE));
    }

    destroy() {
        this._ext.puente.dejar('vista.poner');
        this._ext.settings.disconnectObject(this);
        if (this._espera)
            GLib.source_remove(this._espera);
        this._poner(true);
        this._ext = null;
    }

    _poner(si) {
        if (si === this._si)
            return;
        this._si = si;
        Main.overview._swipeTracker.enabled = si;
        // Abre y cierra el lanzador, como los botones de la barra.
        this._ext.ventanas.propio = si ? null : actor => botones().some(b => b.contains(actor));
        if (si) {
            this._cambios.clear();
            return;
        }
        const cambiar = (nombre, fn) => this._cambios.overrideMethod(Overview.prototype, nombre, () => fn);
        cambiar('show', estado => estado === ControlsState.APP_GRID && this._lanzador());
        cambiar('focusSearch', () => this._lanzador());
        cambiar('selectApp', () => this._lanzador());
        const {controls} = Main.overview._overview;
        const estado = controls._stateAdjustment;
        // Sus controles nacen abiertos, y esa animación los dejaba en su lugar.
        cambiar('runStartupAnimation', async () => (estado.value = ControlsState.HIDDEN));
        if (!Main.overview.visible)
            return;
        // Casi siempre GNOME ya la empezó a abrir. Se cierra de golpe, antes de que se vea, pero ya
        // que se acomodó: escondida nunca se acomoda y la entrada a la sesión se queda esperándola.
        controls.layout_manager.ensureAllocation().then(() => {
            if (this._si)
                return;
            Main.overview.hide();
            estado.remove_transition('value');
            estado.value = ControlsState.HIDDEN;
        });
    }

    _lanzador() {
        if (this._soltando)
            return;
        this._ext.puente.comando('toggle', 'app_launcher');
        // El botón del dock se queda apretado. Se suelta después, porque desde su propio aviso GObject
        // lo repite, y eso es otra vez Dash to Dock pidiendo las apps.
        this._espera ||= GLib.idle_add(GLib.PRIORITY_HIGH, () => {
            this._espera = 0;
            this._soltando = true;
            botones().forEach(b => (b.checked = false));
            this._soltando = false;
            return GLib.SOURCE_REMOVE;
        });
    }
}
