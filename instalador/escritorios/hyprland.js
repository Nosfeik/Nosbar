// nosbar en Hyprland: lo que hace hyprland/instalar.sh. Es otra sesión, así que se puede instalar desde
// cualquiera, y para verla hay que salir de la que esté abierta y escogerla al entrar.
import GLib from 'gi://GLib';

const guion = (raiz, cual) => `${raiz}/hyprland/${cual}.sh`;
const ACCESO = 'hyprland-nosbar.desktop';

// Cómo se cierra la sesión de ahora.
const SALIR = {
    GNOME: ['gnome-session-quit', '--logout'],
    Hyprland: ['hyprctl', 'dispatch', 'hl.dsp.exit()'],
};

export default {
    id: 'hyprland',
    nombre: 'Hyprland',
    esta: () => !!GLib.find_program_in_path('Hyprland'),
    detecta: entorno => (entorno('XDG_CURRENT_DESKTOP') ?? '').split(':').includes('Hyprland'),
    sinPreferencia: 'oscuro',

    revisar: raiz => ({argv: [guion(raiz, 'instalar'), '--revisar']}),
    // Posición, acento e idioma los pregunta la barra la primera vez (views/welcome.rs), que nada más se ve
    // si todavía no hay settings.toml: aquí no se escribe ninguno.
    ajustes: {},
    instalar: (raiz, {ajustes}) => ({
        argv: [guion(raiz, 'instalar'), ...ajustes.map(([k, v]) => `--ajuste=${k}=${v}`)],
    }),
    desinstalar: raiz => ({argv: [guion(raiz, 'desinstalar')]}),

    pasos: {
        sesion: ['Sesión', 'Session'],
        ventanas: ['Ventanas', 'Windows'],
    },
    version: ['necesita la 0.57', 'needs 0.57'],
    ultimo(como) {
        if (como === 'sesion') {
            const [, argv] = Object.entries(SALIR).find(([d]) => (GLib.getenv('XDG_CURRENT_DESKTOP') ?? '').split(':').includes(d)) ?? [];
            return argv ? {nombre: ['Cerrar sesión', 'Log out'], icono: 'salir', argv} : null;
        }
        // La lista de sesiones es del sistema: aquí sí se pide la contraseña.
        return como === 'entrada' ? {
            nombre: ['Agregar al inicio de sesión', 'Add to login screen'], icono: 'sistema',
            argv: ['pkexec', 'install', '-Dm644', `${GLib.get_home_dir()}/.local/lib/nosbar/${ACCESO}`, `/usr/share/wayland-sessions/${ACCESO}`],
        } : null;
    },
};
