#!/usr/bin/env python3
"""The whole route's written board, read back: each board is routed (`astar route B -o O`) and its
output routed again; a board that is whole takes no copper the second time. One line a board.

    tests/readback.py OUTDIR BOARD.kicad_pcb ...     (default: every board in corpus/boards)

Exit 1 when a second route lays copper or lands fewer nets than the first said.
"""
import glob, os, re, subprocess, sys

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
exe = os.path.join(ROOT, 'target', 'release', 'astar')
out = sys.argv[1]
boards = sys.argv[2:] or sorted(glob.glob(os.path.join(ROOT, 'corpus', 'boards', '*', '*.kicad_pcb')))
os.makedirs(out, exist_ok=True)
bad = 0
for b in boards:
    name = os.path.basename(os.path.dirname(b)) if not sys.argv[2:] else os.path.splitext(os.path.basename(b))[0]
    o, o2 = os.path.join(out, name + '.kicad_pcb'), os.path.join(out, name + '.again.kicad_pcb')
    line = lambda r: (re.search(r'astar: (\d+ of \d+ nets joined[^;]*)', r.stdout + r.stderr) or [None, '?'])[1]
    r1 = subprocess.run([exe, 'route', b, '-o', o], capture_output=True, text=True)
    if not os.path.exists(o):
        print('%-34s not written (exit %d)' % (name, r1.returncode)); continue
    r2 = subprocess.run([exe, 'route', o, '-o', o2], capture_output=True, text=True)
    one, two = line(r1), line(r2)
    # (the comma before it: '10.0 mm, 0 vias' ends the same way)
    whole = two.endswith(', 0.0 mm, 0 vias') and two.split(' nets')[0] == one.split(' nets')[0]
    bad += not whole
    print('%-34s %-48s read back: %s%s' % (name, one, two, '' if whole else '   <- NOT WHOLE'), flush=True)
sys.exit(1 if bad else 0)
