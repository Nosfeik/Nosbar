// nosbar en GNOME: lo que hace gnome/instalar.sh, y cerrar sesión, porque GNOME nada más busca
// extensiones nuevas al empezar.
import GLib from 'gi://GLib';

export default {
    id: 'gnome',
    nombre: 'GNOME',
    esta: () => !!GLib.find_program_in_path('gnome-shell'),
    detecta: entorno => (entorno('XDG_CURRENT_DESKTOP') ?? '').split(':').includes('GNOME'),
    // Sin escoger, GNOME es claro.
    sinPreferencia: 'claro',

    revisar: raiz => ({argv: [`${raiz}/gnome/instalar.sh`, '--revisar']}),
    // Posición, acento e idioma los pregunta la barra la primera vez (views/welcome.rs), que nada más se ve
    // si todavía no hay settings.toml: aquí no se escribe ninguno.
    ajustes: {},
    // De quién se quedan las teclas que chocan.
    atajos: 'GNOME',
    instalar: (raiz, {ajustes, atajos}) => ({
        argv: [`${raiz}/gnome/instalar.sh`, ...atajos ? [] : ['--sin-atajos'], ...ajustes.map(([k, v]) => `--ajuste=${k}=${v}`)],
    }),
    desinstalar: raiz => ({argv: [`${raiz}/gnome/desinstalar.sh`]}),

    pasos: {
        extension: ['Extensión', 'Extension'],
        ventanas: ['Ventanas', 'Windows'],
    },
    version: ['no va a cargar', "won't load"],
    avisos: {
        extensiones: ['Las extensiones de GNOME están apagadas', 'GNOME extensions are turned off'],
        otra: ['También la arranca', 'Also started by'],
    },
    // Lo que falta para verla, según cómo terminó el guion.
    ultimo: como => como === 'sesion' ? {
        nombre: ['Cerrar sesión', 'Log out'], icono: 'salir', argv: ['gnome-session-quit', '--logout'],
    } : null,
};
