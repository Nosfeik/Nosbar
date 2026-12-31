// Los botones que una app pinta en su propia barra, buscados en un renglón de sus pixeles (RGBA, a
// `k` por px) que pase por su centro: una raya, los dos lados de un cuadro y el cruce de una equis,
// a 33 px uno de otro y con nada en medio. Regresa el centro de la raya, en px, o -1. Sin nada de
// GNOME: lo prueba shell/src/services/windows.rs con gjs.
export const PASO = 33;
// Lo que se tiene que apartar un pixel del fondo (suma de los tres colores) para ser un trazo.
const TRAZO = 40;

export function buscarBotones(px, k) {
    const en = v => Math.round(v * k);
    const fin = px.length / 4 - en(2 * PASO + 10);
    for (let x = en(14); x < fin; x++) {
        const f = (x - en(9)) * 4;
        const trazo = i => {
            const p = (x + i) * 4;
            return px[p + 3] > 0 &&
                Math.abs(px[p] - px[f]) + Math.abs(px[p + 1] - px[f + 1]) + Math.abs(px[p + 2] - px[f + 2]) >= TRAZO;
        };
        const alguno = (a, b) => {
            for (let i = en(a); i <= en(b); i++) {
                if (trazo(i))
                    return true;
            }
            return false;
        };
        const todos = (a, b) => {
            for (let i = en(a); i <= en(b); i++) {
                if (!trazo(i))
                    return false;
            }
            return true;
        };
        // De una raya de 9 px caben varios centros: se queda el de en medio.
        if (!todos(-3, 3))
            continue;
        const orillas = () => alguno(PASO - 6, PASO - 2) && alguno(PASO + 2, PASO + 7);
        const limpio = () => ![[-14, -7], [7, 24], [PASO - 1, PASO + 1], [42, 59], [73, 76]].some(([a, b]) => alguno(a, b));
        if (orillas() && todos(2 * PASO, 2 * PASO) && limpio()) {
            let hasta = x;
            while (trazo(hasta - x + en(3) + 1))
                hasta++;
            return (x + hasta + 1) / 2 / k;
        }
    }
    return -1;
}
