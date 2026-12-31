#!/usr/bin/env python3
"""Stand-in for `nmcli` (and `iw dev IFACE link`) in test sessions.

Answers only what services/network.rs and services/sys.rs ask, from a JSON
state file ($FAKE_NM_STATE). Nothing here touches NetworkManager: connect
and disconnect only change the file. `--rescan yes` takes 1.5 s and adds
the network "Nuevo" the first time, like a real scan finding one.
Installed by tools/transition_bench.py as `nmcli` and `iw` in a PATH dir.
"""
import json, os, pathlib, sys, time

STATE = pathlib.Path(os.environ.get('FAKE_NM_STATE', '/nonexistent'))
DEFAULT = {
    'enabled': True,
    'active': 'Casa',
    'scanned': False,
    'networks': [
        {'ssid': 'Casa', 'signal': 86, 'security': 'WPA2', 'uuid': '5d2c1f8e-casa'},
        {'ssid': 'Oficina', 'signal': 64, 'security': 'WPA2', 'uuid': '7a1e33b0-ofic'},
        {'ssid': 'Cafe libre', 'signal': 52, 'security': ''},
        {'ssid': 'Vecino 5G', 'signal': 41, 'security': 'WPA2'},
        {'ssid': 'Biblioteca', 'signal': 30, 'security': 'WPA2 802.1X'},
        {'ssid': 'Impresora', 'signal': 18, 'security': 'WPA2'},
    ],
}


def load():
    try:
        return json.loads(STATE.read_text())
    except (OSError, ValueError):
        return json.loads(json.dumps(DEFAULT))


def save(s):
    tmp = STATE.with_suffix('.tmp')
    tmp.write_text(json.dumps(s))
    tmp.replace(STATE)


def esc(v):
    return str(v).replace('\\', '\\\\').replace(':', '\\:')


def iw(args):
    s = load()
    if s['enabled'] and s['active']:
        net = next((n for n in s['networks'] if n['ssid'] == s['active']), None)
        dbm = -100 + (net['signal'] if net else 60) / 2
        print(f"Connected to 02:00:00:00:00:01 (on {args[1] if len(args) > 1 else 'wlan0'})\n"
              f"\tSSID: {s['active']}\n\tfreq: 5180\n\tsignal: {dbm:.0f} dBm")
    else:
        print('Not connected.')


def main(argv):
    if pathlib.Path(sys.argv[0]).name == 'iw':
        return iw(argv)
    s = load()
    args = []
    it = iter(argv)
    for a in it:
        if a == '-w':
            next(it, None)
        elif a not in ('-t', '-f'):
            args.append(a)
    match args:
        case ['DEVICE,TYPE,STATE', 'device'] | ['device']:
            print('wlan0:wifi:' + ('connected' if s['enabled'] and s['active'] else 'disconnected'))
            print('lo:loopback:unmanaged')
        case ['radio', 'wifi']:
            print('enabled' if s['enabled'] else 'disabled')
        case ['radio', 'wifi', state]:
            s['enabled'] = state == 'on'
            save(s)
        case ['IN-USE,SSID,SIGNAL,SECURITY', 'device', 'wifi', 'list', '--rescan', how]:
            if how == 'yes':
                time.sleep(1.5)
                if not s['scanned']:
                    s['scanned'] = True
                    s['networks'].insert(2, {'ssid': 'Nuevo', 'signal': 58, 'security': 'WPA3'})
                    save(s)
            if s['enabled']:
                for n in s['networks']:
                    cur = '*' if n['ssid'] == s['active'] else ' '
                    print(f"{cur}:{esc(n['ssid'])}:{n['signal']}:{esc(n['security'])}")
        case ['NAME,UUID,TYPE,ACTIVE', 'connection', 'show']:
            for n in s['networks']:
                if 'uuid' in n:
                    act = 'yes' if s['enabled'] and n['ssid'] == s['active'] else 'no'
                    print(f"{esc(n['ssid'])}:{n['uuid']}:802-11-wireless:{act}")
        case ['connection', 'up', 'uuid', uuid]:
            time.sleep(0.8)
            s['active'] = next(n['ssid'] for n in s['networks'] if n.get('uuid') == uuid)
            save(s)
        case ['connection', 'down', 'uuid', _]:
            time.sleep(0.5)
            s['active'] = None
            save(s)
        case ['device', 'wifi', 'connect', ssid, *_]:
            time.sleep(0.8)
            s['active'] = ssid
            save(s)
        case _:
            print('fake nmcli: unsupported: ' + ' '.join(argv), file=sys.stderr)
            return 10
    return 0


if __name__ == '__main__':
    sys.exit(main(sys.argv[1:]) or 0)
