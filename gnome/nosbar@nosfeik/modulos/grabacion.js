import GLib from 'gi://GLib';

// Después de leer lo que mandaron las ventanas (1) y antes de que Mutter pinte para quien graba (200).
const PRONTO = GLib.PRIORITY_HIGH_IDLE;

// La grabadora de GNOME, y quien reciba la pantalla por memoria, no se quedan con el cuadro que salió:
// Mutter pinta todo otra vez un poquito después, sin acomodar antes lo que acaba de cambiar. Si en medio
// llegó un cuadro de la barra, la superficie sale en su lugar nuevo con el tamaño de antes: el panel
// aplastado hacia un lado. En la pantalla no pasa, ahí siempre acomoda y luego pinta.
//
// Mientras alguien graba, lo nuestro que cambia de tamaño se acomoda antes de que le toque a él.
export default class Grabacion {
    constructor(ext) {
        this._ventanas = ext.ventanas;
        this._sesiones = new Set();
        this._oidos = new Set();
        this._cambiaron = new Set();
        global.backend.get_remote_access_controller()?.connectObject('new-handle', (_c, s) => this._sesion(s), this);
    }

    destroy() {
        global.backend.get_remote_access_controller()?.disconnectObject(this);
        for (const s of this._sesiones)
            s.disconnectObject(this);
        this._sesiones.clear();
        this._soltar();
        this._ventanas = null;
    }

    _sesion(s) {
        this._sesiones.add(s);
        s.connectObject('stopped', () => {
            this._sesiones.delete(s);
            if (!this._sesiones.size)
                this._soltar();
        }, this);
        this._ventanas.capas.forEach(c => this._oir(c));
    }

    _oir(actor) {
        if (this._oidos.has(actor))
            return;
        this._oidos.add(actor);
        actor.connectObject(
            'child-added', (_a, hijo) => this._oir(hijo),
            // Mutter nada más las suelta, no las destruye: si no se dejan ir, se quedan con su textura.
            'child-removed', (_a, hijo) => this._dejar(hijo),
            'destroy', () => this._dejar(actor),
            this);
        // Una superficie (`Meta.SurfaceActor` no se ve desde JS).
        if (actor.content) {
            actor.connectObject('size-changed', () => this._cambio(actor), this);
            this._cambio(actor);
        }
        actor.get_children().forEach(hijo => this._oir(hijo));
    }

    _dejar(actor) {
        if (!this._oidos.delete(actor))
            return;
        this._cambiaron.delete(actor);
        actor.disconnectObject(this);
        actor.get_children().forEach(hijo => this._dejar(hijo));
    }

    _cambio(actor) {
        this._cambiaron.add(actor);
        this._espera ||= GLib.idle_add(PRONTO, () => {
            this._espera = 0;
            // Preguntarle su lugar a uno que está pendiente acomoda todo lo que falte.
            this._cambiaron.forEach(a => a.get_allocation_box());
            this._cambiaron.clear();
            return GLib.SOURCE_REMOVE;
        });
    }

    _soltar() {
        for (const actor of this._oidos)
            actor.disconnectObject(this);
        this._oidos.clear();
        this._cambiaron.clear();
        if (this._espera)
            GLib.source_remove(this._espera);
        this._espera = 0;
    }
}
