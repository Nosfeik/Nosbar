#!/usr/bin/env python3
"""What the bar did around a transition, frame by frame.

Puts together the frame log of a transition_bench.py run (bench-frames.jsonl,
NOSBAR_FRAMETIMES) and the steps of NOSBAR_RENDER_TIMINGS in its session
log (bench-session.log): input, topics, view, layout, pictures, present and
late wake-ups, in ms from the start of the transition, with the interval
before each frame of that window.

  NOSBAR_RENDER_TIMINGS=1 python3 tools/transition_bench.py --scenario settings --out /tmp/b ...
  python3 tools/transition_timeline.py /tmp/b settings settings-page --index 3

The run's report says which one is slow: --index counts the transitions of
that window whose label contains the text (0 = first, -1 = last).
"""
import argparse, json, re


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument('out', help='--out directory of transition_bench.py')
    ap.add_argument('window')
    ap.add_argument('label', help='part of the transition label (e.g. fade, settings-page)')
    ap.add_argument('--index', type=int, default=0)
    ap.add_argument('--before', type=float, default=30, help='ms before the start')
    ap.add_argument('--after', type=float, default=400, help='ms after the start')
    a = ap.parse_args()

    evs = []
    for line in open(f'{a.out}/bench-frames.jsonl'):
        try:
            e = json.loads(line)
        except ValueError:
            continue
        evs.append((e['t'], e))
    for line in open(f'{a.out}/bench-session.log', errors='replace'):
        m = re.match(r'step t=([\d.]+) (.*)', line.strip())
        if m:
            evs.append((float(m.group(1)), m.group(2)))
    evs.sort(key=lambda x: x[0])
    starts = [t for t, e in evs if isinstance(e, dict) and e['ev'] == 'start'
              and e['window'] == a.window and a.label in e['transition']]
    if not starts:
        raise SystemExit('no such transition')
    t0 = starts[a.index]
    last = None
    for t, e in evs:
        if not t0 - a.before <= t <= t0 + a.after:
            continue
        if isinstance(e, str):
            print(f'{t - t0:8.1f}          {e}')
        elif e['ev'] == 'late':
            print(f"{t - t0:8.1f}         the system woke the bar {e['late_us'] / 1000:.1f} ms late")
        elif e['ev'] == 'frame':
            gap = '' if last is None or e['window'] != a.window else f'{t - last:5.1f}'
            if e['window'] == a.window:
                last = t
            print(f"{t - t0:8.1f} {gap:>6}  frame {e['window']} {e['transition']} p={e['p']} "
                  f"paint={e['paint_us']} present={e['present_us']}")
        else:
            print(f"{t - t0:8.1f}         {e['ev']} {e['window']} {e['transition']}")


if __name__ == '__main__':
    main()
