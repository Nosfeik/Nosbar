#!/usr/bin/env python3
"""Test-only stand-in for logind on a private bus (never the real system bus).

    DBUS_SYSTEM_BUS_ADDRESS=unix:path=... scripts/dev/fake-logind.py LOG

Owns org.freedesktop.login1 on $DBUS_SYSTEM_BUS_ADDRESS and serves what the
bar's lock before sleep uses: Manager.Inhibit (a pipe whose read end is kept
here, so it sees when every copy of the inhibitor is closed, like logind),
the InhibitDelayMaxUSec property (5 s, or $FAKE_LOGIND_DELAY_USEC) and the
PrepareForSleep signal:
SIGUSR1 sends PrepareForSleep(true), SIGUSR2 PrepareForSleep(false).
Every event goes to LOG with a monotonic timestamp.
"""
import os
import signal
import sys
import time

import dbus
import dbus.service
from dbus.mainloop.glib import DBusGMainLoop
from gi.repository import GLib, GLibUnix

IFACE = "org.freedesktop.login1.Manager"
DELAY_USEC = int(os.environ.get("FAKE_LOGIND_DELAY_USEC", 5_000_000))
LOG = sys.argv[1]
ADDRESS = os.environ.get("DBUS_SYSTEM_BUS_ADDRESS", "")
if not ADDRESS or "/run/dbus/" in ADDRESS:
    sys.exit("fake-logind: DBUS_SYSTEM_BUS_ADDRESS must point at a private bus")


def log(msg):
    with open(LOG, "a") as f:
        f.write(f"{time.monotonic():.3f} {msg}\n")


DBusGMainLoop(set_as_default=True)
bus = dbus.bus.BusConnection(ADDRESS)


class Manager(dbus.service.Object):
    def __init__(self):
        super().__init__(bus, "/org/freedesktop/login1")
        self.count = 0

    @dbus.service.method(IFACE, in_signature="ssss", out_signature="h")
    def Inhibit(self, what, who, why, mode):
        self.count += 1
        n = self.count
        r, w = os.pipe()

        def released(fd, _cond):
            log(f"released {n}")
            os.close(fd)
            return False

        GLib.io_add_watch(r, GLib.IO_HUP | GLib.IO_ERR, released)
        fd = dbus.types.UnixFd(w)  # dbus-python keeps its own duplicate
        os.close(w)
        log(f"inhibit {n} {what} {mode} by {who}")
        return fd

    @dbus.service.signal(IFACE, signature="b")
    def PrepareForSleep(self, start):
        log(f"PrepareForSleep {bool(start)}")

    @dbus.service.method(dbus.PROPERTIES_IFACE, in_signature="ss", out_signature="v")
    def Get(self, iface, prop):
        if prop == "InhibitDelayMaxUSec":
            return dbus.UInt64(DELAY_USEC)
        raise dbus.exceptions.DBusException(prop, name="org.freedesktop.DBus.Error.UnknownProperty")

    @dbus.service.method(dbus.PROPERTIES_IFACE, in_signature="s", out_signature="a{sv}")
    def GetAll(self, iface):
        return dbus.Dictionary({"InhibitDelayMaxUSec": dbus.UInt64(DELAY_USEC)}, signature="sv")


manager = Manager()
name = dbus.service.BusName("org.freedesktop.login1", bus)
GLibUnix.signal_add(GLib.PRIORITY_DEFAULT, signal.SIGUSR1, lambda: manager.PrepareForSleep(True) or True)
GLibUnix.signal_add(GLib.PRIORITY_DEFAULT, signal.SIGUSR2, lambda: manager.PrepareForSleep(False) or True)
log("ready")
GLib.MainLoop().run()
