import GLib from 'gi://GLib';
import Gvc from 'gi://Gvc';
import Shell from 'gi://Shell';

import * as Main from 'resource:///org/gnome/shell/ui/main.js';
import {getMixerControl} from 'resource:///org/gnome/shell/ui/status/volume.js';

// Medidores de volumen: se conectan al micrófono pero no lo están usando.
const MEDIDORES = ['org.gnome.VolumeControl', 'org.PulseAudio.pavucontrol'];

// Quién usa el micrófono, la cámara o la pantalla, y si hay algo en pantalla completa (para no
// molestar).
//
// Tema 'privacidad': {micro: [apps] o null, camara: bool, pantalla: bool, graba: bool, completa: bool}
export default class Privacidad {
    constructor(ext) {
        this._ext = ext;
        this._audio = getMixerControl();
        const pronto = () => this._pronto();
        this._audio.connectObject(
            'state-changed', pronto,
            'default-source-changed', pronto,
            'stream-added', pronto,
            'stream-removed', pronto,
            'stream-changed', pronto,
            this);
        this._camara = new Shell.CameraMonitor();
        this._camara.connectObject('notify::cameras-in-use', pronto, this);
        global.display.connectObject('in-fullscreen-changed', pronto, this);
        Main.layoutManager.connectObject('monitors-changed', pronto, this);
        Main.screenshotUI.connectObject('notify::screencast-in-progress', pronto, this);

        // Cada quien que ve la pantalla. Los que ya estaban los tienen los indicadores de GNOME.
        this._sesiones = new Set();
        const {screenSharing, quickSettings} = Main.panel.statusArea;
        for (const s of [...screenSharing?._handles ?? [], ...quickSettings?._remoteAccess?._handles ?? []])
            this._sesion(s);
        global.backend.get_remote_access_controller()?.connectObject('new-handle', (_c, s) => this._sesion(s), this);

        ext.puente.atender('privacidad.parar', () => this._parar());
        this._publicar();
    }

    destroy() {
        this._audio.disconnectObject(this);
        this._camara.disconnectObject(this);
        global.display.disconnectObject(this);
        Main.layoutManager.disconnectObject(this);
        Main.screenshotUI.disconnectObject(this);
        global.backend.get_remote_access_controller()?.disconnectObject(this);
        for (const s of this._sesiones)
            s.disconnectObject(this);
        this._sesiones.clear();
        if (this._espera)
            GLib.source_remove(this._espera);
        this._ext.puente.dejar('privacidad.parar');
        this._ext = null;
    }

    _sesion(s) {
        this._sesiones.add(s);
        s.connectObject('stopped', () => {
            this._sesiones.delete(s);
            this._pronto();
        }, this);
        this._pronto();
    }

    // Deja de compartir; si nadie comparte, para la grabación.
    _parar() {
        const comparten = [...this._sesiones].filter(s => !s.is_recording);
        if (comparten.length)
            comparten.forEach(s => s.stop());
        else if (Main.screenshotUI.screencast_in_progress)
            Main.screenshotUI.stopScreencast();
        else
            [...this._sesiones].forEach(s => s.stop());
    }

    // Quién graba del micrófono; null si nadie o si está silenciado.
    _micro() {
        const a = this._audio;
        if (a.get_state() !== Gvc.MixerControlState.READY || (a.get_default_source()?.is_muted ?? true))
            return null;
        if (!a.get_sources().some(s => s.state === Gvc.MixerStreamState.RUNNING))
            return null;
        const quienes = a.get_source_outputs().filter(o => !MEDIDORES.includes(o.get_application_id()));
        if (!quienes.length)
            return null;
        const apps = Shell.AppSystem.get_default();
        const nombre = o => apps.lookup_app(`${o.get_application_id()}.desktop`)?.get_name() ?? o.get_name() ?? '';
        return [...new Set(quienes.map(nombre))].filter(n => n).slice(0, 5);
    }

    _pronto() {
        this._espera ||= GLib.idle_add(GLib.PRIORITY_DEFAULT_IDLE, () => {
            this._espera = 0;
            this._publicar();
            return GLib.SOURCE_REMOVE;
        });
    }

    _publicar() {
        const sesiones = [...this._sesiones];
        const datos = {
            micro: this._micro(),
            camara: this._camara.cameras_in_use,
            pantalla: sesiones.some(s => !s.is_recording),
            graba: Main.screenshotUI.screencast_in_progress || sesiones.some(s => s.is_recording),
            completa: global.display.get_monitor_in_fullscreen(Main.layoutManager.primaryIndex),
        };
        // El volumen avisa a cada paso: solo se manda lo que cambió.
        const texto = JSON.stringify(datos);
        if (texto === this._dicho)
            return;
        this._dicho = texto;
        this._ext.puente.publicar('privacidad', datos);
    }
}
