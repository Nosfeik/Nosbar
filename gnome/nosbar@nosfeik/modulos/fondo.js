import Clutter from 'gi://Clutter';
import Cogl from 'gi://Cogl';
import GLib from 'gi://GLib';
import GObject from 'gi://GObject';
import Meta from 'gi://Meta';
import St from 'gi://St';

import {adjustAnimationTime} from 'resource:///org/gnome/shell/misc/animationUtils.js';
import {InjectionManager} from 'resource:///org/gnome/shell/extensions/extension.js';
import {BackgroundManager} from 'resource:///org/gnome/shell/ui/background.js';
import * as Main from 'resource:///org/gnome/shell/ui/main.js';

import {Imagenes} from '../imagen.js';

// Cómo entra un fondo nuevo, en lugar del fundido de GNOME. Cada BackgroundManager (escritorio,
// miniaturas del overview, cambio de espacio, bloqueo, Blur my Shell) cambia de actor en
// `_swapBackgroundActor`: ahí el que se va deja una foto suya en una textura y el nuevo se pinta
// con un shader que mezcla las dos. Son dos texturas por monitor aunque se interrumpa, porque la
// foto del que se va ya trae lo que se veía a medio camino. Al acabar no queda nada puesto.
//
// La vista previa de Ajustes hace lo mismo con el procesador: `views/entrance.rs` trae las
// mismas cuentas. Si cambias una, cambia la otra.

const suave = t => t < 0.5 ? 4 * t ** 3 : 1 - (2 - 2 * t) ** 3 / 2;
const seno = t => (1 - Math.cos(Math.PI * t)) / 2;

// `p` es el avance ya con su curva; `uv` va de 0 a 1 y `tam` son los pixeles lógicos del monitor.
// `avance` es qué tan adelante está el punto en la dirección: 0 por donde entra, 1 donde acaba.
const COMUN = `
uniform float p, semilla, radio;
uniform float tam_x, tam_y, dir_x, dir_y, centro_x, centro_y;
uniform float marco_x1, marco_y1, marco_x2, marco_y2;
#define tam vec2(tam_x, tam_y)
#define dir vec2(dir_x, dir_y)
#define centro vec2(centro_x, centro_y)

vec3 viejo(vec2 uv) { return texture2D(cogl_sampler0, uv).rgb; }
vec3 nuevo(vec2 uv) { return texture2D(cogl_sampler1, uv).rgb; }
float avance(vec2 uv) { return dot(uv - 0.5, dir) + 0.5; }
float pasa(float t, float orilla) { return smoothstep(0.0, 1.0, (p * (1.0 + orilla) - t) / orilla); }
float azar(vec2 c) {
    vec3 q = fract(vec3(c.xyx) * 0.1031 + semilla);
    q += dot(q, q.yzx + 33.33);
    return fract((q.x + q.y) * q.z);
}
`;

const RECORTE = `
float cubre(vec2 px) {
    if (radio < 0.5)
        return 1.0;
    vec2 esquina = vec2(marco_x1, marco_y1);
    vec2 mitad = (vec2(marco_x2, marco_y2) - esquina) * 0.5;
    vec2 q = abs(px - esquina - mitad) - mitad + radio;
    return clamp(0.5 - (length(max(q, 0.0)) + min(max(q.x, q.y), 0.0) - radio), 0.0, 1.0);
}
`;

const TIPOS = {
    fade: {curva: seno, luz: `
vec3 entra(vec2 uv) { return mix(viejo(uv), nuevo(uv), p); }`},

    wipe: {curva: suave, luz: `
vec3 entra(vec2 uv) { return mix(viejo(uv), nuevo(uv), pasa(avance(uv), 0.16)); }`},

    wave: {curva: suave, luz: `
vec3 entra(vec2 uv) {
    float a = avance(uv), b = dot(uv - 0.5, vec2(-dir.y, dir.x));
    a += 0.05 * sin(b * 8.0 + p * 6.0) + 0.012 * sin(b * 19.0 - p * 9.0);
    return mix(viejo(uv), nuevo(uv), pasa(mix(0.062, 0.938, a), 0.05));
}`},

    // El círculo empieza en la orilla del monitor más cercana al centro (que puede estar en otro)
    // y acaba en su esquina más lejana.
    circle: {curva: suave, luz: `
vec3 entra(vec2 uv) {
    float cerca = length(max(max(-centro, centro - tam), 0.0));
    float lejos = length(max(abs(centro), abs(centro - tam)));
    float t = (distance(uv * tam, centro) - cerca) / (lejos - cerca);
    return mix(viejo(uv), nuevo(uv), pasa(t, 0.09));
}`},

    // El nuevo empuja; el de antes se mueve más despacio y se queda en la sombra de su orilla.
    slide: {curva: suave, luz: `
vec3 entra(vec2 uv) {
    float a = avance(uv), largo = abs(dot(tam, dir));
    vec3 atras = viejo(uv - dir * p * 0.3);
    atras *= 1.0 - 0.45 * exp(-max(a - p, 0.0) * largo / 90.0) * min(1.0, (1.0 - p) * 8.0) * min(1.0, p * 8.0);
    return mix(atras, nuevo(uv + dir * (1.0 - p)), clamp(p * (largo + 1.0) - a * largo, 0.0, 1.0));
}`},

    blinds: {curva: suave, luz: `
vec3 entra(vec2 uv) {
    float a = clamp(avance(uv), 0.0, 0.9999) * 12.0;
    float q = clamp(p * 1.7 - 0.7 * floor(a) / 11.0, 0.0, 1.0);
    return mix(viejo(uv), nuevo(uv), smoothstep(0.0, 1.0, (q * 1.3 - fract(a)) / 0.3));
}`},

    // Los cuadros crecen al doble cada vez, así la rejilla no se mueve, y en lo más grueso cada
    // uno cambia cuando le toca.
    pixels: {curva: t => t, luz: `
vec3 cuadro(vec2 uv, float lado, bool es_nuevo) {
    if (lado < 1.5)
        return es_nuevo ? nuevo(uv) : viejo(uv);
    vec2 c = floor((uv * tam - centro) / lado) * lado + centro;
    vec3 s = vec3(0.0);
    for (int i = 0; i < 4; i++) {
        vec2 m = (c + lado * (vec2(mod(float(i), 2.0), floor(float(i) / 2.0)) * 0.5 + 0.25)) / tam;
        s += es_nuevo ? nuevo(m) : viejo(m);
    }
    return s * 0.25;
}
vec3 entra(vec2 uv) {
    float nivel = 6.0 * smoothstep(0.0, 0.42, p) * (1.0 - smoothstep(0.58, 1.0, p));
    float lado = exp2(floor(nivel));
    bool ya = p > 0.34 + 0.32 * azar(floor((uv * tam - centro) / 64.0));
    return mix(cuadro(uv, lado, ya), cuadro(uv, lado * 2.0, ya), fract(nivel));
}`},

    dissolve: {curva: seno, luz: `
float ruido(vec2 x) {
    vec2 i = floor(x), f = fract(x);
    f = f * f * (3.0 - 2.0 * f);
    return mix(mix(azar(i), azar(i + vec2(1.0, 0.0)), f.x),
               mix(azar(i + vec2(0.0, 1.0)), azar(i + vec2(1.0, 1.0)), f.x), f.y);
}
vec3 entra(vec2 uv) {
    vec2 x = uv * tam / tam.y * 2.6;
    float n = 0.55 * ruido(x) + 0.27 * ruido(x * 2.1 + 7.0) + 0.18 * ruido(x * 4.3 + 19.0);
    return mix(viejo(uv), nuevo(uv), pasa(clamp((n - 0.2) / 0.6, 0.0, 1.0), 0.3));
}`},

    // Hacia adelante: el de antes se acerca y se va, el nuevo llega desde el fondo (lo que le falta
    // en las orillas es su reflejo). Barridos los dos, según qué tan rápido van.
    zoom: {curva: suave, luz: `
vec2 lejos(vec2 uv, float escala) { return 1.0 - abs(1.0 - abs(0.5 + (uv - 0.5) / escala)); }
vec3 entra(vec2 uv) {
    float m = smoothstep(0.2, 0.75, p), barrido = 0.14 * p * (1.0 - p), al_azar = azar(uv * tam) - 0.5;
    vec3 a = vec3(0.0), b = vec3(0.0);
    for (int i = 0; i < 6; i++) {
        float e = 1.0 + barrido * ((float(i) + al_azar) / 2.5 - 1.0);
        a += viejo(lejos(uv, (1.0 + 0.5 * p) * e));
        b += nuevo(lejos(uv, (0.75 + 0.25 * p) * e));
    }
    return mix(a, b, m) / 6.0;
}`},
};

// Con qué colores viene la imagen, como lo pide Clutter.
function colores(cicp) {
    if (!cicp)
        return null;
    try {
        return Clutter.ColorStateParams.new_from_cicp(global.stage.context, new Clutter.Cicp({
            primaries: cicp.color_primaries,
            transfer: cicp.transfer_characteristics,
            matrix_coefficients: cicp.matrix_coefficients,
            video_full_range_flag: cicp.video_full_range_flag,
        }));
    } catch (e) {
        console.error(`nosbar: los colores del fondo: ${e}`);
        return null;
    }
}

const LADOS = {right: [1, 0], left: [-1, 0], down: [0, 1], up: [0, -1]};
const uno = lista => lista[Math.floor(Math.random() * lista.length)];

// Lo que va igual en todos los pintados: se arma la primera vez.
const caja = new Clutter.ActorBox();
const tinta = new Cogl.Color();
const recetas = new Map();

function cogl() {
    return global.stage.context.get_backend().get_cogl_context();
}

function receta(tipo) {
    if (!recetas.has(tipo)) {
        const linea = Cogl.Pipeline.new(cogl());
        const trozo = Cogl.Snippet.new(Cogl.SnippetHook.FRAGMENT, COMUN + RECORTE + TIPOS[tipo].luz, null);
        trozo.set_replace(`
vec2 uv = cogl_tex_coord_in[0].xy;
cogl_color_out = vec4(entra(uv), 1.0) * (cubre(uv * tam) * cogl_color_in.a);`);
        linea.add_snippet(trozo);
        for (const capa of [0, 1]) {
            linea.set_layer_null_texture(capa);
            linea.set_layer_filters(capa, Cogl.PipelineFilter.LINEAR, Cogl.PipelineFilter.LINEAR);
            linea.set_layer_wrap_mode(capa, Cogl.PipelineWrapMode.CLAMP_TO_EDGE);
        }
        recetas.set(tipo, linea);
    }
    return recetas.get(tipo).copy();
}

// Lo que detiene la pantalla un rato (volver a vestir a toda la shell con el acento del fondo
// nuevo) espera a que acabe de entrar. De cada quien nada más cuenta lo último.
const cambios = new Set(), pendientes = new Map();

export function despues(quien, haz) {
    pendientes.delete(quien);
    if (cambios.size && !Main.layoutManager.screenTransition.visible)
        pendientes.set(quien, haz);
    else
        haz();
}

// Una textura del tamaño real del monitor. Así lo que se ve es pixel por pixel lo que pinta GNOME
// y al quitarla no brinca (un OffscreenEffect redondea la escala hacia arriba).
class Foto {
    constructor(actor, monitor) {
        const escala = Math.max(1, ...actor.peek_stage_views().map(v => v.get_scale()));
        this.textura = Cogl.Texture2D.new_with_size(cogl(),
            Math.round(monitor.width * escala), Math.round(monitor.height * escala));
        this.textura.allocate();
        this._lienzo = Cogl.Offscreen.new_with_texture(this.textura);
        this._lienzo.allocate();
        this._lienzo.orthographic(0, 0, actor.width, actor.height, -1, 1);
        this._usos = 1;
    }

    tener() {
        this._usos++;
        return this;
    }

    // Son 16 MB o más: no se quedan esperando al recolector.
    soltar() {
        if (--this._usos)
            return;
        this._lienzo.run_dispose();
        this.textura.run_dispose();
    }

    // El nodo que pinta a `que` aquí en vez de en la pantalla.
    tomar(que) {
        const capa = Clutter.LayerNode.new_to_framebuffer(this._lienzo, Cogl.Pipeline.new(cogl()));
        capa.add_child(que);
        return capa;
    }
}

// Lo más que avanza de un cuadro al otro, en ms.
const TIRON = 34;

// Un cambio de fondo: el mismo avance para todos los actores que lo enseñan.
class Cambio {
    constructor({tipo, ms, lado, desde}, alAcabar) {
        this.tipo = tipo;
        this.dir = LADOS[lado];
        this.desde = desde;
        this.semilla = Math.random();
        this.avance = 0;
        this.empezo = false;
        this.telones = new Set();
        this._fotos = [];
        this._ms = ms;
        this._va = 0;
        this._alAcabar = alAcabar;
        // Si nadie lo pinta (pantalla apagada, todo tapado) no hay nada que esperar.
        this._reloj = GLib.timeout_add(GLib.PRIORITY_DEFAULT_IDLE, 400, () => {
            this._reloj = 0;
            this.acabar();
            return GLib.SOURCE_REMOVE;
        });
    }

    // El primer cuadro ya salió, con todo lo que cuesta una vez (subir la imagen, el shader): de
    // aquí en adelante corre el tiempo.
    pintado() {
        if (this._pintado)
            return;
        this._pintado = true;
        GLib.source_remove(this._reloj);
        this._reloj = GLib.idle_add(GLib.PRIORITY_DEFAULT, () => {
            this._reloj = 0;
            this._empezar();
            return GLib.SOURCE_REMOVE;
        });
    }

    _empezar() {
        for (const t of this.telones)
            t.soltarViejo();
        const {screenTransition: pantalla} = Main.layoutManager;
        // Cambió el tema: GNOME tapa todo con una foto y la desvanece. Se espera a que empiece.
        if (pantalla.visible && pantalla.opacity === 255) {
            pantalla.connectObject('notify::opacity', () => {
                pantalla.disconnectObject(this);
                this._empezar();
            }, 'hide', () => {
                pantalla.disconnectObject(this);
                this._empezar();
            }, this);
            return;
        }
        this.empezo = true;
        this._dura = adjustAnimationTime(this._ms);
        this._linea = new Clutter.Timeline({actor: global.stage, duration: 1000, repeat_count: -1});
        this._linea.connect('new-frame', () => this._sigue(this._linea.get_delta()));
        this._linea.start();
    }

    // Si algo detuvo la pantalla (GNOME se viste con el acento nuevo), sigue desde donde iba en vez
    // de brincarse ese rato.
    _sigue(delta) {
        this._va += Math.min(delta, TIRON);
        if (this._va >= this._dura) {
            this.acabar();
            return;
        }
        this.avance = TIPOS[this.tipo].curva(this._va / this._dura);
        for (const t of this.telones)
            t.queue_repaint();
    }

    // Lo que enseña `telon`, en su foto. Es una para todos los que enseñan `que` en ese monitor:
    // en el overview hay uno por espacio.
    foto(que, telon, nodo, pintar) {
        const lugar = telon.monitor;
        let ya = this._fotos.find(f => f.que === que && f.lugar === lugar);
        if (!ya) {
            ya = {que, lugar, foto: new Foto(telon.actor, Main.layoutManager.monitors[lugar])};
            this._fotos.push(ya);
            nodo.add_child(ya.foto.tomar(pintar()));
        }
        return ya.foto.tener();
    }

    sale(telon) {
        this.telones.delete(telon);
        if (!this.telones.size)
            this.acabar();
    }

    acabar() {
        if (this._acabado)
            return;
        this._acabado = true;
        if (this._reloj)
            GLib.source_remove(this._reloj);
        Main.layoutManager.screenTransition.disconnectObject(this);
        this._linea?.stop();
        for (const t of [...this.telones])
            t.quitar();
        for (const {foto} of this._fotos)
            foto.soltar();
        this._alAcabar(this);
    }
}

// Lo que se le pone a un fondo. Mientras entra pinta la mezcla; cuando ya se va, pinta lo último
// que enseñó en su foto y nada en la pantalla.
const Telon = GObject.registerClass(class NosbarTelon extends Clutter.Effect {
    _init(manager) {
        super._init();
        this.monitor = manager._monitorIndex;
        this._monitor = Main.layoutManager.monitors[this.monitor];
        this.foto = null;
    }

    poner(actor) {
        if (this.actor)
            this._sacar();
        actor.add_effect(this);
        this._tomarEsquinas(actor.content);
    }

    _sacar() {
        this._soltarEsquinas(this.actor.content);
        this.actor.remove_effect(this);
    }

    // `antes` es el telón del que se va, o quien tenga ya su foto.
    entrar(cambio, antes, centro) {
        this.cambio = cambio;
        this.antes = antes;
        this.centro = centro;
        cambio.telones.add(this);
        this._linea = receta(cambio.tipo);
        const {width, height} = this._monitor;
        this._punto('tam', [width, height]);
        this._punto('dir', cambio.dir);
        this._punto('centro', centro);
        this._numero('semilla', cambio.semilla);
    }

    // Llega otro fondo con `cambio`: esto pasa a ser lo de abajo.
    salir(cambio) {
        this._sale = cambio;
        this.cambio?.sale(this);
        this._radio = 0;
        this.queue_repaint();
    }

    quitar() {
        if (this.actor)
            this._sacar();
        this.fin();
    }

    // El de abajo ya dejó su foto. Si no la ha dejado, es que esto no se ha visto (el escritorio
    // con el overview abierto).
    soltarViejo() {
        if (this.antes?.foto)
            this.antes.fin?.();
    }

    // Ya no va a pintar nada.
    fin() {
        this.cambio?.telones.delete(this);
        const {antes, _mia: mia} = this;
        this.antes = this._mia = null;
        if (this._sale)
            this.actor?.destroy();
        antes?.fin?.();
        antes?.foto?.soltar();
        mia?.soltar();
    }

    vfunc_paint_node(nodo, _contexto, _banderas) {
        const {actor} = this;
        if (this._sale) {
            // A medias, todos van igual; pero cada quien tiene el centro de su círculo.
            const que = !this.cambio ? this._que() : this.cambio.tipo === 'circle' ? this : this.cambio;
            this.foto ??= this._sale.foto(que, this, nodo,
                () => this.cambio ? this._mezcla(255) : new Clutter.ActorNode(actor, 255));
            return;
        }
        if (!this.antes.foto) {
            nodo.add_child(new Clutter.ActorNode(actor, -1));
            return;
        }
        if (!this._mia) {
            this._mia = this.cambio.foto(this._que(), this, nodo, () => new Clutter.ActorNode(actor, 255));
            this._linea.set_layer_texture(0, this.antes.foto.textura);
            this._linea.set_layer_texture(1, this._mia.textura);
        }
        nodo.add_child(this._mezcla(actor.get_paint_opacity()));
        this.cambio.pintado();
    }

    _que() {
        const {content: contenido} = this.actor;
        return contenido.vignette ? contenido : contenido.background;
    }

    _mezcla(opacidad) {
        const {width, height} = this.actor;
        // El recorte va en pixeles del monitor; la orilla, de un pixel de la pantalla.
        this._numero('p', this.cambio.avance);
        this._numero('radio', this._radio);
        const marco = this._marco ?? [0, 0, this._monitor.width, this._monitor.height];
        ['x1', 'y1', 'x2', 'y2'].forEach((c, i) => this._numero(`marco_${c}`, marco[i]));
        const o = opacidad / 255;
        tinta.init_from_4f(o, o, o, o);
        this._linea.set_color(tinta);
        const nodo = new Clutter.PipelineNode(this._linea);
        caja.init(0, 0, width, height);
        nodo.add_rectangle(caja);
        return nodo;
    }

    // Sueltos: los arreglos de `set_uniform_float` no llegan desde JS.
    _numero(nombre, v) {
        this._linea.set_uniform_1f(this._linea.get_uniform_location(nombre), v);
    }

    _punto(nombre, [x, y]) {
        this._numero(`${nombre}_x`, x);
        this._numero(`${nombre}_y`, y);
    }

    // Las miniaturas del overview redondean su fondo. La foto tiene que salir entera (hay
    // transiciones que la mueven), así que mientras tanto las esquinas las recorta el shader.
    _tomarEsquinas(contenido) {
        this._radio = contenido.rounded_clip_radius;
        contenido.rounded_clip_radius = 0;
        Object.defineProperty(contenido, 'rounded_clip_radius', {
            configurable: true,
            get: () => this._radio,
            set: r => {
                this._radio = r;
                this.queue_repaint();
            },
        });
        contenido.set_rounded_clip_bounds = r => {
            const {x, y} = r.origin, {width, height} = r.size;
            this._limites = r;
            this._marco = [x, y, x + width, y + height];
            this.queue_repaint();
        };
    }

    _soltarEsquinas(contenido) {
        delete contenido.rounded_clip_radius;
        delete contenido.set_rounded_clip_bounds;
        if (this._limites)
            contenido.set_rounded_clip_bounds(this._limites);
        contenido.rounded_clip_radius = this._radio;
    }
});

export default class Fondo {
    constructor(ext) {
        this._ext = ext;
        this._gusto = {tipo: 'fade', ms: 900, lado: 'right', desde: 'pointer'};
        // Actor → su telón.
        this._telones = new Map();
        this._texturas = new WeakMap();
        this._imagenes = new Imagenes();

        this._parches = new InjectionManager();
        const este = this;
        const {prototype} = BackgroundManager;
        this._parches.overrideMethod(prototype, '_swapBackgroundActor', () => function () {
            este._cambiar(this);
        });
        this._parches.overrideMethod(prototype, '_updateBackgroundActor', original => function () {
            original.call(this);
            // Donde GNOME pone el nuevo encima, se vería su color liso mientras carga la imagen.
            if (this._newBackgroundActor)
                this._newBackgroundActor.opacity = 0;
        });
        this._parches.overrideMethod(prototype, '_createBackgroundActor', original => function () {
            const actor = original.call(this);
            este._cargarAparte(actor);
            if (!this.backgroundActor)
                este._unirse(this, actor);
            return actor;
        });
        this._parches.overrideMethod(Meta.Background.prototype, 'set_texture', original => function (textura, ...mas) {
            este._texturas.set(this, textura);
            return original.call(this, textura, ...mas);
        });
        const [primero] = Main.layoutManager._bgManagers;
        if (primero)
            this._cargarAparte(primero.backgroundActor);
        ext.puente.atender('fondo.entrada', gusto => (this._gusto = gusto));
    }

    destroy() {
        this._ext.puente.dejar('fondo.entrada');
        this._parches.clear();
        for (const c of [...cambios])
            c.acabar();
        this._ext = null;
    }

    // GNOME no exporta la clase de sus fondos: se toma del primero que haya.
    _cargarAparte(actor) {
        if (this._aparte)
            return;
        this._aparte = true;
        const este = this;
        const Background = Object.getPrototypeOf(actor.content.background);
        this._parches.overrideMethod(Background, '_loadImage', original => async function (archivo) {
            // Lo tiraron mientras preguntaba qué tipo de archivo es.
            if (!this._fileWatches)
                return;
            this._watchFile(archivo);
            try {
                const {textura, cicp} = await este._imagenes.cargar(archivo, this._cancellable);
                this.set_texture(textura, this._style, colores(cicp));
                this._setLoaded();
            } catch (e) {
                // La que no se pueda así, que la intente GNOME (y que avise él).
                if (this._cancellable.is_cancelled())
                    this._setLoaded();
                else
                    await original.call(this, archivo);
            }
        });
    }

    // El actor nuevo ya cargó su imagen.
    _cambiar(manager) {
        const viejo = manager.backgroundActor, nuevo = manager._newBackgroundActor;
        manager.backgroundActor = nuevo;
        manager._newBackgroundActor = null;
        nuevo.opacity = 255;
        manager._container.set_child_above_sibling(nuevo, viejo);

        const telon = this._telones.get(viejo);
        const entra = !this._igual(viejo, nuevo) && this._hay(manager);
        if (!entra) {
            // La misma imagen (cambió otra cosa, o el tema): si iba a medias, sigue.
            if (telon && this._igual(viejo, nuevo))
                this._poner(nuevo, telon);
            manager.emit('changed');
            viejo.destroy();
            if (!cambios.size)
                this._imagenes.limpiar();
            return;
        }

        const centro = this._centro(viejo, manager), cambio = this._cambio();
        let antes;
        if (telon && !telon.cambio.empezo) {
            // Todavía no avanza: lo que está en pantalla es lo de antes.
            antes = telon.antes;
            telon.antes = null;
        } else if (telon) {
            antes = telon;
            this._telones.delete(viejo);
            telon.salir(cambio);
        } else {
            antes = new Telon(manager);
            antes.poner(viejo);
            antes.salir(cambio);
        }
        const mio = new Telon(manager);
        mio.entrar(cambio, antes, centro);
        this._poner(nuevo, mio);
        manager.emit('changed');
        if (antes.actor !== viejo)
            viejo.destroy();
    }

    // Un manager que se crea a medio cambio (se abrió el overview, se cambió de espacio) enseña lo
    // mismo que el escritorio.
    _unirse(manager, actor) {
        const {background} = actor.content;
        for (const [otro, telon] of this._telones) {
            if (telon.cambio.empezo && telon.antes.foto && otro.content.background === background &&
                telon.monitor === manager._monitorIndex) {
                const mio = new Telon(manager);
                mio.entrar(telon.cambio, {foto: telon.antes.foto.tener()}, telon.centro);
                this._poner(actor, mio);
                return;
            }
        }
    }

    _poner(actor, telon) {
        this._telones.delete(telon.actor);
        telon.poner(actor);
        this._telones.set(actor, telon);
        actor.connect('destroy', () => {
            if (this._telones.get(actor) !== telon)
                return;
            this._telones.delete(actor);
            telon.cambio.sale(telon);
            telon.fin();
        });
    }

    // Todos los que cambian juntos llevan el mismo.
    _cambio() {
        for (const c of cambios) {
            if (!c.empezo)
                return c;
        }
        const {tipo, ms, lado, desde} = this._gusto;
        const azar = tipo === 'random';
        this._ultimo = azar ? uno(Object.keys(TIPOS).filter(t => t !== this._ultimo)) : tipo;
        const c = new Cambio({
            tipo: this._ultimo, ms, desde,
            lado: azar ? uno(Object.keys(LADOS)) : lado,
        }, () => {
            cambios.delete(c);
            for (const [actor, telon] of this._telones) {
                if (telon.cambio === c)
                    this._telones.delete(actor);
            }
            if (cambios.size)
                return;
            const hacer = [...pendientes.values()];
            pendientes.clear();
            hacer.forEach(haz => haz());
            this._imagenes.limpiar();
        });
        cambios.add(c);
        return c;
    }

    _hay(manager) {
        const {tipo} = this._gusto, monitor = this._monitor(manager);
        if (!monitor || !(tipo in TIPOS || tipo === 'random') || !St.Settings.get().enable_animations)
            return false;
        // Con algo en pantalla completa no se ve, y le quitaría cuadros.
        return !monitor.inFullscreen || Main.overview.visible || Main.sessionMode.isLocked;
    }

    _monitor(manager) {
        return Main.layoutManager.monitors[manager._monitorIndex];
    }

    // De dónde sale el círculo, en pixeles del monitor (en otro monitor, queda afuera).
    _centro(actor, manager) {
        const {width, height} = this._monitor(manager);
        if (this._gusto.desde === 'pointer' && actor.width) {
            const [x, y] = global.get_pointer();
            const [bien, ax, ay] = actor.transform_stage_point(x, y);
            if (bien)
                return [ax / actor.width * width, ay / actor.height * height];
        }
        return [width / 2, height / 2];
    }

    _igual(uno, otro) {
        const [a, b] = [uno, otro].map(actor => actor.content.background);
        const [ta, tb] = [a, b].map(f => this._texturas.get(f));
        if (a._style !== b._style)
            return false;
        return ta && tb ? ta === tb : !!a._file && !!b._file && a._file.equal(b._file);
    }
}
