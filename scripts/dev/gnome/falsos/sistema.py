"""NetworkManager, BlueZ, asusd, power-profiles-daemon y logind de mentiras, en un bus privado que
hace de bus del sistema. Las interfaces son las de verdad: su introspección se lee (nada más se lee)
del bus del sistema real, así que GDBus rechaza un argumento o un tipo equivocado igual que ellos.
Lo que cada uno recibe queda en $XDG_RUNTIME_DIR/falsos.log.

    sistema.py DIRECCIÓN        se queda corriendo en ese bus
    sistema.py DIRECCIÓN pon RUTA INTERFAZ PROPIEDAD 'VARIANTE'
    sistema.py DIRECCIÓN pide confirmar|clave|pin|servicio|enseña     lo que BlueZ le pregunta al agente
    sistema.py DIRECCIÓN pide bloquea|desbloquea|quita     el rfkill, y que se desconecte el adaptador
"""
import os
import subprocess
import sys
import time

import gi

gi.require_version("Gio", "2.0")
from gi.repository import Gio, GLib  # noqa: E402

V = GLib.Variant
DIR = sys.argv[1]
R = os.environ["XDG_RUNTIME_DIR"]
# Nunca en el bus de la máquina.
assert R in DIR and "/run/user" not in DIR and "/run/dbus" not in DIR, DIR

FLAGS = Gio.DBusConnectionFlags
bus = Gio.DBusConnection.new_for_address_sync(
    DIR, FLAGS.AUTHENTICATION_CLIENT | FLAGS.MESSAGE_BUS_CONNECTION, None, None)
FALSO = """<node><interface name="dev.nosfeik.Falso">
<method name="Pon"><arg type="s" direction="in"/><arg type="s" direction="in"/><arg type="s" direction="in"/><arg type="v" direction="in"/></method>
<method name="Pide"><arg type="s" direction="in"/></method></interface></node>"""
if len(sys.argv) > 2:
    que = sys.argv[2]
    a = sys.argv[3:]
    args = V("(sssv)", (a[0], a[1], a[2], GLib.Variant.parse(None, a[3], None, None))) if que == "pon" else V("(s)", (a[0],))
    bus.call_sync("dev.nosfeik.Falso", "/", "dev.nosfeik.Falso", que.capitalize(), args, None, 0, 5000, None)
    sys.exit()

real = Gio.bus_get_sync(Gio.BusType.SYSTEM)
log = open(f"{R}/falsos.log", "a", buffering=1)
objetos = {}  # ruta -> {interfaz: {propiedad: variante}}
metodos = {}  # (interfaz, método) -> fn(ruta, args, quien) -> variante o None
ids = {}
infos = {}
raices = {}  # raíz del ObjectManager -> prefijo de las rutas

EXTRA = """<node><interface name="org.freedesktop.DBus.ObjectManager">
<method name="GetManagedObjects"><arg type="a{oa{sa{sv}}}" direction="out"/></method>
<signal name="InterfacesAdded"><arg type="o"/><arg type="a{sa{sv}}"/></signal>
<signal name="InterfacesRemoved"><arg type="o"/><arg type="as"/></signal></interface></node>"""


def interfaz(destino, ruta, nombre):
    """La de verdad, si ese programa está; si no, None."""
    if nombre not in infos:
        try:
            xml = real.call_sync(destino, ruta, "org.freedesktop.DBus.Introspectable", "Introspect", None, None,
                                 Gio.DBusCallFlags.NO_AUTO_START, 2000, None).unpack()[0]
        except GLib.Error:
            return None
        for i in Gio.DBusNodeInfo.new_for_xml(xml).interfaces:
            infos.setdefault(i.name, i)
    return infos.get(nombre)


def apunta(texto):
    log.write(f"{time.time():.2f} {texto}\n")


def raiz(ruta):
    return next((r for r, p in raices.items() if ruta.startswith(p)), None)


def pon(ruta, iface, **props):
    """Cambia propiedades y avisa."""
    objetos[ruta][iface].update(props)
    bus.emit_signal(None, ruta, "org.freedesktop.DBus.Properties", "PropertiesChanged",
                    V("(sa{sv}as)", (iface, props, [])))


def quita(ruta):
    ifaces = objetos.pop(ruta, None)
    if ifaces is None:
        return
    for i in ids.pop(ruta):
        bus.unregister_object(i)
    if raiz(ruta):
        bus.emit_signal(None, raiz(ruta), "org.freedesktop.DBus.ObjectManager", "InterfacesRemoved",
                        V("(oas)", (ruta, list(ifaces))))


class Falla(Exception):
    def __init__(self, nombre, texto):
        self.nombre = nombre
        super().__init__(texto)


class Luego(Exception):
    """Contesta después: `termina(fn)` recibe la invocación."""


def junta(ruta, info, props):
    """Una interfaz más en un objeto que ya está. Avisa quien llama, con `anuncia`."""
    if info is not None:
        objetos[ruta][info.name] = props

        def llamada(_c, quien, camino, iface, metodo, args, inv):
            apunta(f"{camino} {iface}.{metodo}{args.print_(False)}")
            fn = metodos.get((iface, metodo))
            if not fn:
                inv.return_dbus_error("org.freedesktop.DBus.Error.NotSupported", f"falso: {metodo}")
                return
            try:
                inv.return_value(fn(camino, args.unpack(), quien))
            except Luego as l:
                l.args[0](inv)
            except Falla as f:
                inv.return_dbus_error(f.nombre, str(f))
            except Exception as e:
                apunta(f"!! {metodo}: {e!r}")
                inv.return_dbus_error("org.freedesktop.DBus.Error.Failed", repr(e))

        def lee(_c, _q, camino, iface, prop):
            return objetos[camino][iface].get(prop)

        def escribe(_c, _q, camino, iface, prop, valor):
            apunta(f"{camino} {iface}.{prop} = {valor.print_(True)}")
            fn = metodos.get((iface, prop))
            # `False`: ya lo cambia él, o no se puede.
            if not fn or fn(camino, valor.unpack(), _q) is not False:
                pon(camino, iface, **{prop: valor})
            return True

        ids[ruta].append(bus.register_object(ruta, info, llamada, lee, escribe))


def anuncia(ruta, ifaces):
    if raiz(ruta):
        bus.emit_signal(None, raiz(ruta), "org.freedesktop.DBus.ObjectManager", "InterfacesAdded",
                        V("(oa{sa{sv}})", (ruta, ifaces)))


def objeto(ruta, **ifaces):
    """ifaces: nombre con _ en vez de punto -> (info, props)."""
    objetos[ruta] = {}
    ids[ruta] = []
    for info, props in ifaces.values():
        junta(ruta, info, props)
    anuncia(ruta, objetos[ruta])


def administrador(raiz_, prefijo):
    raices[raiz_] = prefijo
    info = Gio.DBusNodeInfo.new_for_xml(EXTRA).interfaces[0]

    def todos(_c, _q, _r, _i, _m, _a, inv):
        inv.return_value(V("(a{oa{sa{sv}}})", ({r: i for r, i in objetos.items() if r.startswith(prefijo)},)))
    bus.register_object(raiz_, info, todos, None, None)


def despues(ms, fn, *a):
    GLib.timeout_add(ms, lambda: fn(*a) and False)


# ------------------------------------------------------------------ NetworkManager

NM = "org.freedesktop.NetworkManager"
P = "/org/freedesktop/NetworkManager"
CONTRASENA = "correcta123"
VERSION = os.popen("nmcli --version").read().split()[-1].split("-")[0]


def red():
    casa = next(iter(real.call_sync(NM, P, "org.freedesktop.DBus.Properties", "Get", V("(ss)", (NM, "Devices")), None, 0, 2000, None).unpack()), [])
    muestra = {"dev": None, "ap": None, "con": None, "act": None}
    # Nada más para leer qué interfaces tienen: sus valores no se copian.
    for d in casa:
        if interfaz(NM, d, NM + ".Device.Wireless"):
            muestra["dev"] = d
            aps = real.call_sync(NM, d, "org.freedesktop.DBus.Properties", "Get", V("(ss)", (NM + ".Device.Wireless", "AccessPoints")), None, 0, 2000, None).unpack()[0]
            if aps:
                interfaz(NM, aps[0], NM + ".AccessPoint")
            break
    interfaz(NM, P, NM)
    interfaz(NM, P + "/Settings", NM + ".Settings")
    for c in real.call_sync(NM, P + "/Settings", NM + ".Settings", "ListConnections", None, None, 0, 2000, None).unpack()[0][:1]:
        interfaz(NM, c, NM + ".Settings.Connection")
    for a in real.call_sync(NM, P, "org.freedesktop.DBus.Properties", "Get", V("(ss)", (NM, "ActiveConnections")), None, 0, 2000, None).unpack()[0][:1]:
        interfaz(NM, a, NM + ".Connection.Active")
    info = infos.get
    administrador("/org/freedesktop", P)
    dev = P + "/Devices/2"
    conex = {}
    cuenta = [20]

    def ap(n, ssid, fuerza, rsn):
        ruta = f"{P}/AccessPoint/{n}"
        objeto(ruta, ap=(info(NM + ".AccessPoint"), {
            "Flags": V("u", 1 if rsn else 0), "WpaFlags": V("u", 0), "RsnFlags": V("u", rsn), "Ssid": V("ay", ssid.encode()),
            "Frequency": V("u", 5180), "HwAddress": V("s", f"02:00:00:00:00:{n:02X}"), "Mode": V("u", 2), "MaxBitrate": V("u", 540000),
            "Bandwidth": V("u", 80), "Strength": V("y", fuerza), "LastSeen": V("i", 1000)}))
        return ruta

    PSK, SAE, EAP = 0x188, 0x488, 0x288
    aps = [ap(1, "Casa", 82, PSK), ap(2, "Café Ñandú", 64, PSK), ap(3, "Biblioteca libre", 45, 0),
           ap(4, "Oficina 5G", 38, EAP), ap(5, "Nueva WPA3", 25, SAE), ap(6, "Telefono", 12, PSK)]

    def conexion(nombre, tipo, uuid, ssid=None):
        cuenta[0] += 1
        ruta = f"{P}/Settings/{cuenta[0]}"
        ajustes = {"connection": {"id": V("s", nombre), "uuid": V("s", uuid), "type": V("s", tipo)}}
        if ssid is not None:
            ajustes["802-11-wireless"] = {"ssid": V("ay", ssid.encode()), "mode": V("s", "infrastructure")}
            ajustes["802-11-wireless-security"] = {"key-mgmt": V("s", "wpa-psk")}
        if tipo == "vpn":
            ajustes["vpn"] = {"service-type": V("s", NM + ".openvpn")}
        conex[ruta] = ajustes
        objeto(ruta, c=(info(NM + ".Settings.Connection"), {"Unsaved": V("b", False), "Flags": V("u", 0), "Filename": V("s", ""), "VersionId": V("t", 1)}))
        return ruta

    # El segundo nombre no es el de su red, como cuando se le cambia en Configuración.
    c1 = conexion("Casa", "802-11-wireless", "11111111-1111-4111-8111-111111111111", "Casa")
    conexion("Mi teléfono", "802-11-wireless", "22222222-2222-4222-8222-222222222222", "Telefono")
    conexion("Laboratorio", "vpn", "33333333-3333-4333-8333-333333333333")
    conexion("wg-trabajo", "wireguard", "44444444-4444-4444-8444-444444444444")
    conexion("VPN caída", "vpn", "55555555-5555-4555-8555-555555555555")

    def lista():
        pon(P + "/Settings", NM + ".Settings", Connections=V("ao", list(conex)))

    def activas():
        a = [r for r in objetos if r.startswith(P + "/ActiveConnection/")]
        pon(P, NM, ActiveConnections=V("ao", a), PrimaryConnection=V("o", a[0] if a else "/"))

    def enlaces():
        """El túnel de cada VPN prendida: la barra le pregunta al kernel, y aquí lee este archivo."""
        vpn = [objetos[r][NM + ".Connection.Active"] for r in objetos if r.startswith(P + "/ActiveConnection/")]
        vpn = [a for a in vpn if a["Type"].unpack() in ("vpn", "wireguard") and a["State"].unpack() == 2]
        lineas = ["lo 127.0.0.1 772", "docker0 172.17.0.1 1", "wlan0 192.168.1.20 1"]
        lineas += ["tun0 10.9.0.2 65534" if a["Type"].unpack() == "vpn" else "wg0 10.8.0.2 65534" for a in vpn]
        with open(f"{R}/enlaces", "w") as f:
            f.write("\n".join(lineas) + "\n")

    def usa(ap_, activa):
        pon(dev, NM + ".Device.Wireless", ActiveAccessPoint=V("o", ap_))
        pon(dev, NM + ".Device", ActiveConnection=V("o", activa), State=V("u", 100 if activa != "/" else 30),
            StateReason=V("(uu)", (100 if activa != "/" else 30, 0)))

    def baja(activa, razon=2):
        if activa not in objetos:
            return
        wifi = objetos[activa][NM + ".Connection.Active"]["Type"].unpack() == "802-11-wireless"
        pon(activa, NM + ".Connection.Active", State=V("u", 4))
        bus.emit_signal(None, activa, NM + ".Connection.Active", "StateChanged", V("(uu)", (4, razon)))
        if wifi:
            usa("/", "/")
        quita(activa)
        activas()
        if not wifi:
            enlaces()

    def sube(con, bien=True, ap_="/"):
        a = conex[con]["connection"]
        wifi = a["type"].unpack() == "802-11-wireless"
        if wifi:
            nombre = bytes(conex[con]["802-11-wireless"]["ssid"].unpack())
            ap_ = next((r for r in aps if r in objetos and bytes(objetos[r][NM + ".AccessPoint"]["Ssid"].unpack()) == nombre), "/")
            for r in [r for r in objetos if r.startswith(P + "/ActiveConnection/")]:
                if objetos[r][NM + ".Connection.Active"]["Type"].unpack() == "802-11-wireless":
                    baja(r)
        cuenta[0] += 1
        ruta = f"{P}/ActiveConnection/{cuenta[0]}"
        objeto(ruta, a=(info(NM + ".Connection.Active"), {
            "Connection": V("o", con), "SpecificObject": V("o", ap_), "Id": a["id"], "Uuid": a["uuid"], "Type": a["type"],
            "Devices": V("ao", [dev]), "State": V("u", 1), "StateFlags": V("u", 0), "Default": V("b", wifi), "Default6": V("b", False),
            "Ip4Config": V("o", "/"), "Ip6Config": V("o", "/"), "Dhcp4Config": V("o", "/"), "Dhcp6Config": V("o", "/"),
            "Vpn": V("b", a["type"].unpack() == "vpn"), "Controller": V("o", "/"), "Master": V("o", "/")}))
        activas()

        def fin():
            if ruta not in objetos:
                return
            if not bien:
                baja(ruta, 9)
                return
            # Primero el aparato y luego la conexión, como el de verdad: nmcli cuenta con eso.
            if wifi:
                usa(ap_, ruta)
            pon(ruta, NM + ".Connection.Active", State=V("u", 2))
            bus.emit_signal(None, ruta, NM + ".Connection.Active", "StateChanged", V("(uu)", (2, 1)))
            if not wifi:
                enlaces()
        despues(1200, fin)
        return ruta

    objeto(dev, d=(info(NM + ".Device"), {
        "Udi": V("s", "/sys/devices/falso/wlan0"), "Path": V("s", "falso"), "Interface": V("s", "wlan0"), "IpInterface": V("s", "wlan0"),
        "Driver": V("s", "falso"), "DriverVersion": V("s", ""), "FirmwareVersion": V("s", ""), "Capabilities": V("u", 1), "Ip4Address": V("u", 0),
        "State": V("u", 30), "StateReason": V("(uu)", (30, 0)), "ActiveConnection": V("o", "/"), "Ip4Config": V("o", "/"), "Dhcp4Config": V("o", "/"),
        "Ip6Config": V("o", "/"), "Dhcp6Config": V("o", "/"), "Managed": V("b", True), "Autoconnect": V("b", True), "FirmwareMissing": V("b", False),
        "NmPluginMissing": V("b", False), "DeviceType": V("u", 2), "AvailableConnections": V("ao", []), "PhysicalPortId": V("s", ""), "Mtu": V("u", 1500),
        "Metered": V("u", 0), "LldpNeighbors": V("aa{sv}", []), "Real": V("b", True), "Ip4Connectivity": V("u", 4), "Ip6Connectivity": V("u", 1),
        "InterfaceFlags": V("u", 65539), "HwAddress": V("s", "02:00:00:00:00:FF"), "Ports": V("ao", [])}),
        w=(info(NM + ".Device.Wireless"), {
            "HwAddress": V("s", "02:00:00:00:00:FF"), "PermHwAddress": V("s", "02:00:00:00:00:FF"), "Mode": V("u", 2), "Bitrate": V("u", 540000),
            "AccessPoints": V("ao", aps), "ActiveAccessPoint": V("o", "/"), "WirelessCapabilities": V("u", 0x3FFF), "LastScan": V("x", 1000)}))
    objeto(P + "/Settings", s=(info(NM + ".Settings"), {
        "Connections": V("ao", list(conex)), "Hostname": V("s", "falso"), "CanModify": V("b", True), "VersionId": V("t", 1)}))
    # Sin él, `nmcli connection up` se queda esperando para registrar el suyo.
    objeto(P + "/AgentManager", a=(interfaz(NM, P + "/AgentManager", NM + ".AgentManager"), {}))
    objeto(P, m=(info(NM), {
        "Devices": V("ao", [dev]), "AllDevices": V("ao", [dev]), "Checkpoints": V("ao", []), "NetworkingEnabled": V("b", True),
        "WirelessEnabled": V("b", True), "WirelessHardwareEnabled": V("b", True), "WwanEnabled": V("b", False), "WwanHardwareEnabled": V("b", False),
        "WimaxEnabled": V("b", False), "WimaxHardwareEnabled": V("b", False), "RadioFlags": V("u", 1), "ActiveConnections": V("ao", []),
        "PrimaryConnection": V("o", "/"), "PrimaryConnectionType": V("s", ""), "Metered": V("u", 0), "ActivatingConnection": V("o", "/"),
        "Startup": V("b", False), "Version": V("s", VERSION), "VersionInfo": V("au", [0]), "Capabilities": V("au", [1]), "State": V("u", 70),
        "Connectivity": V("u", 4), "ConnectivityCheckAvailable": V("b", False), "ConnectivityCheckEnabled": V("b", False),
        "ConnectivityCheckUri": V("s", ""), "GlobalDnsConfiguration": V("a{sv}", {})}))

    def radio(_r, si, _q):
        def fin():
            vivos = aps if si else []
            pon(dev, NM + ".Device.Wireless", AccessPoints=V("ao", vivos))
            if not si:
                for r in [r for r in objetos if r.startswith(P + "/ActiveConnection/")]:
                    baja(r)
        despues(400, fin)

    def agrega(_r, args, _q):
        ajustes, _dev, punto, *_ = args
        # Como el de verdad: lo que no viene sale del punto de acceso.
        ssid = ajustes.get("802-11-wireless", {}).get("ssid") or objetos[punto][NM + ".AccessPoint"]["Ssid"].unpack()
        ssid = bytes(ssid).decode()
        con = conexion(ajustes.get("connection", {}).get("id", ssid), "802-11-wireless", "55555555-5555-4555-8555-%012d" % cuenta[0], ssid)
        lista()
        clave = ajustes.get("802-11-wireless-security", {}).get("psk")
        return con, sube(con, clave in (None, CONTRASENA))

    def borra(ruta, _a, _q):
        conex.pop(ruta, None)
        for r in [r for r in objetos if r.startswith(P + "/ActiveConnection/")]:
            if objetos[r][NM + ".Connection.Active"]["Connection"].unpack() == ruta:
                baja(r)
        quita(ruta)
        lista()

    def cambia(ruta, a, _q):
        """De lo que se le puede cambiar a una conexión, lo único que cambia nosbar."""
        solo = a[0].get("connection", {}).get("autoconnect", True)
        conex[ruta]["connection"]["autoconnect"] = V("b", solo)
        bus.emit_signal(None, ruta, NM + ".Settings.Connection", "Updated", None)

    def escanea(*_):
        def fin():
            if len(aps) == 6:
                aps.append(ap(7, "Red nueva", 55, PSK))
                pon(dev, NM + ".Device.Wireless", AccessPoints=V("ao", aps))
            pon(dev, NM + ".Device.Wireless", LastScan=V("x", int(time.clock_gettime(time.CLOCK_BOOTTIME) * 1000)))
        despues(1500, fin)

    def por_uuid(_r, a, _q):
        return V("(o)", (next(r for r, c in conex.items() if c["connection"]["uuid"].unpack() == a[0]),))

    def aplica(_r, a, _q):
        con = a[0]
        if con == "/":
            raise Falla(NM + ".UnknownConnection", "falso")
        return V("(o)", (sube(con, conex[con]["connection"]["id"].unpack() != "VPN caída", a[2]),))
    metodos.update({
        (NM, "WirelessEnabled"): radio,
        **{(NM + ".AgentManager", m): lambda *_: None for m in ("Register", "RegisterWithCapabilities", "Unregister")},
        (NM, "GetDevices"): lambda *_: V("(ao)", ([dev],)),
        (NM, "GetAllDevices"): lambda *_: V("(ao)", ([dev],)),
        (NM, "GetPermissions"): lambda *_: V("(a{ss})", ({},)),
        (NM, "GetDeviceByIpIface"): lambda _r, a, _q: V("(o)", (dev,)),
        (NM, "ActivateConnection"): aplica,
        (NM, "DeactivateConnection"): lambda _r, a, _q: baja(a[0]),
        (NM, "AddAndActivateConnection"): lambda r, a, q: V("(oo)", agrega(r, a, q)),
        (NM, "AddAndActivateConnection2"): lambda r, a, q: V("(ooa{sv})", (*agrega(r, a, q), {})),
        (NM + ".Settings", "ListConnections"): lambda *_: V("(ao)", (list(conex),)),
        (NM + ".Settings", "GetConnectionByUuid"): por_uuid,
        (NM + ".Settings.Connection", "GetSettings"): lambda r, *_: V("(a{sa{sv}})", (conex[r],)),
        (NM + ".Settings.Connection", "GetSecrets"): lambda r, *_: V("(a{sa{sv}})", ({},)),
        (NM + ".Settings.Connection", "Delete"): borra,
        (NM + ".Settings.Connection", "Update"): cambia,
        (NM + ".Settings.Connection", "Update2"): lambda r, a, q: cambia(r, a, q) or V("(a{sv})", ({},)),
        (NM + ".Device.Wireless", "GetAllAccessPoints"): lambda *_: V("(ao)", (aps,)),
        (NM + ".Device.Wireless", "GetAccessPoints"): lambda *_: V("(ao)", (aps,)),
        (NM + ".Device.Wireless", "RequestScan"): escanea,
    })
    sube(c1)


# ------------------------------------------------------------------ BlueZ

BZ = "org.bluez"
HCI = "/org/bluez/hci0"


def bluetooth():
    # La interfaz de un aparato solo está si hay uno guardado: si no, la mínima.
    adaptador = interfaz(BZ, HCI, BZ + ".Adapter1")
    if adaptador is None:
        return
    interfaz(BZ, "/org/bluez", BZ + ".AgentManager1")
    for r in real.call_sync(BZ, "/", "org.freedesktop.DBus.ObjectManager", "GetManagedObjects", None, None, 0, 2000, None).unpack()[0]:
        if "/dev_" in r and r.count("/") == 4:
            interfaz(BZ, r, BZ + ".Device1")
            break
    bateria = Gio.DBusNodeInfo.new_for_xml(
        f'<node><interface name="{BZ}.Battery1"><property name="Percentage" type="y" access="read"/><property name="Source" type="s" access="read"/></interface></node>').interfaces[0]
    aparato = infos.get(BZ + ".Device1") or Gio.DBusNodeInfo.new_for_xml(
        f'<node><interface name="{BZ}.Device1"><method name="Connect"/><method name="Disconnect"/><method name="Pair"/><method name="CancelPairing"/>'
        + "".join(f'<property name="{n}" type="{t}" access="{a}"/>' for n, t, a in [
            ("Address", "s", "read"), ("Name", "s", "read"), ("Alias", "s", "readwrite"), ("Icon", "s", "read"), ("Paired", "b", "read"),
            ("Bonded", "b", "read"), ("Trusted", "b", "readwrite"), ("Connected", "b", "read"), ("RSSI", "n", "read"), ("Adapter", "o", "read")])
        + "</interface></node>").interfaces[0]
    administrador("/", "/org/bluez")
    # Como en bluez: cada programa registra el suyo, y el primero de la fila contesta lo que nadie de
    # aquí empezó.
    agentes = []
    fallo = []

    def nuevo(dir_, nombre, icono, par=False, conectado=False, confia=False, rssi=None, carga=None):
        ruta = f"{HCI}/dev_{dir_.replace(':', '_')}"
        p = {"Address": V("s", dir_), "Name": V("s", nombre), "Alias": V("s", nombre), "Icon": V("s", icono), "Paired": V("b", par),
             "Bonded": V("b", par), "Trusted": V("b", confia), "Connected": V("b", conectado), "Adapter": V("o", HCI)}
        if rssi is not None:
            p["RSSI"] = V("n", rssi)
        if not nombre:
            # Sin nombre: bluez no pone `Name`, y su alias es la dirección con guiones.
            del p["Name"]
            p["Alias"] = V("s", dir_.replace(":", "-"))
        if carga is not None:
            cargas[ruta] = carga
        extra = {"b": pila(ruta)} if conectado and carga is not None else {}
        objeto(ruta, d=(aparato, p), **extra)
        return ruta

    cargas = {}

    def pila(ruta):
        return bateria, {"Percentage": V("y", cargas[ruta]), "Source": V("s", "falso")}

    objeto("/org/bluez", a=(infos.get(BZ + ".AgentManager1"), {}))
    uso = {"Address": V("s", "02:00:00:00:00:AA"), "AddressType": V("s", "public"), "Name": V("s", "falso"),
           "Alias": V("s", "falso"), "Class": V("u", 0), "Powered": V("b", True), "PowerState": V("s", "on"), "DiscoverableTimeout": V("u", 180),
           "Discoverable": V("b", False), "Pairable": V("b", True), "Discovering": V("b", False), "UUIDs": V("as", [])}
    objeto(HCI, a=(adaptador, uso))
    nuevo("AA:00:00:00:00:01", "Headphones", "audio-headset", par=True, conectado=True, confia=True, carga=70)
    nuevo("AA:00:00:00:00:02", "Mouse", "input-mouse", par=True, confia=True, carga=45)
    nuevo("AA:00:00:00:00:03", "Phone", "phone", confia=True)
    # Uno que se conecta y otro que nunca contesta.
    nuevo("AA:00:00:00:00:04", "Earbuds", "audio-headset", par=True, confia=True, carga=82)
    nuevo("AA:00:00:00:00:05", "Speaker", "audio-card", par=True, confia=True)

    def suena(ruta, si):
        """Con uno de audio aparece su salida, y se va con él."""
        icono = objetos[ruta][BZ + ".Device1"]["Icon"].unpack()
        dir_ = ruta.rsplit("/dev_", 1)[1]
        nombre = f"bluez_output.{dir_}.1"
        if not icono.startswith("audio-") or dir_ == "AA_00_00_00_00_01":
            return
        if si:
            forma = "headset" if icono == "audio-headset" else "speaker"
            alias = objetos[ruta][BZ + ".Device1"]["Alias"].unpack()
            orden = ["load-module", "module-null-sink", f"sink_name={nombre}",
                     f"sink_properties='device.bus=bluetooth device.form_factor={forma} device.description=\"{alias}\"'"]
        elif ruta in salidas:
            orden = ["unload-module", salidas.pop(ruta)]
        else:
            return
        r = subprocess.run(["pactl", "-s", f"unix:{R}/pulse/native", *orden], capture_output=True, text=True, timeout=5)
        apunta(f"pactl {orden[0]} {nombre} -> {(r.stdout or r.stderr).strip()}")
        if si:
            salidas[ruta] = r.stdout.strip()

    salidas = {}

    def busca(*_):
        """Lo que hay cerca: uno que pregunta si coincide el código, uno que entra solo, uno que pide su
        PIN (0000) y uno que no dice cómo se llama."""
        pon(HCI, BZ + ".Adapter1", Discovering=V("b", True))
        for i, (d, n, ic, fuerza) in enumerate([
                ("BB:00:00:00:00:01", "Keyboard", "input-keyboard", -62), ("BB:00:00:00:00:02", "Kitchen speaker", "audio-card", -48),
                ("BB:00:00:00:00:03", "GPS viejo", "", -74), ("BB:00:00:00:00:04", "", "", -40)]):
            def aparece(d=d, n=n, ic=ic, fuerza=fuerza):
                ruta = f"{HCI}/dev_{d.replace(':', '_')}"
                if not uso["Discovering"].unpack():
                    return
                if ruta in objetos:
                    pon(ruta, BZ + ".Device1", RSSI=V("n", fuerza))
                else:
                    nuevo(d, n, ic, rssi=fuerza, carga=88 if ic == "audio-card" else None)
            despues(700 * (i + 1), aparece)

    def para(*_):
        pon(HCI, BZ + ".Adapter1", Discovering=V("b", False))
        for r in [r for r in objetos if "/dev_" in r]:
            if objetos[r][BZ + ".Device1"].pop("RSSI", None):
                bus.emit_signal(None, r, "org.freedesktop.DBus.Properties", "PropertiesChanged", V("(sa{sv}as)", (BZ + ".Device1", {}, ["RSSI"])))

    def conecta(ruta, _a, _q):
        def fin(inv):
            def ya():
                if "/dev_AA" in ruta and (ruta.endswith("_05") or ruta.endswith("_02") and not fallo):
                    if ruta.endswith("_02"):
                        fallo.append(1)
                    inv.return_dbus_error("org.bluez.Error.Failed", "br-connection-page-timeout")
                    return
                pon(ruta, BZ + ".Device1", Connected=V("b", True))
                inv.return_value(None)
                despues(700, carga)
                despues(600, suena, ruta, True)

            def carga():
                if ruta in cargas and ruta in objetos and BZ + ".Battery1" not in objetos[ruta]:
                    junta(ruta, *pila(ruta))
                    anuncia(ruta, {BZ + ".Battery1": objetos[ruta][BZ + ".Battery1"]})
            despues(900, ya)
        raise Luego(fin)

    def suelta(ruta, *_):
        pon(ruta, BZ + ".Device1", Connected=V("b", False))
        suena(ruta, False)
        if objetos[ruta].pop(BZ + ".Battery1", None):
            bus.unregister_object(ids[ruta].pop())
            bus.emit_signal(None, "/", "org.freedesktop.DBus.ObjectManager", "InterfacesRemoved", V("(oas)", (ruta, [BZ + ".Battery1"])))

    def pregunta(ruta, metodo, args, bien, quien=None):
        """Al agente de quien empezó, y si no tiene o no fue nadie de aquí, al primero de la fila."""
        a = next((a for a in agentes if a["quien"] == quien), agentes[0] if agentes else None)

        def llego(c, r):
            try:
                v = c.call_finish(r)
                apunta(f"agente {a['quien']} {metodo} -> {v.print_(True)}")
                bien(v.unpack() or True)
            except GLib.Error as e:
                apunta(f"agente {a['quien']} {metodo} -> {e.message}")
                bien(False)
        if a is None:
            bien(False)
            return
        bus.call(a["quien"], a["ruta"], BZ + ".Agent1", metodo, args, None, 0, 60000, None, llego)

    def empareja(ruta, _a, quien):
        def fin(inv):
            def listo(si):
                if si is True or si == ("0000",):
                    pon(ruta, BZ + ".Device1", Paired=V("b", True), Bonded=V("b", True))
                    inv.return_value(None)
                else:
                    inv.return_dbus_error("org.bluez.Error.AuthenticationRejected", "Authentication Rejected")
            if ruta.endswith("BB_00_00_00_00_01"):
                pregunta(ruta, "RequestConfirmation", V("(ou)", (ruta, 4821)), listo, quien)
            elif ruta.endswith("BB_00_00_00_00_03"):
                pregunta(ruta, "RequestPinCode", V("(o)", (ruta,)), listo, quien)
            else:
                despues(800, listo, True)
        raise Luego(fin)

    def registra(_r, a, quien):
        if any(x["quien"] == quien for x in agentes):
            raise Falla("org.bluez.Error.AlreadyExists", "Already Exists")
        agentes.append({"quien": quien, "ruta": a[0]})
        fila()

    def fila():
        apunta("agentes: " + " ".join(a["quien"] for a in agentes))

    def olvida(quien):
        if any(a["quien"] == quien for a in agentes):
            agentes[:] = [a for a in agentes if a["quien"] != quien]
            fila()

    def primero(_r, _a, quien):
        agentes.sort(key=lambda a: a["quien"] != quien)
        fila()
    bus.signal_subscribe("org.freedesktop.DBus", "org.freedesktop.DBus", "NameOwnerChanged", None, None, 0,
                         lambda _c, _s, _r, _i, _n, a: None if a.unpack()[2] else olvida(a.unpack()[0]))

    def energia(_r, si, _q):
        if uso["PowerState"].unpack() == "off-blocked":
            return False
        if si:
            pon(HCI, BZ + ".Adapter1", PowerState=V("s", "off-enabling"))
            despues(500, lambda: pon(HCI, BZ + ".Adapter1", Powered=V("b", True), PowerState=V("s", "on")))
        else:
            apaga("off")
        return False

    def apaga(estado):
        for r in [r for r in objetos if "/dev_" in r]:
            suelta(r)
        pon(HCI, BZ + ".Adapter1", Powered=V("b", False), PowerState=V("s", estado), Discoverable=V("b", False), Discovering=V("b", False))

    metodos.update({
        (BZ + ".Adapter1", "StartDiscovery"): busca, (BZ + ".Adapter1", "StopDiscovery"): para,
        (BZ + ".Adapter1", "RemoveDevice"): lambda _r, a, _q: quita(a[0]),
        (BZ + ".Adapter1", "Powered"): energia,
        (BZ + ".Device1", "Connect"): conecta, (BZ + ".Device1", "Pair"): empareja, (BZ + ".Device1", "CancelPairing"): lambda *_: None,
        (BZ + ".Device1", "Disconnect"): suelta,
        (BZ + ".AgentManager1", "RegisterAgent"): registra, (BZ + ".AgentManager1", "RequestDefaultAgent"): primero,
        (BZ + ".AgentManager1", "UnregisterAgent"): lambda _r, _a, q: olvida(q),
    })
    global pide

    def pide(que):
        ruta = f"{HCI}/dev_AA_00_00_00_00_03"
        nada = lambda _s: None  # noqa: E731
        if que == "bloquea":
            return apaga("off-blocked")
        if que == "desbloquea":
            return pon(HCI, BZ + ".Adapter1", PowerState=V("s", "off"))
        if que == "quita":
            return [quita(r) for r in list(objetos) if r.startswith(HCI)]
        metodo, args = {
            "confirmar": ("RequestConfirmation", V("(ou)", (ruta, 123456))), "clave": ("RequestPasskey", V("(o)", (ruta,))),
            "pin": ("RequestPinCode", V("(o)", (ruta,))), "enseña": ("DisplayPasskey", V("(ouq)", (ruta, 998877, 2))),
            "servicio": ("AuthorizeService", V("(os)", (ruta, "0000110b-0000-1000-8000-00805f9b34fb")))}[que]
        pregunta(ruta, metodo, args, nada)


def pide(_que):
    pass


# ------------------------------------------------------------------ asusd, perfiles y logind

def asus():
    D, J = "xyz.ljones.Asusd", "/xyz/ljones"
    if interfaz(D, J, "xyz.ljones.Platform") is None:
        return
    armeria = interfaz(D, J + "/asus_armoury/nv_tgp", "xyz.ljones.AsusArmoury")
    xml = real.call_sync(D, J + "/aura", "org.freedesktop.DBus.Introspectable", "Introspect", None, None, 0, 2000, None).unpack()[0]
    luces = [n.path for n in Gio.DBusNodeInfo.new_for_xml(xml).nodes]
    objeto(J, p=(infos["xyz.ljones.Platform"], {
        "PlatformProfile": V("u", 0), "PlatformProfileChoices": V("au", [3, 2, 0, 1]), "PlatformProfileOnAc": V("u", 1),
        "PlatformProfileOnBattery": V("u", 2), "ChangePlatformProfileOnAc": V("b", False), "ChangePlatformProfileOnBattery": V("b", False),
        "ChargeControlEndThreshold": V("y", 80), "EnablePptGroup": V("b", True), "PlatformProfileLinkedEpp": V("b", True),
        "ProfileBalancedEpp": V("u", 3), "ProfilePerformanceEpp": V("u", 1), "ProfileQuietEpp": V("u", 4), "Version": V("s", "6.5.0"),
        "DisableNvidiaPowerdOnBattery": V("b", True)}), f=(infos.get("xyz.ljones.FanCurves"), {}))
    curva = [["CPU", (2, 28, 38, 58, 63, 102, 124, 175), (30, 54, 57, 60, 63, 66, 69, 72), False],
             ["GPU", (2, 7, 25, 45, 51, 104, 122, 165), (30, 58, 60, 63, 66, 69, 72, 75), False],
             ["MID", (20, 20, 40, 89, 145, 145, 200, 244), (30, 54, 57, 60, 63, 66, 69, 72), False]]
    fabrica = [list(c) for c in curva]

    def escribe(_r, a, _q):
        for i, c in enumerate(curva):
            if c[0] == a[1][0]:
                curva[i] = list(a[1])

    def prende(_r, a, _q):
        for c in curva:
            c[3] = a[1]
    F = "xyz.ljones.FanCurves"
    metodos.update({
        (F, "FanCurveData"): lambda *_: V("(a(s(yyyyyyyy)(yyyyyyyy)b))", ([tuple(c) for c in curva],)),
        (F, "SetFanCurve"): escribe, (F, "SetFanCurvesEnabled"): prende,
        (F, "SetCurvesToDefaults"): lambda *_: curva.__setitem__(slice(None), [list(c) for c in fabrica]),
        ("xyz.ljones.Platform", "OneShotFullCharge"): lambda *_: None,
    })
    for n, valor, minimo, maximo, posibles in [("panel_overdrive", 1, 0, 1, [0, 1]), ("gpu_mux_mode", 1, 0, 1, [0, 1]), ("dgpu_disable", 0, 0, 1, [0, 1]),
                                               ("nv_dynamic_boost", 20, 5, 25, []), ("nv_temp_target", 80, 75, 87, []), ("nv_tgp", 80, 55, 85, []),
                                               ("ppt_pl1_spl", 65, 15, 80, []), ("ppt_pl2_sppt", 70, 35, 80, []), ("ppt_pl3_fppt", 80, 35, 95, [])]:
        objeto(f"{J}/asus_armoury/{n}", a=(armeria, {
            "CurrentValue": V("i", valor), "MinValue": V("i", minimo), "MaxValue": V("i", maximo), "PossibleValues": V("ai", posibles),
            "ScalarIncrement": V("i", 1), "DefaultValue": V("i", valor), "Name": V("s", n)}))
    for l in luces[:1]:
        aura = interfaz(D, f"{J}/aura/{l}", "xyz.ljones.Aura")
        objeto(f"{J}/aura/{l}", a=(aura, {
            "Brightness": V("u", 2), "SupportedBrightness": V("au", [0, 1, 2, 3]), "SupportedBasicModes": V("au", [0, 1, 2]),
            "LedMode": V("u", 0), "LedModeData": V("(uu(yyy)(yyy)ss)", (0, 0, (166, 0, 0), (0, 0, 0), "Med", "Right"))}))


def perfiles():
    N, R_ = "org.freedesktop.UPower.PowerProfiles", "/org/freedesktop/UPower/PowerProfiles"
    i = interfaz(N, R_, N)
    if i:
        objeto(R_, p=(i, {"ActiveProfile": V("s", "balanced"), "PerformanceDegraded": V("s", ""), "PerformanceInhibited": V("s", ""),
                          "Profiles": V("aa{sv}", [{"Profile": V("s", p), "Driver": V("s", "falso")} for p in ("power-saver", "balanced", "performance")]),
                          "Actions": V("as", []), "ActiveProfileHolds": V("aa{sv}", []), "Version": V("s", "0.30"), "BatteryAware": V("b", True), "ActionsInfo": V("aa{sv}", [])}))


def sesion():
    N, R_ = "org.freedesktop.login1", "/org/freedesktop/login1"
    M = N + ".Manager"
    objeto(R_, m=(interfaz(N, R_, M), {"PreparingForSleep": V("b", False)}))
    for m in ("CanSuspend", "CanHibernate"):
        metodos[M, m] = lambda *_: V("(s)", ("yes",))


for parte, nombre in [(red, NM), (bluetooth, BZ), (asus, "xyz.ljones.Asusd"), (perfiles, "org.freedesktop.UPower.PowerProfiles"), (sesion, "org.freedesktop.login1")]:
    # SIN="red bluetooth …": lo que esa máquina no tiene (equipos.sh).
    if parte.__name__ in os.environ.get("SIN", "").split():
        continue
    parte()
    Gio.bus_own_name_on_connection(bus, nombre, 0, None, None)


def control(_c, _q, _r, _i, metodo, args, inv):
    if metodo == "Pon":
        ruta, iface, prop, _ = args.unpack()
        pon(ruta, iface, **{prop: args.get_child_value(3).get_variant()})
    else:
        pide(args.unpack()[0])
    inv.return_value(None)


bus.register_object("/", Gio.DBusNodeInfo.new_for_xml(FALSO).interfaces[0], control, None, None)
Gio.bus_own_name_on_connection(bus, "dev.nosfeik.Falso", 0, None, None)
apunta("listo")
GLib.MainLoop().run()
