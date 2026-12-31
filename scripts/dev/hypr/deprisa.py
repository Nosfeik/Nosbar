"""Everything at once, for as long as it is told: what opens and closes before it is there, another scale, another
monitor, another theme in the middle. Whatever the order is, the bar at the end is the one there was at the start.

  sesion NAME cmd python3 .../scripts/dev/hypr/deprisa.py SECONDS [SEED]

Only inside a session of tests (./sesion): it changes its scale, its monitors and its theme. It ends with 1 if the bar
did, with the last orders before; the reason is in the log of the session (`Protocol error …`)."""
import json, os, random, socket, struct, subprocess, sys, time

if os.environ.get('NOSBAR_HEADLESS_TEST') != '1':
    sys.exit('only inside a session of tests')
RT = os.environ['XDG_RUNTIME_DIR']


def connect():
    s = socket.socket(socket.AF_UNIX)
    s.settimeout(10)
    s.connect(RT + '/nosbar.sock')
    return s


def ask(*words):
    with connect() as s:
        s.sendall(json.dumps(words).encode() + b'\n')
        return s.recv(1 << 20)


def bar():
    with connect() as s:
        return struct.unpack('3i', s.getsockopt(socket.SOL_SOCKET, socket.SO_PEERCRED, 12))[0]


def hypr(*words):
    subprocess.run(['hyprctl', *words], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, timeout=10)


PAGES = ['launcher', 'clipboard', 'emoji', 'notes', 'tools', 'keys', 'power', 'widgets', 'wallpapers', 'metrics', 'kanban', 'rog', 'night', 'wifi',
         'bluetooth', 'sound', 'clock', 'updates', 'battery', 'controls', 'presets', 'vpn', 'tray', 'claude']
ROWS = ['general', 'bar', 'dock', 'windows', 'keyboard', 'animations', 'network', 'sound', 'display']
MORE = 'DP-9'
own, more = json.loads(subprocess.run(['hyprctl', '-j', 'monitors'], capture_output=True).stdout)[0], False
end, seed = time.time() + float(sys.argv[1]), int(sys.argv[2]) if len(sys.argv) > 2 else 7
random.seed(seed)
first, last, n = bar(), [], 0


def scale(name, to):
    ask('outputs', 'scale', name, str(to))
    ask('outputs', 'confirm')


while time.time() < end:
    r = random.random()
    try:
        if r < .42: order = ('notch', 'open', random.choice(PAGES))
        elif r < .56: order = ('notch', 'close')
        elif r < .70: order = ('settings', 'open', random.choice(ROWS))
        elif r < .77: order = ('settings', 'close')
        elif r < .80: order = ('switcher', 'open')
        elif r < .83: order = ('switcher', 'close')
        elif r < .87: order = ('theme', random.choice(['light', 'dark']))
        elif r < .90: order = ('probe', 'osd', 'volume', str(random.randrange(100)))
        elif r < .97: order = ('scale', MORE if more and random.random() < .4 else own['name'], random.choice([1, 1.25, 1.333333, 1.6, 2]))
        else: order = ('monitor', 'goes' if more else 'comes')
        last = (last + [' '.join(map(str, order))])[-14:]
        if order[0] == 'scale': scale(*order[1:])
        elif order[0] == 'monitor':
            hypr('output', *(['remove', MORE] if more else ['create', 'headless', MORE]))
            more = not more
            if more: hypr('dispatch', f'hl.dsp.focus({{monitor="{MORE}"}})')
        else: ask(*order)
        n += 1
        time.sleep(random.choice([0, .004, .01, .02, .05, .1, .25, .4]))
        ended = n % 10 == 0 and bar() != first
    except OSError as e:
        ended = e
    if ended:
        print(f'seed {seed}: ANOTHER BAR after {n} orders, the last ones:', *last, sep='\n  ')
        sys.exit(1)
if more: hypr('output', 'remove', MORE)
scale(own['name'], own['scale'])
time.sleep(1)
same = bar() == first
print(f'seed {seed}: {n} orders,', 'the same bar' if same else 'ANOTHER BAR')
sys.exit(not same)
