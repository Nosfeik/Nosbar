// Los textos de la ventana, en español y en inglés. Los de cada escritorio van en su módulo.
import GLib from 'gi://GLib';

const TEXTOS = {
    instalar: ['Instalar', 'Install'],
    actualizar: ['Actualizar', 'Update'],
    desinstalar: ['Desinstalar', 'Uninstall'],
    seguro: ['¿Desinstalar?', 'Uninstall?'],
    sigue: ['Seguir', 'Continue'],
    atras: ['Atrás', 'Back'],
    cerrar: ['Cerrar', 'Close'],
    revision: ['Revisión', 'Checks'],
    falta: ['Falta', 'Missing'],
    otra: ['Revisar otra vez', 'Check again'],
    opciones: ['Opciones', 'Options'],
    posicion: ['Posición', 'Position'],
    top: ['Arriba', 'Top'],
    left: ['Izquierda', 'Left'],
    right: ['Derecha', 'Right'],
    acento: ['Acento', 'Accent'],
    atajos: ['Atajos', 'Shortcuts'],
    instalando: ['Instalando', 'Installing'],
    actualizando: ['Actualizando', 'Updating'],
    desinstalando: ['Desinstalando', 'Uninstalling'],
    registro: ['Registro', 'Log'],
    detener: ['Detener', 'Stop'],
    listo: ['Listo', 'Done'],
    luego: ['Después', 'Later'],
    fallo: ['Falló', 'Failed'],
    copiar: ['Copiar registro', 'Copy log'],
    copiado: ['Copiado', 'Copied'],
    reintentar: ['Reintentar', 'Try again'],
    sinModulo: ['Todavía no hay nosbar para %s', "There's no nosbar for %s yet"],
    esteEscritorio: ['este escritorio', 'this desktop'],
    // Los pasos que se llaman igual en cualquier escritorio.
    compilar: ['Compilar', 'Build'],
    barra: ['Barra', 'Bar'],
    aplicaciones: ['Aplicaciones', 'Apps'],
    ajustes: ['Opciones', 'Options'],
    prender: ['Encender', 'Turn on'],
    apagar: ['Apagar', 'Turn off'],
    archivos: ['Archivos', 'Files'],
    // Los acentos, para el lector de pantalla.
    system: ['Del sistema', 'System'], mono: ['Sin color', 'Plain'], blue: ['Azul', 'Blue'], teal: ['Turquesa', 'Teal'],
    green: ['Verde', 'Green'], yellow: ['Amarillo', 'Yellow'], orange: ['Naranja', 'Orange'], red: ['Rojo', 'Red'],
    pink: ['Rosa', 'Pink'], purple: ['Morado', 'Purple'], slate: ['Gris azulado', 'Slate'],
};

const deLaSesion = () => GLib.get_language_names()[0]?.startsWith('es') ? 'es' : 'en';
let idioma = deLaSesion();

export function hablar(cual) {
    idioma = cual === 'es' || cual === 'en' ? cual : deLaSesion();
}

// De un par [español, inglés], o de una clave de la lista.
export const di = que => (Array.isArray(que) ? que : TEXTOS[que] ?? [que, que])[idioma === 'es' ? 0 : 1];
