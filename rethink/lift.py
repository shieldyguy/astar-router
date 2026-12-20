#!/usr/bin/env python3
"""lift.py IN OUT R X,Y [X,Y ...] : take off every track, arc and via (any net) with an end within R mm
of one of the points (file coordinates), except copper lying inside a keep-out named "tap ...".
Prints what it took, by net."""
import re, sys, collections
src, dst, R = sys.argv[1], sys.argv[2], float(sys.argv[3])
pts = [tuple(map(float, a.split(','))) for a in sys.argv[4:]]
lines = open(src).read().split('\n')
# top-level blocks: a line "\t(kind" ... to its closing "\t)"
blocks, i = [], 0
while i < len(lines):
    m = re.match(r'^\t\((\w+)\s*$', lines[i])
    if m:
        j = i
        while lines[j] != '\t)': j += 1
        blocks.append((m.group(1), i, j)); i = j + 1
    else:
        blocks.append((None, i, i)); i += 1
num = r'(-?[\d.]+)'
def xy(txt, key):
    m = re.search(r'\(%s %s %s' % (key, num, num), txt)
    return (float(m.group(1)), float(m.group(2))) if m else None
taps = []
for k, a, b in blocks:
    if k == 'zone':
        t = '\n'.join(lines[a:b+1])
        if re.search(r'\(name "tap ', t):
            p = [(float(x), float(y)) for x, y in re.findall(r'\(xy %s %s\)' % (num, num), t)]
            taps.append((min(x for x, _ in p)-.05, min(y for _, y in p)-.05, max(x for x, _ in p)+.05, max(y for _, y in p)+.05))
intap = lambda p: any(x0 <= p[0] <= x1 and y0 <= p[1] <= y1 for x0, y0, x1, y1 in taps)
near = lambda p: any((p[0]-x)**2 + (p[1]-y)**2 <= R*R for x, y in pts)
out, took = [], collections.Counter()
for k, a, b in blocks:
    t = '\n'.join(lines[a:b+1])
    if k in ('segment', 'arc', 'via'):
        ends = [xy(t, 'at')] if k == 'via' else [xy(t, 'start'), xy(t, 'end')]
        if any(near(p) for p in ends) and not all(intap(p) for p in ends):
            net = re.search(r'\(net "([^"]*)"', t)
            took[(net.group(1) if net else '?', 'via' if k == 'via' else 'track')] += 1
            continue
    out.append(t)
open(dst, 'w').write('\n'.join(out))
nets = sorted({n for n, _ in took})
print('lifted %d track pieces and %d vias of %d nets: %s' % (sum(v for (n, k), v in took.items() if k == 'track'),
      sum(v for (n, k), v in took.items() if k == 'via'), len(nets), ' '.join(nets)))
