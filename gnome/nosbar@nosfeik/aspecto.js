import Meta from 'gi://Meta';
import Mtk from 'gi://Mtk';
import St from 'gi://St';

import {InjectionManager} from 'resource:///org/gnome/shell/extensions/extension.js';
import * as Main from 'resource:///org/gnome/shell/ui/main.js';
import * as Signals from 'resource:///org/gnome/shell/misc/signals.js';

// Lo que la barra ya deja entre sus píldoras y las ventanas (`views::EDGE`).
const ORILLA = 4;
// El dock fijo también trae su aire: de su orilla a donde empieza a pintarse.
const DOCK = 'dashtodockContainer';

const {TOP, BOTTOM, LEFT, RIGHT} = Meta.Side;

// `[windows]` de settings.toml: el radio, el margen y el título de las ventanas. Rust los manda al
// arrancar y cuando cambian; los módulos los leen de `ext.aspecto` y, si necesitan enterarse, oyen
// 'cambio'. El margen es también la separación del mosaico.
export class Aspecto extends Signals.EventEmitter {
    constructor(ext) {
        super();
        this._ext = ext;
        this.radio = 0;
        this.margen = 0;
        this.titulos = true;
        // Lo dice el modo mosaico, prendido o apagado.
        this.mosaico = false;
        this._docks = new Set();
        ext.puente.atender('aspecto', d => this._poner(d));

        // El aire de las orillas va en el área de trabajo: así lo respetan solos el maximizado, el
        // medio lado, el mosaico y las ventanas nuevas.
        this._cambios = new InjectionManager();
        const este = this;
        this._cambios.overrideMethod(Meta.Workspace.prototype, 'set_builtin_struts', original => function (struts) {
            return original.call(this, este._conMargen(struts));
        });
    }

    destroy() {
        this._ext.puente.dejar('aspecto');
        this._cambios.clear();
        for (const fondo of this._docks)
            fondo.disconnectObject(this);
        this._docks.clear();
        Main.layoutManager._queueUpdateRegions();
        this._ext = null;
    }

    _poner({radio, margen, titulos}) {
        if (radio === this.radio && margen === this.margen && titulos === this.titulos)
            return;
        const mueve = margen !== this.margen;
        Object.assign(this, {radio, margen, titulos});
        if (mueve)
            Main.layoutManager._queueUpdateRegions();
        this.emit('cambio');
    }

    enMosaico(si) {
        this.mosaico = si;
        this.emit('cambio');
    }

    // Lo que ya separa de las ventanas lo que aparta ese rectángulo.
    _aire(rect, side) {
        const actor = Main.uiGroup.get_children().find(a => {
            if (a.name !== 'nosbar-hueco' && a.name !== DOCK)
                return false;
            const [x, y] = a.get_transformed_position();
            return Math.abs(x - rect.x) <= 1 && Math.abs(y - rect.y) <= 1;
        });
        if (actor?.name !== DOCK)
            return actor ? ORILLA : 0;
        const fondo = busca(actor, a => a instanceof St.Widget && a.visible && a.has_style_class_name('dash-background'));
        if (!fondo)
            return 0;
        const aire = aireDe(fondo, actor, side);
        // El dock se acomoda después de apartar su lugar, y eso GNOME no lo vuelve a preguntar.
        fondo.disconnectObject(this);
        this._docks.add(fondo);
        fondo.connectObject(
            'notify::allocation', () => aireDe(fondo, actor, side) !== aire && Main.layoutManager._queueUpdateRegions(),
            'destroy', () => this._docks.delete(fondo), this);
        return aire;
    }

    // Cada orilla de cada monitor aparta lo que ya apartaba y el margen.
    _conMargen(struts) {
        if (!this.margen)
            return struts;
        const mas = [];
        for (const m of Main.layoutManager.monitors) {
            const orilla = new Mtk.Rectangle({x: m.x, y: m.y, width: m.width, height: m.height});
            for (const side of [TOP, BOTTOM, LEFT, RIGHT]) {
                let grueso = 0;
                let aire = 0;
                for (const {rect, side: lado} of struts) {
                    if (lado !== side || !orilla.overlap(rect))
                        continue;
                    const g = side === TOP || side === BOTTOM ? rect.height : rect.width;
                    if (g <= grueso)
                        continue;
                    grueso = g;
                    aire = this._aire(rect, side);
                }
                grueso += Math.max(0, this.margen - aire);
                mas.push(new Meta.Strut({
                    side,
                    rect: new Mtk.Rectangle({
                        x: side === RIGHT ? m.x + m.width - grueso : m.x,
                        y: side === BOTTOM ? m.y + m.height - grueso : m.y,
                        width: side === LEFT || side === RIGHT ? grueso : m.width,
                        height: side === TOP || side === BOTTOM ? grueso : m.height,
                    }),
                }));
            }
        }
        return [...struts, ...mas];
    }
}

// Por el lugar que tiene asignado: cuando entra deslizándose, se dibuja en otro lado.
function aireDe(fondo, dock, side) {
    let {x1: x, y1: y} = fondo.get_allocation_box();
    for (let a = fondo.get_parent(); a && a !== dock; a = a.get_parent()) {
        const caja = a.get_allocation_box();
        x += caja.x1;
        y += caja.y1;
    }
    const aire = {
        [TOP]: dock.height - y - fondo.height,
        [BOTTOM]: y,
        [LEFT]: dock.width - x - fondo.width,
        [RIGHT]: x,
    }[side];
    // Mientras se acomoda puede salir cualquier cosa.
    return aire > 0 && aire < 24 ? Math.round(aire) : 0;
}

function busca(actor, cual) {
    if (cual(actor))
        return actor;
    for (const h of actor.get_children()) {
        const esta = busca(h, cual);
        if (esta)
            return esta;
    }
    return null;
}
