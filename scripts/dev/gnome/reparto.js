// El guion de los espacios por monitor: corre adentro de la sesión de pruebas (lo carga
// scripts/dev/gnome/reparto). Después de cada paso revisa qué ventanas se ven, en qué monitor y dónde.
import Clutter from 'gi://Clutter';
import Gio from 'gi://Gio';
import GLib from 'gi://GLib';
import Meta from 'gi://Meta';

import * as Main from 'resource:///org/gnome/shell/ui/main.js';

const {T} = globalThis;
const aqui = Gio.File.new_for_uri(import.meta.url).get_parent().get_path();
const ext = () => Main.extensionManager.lookup('nosbar@nosfeik').stateObj;
const modulo = nombre => ext()._modulos.find(m => m.constructor.name === nombre);
const caja = r => `${r.x},${r.y} ${r.width}x${r.height}`;
const {KEY_Super_L: SUPER, KEY_Shift_L: SHIFT, KEY_Tab: TAB, KEY_Escape: ESC} = Clutter;
const DIGITO = n => Clutter[`KEY_${n % 10}`];

export async function corre({wayland, x11, fotos, solo}) {
    const lanzador = new Gio.SubprocessLauncher({flags: Gio.SubprocessFlags.STDIN_PIPE});
    lanzador.setenv('WAYLAND_DISPLAY', wayland, true);
    lanzador.setenv('GDK_BACKEND', x11 ? 'x11' : 'wayland', true);
    const cliente = lanzador.spawnv(['gjs', '-m', `${aqui}/ventanas.js`]);
    const orden = texto => {
        cliente.get_stdin_pipe().write_all(new TextEncoder().encode(`${texto}\n`), null);
        cliente.get_stdin_pipe().flush(null);
    };
    const errores = [];
    let paso = '';
    const hechos = [];
    let pasos = 0;
    // De qué espacio es cada ventana abierta, cuál enseña cada monitor y dónde quedó cada una.
    let suyo = {}, visto = {}, lugar = {};

    const win = nombre => global.display.list_all_windows().find(w => w.get_title() === nombre);
    const hasta = async (fn, ms = 4000) => {
        for (let t = 0; t < ms; t += 25) {
            if (fn())
                return true;
            await T.z(25);
        }
        return false;
    };
    const mal = texto => errores.push(`${paso} [${pasos}]: ${texto}`);
    const espera = (texto, bien) => bien || mal(texto);
    const {monitors, primaryIndex} = Main.layoutManager;
    const laptop = primaryIndex;
    const externa = monitors.findIndex(m => m.index !== primaryIndex);
    const salidas = [laptop, externa].map(i => ext().ventanas.conector(i));
    const [m0, m1] = [monitors[laptop], monitors[externa]].map(({x, y, width, height}) => ({x, y, width, height}));
    const en = (m, x = 0.5, y = 0.5) => T.move(m.x + m.width * x + Math.random() * 20, m.y + m.height * y + Math.random() * 20);
    const conFoco = () => global.display.focus_window?.get_title() ?? 'nadie';
    const seVe = w => !!w?.get_compositor_private()?.visible && !w.minimized;
    const nosbar = async (...args) => {
        const p = Gio.Subprocess.new([GLib.getenv('NOSBAR_BIN'), ...args], Gio.SubprocessFlags.STDOUT_PIPE | Gio.SubprocessFlags.STDERR_MERGE);
        return await new Promise(bien => p.communicate_utf8_async(null, null, (o, r) => bien(o.communicate_utf8_finish(r)[1])));
    };

    const quieto = async () => {
        const m = modulo('Mosaico');
        await T.z(80);
        const moviendo = () => Main.wm._workspaceAnimation._switchData || ext().reparto?.moviendose ||
            m._mudanza._van.size || m._luego || m._despues || m._revisa;
        await hasta(() => !moviendo());
        await T.z(60);
        await hasta(() => !moviendo());
        await hasta(() => global.get_window_actors().every(a => !a.get_transition('opacity') && !a.get_transition('scale-x')));
    };
    // `cambia`: lo que debe ser distinto que en el paso anterior. `foco`: quién lo tiene, si importa.
    const revisa = async (cambia = {}, foco = null, {quietas = true, donde = true} = {}) => {
        pasos++;
        const {ve, ...mudan} = cambia;
        Object.assign(suyo, mudan);
        Object.assign(visto, ve);
        await quieto();
        for (const [nombre, n] of Object.entries(suyo)) {
            const w = win(nombre);
            if (!w) {
                mal(`${nombre} ya no está`);
                continue;
            }
            const i = n > 5 ? externa : laptop;
            const debe = Object.values(visto).includes(n);
            espera(`${nombre} (de ${n}) ${debe ? 'no se ve' : 'se ve'} con ${JSON.stringify(visto)}`, seVe(w) === debe);
            // Una escondida que todavía no contesta su tamaño nuevo se acomoda al salir.
            if (!debe)
                continue;
            espera(`${nombre} (de ${n}) está en el monitor ${w.get_monitor()} y no en el ${i}`, !donde || w.get_monitor() === i);
            const r = caja(w.get_frame_rect());
            if (quietas && !(nombre in mudan) && lugar[nombre] && lugar[nombre].de === quienes(n))
                espera(`${nombre} pasó de ${lugar[nombre].r} a ${r}`, lugar[nombre].r === r);
            lugar[nombre] = {r, de: quienes(n)};
        }
        if (foco !== null)
            espera(`el foco es de ${conFoco()} y no de ${foco}`, conFoco() === foco);
        const d = modulo('Espacios')._leer();
        const dice = Object.fromEntries((d.monitores ?? []).map(m => [m.salida, m.activo]));
        espera(`dice ${JSON.stringify(dice)} y se ve ${JSON.stringify(visto)}`,
            dice[salidas[0]] === visto.laptop && dice[salidas[1]] === visto.externa);
        for (const {n, ventanas} of d.espacios) {
            const hay = ventanas.map(v => v.titulo).sort().join();
            espera(`en el ${n} dice que hay «${hay}» y van «${quienes(n)}»`, hay === quienes(n));
        }
    };
    const quienes = n => Object.keys(suyo).filter(k => suyo[k] === n && !win(k)?.skip_taskbar).sort().join();

    const abre = async (nombre, opciones = '') => {
        orden(`abre ${nombre} ${opciones}`);
        if (!await hasta(() => seVe(win(nombre))))
            mal(`no se abrió ${nombre}`);
    };
    const tecla = async (...ks) => {
        T.combo(...ks);
        await T.z(90);
    };
    const va = n => tecla(SUPER, DIGITO(n));
    const manda = n => tecla(SUPER, SHIFT, DIGITO(n));
    const foto = async nombre => {
        T.shot(`${fotos}/${nombre}.png`);
        await T.z(500);
    };
    const cerrarTodas = async () => {
        const quedan = () => global.display.list_all_windows().filter(w => !ext().ventanas.esMia(w));
        for (let i = 0; i < 4 && quedan().length; i++) {
            quedan().forEach(w => w.delete(global.display.get_current_time_roundtrip()));
            await hasta(() => !quedan().length, 1000);
        }
        espera(`no se cerraron ${quedan().map(w => w.get_title())}`, !quedan().length);
        suyo = {};
        lugar = {};
        await quieto();
    };
    const pon = async (...args) => {
        const p = Gio.Subprocess.new(['gdctl', 'set', ...args], Gio.SubprocessFlags.STDERR_PIPE);
        const mensaje = await new Promise(bien => p.communicate_utf8_async(null, null, (o, r) => bien(o.communicate_utf8_finish(r)[2])));
        espera(`gdctl: ${mensaje}`, p.get_successful());
        await T.z(900);
    };
    const escalas = [laptop, externa].map(i => `${global.display.get_monitor_scale(i)}`);
    const una = salida => ['--logical-monitor', '--primary', '--scale', escalas[0], '--monitor', salida];
    const dos = [...una(salidas[0]), '--logical-monitor', '--scale', escalas[1], '--right-of', salidas[0], '--monitor', salidas[1]];

    // Cuadro por cuadro: que en un cambio de la externa nunca falten sus dos espacios, que la laptop no
    // se mueva, y al revés.
    const vigila = async (cual, fn) => {
        const [m, otro] = cual === externa ? [m1, m0] : [m0, m1];
        const tapa = x => global.stage.get_first_child() && Main.uiGroup.get_children().filter(a =>
            a.has_style_class_name?.('workspace-animation') && a.visible && Math.abs(a.get_transformed_position()[0] - x.x) < 2);
        const clones = a => (a instanceof Clutter.Clone && a.visible ? 1 : 0) + a.get_children().reduce((s, h) => s + clones(h), 0);
        const ventanas = x => global.display.list_all_windows().filter(w => !ext().ventanas.esMia(w) && seVe(w) &&
            Math.abs(monitors.find(o => o.index === w.get_monitor())?.x - x.x) < 2).length;
        let cuadros = 0, vacios = 0, ajenos = 0;
        const era = ventanas(otro);
        const id = global.stage.connect('before-paint', () => {
            cuadros++;
            const [encima] = tapa(m);
            if (encima ? !clones(encima) : !ventanas(m))
                vacios++;
            if (tapa(otro).length || ventanas(otro) !== era)
                ajenos++;
        });
        await fn();
        await quieto();
        global.stage.disconnect(id);
        espera(`${vacios} de ${cuadros} cuadros sin ventanas`, !vacios && cuadros > 5);
        espera(`${ajenos} de ${cuadros} cuadros con el otro monitor cambiado`, !ajenos);
    };
    // El gesto, sin dedos: lo que el SwipeTracker de GNOME avisa. `lejos`: cuántas paradas.
    const gesto = async (i, lejos) => {
        const t = Main.wm._workspaceAnimation._swipeTracker;
        const {confirmSwipe} = t;
        let dicho = null;
        t.confirmSwipe = (...a) => (dicho = a);
        t.emit('begin', i);
        t.confirmSwipe = confirmSwipe;
        if (!dicho)
            return null;
        const [, puntos, avance] = dicho;
        const cual = Math.clamp(puntos.indexOf(Math.round(avance)) + lejos, 0, puntos.length - 1);
        for (let k = 1; k <= 10; k++) {
            t.emit('update', avance + (puntos[cual] - avance) * 0.7 * k / 10);
            await T.z(16);
        }
        t.emit('end', 200, puntos[cual]);
        await T.z(260);
        return puntos.length;
    };
    const base = async () => {
        en(m0);
        await va(1);
        await va(6);
        await T.z(300);
        visto = {laptop: 1, externa: 6};
    };
    // Dos en la laptop y dos en la externa.
    const cuatro = async () => {
        en(m0);
        await T.z(100);
        await abre('a1');
        await abre('a2');
        en(m1);
        await T.z(100);
        await abre('b1');
        await abre('b2');
        await revisa({a1: 1, a2: 1, b1: 6, b2: 6}, 'b2');
    };

    const guion = {
        async 'cada monitor el suyo'() {
            await cuatro();
            await foto('dos-1-y-6');
            await va(7);
            await revisa({ve: {externa: 7}}, 'nadie');
            await abre('c1');
            await revisa({c1: 7}, 'c1');
            await va(2);
            await revisa({ve: {laptop: 2}}, 'nadie');
            await foto('dos-2-y-7');
            await va(6);
            await revisa({ve: {externa: 6}}, 'b2');
            await va(1);
            await revisa({ve: {laptop: 1}}, 'a2');
            // Ya se ve: nada más cambia el foco.
            await va(6);
            await revisa({}, 'b2');
            await va(1);
            await revisa({}, 'a2');
            for (const n of [7, 2, 6, 1, 8, 3, 7, 1, 6])
                await tecla(SUPER, DIGITO(n));
            await revisa({ve: {laptop: 1, externa: 6}}, 'b2');
        },

        async 'mandar ventanas'() {
            await cuatro();
            await manda(8);
            await revisa({b2: 8, ve: {externa: 8}}, 'b2');
            await manda(3);
            await revisa({b2: 3, ve: {laptop: 3}}, 'b2');
            await va(6);
            await revisa({ve: {externa: 6}}, 'b1');
            await va(1);
            await revisa({ve: {laptop: 1}}, 'a2');
            await manda(6);
            await revisa({a2: 6}, 'a2');
            await manda(7);
            await revisa({a2: 7, ve: {externa: 7}}, 'a2');
            await manda(1);
            await revisa({a2: 1}, 'a2');
            await va(6);
            await revisa({ve: {externa: 6}}, 'b1');
        },

        async 'por la terminal y las reglas'() {
            await cuatro();
            const e = n => nosbar('gnome', 'espacio', JSON.stringify(n));
            await e({n: 9, modo: 'switch'});
            await revisa({ve: {externa: 9}}, 'nadie');
            await nosbar('gnome', 'ventana', JSON.stringify({id: win('b1').get_id()}));
            await revisa({ve: {externa: 6}}, 'b1');
            await e({n: 7, modo: 'send'});
            await revisa({b1: 7}, 'b2');
            await e({n: 7, modo: 'move'});
            await revisa({b2: 7, ve: {externa: 7}}, 'b2');
            const dice = JSON.parse(await nosbar('gnome', 'espacios'));
            espera(`la terminal dice ${JSON.stringify(dice.monitores)}`,
                dice.monitores?.length === 2 && dice.monitores[1].activo === 7 && dice.monitores[1].de === 6 && dice.monitores[1].a === 10);
            const wm = JSON.parse((await nosbar('dump', 'wm')).replace(/^[^{]*/, ''));
            espera(`dump wm dice ${JSON.stringify(wm.monitors)}`, wm.monitors?.[salidas[1]]?.active === 7 && wm.monitors?.[salidas[0]]?.active === 1);
            // Una regla o un guion, por su cuenta.
            win('a1').change_workspace_by_index(5, false);
            await revisa({a1: 6});
            win('b1').change_workspace_by_index(1, false);
            await revisa({b1: 2});
            win('a2').change_workspace_by_index(6, false);
            await revisa({a2: 7});
            // Mutter activa uno de la externa por su cuenta (una app de X11 pide su ventana).
            Main.activateWindow(win('a1'));
            await revisa({ve: {externa: 6}}, 'a1');
        },

        async 'las reglas'() {
            // Como auto-move-windows: la manda en cuanto nace. GNOME va con ella, si no es de una app que se
            // abrió antes de lo último que hizo el usuario. El mouse está en la externa.
            const conRegla = async (nombre, n) => {
                const id = global.display.connect('window-created', (_d, w) => {
                    global.display.disconnect(id);
                    w.change_workspace_by_index(n - 1, false);
                });
                orden(`abre ${nombre}`);
                await hasta(() => win(nombre));
                await T.z(400);
                const sigue = conFoco() === nombre;
                await revisa({[nombre]: n, ve: !sigue ? {} : n > 5 ? {externa: n} : {laptop: n}});
                await va(n);
                await revisa({ve: n > 5 ? {externa: n} : {laptop: n}}, nombre);
            };
            for (const mosaico of [true, false]) {
                modulo('Mosaico')._poner(mosaico);
                await cuatro();
                await conRegla('r1', 1);
                await conRegla('r7', 7);
                await conRegla('r3', 3);
                await conRegla('r6', 6);
                en(m0);
                await conRegla('r9', 9);
                await cerrarTodas();
                await base();
            }
        },

        async 'minimizada, cerrada y diálogos'() {
            await cuatro();
            win('b1').minimize();
            await T.z(400);
            delete suyo.b1;
            pasos++;
            await quieto();
            await va(7);
            await va(6);
            await quieto();
            espera('b1 ya no está minimizada', win('b1').minimized && !seVe(win('b1')));
            espera(`b2 tiene ${conFoco()}`, conFoco() === 'b2');
            win('b1').unminimize();
            await T.z(400);
            await revisa({b1: 6});
            await abre('dialogo', 'de=b2 ancho=420 alto=260');
            await revisa({dialogo: 6}, 'dialogo');
            await va(7);
            await revisa({ve: {externa: 7}}, 'nadie');
            await va(6);
            await revisa({ve: {externa: 6}}, 'dialogo');
            win('dialogo').delete(global.display.get_current_time_roundtrip());
            await hasta(() => !win('dialogo'));
            delete suyo.dialogo;
            await revisa({}, 'b2');
            // La que sigue es la de junto, no la última que se usó en la laptop.
            const quita = async (nombre, fn, foco) => {
                await va(1);
                await va(6);
                Main.activateWindow(win(nombre));
                await T.z(100);
                fn(win(nombre));
                await T.z(300);
                await quieto();
                espera(`al quitar ${nombre} el foco es de ${conFoco()} y no de ${foco}`, conFoco() === foco);
            };
            await quita('b1', w => w.minimize(), 'b2');
            await quita('b1', w => w.delete(global.display.get_current_time_roundtrip()), 'b2');
            delete suyo.b1;
            await quita('b2', w => w.delete(global.display.get_current_time_roundtrip()), 'nadie');
            delete suyo.b2;
            lugar = {};
            await revisa({}, 'nadie');
            await va(1);
            await revisa({}, 'a2');
        },

        async 'cuadro por cuadro'() {
            await cuatro();
            await va(7);
            await abre('c1');
            await revisa({c1: 7, ve: {externa: 7}}, 'c1');
            const cambios = [];
            const ids = ['b1', 'b2', 'c1'].map(n => [win(n), win(n).connect('size-changed', () => cambios.push(n))]);
            await vigila(externa, () => va(6));
            await revisa({ve: {externa: 6}}, 'b2');
            // Uno que interrumpe a otro.
            await vigila(externa, async () => {
                await va(7);
                T.combo(SUPER, DIGITO(6));
                await T.z(60);
                T.combo(SUPER, DIGITO(7));
            });
            await revisa({ve: {externa: 7}}, 'c1');
            ids.forEach(([w, id]) => w.disconnect(id));
            espera(`cambiaron de tamaño ${cambios}`, !cambios.length);
            await va(2);
            en(m0);
            await abre('d1');
            await revisa({d1: 2, ve: {laptop: 2}}, 'd1');
            await vigila(laptop, () => va(1));
            await revisa({ve: {laptop: 1}}, 'a2');
        },

        async 'el gesto y la rueda'() {
            await cuatro();
            await va(9);
            await abre('c1');
            await revisa({c1: 9, ve: {externa: 9}}, 'c1');
            en(m1);
            espera('el gesto no se salta los vacíos', await gesto(externa, -1) === 2);
            await revisa({ve: {externa: 6}}, 'b2');
            await gesto(externa, -1);
            await revisa({});
            await vigila(externa, () => gesto(externa, 1));
            await revisa({ve: {externa: 9}}, 'c1');
            await gesto(externa, 1);
            await revisa({}, 'c1');
            en(m0);
            espera('en la laptop el gesto tiene otras paradas', await gesto(laptop, 1) === 1);
            await revisa({});
            // La rueda sobre los espacios de cada barra (arriba), esté donde esté el usuario.
            const rueda = async (m, sube) => {
                T.move(m.x + 110, m.y + 22);
                await T.z(250);
                T.wheel(sube);
                await T.z(400);
            };
            await rueda(m1, false);
            await revisa({ve: {externa: 10}}, 'nadie');
            await rueda(m1, false);
            await revisa({});
            await rueda(m0, true);
            await revisa({});
            await rueda(m0, false);
            await revisa({ve: {laptop: 2}}, 'nadie');
            await rueda(m1, true);
            await revisa({ve: {externa: 9}}, 'c1');
            en(m0);
            await va(3);
            await abre('d1');
            await revisa({d1: 3, ve: {laptop: 3}}, 'd1');
            await gesto(laptop, -1);
            await revisa({ve: {laptop: 1}}, 'a2');
        },

        async 'Alt+Tab, el dock y la vista de actividades'() {
            await cuatro();
            await va(8);
            await abre('c1');
            await va(2);
            await revisa({c1: 8, ve: {externa: 8, laptop: 2}}, 'nadie');
            const lista = ws => global.display.get_tab_list(Meta.TabList.NORMAL_ALL, ws).map(w => w.get_title()).sort().join();
            const activo = () => global.workspace_manager.get_active_workspace();
            espera(`en Alt+Tab de éste salen ${lista(activo())}`, lista(activo()) === 'c1');
            espera(`en Alt+Tab de todos salen ${lista(null)}`, lista(null) === 'a1,a2,b1,b2,c1');
            // Escoger ahí, o en el dock, una escondida de cada monitor.
            Main.activateWindow(win('b1'));
            await revisa({ve: {externa: 6}}, 'b1');
            Main.activateWindow(win('a1'));
            await revisa({ve: {laptop: 1}}, 'a1');
            await va(8);
            await revisa({ve: {externa: 8}}, 'c1');

            const estaba = ext().settings.get_boolean('vista');
            await nosbar('settings', 'set', 'windows.overview', 'on');
            await T.z(300);
            Main.overview.show();
            await hasta(() => Main.overview._shown && !Main.overview._animationInProgress);
            await T.z(300);
            const vistas = Main.overview._overview.controls._workspacesDisplay._workspacesViews;
            const hay = w => w._windows.map(v => v.metaWindow.get_title()).sort().join();
            const [suya, otra] = [vistas[laptop], vistas[externa]];
            espera(`en la vista de la laptop salen ${hay(suya._workspaces[0])}`, hay(suya._workspaces[0]) === 'a1,a2');
            const deOtra = (otra._workspacesView ?? otra)._workspace;
            espera(`en la vista de la externa salen ${hay(deOtra)}`, hay(deOtra) === 'c1');
            await foto('vista');
            Main.overview.hide();
            await hasta(() => !Main.overview.visible);
            await nosbar('settings', 'set', 'windows.overview', estaba ? 'on' : 'off');
            await revisa({}, 'c1');
        },

        async 'Super+Tab'() {
            await cuatro();
            await va(8);
            await abre('c1');
            await revisa({c1: 8, ve: {externa: 8}}, 'c1');
            const hay = () => modulo('Cambiador')._panel?._vistas.map(v => v.espacio.index() + 1).join();
            await nosbar('gnome', 'cambiador');
            await hasta(() => hay());
            await T.z(250);
            espera(`en la externa salen ${hay()}`, hay() === '6,8');
            await foto('cambiador-externa');
            await tecla(DIGITO(6));
            await revisa({ve: {externa: 6}}, 'b2');
            await va(2);
            await revisa({ve: {laptop: 2}}, 'nadie');
            await nosbar('gnome', 'cambiador');
            await hasta(() => hay());
            espera(`en la laptop salen ${hay()}`, hay() === '1,2');
            await tecla(DIGITO(8));
            await revisa({ve: {externa: 8}}, 'c1');
            await tecla(SUPER, TAB);
            await hasta(() => hay());
            await tecla(ESC);
            await revisa({});
        },

        async 'llevarla con el mouse y con las flechas'() {
            await cuatro();
            const arrastra = async (nombre, x, y) => {
                const r = win(nombre).get_frame_rect();
                T.move(r.x + r.width / 2, r.y + 18);
                await T.z(150);
                T.press();
                for (let i = 1; i <= 16; i++) {
                    T.move(r.x + r.width / 2 + (x - r.x - r.width / 2) * (i / 16) ** 2, r.y + 18 + (y - r.y) * (i / 16) ** 2);
                    await T.z(20);
                }
                await T.z(300);
                T.release();
                await T.z(80);
            };
            // Después de las teclas de mentiras una de X11 ya no se deja arrastrar, tampoco sin esto.
            if (x11) {
                Main.activateWindow(win('a2'));
                await tecla(SUPER, SHIFT, Clutter.KEY_Right);
            } else {
                await arrastra('a2', m1.x + m1.width - 60, m1.y + 400);
            }
            await revisa({a2: 6}, 'a2');
            await tecla(SUPER, SHIFT, Clutter.KEY_Left);
            await quieto();
            for (let i = 0; i < 3 && win('a2').get_monitor() !== laptop; i++)
                await tecla(SUPER, SHIFT, Clutter.KEY_Left);
            await revisa({a2: 1}, 'a2');
            await va(7);
            await revisa({ve: {externa: 7}}, 'nadie');
            await va(1);
            await tecla(SUPER, SHIFT, Clutter.KEY_Right);
            await revisa({a2: 7});
            await va(6);
            await revisa({ve: {externa: 6}});
        },

        async 'cambia la barra y no caben'() {
            await cuatro();
            await va(3);
            // Más altas que la laptop con la barra arriba. Si en la externa caben, Mutter las empuja para allá y
            // no hay cómo regresarlas, pero siguen siendo del 3.
            await nosbar('settings', 'set', 'bar.position', 'left');
            await T.z(1200);
            const alto = Main.layoutManager.getWorkAreaForMonitor(laptop).height;
            await abre('alta', `min=600x${alto - 60}`);
            await abre('alta2', `min=600x${alto - 60}`);
            lugar = {};
            await revisa({alta: 3, alta2: 3, ve: {laptop: 3}}, 'alta2');
            await nosbar('settings', 'set', 'bar.position', 'top');
            await T.z(3000);
            lugar = {};
            await revisa({}, 'alta2', {donde: false});
            await va(1);
            await revisa({ve: {laptop: 1}}, 'a2', {donde: false});
            await va(3);
            await revisa({ve: {laptop: 3}}, null, {donde: false});
        },

        async 'con las teclas de GNOME'() {
            // Sin el mosaico, Shift+Super+flecha es de Mutter.
            modulo('Mosaico')._poner(false);
            await T.z(300);
            await cuatro();
            await va(1);
            await tecla(SUPER, SHIFT, Clutter.KEY_Right);
            await T.z(400);
            await revisa({a2: 6}, 'a2');
            await tecla(SUPER, SHIFT, Clutter.KEY_Left);
            await T.z(400);
            await revisa({a2: 1}, 'a2');
            // El menú de la ventana.
            win('a1').move_to_monitor(externa);
            await T.z(400);
            await revisa({a1: 6});
        },

        async 'pantalla completa'() {
            await cuatro();
            win('b2').make_fullscreen();
            await T.z(700);
            const llena = () => global.display.get_monitor_in_fullscreen(externa);
            espera('la externa no dice pantalla completa', await hasta(llena, 1000));
            await va(7);
            await hasta(() => !llena(), 1000);
            espera('sigue diciendo pantalla completa', !llena());
            const barra = () => ext().ventanas.mias.filter(([, d]) => d.role === 'bar' && d.out === salidas[1]).length;
            espera(`hay ${barra()} barras en la externa`, barra() > 0);
            await va(6);
            espera('al volver no está en pantalla completa', await hasta(llena, 1000));
            win('b2').unmake_fullscreen();
            await T.z(600);
            lugar = {};
            await revisa({ve: {externa: 6}});
        },

        async 'desconectar y conectar'() {
            await cuatro();
            await va(7);
            await abre('c1');
            await abre('c2');
            await va(8);
            await abre('e1');
            await va(7);
            await va(2);
            en(m0);
            await abre('d1');
            await revisa({c1: 7, c2: 7, e1: 8, d1: 2, ve: {externa: 7, laptop: 2}}, 'd1');
            const antes = JSON.stringify(lugar);
            for (let vuelta = 0; vuelta < 2; vuelta++) {
                await pon(...una(salidas[0]));
                await quieto();
                pasos++;
                for (const [n, k] of Object.entries(suyo)) {
                    const w = win(n);
                    espera(`sin la externa ${n} está en el ${w.get_workspace().index() + 1} y no en el ${k}`,
                        !w.is_on_all_workspaces() && w.get_workspace().index() + 1 === k && w.get_monitor() === 0);
                    espera(`sin la externa ${n} ${seVe(w) ? 'se ve' : 'no se ve'}`, seVe(w) === (k === 2));
                }
                await va(7);
                await quieto();
                espera('el 7 no se ve en la laptop', seVe(win('c1')) && seVe(win('c2')) && !seVe(win('d1')) && win('c1').get_monitor() === 0);
                if (!vuelta)
                    await foto('sin-la-externa-7');
                await va(2);
                await quieto();
                await pon(...dos);
                await T.z(1600);
                await revisa({}, null);
                espera(`no regresaron igual: ${JSON.stringify(lugar)} y era ${antes}`, JSON.stringify(lugar) === antes);
            }
            // Se queda en uno de la externa, y se abre y se cierra algo mientras.
            await pon(...una(salidas[0]));
            await va(8);
            en({x: 0, y: 0, width: 2000, height: 1000});
            await abre('n1');
            win('c2').delete(global.display.get_current_time_roundtrip());
            await hasta(() => !win('c2'));
            delete suyo.c2;
            await quieto();
            await pon(...dos);
            await T.z(1600);
            await revisa({n1: 8, ve: {externa: 8, laptop: 2}});
            await va(7);
            await revisa({ve: {externa: 7}}, 'c1');
            await va(1);
            await revisa({ve: {laptop: 1}});
        },

        async 'sin mosaico'() {
            modulo('Mosaico')._poner(false);
            await cuatro();
            await manda(8);
            await revisa({b2: 8, ve: {externa: 8}}, 'b2');
            await va(6);
            await revisa({ve: {externa: 6}}, 'b1');
            await manda(2);
            await revisa({b1: 2, ve: {laptop: 2}}, 'b1');
            // El mouse sigue en la laptop: sale donde se llegó con el teclado.
            en(m0);
            await T.z(100);
            await va(9);
            await abre('s1');
            await revisa({s1: 9, ve: {externa: 9}}, 's1');
            const antes = {...lugar};
            await pon(...una(salidas[0]));
            await pon(...dos);
            await T.z(1600);
            await revisa({}, null, {quietas: false});
            await va(8);
            lugar = {};
            await revisa({ve: {externa: 8}}, 'b2');
            // Mutter la acomoda en proporción de ida y de vuelta: se puede correr un pixel.
            const [x, y] = [lugar, antes].map(l => l.b2.r.split(/[ ,x]/).map(Number));
            espera(`b2 no regresó: ${lugar.b2.r} y era ${antes.b2.r}`, x.every((v, i) => Math.abs(v - y[i]) < 3));
        },

        async 'al azar'() {
            const azar = n => Math.floor(T.GLib.random_double() * n);
            await cuatro();
            let aqui = 'externa', cuenta = 0;
            for (let vuelta = 0; vuelta < 45; vuelta++) {
                const n = 1 + azar(10);
                const de = n > 5 ? 'externa' : 'laptop';
                const foco = conFoco();
                const que = azar(8);
                hechos.push(`${['va', 'va', 'manda', 'abre', 'cierra', 'regla', 'teclas seguidas', 'pantallas'][que]} ${n} ${foco}`);
                if (que < 2) {
                    await va(n);
                    aqui = de;
                    await revisa({ve: {[de]: n}}, null, {quietas: false});
                } else if (que === 2 && foco !== 'nadie') {
                    await manda(n);
                    aqui = de;
                    await revisa({[foco]: n, ve: {[de]: n}}, foco, {quietas: false});
                } else if (que === 3 && Object.keys(suyo).length < 9) {
                    await va(visto[aqui]);
                    const nombre = `z${++cuenta}`;
                    await abre(nombre);
                    await revisa({[nombre]: visto[aqui]}, nombre, {quietas: false});
                } else if (que === 4 && foco !== 'nadie' && Object.keys(suyo).length > 2) {
                    win(foco).delete(global.display.get_current_time_roundtrip());
                    await hasta(() => !win(foco));
                    delete suyo[foco];
                    await revisa({}, null, {quietas: false});
                    espera(`el foco se fue a ${conFoco()}`, conFoco() === 'nadie' || suyo[conFoco()] === suyo[foco] || Object.values(visto).includes(suyo[conFoco()]));
                } else if (que === 5) {
                    const cuales = Object.keys(suyo);
                    const cual = cuales[azar(cuales.length)];
                    win(cual).change_workspace_by_index(n - 1, false);
                    await T.z(100);
                    await revisa({[cual]: n}, null, {quietas: false});
                } else if (que === 6) {
                    for (let i = 0; i < 4; i++) {
                        const k = 1 + azar(10);
                        T.combo(SUPER, DIGITO(k));
                        await T.z(azar(120));
                        aqui = k > 5 ? 'externa' : 'laptop';
                        visto[aqui] = k;
                    }
                    await revisa({}, null, {quietas: false});
                } else if (que === 7 && azar(2)) {
                    await pon(...una(salidas[0]));
                    await quieto();
                    for (const [nombre, k] of Object.entries(suyo))
                        espera(`sin la externa ${nombre} está en el ${win(nombre).get_workspace().index() + 1} y no en el ${k}`, win(nombre).get_workspace().index() + 1 === k);
                    await pon(...dos);
                    await T.z(1600);
                    await revisa({}, null, {quietas: false});
                }
                if (errores.length) {
                    mal(`después de: ${hechos.slice(-6).join(' > ')}`);
                    break;
                }
            }
        },

        async 'apagar y prender'() {
            await cuatro();
            await va(7);
            await abre('c1');
            await revisa({c1: 7, ve: {externa: 7}}, 'c1');
            const mutter = new Gio.Settings({schema_id: 'org.gnome.mutter'});
            await nosbar('settings', 'set', 'workspaces.split', 'off');
            await T.z(600);
            await quieto();
            pasos++;
            espera('no se regresó workspaces-only-on-primary', mutter.get_boolean('workspaces-only-on-primary'));
            espera('sigue prendido', !ext().reparto.activo && !modulo('Espacios')._leer().monitores);
            for (const n of ['b1', 'b2', 'c1'])
                espera(`${n} no está en todos`, win(n).is_on_all_workspaces() && seVe(win(n)) && win(n).get_monitor() === externa);
            await va(7);
            await T.z(400);
            espera('el 7 no es de la laptop', global.workspace_manager.get_active_workspace_index() === 6 && !seVe(win('a1')) && seVe(win('b1')));
            await va(1);
            await T.z(400);
            await nosbar('settings', 'set', 'workspaces.split', 'on');
            await T.z(600);
            // Cuando se prende, las que ya estaban en la externa son del que enseña.
            await revisa({b1: 7, b2: 7, c1: 7, ve: {laptop: 1, externa: 7}}, null, {quietas: false});
            espera('no se pidió workspaces-only-on-primary', !mutter.get_boolean('workspaces-only-on-primary'));
        },
    };

    const mosaico = !!modulo('Mosaico')._fichas;
    // Para la rueda: la barra arriba.
    await nosbar('settings', 'set', 'bar.position', 'top');
    for (const [nombre, fn] of Object.entries(guion)) {
        if (solo && !nombre.includes(solo))
            continue;
        paso = nombre;
        const antes = errores.length;
        modulo('Mosaico')._poner(true);
        await cerrarTodas();
        try {
            await base();
            await fn();
        } catch (e) {
            mal(`${e.message}\n${e.stack}`);
        }
        console.log(`driver: reparto: ${nombre}: ${errores.length === antes ? 'bien' : 'MAL'}`);
    }
    modulo('Mosaico')._poner(mosaico);
    await cerrarTodas();
    cliente.force_exit();
    return `${pasos} revisiones, ${errores.length} errores\n${errores.join('\n')}`;
}
