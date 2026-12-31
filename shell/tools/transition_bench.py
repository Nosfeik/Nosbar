#!/usr/bin/env python3
"""View transitions, measured in an isolated X session.

Starts Xvfb, its own i3 and a private D-Bus (no system bus, a fake `nmcli`
and `iw`), runs the bar with NOSBAR_FRAMETIMES, plays a scenario of
clicks and keys and reports, per transition: real vs expected duration,
frames, max and p95 interval between frames, dropped frames (more than 2x
the frame interval apart) and the CPU it took; plus the CPU in idle before
(against the baseline binary's, with --baseline) and that nothing is drawn
in idle after. Exit 1 when p95 > 20 ms, any interval > 50 ms, the idle CPU
is above the baseline's or a frame shows up in idle. A failure says when
the system woke the bar late during that transition (late_wake_ms: the
loop asked to wake for a frame and got the CPU more than 1 ms after).

Run it inside a scope so the session can't take the whole machine:

  systemd-run --user --scope -q -p MemoryMax=1500M -p CPUQuota=200% \\
    python3 tools/transition_bench.py --display 97 --picom \\
    --baseline /path/to/main/nosbar --record /tmp/wifi.mp4

Needs Xvfb, i3, xdotool, dbus-daemon (and picom, ffmpeg for the options).
Never touches the user's display: everything runs on --display.
"""
import argparse, json, os, pathlib, re, shutil, signal, socket, statistics, subprocess
import sys, tempfile, threading, time

ROOT = pathlib.Path(__file__).resolve().parents[1]
TOOLS = pathlib.Path(__file__).resolve().parent

# (action, window, key or text, button / delay, seconds to wait after)
WIFI = [
    ('click', 'bar', 'bar_network', 1, 1.4),           # opens on the list, rows staggered
    ('click', 'quicksettings', 'qs_wifi_net_Vecino 5G', 1, 0.9),  # password expands
    ('type', None, 'secreto', 0.08, 0.5),
    ('key', None, 'Escape', None, 1.0),                 # collapses
    ('click', 'quicksettings', 'qs_wifi_scan', 1, 2.6),  # spins, "Nuevo" comes in
    ('click', 'quicksettings', 'qs_wifi_back', 1, 1.2),  # page slides back
    ('click', 'quicksettings', 'qs_network', 1, 1.2),    # the tile opens the list
    ('key', None, 'Escape', None, 1.2),                 # back to the controls
    ('key', None, 'Escape', None, 1.4),                 # closes into the bar
    ('click', 'bar', 'bar_network', 3, 1.6),            # radio off
    ('click', 'bar', 'bar_network', 3, 1.6),            # radio on
    # services/sys.rs keeps the answer of `iw` 10 s (sampled every 2 s): the
    # signal can come back to the indicator up to 12 s after the radio, a
    # real change the bar animates. Idle is measured after that.
    ('settle', None, None, 1.0, 12.5),
]
SCENARIOS = {'wifi': WIFI}
# Popups: calendar, media, quick controls, power menu, tray menu, ROG
# (fake MPRIS player and tray item on the private bus), then interruptions.
SCENARIOS['popups'] = [
    ('spawn', None, ['fake_mpris.py', '--name', 'spotify', '--covers', '{tmp}/covers'], None, 1.0),
    ('spawn', None, ['fake_tray.py'], None, 1.5),
    ('cmd', None, ['toggle', 'calendar'], None, 1.0),                 # out of the bar
    ('click', 'calendar', 'calendar_next_month', 1, 0.7),             # days slide by month
    ('click', 'calendar', 'calendar_next_month', 1, 0.7),
    ('click', 'calendar', 'calendar_prev_month', 1, 0.7),
    ('click', 'calendar', 'calendar_next_year', 1, 0.7),              # and by year
    ('click', 'calendar', 'calendar_prev_year', 1, 2.4),              # pills glide meanwhile
    ('key', None, 'Escape', None, 0.8),                               # back into the bar
    ('cmd', None, ['toggle', 'media'], None, 1.0),
    ('click', 'media', 'media_next_spotify', 1, 1.0),                 # new track from the right
    ('click', 'media', 'media_next_spotify', 1, 1.0),
    ('click', 'media', 'media_prev_spotify', 1, 1.0),                 # from the left
    ('click', 'media', 'media_play-pause_spotify', 1, 1.0),           # glyph crossfade
    ('key', None, 'Escape', None, 0.8),
    ('cmd', None, ['toggle', 'quicksettings'], None, 1.0),
    ('click', 'quicksettings', 'qs_dnd', 1, 1.0),                     # tile crossfade (before the
    ('click', 'quicksettings', 'qs_dnd', 1, 1.0),                     # toasts cover the tiles)
    ('sh', None, 'notify-send -a Telegram "Mensaje nuevo" "Hola, ¿cómo vas?"', None, 1.0),  # card fades in
    ('sh', None, 'notify-send -a Firefox "Descarga lista" "reporte.pdf"', None, 1.0),      # the other moves down
    ('click', 'quicksettings', 'notification_close_1', 1, 1.0),       # fades out, the rest moves up
    ('click', 'quicksettings', 'qs_clear', 1, 1.0),
    ('key', None, 'Escape', None, 0.8),
    ('cmd', None, ['toggle', 'powermenu'], None, 1.0),                # rises in place
    ('click', 'powermenu', 'powermenu_reboot', 1, 1.0),               # confirmation slides in
    ('click', 'powermenu', 'powermenu_cancel', 1, 1.0),               # and back
    ('key', None, 'Escape', None, 0.8),
    ('click', 'bar', 'tray-chevron', 1, 1.0),
    ('click', 'systray', 'tray-org.kde.StatusNotifierItem-fake-1/StatusNotifierItem', 3, 1.0),
    ('click', 'tray_menu', 'tray_menu_item_2', 1, 1.0),               # submenu from the right
    ('click', 'tray_menu', 'tray_menu_back', 1, 1.0),                 # back from the left
    ('key', None, 'Escape', None, 0.8),
    ('cmd', None, ['toggle', 'rog'], None, 1.0),
    ('key', None, 'Escape', None, 0.8),
    # Interruptions: a new change halfway through the last one.
    ('cmd', None, ['toggle', 'calendar'], None, 0.08),
    ('cmd', None, ['toggle', 'calendar'], None, 0.08),                # closes while opening
    ('cmd', None, ['toggle', 'calendar'], None, 0.8),                 # reopens while closing
    ('click', 'calendar', 'calendar_next_month', 1, 0.08),           # (the month arrow moves with
    ('click', 'calendar', 'calendar_next_year', 1, 0.08),            # the name; the year's stay)
    ('click', 'calendar', 'calendar_prev_year', 1, 0.8),
    ('key', None, 'Escape', None, 0.8),
    ('cmd', None, ['toggle', 'media'], None, 0.8),
    ('click', 'media', 'media_next_spotify', 1, 0.1),
    ('click', 'media', 'media_prev_spotify', 1, 0.8),
    ('key', None, 'Escape', None, 1.0),
]
# The bar (workspaces, indicators, tray, media) and Ajustes.
# Tray icons that come and go, and a player: tools/fake_bar_services.py, by
# name (('spawn', name, 'command'), then ('signal', name, 'USR1'), ('stop', name)).
FAKE = f'python3 {TOOLS}/fake_bar_services.py'
SCENARIOS['bar'] = [
    ('cmd', None, ['settings', 'set', 'workspaces.count', '5'], None, 1.2),  # 6-10 fade out
    ('spawn', 'mpris', f'{FAKE} mpris', None, 1.4),              # media comes in, the clock moves up
    ('sh', None, 'i3-msg -q workspace 3', None, 0.8),            # the ghost slides 1 -> 3
    ('click', 'bar', 'bar_ws_5', 1, 0.8),                        # 3 -> 5, from the bar
    ('spawn', 'xmsg', 'xmessage -geometry 300x80+900+500 hola', None, 0.9),  # 5 gets a window
    ('sh', None, 'i3-msg -q workspace 7', None, 0.9),            # 7 comes in, the ghost slides to it
    ('sh', None, 'i3-msg -q workspace 1', None, 0.9),            # 7 fades out, back to 1
    ('sh', None, 'i3-msg -q workspace 3', None, 0.05),           # three in a row: no jumps
    ('sh', None, 'i3-msg -q workspace 5', None, 0.05),
    ('sh', None, 'i3-msg -q workspace 2', None, 1.0),
    ('spawn', 'tray', f'{FAKE} tray 1', None, 1.2),              # the tray chevron comes in
    ('click', 'bar', 'tray-chevron', 1, 1.0),                    # the tray popup comes out of the bar
    ('signal', 'tray', 'USR1', None, 0.9),                       # an icon comes in
    ('signal', 'tray', 'USR1', None, 0.9),
    ('signal', 'tray', 'USR2', None, 0.9),                       # and goes
    ('key', None, 'Escape', None, 1.0),                          # back into the bar
    ('signal', 'mpris', 'USR1', None, 0.9),                      # play/pause
    ('click', 'bar', 'bar_network', 3, 1.4),                     # radio off
    ('click', 'bar', 'bar_network', 3, 1.4),                     # radio on
    ('stop', 'tray', None, None, 1.2),                           # the chevron goes
    ('stop', 'mpris', None, None, 1.2),                          # media goes, the clock moves down
]
SCENARIOS['settings'] = [
    ('cmd', None, ['settings', 'open'], None, 1.2),                   # rises in, sidebar and rows one by one
    ('click', 'settings', 'settings_nav_display', 1, 0.9),       # down the list: from below
    ('click', 'settings', 'settings_nav_workspaces', 1, 0.9),    # up: from above
    ('click', 'settings', 'settings_nav_general', 1, 0.9),
    ('click', 'settings', 'settings_nav_bar', 1, 0.05),          # a page change in the middle of another
    ('click', 'settings', 'settings_nav_sound', 1, 0.9),
    ('type', None, 'them', 0.15, 0.9),                           # search: rows stay, move or fade
    ('key', None, 'BackSpace', None, 0.4),
    ('key', None, 'BackSpace', None, 0.4),
    ('key', None, 'BackSpace', None, 0.4),
    ('key', None, 'BackSpace', None, 0.9),                       # back to the page
    ('key', None, 'Escape', None, 1.2),                          # closes
]
# The same with Ajustes -> Animaciones off: every change is instant (no transitions).
OFF = ('cmd', None, ['settings', 'set', 'animations.enabled', 'false'], None, 0.5)
SCENARIOS['bar-off'] = [OFF] + SCENARIOS['bar']
SCENARIOS['settings-off'] = [OFF] + SCENARIOS['settings']
# OSD: osd (brightness with a fake brightnessctl, volume), Caps Lock
# osd, toasts and the notification list of quick settings.
SCENARIOS['osd'] = [
    ('cmd', None, ['brightness', 'up'], None, 0.7),        # out of the right edge, 55 %
    ('cmd', None, ['brightness', 'up'], None, 0.6),        # the bar eases to 60 %
    ('cmd', None, ['brightness', 'down'], None, 0.07),     # new levels halfway: no jump
    ('cmd', None, ['brightness', 'down'], None, 0.07),
    ('cmd', None, ['brightness', 'down'], None, 0.6),
    ('cmd', None, ['brightness', 'set', '95'], None, 0.6),  # a long way up
    ('cmd', None, ['volume', 'up'], None, 0.6),            # another osd: crossfade
    ('sleep', None, None, None, 2.4),                      # goes back into the edge
    ('cmd', None, ['brightness', 'up'], None, 2.07),       # closes...
    ('cmd', None, ['brightness', 'up'], None, 2.6),        # ...and opens again halfway
    ('key', None, 'Caps_Lock', None, 0.6),                 # Caps Lock osd rises
    ('key', None, 'Caps_Lock', None, 1.8),                 # flips while it shows, then sinks
]
SCENARIOS['notes'] = [
    ('run', None, ['notify-send', '-a', 'Correo', 'Reporte listo', 'El reporte de hoy ya está en la carpeta'], None, 0.9),
    ('run', None, ['notify-send', '-a', 'Telegram', 'Ana', 'Ya llegué, te espero afuera'], None, 0.1),
    ('run', None, ['notify-send', '-a', 'Calendario', 'Junta en 10 min', 'Sala 3'], None, 0.9),  # arrives mid-entry
    ('click', 'notifications_popup', 'notification_close_2', 1, 1.0),  # the others close the gap
    ('cmd', None, ['open', 'quicksettings'], None, 1.2),
    ('run', None, ['notify-send', '-a', 'Spotify', 'Siguiente', 'Otra canción'], None, 1.0),  # into the list too
    ('click', 'quicksettings', 'notification_close_1', 1, 1.0),       # one card leaves
    ('click', 'quicksettings', 'qs_clear', 1, 1.2),                   # all of them, in turn
    ('key', None, 'Escape', None, 1.0),
    ('sleep', None, None, None, 6.0),                                 # the toasts time out
]

# Tools: launcher, clipboard, wallpapers, display, keyboard and the
# capture bar (7 wallpapers, 8 clipboard entries and a second layout first).
TOOLS_SETUP = (
    'setxkbmap -layout us,es; '
    'mkdir -p "$XDG_CONFIG_HOME/wallpapers"; i=0; for f in $HOME/.config/wallpapers/*; do '
    '[ $i -lt 7 ] && ln -sf "$f" "$XDG_CONFIG_HOME/wallpapers/"; i=$((i+1)); done; '
    'for t in "hola mundo" "https://example.com/a" "#3584e4" "ls -la ~/src" "otra nota" '
    '"echo hola" "cargo test --release" "segunda línea"; do '
    'printf %s "$t" | xclip -selection clipboard; sleep 0.35; done'
)
TOOLS_STEPS = [
    ('sh', None, TOOLS_SETUP, None, 1.0),
    ('cmd', None, ['toggle', 'app_launcher'], None, 1.2),   # rises, rows staggered
    ('type', None, 'fi', 0.15, 0.8),                        # rows filter: FLIP + stagger
    ('key', None, 'BackSpace', None, 0.6),
    ('key', None, 'Down', None, 0.35),                      # selection slides
    ('key', None, 'Down', None, 0.35),
    ('key', None, 'Up', None, 0.5),
    ('type', None, 'termin', 0.03, 0.9),                    # fast typing: interrupts
    ('key', None, ' '.join(['BackSpace'] * 6), None, 0.9),  # clears it, fast too
    ('key', None, ' '.join(['Down'] * 8), None, 0.9),       # scrolls
    ('key', None, 'Escape', None, 1.0),                     # sinks
    ('cmd', None, ['toggle', 'clipboard'], None, 1.2),
    ('key', None, 'Down', None, 0.4),
    ('key', None, 'Down', None, 0.4),
    ('click', 'clipboard', 'clip_filter_text', 1, 0.8),     # filter: rows move
    ('click', 'clipboard', 'clip_filter_all', 1, 0.8),
    ('type', None, 'ho', 0.08, 0.8),                        # query
    ('key', None, 'Escape', None, 1.0),
    ('cmd', None, ['toggle', 'wallpapers'], None, 1.4),     # out of the bar
    ('key', None, 'Right', None, 0.4),                      # cursor slides
    ('key', None, 'Down', None, 0.4),
    ('key', None, 'Return', None, 1.2),                     # ring slides
    ('key', None, 'Escape', None, 1.0),
    ('cmd', None, ['toggle', 'display'], None, 1.2),
    ('cmd', None, ['close', 'display'], None, 1.0),
    ('cmd', None, ['toggle', 'keyboard'], None, 1.2),
    ('click', 'keyboard', 'keyboard_layout_1', 1, 1.0),     # active box slides
    ('click', 'keyboard', 'keyboard_layout_0', 1, 1.0),
    ('cmd', None, ['close', 'keyboard'], None, 1.0),
    ('cmd', None, ['screenshot', 'bar'], None, 1.5),        # capture bar drops in
    ('click', 'snip', 'snip_video', 1, 0.8),                # stretches, pill slides
    ('click', 'snip', 'snip_mic', 1, 0.6),
    ('click', 'snip', 'snip_mode', 1, 0.8),                 # mode menu
    ('click', 'snip', 'snip_mode', 1, 0.8),
    ('click', 'snip', 'snip_photo', 1, 0.8),                # shrinks
    ('key', None, 'Escape', None, 1.2),                     # goes up
]
SCENARIOS['tools'] = TOOLS_STEPS


def cpu_ticks(pid):
    s = pathlib.Path(f'/proc/{pid}/stat').read_text().split(') ', 1)[1].split()
    return int(s[11]) + int(s[12])


def cpu_ns(pid):
    """CPU time of every thread of `pid`, in ns (schedstat)."""
    total = 0
    for t in pathlib.Path(f'/proc/{pid}/task').iterdir():
        try:
            total += int((t / 'schedstat').read_text().split()[0])
        except (OSError, ValueError, IndexError):
            pass
    return total


def wait_for(f, timeout=10, what='condition'):
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        v = f()
        if v:
            return v
        time.sleep(0.01)
    raise RuntimeError(f'timeout waiting for {what}')


def percentile(values, q):
    if not values:
        return 0.0
    v = sorted(values)
    return v[min(len(v) - 1, max(0, round(q / 100 * len(v) + 0.5) - 1))]


class Session:
    """Xvfb + i3 + private D-Bus + the bar, all ours and all killed at the end."""

    def __init__(self, args, binary, tag):
        self.args, self.binary, self.tag = args, binary, tag
        self.procs = []
        self.tmp = pathlib.Path(tempfile.mkdtemp(prefix=f'tbench-{tag}-', dir=args.tmp))
        self.link = pathlib.Path(args.runtime_link or f'{tempfile.gettempdir()}/xs{args.display}')
        self.frames = self.tmp / 'frames.jsonl'
        self.keys = self.tmp / 'keys'
        self.log = open(self.tmp / 'session.log', 'w')

    def __enter__(self):
        try:
            return self.start()
        except BaseException:
            self.__exit__()
            raise

    def start(self):
        a, t = self.args, self.tmp
        if pathlib.Path(f'/tmp/.X{a.display}-lock').exists():
            raise RuntimeError(f'display :{a.display} is taken')
        (t / 'run').mkdir(mode=0o700)
        if self.link.is_symlink():
            self.link.unlink()
        self.link.symlink_to(t / 'run')
        conf = t / 'config/nosbar'
        conf.mkdir(parents=True)
        (t / 'cache').mkdir()
        thumbs = pathlib.Path.home() / '.cache/bar-daemon/wallpapers'
        if a.warm_thumbnails and thumbs.is_dir():
            shutil.copytree(thumbs, t / 'cache/bar-daemon/wallpapers')
        if a.settings and pathlib.Path(a.settings).is_file():
            text = pathlib.Path(a.settings).read_text()
            if a.theme:
                text = re.sub(r'(?m)^theme = "\w+"', f'theme = "{a.theme}"', text)
                if 'theme = ' not in text:
                    text = text.replace('[bar]\n', f'[bar]\ntheme = "{a.theme}"\n')
            (conf / 'settings.toml').write_text(text)
        # No GNOME/GTK side effects from theme changes.
        hook = conf / 'on-theme'
        hook.write_text('#!/bin/sh\nexit 0\n')
        hook.chmod(0o755)
        bindir = t / 'bin'
        bindir.mkdir()
        for name in ('nmcli', 'iw'):
            (bindir / name).symlink_to(TOOLS / 'fake_nmcli.py')
        (bindir / 'brightnessctl').symlink_to(TOOLS / 'fake_brightnessctl.py')
        self.keys.mkdir()
        env = os.environ.copy()
        for k in ('DBUS_SESSION_BUS_PID', 'I3SOCK', 'WAYLAND_DISPLAY'):
            env.pop(k, None)
        env.update(
            DISPLAY=f':{a.display}',
            XDG_RUNTIME_DIR=str(self.link),
            XDG_CACHE_HOME=str(t / 'cache'),
            XDG_CONFIG_HOME=str(t / 'config'),
            DBUS_SESSION_BUS_ADDRESS=f'unix:path={self.link}/bus',
            # The live bar owns BlueZ' agent and the system services.
            DBUS_SYSTEM_BUS_ADDRESS='unix:path=/nonexistent',
            PATH=f'{bindir}:{env["PATH"]}',
            FAKE_NM_STATE=str(t / 'nm.json'),
            NOSBAR_SCALE=a.scale,
            NOSBAR_ASSETS=str(ROOT.parent / 'eww/assets'),
            NOSBAR_FRAMETIMES=str(self.frames),
            NOSBAR_KEYS=str(self.keys),
            NOSBAR_FPS=str(a.fps),
        )
        self.env = env
        self.spawn(['dbus-daemon', '--session', '--nofork', '--address=' + env['DBUS_SESSION_BUS_ADDRESS']])
        self.spawn(['Xvfb', f':{a.display}', '-screen', '0', a.screen + 'x24', '-nolisten', 'tcp'])
        wait_for(lambda: pathlib.Path(f'/tmp/.X11-unix/X{a.display}').exists(), what='Xvfb')
        wait_for(lambda: (self.link / 'bus').exists(), what='dbus')
        (t / 'i3.conf').write_text('font pango:monospace 8\nfocus_follows_mouse no\n')
        self.spawn(['i3', '-c', str(t / 'i3.conf')])
        env['I3SOCK'] = str(wait_for(lambda: next(self.link.joinpath('i3').glob('ipc-socket.*'), None), what='i3'))
        if a.picom:
            p = self.spawn(['picom', '--backend', 'xrender', '--config', getattr(a, 'picom_config', None) or '/dev/null'])
            time.sleep(0.4)
            if p.poll() is not None:
                raise RuntimeError('picom exited')
        self.app = self.spawn([str(self.binary)])
        wait_for(self.ready, 15, 'the bar socket')
        self.bar = f'bar_{a.bar}'
        self.command('bar', a.bar)
        wait_for(lambda: self.wins(self.bar), what='the bar window')
        return self

    def ready(self):
        if self.app.poll() is not None:
            raise RuntimeError('nosbar exited, see ' + str(self.tmp / 'session.log'))
        return (self.link / 'nosbar.sock').exists()

    def spawn(self, argv):
        p = subprocess.Popen(argv, env=getattr(self, 'env', None), stdout=self.log, stderr=self.log,
                             stdin=subprocess.DEVNULL)
        self.procs.append(p)
        return p

    def __exit__(self, *exc):
        # Only the processes this session started, newest first.
        for p in reversed(self.procs):
            if p.poll() is None:
                p.terminate()
        for p in reversed(self.procs):
            try:
                p.wait(5)
            except subprocess.TimeoutExpired:
                p.kill()
        self.log.close()
        if self.link.is_symlink():
            self.link.unlink()
        if self.args.out:
            shutil.copy(self.tmp / 'session.log', self.args.out / f'{self.tag}-session.log')
            if self.frames.exists():
                shutil.copy(self.frames, self.args.out / f'{self.tag}-frames.jsonl')
        shutil.rmtree(self.tmp, ignore_errors=True)

    def command(self, *args):
        with socket.socket(socket.AF_UNIX) as s:
            s.settimeout(10)
            s.connect(str(self.link / 'nosbar.sock'))
            s.sendall((json.dumps(args) + '\n').encode())
            reply = s.recv(4096)
            if not reply.startswith(b'ok'):
                raise RuntimeError(reply)

    def xdo(self, *args):
        return subprocess.run(['xdotool', *args], env=self.env, text=True, capture_output=True).stdout.strip()

    def wins(self, name):
        return self.xdo('search', '--onlyvisible', '--name', f'^{name}$').split()

    def locate(self, window, key):
        """Screen rectangle of the element `key` (NOSBAR_KEYS)."""
        f = self.keys / f'{window}.json'

        def find():
            try:
                return json.loads(f.read_text()).get(key)
            except (OSError, ValueError):
                return None
        return wait_for(find, 5, f'{key} in {window}')

    def quiet(self, seconds, timeout):
        """Wait until the frame log has had no new line for `seconds`."""
        def lines():
            return self.frames.read_text().count('\n') if self.frames.exists() else 0
        deadline = time.monotonic() + timeout
        last, since = lines(), time.monotonic()
        while time.monotonic() < deadline:
            time.sleep(0.05)
            n = lines()
            if n != last:
                last, since = n, time.monotonic()
            elif time.monotonic() - since >= seconds:
                return True
        return False

    def idle_cpu(self, seconds):
        a, t = cpu_ticks(self.app.pid), time.monotonic()
        time.sleep(seconds)
        used = (cpu_ticks(self.app.pid) - a) / os.sysconf('SC_CLK_TCK')
        return {'seconds': round(time.monotonic() - t, 2), 'cpu_ms': round(used * 1000, 1),
                'cpu_percent': round(used / (time.monotonic() - t) * 100, 3)}


class Sampler(threading.Thread):
    """CPU of the bar every 20 ms, for the CPU of each transition."""

    def __init__(self, pid):
        super().__init__(daemon=True)
        self.pid, self.samples, self.stop = pid, [], threading.Event()

    def run(self):
        while not self.stop.is_set():
            self.samples.append((time.time() * 1000, cpu_ns(self.pid)))
            time.sleep(0.02)

    def between(self, t0, t1):
        before = [s for s in self.samples if s[0] <= t0]
        after = [s for s in self.samples if s[0] >= t1]
        if not before or not after:
            return None
        return (after[0][1] - before[-1][1]) / 1e6, after[0][0] - before[-1][0]


def play(s, steps, record=None):
    rec = None
    raw = s.tmp / 'capture.mkv'
    if record:
        # Light capture first (the bar shares the CPU), the real encode after.
        rec = subprocess.Popen(
            ['ffmpeg', '-loglevel', 'error', '-y', '-f', 'x11grab', '-framerate', '60', '-draw_mouse', '1',
             '-video_size', f'{s.args.record_size}', '-i', f':{s.args.display}.0+{s.args.record_origin}',
             '-c:v', 'libx264', '-preset', 'ultrafast', '-crf', '8', '-pix_fmt', 'yuv444p', str(raw)],
            env=s.env, stdin=subprocess.PIPE, stdout=s.log, stderr=s.log)
        time.sleep(1.0)
    marks = []
    named = {}
    for action, window, what, extra, wait in steps:
        marks.append((time.time() * 1000, action, what))
        if action == 'click':
            win = s.bar if window == 'bar' else window
            x, y, w, h = s.locate(win, what)
            s.xdo('mousemove', str(int(x + w / 2)), str(int(y + h / 2)), 'click', str(extra))
        elif action == 'key':
            s.xdo('key', what)
        elif action == 'type':
            s.xdo('type', '--delay', str(int(extra * 1000)), what)
        elif action == 'cmd':                       # IPC command to the bar
            s.command(*what)
        elif action == 'spawn' and isinstance(what, str):  # a command, by name for signal/stop
            named[window] = s.spawn(what.split())
        elif action == 'spawn':                     # tools/<script> for the session's life
            s.spawn([sys.executable, str(TOOLS / what[0]), *(w.format(tmp=s.tmp) for w in what[1:])])
        elif action == 'signal':                    # SIG<what> to a named spawn
            named[window].send_signal(getattr(signal, f'SIG{what}'))
        elif action == 'stop':                      # a named spawn ends
            named.pop(window).terminate()
        elif action == 'sh':                        # one shell command in the session
            subprocess.run(what, shell=True, env=s.env, stdout=s.log, stderr=s.log)
        elif action == 'run':                       # a program in the session (notify-send on its bus)
            subprocess.run(what, env=s.env, stdout=s.log, stderr=s.log, timeout=10)
        elif action == 'settle':                    # `wait` s, then until `extra` s without frames (10 s max)
            time.sleep(wait)
            s.quiet(extra, 10)
            continue
        # Any other action (e.g. 'sleep') only waits.
        time.sleep(wait)
    if rec:
        time.sleep(0.5)
        rec.communicate(b'q', timeout=30)
        subprocess.run(
            ['ffmpeg', '-loglevel', 'error', '-y', '-i', str(raw), '-vf', f'scale=-2:{s.args.record_height}:flags=lanczos',
             '-c:v', 'libx264', '-preset', 'slow', '-crf', '20', '-pix_fmt', 'yuv420p', '-movflags', '+faststart',
             str(record)], check=True)
    return marks


def transitions(path):
    """start/frame/end events grouped per transition, in order."""
    out, open_ = [], {}
    if not path.exists():
        return out
    for line in path.read_text().splitlines():
        try:
            ev = json.loads(line)
        except ValueError:
            continue
        w = ev['window']
        if ev['ev'] == 'late':                      # the system woke the bar late
            for tr in open_.values():
                tr['late'].append(ev['late_us'] / 1000)
        elif ev['ev'] == 'start':
            open_[w] = {'window': w, 'transition': ev['transition'], 'start': ev['t'],
                        'expected_ms': ev['expected_ms'], 'frames': [], 'late': []}
            out.append(open_[w])
        elif ev['ev'] == 'frame' and w in open_:
            open_[w]['frames'].append(ev)
        elif ev['ev'] == 'end' and w in open_:
            open_[w]['end'] = ev['t']
            open_[w]['actual_ms'] = ev['actual_ms']
            del open_[w]
    return out


def report(trs, sampler, target_ms):
    rows = []
    for tr in trs:
        ts = [f['t'] for f in tr['frames']]
        gaps = [b - a for a, b in zip(ts, ts[1:])]
        row = {
            'window': tr['window'], 'transition': tr['transition'],
            'expected_ms': tr['expected_ms'], 'actual_ms': tr.get('actual_ms'),
            'frames': len(ts),
            'first_frame_ms': round(ts[0] - tr['start'], 2) if ts else None,
            'max_interval_ms': round(max(gaps), 2) if gaps else 0.0,
            'p95_interval_ms': round(percentile(gaps, 95), 2),
            'mean_interval_ms': round(statistics.fmean(gaps), 2) if gaps else 0.0,
            'dropped': sum(g > 2 * target_ms for g in gaps),
            'p95_paint_ms': round(percentile([f['paint_us'] / 1000 for f in tr['frames']], 95), 2),
            'p95_present_ms': round(percentile([f['present_us'] / 1000 for f in tr['frames']], 95), 2),
            'size': f"{tr['frames'][-1]['w']}x{tr['frames'][-1]['h']}" if tr['frames'] else None,
            'late_wake_ms': round(max(tr['late']), 2) if tr['late'] else 0.0,
        }
        if sampler and 'end' in tr:
            c = sampler.between(tr['start'], tr['end'])
            if c:
                row['cpu_ms'] = round(c[0], 1)
                row['cpu_percent'] = round(c[0] / c[1] * 100, 1)
        rows.append(row)
    return rows


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument('--binary', default=str(ROOT / 'target/release/nosbar'))
    ap.add_argument('--baseline', help='binary to compare the idle CPU with (e.g. built from main)')
    ap.add_argument('--display', type=int, default=97)
    ap.add_argument('--screen', default='2560x1600')
    ap.add_argument('--scale', default='1.6')
    ap.add_argument('--fps', type=int, default=60)
    ap.add_argument('--bar', default='left', choices=['left', 'top'])
    ap.add_argument('--settings', default=str(pathlib.Path.home() / '.config/nosbar/settings.toml'))
    ap.add_argument('--theme', choices=['dark', 'light'])
    ap.add_argument('--warm-thumbnails', action='store_true',
                    help="copy ~/.cache's wallpaper thumbnails: with none, opening Ajustes decodes every "
                         'wallpaper again (two cores for a second or two, which the desktop never pays)')
    ap.add_argument('--picom', action='store_true', help='xrender compositor in the session (real fades)')
    ap.add_argument('--picom-config', help='its config file (default: none, /dev/null)')
    ap.add_argument('--scenario', default='wifi', choices=sorted(SCENARIOS))
    ap.add_argument('--idle', type=float, default=30, help='seconds of idle CPU measurement')
    ap.add_argument('--idle-tolerance', type=float, default=0.05,
                    help='idle CPU percent allowed above the baseline (clock ticks are 10 ms)')
    ap.add_argument('--record', type=pathlib.Path,
                    help='record the scenario to this mp4 (H.264, yuv420p, faststart); not for comparing numbers')
    ap.add_argument('--record-size', default='880x1600', help='screen area recorded, from --record-origin')
    ap.add_argument('--record-origin', default='0,0', help='its top-left corner, X,Y')
    ap.add_argument('--record-height', type=int, default=1080, help='height of the final H.264 video')
    ap.add_argument('--tmp', default=None, help='where the session directory goes')
    ap.add_argument('--runtime-link', help='short symlink used as XDG_RUNTIME_DIR (socket path limit)')
    ap.add_argument('--out', type=pathlib.Path, help='keep logs, frame logs and the JSON report here')
    a = ap.parse_args()
    if a.out:
        a.out.mkdir(parents=True, exist_ok=True)
    target = 1000 / a.fps
    result = {'binary': a.binary, 'scenario': a.scenario, 'picom': a.picom, 'fps': a.fps, 'scale': a.scale}

    if a.baseline:
        with Session(a, a.baseline, 'baseline') as s:
            time.sleep(5)
            result['baseline_idle'] = s.idle_cpu(a.idle)
            print('baseline idle', result['baseline_idle'], flush=True)

    with Session(a, a.binary, 'bench') as s:
        time.sleep(5)
        result['idle'] = s.idle_cpu(a.idle)
        print('idle', result['idle'], flush=True)
        sampler = Sampler(s.app.pid)
        sampler.start()
        result['steps'] = play(s, SCENARIOS[a.scenario], a.record)
        time.sleep(1.0)
        lines_before = s.frames.read_text().count('\n') if s.frames.exists() else 0
        result['idle_after'] = s.idle_cpu(min(a.idle, 10))
        lines_after = s.frames.read_text().count('\n') if s.frames.exists() else 0
        sampler.stop.set()
        result['idle_after']['frame_log_lines'] = lines_after - lines_before
        result['transitions'] = report(transitions(s.frames), sampler, target)

    fails = []
    for t in result['transitions']:
        name = f"{t['window']} {t['transition']}"
        # A wake-up the system made late is not the bar's work: said, not excused.
        late = f" (the system woke the bar {t['late_wake_ms']} ms late in it)" if t['late_wake_ms'] else ''
        if t['p95_interval_ms'] > 20:
            fails.append(f'{name}: p95 interval {t["p95_interval_ms"]} ms > 20{late}')
        if t['max_interval_ms'] > 50:
            fails.append(f'{name}: interval {t["max_interval_ms"]} ms > 50')
    if 'baseline_idle' in result:
        if result['idle']['cpu_percent'] > result['baseline_idle']['cpu_percent'] + a.idle_tolerance:
            fails.append(f"idle CPU {result['idle']['cpu_percent']}% > baseline {result['baseline_idle']['cpu_percent']}%")
    if result['idle_after']['frame_log_lines']:
        fails.append(f"{result['idle_after']['frame_log_lines']} transition frames in idle")
    result['fails'] = fails

    cols = ['transition', 'expected_ms', 'actual_ms', 'frames', 'first_frame_ms', 'p95_interval_ms',
            'max_interval_ms', 'dropped', 'p95_paint_ms', 'p95_present_ms', 'cpu_ms', 'cpu_percent',
            'late_wake_ms']
    print('\t'.join(['window'] + cols))
    for t in result['transitions']:
        print('\t'.join([t['window']] + [str(t.get(c, '')) for c in cols]))
    print('idle before:', result['idle'], '| after:', result['idle_after'],
          '| baseline:', result.get('baseline_idle'))
    if a.out:
        (a.out / 'report.json').write_text(json.dumps(result, indent=2))
    for f in fails:
        print('FAIL', f)
    return 1 if fails else 0


if __name__ == '__main__':
    sys.exit(main())
