#!/usr/bin/env python3
"""Fake tray items and a fake MPRIS player on the session bus of a test
session, for the bar's view transitions (tools/transition_bench.py).

  fake_bar_services.py tray N   N StatusNotifierItems; SIGUSR1 adds one,
                                SIGUSR2 takes the last one away.
  fake_bar_services.py mpris    one player ("fakeplayer"); SIGUSR1 toggles
                                play/pause, SIGUSR2 goes to the next track.

Only for the private bus of a test session: never run it on the user's bus.
"""
import os, signal, sys

from gi.repository import Gio, GLib

ICONS = ['audio-volume-high', 'network-wireless', 'bluetooth', 'mail-unread', 'weather-clear',
         'battery-good', 'printer', 'camera-photo']
TRACKS = [('Daft Punk', 'Digital Love'), ('Air', 'La femme d\'argent'),
          ('Justice', 'D.A.N.C.E.'), ('Phoenix', 'Lisztomania')]

SNI_XML = """<node><interface name="org.kde.StatusNotifierItem">
<property name="Category" type="s" access="read"/><property name="Id" type="s" access="read"/>
<property name="Title" type="s" access="read"/><property name="Status" type="s" access="read"/>
<property name="IconName" type="s" access="read"/><property name="ItemIsMenu" type="b" access="read"/>
<method name="Activate"><arg type="i" direction="in"/><arg type="i" direction="in"/></method>
</interface></node>"""

MPRIS_XML = """<node><interface name="org.mpris.MediaPlayer2">
<property name="Identity" type="s" access="read"/><method name="Raise"/>
</interface><interface name="org.mpris.MediaPlayer2.Player">
<property name="PlaybackStatus" type="s" access="read"/><property name="Metadata" type="a{sv}" access="read"/>
<property name="CanPlay" type="b" access="read"/><property name="CanPause" type="b" access="read"/>
<property name="CanGoNext" type="b" access="read"/><property name="CanGoPrevious" type="b" access="read"/>
<property name="Position" type="x" access="read"/><property name="Volume" type="d" access="read"/>
<method name="PlayPause"/><method name="Play"/><method name="Pause"/><method name="Next"/><method name="Previous"/>
</interface></node>"""


def bus():
    return Gio.bus_get_sync(Gio.BusType.SESSION, None)


class Tray:
    def __init__(self, conn, n):
        self.conn, self.items = conn, []
        self.node = Gio.DBusNodeInfo.new_for_xml(SNI_XML)
        for _ in range(n):
            self.add()

    def add(self):
        i = len(self.items)
        name = f'org.kde.StatusNotifierItem-{os.getpid()}-{i + 1}'
        # One connection per item: dropping it unregisters the item.
        conn = Gio.DBusConnection.new_for_address_sync(
            os.environ['DBUS_SESSION_BUS_ADDRESS'],
            Gio.DBusConnectionFlags.AUTHENTICATION_CLIENT | Gio.DBusConnectionFlags.MESSAGE_BUS_CONNECTION, None, None)
        props = {'Category': GLib.Variant('s', 'ApplicationStatus'), 'Id': GLib.Variant('s', f'fake{i}'),
                 'Title': GLib.Variant('s', f'Fake {i + 1}'), 'Status': GLib.Variant('s', 'Active'),
                 'IconName': GLib.Variant('s', ICONS[i % len(ICONS)]), 'ItemIsMenu': GLib.Variant('b', False)}
        conn.register_object('/StatusNotifierItem', self.node.interfaces[0],
                             lambda *a: a[-1].return_value(None), lambda c, s, p, i, prop: props[prop], None)
        conn.call_sync('org.freedesktop.DBus', '/org/freedesktop/DBus', 'org.freedesktop.DBus', 'RequestName',
                       GLib.Variant('(su)', (name, 4)), None, Gio.DBusCallFlags.NONE, -1, None)
        conn.call_sync('org.kde.StatusNotifierWatcher', '/StatusNotifierWatcher', 'org.kde.StatusNotifierWatcher',
                       'RegisterStatusNotifierItem', GLib.Variant('(s)', (name,)), None,
                       Gio.DBusCallFlags.NONE, -1, None)
        self.items.append(conn)

    def remove(self):
        if self.items:
            self.items.pop().close_sync(None)


class Player:
    def __init__(self, conn):
        self.conn, self.playing, self.track = conn, True, 0
        node = Gio.DBusNodeInfo.new_for_xml(MPRIS_XML)
        for iface in node.interfaces:
            conn.register_object('/org/mpris/MediaPlayer2', iface, self.call, self.get, None)
        Gio.bus_own_name_on_connection(conn, 'org.mpris.MediaPlayer2.fakeplayer', 0, None, None)

    def metadata(self):
        artist, title = TRACKS[self.track % len(TRACKS)]
        return GLib.Variant('a{sv}', {'xesam:artist': GLib.Variant('as', [artist]),
                                      'xesam:title': GLib.Variant('s', title),
                                      'mpris:length': GLib.Variant('x', 215_000_000),
                                      'mpris:trackid': GLib.Variant('o', f'/fake/{self.track}')})

    def get(self, conn, sender, path, iface, prop):
        return {
            'Identity': GLib.Variant('s', 'Fake player'),
            'PlaybackStatus': GLib.Variant('s', 'Playing' if self.playing else 'Paused'),
            'Metadata': self.metadata(), 'CanPlay': GLib.Variant('b', True), 'CanPause': GLib.Variant('b', True),
            'CanGoNext': GLib.Variant('b', True), 'CanGoPrevious': GLib.Variant('b', True),
            'Position': GLib.Variant('x', 0), 'Volume': GLib.Variant('d', 1.0),
        }[prop]

    def call(self, conn, sender, path, iface, method, params, inv):
        if method in ('PlayPause', 'Play', 'Pause'):
            self.toggle()
        elif method == 'Next':
            self.next()
        elif method == 'Previous':
            self.track = max(0, self.track - 1)
            self.changed('Metadata')
        inv.return_value(None)

    def changed(self, *props):
        vals = {p: self.get(None, None, None, None, p) for p in props}
        self.conn.emit_signal(None, '/org/mpris/MediaPlayer2', 'org.freedesktop.DBus.Properties', 'PropertiesChanged',
                              GLib.Variant('(sa{sv}as)', ('org.mpris.MediaPlayer2.Player', vals, [])))

    def toggle(self):
        self.playing = not self.playing
        self.changed('PlaybackStatus')

    def next(self):
        self.track += 1
        self.changed('Metadata')


def main():
    if len(sys.argv) < 2 or sys.argv[1] not in ('tray', 'mpris'):
        sys.exit(__doc__)
    loop = GLib.MainLoop()
    if sys.argv[1] == 'tray':
        t = Tray(bus(), int(sys.argv[2]) if len(sys.argv) > 2 else 1)
        on1, on2 = t.add, t.remove
    else:
        p = Player(bus())
        on1, on2 = p.toggle, p.next
    for sig, f in ((signal.SIGUSR1, on1), (signal.SIGUSR2, on2)):
        GLib.unix_signal_add(GLib.PRIORITY_DEFAULT, sig, lambda f=f: (f(), True)[1])
    GLib.unix_signal_add(GLib.PRIORITY_DEFAULT, signal.SIGTERM, lambda: (loop.quit(), False)[1])
    loop.run()


if __name__ == '__main__':
    main()
