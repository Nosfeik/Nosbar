#!/usr/bin/env python3
"""A fake MPRIS player for the transition bench (session bus only).

Owns org.mpris.MediaPlayer2.<name> on DBUS_SESSION_BUS_ADDRESS and plays a
fixed playlist: Next/Previous change title, artist, cover and length (so the
media popup has a track change to animate), PlayPause toggles the status,
Volume and Position are writable. Covers are PNGs made with ImageMagick in
--covers (one per track). Never touches the system bus.

  python3 tools/fake_mpris.py --name spotify --covers /tmp/covers
"""
import argparse, pathlib, subprocess, sys

from gi.repository import Gio, GLib

XML = '''
<node>
  <interface name="org.mpris.MediaPlayer2">
    <method name="Raise"/><method name="Quit"/>
    <property name="Identity" type="s" access="read"/>
    <property name="CanQuit" type="b" access="read"/>
    <property name="CanRaise" type="b" access="read"/>
    <property name="HasTrackList" type="b" access="read"/>
    <property name="DesktopEntry" type="s" access="read"/>
    <property name="SupportedUriSchemes" type="as" access="read"/>
    <property name="SupportedMimeTypes" type="as" access="read"/>
  </interface>
  <interface name="org.mpris.MediaPlayer2.Player">
    <method name="Next"/><method name="Previous"/><method name="Pause"/>
    <method name="PlayPause"/><method name="Stop"/><method name="Play"/>
    <method name="Seek"><arg direction="in" name="Offset" type="x"/></method>
    <method name="SetPosition"><arg direction="in" name="TrackId" type="o"/><arg direction="in" name="Position" type="x"/></method>
    <method name="OpenUri"><arg direction="in" name="Uri" type="s"/></method>
    <signal name="Seeked"><arg name="Position" type="x"/></signal>
    <property name="PlaybackStatus" type="s" access="read"/>
    <property name="LoopStatus" type="s" access="readwrite"/>
    <property name="Rate" type="d" access="readwrite"/>
    <property name="Shuffle" type="b" access="readwrite"/>
    <property name="Metadata" type="a{sv}" access="read"/>
    <property name="Volume" type="d" access="readwrite"/>
    <property name="Position" type="x" access="read"/>
    <property name="MinimumRate" type="d" access="read"/>
    <property name="MaximumRate" type="d" access="read"/>
    <property name="CanGoNext" type="b" access="read"/>
    <property name="CanGoPrevious" type="b" access="read"/>
    <property name="CanPlay" type="b" access="read"/>
    <property name="CanPause" type="b" access="read"/>
    <property name="CanSeek" type="b" access="read"/>
    <property name="CanControl" type="b" access="read"/>
  </interface>
</node>
'''
PATH = '/org/mpris/MediaPlayer2'
PLAYER = 'org.mpris.MediaPlayer2.Player'
TRACKS = [
    ('Midnight City', 'M83', '#ff7a59', '#7b2ff7', 243),
    ('Instant Crush', 'Daft Punk', '#00c9a7', '#1e3a8a', 337),
    ('Redbone', 'Childish Gambino', '#f9d423', '#e65c00', 327),
    ('Breathe Deeper', 'Tame Impala', '#43cea2', '#185a9d', 372),
]


class Player:
    def __init__(self, args):
        self.args = args
        self.index, self.playing, self.volume = 0, True, 0.6
        self.position_us, self.shuffle, self.loop = 42_000_000, False, 'None'
        self.covers = pathlib.Path(args.covers)
        self.covers.mkdir(parents=True, exist_ok=True)
        for i, (_, _, a, b, _) in enumerate(TRACKS):
            f = self.covers / f'cover{i}.png'
            if not f.exists():
                subprocess.run(['magick', '-size', '400x400', f'gradient:{a}-{b}', '-virtual-pixel', 'mirror',
                                '-distort', 'SRT', str(30 * i), str(f)], check=True)
        self.node = Gio.DBusNodeInfo.new_for_xml(XML)
        self.conn = Gio.bus_get_sync(Gio.BusType.SESSION, None)
        for iface in self.node.interfaces:
            self.conn.register_object(PATH, iface, self.call, self.get, self.set)
        Gio.bus_own_name_on_connection(self.conn, f'org.mpris.MediaPlayer2.{args.name}',
                                       Gio.BusNameOwnerFlags.NONE, None, None)

    def metadata(self):
        title, artist, _, _, length = TRACKS[self.index]
        return {
            'mpris:trackid': GLib.Variant('o', f'/fake/track/{self.index}'),
            'xesam:title': GLib.Variant('s', title),
            'xesam:artist': GLib.Variant('as', [artist]),
            'mpris:artUrl': GLib.Variant('s', (self.covers / f'cover{self.index}.png').as_uri()),
            'mpris:length': GLib.Variant('x', length * 1_000_000),
        }

    def props(self, iface):
        if iface == 'org.mpris.MediaPlayer2':
            return {'Identity': GLib.Variant('s', self.args.name.title()), 'CanQuit': GLib.Variant('b', False),
                    'CanRaise': GLib.Variant('b', False), 'HasTrackList': GLib.Variant('b', False),
                    'DesktopEntry': GLib.Variant('s', self.args.name),
                    'SupportedUriSchemes': GLib.Variant('as', []), 'SupportedMimeTypes': GLib.Variant('as', [])}
        return {
            'PlaybackStatus': GLib.Variant('s', 'Playing' if self.playing else 'Paused'),
            'LoopStatus': GLib.Variant('s', self.loop), 'Rate': GLib.Variant('d', 1.0),
            'Shuffle': GLib.Variant('b', self.shuffle), 'Metadata': GLib.Variant('a{sv}', self.metadata()),
            'Volume': GLib.Variant('d', self.volume), 'Position': GLib.Variant('x', self.position_us),
            'MinimumRate': GLib.Variant('d', 1.0), 'MaximumRate': GLib.Variant('d', 1.0),
            'CanGoNext': GLib.Variant('b', True), 'CanGoPrevious': GLib.Variant('b', True),
            'CanPlay': GLib.Variant('b', True), 'CanPause': GLib.Variant('b', True),
            'CanSeek': GLib.Variant('b', True), 'CanControl': GLib.Variant('b', True),
        }

    def changed(self, *names):
        p = self.props(PLAYER)
        self.conn.emit_signal(None, PATH, 'org.freedesktop.DBus.Properties', 'PropertiesChanged',
                              GLib.Variant('(sa{sv}as)', (PLAYER, {n: p[n] for n in names}, [])))

    def call(self, conn, sender, path, iface, method, params, inv):
        if method == 'Next':
            self.index = (self.index + 1) % len(TRACKS)
            self.position_us = 0
            self.changed('Metadata', 'Position')
        elif method == 'Previous':
            self.index = (self.index - 1) % len(TRACKS)
            self.position_us = 0
            self.changed('Metadata', 'Position')
        elif method in ('PlayPause', 'Play', 'Pause', 'Stop'):
            self.playing = {'PlayPause': not self.playing, 'Play': True}.get(method, False)
            self.changed('PlaybackStatus')
        elif method == 'SetPosition':
            self.position_us = params.unpack()[1]
        elif method == 'Seek':
            self.position_us = max(0, self.position_us + params.unpack()[0])
        inv.return_value(None)

    def get(self, conn, sender, path, iface, name):
        return self.props(iface).get(name)

    def set(self, conn, sender, path, iface, name, value):
        v = value.unpack()
        if name == 'Volume':
            self.volume = max(0.0, min(1.0, v))
        elif name == 'Shuffle':
            self.shuffle = bool(v)
        elif name == 'LoopStatus':
            self.loop = v
        self.changed(name)
        return True

    def tick(self):
        if self.playing:
            self.position_us += 1_000_000
        return True


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument('--name', default='spotify')
    ap.add_argument('--covers', required=True)
    a = ap.parse_args()
    p = Player(a)
    GLib.timeout_add_seconds(1, p.tick)
    GLib.MainLoop().run()


if __name__ == '__main__':
    sys.exit(main())
