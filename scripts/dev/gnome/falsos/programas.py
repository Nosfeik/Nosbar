"""Programas de mentiras para el bus de sesión de una sesión de prueba. Lo que reciben queda en
$XDG_RUNTIME_DIR/falsos.log.

    programas.py musica NOMBRE [PORTADA] [suena]
                                           un reproductor MPRIS con tres canciones; con `suena` abre un
                                           flujo de silencio mientras toca y lo cierra al pausar, como
                                           un navegador
    programas.py bandeja                   dos iconos: uno con la librería de siempre (menú, submenú,
                                           casillas) y otro sin menú, que recibe los clics y la rueda
    programas.py blueman                   el ícono de blueman-applet y su agente de Bluetooth, que nada más
                                           apunta lo que le preguntan
    programas.py rfkill                    el gsd-rfkill: el modo avión del Bluetooth
    programas.py luz                       el gsd-color de la luz nocturna
    programas.py sesion [impide]           de gnome-session, quién la mantiene despierta y su diálogo al
                                           apagar; nunca apaga nada. `impide`: una app tiene algo sin guardar
"""
import json
import os
import subprocess
import sys
import time

import gi

gi.require_version("Gio", "2.0")
from gi.repository import Gio, GLib  # noqa: E402

V = GLib.Variant
R = os.environ["XDG_RUNTIME_DIR"]
assert "/gnome-sesion/" in R or R.startswith("/tmp/nbh-"), R
bus = Gio.bus_get_sync(Gio.BusType.SESSION)
que, *resto = sys.argv[1:]
log = open(f"{R}/falsos.log", "a", buffering=1)


def apunta(texto):
    log.write(f"{time.time():.2f} {texto}\n")


def nombre(n):
    Gio.bus_own_name_on_connection(bus, n, Gio.BusNameOwnerFlags.NONE, None, lambda *_: sys.exit(f"sin nombre {n}"))


def objeto(ruta, xml, props, metodos, quien):
    """Un objeto por interfaz; `pon(iface, **props)` cambia y avisa."""
    nodo = Gio.DBusNodeInfo.new_for_xml(xml)

    def pon(iface, **p):
        props[iface].update(p)
        bus.emit_signal(None, ruta, "org.freedesktop.DBus.Properties", "PropertiesChanged", V("(sa{sv}as)", (iface, p, [])))

    def llamada(_c, _q, _r, iface, m, args, inv):
        apunta(f"{quien} {iface.split('.')[-1]}.{m}{args.print_(False)}")
        inv.return_value(metodos[m](*args.unpack()) if m in metodos else None)

    def escribe(_c, _q, _r, iface, p, v):
        apunta(f"{quien} {p} = {v.print_(False)}")
        pon(iface, **{p: v})
        return True

    def lee(_c, _q, _r, iface, p):
        v = props[iface].get(p)
        return v() if callable(v) else v
    for i in nodo.interfaces:
        bus.register_object(ruta, i, llamada, lee, escribe)
    return pon


def musica(quien, portada=None, suena=None):
    P = "org.mpris.MediaPlayer2.Player"
    xml = """<node><interface name="org.mpris.MediaPlayer2"><method name="Raise"/><method name="Quit"/>
    <property name="CanQuit" type="b" access="read"/><property name="CanRaise" type="b" access="read"/>
    <property name="HasTrackList" type="b" access="read"/><property name="Identity" type="s" access="read"/>
    <property name="DesktopEntry" type="s" access="read"/><property name="SupportedUriSchemes" type="as" access="read"/>
    <property name="SupportedMimeTypes" type="as" access="read"/></interface>
    <interface name="org.mpris.MediaPlayer2.Player"><method name="Next"/><method name="Previous"/><method name="Pause"/>
    <method name="PlayPause"/><method name="Stop"/><method name="Play"/><method name="Seek"><arg type="x" direction="in"/></method>
    <method name="SetPosition"><arg type="o" direction="in"/><arg type="x" direction="in"/></method>
    <method name="OpenUri"><arg type="s" direction="in"/></method><signal name="Seeked"><arg type="x"/></signal>
    <property name="PlaybackStatus" type="s" access="read"/><property name="LoopStatus" type="s" access="readwrite"/>
    <property name="Rate" type="d" access="readwrite"/><property name="Shuffle" type="b" access="readwrite"/>
    <property name="Metadata" type="a{sv}" access="read"/><property name="Volume" type="d" access="readwrite"/>
    <property name="Position" type="x" access="read"/><property name="MinimumRate" type="d" access="read"/>
    <property name="MaximumRate" type="d" access="read"/><property name="CanGoNext" type="b" access="read"/>
    <property name="CanGoPrevious" type="b" access="read"/><property name="CanPlay" type="b" access="read"/>
    <property name="CanPause" type="b" access="read"/><property name="CanSeek" type="b" access="read"/>
    <property name="CanControl" type="b" access="read"/></interface></node>"""
    # Letra de verdad no: un texto inventado, con tiempos.
    letra = "\n".join(f"[00:{s:02d}.00] renglón {s} de {quien}" for s in range(0, 60, 4))
    lista = [("Primera canción", "Ana y los Ñandúes", 200), ("Segunda, con un nombre larguísimo para ver cómo se corta", "Varios", 95),
             ("Tercera", "Nadie", 61)]
    e = {"n": 0, "pos": 12_000_000, "t": time.monotonic(), "toca": True}

    def pos():
        largo = lista[e["n"]][2] * 1_000_000
        return min(largo, e["pos"] + (int((time.monotonic() - e["t"]) * 1e6) if e["toca"] else 0))

    def meta():
        t, a, s = lista[e["n"]]
        m = {"mpris:trackid": V("o", f"/falso/{e['n']}"), "mpris:length": V("x", s * 1_000_000), "xesam:title": V("s", t),
             "xesam:artist": V("as", [a]), "xesam:album": V("s", "Disco"), "xesam:asText": V("s", letra)}
        if portada:
            m["mpris:artUrl"] = V("s", portada)
        return V("a{sv}", m)

    def cambia(**p):
        pon(P, **p)

    def flujo(si):
        if not suena:
            return
        if si and not e.get("flujo"):
            nombres = json.dumps({"application.name": quien.capitalize(), "media.name": lista[e["n"]][0]})
            e["flujo"] = subprocess.Popen(["pw-cat", "-p", "--raw", "-P", nombres, "-"], stdin=open("/dev/zero", "rb"))
        elif not si and e.get("flujo"):
            e.pop("flujo").terminate()

    def toca(si):
        e.update(pos=pos(), t=time.monotonic(), toca=si)
        flujo(si)
        cambia(PlaybackStatus=V("s", "Playing" if si else "Paused"))

    def salta(d):
        e.update(n=(e["n"] + d) % len(lista), pos=0, t=time.monotonic())
        cambia(Metadata=meta())

    def ve(us):
        e.update(pos=max(0, us), t=time.monotonic())
        bus.emit_signal(None, "/org/mpris/MediaPlayer2", P, "Seeked", V("(x)", (e["pos"],)))
    si = V("b", True)
    pon = objeto("/org/mpris/MediaPlayer2", xml, {
        "org.mpris.MediaPlayer2": {"CanQuit": si, "CanRaise": si, "HasTrackList": V("b", False), "Identity": V("s", quien.capitalize()),
                                   "DesktopEntry": V("s", quien), "SupportedUriSchemes": V("as", []), "SupportedMimeTypes": V("as", [])},
        P: {"PlaybackStatus": V("s", "Playing"), "LoopStatus": V("s", "None"), "Rate": V("d", 1), "Shuffle": V("b", False), "Metadata": meta(),
            "Volume": V("d", 0.6), "Position": lambda: V("x", pos()), "MinimumRate": V("d", 1), "MaximumRate": V("d", 1), "CanGoNext": si,
            "CanGoPrevious": si, "CanPlay": si, "CanPause": si, "CanSeek": si, "CanControl": si}},
        {"Next": lambda: salta(1), "Previous": lambda: salta(-1), "PlayPause": lambda: toca(not e["toca"]), "Play": lambda: toca(True),
         "Pause": lambda: toca(False), "Stop": lambda: toca(False), "Seek": lambda d: ve(pos() + d), "SetPosition": lambda _t, p: ve(p)}, quien)
    nombre(f"org.mpris.MediaPlayer2.{quien}")
    flujo(True)


def bandeja():
    gi.require_version("Gtk", "3.0")
    gi.require_version("AyatanaAppIndicator3", "0.1")
    from gi.repository import AyatanaAppIndicator3 as Ind
    from gi.repository import Gtk
    menu = Gtk.Menu()

    def renglon(clase, texto, padre=menu, **k):
        r = clase(label=texto, **k) if texto else clase()
        r.connect("activate", lambda r: apunta(f"bandeja {texto} {getattr(r, 'get_active', lambda: '')()}".rstrip()))
        padre.append(r)
        return r
    abrir = renglon(Gtk.MenuItem, "Abrir")
    renglon(Gtk.CheckMenuItem, "Silencio", active=True)
    renglon(Gtk.SeparatorMenuItem, "")
    dentro = Gtk.Menu()
    uno = renglon(Gtk.RadioMenuItem, "En línea", dentro)
    renglon(Gtk.RadioMenuItem, "Ausente", dentro, group=uno)
    renglon(Gtk.MenuItem, "Estado").set_submenu(dentro)
    renglon(Gtk.MenuItem, "No se puede").set_sensitive(False)
    renglon(Gtk.MenuItem, "Salir")
    menu.show_all()
    ind = Ind.Indicator.new("falso-charla", "user-available-symbolic", Ind.IndicatorCategory.COMMUNICATIONS)
    ind.set_title("Charla")
    ind.set_menu(menu)
    ind.set_secondary_activate_target(abrir)
    ind.connect("scroll-event", lambda _i, n, d: apunta(f"bandeja rueda {n} {d.value_nick}"))
    ind.set_status(Ind.IndicatorStatus.ACTIVE)
    # El que no tiene menú: recibe todo directo.
    directo("falso-directo", "Directo", "network-server-symbolic")
    return ind


def directo(id_, titulo, icono):
    K = "org.kde.StatusNotifierItem"
    xml = f"""<node><interface name="{K}">{"".join(f'<method name="{m}"><arg type="i" direction="in"/><arg type="i" direction="in"/></method>' for m in ("Activate", "SecondaryActivate", "ContextMenu"))}
    <method name="Scroll"><arg type="i" direction="in"/><arg type="s" direction="in"/></method>
    {"".join(f'<property name="{p}" type="{t}" access="read"/>' for p, t in (("Category", "s"), ("Id", "s"), ("Title", "s"), ("Status", "s"), ("IconName", "s"), ("AttentionIconName", "s"), ("ItemIsMenu", "b")))}
    <signal name="NewStatus"><arg type="s"/></signal><signal name="NewIcon"/></interface></node>"""
    estado = {"s": "Active"}

    def llama(_x, _y):  # Un clic: pide atención, y otro: ya no.
        estado["s"] = "Active" if estado["s"] != "Active" else "NeedsAttention"
        bus.emit_signal(None, "/StatusNotifierItem", K, "NewStatus", V("(s)", (estado["s"],)))
    objeto("/StatusNotifierItem", xml, {K: {
        "Category": V("s", "ApplicationStatus"), "Id": V("s", id_), "Title": V("s", titulo), "Status": lambda: V("s", estado["s"]),
        "IconName": V("s", icono), "AttentionIconName": V("s", "dialog-warning-symbolic"), "ItemIsMenu": V("b", False)}},
        {"Activate": llama}, id_.removeprefix("falso-"))
    bus.call_sync("org.kde.StatusNotifierWatcher", "/StatusNotifierWatcher", "org.kde.StatusNotifierWatcher", "RegisterStatusNotifierItem",
                  V("(s)", ("/StatusNotifierItem",)), None, 0, 3000, None)


def del_sistema():
    F = Gio.DBusConnectionFlags
    return Gio.DBusConnection.new_for_address_sync(f"unix:path={R}/sistema", F.AUTHENTICATION_CLIENT | F.MESSAGE_BUS_CONNECTION, None, None)


def blueman():
    A = "org.bluez.Agent1"
    U, O = '<arg type="u" direction="in"/>', '<arg type="o" direction="in"/>'
    xml = f"""<node><interface name="{A}"><method name="Release"/><method name="Cancel"/><method name="RequestConfirmation">{O}{U}</method>
    <method name="RequestPinCode">{O}<arg type="s" direction="out"/></method><method name="RequestPasskey">{O}<arg type="u" direction="out"/></method>
    <method name="AuthorizeService">{O}<arg type="s" direction="in"/></method><method name="RequestAuthorization">{O}</method></interface></node>"""
    sis = del_sistema()

    def llega(_c, _q, _r, _i, m, args, inv):
        apunta(f"blueman pregunta {m}{args.print_(False)}")
        inv.return_dbus_error("org.bluez.Error.Rejected", "blueman de mentiras")
    sis.register_object("/org/bluez/agent/blueman", Gio.DBusNodeInfo.new_for_xml(xml).interfaces[0], llega, None, None)
    for m, a in (("RegisterAgent", V("(os)", ("/org/bluez/agent/blueman", "KeyboardDisplay"))), ("RequestDefaultAgent", V("(o)", ("/org/bluez/agent/blueman",)))):
        sis.call_sync("org.bluez", "/org/bluez", "org.bluez.AgentManager1", m, a, None, 0, 3000, None)
    directo("blueman", "Blueman", "bluetooth-active-symbolic")
    nombre("org.blueman.Applet")
    return sis


def rfkill():
    K = "org.gnome.SettingsDaemon.Rfkill"
    sis = del_sistema()

    class Modo(dict):
        """Al apagarlo, bluez se entera."""
        def update(self, nuevos):
            super().update(nuevos)
            for que in nuevos.values():
                sis.call("dev.nosfeik.Falso", "/", "dev.nosfeik.Falso", "Pide", V("(s)", ("bloquea" if que.unpack() else "desbloquea",)), None, 0, 3000, None, None)
    objeto("/org/gnome/SettingsDaemon/Rfkill", f"""<node><interface name="{K}">
    <property name="BluetoothAirplaneMode" type="b" access="readwrite"/></interface></node>""", {K: Modo(BluetoothAirplaneMode=V("b", False))}, {}, "rfkill")
    nombre(K)
    return sis


def luz():
    s = Gio.Settings(schema_id="org.gnome.settings-daemon.plugins.color")
    C = "org.gnome.SettingsDaemon.Color"
    xml = f"""<node><interface name="{C}"><property name="NightLightActive" type="b" access="read"/>
    <property name="Temperature" type="u" access="read"/><property name="DisabledUntilTomorrow" type="b" access="readwrite"/>
    <property name="Sunrise" type="d" access="read"/><property name="Sunset" type="d" access="read"/></interface></node>"""

    def activa():
        a, b = s.get_double("night-light-schedule-from"), s.get_double("night-light-schedule-to")
        t = time.localtime()
        h = t.tm_hour + t.tm_min / 60
        return V("b", s.get_boolean("night-light-enabled") and (a == b or (a <= h < b if a < b else h >= a or h < b)))
    pon = objeto("/org/gnome/SettingsDaemon/Color", xml, {C: {
        "NightLightActive": activa(), "Temperature": V("u", 6500), "DisabledUntilTomorrow": V("b", False), "Sunrise": V("d", 7), "Sunset": V("d", 18)}}, {}, "color")

    def cambio(_s, k):
        apunta(f"color {k} = {s.get_value(k).print_(False)}")
        GLib.timeout_add(120, lambda: pon(C, NightLightActive=activa()) and False)
    s.connect("changed", cambio)
    nombre(C)
    return s


def sesion(impide=""):
    N = "org.gnome.SessionManager"
    INHIBIDOR = "/org/gnome/SessionManager/Inhibitor1"
    U = '<arg type="u" direction="in"/>'
    xml = f"""<node><interface name="{N}">
    <method name="Inhibit"><arg type="s" direction="in"/>{U}<arg type="s" direction="in"/>{U}<arg type="u" direction="out"/></method>
    <method name="Uninhibit">{U}</method><method name="IsInhibited">{U}<arg type="b" direction="out"/></method>
    <method name="Logout">{U}</method><method name="Reboot"/><method name="Shutdown"/><method name="Suspend"/></interface></node>"""
    vivos = {}
    DIALOGO = ("org.gnome.Shell", "/org/gnome/SessionManager/EndSessionDialog", N + ".EndSessionDialog")

    def inhibe(_app, _x, _por, banderas, *, de=[0]):
        de[0] += 1
        vivos[de[0]] = banderas
        return V("(u)", (de[0],))

    # Como gnome-session: abre el diálogo de GNOME y espera a ver qué le contestan. Aquí termina.
    def pregunta(tipo):
        bus.call(*DIALOGO, "Open", V("(uuuao)", (tipo, 0, 60, [INHIBIDOR] if impide else [])), None, 0, -1, None,
                 lambda c, r: apunta(f"sesion diálogo abierto {c.call_finish(r).print_(False)}"))
    bus.signal_subscribe(DIALOGO[0], DIALOGO[2], None, DIALOGO[1], None, 0,
                         lambda _c, _q, _r, _i, senal, _a: apunta(f"sesion contestó {senal}"))
    objeto("/org/gnome/SessionManager", xml, {N: {}}, {
        "Inhibit": inhibe, "Uninhibit": lambda k: vivos.pop(k, None) and None,
        "IsInhibited": lambda b: V("(b)", (any(v & b for v in vivos.values()),)),
        "Shutdown": lambda: pregunta(1), "Reboot": lambda: pregunta(2)}, "sesion")
    objeto(INHIBIDOR, f"""<node><interface name="{N}.Inhibitor"><method name="GetFlags"><arg type="u" direction="out"/></method>
    <method name="GetAppId"><arg type="s" direction="out"/></method><method name="GetReason"><arg type="s" direction="out"/></method></interface></node>""",
           {N + ".Inhibitor": {}}, {"GetFlags": lambda: V("(u)", (1,)), "GetAppId": lambda: V("(s)", ("org.gnome.TextEditor",)),
                                    "GetReason": lambda: V("(s)", ("Sin guardar",))}, "inhibidor")
    nombre(N)


vivo = {"musica": musica, "bandeja": bandeja, "blueman": blueman, "rfkill": rfkill, "luz": luz, "sesion": sesion}[que](*resto)
GLib.MainLoop().run()
