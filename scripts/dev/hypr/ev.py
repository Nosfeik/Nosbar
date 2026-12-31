"""Pointer and keyboard of a test Hyprland (`sesion NAME ev …`).

`ev.py sirve` keeps one virtual pointer and one virtual keyboard on the seat
(a pointer that comes and goes would drop every hover) and reads scripts from
$XDG_RUNTIME_DIR/ev; `ev.py manda …` sends one and waits until it is done.
It speaks the Wayland wire protocol itself, so nothing has to be built.
Verbs, in logical pixels of the whole layout, separated by `;`:
  move X Y | click X Y [1|2|3] | down [B] | up [B] | drag X0 Y0 X1 Y1 [MS]
  scroll N [X Y] | hscroll N | dedos DY [DX]   (wheel steps; touchpad pixels, none: fingers up)
  key SUPER+SHIFT+B | keydown K | keyup K | type TEXT (us layout) | sleep MS
"""
import array, json, os, socket, struct, subprocess, sys, tempfile, time

RT = os.environ['XDG_RUNTIME_DIR']
SOCK = RT + '/ev'
MODS = {'SHIFT': (42, 1), 'CTRL': (29, 4), 'CONTROL': (29, 4), 'ALT': (56, 8), 'SUPER': (125, 64)}
KEYS = {'ESCAPE': 1, 'ESC': 1, 'BACKSPACE': 14, 'TAB': 15, 'RETURN': 28, 'ENTER': 28, 'SPACE': 57, 'CAPS': 58,
        'HOME': 102, 'UP': 103, 'PAGEUP': 104, 'LEFT': 105, 'RIGHT': 106, 'END': 107, 'DOWN': 108,
        'PAGEDOWN': 109, 'INSERT': 110, 'DELETE': 111, 'PRINT': 99, 'MUTE': 113, 'VOLDOWN': 114, 'VOLUP': 115,
        'BRIDOWN': 224, 'BRIUP': 225, 'PLAY': 164, 'NEXT': 163, 'PREV': 165, 'COMMA': 51, 'PERIOD': 52}
KEYS.update({f'F{i}': 58 + i for i in range(1, 11)}, F11=87, F12=88)
PLAIN = dict(zip("1234567890-=", range(2, 14))) | dict(zip("qwertyuiop[]", range(16, 28))) \
    | dict(zip("asdfghjkl;'`", range(30, 42))) | dict(zip("\\zxcvbnm,./", range(43, 54))) | {' ': 57, '\n': 28}
SHIFTED = dict(zip('!@#$%^&*()_+{}|:"~<>?', "1234567890-=[]\\;'`,./"))


class Seat:
    def __init__(self):
        self.s = socket.socket(socket.AF_UNIX)
        self.s.connect(f"{RT}/{os.environ['WAYLAND_DISPLAY']}")
        self.next, self.globals, self.buf, self.t0 = 2, {}, b'', time.monotonic()
        self.reg = self.new()
        self.send(1, 1, struct.pack('<I', self.reg))
        self.sync()
        seat = self.bind('wl_seat', 1)
        pm, km = self.bind('zwlr_virtual_pointer_manager_v1', 1), self.bind('zwp_virtual_keyboard_manager_v1', 1)
        self.p, self.k = self.new(), self.new()
        self.send(pm, 0, struct.pack('<II', seat, self.p))
        self.send(km, 0, struct.pack('<II', seat, self.k))
        keymap = subprocess.run(['xkbcli', 'compile-keymap', '--layout', 'us'], capture_output=True, check=True).stdout + b'\0'
        f = tempfile.TemporaryFile()
        f.write(keymap)
        f.flush()
        self.send(self.k, 0, struct.pack('<II', 1, len(keymap)), f.fileno())
        self.mods = 0
        self.sync()

    def new(self):
        self.next += 1
        return self.next - 1

    def send(self, obj, op, body=b'', fd=None):
        m = struct.pack('<IHH', obj, op, 8 + len(body)) + body
        anc = [(socket.SOL_SOCKET, socket.SCM_RIGHTS, array.array('i', [fd]))] if fd is not None else []
        self.s.sendmsg([m], anc)

    def bind(self, name, version):
        n, i = self.globals[name], self.new()
        s = name.encode() + b'\0'
        self.send(self.reg, 0, struct.pack('<II', n, len(s)) + s.ljust((len(s) + 3) // 4 * 4, b'\0') + struct.pack('<II', version, i))
        return i

    def sync(self):
        cb = self.new()
        self.send(1, 0, struct.pack('<I', cb))
        while True:
            while len(self.buf) < 8 or len(self.buf) < struct.unpack_from('<H', self.buf, 6)[0]:
                d = self.s.recv(65536)
                if not d:
                    sys.exit('ev: the compositor left')
                self.buf += d
            obj, op, size = struct.unpack_from('<IHH', self.buf)
            body, self.buf = self.buf[8:size], self.buf[size:]
            if obj == self.reg and op == 0:
                name, n = struct.unpack_from('<II', body)
                self.globals[body[8:8 + n - 1].decode()] = name
            elif obj == 1 and op == 0:
                sys.exit(f'ev: protocol error {body!r}')
            elif obj == cb:
                return

    def ms(self):
        return int((time.monotonic() - self.t0) * 1000)

    def move(self, x, y):
        mons = json.loads(subprocess.run(['hyprctl', '-j', 'monitors'], capture_output=True).stdout)
        turned = lambda m: m['transform'] % 2
        w = lambda m: (m['height'] if turned(m) else m['width']) / m['scale']
        h = lambda m: (m['width'] if turned(m) else m['height']) / m['scale']
        self.box = min(m['x'] for m in mons), min(m['y'] for m in mons), max(m['x'] + w(m) for m in mons), max(m['y'] + h(m) for m in mons)
        self.warp(x, y)

    def warp(self, x, y):
        x0, y0, x1, y1 = self.box
        q = lambda v, a, b: max(0, min(round((v - a) * 100), round((b - a) * 100)))
        self.send(self.p, 1, struct.pack('<IIIII', self.ms(), q(x, x0, x1), q(y, y0, y1), round((x1 - x0) * 100), round((y1 - y0) * 100)))
        self.frame()

    def frame(self):
        self.send(self.p, 4)
        self.sync()

    def button(self, b, down):
        self.send(self.p, 2, struct.pack('<III', self.ms(), {1: 0x110, 2: 0x112, 3: 0x111}[int(b)], down))
        self.frame()

    def wheel(self, axis, n):
        for _ in range(abs(n)):
            self.send(self.p, 5, struct.pack('<I', 0))
            self.send(self.p, 7, struct.pack('<IIii', self.ms(), axis, (15 if n > 0 else -15) * 256, 1 if n > 0 else -1))
            self.frame()
            time.sleep(.03)

    def fingers(self, dy, dx):
        self.send(self.p, 5, struct.pack('<I', 1))
        for axis, d in ((0, dy), (1, dx)):
            if d:
                self.send(self.p, 3, struct.pack('<IIi', self.ms(), axis, round(d * 256)))
            elif not dx and not dy:
                self.send(self.p, 6, struct.pack('<II', self.ms(), axis))
        self.frame()

    def key(self, code, down, mod=0):
        self.send(self.k, 1, struct.pack('<III', self.ms(), code, down))
        if mod:
            self.mods = self.mods | mod if down else self.mods & ~mod
            self.send(self.k, 2, struct.pack('<IIII', self.mods, 0, 0, 0))
        self.sync()

    def combo(self, text):
        names = [text] if len(text) == 1 else text.split('+')
        keys = [(MODS[n.upper()] if n.upper() in MODS else (KEYS.get(n.upper()) or PLAIN[n.lower()], 0)) for n in names]
        for c, m in keys:
            self.key(c, 1, m)
            time.sleep(.015)
        for c, m in reversed(keys):
            self.key(c, 0, m)
            time.sleep(.015)

    def run(self, line):
        verb, _, rest = line.strip().partition(' ')
        a = rest.split()
        n = [float(v) for v in a if v.lstrip('-').replace('.', '', 1).isdigit()]
        one = lambda s: MODS[s.upper()] if s.upper() in MODS else (KEYS.get(s.upper()) or PLAIN[s.lower()], 0)
        if verb == 'move':
            self.move(n[0], n[1])
        elif verb == 'click':
            b = n[2] if len(n) > 2 else 1
            self.move(n[0], n[1])
            time.sleep(.12)
            self.button(b, 1)
            time.sleep(.04)
            self.button(b, 0)
        elif verb in ('down', 'up'):
            self.button(n[0] if n else 1, verb == 'down')
        elif verb == 'drag':
            self.move(n[0], n[1])
            time.sleep(.12)
            self.button(1, 1)
            for i in range(1, 13):
                self.warp(n[0] + (n[2] - n[0]) * i / 12, n[1] + (n[3] - n[1]) * i / 12)
                time.sleep((n[4] if len(n) > 4 else 300) / 12000)
            self.button(1, 0)
        elif verb == 'scroll':
            if len(n) > 2:
                self.move(n[1], n[2])
                time.sleep(.1)
            self.wheel(0, int(n[0]))
        elif verb == 'hscroll':
            self.wheel(1, int(n[0]))
        elif verb == 'dedos':
            self.fingers(n[0] if n else 0, n[1] if len(n) > 1 else 0)
        elif verb == 'key':
            self.combo(a[0])
        elif verb in ('keydown', 'keyup'):
            c, m = one(a[0])
            self.key(c, int(verb == 'keydown'), m)
        elif verb == 'type':
            for c in rest:
                up = c in SHIFTED or c.isupper()
                code = PLAIN[SHIFTED.get(c, c.lower())]
                if up:
                    self.key(42, 1, 1)
                self.key(code, 1)
                self.key(code, 0)
                if up:
                    self.key(42, 0, 1)
                time.sleep(.02)
        elif verb == 'sleep':
            time.sleep(n[0] / 1000)
        elif verb:
            raise ValueError(f'unknown verb: {verb}')


def serve():
    seat = Seat()
    srv = socket.socket(socket.AF_UNIX)
    srv.bind(SOCK)
    srv.listen(8)
    while True:
        c, _ = srv.accept()
        text = b''
        while not text.endswith(b'\0'):
            d = c.recv(65536)
            if not d:
                break
            text += d
        answer = ''
        for line in text.rstrip(b'\0').decode().replace(';', '\n').split('\n'):
            try:
                seat.run(line)
            except (ValueError, KeyError, IndexError) as e:
                answer = f'ev: {line.strip()!r}: {e!r}'
                break
        try:
            c.sendall(answer.encode())
        except OSError:
            pass
        c.close()


if sys.argv[1:2] == ['sirve']:
    serve()
elif sys.argv[1:2] == ['manda']:
    c = socket.socket(socket.AF_UNIX)
    c.connect(SOCK)
    c.sendall(' '.join(sys.argv[2:]).encode() + b'\0')
    out = c.makefile().read()
    if out:
        sys.exit(out)
else:
    sys.exit(__doc__)
