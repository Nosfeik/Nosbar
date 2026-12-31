// SPDX-License-Identifier: GPL-2.0-or-later
// Las cuentas del mosaico: gjs -m gnome/pruebas/arbol.js
import System from 'system';

import {Arbol} from '../nosbar@nosfeik/arbol.js';

const AREA = {x: 44, y: 0, width: 2516, height: 1600};
const minimos = new Map();
const medidas = (area = AREA, margen = 8) => ({area, margen, minimo: id => minimos.get(id)});

let hechas = 0;
function prueba(nombre, fn) {
    minimos.clear();
    try {
        fn();
        hechas++;
    } catch (e) {
        printerr(`${nombre}: ${e.message}\n${e.stack}`);
        System.exit(1);
    }
}
function es(a, b) {
    if (JSON.stringify(a) !== JSON.stringify(b))
        throw new Error(`${JSON.stringify(a)} no es ${JSON.stringify(b)}`);
}
const caja = r => [r.x, r.y, r.width, r.height];

// Nada se encima, nada se sale, y entre todas llenan el área.
function llena(arbol, m = medidas()) {
    const {area, margen} = m;
    const r = [...arbol.colocar(m)];
    let suma = 0;
    for (const [id, a] of r) {
        if (a.x < area.x || a.y < area.y || a.x + a.width > area.x + area.width || a.y + a.height > area.y + area.height)
            throw new Error(`${id} se sale: ${caja(a)}`);
        const min = m.minimo(id);
        if (min && (a.width < min.width || a.height < min.height))
            throw new Error(`${id} no llega a su mínimo: ${caja(a)}`);
        suma += (a.width + margen) * (a.height + margen);
        for (const [otro, b] of r) {
            if (id !== otro && a.x < b.x + b.width + margen && b.x < a.x + a.width + margen &&
                a.y < b.y + b.height + margen && b.y < a.y + a.height + margen)
                throw new Error(`${id} y ${otro} se enciman: ${caja(a)} / ${caja(b)}`);
        }
    }
    if (r.length)
        es(suma, (area.width + margen) * (area.height + margen));
    return new Map(r);
}
const con = (n, m = medidas()) => {
    const a = new Arbol();
    for (let i = 1; i <= n; i++)
        a.acomodar(i, i - 1, m);
    return a;
};

prueba('la espiral de siempre', () => {
    const r = llena(con(4));
    es(caja(r.get(1)), [44, 0, 1254, 1600]);
    es(caja(r.get(2)), [1306, 0, 1254, 796]);
    es(caja(r.get(3)), [1306, 804, 623, 796]);
    es(caja(r.get(4)), [1937, 804, 623, 796]);
});

prueba('una sola llena todo y cerrarla lo vacía', () => {
    const a = con(1);
    es(caja(llena(a).get(1)), caja(AREA));
    a.quitar(1);
    es([a.vacio, a.colocar(medidas()).size], [true, 0]);
});

prueba('al cerrar una, su lugar es de la de junto', () => {
    const a = con(4);
    a.quitar(2);
    const r = llena(a);
    es(caja(r.get(3)), [1306, 0, 1254, 796]);
    es(a.ids, [1, 3, 4]);
});

prueba('regresa a donde estaba', () => {
    for (const id of [1, 2, 3, 4]) {
        const a = con(4);
        const antes = [...llena(a)].sort();
        const sitio = a.quitar(id);
        es(a.regresar(id, sitio, medidas()), true);
        es([...llena(a)].sort(), antes);
    }
});

prueba('si lo de junto ya no está junto, no regresa', () => {
    const a = con(4);
    const sitio = a.quitar(2);
    a.orilla(4, 'izquierda');
    es(a.regresar(2, sitio, medidas()), false);
    a.quitar(3);
    a.quitar(4);
    es(a.regresar(2, sitio, medidas()), false);
    es(a.ids, [1]);
});

prueba('los mínimos mandan sobre la proporción', () => {
    minimos.set(2, {width: 1800, height: 300});
    const r = llena(con(2));
    es(r.get(2).width, 1800);
    minimos.clear();
    es(llena(con(2)).get(2).width, 1254);
});

prueba('la que no cabe donde toca busca otro lugar', () => {
    for (let i = 1; i <= 3; i++)
        minimos.set(i, {width: 1200, height: 700});
    const a = con(3);
    es(a.ids.length, 3);
    llena(a);
    // Ni aquí ni allá.
    minimos.set(9, {width: 2000, height: 700});
    const antes = JSON.stringify(a.raiz);
    es(a.acomodar(9, 1, medidas()), false);
    es(JSON.stringify(a.raiz), antes);
    es(new Arbol().acomodar(9, null, medidas({x: 0, y: 0, width: 1920, height: 1080})), false);
});

prueba('jalar una orilla', () => {
    const a = con(3);
    llena(a);
    es(a.jalar(1, 'derecha', 1500, medidas()), true);
    let r = llena(a);
    es([r.get(1).x + r.get(1).width, r.get(2).x, r.get(3).x], [1500, 1508, 1508]);
    es(a.jalar(3, 'izquierda', 1008, medidas()), true);
    r = llena(a);
    es([r.get(1).x + r.get(1).width, r.get(3).x], [1000, 1008]);
    // Las de afuera no tienen con quién.
    es([a.jalar(1, 'izquierda', 300, medidas()), a.jalar(3, 'abajo', 900, medidas())], [false, false]);
    minimos.set(1, {width: 900, height: 200});
    a.jalar(1, 'derecha', 100, medidas());
    es(llena(a).get(1).width, 900);
});

prueba('crecer con el teclado', () => {
    const a = con(3);
    llena(a);
    a.crecer(1, true, 100, medidas());
    es(llena(a).get(1).width, 1354);
    a.crecer(2, true, 100, medidas());
    es(llena(a).get(2).width, 1254);
    a.crecer(3, false, -50, medidas());
    es(llena(a).get(3).height, 746);
    es(a.crecer(1, false, 50, medidas()), false);
});

prueba('vecinas', () => {
    const a = con(4);
    const r = llena(a);
    const usada = id => ({3: 5, 4: 9})[id] ?? 0;
    es(a.vecina(r.get(1), 'derecha', usada, 1), 3);
    es(a.vecina(r.get(4), 'arriba', usada, 4), 2);
    es(a.vecina(r.get(2), 'abajo', usada, 2), 4);
    es(a.vecina(r.get(4), 'izquierda', usada, 4), 3);
    es(a.vecina(r.get(1), 'izquierda', usada, 1), null);
    // Desde una que flota en medio de todo.
    const suelta = {x: 1200, y: 600, width: 300, height: 300};
    es([a.vecina(suelta, 'izquierda'), a.vecina(suelta, 'arriba')], [1, 2]);
});

prueba('mover con el teclado hasta la orilla', () => {
    const a = con(2);
    llena(a);
    es(a.orilla(1, 'izquierda'), false);
    es(a.orilla(1, 'abajo'), true);
    const r = llena(a);
    es([caja(r.get(2)), caja(r.get(1))], [[44, 0, 2516, 796], [44, 804, 2516, 796]]);
    es(con(1).orilla(1, 'arriba'), false);
});

prueba('soltar sobre otra', () => {
    const a = con(3);
    llena(a);
    es(a.zona(1306 + 1254 / 2, 400), {id: 2, zona: 'centro'});
    es(a.zona(60, 800), {id: 1, zona: 'izquierda'});
    es(a.zona(700, 20), {id: 1, zona: 'arriba'});
    es(a.zona(10, 10), null);
    a.soltar(3, 1, 'centro');
    es(a.ids, [3, 2, 1]);
    a.soltar(3, 2, 'arriba');
    const r = llena(a);
    es([r.get(3).y < r.get(2).y, r.get(3).width], [true, 1254]);
});

prueba('la pantalla se voltea', () => {
    const a = con(4);
    llena(a);
    a.pegar(5, 1, 'arriba');
    const de_pie = medidas({x: 0, y: 40, width: 1080, height: 1880});
    const r = llena(a, de_pie);
    es([r.get(1).width, r.get(5).width, r.get(5).y < r.get(1).y], [1080, 1080, true]);
    es(r.get(2).y > r.get(1).y, true);
    llena(a);
});

prueba('un árbol entero adentro de otro', () => {
    const [a, b] = [con(2), new Arbol()];
    for (const id of [11, 12, 13])
        b.acomodar(id, id - 1, medidas());
    b.podar(new Set([11, 13]));
    a.acomodar(b.copia(), 2, medidas());
    es(a.ids, [1, 2, 11, 13]);
    es(b.ids, [11, 13]);
    llena(a);
});

prueba('de todo, al azar', () => {
    let s = 7;
    const azar = n => (s = (s * 48271) % 2147483647) % n;
    const lados = ['izquierda', 'derecha', 'arriba', 'abajo'];
    for (let vuelta = 0; vuelta < 200; vuelta++) {
        minimos.clear();
        const a = new Arbol();
        const areas = [AREA, {x: 0, y: 44, width: 1920, height: 1036}, {x: 0, y: 0, width: 1080, height: 1900}];
        let m = medidas(areas[azar(3)], azar(20));
        const sitios = [];
        for (let i = 1; i < 40; i++) {
            const ids = a.ids;
            const alguna = ids[azar(Math.max(1, ids.length))];
            const otra = ids[azar(Math.max(1, ids.length))];
            const que = azar(9);
            if (que < 3 || ids.length < 2) {
                if (azar(3) === 0)
                    minimos.set(i, {width: 200 + azar(500), height: 100 + azar(300)});
                if (!a.acomodar(i, alguna, m) && a.tiene(i))
                    throw new Error('no cupo y se quedó');
            } else if (que === 3) {
                sitios.push([alguna, a.quitar(alguna)]);
            } else if (que === 4 && sitios.length) {
                const [id, sitio] = sitios.pop();
                if (!a.regresar(id, sitio, m))
                    a.acomodar(id, alguna, m);
            } else if (que === 5 && alguna !== otra) {
                const antes = a.copia();
                a.soltar(alguna, otra, [...lados, 'centro'][azar(5)]);
                if (!a.cabe(m))
                    a.raiz = antes.raiz;
            } else if (que === 6) {
                a.jalar(alguna, lados[azar(4)], azar(2500), m);
            } else if (que === 7) {
                a.crecer(alguna, azar(2) === 0, azar(400) - 200, m);
            } else if (que === 8) {
                const otras = medidas(areas[azar(3)], m.margen);
                if (a.copia().colocar(otras) && a.cabe(otras))
                    m = otras;
            }
            if (a.cabe(m))
                llena(a, m);
        }
    }
});

print(`${hechas} pruebas, todas bien`);
