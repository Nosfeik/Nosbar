import * as Main from 'resource:///org/gnome/shell/ui/main.js';

// Volumen, micrófono, brillo y lo demás que la shell avisa abajo de la pantalla: lo dibuja la
// barra. Las teclas siguen siendo de GNOME, aquí solo cambia quién lo pinta.
//
// Aviso 'osd': {icono, texto, nivel, max} (nivel y max de 0 a 1 o más, o null) o {fuera: true}.
export default class Osd {
    constructor(ext) {
        this._ext = ext;
        const {puente} = ext;
        this._osd = Main.osdWindowManager;
        puente.atender('osd.listo', () => this._tapar());
        puente.connectObject('murio', () => this._destapar(), this);
    }

    destroy() {
        this._destapar();
        this._ext.puente.dejar('osd.listo');
        this._ext.puente.disconnectObject(this);
        this._ext = null;
    }

    // showOne pasa por show, así que con estas tres basta.
    _tapar() {
        const poner = (nombre, fn) => {
            this._osd[nombre] = (...args) => {
                // En el candado no se ven las ventanas de la barra.
                if (Main.sessionMode.isLocked)
                    Object.getPrototypeOf(this._osd)[nombre].apply(this._osd, args);
                else
                    fn(...args);
            };
        };
        poner('showAll', (icono, texto, nivel, max) => this._decir(icono, texto, nivel, max));
        poner('show', (icono, texto, niveles) => {
            const {level, maxLevel} = Object.values(niveles)[0] ?? {};
            this._decir(icono, texto, level, maxLevel);
        });
        poner('hideAll', () => this._ext.puente.avisar('osd', {fuera: true}));
    }

    _destapar() {
        for (const nombre of ['showAll', 'show', 'hideAll'])
            delete this._osd[nombre];
    }

    _decir(icono, texto, nivel, max) {
        this._ext.puente.avisar('osd', {
            icono: icono?.get_names?.()[0] ?? '',
            texto: texto ?? '',
            nivel: nivel ?? null,
            max: max > 0 ? max : 1,
        });
    }
}
