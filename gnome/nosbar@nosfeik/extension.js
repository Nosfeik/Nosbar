import {Extension} from 'resource:///org/gnome/shell/extensions/extension.js';
import * as Main from 'resource:///org/gnome/shell/ui/main.js';

import {Aspecto} from './aspecto.js';
import {Puente} from './puente.js';
import {Reparto} from './reparto.js';
import {Ventanas} from './ventanas.js';
import {MODULOS} from './modulos/lista.js';

// Arranca nosbar (Rust) como cliente propio de Mutter, acomoda sus ventanas y carga los
// módulos que le pasan lo que nada más sabe la shell. El contrato está en docs/GNOME.md.
export default class NosbarExtension extends Extension {
    enable() {
        this.acabando = false;
        this.settings = this.getSettings();
        this.puente = new Puente(this);
        this.ventanas = new Ventanas(this);
        this.aspecto = new Aspecto(this);
        this.reparto = new Reparto(this);
        this._modulos = [];
        for (const Modulo of MODULOS) {
            // Un módulo roto no se lleva a los demás.
            try {
                this._modulos.push(new Modulo(this));
            } catch (e) {
                console.error(`nosbar: ${Modulo.name}: ${e}\n${e.stack}`);
            }
        }
        // Al cerrar sesión GNOME destruye todos los actores sin apagar las extensiones, y todavía corre
        // un ciclo: ahí se muere el proceso de la barra, y su aviso llegaría a los nuestros ya sin vida.
        Main.layoutManager.uiGroup.connectObject('destroy', () => {
            this.acabando = true;
            this.disable();
        }, this);
        this.puente.arrancar();
    }

    disable() {
        if (!this._modulos)
            return;
        Main.layoutManager.uiGroup.disconnectObject(this);
        for (const m of this._modulos.reverse()) {
            try {
                m.destroy();
            } catch (e) {
                console.error(`nosbar: ${m.constructor.name}: ${e}\n${e.stack}`);
            }
        }
        this._modulos = null;
        this.reparto.destroy();
        this.aspecto.destroy();
        this.puente.destroy();
        this.ventanas.destroy();
        this.puente = this.ventanas = this.aspecto = this.reparto = this.settings = null;
    }
}
