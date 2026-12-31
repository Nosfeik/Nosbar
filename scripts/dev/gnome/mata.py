"""Mata todo proceso cuyo XDG_RUNTIME_DIR sea exactamente el de la sesión de prueba, y desmonta lo que haya dejado."""
import os, signal, subprocess, sys, time

r = sys.argv[1]
assert '/gnome-sesion/' in r and r.endswith('/run') or r.startswith('/tmp/nbh-')


def lista():
    o = []
    for p in filter(str.isdigit, os.listdir('/proc')):
        try:
            if ('XDG_RUNTIME_DIR=' + r).encode() in open(f'/proc/{p}/environ', 'rb').read().split(b'\0') and int(p) != os.getpid():
                o.append(int(p))
        except OSError:
            pass
    return o


for s, t in ((signal.SIGTERM, 1.5), (signal.SIGKILL, 1), (signal.SIGKILL, 1)):
    l = lista()
    if not l:
        break
    for p in l:
        try:
            os.kill(p, s)
        except ProcessLookupError:
            pass
    f = time.time() + t
    while lista() and time.time() < f:
        time.sleep(.1)
for m in [l.split()[1] for l in open('/proc/mounts') if l.split()[1].startswith(r + '/')]:
    subprocess.run(['fusermount3', '-u', '-z', m])
print('quedan', len(lista()))
