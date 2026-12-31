// Cada módulo es una clase: el constructor recibe la extensión (settings, puente, ventanas) y
// destroy() deshace todo lo que hizo.
import Agenda from './agenda.js';
import Apps from './apps.js';
import Avisos from './avisos.js';
import Bandeja from './bandeja.js';
import Cambiador from './cambiador.js';
import Cambio from './cambio.js';
import Captura from './captura.js';
import Entrada from './entrada.js';
import Espacios from './espacios.js';
import Estilo from './estilo.js';
import Fondo from './fondo.js';
import Grabacion from './grabacion.js';
import Grabadora from './grabadora.js';
import Marcos from './marcos.js';
import Mosaico from './mosaico.js';
import Osd from './osd.js';
import Pantalla from './pantalla.js';
import Portapapeles from './portapapeles.js';
import Privacidad from './privacidad.js';
import Reglas from './reglas.js';
import Sesion from './sesion.js';
import Teclas from './teclas.js';
import Vista from './vista.js';

export const MODULOS = [
    Vista,
    Estilo,
    Espacios,
    Cambio,
    Cambiador,
    Entrada,
    Pantalla,
    Fondo,
    Sesion,
    Apps,
    Avisos,
    Osd,
    Privacidad,
    Grabacion,
    Grabadora,
    Portapapeles,
    Captura,
    Teclas,
    Bandeja,
    Agenda,
    Marcos,
    // Antes que el mosaico: le dice en qué espacio sale una nueva y si flota.
    Reglas,
    Mosaico,
];
