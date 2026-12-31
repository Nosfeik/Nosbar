// SPDX-License-Identifier: GPL-2.0-or-later
// Le quita a GNOME los atajos que usa nosbar, y se los regresa. Lo corren
// instalar-atajos.sh y quitar-atajos.sh:
//   gjs -m atajos.js instalar|regresar|ver ESQUEMAS GUARDADO
import Gio from 'gi://Gio';
import GLib from 'gi://GLib';
import System from 'system';

import {Atajos, devolver, devolverMonitores} from './nosbar@nosfeik/atajos.js';

const [accion, esquemas, guardado] = ARGV;
const fuente = Gio.SettingsSchemaSource.new_from_directory(esquemas, Gio.SettingsSchemaSource.get_default(), false);
const nuestros = new Gio.Settings({settings_schema: fuente.lookup('org.gnome.shell.extensions.nosbar', false)});
const atajos = new Atajos(nuestros);

// Lo que lee la persona: el idioma lo dice instalador/revisar.sh.
const di = (es, en) => GLib.getenv('NOSBAR_IDIOMA') === 'en' ? en : es;

const archivo = Gio.File.new_for_path(guardado);
const leer = (tipo, texto) => GLib.Variant.parse(tipo, texto, null, null);

function previos() {
    if (!archivo.query_exists(null))
        return [];
    return JSON.parse(new TextDecoder().decode(archivo.load_contents(null)[1]));
}

function guardar(lista) {
    if (lista.length) {
        GLib.mkdir_with_parents(archivo.get_parent().get_path(), 0o700);
        GLib.file_set_contents(guardado, `${JSON.stringify(lista, null, 2)}\n`);
    } else if (archivo.query_exists(null)) {
        archivo.delete(null);
    }
}

// [{tecla, nuestro, otro}]
function choques() {
    const lista = atajos.lista();
    return lista.filter(a => a.id.startsWith('nuestros/')).flatMap(a => a.teclas.flatMap(tecla =>
        atajos.choques(tecla, a.id, lista).filter(o => !o.id.startsWith('nuestros/')).map(otro => ({tecla, nuestro: a, otro}))));
}

const teclas = t => t.length ? t.join(' ') : di('sin atajo', 'no shortcut');

switch (accion) {
case 'ver':
    for (const {tecla, nuestro, otro} of choques())
        print(`${tecla}  ${nuestro.id.slice(9)} <-> ${otro.nombre} (${otro.id})`);
    break;
case 'instalar': {
    const lista = previos();
    for (const {tecla, otro} of choques()) {
        // Lo de antes se guarda una sola vez, aunque esto se corra de nuevo.
        let p = lista.find(x => x.id === otro.id);
        if (!p)
            lista.push(p = {id: otro.id, antes: atajos.crudo(otro.id)});
        atajos.quitar(otro.id, tecla);
        p.puesto = atajos.crudo(otro.id);
        print(`${otro.nombre}: ${di('ya no usa', 'no longer uses')} ${tecla} (${teclas(atajos.teclas(otro.id))})`);
        guardar(lista);
    }
    break;
}
case 'regresar': {
    // Normalmente ya lo hizo la extensión al apagarse.
    devolver(nuestros);
    devolverMonitores(nuestros);
    const lista = previos();
    if (!lista.length)
        print(di('No hay nada que regresar.', 'Nothing to give back.'));
    for (const {id, antes, puesto} of lista) {
        try {
            // Si lo cambiaste después, se queda como lo dejaste.
            if (atajos.crudo(id) !== puesto) {
                print(`${id}: ${di('lo cambiaste después, no lo toco', 'you changed it later, it stays')}`);
                continue;
            }
            atajos.regresar(id, antes, leer);
            print(`${id}: ${teclas(atajos.teclas(id))}`);
        } catch (e) {
            print(`${id}: ${e.message}`);
        }
    }
    guardar([]);
    break;
}
default:
    printerr('uso: atajos.js instalar|regresar|ver ESQUEMAS GUARDADO');
    System.exit(2);
}
Gio.Settings.sync();
