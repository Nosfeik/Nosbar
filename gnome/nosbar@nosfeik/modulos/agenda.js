import GDesktopEnums from 'gi://GDesktopEnums';
import Gio from 'gi://Gio';
import Shell from 'gi://Shell';

import {DBusEventSource} from 'resource:///org/gnome/shell/ui/calendar.js';

const MAXIMO = 400;

// Los eventos de los calendarios de GNOME para el calendario de la barra, nada más mientras
// está abierto: la misma fuente que usa la shell para el suyo. Y el día en que empieza la
// semana (tema `semana`, 0 = domingo), el que usa el calendario de GNOME.
export default class Agenda {
    constructor(ext) {
        this._ext = ext;
        ext.puente.atender('agenda.ver', rango => this._ver(rango));
        ext.puente.atender('agenda.fin', () => this._fin());
        ext.puente.connectObject('murio', () => this._fin(), this);
        this._calendario = new Gio.Settings({schema_id: 'org.gnome.desktop.calendar'});
        this._calendario.connectObject('changed::week-start-day', () => this._semana(), this);
        this._semana();
    }

    _semana() {
        const dia = this._calendario.get_enum('week-start-day');
        this._ext.puente.publicar('semana', dia === GDesktopEnums.Weekday.DEFAULT ? Shell.util_get_week_start() : dia % 7);
    }

    destroy() {
        this._fin();
        this._ext.puente.disconnectObject(this);
        this._calendario.disconnectObject(this);
        this._calendario = null;
        this._ext.puente.dejar('agenda.ver');
        this._ext.puente.dejar('agenda.fin');
        this._ext = null;
    }

    _ver({desde, hasta}) {
        this._desde = new Date(desde * 1000);
        this._hasta = new Date(hasta * 1000);
        if (!this._fuente) {
            this._fuente = new DBusEventSource();
            this._fuente.connectObject('changed', () => this._contar(), this);
        }
        this._fuente.requestRange(this._desde, this._hasta);
    }

    _fin() {
        this._fuente?.disconnectObject(this);
        this._fuente?.destroy();
        this._fuente = null;
    }

    _contar() {
        const segundos = fecha => Math.floor(fecha.getTime() / 1000);
        this._ext.puente.avisar('agenda', this._fuente.getEvents(this._desde, this._hasta).slice(0, MAXIMO).map(e => ({
            title: e.summary ?? '',
            from: segundos(e.date),
            to: segundos(e.end),
        })));
    }
}
