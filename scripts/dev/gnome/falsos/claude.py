#!/usr/bin/env python3
"""Sesiones de Claude Code de mentiras para una sesión de prueba (services/claude.rs): los mismos
archivos que escribe Claude, con un proceso y una terminal de verdad en cada una. No corre Claude.

  sesion NOMBRE corre scripts/dev/gnome/falsos/claude.py pon ID NOMBRE CARPETA ESTADO [MOTIVO] [MINUTOS]
      ESTADO: busy | idle | shell | waiting; MOTIVO: "permission prompt", "input needed", "dialog open" o ""
  … claude.py agentes ID N      deja N subagentes trabajando (los demás acaban)
  … claude.py visita ID         alguien llega a su terminal
  … claude.py quita ID          se cierra como se debe; con «mata ID», de golpe
"""
import json, os, pty, signal, subprocess, sys, time

R = os.environ["XDG_RUNTIME_DIR"]
if "/gnome-sesion/" not in R and not R.startswith("/tmp/nbh-"):
    sys.exit(f"no es una sesión de prueba: {R}")
BASE = f"{R}/claude"
INICIO = lambda pid: open(f"/proc/{pid}/stat").read().rsplit(")", 1)[1].split()[19]


def archivo(ident):
    for f in os.listdir(f"{BASE}/sessions"):
        d = json.load(open(f"{BASE}/sessions/{f}"))
        if d["sessionId"] == ident:
            return f"{BASE}/sessions/{f}", d
    return None, None


def junto_a_la_barra():
    """Con FALSOS=1 la barra tiene su propio espacio de usuarios (nosbar.sh), y desde ahí no ve la
    terminal de un proceso de afuera: sin esto una sesión nunca diría «Terminó»."""
    aqui = os.readlink("/proc/self/ns/user")
    for p in filter(str.isdigit, os.listdir("/proc")):
        try:
            if open(f"/proc/{p}/comm").read() == "nosbar\n" and f"XDG_RUNTIME_DIR={R}\0" in open(f"/proc/{p}/environ").read():
                if os.readlink(f"/proc/{p}/ns/user") != aqui:
                    os.setns(os.open(f"/proc/{p}/ns/user", os.O_RDONLY), os.CLONE_NEWUSER)
                return
        except OSError:
            pass


def terminal(ident):
    """El papá se queda con la terminal; SIGUSR1 le manda el aviso de foco a su «Claude»."""
    lee, escribe = os.pipe()
    if os.fork():
        os.close(escribe)
        return int(os.read(lee, 32))
    os.setsid()
    amo, esclavo = pty.openpty()
    hijo = subprocess.Popen(["sleep", "infinity"], stdin=esclavo, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    # `sleep` no lee nada: lo hace éste, que tiene la misma terminal.
    import tty
    tty.setraw(esclavo)
    signal.signal(signal.SIGUSR1, lambda *_: (os.write(amo, b"\x1b[I"), os.read(esclavo, 3)))
    os.makedirs(f"{BASE}/papas", exist_ok=True)
    open(f"{BASE}/papas/{ident}", "w").write(str(os.getpid()))
    for f in (0, 1, 2):
        os.dup2(os.open(os.devnull, os.O_RDWR), f)
    os.write(escribe, str(hijo.pid).encode())
    os.close(escribe)
    hijo.wait()
    os._exit(0)


def main(que, ident, *a):
    os.makedirs(f"{BASE}/sessions", exist_ok=True)
    os.makedirs(f"{BASE}/projects", exist_ok=True)
    ruta, d = archivo(ident)
    if que == "pon" and d and not os.path.exists(f"/proc/{d['pid']}"):
        os.unlink(ruta)
        d = None
    ahora = int(time.time() * 1000)
    if que == "pon":
        nombre, carpeta, estado, motivo, minutos = [*a, *["", "0"][len(a) - 3:]]
        carpeta = os.path.expanduser(carpeta)
        desde = ahora - int(float(minutos) * 60_000)
        if not d:
            junto_a_la_barra()
            pid = terminal(ident)
            ruta = f"{BASE}/sessions/{pid}.json"
            d = {"pid": pid, "sessionId": ident, "startedAt": desde - 60_000, "procStart": INICIO(pid), "kind": "interactive", "entrypoint": "cli"}
        d.pop("waitingFor", None)
        d.update(cwd=carpeta, name=nombre, status=estado, statusUpdatedAt=desde, updatedAt=desde)
        if motivo:
            d["waitingFor"] = motivo
        d["promptedAt"] = d.get("promptedAt", desde - 30_000)
        open(ruta, "w").write(json.dumps(d))
    elif que == "agentes":
        dir = f"{BASE}/projects/{''.join(c if c.isalnum() and c.isascii() else '-' for c in d['cwd'])}/{ident}/subagents"
        os.makedirs(dir, exist_ok=True)
        for n in range(max(int(a[0]), len([f for f in os.listdir(dir) if f.endswith(".json")]))):
            meta = {"agentType": "general-purpose", "spawnDepth": 1}
            if n >= int(a[0]):
                meta["finished"] = True
            open(f"{dir}/.tmp", "w").write(json.dumps(meta))
            os.rename(f"{dir}/.tmp", f"{dir}/agent-{n}.meta.json")
    elif que == "visita":
        os.kill(int(open(f"{BASE}/papas/{ident}").read()), signal.SIGUSR1)
    elif que in ("quita", "mata"):
        os.kill(d["pid"], signal.SIGKILL)
        if que == "quita":
            os.unlink(ruta)
    else:
        sys.exit(__doc__)


if len(sys.argv) < 3:
    sys.exit(__doc__)
main(*sys.argv[1:])
