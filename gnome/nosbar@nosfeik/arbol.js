// El árbol del mosaico, sin nada de la shell: se prueba con `gjs -m gnome/pruebas/arbol.js`.
//
// Una hoja es una ventana ({id}) y lo demás parte un lugar en dos: {hor, razon, fija, a, b}. `hor`:
// una junto a la otra (a a la izquierda); si no, a va arriba. `razon` es la parte de a. `fija`: el
// lado lo escogió el usuario; las otras se vuelven a partir según su forma cuando cambia de golpe
// (la pantalla se volteó, se cerró la de junto). Después de colocar() cada nodo sabe su lugar en `r`
// ({x, y, width, height}).
//
// `medidas`: {area, margen, minimo}; minimo(id) da el {width, height} más chico de cada ventana.

const RAZON = [0.1, 0.9];
const LIBRE = {width: 1, height: 1};

// El lado por el que se pega una ventana a otra: si va a lo ancho, y si queda primero.
const LADOS = {
    izquierda: {hor: true, antes: true},
    derecha: {hor: true, antes: false},
    arriba: {hor: false, antes: true},
    abajo: {hor: false, antes: false},
};

const entre = (n, min, max) => Math.max(min, Math.min(max, n));
const esHoja = nodo => nodo.id !== undefined;
const fin = (r, hor) => hor ? r.x + r.width : r.y + r.height;
const alcanza = (r, m) => r.width >= m.width && r.height >= m.height;

export function centro(r) {
    return [r.x + r.width / 2, r.y + r.height / 2];
}

export function dentro(r, x, y) {
    return x >= r.x && x < r.x + r.width && y >= r.y && y < r.y + r.height;
}

function* hojas(nodo) {
    if (!nodo)
        return;
    if (esHoja(nodo)) {
        yield nodo;
    } else {
        yield* hojas(nodo.a);
        yield* hojas(nodo.b);
    }
}

function copiar(nodo) {
    return nodo && (esHoja(nodo) ? {...nodo} : {...nodo, a: copiar(nodo.a), b: copiar(nodo.b)});
}

export class Arbol {
    constructor(raiz = null) {
        this.raiz = raiz;
    }

    copia() {
        const otro = new Arbol(copiar(this.raiz));
        otro._ancha = this._ancha;
        return otro;
    }

    get ids() {
        return [...hojas(this.raiz)].map(h => h.id);
    }

    get vacio() {
        return !this.raiz;
    }

    tiene(id) {
        return !!this._hoja(id);
    }

    lugar(id) {
        return this._hoja(id)?.r ?? null;
    }

    _hoja(id) {
        return [...hojas(this.raiz)].find(h => h.id === id);
    }

    // De la raíz hasta el nodo, sin contarlo.
    _camino(nodo, desde = this.raiz) {
        if (desde === nodo)
            return [];
        if (!desde || esHoja(desde))
            return null;
        for (const lado of ['a', 'b']) {
            const resto = this._camino(nodo, desde[lado]);
            if (resto)
                return [desde, ...resto];
        }
        return null;
    }

    _cambiar(viejo, nuevo) {
        const padre = this._camino(viejo).at(-1);
        if (!padre)
            this.raiz = nuevo;
        else
            padre[padre.a === viejo ? 'a' : 'b'] = nuevo;
    }

    // ------------------------------------------------------ poner y quitar

    // Parte el lugar de `nodo` en dos y mete ahí a `nuevo`.
    _partir(nodo, nuevo, {hor, antes = false, razon = 0.5, fija = false}) {
        const par = {hor, razon, fija, a: antes ? nuevo : nodo, b: antes ? nodo : nuevo};
        this._cambiar(nodo, par);
        return par;
    }

    // Una ventana del lado de otra que escogió el usuario.
    pegar(id, junto, lado) {
        this._partir(this._hoja(junto), {id}, {...LADOS[lado], fija: true});
    }

    // Una ventana (o un árbol) nueva parte en dos la de `junto`, a lo largo de su lado más largo. Si
    // ahí no cabe prueba al revés, y luego en las demás, de la más grande a la más chica. Regresa
    // false, sin cambiar nada, si no cupo en ninguna.
    acomodar(nueva, junto, medidas) {
        const nodo = nueva instanceof Arbol ? nueva.raiz : {id: nueva};
        if (!nodo)
            return true;
        if (!this.raiz) {
            this.raiz = nodo;
            if (this.cabe(medidas))
                return true;
            this.raiz = null;
            return false;
        }
        this.colocar(medidas);
        const tamano = h => h.r.width * h.r.height;
        const todas = [...hojas(this.raiz)].sort((x, y) => tamano(y) - tamano(x));
        const primera = this._hoja(junto);
        for (const h of primera ? [primera, ...todas.filter(x => x !== primera)] : todas) {
            const largo = h.r.width > h.r.height;
            for (const hor of [largo, !largo]) {
                const par = this._partir(h, nodo, {hor});
                if (this.cabe(medidas))
                    return true;
                this._cambiar(par, h);
            }
        }
        return false;
    }

    // Quita una ventana y su lugar se lo queda la de junto. Lo que regresa sirve para `regresar`.
    quitar(id) {
        const hoja = this._hoja(id);
        const padre = hoja && this._camino(hoja).at(-1);
        if (!padre) {
            if (hoja)
                this.raiz = null;
            return null;
        }
        const antes = padre.a === hoja;
        const hermano = antes ? padre.b : padre.a;
        this._cambiar(padre, hermano);
        hermano.voltea = true;
        const {hor, razon, fija} = padre;
        return {con: [...hojas(hermano)].map(h => h.id), hor, razon, fija, antes};
    }

    // De vuelta donde estaba, si lo que tenía junto sigue junto.
    regresar(id, sitio, medidas) {
        const quedan = sitio?.con.map(i => this._hoja(i)).filter(h => h) ?? [];
        if (!quedan.length)
            return false;
        const caminos = quedan.map(h => [...this._camino(h), h]);
        const nodo = caminos[0].filter(n => caminos.every(c => c.includes(n))).at(-1);
        if ([...hojas(nodo)].some(h => !sitio.con.includes(h.id)))
            return false;
        const par = this._partir(nodo, {id}, sitio);
        if (this.cabe(medidas)) {
            nodo.voltea = true;
            return true;
        }
        this._cambiar(par, nodo);
        return false;
    }

    // Nada más se quedan estas.
    podar(ids) {
        for (const id of this.ids) {
            if (!ids.has(id))
                this.quitar(id);
        }
        return this;
    }

    reemplazar(viejo, nuevo) {
        this._hoja(viejo).id = nuevo;
    }

    intercambiar(x, y) {
        const [hx, hy] = [this._hoja(x), this._hoja(y)];
        hx.id = y;
        hy.id = x;
    }

    // Una ventana suelta sobre otra: en medio cambian de lugar, y si no, se pega de ese lado.
    soltar(id, sobre, zona) {
        if (zona === 'centro') {
            this.intercambiar(id, sobre);
        } else {
            this.quitar(id);
            this.pegar(id, sobre, zona);
        }
    }

    // Toda una orilla para ella sola. Regresa false si ya la tenía.
    orilla(id, lado) {
        const {hor, antes} = LADOS[lado];
        const {raiz} = this;
        if (esHoja(raiz) || raiz.hor === hor && raiz[antes ? 'a' : 'b'].id === id)
            return false;
        this.quitar(id);
        this._partir(this.raiz, {id}, {hor, antes, fija: true});
        return true;
    }

    // ------------------------------------------------------------- medidas

    _minimo(nodo, {margen, minimo}) {
        if (esHoja(nodo))
            return minimo?.(nodo.id) ?? LIBRE;
        const [a, b] = [this._minimo(nodo.a, {margen, minimo}), this._minimo(nodo.b, {margen, minimo})];
        return nodo.hor
            ? {width: a.width + margen + b.width, height: Math.max(a.height, b.height)}
            : {width: Math.max(a.width, b.width), height: a.height + margen + b.height};
    }

    cabe(medidas) {
        return !this.raiz || alcanza(medidas.area, this._minimo(this.raiz, medidas));
    }

    // El lugar de cada ventana: Map id -> {x, y, width, height}, en enteros y sin que se encimen.
    colocar(medidas) {
        const {area} = medidas;
        const ancha = area.width > area.height;
        const lugares = new Map();
        const poner = (nodo, r, voltea) => {
            nodo.r = r;
            voltea ||= nodo.voltea;
            delete nodo.voltea;
            if (esHoja(nodo)) {
                lugares.set(nodo.id, r);
                return;
            }
            if (voltea && !nodo.fija && nodo.hor !== r.width > r.height) {
                nodo.hor = !nodo.hor;
                if (!alcanza(r, this._minimo(nodo, medidas)))
                    nodo.hor = !nodo.hor;
            }
            const {x, y, width, height} = r;
            const [a, b] = [this._minimo(nodo.a, medidas), this._minimo(nodo.b, medidas)];
            const [ma, mb] = nodo.hor ? [a.width, b.width] : [a.height, b.height];
            const total = Math.max(2, (nodo.hor ? width : height) - medidas.margen);
            const pide = Math.round(total * nodo.razon);
            const n = entre(ma + mb <= total ? entre(pide, ma, total - mb) : Math.round(total * ma / (ma + mb)), 1, total - 1);
            const otro = n + medidas.margen;
            poner(nodo.a, nodo.hor ? {x, y, width: n, height} : {x, y, width, height: n}, voltea);
            poner(nodo.b, nodo.hor ? {x: x + otro, y, width: total - n, height} : {x, y: y + otro, width, height: total - n},
                voltea);
        };
        if (this.raiz) {
            poner(this.raiz, {x: area.x, y: area.y, width: area.width, height: area.height},
                this._ancha !== undefined && this._ancha !== ancha);
        }
        this._ancha = ancha;
        return lugares;
    }

    // ---------------------------------------------------------- proporción

    // El corte más cercano que mueve esa orilla de la ventana.
    _corte(id, lado) {
        const {hor, antes} = LADOS[lado];
        let nodo = this._hoja(id);
        for (const padre of (this._camino(nodo) ?? []).reverse()) {
            if (padre.hor === hor && padre[antes ? 'b' : 'a'] === nodo)
                return padre;
            nodo = padre;
        }
        return null;
    }

    // Lleva una orilla de la ventana hasta `donde` (x o y). Las dos partes conservan su mínimo.
    jalar(id, lado, donde, medidas) {
        const corte = this._corte(id, lado);
        if (!corte)
            return false;
        const {margen} = medidas;
        const total = (corte.hor ? corte.r.width : corte.r.height) - margen;
        const cero = corte.hor ? corte.r.x : corte.r.y;
        const n = donde - cero - (LADOS[lado].antes ? margen : 0);
        const lado1 = corte.hor ? 'width' : 'height';
        const [ma, mb] = [corte.a, corte.b].map(x => this._minimo(x, medidas)[lado1]);
        corte.razon = entre(entre(n, ma, Math.max(ma, total - mb)) / total, ...RAZON);
        return true;
    }

    // Más ancha (hor) o más alta, por `pasos` pixeles; con negativos, menos.
    crecer(id, hor, pasos, medidas) {
        const r = this.lugar(id);
        const [despues, antes] = hor ? ['derecha', 'izquierda'] : ['abajo', 'arriba'];
        // La orilla que tenga el corte más cercano.
        const corte = [despues, antes].map(l => [l, this._corte(id, l)]).filter(([, c]) => c)
            .sort(([, c], [, d]) => this._camino(d).length - this._camino(c).length)[0];
        if (!corte)
            return false;
        const [lado] = corte;
        return this.jalar(id, lado, lado === despues ? fin(r, hor) + pasos : (hor ? r.x : r.y) - pasos, medidas);
    }

    // -------------------------------------------------------------- vecinas

    // La ventana más cercana a `r` de ese lado; entre las que tocan la misma orilla, la que se usó
    // al último (`uso`: id -> número).
    vecina(r, lado, uso = () => 0, menos = null) {
        const {hor, antes} = LADOS[lado];
        const [desde, largo] = hor ? ['x', 'width'] : ['y', 'height'];
        const [cruz, ancho] = hor ? ['y', 'height'] : ['x', 'width'];
        const lejos = c => antes ? r[desde] - (c[desde] + c[largo]) : c[desde] - (r[desde] + r[largo]);
        const junta = c => Math.min(r[cruz] + r[ancho], c[cruz] + c[ancho]) - Math.max(r[cruz], c[cruz]);
        const candidatas = [...hojas(this.raiz)].filter(h => h.id !== menos && h.r);
        // Desde una flotante no hay orillas que se toquen: cuentan los centros.
        const deEseLado = candidatas.filter(h => lejos(h.r) >= -1);
        const [cx, cy] = centro(r);
        const sirven = deEseLado.length ? deEseLado : candidatas.filter(h => {
            const [x, y] = centro(h.r);
            return (hor ? x - cx : y - cy) * (antes ? -1 : 1) > 0;
        });
        const cerca = Math.min(...sirven.map(h => Math.max(0, lejos(h.r))));
        return sirven.sort((x, y) => (junta(y.r) > 0) - (junta(x.r) > 0) ||
            (Math.max(0, lejos(y.r)) <= cerca + 1) - (Math.max(0, lejos(x.r)) <= cerca + 1) ||
            uso(y.id) - uso(x.id) || junta(y.r) - junta(x.r))[0]?.id ?? null;
    }

    // Sobre qué ventana cae un punto y en qué parte: {id, zona}, con la orilla más cercana o el
    // 'centro'.
    zona(x, y) {
        const h = [...hojas(this.raiz)].find(o => o.r && dentro(o.r, x, y));
        if (!h)
            return null;
        const [u, v] = [(x - h.r.x) / h.r.width, (y - h.r.y) / h.r.height];
        const [cerca, zona] = [[u, 'izquierda'], [1 - u, 'derecha'], [v, 'arriba'], [1 - v, 'abajo']]
            .reduce((p, q) => q[0] < p[0] ? q : p);
        return {id: h.id, zona: cerca < 0.3 ? zona : 'centro'};
    }
}
