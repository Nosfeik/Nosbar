import Cogl from 'gi://Cogl';
import Gio from 'gi://Gio';
import GLib from 'gi://GLib';
import Gly from 'gi://Gly?version=2';
import System from 'system';

// Carga una imagen sin detener la pantalla. GNOME la decodifica en el hilo que pinta: de 60 ms a
// casi medio segundo congelado, según el tamaño. Aquí Glycin lo hace aparte y a la textura entra
// por pedazos, entre un cuadro y otro.

// Los formatos que se llaman igual en los dos lados, y cómo se llaman en Cogl. A los demás los
// pasa Glycin a uno de estos.
const FORMATOS = {
    B8G8R8A8_PREMULTIPLIED: 'BGRA_8888_PRE',
    R8G8B8A8_PREMULTIPLIED: 'RGBA_8888_PRE',
    B8G8R8A8: 'BGRA_8888',
    R8G8B8A8: 'RGBA_8888',
    R8G8B8: 'RGB_888',
    B8G8R8: 'BGR_888',
    R16G16B16A16_PREMULTIPLIED: 'RGBA_16161616_PRE',
    R16G16B16A16: 'RGBA_16161616',
    R16G16B16A16_FLOAT: 'RGBA_FP_16161616',
    R32G32B32A32_FLOAT_PREMULTIPLIED: 'RGBA_FP_32323232_PRE',
    R32G32B32A32_FLOAT: 'RGBA_FP_32323232',
};
const ACEPTA = Object.keys(FORMATOS).reduce((s, n) => s | Gly.MemoryFormatSelection[n], 0);
const COGL = new Map(Object.entries(FORMATOS).map(([gly, cogl]) => [Gly.MemoryFormat[gly], Cogl.PixelFormat[cogl]]));

// Cada pedazo tarda cerca de un milisegundo.
const PEDAZO = 2 ** 21;
// La de ahora y la anterior, o la clara y la oscura: ir y venir no vuelve a leerla.
const GUARDA = 2;
// Una imagen de 4K son 33 MB de video, y el recolector no lo sabe: sin avisarle se juntan cientos.
const BASURA = 96 * 2 ** 20;

const luego = () => new Promise(sigue => GLib.idle_add(GLib.PRIORITY_DEFAULT_IDLE, () => {
    sigue();
    return GLib.SOURCE_REMOVE;
}));
const espera = (objeto, metodo, cancelable) => new Promise((bien, mal) => {
    objeto[`${metodo}_async`](cancelable, (_o, res) => {
        try {
            bien(objeto[`${metodo}_finish`](res));
        } catch (e) {
            mal(e);
        }
    });
});

export class Imagenes {
    constructor() {
        this._guardadas = new Map();
        this._basura = 0;
    }

    // Suelta las que ya no se usan, si son bastantes. Tarda unos 15 ms: cuando nada se mueva.
    limpiar() {
        if (this._basura < BASURA)
            return;
        this._basura = 0;
        System.gc();
    }

    // La textura, y con qué colores viene (`Gly.Cicp`, o null).
    async cargar(archivo, cancelable) {
        const info = await archivo.query_info_async(
            'standard::size,time::modified,time::modified-usec', Gio.FileQueryInfoFlags.NONE, GLib.PRIORITY_DEFAULT, cancelable);
        const llave = [archivo.get_uri(), info.get_size(), info.get_modification_date_time()?.to_unix_usec()].join(' ');
        const imagen = this._guardadas.get(llave) ?? await this._leer(archivo, cancelable);
        this._guardadas.delete(llave);
        this._guardadas.set(llave, imagen);
        for (const [vieja, {textura}] of [...this._guardadas].slice(0, -GUARDA)) {
            this._guardadas.delete(vieja);
            this._basura += textura.get_width() * textura.get_height() * 4;
        }
        return imagen;
    }

    async _leer(archivo, cancelable) {
        const lector = Gly.Loader.new(archivo);
        lector.set_accepted_memory_formats(ACEPTA);
        const cuadro = await espera(await espera(lector, 'load', cancelable), 'next_frame', cancelable);
        const ancho = cuadro.get_width(), alto = cuadro.get_height(), renglon = cuadro.get_stride();
        const formato = cuadro.get_memory_format(), bytes = cuadro.get_buf_bytes();

        const textura = Cogl.Texture2D.new_with_size(
            global.stage.context.get_backend().get_cogl_context(), ancho, alto);
        textura.set_components(Gly.memory_format_has_alpha(formato) ? Cogl.TextureComponents.RGBA : Cogl.TextureComponents.RGB);
        textura.allocate();
        const paso = Math.max(1, Math.floor(PEDAZO / renglon));
        for (let y = 0; y < alto; y += paso) {
            await luego();
            cancelable?.set_error_if_cancelled();
            const n = Math.min(paso, alto - y);
            const largo = Math.min(n * renglon, bytes.get_size() - y * renglon);
            const datos = GLib.Bytes.new_from_bytes(bytes, y * renglon, largo).toArray();
            if (!textura.set_region(0, 0, 0, y, ancho, n, ancho, n, COGL.get(formato), renglon, datos))
                throw new Error('no cupo en la textura');
        }
        return {textura, cicp: cuadro.get_color_cicp()};
    }
}
