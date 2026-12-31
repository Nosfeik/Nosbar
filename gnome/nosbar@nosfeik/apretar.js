import Clutter from 'gi://Clutter';
import GLib from 'gi://GLib';

import * as Main from 'resource:///org/gnome/shell/ui/main.js';

const {BUTTON1_MASK, BUTTON2_MASK, BUTTON3_MASK} = Clutter.ModifierType;
const abajo = () => (global.get_pointer()[2] & (BUTTON1_MASK | BUTTON2_MASK | BUTTON3_MASK)) !== 0;
// Cada cuánto se mira si ya soltó (ms).
const MIRA = 20;

let tapa = null;

// Un St.Button que hace lo suyo al apretarlo y no al soltarlo: con un toque en el touchpad, libinput
// se guarda el «soltó» hasta 300 ms por si era para arrastrar. No es para lo que también se arrastra
// o se deja apretado, ni para lo que no tiene regreso. `alSoltar`: lo que tenga que esperar a que el
// botón ya no esté abajo.
export function alApretar(boton, alSoltar) {
    const gesto = boton.get_actions().find(a => a instanceof Clutter.ClickGesture);
    if (!gesto)
        return;
    gesto.recognize_on_press = true;
    // Para St se suelta en cuanto se reconoce: lo apretado se le deja puesto hasta que de verdad pase.
    let apretado = false;
    gesto.connect('notify::state', () => {
        const antes = apretado;
        apretado = gesto.state === Clutter.GestureState.COMPLETED;
        if (apretado) {
            boton.add_style_pseudo_class('active');
        } else if (antes) {
            boton.remove_style_pseudo_class('active');
            alSoltar?.();
        }
    });
}

// Lo que se quita al apretarlo deja abajo del puntero otra cosa, y el «soltó» le caería a ella.
// Mutter se lo da a las ventanas antes de que lo vea nadie de la shell: lo único que lo para, sin
// quitarle el teclado a nadie, es que ahí haya algo nuestro. Con el botón arriba no hace nada.
export function taparHastaSoltar() {
    if (tapa || !abajo())
        return;
    tapa = new Clutter.Actor({name: 'nosbar-tapa', reactive: true});
    tapa.add_constraint(new Clutter.BindConstraint({source: Main.uiGroup, coordinate: Clutter.BindCoordinate.ALL}));
    Main.uiGroup.add_child(tapa);
    // Una vuelta más después de que se suelta: su aviso puede venir en camino.
    let falta = 1;
    let reloj = GLib.timeout_add(GLib.PRIORITY_DEFAULT, MIRA, () => {
        if (abajo() || falta-- > 0)
            return GLib.SOURCE_CONTINUE;
        reloj = 0;
        tapa.destroy();
        return GLib.SOURCE_REMOVE;
    });
    tapa.connect('destroy', () => {
        if (reloj)
            GLib.source_remove(reloj);
        tapa = null;
    });
}
