// SPDX-License-Identifier: GPL-2.0-or-later
// Prueba gnome/nosbar@nosfeik/botones.js con renglones como los de un navegador que mueve sus botones:
//   gjs -m scripts/dev/gnome/botones.js
// La corre también una prueba de shell/src/services/windows.rs.
import {buscarBotones} from '../../../gnome/nosbar@nosfeik/botones.js';

const FONDO = [53, 38, 41, 255];
const TINTA = [204, 198, 207, 255];

// Un renglón de ese ancho con esos trazos, [desde, cuántos, color].
function renglon(ancho, trazos, fondo = FONDO) {
    const px = new Uint8Array(ancho * 4);
    for (let x = 0; x < ancho; x++)
        px.set(fondo, x * 4);
    for (const [x, n, color = TINTA] of trazos) {
        for (let i = 0; i < n; i++)
            px.set(color, (x + i) * 4);
    }
    return px;
}

const PUNTOS = [[28, 3], [33, 3], [38, 3]];
const NORMAL = [[73, 13], [118, 2], [127, 2], [166, 3]];
const RESTAURAR = [[73, 13], [116, 4], [129, 2], [166, 3]];
const corre = (trazos, cuanto) => trazos.map(([x, n, ...c]) => [x + cuanto, n, ...c]);
const semaforo = [[36, 16, [237, 106, 94, 255]], [63, 16, [245, 191, 79, 255]], [90, 16, [98, 197, 84, 255]]];

const casos = {
    // En la barra de la orilla, a escala 4/3: la raya va de 73 a 85.
    'orilla': [renglon(2461, [...PUNTOS, ...NORMAL]), 4 / 3, 59.6],
    'maximizada': [renglon(2461, [...PUNTOS, ...RESTAURAR]), 4 / 3, 59.6],
    'escala 1': [renglon(2526, [[21, 2], [24, 3], [28, 2], [54, 11], [88, 2], [95, 2], [124, 3]]), 1, 59.5],
    'en claro': [renglon(2461, corre(NORMAL, 0).map(([x, n]) => [x, n, [60, 48, 50, 255]]), [231, 208, 212, 255]), 4 / 3, 59.6],
    // En la barra de herramientas, contra la derecha.
    'herramientas': [renglon(2515, corre([...PUNTOS, ...NORMAL], 2304)), 4 / 3, 1787.6],
    // Con la página a un lado: ahí la barra es un hoyo.
    'junto a la página': [renglon(2461, [...PUNTOS, ...NORMAL, [253, 2196, [0, 0, 0, 0]]]), 4 / 3, 59.6],
    'nada': [renglon(2461, []), 4 / 3, -1],
    'puro hoyo': [renglon(2461, [[12, 2437, [0, 0, 0, 0]]]), 4 / 3, -1],
    'semáforo': [renglon(2461, semaforo), 4 / 3, -1],
    'nada más el menú': [renglon(2461, PUNTOS), 4 / 3, -1],
    // Le falta la equis, sobra algo en medio, o van más juntos.
    'sin equis': [renglon(2461, NORMAL.slice(0, 3)), 4 / 3, -1],
    'con algo en medio': [renglon(2461, [...NORMAL, [145, 3]]), 4 / 3, -1],
    'a otro paso': [renglon(2461, [[73, 13], [108, 2], [117, 2], [146, 3]]), 4 / 3, -1],
    // Un menú que tapa la mitad.
    'tapados': [renglon(2461, [...NORMAL, [100, 300, [20, 20, 20, 255]]]), 4 / 3, -1],
    // Más angosta que los tres botones.
    'angosta': [renglon(60, [[20, 13]]), 4 / 3, -1],
};

for (const [nombre, [px, k, espera]] of Object.entries(casos)) {
    const sale = buscarBotones(px, k);
    if (Math.abs(sale - espera) > .5)
        throw new Error(`${nombre}: ${sale} en vez de ${espera}`);
}
print(`${Object.keys(casos).length} bien`);
