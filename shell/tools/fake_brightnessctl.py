#!/usr/bin/env python3
"""Stand-in for `brightnessctl` in test sessions (the osd's brightness).

Answers what services/brightness.rs asks (`-q set N%|N%+|N%-` and `-m`)
from a file next to $FAKE_NM_STATE, starting at 50 %. It never touches a
backlight. Installed by tools/transition_bench.py as `brightnessctl`.
"""
import os, pathlib, re, sys

STATE = pathlib.Path(os.environ.get('FAKE_NM_STATE', '/nonexistent')).with_name('brightness')


def load():
    try:
        return int(STATE.read_text())
    except (OSError, ValueError):
        return 50


def main(argv):
    level = load()
    dev = argv[argv.index('-d') + 1] if '-d' in argv else 'amdgpu_bl1'
    if 'set' in argv:
        m = re.fullmatch(r'(\d+)%([+-]?)', argv[argv.index('set') + 1])
        if not m:
            print('bad value', file=sys.stderr)
            return 1
        n, sign = int(m.group(1)), m.group(2)
        level = level + n if sign == '+' else level - n if sign == '-' else n
        level = max(0, min(100, level))
        STATE.write_text(str(level))
    if '-m' in argv:
        print(f'{dev},backlight,{level * 4000},{level}%,400000')
    return 0


if __name__ == '__main__':
    sys.exit(main(sys.argv[1:]))
