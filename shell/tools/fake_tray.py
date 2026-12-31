#!/usr/bin/env python3
"""A fake tray item (StatusNotifierItem + com.canonical.dbusmenu) for the
transition bench, on the session bus only.

Registers with the bar's StatusNotifierWatcher and serves a small menu with
a submenu, a separator and a check item, so the tray menu has pages to
slide between. Clicks are only logged.

  python3 tools/fake_tray.py
"""
import os, sys, time

from gi.repository import Gio, GLib

XML = '''
<node>
  <interface name="org.kde.StatusNotifierItem">
    <method name="Activate"><arg name="x" type="i" direction="in"/><arg name="y" type="i" direction="in"/></method>
    <method name="SecondaryActivate"><arg name="x" type="i" direction="in"/><arg name="y" type="i" direction="in"/></method>
    <method name="ContextMenu"><arg name="x" type="i" direction="in"/><arg name="y" type="i" direction="in"/></method>
    <method name="Scroll"><arg name="delta" type="i" direction="in"/><arg name="orientation" type="s" direction="in"/></method>
    <property name="Category" type="s" access="read"/>
    <property name="Id" type="s" access="read"/>
    <property name="Title" type="s" access="read"/>
    <property name="Status" type="s" access="read"/>
    <property name="IconName" type="s" access="read"/>
    <property name="IconThemePath" type="s" access="read"/>
    <property name="Menu" type="o" access="read"/>
    <property name="ItemIsMenu" type="b" access="read"/>
  </interface>
  <interface name="com.canonical.dbusmenu">
    <method name="GetLayout">
      <arg type="i" name="parentId" direction="in"/><arg type="i" name="recursionDepth" direction="in"/>
      <arg type="as" name="propertyNames" direction="in"/>
      <arg type="u" name="revision" direction="out"/><arg type="(ia{sv}av)" name="layout" direction="out"/>
    </method>
    <method name="AboutToShow"><arg type="i" name="id" direction="in"/><arg type="b" name="needUpdate" direction="out"/></method>
    <method name="Event">
      <arg type="i" name="id" direction="in"/><arg type="s" name="eventId" direction="in"/>
      <arg type="v" name="data" direction="in"/><arg type="u" name="timestamp" direction="in"/>
    </method>
    <property name="Version" type="u" access="read"/>
    <property name="Status" type="s" access="read"/>
    <property name="TextDirection" type="s" access="read"/>
  </interface>
</node>
'''
ITEM_PATH, MENU_PATH = '/StatusNotifierItem', '/MenuBar'

# id: (label, props, children)
MENU = {
    0: ('', {}, [1, 2, 3, 4, 5, 6]),
    1: ('_Open window', {}, []),
    2: ('Preferences', {'children-display': 'submenu'}, [21, 22, 23, 24]),
    3: ('', {'type': 'separator'}, []),
    4: ('Do not disturb', {'toggle-type': 'checkmark', 'toggle-state': 1}, []),
    5: ('Sync now', {'enabled': False}, []),
    6: ('_Quit', {}, []),
    21: ('General', {}, []),
    22: ('Notifications', {'toggle-type': 'checkmark', 'toggle-state': 0}, []),
    23: ('Appearance', {}, []),
    24: ('Shortcuts', {}, []),
}


def node(i, depth):
    label, extra, children = MENU[i]
    props = {'label': GLib.Variant('s', label)} if label else {}
    for k, v in extra.items():
        props[k] = GLib.Variant('b', v) if isinstance(v, bool) else GLib.Variant('i', v) if isinstance(v, int) else GLib.Variant('s', v)
    kids = [GLib.Variant('(ia{sv}av)', node(c, depth - 1)) for c in children] if depth != 0 else []
    return (i, props, kids)


def call(conn, sender, path, iface, method, params, inv):
    if method == 'GetLayout':
        parent, depth, _ = params.unpack()
        inv.return_value(GLib.Variant('(u(ia{sv}av))', (1, node(parent if parent in MENU else 0, depth))))
    elif method == 'AboutToShow':
        inv.return_value(GLib.Variant('(b)', (False,)))
    else:
        print('fake_tray:', method, params, flush=True)
        inv.return_value(None)


def get(conn, sender, path, iface, name):
    if iface == 'com.canonical.dbusmenu' and name == 'Status':
        return GLib.Variant('s', 'normal')
    return {
        'Category': GLib.Variant('s', 'ApplicationStatus'), 'Id': GLib.Variant('s', 'fake-tray'),
        'Title': GLib.Variant('s', 'Fake app'), 'Status': GLib.Variant('s', 'Active'),
        'IconName': GLib.Variant('s', 'preferences-system'), 'IconThemePath': GLib.Variant('s', ''),
        'Menu': GLib.Variant('o', MENU_PATH), 'ItemIsMenu': GLib.Variant('b', False),
        'Version': GLib.Variant('u', 3), 'TextDirection': GLib.Variant('s', 'ltr'),
    }.get(name)


def main():
    conn = Gio.bus_get_sync(Gio.BusType.SESSION, None)
    info = Gio.DBusNodeInfo.new_for_xml(XML)
    conn.register_object(ITEM_PATH, info.interfaces[0], call, get, None)
    conn.register_object(MENU_PATH, info.interfaces[1], call, get, None)
    # Fixed name: the bench clicks the item by it (tray-<service><path>).
    name = 'org.kde.StatusNotifierItem-fake-1'
    Gio.bus_own_name_on_connection(conn, name, Gio.BusNameOwnerFlags.NONE, None, None)
    for _ in range(100):
        try:
            conn.call_sync('org.kde.StatusNotifierWatcher', '/StatusNotifierWatcher', 'org.kde.StatusNotifierWatcher',
                           'RegisterStatusNotifierItem', GLib.Variant('(s)', (name,)), None,
                           Gio.DBusCallFlags.NONE, 2000, None)
            break
        except GLib.Error:
            time.sleep(0.1)
    GLib.MainLoop().run()


if __name__ == '__main__':
    sys.exit(main())
