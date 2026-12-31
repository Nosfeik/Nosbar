// Lo abre ../instalar. Sale con 3 si no hay GTK4 y con 4 si no hay pantalla: entonces sigue el de la
// terminal.
import GLib from 'gi://GLib';
import System from 'system';

import {di} from './textos.js';

const USO = di([`uso: instalar [--idioma=es|en] [--escritorio=ID]
       instalar --simular [--instalado] [--falta] [--entrada] [--fallar=PASO]   hace como que instala, sin tocar nada`,
`usage: instalar [--idioma=es|en] [--escritorio=ID]
       instalar --simular [--instalado] [--falta] [--entrada] [--fallar=STEP]   pretends to install, touching nothing`]);

const opciones = {simula: ''};
for (const a of ARGV) {
    const [, llave, valor] = a.match(/^--([a-z]+)(?:=(.+))?$/) ?? [];
    if (['idioma', 'escritorio'].includes(llave) && valor) {
        opciones[llave] = valor;
    } else if (llave === 'simular' && !valor) {
        opciones.simular = true;
    } else if (['instalado', 'falta', 'entrada'].includes(llave) && !valor || llave === 'fallar' && valor) {
        opciones.simula += ` ${a.slice(2)}`;
    } else {
        (a === '--help' || a === '-h' ? print : printerr)(USO);
        System.exit(a === '--help' || a === '-h' ? 0 : 2);
    }
}
if (opciones.simula && !opciones.simular) {
    printerr(USO);
    System.exit(2);
}

let Gtk;
try {
    ({default: Gtk} = await import('gi://Gtk?version=4.0'));
} catch {
    System.exit(3);
}
GLib.set_prgname('nosbar-instalador');
if (!Gtk.init_check())
    System.exit(4);
const {abrir} = await import('./ventana.js');
const vueltas = new GLib.MainLoop(null, false);
abrir(opciones, () => vueltas.quit()).catch(e => {
    console.error(e);
    System.exit(1);
});
await vueltas.runAsync();
