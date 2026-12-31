// El guion del modo mosaico: corre adentro de la sesión de pruebas (lo carga scripts/dev/gnome/mosaico).
// Después de cada paso revisa que nada se encime, que nada se salga del área y que no queden huecos.
import Clutter from 'gi://Clutter';
import Gio from 'gi://Gio';
import Meta from 'gi://Meta';
import St from 'gi://St';

import * as Main from 'resource:///org/gnome/shell/ui/main.js';

const {T} = globalThis;
const aqui = Gio.File.new_for_uri(import.meta.url).get_parent().get_path();
const ext = () => Main.extensionManager.lookup('nosbar@nosfeik').stateObj;
const mosaico = () => ext()._modulos.find(m => m.constructor.name === 'Mosaico');
const caja = r => `${r.x},${r.y} ${r.width}x${r.height}`;
const FUERA = ['izquierda', 'derecha', 'arriba', 'abajo'];
const {KEY_Super_L: SUPER, KEY_Shift_L: SHIFT, KEY_Control_L: CTRL} = Clutter;
const FLECHA = {izquierda: Clutter.KEY_Left, derecha: Clutter.KEY_Right, arriba: Clutter.KEY_Up, abajo: Clutter.KEY_Down};

export async function corre({wayland, x11, fotos, solo, semilla = 1}) {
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
    let pasos = 0;
    let azar = semilla;
    const dado = n => (azar = azar * 48271 % 2147483647) % n;

    const win = nombre => global.display.list_all_windows().find(w => w.get_title() === nombre);
    const ficha = nombre => mosaico()._fichas?.get(win(nombre));
    const hasta = async (fn, ms = 4000) => {
        for (let t = 0; t < ms; t += 25) {
            if (fn())
                return true;
            await T.z(25);
        }
        return false;
    };
    const mal = texto => errores.push(`${paso}: ${texto}`);
    const espera = (texto, bien) => bien || mal(texto);

    const abre = async (nombre, opciones = '') => {
        orden(`abre ${nombre} ${opciones}`);
        if (!await hasta(() => win(nombre)?.get_compositor_private()?.visible))
            mal(`no se abrió ${nombre}`);
    };
    const cierra = async nombre => {
        win(nombre)?.delete(global.display.get_current_time_roundtrip());
        await hasta(() => !win(nombre));
    };
    const quieto = async () => {
        const m = mosaico();
        await T.z(60);
        await hasta(() => !m._mudanza._van.size && !m._luego && !m._despues && !m._agarre);
        await hasta(() => !m._revisa && !m._luego && !m._mudanza._van.size);
        // Y las animaciones de GNOME.
        await hasta(() => global.get_window_actors().every(a => !a.get_transition('opacity') && !a.get_transition('scale-x')));
    };

    async function revisa(quienes = null) {
        pasos++;
        await quieto();
        const m = mosaico();
        const {_margen: margen} = m;
        const sep = margen.call(m);
        for (const l of m._lugares) {
            const medidas = m._medidas(l);
            if (!medidas)
                continue;
            const {area} = medidas;
            const son = l.arbol.ids.map(id => m._ficha(id)).filter(f => f && f.win.get_maximize_flags() === 0 && !f.win.is_fullscreen());
            const r = son.map(f => [f.win.get_title(), f.win.get_frame_rect()]);
            let suma = 0;
            for (const [n, a] of r) {
                if (a.x < area.x || a.y < area.y || a.x + a.width > area.x + area.width || a.y + a.height > area.y + area.height)
                    mal(`${n} se sale: ${caja(a)} de ${caja(area)}`);
                suma += (a.width + sep) * (a.height + sep);
                for (const [o, b] of r) {
                    if (n < o && a.x < b.x + b.width + sep && b.x < a.x + a.width + sep &&
                        a.y < b.y + b.height + sep && b.y < a.y + a.height + sep)
                        mal(`${n} y ${o} se enciman: ${caja(a)} / ${caja(b)}`);
                }
            }
            if (son.length === l.arbol.ids.length && suma !== (area.width + sep) * (area.height + sep))
                mal(`quedan huecos en ${l.salida}/${l.ws?.index() ?? '*'}: ${r.map(([n, a]) => `${n} ${caja(a)}`).join(' | ')}`);
        }
        for (const a of global.get_window_actors()) {
            if (a.translation_x || a.translation_y || a.scale_x !== 1 || a.has_clip || a.opacity !== 255)
                mal(`${a.meta_window.get_title()} se quedó movida: ${[a.translation_x, a.translation_y, a.scale_x, a.has_clip, a.opacity]}`);
        }
        if (quienes) {
            const hay = [...m._fichas.values()].filter(f => f.lugar).map(f => f.win.get_title()).sort().join();
            espera(`van ${hay}, no ${quienes}`, hay === quienes.split(',').sort().join());
        }
    }
    const foto = async nombre => {
        T.shot(`${fotos}/${nombre}.png`);
        await T.z(500);
    };
    const tecla = async (...ks) => {
        T.combo(...ks);
        await T.z(90);
    };
    const foco = async nombre => {
        win(nombre).activate(global.display.get_current_time_roundtrip());
        await hasta(() => global.display.focus_window === win(nombre));
    };
    const conFoco = () => global.display.focus_window?.get_title();
    const cerrarTodas = async () => {
        const quedan = () => global.display.list_all_windows().filter(w => !ext().ventanas.esMia(w));
        // Con una modal abierta GTK no cierra las demás: otra vuelta.
        for (let i = 0; i < 4 && quedan().length; i++) {
            quedan().forEach(w => w.delete(global.display.get_current_time_roundtrip()));
            await hasta(() => !quedan().length, 1000);
        }
        espera(`no se cerraron ${quedan().map(w => w.get_title())}`, !quedan().length);
        await quieto();
    };
    const medio = r => [r.x + r.width / 2, r.y + r.height / 2];
    const arrastra = async (nombre, x, y, {alto = 18, enseña = null} = {}) => {
        // En X11 el primer clic en una sin foco nada más la enfoca, también sin el mosaico.
        if (x11) {
            await foco(nombre);
            await T.z(200);
        }
        const r = win(nombre).get_frame_rect();
        const [x0, y0] = [r.x + r.width / 2, r.y + alto];
        T.move(x0, y0);
        await T.z(150);
        T.press();
        // Empieza despacio, como la mano.
        for (let i = 1; i <= 16; i++) {
            const p = (i / 16) ** 2;
            T.move(x0 + (x - x0) * p, y0 + (y - y0) * p);
            await T.z(20);
        }
        await T.z(300);
        if (enseña)
            await foto(enseña);
        T.release();
        await T.z(80);
    };

    const guion = {
        async 'abrir y cerrar de una en una'() {
            const van = [];
            for (let i = 1; i <= 8; i++) {
                await abre(`v${i}`);
                van.push(`v${i}`);
                await revisa(van.join());
                espera(`el foco no es de v${i}`, conFoco() === `v${i}`);
            }
            await foto('ocho');
            for (const n of ['v3', 'v8', 'v1', 'v5', 'v7', 'v2', 'v6']) {
                await cierra(n);
                van.splice(van.indexOf(n), 1);
                await revisa(van.join());
            }
        },

        async 'de golpe y con diálogos'() {
            for (let i = 1; i <= 6; i++)
                orden(`abre g${i}`);
            await abre('dialogo', 'de=g3 ancho=420 alto=260');
            await abre('modal', 'de=g2 modal=1 ancho=420 alto=260');
            await abre('fija', 'fija=1 min=500x320');
            await hasta(() => win('g6'));
            await revisa('g1,g2,g3,g4,g5,g6');
            const f = win('fija').get_frame_rect();
            const area = win('fija').get_work_area_current_monitor();
            const [[x, y], [cx, cy]] = [medio(f), medio(area)];
            espera(`la fija no quedó en medio: ${caja(f)}`, Math.abs(x - cx) < 3 && Math.abs(y - cy) < 3);
            await foto('de-golpe');
            await cierra('modal');
            for (const n of ['g1', 'g4', 'g6', 'g2', 'g5'])
                orden(`cierra ${n}`);
            await hasta(() => !win('g5'));
            await revisa('g3');
        },

        async 'la que no cabe flota y luego entra'() {
            for (let i = 1; i <= 3; i++)
                await abre(`c${i}`, 'min=1000x600');
            await abre('grande', 'min=1600x800');
            await revisa('c1,c2,c3');
            await foto('no-cabe');
            await cierra('c2');
            await cierra('c1');
            await revisa('c3,grande');
        },

        async 'con el teclado'() {
            for (let i = 1; i <= 4; i++)
                await abre(`t${i}`);
            await revisa('t1,t2,t3,t4');
            for (const [lado, a] of [['izquierda', 't3'], ['arriba', 't2'], ['izquierda', 't1'], ['derecha', 't2'], ['abajo', 't3']]) {
                await tecla(SUPER, FLECHA[lado]);
                espera(`a la ${lado} quedó ${conFoco()}, no ${a}`, conFoco() === a);
            }
            const era = win('t3').get_frame_rect();
            await tecla(SUPER, SHIFT, FLECHA.arriba);
            await revisa('t1,t2,t3,t4');
            espera('t3 no subió', win('t3').get_frame_rect().y < era.y && conFoco() === 't3');
            await tecla(SUPER, SHIFT, FLECHA.arriba);
            await revisa('t1,t2,t3,t4');
            espera('t3 no tomó toda la orilla', win('t3').get_frame_rect().width === ficha('t3').lugar.area.width);
            const antes = win('t3').get_frame_rect().height;
            for (let i = 0; i < 3; i++)
                await tecla(SUPER, CTRL, FLECHA.abajo);
            await revisa('t1,t2,t3,t4');
            espera(`t3 no creció: ${win('t3').get_frame_rect().height} de ${antes}`, win('t3').get_frame_rect().height > antes + 100);
            // Soltar y regresar.
            const donde = caja(win('t3').get_frame_rect());
            await tecla(SUPER, Clutter.KEY_t);
            await revisa('t1,t2,t4');
            await foto('suelta');
            await foco('t1');
            await T.z(100);
            const orden_ = global.display.sort_windows_by_stacking([win('t1'), win('t3')]);
            espera('la suelta quedó atrás', orden_[1] === win('t3'));
            await foco('t3');
            await tecla(SUPER, Clutter.KEY_t);
            await revisa('t1,t2,t3,t4');
            espera(`t3 no regresó a ${donde}`, caja(win('t3').get_frame_rect()) === donde);
        },

        async 'maximizada, pantalla completa y minimizada'() {
            for (let i = 1; i <= 3; i++)
                await abre(`m${i}`);
            await revisa('m1,m2,m3');
            const donde = caja(win('m2').get_frame_rect());
            await foco('m2');
            win('m2').maximize();
            await T.z(700);
            await foto('maximizada');
            await revisa('m1,m2,m3');
            win('m2').set_unmaximize_flags(Meta.MaximizeFlags.BOTH);
            await T.z(400);
            await revisa('m1,m2,m3');
            espera(`m2 no regresó de maximizada: ${caja(win('m2').get_frame_rect())}`, caja(win('m2').get_frame_rect()) === donde);
            win('m2').make_fullscreen();
            await T.z(700);
            await cierra('m3');
            await revisa('m1,m2');
            win('m2').unmake_fullscreen();
            await T.z(400);
            await revisa('m1,m2');
            espera('m2 sigue llena', !win('m2').is_fullscreen());
            win('m1').minimize();
            await T.z(400);
            await revisa('m2');
            win('m1').unminimize();
            await T.z(400);
            await revisa('m1,m2');
            // Con una maximizada, otra ventana la destapa.
            await foco('m1');
            win('m1').maximize();
            await T.z(600);
            await abre('m4');
            await T.z(300);
            await revisa('m1,m2,m4');
            espera('m1 sigue tapando', win('m1').get_maximize_flags() === 0);
        },

        async 'con el mouse'() {
            for (let i = 1; i <= 3; i++)
                await abre(`r${i}`);
            await revisa('r1,r2,r3');
            const [c1, c3] = [caja(win('r1').get_frame_rect()), caja(win('r3').get_frame_rect())];
            await arrastra('r1', ...medio(win('r3').get_frame_rect()), {enseña: 'cambia'});
            await revisa('r1,r2,r3');
            espera('r1 y r3 no cambiaron', caja(win('r1').get_frame_rect()) === c3 && caja(win('r3').get_frame_rect()) === c1);
            const r2 = win('r2').get_frame_rect();
            await arrastra('r3', r2.x + r2.width / 2, r2.y + 30, {enseña: 'arriba'});
            await revisa('r1,r2,r3');
            espera('r3 no quedó arriba de r2', win('r3').get_frame_rect().y < win('r2').get_frame_rect().y);
            // Sobre su propio lugar no pasa nada.
            const antes = caja(win('r3').get_frame_rect());
            const [x, y] = medio(win('r3').get_frame_rect());
            await arrastra('r3', x + 60, y);
            await revisa('r1,r2,r3');
            espera('r3 se movió de su lugar', caja(win('r3').get_frame_rect()) === antes);
            // Escape a medio camino.
            const r = win('r1').get_frame_rect();
            T.move(r.x + r.width / 2, r.y + 18);
            await T.z(120);
            T.press();
            for (let i = 1; i < 10; i++) {
                T.move(r.x + r.width / 2 - i * 40, r.y + 18 + i * 10);
                await T.z(20);
            }
            const era = caja(r);
            T.key(Clutter.KEY_Escape);
            await T.z(100);
            T.release();
            await revisa('r1,r2,r3');
            espera(`Escape la movió: ${caja(win('r1').get_frame_rect())} de ${era}`, caja(win('r1').get_frame_rect()) === era);
        },

        async 'jalar una orilla'() {
            for (let i = 1; i <= 3; i++)
                await abre(`j${i}`);
            await revisa('j1,j2,j3');
            const r = win('j1').get_frame_rect();
            const [x, y] = [r.x + r.width - 40, r.y + r.height / 2];
            T.move(x, y);
            await T.z(100);
            T.teclas(SUPER, true);
            await T.z(50);
            T.press(Clutter.BUTTON_SECONDARY);
            for (let i = 1; i <= 20; i++) {
                T.move(x - i * 15, y);
                await T.z(16);
            }
            await foto('jalando');
            T.release(Clutter.BUTTON_SECONDARY);
            T.teclas(SUPER, false);
            await revisa('j1,j2,j3');
            const q = win('j1').get_frame_rect();
            espera(`la orilla no llegó: ${caja(q)} de ${caja(r)}`, Math.abs(r.width - q.width - 300) < 20);
        },

        async 'espacios'() {
            for (let i = 1; i <= 4; i++)
                await abre(`e${i}`);
            await revisa('e1,e2,e3,e4');
            const ws = global.workspace_manager;
            win('e2').change_workspace_by_index(1, false);
            await revisa('e1,e2,e3,e4');
            espera('e2 no llena su espacio', win('e2').get_frame_rect().width === ficha('e2').lugar.area.width);
            Main.wm.actionMoveWindow(win('e3'), ws.get_workspace_by_index(1));
            await T.z(500);
            await revisa('e1,e2,e3,e4');
            await foto('espacio-2');
            for (let i = 0; i < 6; i++) {
                ws.get_workspace_by_index(i % 3).activate(global.display.get_current_time_roundtrip());
                await T.z(60);
            }
            ws.get_workspace_by_index(1).activate(global.display.get_current_time_roundtrip());
            await T.z(400);
            win('e2').stick();
            await revisa('e1,e3,e4');
            win('e2').unstick();
            await revisa('e1,e2,e3,e4');
            win('e2').make_above();
            await revisa('e1,e3,e4');
            win('e2').unmake_above();
            await revisa('e1,e2,e3,e4');
            ws.get_workspace_by_index(0).activate(global.display.get_current_time_roundtrip());
            await T.z(400);
        },

        async 'prender y apagar'() {
            mosaico()._poner(false);
            espera('siguen las teclas', !ext().settings.get_string('mosaico-prestado'));
            await abre('p1', 'ancho=900 alto=700');
            await abre('p2', 'ancho=640 alto=480');
            await abre('p3', 'ancho=1200 alto=800');
            await abre('fija', 'fija=1 min=300x200');
            win('p3').maximize();
            await T.z(600);
            const lugares = () => ['p1', 'p2', 'p3', 'fija'].map(n => `${n} ${caja(win(n).get_frame_rect())} ${win(n).get_maximize_flags()}`).join(' | ');
            const antes = lugares();
            for (let i = 0; i < 4; i++) {
                mosaico()._poner(true);
                await revisa('p1,p2,p3');
                if (!i)
                    await foto('prendido');
                mosaico()._poner(false);
                await T.z(700);
                espera(`no quedó como estaba: ${lugares()} y era ${antes}`, lugares() === antes);
            }
            for (const veces of [8, 7]) {
                for (let i = 0; i < veces; i++) {
                    mosaico()._poner(i % 2 === 0);
                    await T.z(dado(4) * 15);
                }
                if (veces % 2) {
                    await revisa('p1,p2,p3');
                } else {
                    await T.z(900);
                    espera(`de golpe no quedó como estaba: ${lugares()} y era ${antes}`, lugares() === antes);
                }
            }
        },

        async 'video flotante, título tarde y ventana lenta'() {
            await abre('a1');
            orden('abre pip titulo=Picture-in-Picture ancho=480 alto=270');
            await hasta(() => win('Picture-in-Picture')?.get_compositor_private()?.visible);
            await abre('lenta', 'tarda=120');
            await abre('a2');
            await revisa('a1,a2,lenta');
        },

        // Por Rust, como el usuario: la tecla lo prende y lo apaga.
        async 'con su atajo'() {
            await abre('v1');
            const hay = [];
            for (let i = 0; i < 4; i++) {
                await tecla(SUPER, Clutter.KEY_y);
                await T.z(700);
                hay.push(!!mosaico()._fichas);
            }
            // Al empezar Rust puede creer que está apagado: lo prendió el guion.
            espera(`Super+Y no alterna: ${hay}`, hay[1] !== hay[2] && hay[2] !== hay[3]);
            if (hay[3])
                await tecla(SUPER, Clutter.KEY_y);
            await hasta(() => !mosaico()._fichas);
        },

        // Un dock que aparece en cada orilla: nadie cambia de lugar ni de monitor.
        async 'cambia el área'() {
            const [m] = Main.layoutManager.monitors;
            const {aspecto} = ext();
            const {radio, margen, titulos} = aspecto;
            for (let i = 1; i <= 4; i++)
                await abre(`w${i}`);
            const orden4 = () => mosaico()._lugares.map(l => `${l.salida} ${l.arbol.ids}`).join();
            for (const m2 of [0, 8, 24]) {
                aspecto._poner({radio, margen: m2, titulos});
                await T.z(100);
                await revisa('w1,w2,w3,w4');
                const antes = orden4();
                for (const [x, y, width, height] of [[0, m.height - 80, m.width, 80], [0, 0, m.width, 110], [0, 0, 90, m.height], [m.width - 90, 0, 90, m.height]]) {
                    const dock = new St.Widget({x: m.x + x, y: m.y + y, width, height, reactive: true});
                    Main.layoutManager.addTopChrome(dock, {affectsStruts: true});
                    for (const pone of [true, false]) {
                        if (!pone)
                            dock.destroy();
                        await T.z(100);
                        await revisa('w1,w2,w3,w4');
                        espera(`con ${m2} y ${[x, y]} quedó ${orden4()} y era ${antes}`, orden4() === antes);
                    }
                }
            }
            aspecto._poner({radio, margen, titulos});
        },

        async 'pantallas'() {
            const {monitors} = Main.layoutManager;
            const salidas = monitors.map(m => ext().ventanas.conector(m.index));
            const pon = async (...args) => {
                const p = Gio.Subprocess.new(['gdctl', 'set', ...args], Gio.SubprocessFlags.STDERR_PIPE);
                const mensaje = await new Promise(bien => p.communicate_utf8_async(null, null, (o, r) => bien(o.communicate_utf8_finish(r)[2])));
                espera(`gdctl: ${mensaje}`, p.get_successful());
                await T.z(700);
            };
            const una = (salida, ...mas) => ['--logical-monitor', '--primary', ...mas, '--monitor', salida];
            for (let i = 1; i <= 3; i++)
                await abre(`s${i}`);
            const donde = () => ['s1', 's2', 's3', 's4', 's5'].filter(n => win(n)).map(n => `${n} ${win(n).get_monitor()} ${caja(win(n).get_frame_rect())}`).join(' | ');
            await revisa('s1,s2,s3');
            const antes = donde();
            await pon(...una(salidas[0], '--scale', '1.25'), ...(salidas[1] ? ['--logical-monitor', '--right-of', salidas[0], '--monitor', salidas[1]] : []));
            await revisa('s1,s2,s3');
            await foto('escala');
            const todas = [...una(salidas[0], '--scale', '1'), ...(salidas[1] ? ['--logical-monitor', '--right-of', salidas[0], '--monitor', salidas[1]] : [])];
            await pon(...todas);
            await revisa('s1,s2,s3');
            espera(`no quedó como estaba tras la escala: ${donde()} y era ${antes}`, donde() === antes);
            if (!salidas[1])
                return;
            // Con el teclado, a la orilla y al otro monitor.
            await foco('s3');
            await tecla(SUPER, SHIFT, FLECHA.derecha);
            await revisa('s1,s2,s3');
            espera(`s3 no pasó: ${donde()}`, win('s3').get_monitor() === 1);
            await foco('s2');
            await tecla(SUPER, FLECHA.derecha);
            espera(`el foco no pasó: ${conFoco()}`, conFoco() === 's3');
            // La nueva sale donde quedó el foco.
            await abre('s4');
            await revisa('s1,s2,s3,s4');
            espera(`s4 no salió con el foco: ${donde()}`, win('s4').get_monitor() === 1);
            // Con el mouse, de un monitor a otro.
            await arrastra('s1', ...medio(win('s4').get_frame_rect()), {enseña: 'otro-monitor'});
            await revisa('s1,s2,s3,s4');
            espera(`s1 y s4 no cambiaron de monitor: ${donde()}`, win('s1').get_monitor() === 1 && win('s4').get_monitor() === 0);
            await arrastra('s2', monitors[1].x + monitors[1].width - 40, 500);
            await revisa('s1,s2,s3,s4');
            espera(`s2 no pasó: ${donde()}`, win('s2').get_monitor() === 1);
            await foto('dos-monitores');
            // En el segundo monitor no hay espacios: ahí se quedan.
            global.workspace_manager.get_workspace_by_index(1).activate(global.display.get_current_time_roundtrip());
            await T.z(500);
            await revisa('s1,s2,s3,s4');
            global.workspace_manager.get_workspace_by_index(0).activate(global.display.get_current_time_roundtrip());
            await T.z(500);
            const dos = donde();
            for (let i = 0; i < 2; i++) {
                await pon(...una(salidas[0]));
                await revisa('s1,s2,s3,s4');
                if (!i)
                    await foto('uno-menos');
                await pon(...todas);
                await T.z(500);
                await revisa('s1,s2,s3,s4');
                espera(`no regresaron: ${donde()} y era ${dos}`, donde() === dos);
            }
            // Se va el principal: el otro toma su lugar, con sus espacios.
            for (let i = 0; i < 2; i++) {
                await pon(...una(salidas[1]));
                await revisa('s1,s2,s3,s4');
                if (!i)
                    await foto('sin-el-principal');
                await pon(...todas);
                await T.z(500);
                await revisa('s1,s2,s3,s4');
                espera(`no regresaron al principal: ${donde()} y era ${dos}`, donde() === dos);
            }
            // Se cierra una mientras no está su monitor.
            await pon(...una(salidas[0]));
            await cierra('s3');
            await abre('s5');
            await revisa('s1,s2,s4,s5');
            await pon(...todas);
            await T.z(500);
            await revisa('s1,s2,s4,s5');
        },

        async 'al azar'() {
            let n = 0;
            const van = [];
            for (let i = 0; i < 60; i++) {
                const una = van[dado(van.length || 1)];
                const que = van.length ? dado(9) : 0;
                if (que < 3 && van.length < 8) {
                    van.push(`z${++n}`);
                    orden(`abre z${n} ${dado(4) === 0 ? `min=${300 + dado(500)}x${200 + dado(300)}` : ''}`);
                    await hasta(() => win(`z${n}`)?.get_compositor_private()?.visible);
                } else if (que === 3 || que < 3) {
                    van.splice(van.indexOf(una), 1);
                    orden(`cierra ${una}`);
                } else if (que === 4) {
                    await foco(una);
                } else if (que === 5) {
                    await tecla(SUPER, FLECHA[FUERA[dado(4)]]);
                } else if (que === 6) {
                    await tecla(SUPER, SHIFT, FLECHA[FUERA[dado(4)]]);
                } else if (que === 7) {
                    await tecla(SUPER, CTRL, FLECHA[FUERA[dado(4)]]);
                } else if (dado(2)) {
                    await foco(una);
                    await tecla(SUPER, Clutter.KEY_t);
                } else {
                    win(una)?.[win(una).minimized ? 'unminimize' : 'minimize']();
                }
                await T.z(dado(4) * 60);
                if (i % 5 === 4)
                    await revisa();
            }
        },
    };

    for (const [nombre, fn] of Object.entries(guion)) {
        if (solo && !nombre.includes(solo))
            continue;
        paso = nombre;
        const antes = errores.length;
        global.workspace_manager.get_workspace_by_index(0).activate(global.display.get_current_time_roundtrip());
        T.move(1200 + pasos % 50, 500);
        mosaico()._poner(true);
        await cerrarTodas();
        try {
            await fn();
        } catch (e) {
            mal(`${e.message}\n${e.stack}`);
        }
        console.log(`driver: mosaico: ${nombre}: ${errores.length === antes ? 'bien' : 'MAL'}`);
    }
    await cerrarTodas();
    cliente.force_exit();
    return `${pasos} revisiones, ${errores.length} errores\n${errores.join('\n')}`;
}
