import Clutter from 'gi://Clutter';
import Cogl from 'gi://Cogl';
import GIRepository from 'gi://GIRepository';
import GObject from 'gi://GObject';
import Gio from 'gi://Gio';
import Mtk from 'gi://Mtk';
import Shell from 'gi://Shell';

// Hasta dónde llega la sombra por fuera de la ventana, en px lógicos.
const ALCANCE = 24;
// Las de libadwaita: [desenfoque, cuánto crece, opacidad].
const SOMBRAS = {
    foco: [[14, 5, .15], [5, 2, .10], [0, 1, .05]],
    fondo: [[10, 5, .08], [0, 1, .05]],
};

const cogl = () => global.stage.context.get_backend().get_cogl_context();
const entre01 = v => Math.min(1, Math.max(0, v));

function alfa(ancho, alto, datos) {
    return Cogl.Texture2D.new_from_data(cogl(), ancho, alto, Cogl.PixelFormat.A_8, ancho, datos);
}

// Unos cuantos pixeles de una superficie, en RGBA. Los lee la GPU y los codifica otro hilo: 3 ms
// sin parar la shell.
export async function leer(textura, x, y, ancho, alto) {
    // Con una zona vacía GNOME nunca contesta.
    if (x < 0 || y < 0 || ancho < 1 || alto < 1 || x + ancho > textura.get_width() || y + alto > textura.get_height())
        throw new RangeError(`${ancho}x${alto} en ${x},${y}`);
    const salida = Gio.MemoryOutputStream.new_resizable();
    const pixbuf = await Shell.Screenshot.composite_to_stream(
        textura, x, y, ancho, alto, 1, null, 0, 0, 1, salida);
    salida.close(null);
    return pixbuf.get_pixels();
}

// Renglones que hay que bajar para medir una esquina: la orilla de muchas ventanas es una línea a
// medio pintar.
export const HONDO = 2;

// El radio con el que la ventana ya viene recortada, por los pixeles transparentes que tiene ese
// renglón, que está a HONDO de su orilla.
export async function radioDe(textura, x, y, hasta) {
    const px = await leer(textura, x, y, hasta, 1);
    let n = 0;
    while (n < hasta && px[n * 4 + 3] < 250)
        n++;
    const d = HONDO + .5;
    return n + d + Math.sqrt(2 * n * d);
}

// Cuánto tapa una esquina de ese radio en el pixel i, j, contando desde su punta.
function cubre(radio, i, j) {
    return Math.round(255 * entre01(radio - Math.hypot(radio - i - .5, radio - j - .5) + .5));
}

// Una textura del tamaño de la superficie que nada más deja ver el rectángulo de la ventana, con
// sus esquinas redondas. En CPU son 1.5 ms a pantalla completa, y solo al cambiar de tamaño.
export function mascara(ancho, alto, marco, radio) {
    const x1 = Math.max(0, marco.x);
    const y1 = Math.max(0, marco.y);
    const x2 = Math.min(ancho, marco.x + marco.width);
    const y2 = Math.min(alto, marco.y + marco.height);
    const datos = new Uint8Array(ancho * alto);
    if (x1 === 0 && y1 === 0 && x2 === ancho && y2 === alto) {
        datos.fill(255);
    } else {
        for (let y = y1; y < y2; y++)
            datos.fill(255, y * ancho + x1, y * ancho + x2);
    }
    const n = Math.ceil(radio);
    for (let j = 0; j < n; j++) {
        for (let i = 0; i < n; i++) {
            const v = cubre(radio, i, j);
            if (v === 255)
                continue;
            for (const y of [marco.y + j, marco.y + marco.height - 1 - j]) {
                for (const x of [marco.x + i, marco.x + marco.width - 1 - i]) {
                    if (x >= 0 && y >= 0 && x < ancho && y < alto)
                        datos[y * ancho + x] = v;
                }
            }
        }
    }
    return alfa(ancho, alto, datos);
}

// Meta.ShapedTexture no acepta null desde JS, y una máscara que lo deje ver todo no es lo mismo que
// ninguna: con ella puesta, un buffer YUV aborta a mutter. Esta es su misma función (mutter/*.gir).
// Si no se pudo cargar no se enmascara nada.
export const quitarMascara = await (async () => {
    try {
        GIRepository.Repository.dup_default().prepend_search_path(
            Gio.File.new_for_uri(import.meta.url).get_parent().get_child('mutter').get_path());
        const {set_mask_texture: poner} = (await import('gi://NosbarMutter')).default;
        return textura => poner(textura, null);
    } catch (e) {
        console.warn(`nosbar: sin esquinas redondas: ${e}`);
        return null;
    }
})();

// Para las superficies que no admiten máscara: las que van adentro de otra (Firefox y Zen pintan
// ahí todo su contenido) y el video. Lo de en medio se pinta directo a la pantalla; nada más las
// franjas de arriba y de abajo, del alto del radio, pasan por una textura.
export const Esquinas = GObject.registerClass(class Esquinas extends Clutter.Effect {
    poner({x, y, width, height}, radio, escala) {
        const clave = [x, y, width, height, radio, escala].join();
        if (clave === this._clave)
            return;
        this._clave = clave;
        const n = Math.ceil(radio * escala);
        const alto = n / escala;
        const ancho = Math.round(width * escala);
        const caja = (arriba, abajo) => new Clutter.ActorBox({x1: x, y1: arriba, x2: x + width, y2: abajo});
        this._centro = caja(y + alto, y + height - alto);
        this._puntas = [[x, y], [x + width - alto, y], [x, y + height - alto], [x + width - alto, y + height - alto]];
        this._lado = alto;
        this._franjas = [y, y + height - alto].map((arriba, i) => {
            const forma = new Uint8Array(ancho * n).fill(255);
            for (let k = 0; k < n; k++) {
                const renglon = (i ? n - 1 - k : k) * ancho;
                for (let j = 0; j < n; j++)
                    forma[renglon + j] = forma[renglon + ancho - 1 - j] = cubre(radio * escala, j, k);
            }
            const textura = Cogl.Texture2D.new_with_size(cogl(), ancho, n);
            const tuberia = Cogl.Pipeline.new(cogl());
            tuberia.set_layer_texture(0, textura);
            tuberia.set_layer_texture(1, alfa(ancho, n, forma));
            tuberia.set_layer_combine(1, 'RGBA = MODULATE (PREVIOUS, TEXTURE[A])');
            const tela = Cogl.Offscreen.new_with_texture(textura);
            tela.orthographic(x, arriba, x + width, arriba + alto, -1, 1);
            return {tela, tuberia, caja: caja(arriba, arriba + alto)};
        });
        this.queue_repaint();
    }

    vfunc_paint(nodo, contexto) {
        const actor = this.get_actor();
        // Lo de siempre en un navegador: cambia la página y no las esquinas.
        const cambia = actor.is_in_clone_paint() ? null : contexto.get_redraw_clip();
        if (cambia && !this._toca(actor, cambia)) {
            nodo.add_child(Clutter.ActorNode.new(actor, -1));
            return;
        }
        const corte = Clutter.ClipNode.new();
        corte.add_rectangle(this._centro);
        corte.add_child(Clutter.ActorNode.new(actor, -1));
        nodo.add_child(corte);
        for (const {tela, tuberia, caja} of this._franjas) {
            const franja = Clutter.LayerNode.new_to_framebuffer(tela, tuberia);
            franja.add_child(Clutter.ActorNode.new(actor, -1));
            franja.add_texture_rectangle(caja, 0, 0, 1, 1);
            nodo.add_child(franja);
        }
    }

    _toca(actor, region) {
        const {origin, size} = actor.get_transformed_extents();
        const k = size.width / actor.width;
        const lado = Math.ceil(this._lado * k) + 1;
        return this._puntas.some(([x, y]) => region.contains_rectangle(new Mtk.Rectangle({
            x: Math.floor(origin.x + x * k), y: Math.floor(origin.y + y * k), width: lado, height: lado,
        })) !== Mtk.RegionOverlap.OUT);
    }
});

// La sombra en nueve pedazos, sin el de en medio: la dibujan ocho actores que se estiran, así que
// no cuesta nada redimensionar ni se pinta abajo de la ventana.
const hechas = new Map();

export function sombra(radio, escala, foco) {
    const clave = `${radio} ${escala} ${foco}`;
    if (!hechas.has(clave)) {
        // Al arrastrar el deslizador pasan muchas; con las últimas basta.
        if (hechas.size >= 8)
            hechas.delete(hechas.keys().next().value);
        hechas.set(clave, tejido(radio * escala, escala, foco));
    }
    return hechas.get(clave);
}

export function olvidarSombras() {
    hechas.clear();
}

function tejido(radio, escala, foco) {
    const afuera = Math.ceil(ALCANCE * escala);
    const esquina = afuera + Math.ceil(radio) + 1;
    const lado = esquina * 2 + 1;
    const datos = new Uint8Array(lado * lado);
    const medio = lado / 2;
    const mitad = medio - afuera;
    for (let y = 0; y < lado; y++) {
        for (let x = 0; x < lado; x++) {
            const dx = Math.abs(x + .5 - medio) - mitad + radio;
            const dy = Math.abs(y + .5 - medio) - mitad + radio;
            const d = Math.hypot(Math.max(dx, 0), Math.max(dy, 0)) + Math.min(Math.max(dx, dy), 0) - radio;
            let queda = 1;
            for (const [desenfoque, crece, opacidad] of SOMBRAS[foco ? 'foco' : 'fondo'])
                queda *= 1 - opacidad * cae(d - crece * escala, desenfoque * escala / 2);
            datos[y * lado + x] = Math.round(255 * (1 - queda) * entre01(d + .5));
        }
    }
    const textura = alfa(lado, lado, datos);
    const cortes = [[0, esquina], [esquina, 1], [esquina + 1, esquina]];
    const pedazos = [];
    for (let j = 0; j < 3; j++) {
        for (let i = 0; i < 3; i++) {
            if (i === 1 && j === 1)
                continue;
            const [x, width] = cortes[i];
            const [y, height] = cortes[j];
            pedazos.push({
                i, j,
                dibujo: Clutter.TextureContent.new_from_texture(textura, new Mtk.Rectangle({x, y, width, height})),
            });
        }
    }
    return {pedazos, afuera: afuera / escala, esquina: esquina / escala};
}

// Lo que queda de una orilla desenfocada con esa sigma a d pixeles de ella.
function cae(d, sigma) {
    if (sigma === 0)
        return entre01(.5 - d);
    const t = d / (sigma * Math.SQRT2);
    const k = 1 / (1 + .3275911 * Math.abs(t));
    const erfc = k * (.254829592 + k * (-.284496736 + k * (1.421413741 + k * (-1.453152027 + k * 1.061405429)))) *
        Math.exp(-t * t);
    return .5 * (t >= 0 ? erfc : 2 - erfc);
}
