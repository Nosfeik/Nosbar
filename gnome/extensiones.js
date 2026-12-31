// Prende la extensión de nosbar y apaga las que duplica, y lo regresa. Lo corren
// instalar.sh y desinstalar.sh:
//   gjs -m extensiones.js instalar|regresar|ver GUARDADO
// Va directo a GSettings: gnome-extensions no conoce una nueva hasta que se reinicia la sesión.
import Gio from 'gi://Gio';
import GLib from 'gi://GLib';
import System from 'system';

const NUESTRA = 'nosbar@nosfeik';
// La bandeja ya viene en la barra.
const DUPLICADAS = ['appindicatorsupport@rgcjonas.gmail.com'];
// Lo que cambia en otras extensiones: [extensión, esquema, llave, valor]. Sin valor nada más se
// guarda cómo estaba, porque lo mueve nosbar.
// - Los menús, los diálogos y las tarjetas de actividades van sólidos, como los de la barra, y no de
//   vidrio. El fondo de actividades sí se queda difuminado.
// - El dock suelto solo sale al llevar el puntero a la orilla, aunque no haya ventanas encima, y con
//   un empujón chico. Fijo o suelto lo pone su botón, la orilla la de la barra (modulos/dock.js), y
//   Ajustes → Dock puede quitarlo: sin nosbar no habría cómo regresarlo.
const AJUSTES = [
    ['blur-my-shell', '.popup', 'blur', 'false'],
    ['blur-my-shell', '.appfolder', 'blur', 'false'],
    ['blur-my-shell', '.overview', 'override-overview-component-style', 'false'],
    ['dash-to-dock', '', 'autohide', 'true'],
    ['dash-to-dock', '', 'intellihide', 'false'],
    ['dash-to-dock', '', 'pressure-threshold', '30.0'],
    ['dash-to-dock', '', 'dock-fixed', null],
    ['dash-to-dock', '', 'dock-position', null],
    ['dash-to-dock', '', 'manualhide', null],
].map(([extension, hijo, llave, valor]) => ({
    extension, llave, valor, esquema: `org.gnome.shell.extensions.${extension}${hijo}`,
    // Los tres primeros se guardaron así antes de que hubiera más.
    nombre: hijo ? `${hijo.slice(1)}/${llave}` : `${extension}/${llave}`,
})).filter(a => Gio.SettingsSchemaSource.get_default().lookup(a.esquema, true))
    .map(a => ({...a, donde: new Gio.Settings({schema_id: a.esquema})}));
// El tema de GTK lo mueve nosbar con claro y oscuro (modulos/pantalla.js): aquí se guarda cuál había.
const GTK = {donde: new Gio.Settings({schema_id: 'org.gnome.desktop.interface'}), llave: 'gtk-theme'};
const esNuestro = () => /^nosbar-(light|dark)$/.test(GTK.donde.get_string(GTK.llave));
const PRENDIDAS = 'enabled-extensions';
// Le gana a la otra lista.
const APAGADAS = 'disabled-extensions';

// Lo que lee la persona: el idioma lo dice instalador/revisar.sh.
const di = (es, en) => GLib.getenv('NOSBAR_IDIOMA') === 'en' ? en : es;

const [accion, guardado] = ARGV;
const shell = new Gio.Settings({schema_id: 'org.gnome.shell'});
const iguales = (a, b) => a.length === b.length && a.every((u, i) => u === b[i]);

function poner(llave, lista) {
    if (!iguales(lista, shell.get_strv(llave)))
        shell.set_strv(llave, lista);
}

const dice = ({donde, llave}) => donde.get_value(llave).print(false);

function pone({donde, llave}, texto) {
    if (texto === null)
        donde.reset(llave);
    else
        donde.set_value(llave, GLib.Variant.parse(donde.get_value(llave).get_type(), texto, null, null));
}

const estaba = llave => ({crudo: shell.get_user_value(llave)?.print(true) ?? null, lista: shell.get_strv(llave)});

// Lo que prendiste o apagaste después de instalar se respeta.
function regresar(llave, {crudo, lista}, vuelve) {
    const ahora = shell.get_strv(llave);
    const nueva = [
        ...lista.filter(u => ahora.includes(u) || vuelve.includes(u)),
        ...ahora.filter(u => !lista.includes(u) && u !== NUESTRA),
    ];
    if (!iguales(nueva, lista))
        poner(llave, nueva);
    else if (crudo === null)
        shell.reset(llave);
    else
        shell.set_value(llave, GLib.Variant.parse(new GLib.VariantType('as'), crudo, null, null));
}

switch (accion) {
case 'ver':
case 'instalar': {
    const antes = shell.get_strv(PRENDIDAS);
    const apagadas = shell.get_strv(APAGADAS);
    const lista = antes.filter(u => !DUPLICADAS.includes(u));
    if (!lista.includes(NUESTRA))
        lista.push(NUESTRA);
    if (!antes.includes(NUESTRA) || apagadas.includes(NUESTRA))
        print(di(`Prendo ${NUESTRA}`, `Turned on: ${NUESTRA}`));
    for (const u of antes.filter(x => DUPLICADAS.includes(x)))
        print(di(`Apago ${u}`, `Turned off: ${u}`));
    for (const a of AJUSTES.filter(x => x.valor !== null && dice(x) !== x.valor))
        print(di(`Pongo ${a.extension} ${a.llave} en ${a.valor}`, `Set ${a.extension} ${a.llave} to ${a.valor}`));
    if (accion === 'ver')
        break;
    // Lo de antes se guarda una sola vez, aunque esto se corra de nuevo.
    if (!GLib.file_test(guardado, GLib.FileTest.EXISTS)) {
        const todo = {prendidas: estaba(PRENDIDAS), apagadas: estaba(APAGADAS)};
        GLib.file_set_contents(guardado, `${JSON.stringify(todo, null, 2)}\n`);
    }
    const todo = JSON.parse(new TextDecoder().decode(GLib.file_get_contents(guardado)[1]));
    // Una sola vez: si lo vuelves a prender, se queda.
    todo.vidrio ??= {};
    const nuevos = AJUSTES.filter(a => !(a.nombre in todo.vidrio));
    nuevos.forEach(a => (todo.vidrio[a.nombre] = a.donde.get_user_value(a.llave)?.print(true) ?? null));
    if (!('gtk' in todo) && !esNuestro())
        todo.gtk = GTK.donde.get_user_value(GTK.llave)?.print(true) ?? null;
    GLib.file_set_contents(guardado, `${JSON.stringify(todo, null, 2)}\n`);
    nuevos.filter(a => a.valor !== null).forEach(a => pone(a, a.valor));
    shell.delay();
    poner(APAGADAS, apagadas.filter(u => u !== NUESTRA));
    poner(PRENDIDAS, lista);
    shell.apply();
    break;
}
case 'regresar': {
    if (!GLib.file_test(guardado, GLib.FileTest.EXISTS))
        break;
    const {prendidas, apagadas, vidrio = {}, gtk = null} = JSON.parse(new TextDecoder().decode(GLib.file_get_contents(guardado)[1]));
    shell.delay();
    regresar(PRENDIDAS, prendidas, DUPLICADAS);
    regresar(APAGADAS, apagadas, [NUESTRA]);
    shell.apply();
    for (const a of AJUSTES) {
        if (a.nombre in vidrio && (a.valor === null || dice(a) === a.valor))
            pone(a, vidrio[a.nombre]);
    }
    // Si después escogiste otro, se queda.
    if (esNuestro())
        pone(GTK, gtk);
    break;
}
default:
    printerr('uso: extensiones.js instalar|regresar|ver GUARDADO');
    System.exit(2);
}
Gio.Settings.sync();
