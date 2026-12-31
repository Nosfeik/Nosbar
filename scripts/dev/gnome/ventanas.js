// Ventanas de mentiras para las pruebas del mosaico: gjs -m ventanas.js, con una orden por línea en
// stdin. abre NOMBRE [ancho=] [alto=] [min=ANCHOxALTO] [fija=1] [de=OTRA] [titulo=] [tarda=ms],
// cierra NOMBRE.
import Gdk from 'gi://Gdk?version=4.0';
import Gio from 'gi://Gio';
import GioUnix from 'gi://GioUnix';
import GLib from 'gi://GLib';
import Gtk from 'gi://Gtk?version=4.0';

Gio._promisify(Gio.DataInputStream.prototype, 'read_line_async', 'read_line_finish_utf8');
Gtk.init();
const ventanas = new Map();
const estilo = new Gtk.CssProvider();
estilo.load_from_string(Array.from({length: 12}, (_, i) =>
    `.c${i} { background: linear-gradient(135deg, hsl(${i * 47}, 60%, 78%), hsl(${i * 47 + 40}, 60%, 60%)); color: #222; font-size: 40px; }`).join('\n'));
Gtk.StyleContext.add_provider_for_display(Gdk.Display.get_default(), estilo, Gtk.STYLE_PROVIDER_PRIORITY_APPLICATION);
let cuantas = 0;

const ordenes = {
    abre(nombre, d) {
        const [w, h] = (d.min ?? '100x80').split('x').map(Number);
        const texto = new Gtk.Label({label: nombre, width_request: w, height_request: h, css_classes: [`c${cuantas++ % 12}`]});
        const win = new Gtk.Window({
            title: d.titulo ?? nombre, child: texto, default_width: +(d.ancho ?? 700), default_height: +(d.alto ?? 500),
            resizable: !d.fija, transient_for: ventanas.get(d.de) ?? null, modal: !!d.modal, destroy_with_parent: true,
        });
        ventanas.set(nombre, win);
        win.connect('close-request', () => ventanas.delete(nombre) && false);
        // Una app lenta: tarda en pintar cada tamaño nuevo.
        if (d.tarda) {
            const reloj = new Gtk.DrawingArea({hexpand: true, vexpand: true});
            reloj.set_draw_func(() => GLib.usleep(d.tarda * 1000));
            win.set_child(reloj);
        }
        win.present();
    },
    cierra(nombre) {
        ventanas.get(nombre)?.close();
    },
};

const entrada = new Gio.DataInputStream({base_stream: GioUnix.InputStream.new(0, false)});
const lazo = new GLib.MainLoop(null, false);
(async () => {
    for (;;) {
        const [linea] = await entrada.read_line_async(0, null);
        if (linea === null)
            break;
        const [orden, nombre, ...resto] = linea.split(' ');
        ordenes[orden]?.(nombre, Object.fromEntries(resto.map(r => r.split('='))));
    }
    lazo.quit();
})();
lazo.run();
