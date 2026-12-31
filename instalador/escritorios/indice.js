// Los escritorios que hay: cada archivo de esta carpeta es uno (instalador/LEEME.md).
import Gio from 'gi://Gio';

const carpeta = Gio.File.new_for_uri(import.meta.url).get_parent();

export async function escritorios() {
    const todos = [];
    for (const f of carpeta.enumerate_children('standard::name', 0, null)) {
        const nombre = f.get_name();
        if (nombre.endsWith('.js') && nombre !== 'indice.js')
            todos.push((await import(`./${nombre}`)).default);
    }
    return todos;
}
