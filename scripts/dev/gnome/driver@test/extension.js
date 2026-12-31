import Clutter from 'gi://Clutter';
import Gio from 'gi://Gio';
import GLib from 'gi://GLib';
import Meta from 'gi://Meta';
import Shell from 'gi://Shell';
import St from 'gi://St';

import * as Main from 'resource:///org/gnome/shell/ui/main.js';
import {Extension} from 'resource:///org/gnome/shell/extensions/extension.js';

// Global `T`: mouse, teclado y capturas para `sesion NOMBRE ev 'JS'`. Coordenadas lógicas.
export default class Driver extends Extension {
    enable() {
        global.context.unsafe_mode = true;
        // SIN CANDADO: el de la sesión de prueba valida contra el PAM real y bloquea la cuenta
        // del usuario. No lo quites.
        if (Main.screenShield)
            Main.screenShield.lock = Main.screenShield.activate = () => console.log('driver: candado ignorado');
        if (globalThis.T)
            return;
        const seat = Clutter.get_default_backend?.()?.get_default_seat?.() ??
            global.stage.get_context().get_backend().get_default_seat();
        const raton = seat.create_virtual_device(Clutter.InputDeviceType.POINTER_DEVICE);
        const teclas = seat.create_virtual_device(Clutter.InputDeviceType.KEYBOARD_DEVICE);
        const ya = () => GLib.get_monotonic_time();
        const {PRESSED, RELEASED} = Clutter.ButtonState;
        const {PRESSED: ABAJO, RELEASED: ARRIBA} = Clutter.KeyState;
        const valor = k => typeof k === 'number' ? k : Clutter[`KEY_${k}`];
        const T = {
            Clutter, Gio, GLib, Meta, Shell, St, Main,
            z: ms => new Promise(r => GLib.timeout_add(GLib.PRIORITY_DEFAULT, ms, () => {
                r();
                return GLib.SOURCE_REMOVE;
            })),
            move: (x, y) => raton.notify_absolute_motion(ya(), x, y),
            // Con esto sí empuja contra una orilla: la presión que saca al dock.
            push: (dx, dy) => raton.notify_relative_motion(ya(), dx, dy),
            press: (b = Clutter.BUTTON_PRIMARY) => raton.notify_button(ya(), b, PRESSED),
            release: (b = Clutter.BUTTON_PRIMARY) => raton.notify_button(ya(), b, RELEASED),
            click: async (x, y, b = Clutter.BUTTON_PRIMARY) => {
                T.move(x, y);
                await T.z(120);
                T.press(b);
                await T.z(40);
                T.release(b);
            },
            // Varios pasos, como una mano: los arrastres de verdad.
            drag: async (x0, y0, x1, y1, ms = 300) => {
                T.move(x0, y0);
                await T.z(120);
                T.press();
                for (let i = 1; i <= 12; i++) {
                    T.move(x0 + (x1 - x0) * i / 12, y0 + (y1 - y0) * i / 12);
                    await T.z(ms / 12);
                }
                T.release();
            },
            wheel: (up, x, y) => {
                if (x !== undefined)
                    T.move(x, y);
                raton.notify_discrete_scroll(ya(), up ? Clutter.ScrollDirection.UP : Clutter.ScrollDirection.DOWN,
                    Clutter.ScrollSource.WHEEL);
            },
            // Dos dedos en el touchpad: lo que se mueven, en pixeles. Sin nada, se levantan.
            dedos: (dy = 0, dx = 0) => {
                const {NONE, HORIZONTAL, VERTICAL} = Clutter.ScrollFinishFlags;
                raton.notify_scroll_continuous(ya(), dx / 10, dy / 10, Clutter.ScrollSource.FINGER,
                    dx || dy ? NONE : HORIZONTAL | VERTICAL);
            },
            combo: (...ks) => {
                const v = ks.map(valor);
                v.forEach(k => teclas.notify_keyval(ya(), k, ABAJO));
                v.reverse().forEach(k => teclas.notify_keyval(ya(), k, ARRIBA));
            },
            key: k => T.combo(k),
            // Una tecla que se queda apretada (o se suelta).
            teclas: (k, abajo) => teclas.notify_keyval(ya(), valor(k), abajo ? ABAJO : ARRIBA),
            type: async texto => {
                for (const c of texto) {
                    T.combo(Clutter.unicode_to_keysym(c.codePointAt(0)));
                    await T.z(25);
                }
            },
            // Las ventanas de la barra: nombre, papel y caja.
            wins: () => global.display.list_all_windows().map(w => {
                const r = w.get_frame_rect();
                return `${w.get_title()?.slice(0, 160)} @ ${r.x},${r.y} ${r.width}x${r.height}`;
            }).join('\n'),
            shot: ruta => {
                const s = new Shell.Screenshot();
                const out = Gio.File.new_for_path(ruta).replace(null, false, Gio.FileCreateFlags.NONE, null);
                s.screenshot(false, out, (_o, res) => {
                    s.screenshot_finish(res);
                    out.close(null);
                });
            },
        };
        globalThis.T = T;
    }

    disable() {
        // Se queda: apagar una extensión reinicia a las demás.
    }
}
