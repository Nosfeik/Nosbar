import Clutter from 'gi://Clutter';
import GLib from 'gi://GLib';
import Meta from 'gi://Meta';

import {InjectionManager} from 'resource:///org/gnome/shell/extensions/extension.js';
import * as Main from 'resource:///org/gnome/shell/ui/main.js';
import {
    WINDOW_ANIMATION_TIME, WorkspaceAnimationController, WorkspaceBackground, WorkspaceGroup,
} from 'resource:///org/gnome/shell/ui/workspaceAnimation.js';

import {ocupados} from './espacios.js';

// El cambio que interrumpe a otro llega enseguida de que GNOME cancela el primero (µs).
const SEGUIDO = 50000;

// El cambio de espacio de GNOME, con tres diferencias: el fondo se queda quieto y nada más se mueven
// las ventanas, el gesto de tres dedos se salta los espacios vacíos, y un cambio que llega a la
// mitad de otro sigue desde donde iba en vez de brincar.
export default class Cambio {
    constructor(ext) {
        this._cambios = new InjectionManager();
        const este = this;
        const control = WorkspaceAnimationController.prototype;
        this._cambios.overrideMethod(WorkspaceGroup.prototype, '_createBackground', () => () => {});
        this._cambios.overrideMethod(control, '_prepareWorkspaceSwitch', original => function (indices) {
            if (this._switchData)
                return;
            original.call(this, indices ?? ocupados(ext));
            // Con un espacio en cada monitor, éste es nada más el del principal.
            if (ext.reparto.activo) {
                const {monitors} = this._switchData;
                this._switchData.monitors = monitors.filter(m => m.index === Main.layoutManager.primaryIndex || m.destroy());
            }
            for (const m of this._switchData.monitors)
                m.insert_child_at_index(new WorkspaceBackground(null, m._monitor), 0);
        });
        this._cambios.overrideMethod(control, 'cancelSwitchAnimation', original => function () {
            const d = this._switchData;
            este._corte = d && !d.gestureActivated ? este._leer(d) : null;
            original.call(this);
        });
        this._cambios.overrideMethod(control, 'animateSwitch', original => function (de, a, rumbo, listo) {
            const corte = este._corte;
            este._corte = null;
            if (ext.reparto.esAjeno(de, a)) {
                listo();
                return;
            }
            if (corte && GLib.get_monotonic_time() - corte.hora < SEGUIDO)
                este._seguir(this, corte, a, listo);
            else
                original.call(this, de, a, rumbo, listo);
            // Acomodado de una vez: una grabación puede tomar un cuadro antes de que Clutter lo haga, y
            // sin esto sale el escritorio sin ventanas.
            this._switchData?.monitors.forEach(m => m._container.get_allocation_box());
        });
    }

    destroy() {
        this._cambios.clear();
        this._corte = null;
    }

    // Los espacios que se alcanzaban a ver y qué tan recorridos iban.
    _leer({monitors}) {
        const grupo = monitors.find(m => m.index === Main.layoutManager.primaryIndex);
        if (!grupo)
            return null;
        const {progress} = grupo;
        const indices = grupo._workspaceGroups.map(g => g.workspace.index());
        const primero = Math.floor(progress);
        return {
            indices: indices.slice(primero, Math.ceil(progress) + 1),
            avance: progress - primero,
            hora: GLib.get_monotonic_time(),
        };
    }

    // Como animateSwitch, con los que se veían en su lugar y el nuevo de su lado.
    _seguir(control, {indices, avance}, a, listo) {
        let desde = avance;
        if (!indices.includes(a)) {
            if (a > Math.max(...indices)) {
                indices = [...indices, a];
            } else {
                indices = [a, ...indices];
                desde++;
            }
        }
        control._swipeTracker.enabled = false;
        control._prepareWorkspaceSwitch(indices);
        const datos = control._switchData;
        datos.inProgress = true;
        const destino = global.workspace_manager.get_workspace_by_index(a);
        for (const m of datos.monitors) {
            m.progress = desde;
            const params = {duration: WINDOW_ANIMATION_TIME, mode: Clutter.AnimationMode.EASE_OUT_CUBIC};
            if (m.index === Main.layoutManager.primaryIndex) {
                params.onComplete = () => {
                    control._finishWorkspaceSwitch(datos);
                    listo();
                    control._swipeTracker.enabled = true;
                };
            }
            m.ease_property('progress', m.getWorkspaceProgress(destino), params);
        }
    }
}
