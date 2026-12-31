// Lee y escribe settings.toml sin la barra, para lo que se escoge al instalar (instalar.sh):
//   gjs -m ajustes.js leer ARCHIVO clave=si_no_está…
//   gjs -m ajustes.js poner ARCHIVO clave=valor…
// Abierta, el archivo lo escribe ella. El formato es el de shell/src/settings.rs: secciones y una
// clave por renglón, y lo que no conozca aquí se queda como está.
import GLib from 'gi://GLib';
import System from 'system';

const [accion, ruta, ...pares] = ARGV;
const CABEZA = '# Ajustes de nosbar. Los escribe la barra (Ajustes, Super+Coma);\n# aquí solo queda lo que cambiaste respecto a los defaults.\nversion = 1\n';

function abrir() {
    if (!GLib.file_test(ruta, GLib.FileTest.EXISTS))
        return CABEZA.trimEnd().split('\n');
    return new TextDecoder().decode(GLib.file_get_contents(ruta)[1]).trimEnd().split('\n');
}

// Dónde empieza y dónde termina una sección.
function seccion(renglones, nombre) {
    const de = renglones.findIndex(r => r.trim() === `[${nombre}]`);
    if (de < 0)
        return null;
    const sigue = renglones.findIndex((r, i) => i > de && /^\s*\[/.test(r));
    let a = sigue < 0 ? renglones.length : sigue;
    while (a > de + 1 && !renglones[a - 1].trim())
        a--;
    return [de, a];
}

function busca(renglones, clave) {
    const [nombre, llave] = clave.split('.');
    const lugar = seccion(renglones, nombre);
    if (!lugar)
        return -1;
    return renglones.findIndex((r, i) => i > lugar[0] && i < lugar[1] && r.split('=')[0].trim() === llave);
}

const crudo = v => /^(true|false|-?\d+(\.\d+)?)$/.test(v) ? v : JSON.stringify(v);

function poner(renglones, clave, valor) {
    const [nombre, llave] = clave.split('.');
    const nuevo = `${llave} = ${crudo(valor)}`;
    const esta = busca(renglones, clave);
    if (esta >= 0) {
        renglones[esta] = nuevo;
        return;
    }
    const lugar = seccion(renglones, nombre);
    if (lugar)
        renglones.splice(lugar[1], 0, nuevo);
    else
        renglones.push('', `[${nombre}]`, nuevo);
}

const partes = pares.map(p => [p.slice(0, p.indexOf('=')), p.slice(p.indexOf('=') + 1)]);
if (!ruta || !partes.length || !['leer', 'poner'].includes(accion) || partes.some(([c, v]) => !/^[a-z_]+\.[a-z0-9_]+$/.test(c) || /[\n\r]/.test(v))) {
    printerr('uso: ajustes.js leer|poner ARCHIVO clave=valor…');
    System.exit(2);
}
const renglones = abrir();
if (accion === 'leer') {
    for (const [clave, falta] of partes) {
        const esta = busca(renglones, clave);
        const valor = esta < 0 ? falta : renglones[esta].slice(renglones[esta].indexOf('=') + 1).trim();
        print(`${clave}=${valor.replace(/^"(.*)"$/, '$1')}`);
    }
} else {
    for (const [clave, valor] of partes) {
        poner(renglones, clave, valor);
        print(`${clave}: ${valor}`);
    }
    GLib.mkdir_with_parents(GLib.path_get_dirname(ruta), 0o755);
    GLib.file_set_contents(ruta, `${renglones.join('\n')}\n`);
}
