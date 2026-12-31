import Gio from 'gi://Gio';
import GLib from 'gi://GLib';
import St from 'gi://St';

import {InjectionManager} from 'resource:///org/gnome/shell/extensions/extension.js';
import {RunDialog} from 'resource:///org/gnome/shell/ui/runDialog.js';
import {WorkspaceSwitcherPopup} from 'resource:///org/gnome/shell/ui/workspaceSwitcherPopup.js';

import {Dock} from './dock.js';
import {despues} from './fondo.js';

// Lo que dibuja GNOME (dock, menús, diálogos, Alt+Tab) con los colores del notch. Rust los manda
// al arrancar y cada vez que cambian el tema o el acento.
export default class Estilo {
    constructor(ext) {
        this._ext = ext;
        this._plantilla = new TextDecoder().decode(ext.dir.get_child('estilo.css').load_contents(null)[1]);
        this._dock = new Dock(ext);
        this._cambios = new InjectionManager();
        // Las píldoras de los espacios ya enseñan el cambio.
        this._cambios.overrideMethod(WorkspaceSwitcherPopup.prototype, 'display', () => () => {});
        // Alt+F2 sin «Press ESC to close»: la misma etiqueta sí enseña los errores.
        const este = this;
        this._cambios.overrideMethod(RunDialog.prototype, 'open', original => function (...args) {
            if (!este._ayuda) {
                const etiqueta = este._ayuda = this._descriptionLabel;
                const {text} = etiqueta;
                etiqueta.connectObject('notify::text', () => (etiqueta.visible = etiqueta.text !== text), este);
                etiqueta.hide();
            }
            return original.call(this, ...args);
        });
        ext.puente.atender('colores', c => despues('colores', () => this._ext && this._poner(c)));
    }

    destroy() {
        this._ext.puente.dejar('colores');
        this._cambios.clear();
        this._ayuda?.disconnectObject(this);
        this._ayuda?.show();
        this._dock.destroy();
        this._quitar();
        this._ext = null;
    }

    _poner(colores) {
        const css = this._plantilla.replace(/@(\w+)@/g, (_t, nombre) => colores[nombre]);
        // Cada vez con otro nombre: St no vuelve a leer uno que ya conoce.
        this._vez = (this._vez ?? 0) + 1;
        const archivo = Gio.File.new_for_path(GLib.build_filenamev([
            GLib.get_user_runtime_dir(), `nosbar-estilo-${this._vez}.css`]));
        archivo.replace_contents(css, null, false, Gio.FileCreateFlags.PRIVATE, null);
        const antes = this._hoja;
        this._tema().load_stylesheet(archivo);
        this._hoja = archivo;
        this._soltar(antes);
        this._dock.pintar(colores);
    }

    _quitar() {
        this._soltar(this._hoja);
        this._hoja = null;
    }

    _soltar(archivo) {
        if (!archivo)
            return;
        this._tema().unload_stylesheet(archivo);
        archivo.delete(null);
    }

    _tema() {
        return St.ThemeContext.get_for_stage(global.stage).get_theme();
    }
}
