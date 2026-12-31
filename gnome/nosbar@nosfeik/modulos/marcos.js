import Clutter from 'gi://Clutter';
import Cogl from 'gi://Cogl';
import Gio from 'gi://Gio';
import GLib from 'gi://GLib';
import Meta from 'gi://Meta';

import {Esquinas, HONDO, leer, mascara, olvidarSombras, quitarMascara, radioDe, sombra} from '../pixeles.js';
import {PROPIOS, SIN_BARRA, Titulo} from './titulos.js';

const TIPOS = [
    Meta.WindowType.NORMAL,
    Meta.WindowType.DIALOG,
    Meta.WindowType.MODAL_DIALOG,
    Meta.WindowType.UTILITY,
];
// Más de esto arriba de la superficie es una barra de título; menos, la sombra o la orilla.
const BARRA_MIN = 20;
const RADIO_MAX = 24;
// Una ventana más chica no se ve (hay apps que abren una de 1x1): ni se mide ni se viste.
const MINIMA = 2 * HONDO + 1;
// Lo que se le espera a kitty para volver a medirse, en ms, y cuántas veces más se le pide.
const CONTESTA = 500;
const INTENTOS = 3;
// La barra que Qt dibuja adentro de su ventana, con su línea de arriba.
const BARRA_QT = 38;

const NEGRO = new Cogl.Color({red: 0, green: 0, blue: 0, alpha: 255});

Gio._promisify(Gio.File.prototype, 'load_contents_async');

// Todas las ventanas con las mismas esquinas, la misma sombra y la misma barra. La que ya se
// recorta sola (GTK con el CSS que escribe nosbar) se queda como está; a las demás se les pone una
// máscara en su propia textura, sin efectos de Clutter ni pintarlas aparte: por eso también salen
// redondas en el resumen, en Alt+Tab y en las capturas. En pantalla completa no se les toca nada.
export default class Marcos {
    constructor(ext) {
        this._ext = ext;
        this.preferencias = new Gio.Settings({schema_id: 'org.gnome.desktop.wm.preferences'});
        this._marcos = new Map();
        this._sucios = new Set();
        this._vigilados = new Set();
        global.display.connectObject('window-created', (_d, win) => this._llega(win), this);
        ext.aspecto.connectObject('cambio', () => this._todos(), this);
        for (const actor of global.get_window_actors())
            this._llega(actor.meta_window);
    }

    destroy() {
        this._ext.aspecto.disconnectObject(this);
        global.display.disconnectObject(this);
        if (this._luego)
            global.compositor.get_laters().remove(this._luego);
        // El último que se va también suelta el `before-paint`.
        for (const m of [...this._marcos.values()])
            m.destroy();
        // Las que no llegaron a tener marco.
        for (const actor of global.get_window_actors())
            actor.disconnectObject(this);
        olvidarSombras();
        this._ext = this.preferencias = null;
    }

    get aspecto() {
        return this._ext.aspecto;
    }

    _llega(win) {
        const actor = win.get_compositor_private();
        if (!actor || win.is_override_redirect())
            return;
        const empieza = () => {
            if (!this._ext || !TIPOS.includes(win.get_window_type()) || this._ext.ventanas.esMia(win))
                return;
            this._marcos.set(actor, new Marco(this, actor));
        };
        if (actor.get_texture()?.get_texture())
            empieza();
        else
            actor.connectObject('first-frame', empieza, this);
        actor.connectObject('destroy', () => this._marcos.get(actor)?.destroy(), this);
    }

    _todos() {
        for (const m of this._marcos.values())
            this.ensuciar(m);
    }

    // El commit avisa del tamaño nuevo antes de que mutter acomode la ventana: se arregla junto,
    // justo antes de pintar.
    ensuciar(marco) {
        this._sucios.add(marco);
        this._luego ||= global.compositor.get_laters().add(Meta.LaterType.BEFORE_REDRAW, () => {
            this._luego = 0;
            const sucios = [...this._sucios];
            this._sucios.clear();
            for (const m of sucios)
                m.actualizar();
            return false;
        });
    }

    // Un commit sin daño no avisa, y se pintaría cuando algo más redibuje esa parte.
    vigilar(marco, si) {
        if (si)
            this._vigilados.add(marco);
        else
            this._vigilados.delete(marco);
        if (this._vigilados.size && !this._antes) {
            this._antes = global.stage.connect('before-paint', () => {
                for (const m of this._vigilados)
                    m.revisar();
            });
        } else if (!this._vigilados.size && this._antes) {
            global.stage.disconnect(this._antes);
            this._antes = 0;
        }
    }

    quitar(marco) {
        this._sucios.delete(marco);
        this.vigilar(marco, false);
        marco.actor.disconnectObject(this);
        this._marcos.delete(marco.actor);
    }
}

class Marco {
    constructor(marcos, actor) {
        this._marcos = marcos;
        this.preferencias = marcos.preferencias;
        this.actor = actor;
        this.win = actor.meta_window;
        // El radio con el que la app se recorta sola, según si está maximizada.
        this._propio = new Map();
        this._opaca = false;
        this._escondidas = new Set();
        this._recortadas = new Map();
        // Con quién se conecta cada papel a una superficie: una puede pasar de uno a otro, y soltar el
        // de antes no debe llevarse el aviso de que se murió del nuevo.
        this._papeles = {esconder: {}, enmascarar: {}, recortar: {}};
        const mal = () => this.cambio();
        this.win.connectObject(
            'size-changed', mal,
            'notify::fullscreen', mal,
            'notify::maximized-horizontally', mal,
            'notify::maximized-vertically', mal,
            'notify::appears-focused', mal,
            this);
        this._stex = actor.get_texture();
        this._stex.connectObject('size-changed', () => {
            // mutter tira la máscara al cambiar el tamaño; en X11 además rehace la suya al pintar.
            this._puesta = null;
            this._repite = this.win.get_client_type() === Meta.WindowClientType.X11;
            mal();
        }, this);
        actor.connectObject(
            'destroy', () => this.destroy(),
            'notify::opacity', () => this._respaldo?.set({visible: actor.opacity === 255}),
            this);
        mal();
    }

    destroy() {
        if (!this._marcos)
            return;
        this._marcos.quitar(this);
        this._marcos = null;
        this.win.disconnectObject(this);
        this._stex.disconnectObject(this);
        this.actor.disconnectObject(this);
        this._caja?.disconnectObject(this);
        if (this._otra)
            GLib.source_remove(this._otra);
        this._titulo?.destroy();
        this._sombrear(null);
        this._respaldar(null);
        if (!this.actor.is_destroyed()) {
            if (this._oye)
                this.actor.disconnect(this._oye);
            this._enmascarar(null);
            this._recortar([]);
            for (const s of this._escondidas)
                this._muestra(s);
        }
        this._escondidas.clear();
    }

    cambio() {
        this._marcos.ensuciar(this);
    }

    actualizar() {
        const {win, actor} = this;
        const textura = this._stex.get_texture();
        if (!this._marcos || !textura || actor.is_destroyed())
            return;
        const {radio, titulos} = this._marcos.aspecto;
        const completa = win.is_fullscreen();
        const f = win.get_frame_rect();
        if (f.width < MINIMA || f.height < MINIMA)
            return;
        const b = win.get_buffer_rect();
        // La ventana, medida desde su superficie.
        const marco = {x: f.x - b.x, y: f.y - b.y, width: f.width, height: f.height};
        const {principal, orillas, tapas} = this._superficies(b);
        if (!principal)
            return;

        const clase = win.get_wm_class();
        if (SIN_BARRA.includes(clase) && !completa)
            this._cuadrar(f, marco, orillas, titulos);
        const propio = win.get_client_type() === Meta.WindowClientType.WAYLAND ? PROPIOS[clase] : null;
        const alto = orillas.length > 0 && -marco.y >= BARRA_MIN ? -marco.y : this._esQt() ? BARRA_QT : 0;
        const suelta = !alto && !titulos && SIN_BARRA.includes(clase);
        // Con máscara, uno de varios planos (YUV) aborta a mutter al pintarlo.
        this._planos = textura.get_n_planes();
        const plano = this._planos === 1 ? textura.get_plane(0) : null;
        const k = this._k = plano ? this._escala(plano, principal) : 1;
        const pide = completa || !plano || !quitarMascara ? 0 : radio;
        const redondea = pide > 0 && (tapas.length > 0 || this._leToca(plano, marco, k, pide));

        if (!completa && (alto || suelta || propio)) {
            this._titulo ??= new Titulo(this);
            this._titulo.acomodar({
                x: marco.x, y: marco.y, ancho: marco.width, alto,
                radio: redondea ? pide : 0,
                texto: titulos,
                propio,
            });
        } else {
            this._titulo?.destroy();
            this._titulo = null;
        }

        const flota = redondea && !win.is_maximized() && !this._pegada(f);
        this._esconder(redondea ? orillas : orillas.filter(s => this._esBarra(s, marco)));
        this._enmascarar(redondea ? {plano, marco, k, radio: pide} : null, principal);
        this._recortar(redondea ? tapas.filter(s => this._seSale(s, marco, pide)) : [], marco, pide);
        this._sombrear(flota ? {marco, radio: pide} : null);
        this._respaldar(redondea && !tapas.length && this._opaca ? {marco, radio: pide} : null);

        this._vigilar(redondea || !completa && (!plano || this._sobra));

        if (this._repite) {
            this._repite = false;
            this._puesta = null;
            this.cambio();
        }
    }

    // Cada superficie de la ventana: la principal, las que la app pone afuera (barra y sombra) y las
    // que le tapan el contenido. Las fotos que mudanza.js le pone encima no son de la app.
    _superficies(b) {
        const todas = [];
        const busca = (a, x, y) => {
            for (const h of a.get_children()) {
                if ([this._sombra, this._respaldo, this._titulo?.actor].includes(h) || !h.visible ||
                    h.content instanceof Clutter.TextureContent)
                    continue;
                if (h.content)
                    todas.push({actor: h, x: x + h.x, y: y + h.y, width: h.width, height: h.height});
                else if (h.get_n_children() > 0)
                    busca(h, x + h.x, y + h.y);
                if (!this._caja && h.content) {
                    this._caja = a;
                    a.connectObject(
                        'child-added', () => this.cambio(),
                        'child-removed', () => this.cambio(),
                        'destroy', () => (this._caja = null),
                        this);
                }
            }
        };
        busca(this.actor, 0, 0);
        const principal = todas.find(s => Math.abs(s.width - b.width) < 1 && Math.abs(s.height - b.height) < 1) ?? todas[0];
        const orillas = [];
        const tapas = [];
        for (const s of todas) {
            if (s === principal)
                continue;
            if (s.x < 0 || s.y < 0 || s.x + s.width > b.width + 1 || s.y + s.height > b.height + 1)
                orillas.push(s);
            else if (s.width * s.height > b.width * b.height / 2)
                tapas.push(s);
        }
        return {principal: principal?.actor, orillas, tapas};
    }

    // Pixeles de la textura por cada uno de la ventana. Chromium manda buffers más grandes que su
    // ventana mientras la redimensionan y luego, sin que cambie nada más, uno a la medida.
    _escala(plano, principal) {
        const kx = plano.get_width() / principal.width;
        const ky = plano.get_height() / principal.height;
        this._sobra = Math.abs(kx - ky) > .01;
        this._ancho = plano.get_width();
        if (!this._sobra)
            return kx;
        const monitor = this._escalaMonitor;
        return Math.min(kx, ky) > monitor - .01 ? monitor : Math.min(kx, ky);
    }

    // 'damaged' llega con cada commit, ya con el buffer nuevo y antes de que alguien lo pinte.
    _vigilar(si) {
        if (si === Boolean(this._oye))
            return;
        if (si) {
            this._oye = this.actor.connect('damaged', () => this.revisar());
        } else {
            this.actor.disconnect(this._oye);
            this._oye = 0;
        }
        this._marcos.vigilar(this, si);
    }

    // Corre en cada cuadro: nada más mira el buffer. La máscara se quita aquí mismo si ya no la
    // admite; lo demás se acomoda antes del siguiente.
    revisar() {
        const textura = this._stex.get_texture();
        if (!textura)
            return;
        const planos = textura.get_n_planes();
        if (planos !== this._planos) {
            this._planos = planos;
            if (planos !== 1)
                this._quitarMascara();
            this.cambio();
        } else if (this._sobra && textura.get_width() !== this._ancho) {
            this.cambio();
        }
    }

    _quitarMascara() {
        if (!this._mascara)
            return;
        quitarMascara(this._stex);
        this._mascara.run_dispose();
        this._mascara = this._puesta = null;
    }

    // Qt nada más carga ese plugin si a su ventana le pinta barra. Se pregunta una vez.
    _esQt() {
        if (this._qt === undefined) {
            this._qt = false;
            if (this.win.get_client_type() === Meta.WindowClientType.WAYLAND && !this.win.get_gtk_application_id())
                this._preguntar();
        }
        return this._qt;
    }

    async _preguntar() {
        try {
            const mapas = Gio.File.new_for_path(`/proc/${this.win.get_pid()}/maps`);
            const [datos] = await mapas.load_contents_async(null);
            this._qt = new TextDecoder().decode(datos).includes('/wayland-decoration-client/');
        } catch {
            return;
        }
        if (this._qt && this._marcos)
            this.cambio();
    }

    _esBarra(s, marco) {
        return s.y <= Math.min(marco.y, -BARRA_MIN) + 1 && s.height >= BARRA_MIN && s.width > marco.width / 2;
    }

    // kitty no vuelve a medir su ventana al ponerle o quitarle la barra hasta que mutter le dice
    // un tamaño nuevo: se le pide con un pixel menos y luego como estaba.
    _cuadrar(f, marco, orillas, titulos) {
        const mal = titulos
            ? marco.y === 0 && orillas.some(s => this._esBarra(s, marco))
            : marco.y < 0 && -marco.y < BARRA_MIN;
        if (!mal && !this._empujada) {
            this._entera = f;
            this._intentos = 0;
        } else if (mal !== Boolean(this._empujada)) {
            this._empujar(mal, f);
        }
    }

    // Si al mismo tiempo cambió de tamaño por otra cosa, ese pixel se pierde: se le vuelve a pedir.
    _empujar(si, f) {
        this._empujada = si;
        const {x, y, width, height} = this._entera ??= f;
        this.win.move_resize_frame(false, x, y, width, si ? height - 1 : height);
        if (this._otra)
            GLib.source_remove(this._otra);
        this._otra = 0;
        if (!si || this._intentos >= INTENTOS)
            return;
        this._otra = GLib.timeout_add(GLib.PRIORITY_DEFAULT, CONTESTA, () => {
            this._otra = 0;
            this._intentos++;
            // Como está ahora, con el pixel que se le quitó.
            const r = this.win.get_frame_rect();
            if (r.height === height - 1)
                r.height = height;
            this._entera = r;
            this._empujar(false);
            this.cambio();
            return GLib.SOURCE_REMOVE;
        });
    }

    // Pegada a un lado, sin maximizar: ahí tampoco lleva sombra. En el mosaico todas la llevan.
    _pegada(f) {
        if (this._marcos.aspecto.mosaico)
            return false;
        const area = this.win.get_work_area_current_monitor();
        return f.height >= area.height && (f.x <= area.x || f.x + f.width >= area.x + area.width);
    }

    // Si no se sabe con qué radio viene, se mide y se vuelve a pasar por aquí.
    _leToca(plano, marco, k, radio) {
        const estado = `${this.win.maximized_horizontally} ${this.win.maximized_vertically}`;
        const propio = this._propio.get(estado);
        if (propio === undefined)
            this._medir(estado, plano, marco, k);
        return propio !== undefined && propio < (radio - 1.5) * k;
    }

    async _medir(estado, plano, marco, k) {
        if (this._midiendo)
            return;
        this._midiendo = true;
        const x = Math.max(0, Math.round(marco.x * k));
        const y = Math.max(0, Math.round(marco.y * k)) + HONDO;
        const abajo = Math.min(plano.get_height(), Math.round((marco.y + marco.height) * k)) - 1 - HONDO;
        const hasta = Math.min(Math.ceil(RADIO_MAX * k) + 2, plano.get_width() - x);
        let propio = 0;
        try {
            propio = Math.min(await radioDe(plano, x, y, hasta), await radioDe(plano, x, abajo, hasta));
            // Una muy angosta se acaba en las esquinas: ahí se mide desde su orilla.
            const derecha = Math.min(plano.get_width(), Math.round((marco.x + marco.width) * k));
            const ancho = Math.min(64, derecha - x);
            const desde = Math.min(x + hasta, derecha - ancho);
            const renglon = await leer(plano, desde, Math.floor((y + abajo) / 2), ancho, 1);
            this._opaca = renglon.every((v, i) => i % 4 < 3 || v === 255);
        } catch (e) {
            console.warn(`nosbar: no pude medir la ventana: ${e}`);
        }
        this._midiendo = false;
        if (!this._marcos)
            return;
        this._propio.set(estado, propio);
        this.cambio();
    }

    _esconder(superficies) {
        const ahora = new Set(superficies.map(s => s.actor));
        for (const s of this._escondidas) {
            if (!ahora.has(s))
                this._muestra(s);
        }
        for (const s of ahora) {
            if (!this._escondidas.has(s))
                s.connectObject('destroy', () => this._escondidas.delete(s), this._papeles.esconder);
            s.opacity = 0;
        }
        this._escondidas = ahora;
    }

    _muestra(superficie) {
        superficie.disconnectObject(this._papeles.esconder);
        superficie.opacity = 255;
    }

    _enmascarar(como, principal = this._enmascarada) {
        if (!como) {
            this._quitarMascara();
            this._enmascarada?.disconnectObject(this._papeles.enmascarar);
            if (this._enmascarada && !this._escondidas.has(this._enmascarada))
                this._enmascarada.opacity = 255;
            this._enmascarada = null;
            return;
        }
        const {plano, marco, k, radio} = como;
        // Los medios pixeles, para afuera: si no, se ve el fondo en la orilla.
        const [x1, y1] = [marco.x, marco.y].map(v => Math.ceil(v * k - .5));
        const [x2, y2] = [marco.x + marco.width, marco.y + marco.height].map(v => Math.round(v * k));
        const [ancho, alto] = [plano.get_width(), plano.get_height()];
        const clave = [ancho, alto, x1, y1, x2, y2, radio].join();
        if (this._puesta !== clave) {
            this._puesta = clave;
            const antes = this._mascara;
            this._mascara = mascara(ancho, alto, {x: x1, y: y1, width: x2 - x1, height: y2 - y1}, radio * k);
            this._stex.set_mask_texture(this._mascara);
            // Una por cuadro mientras se redimensiona: no se le dejan al recolector.
            antes?.run_dispose();
        }
        // Con 255 mutter pinta sin máscara lo que la app declara opaco, esquinas incluidas.
        principal.opacity = 254;
        if (this._enmascarada !== principal) {
            this._enmascarada?.disconnectObject(this._papeles.enmascarar);
            this._enmascarada = principal;
            principal.connectObject('destroy', () => (this._enmascarada = null), this._papeles.enmascarar);
        }
    }

    // Si alguna de sus puntas se sale de las esquinas redondas. La página de Ardia va metida en su
    // barra y ya trae las suyas: con las nuestras encima se veía el fondo entre unas y otras.
    _seSale(s, marco, radio) {
        const xs = [s.x - marco.x, marco.x + marco.width - s.x - s.width];
        const ys = [s.y - marco.y, marco.y + marco.height - s.y - s.height];
        return xs.some(x => ys.some(y => x < radio && y < radio && Math.hypot(radio - x, radio - y) > radio));
    }

    _recortar(tapas, marco, radio) {
        const ahora = new Map();
        for (const {actor, x, y, width, height} of tapas) {
            let efecto = this._recortadas.get(actor);
            if (!efecto) {
                efecto = new Esquinas();
                actor.add_effect(efecto);
                actor.connectObject('destroy', () => this._recortadas.delete(actor), this._papeles.recortar);
            }
            // Lo que se ve de ella adentro del marco, desde su propia esquina.
            const x1 = Math.max(0, marco.x - x);
            const y1 = Math.max(0, marco.y - y);
            efecto.poner({
                x: x1, y: y1,
                width: Math.min(width, marco.x + marco.width - x) - x1,
                height: Math.min(height, marco.y + marco.height - y) - y1,
            }, radio, this._escalaMonitor);
            ahora.set(actor, efecto);
        }
        for (const [actor, efecto] of this._recortadas) {
            if (!ahora.has(actor)) {
                actor.disconnectObject(this._papeles.recortar);
                actor.remove_effect(efecto);
            }
        }
        this._recortadas = ahora;
    }

    get _escalaMonitor() {
        return global.display.get_monitor_scale(Math.max(0, this.win.get_monitor()));
    }

    // Con 254 se cuela un pelo de lo que haya atrás, y se alcanza a notar la silueta de otra ventana.
    // Si la app es opaca lleva negro abajo: no se ve y la tapa. No en los desvanecidos, que ahí sí
    // se vería.
    _respaldar(como) {
        if (!como) {
            this._respaldo?.destroy();
            this._respaldo = null;
            return;
        }
        if (!this._respaldo) {
            this._respaldo = new Clutter.Actor({visible: this.actor.opacity === 255});
            for (let i = 0; i < 3; i++)
                this._respaldo.add_child(new Clutter.Actor({background_color: NEGRO}));
            this.actor.insert_child_at_index(this._respaldo, this._sombra ? 1 : 0);
        }
        const {marco: {x, width}, radio} = como;
        const y = Math.max(0, como.marco.y);
        const alto = como.marco.y + como.marco.height - y;
        // Un pixel adentro de la orilla, y nada en las esquinas.
        const [centro, arriba, abajo] = this._respaldo.get_children();
        centro.set({x: x + 1, y: y + radio, width: width - 2, height: Math.max(0, alto - radio * 2)});
        arriba.set({x: x + radio, y: y + 1, width: Math.max(0, width - radio * 2), height: radio});
        abajo.set({x: x + radio, y: y + alto - radio - 1, width: Math.max(0, width - radio * 2), height: radio});
    }

    _sombrear(como) {
        if (!como) {
            this._sombra?.destroy();
            this._sombra = null;
            return;
        }
        if (!this._sombra) {
            this._sombra = new Clutter.Actor();
            for (let i = 0; i < 8; i++)
                this._sombra.add_child(new Clutter.Actor());
            this.actor.insert_child_at_index(this._sombra, 0);
        }
        const {marco, radio} = como;
        const escala = this._escalaMonitor;
        const {pedazos, afuera, esquina} = sombra(radio, escala, this.win.appears_focused);
        const xs = [-afuera, esquina - afuera, marco.width + afuera - esquina];
        const ys = [-afuera, esquina - afuera, marco.height + afuera - esquina];
        const anchos = [esquina, xs[2] - xs[1], esquina];
        const altos = [esquina, ys[2] - ys[1], esquina];
        this._sombra.set_position(marco.x, marco.y);
        this._sombra.get_children().forEach((a, n) => {
            const {i, j, dibujo} = pedazos[n];
            a.content = dibujo;
            a.set_position(xs[i], ys[j]);
            a.set_size(Math.max(0, anchos[i]), Math.max(0, altos[j]));
        });
    }

    // Lo que la app pone en superficies aparte abajo de la suya, en px desde la esquina de la ventana.
    paginas() {
        const f = this.win.get_frame_rect();
        const b = this.win.get_buffer_rect();
        const todas = this._caja?.get_children() ?? [];
        return todas.filter(s => s.content && s.visible && s.width > MINIMA && s.height > MINIMA &&
            Math.abs(s.width - b.width) + Math.abs(s.height - b.height) >= 2)
            .map(s => ({x: s.x + b.x - f.x, y: s.y + b.y - f.y, width: s.width, height: s.height}));
    }

    // Todo un renglón de la ventana, a esa altura, y a cuántos pixeles va cada px.
    async renglon(y) {
        const textura = this._stex.get_texture();
        if (textura?.get_n_planes() !== 1)
            return null;
        const plano = textura.get_plane(0);
        const b = this.win.get_buffer_rect();
        const f = this.win.get_frame_rect();
        const k = this._k;
        const x = Math.max(0, Math.round((f.x - b.x) * k));
        const ancho = Math.min(plano.get_width() - x, Math.round(f.width * k));
        return {px: await leer(plano, x, Math.floor((y + f.y - b.y) * k), ancho, 1), k};
    }

    // El color de la app en ese punto, en px desde la esquina de la ventana.
    async color(x, y) {
        const textura = this._stex.get_texture();
        if (textura?.get_n_planes() !== 1)
            return null;
        const plano = textura.get_plane(0);
        const b = this.win.get_buffer_rect();
        const f = this.win.get_frame_rect();
        const [i, j] = [x + f.x - b.x, y + f.y - b.y].map(v => Math.max(0, Math.round(v * this._k)));
        const px = await leer(plano, i, j, 1, 1);
        if (px[3] < 255 && this._opaca && this._marcos) {
            this._opaca = false;
            this.cambio();
        }
        return [...px].slice(0, 4);
    }
}
