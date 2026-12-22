#!/usr/bin/env python3
"""A set of moves on one routed board, one line a move: does it close, with which lift (the least,
legs, whole nets), in how many rounds and seconds, with how much copper; and is the board it wrote whole (a move by nothing
on it exits 0: the move itself reads what it writes and refuses a parted net, and this reads it again).

    tests/moves.py BOARD.kicad_pcb MOVES.txt OUTDIR [--flags FILE] [--base OLD.tsv] [TAG ...]

MOVES.txt: TAG REFS DX,DY a line (tests/moves/4x4.txt). --flags: a file of astar route's flags for the
board, one argument a line. The rows go to OUTDIR/moves.tsv; with --base, a move that closed in OLD.tsv
and does not now, or a written board that is not whole, is said and the exit is 1.
"""
import filecmp, os, re, subprocess, sys, time

def main():
    a = sys.argv[1:]
    def opt(name):
        if name in a:
            i = a.index(name); v = a[i + 1]; del a[i:i + 2]; return v
    flags, base = opt('--flags'), opt('--base')
    board, moves, out = a[0], a[1], a[2]
    only = a[3:]
    flags = [l for l in open(flags).read().split('\n') if l] if flags else []
    exe = os.path.join(os.path.dirname(os.path.dirname(os.path.abspath(__file__))), 'target', 'release', 'astar')
    os.makedirs(out, exist_ok=True)
    old = {}
    if base:
        for l in open(base):
            f = l.rstrip('\n').split('\t')
            old[f[0]] = f
    rows, bad = [], 0
    for l in open(moves):
        f = l.split()
        if not f or f[0].startswith('#') or (only and f[0] not in only):
            continue
        tag, refs, by = f
        o = os.path.join(out, tag + '.kicad_pcb')
        t = time.time()
        r = subprocess.run([exe, 'move', board, '-o', o, '--part', refs, '--by', by, *flags], capture_output=True, text=True)
        secs = time.time() - t
        log = r.stdout + r.stderr
        open(os.path.join(out, tag + '.log'), 'w').write(log)
        m = re.search(r'these (\d+) nets together: ([\d.]+) mm and (\d+) via\(s\) before, ([\d.]+) mm and (\d+) after', log)
        rd = re.search(r'in (\d+) round', log)
        way = 'whole' if 'routed again with every net whole' in log else 'legs' if 'routed again with the nets it unsettles lifted whole' in log else 'least'
        whole = '-'
        if r.returncode == 0:
            back = os.path.join(out, tag + '.back.kicad_pcb')
            z = subprocess.run([exe, 'move', o, '-o', back, '--part', refs.split(',')[0], '--by', '0,0', *flags], capture_output=True, text=True)
            # (a move by nothing lays nothing on a whole board, a stated pair's track neither: the move
            # itself says a pair it gave room, as a gain to be had)
            whole = 'NOT WHOLE (exit %d)' % z.returncode if z.returncode else 'NOT WHOLE (a move by nothing changed it)' if not filecmp.cmp(o, back, shallow=False) else 'whole, a gain to be had' if 'a gain to be had' in log else 'whole'
        row = [tag, 'closes' if r.returncode == 0 else 'exit %d' % r.returncode, way, rd.group(1) if rd else '-', '%.1f' % secs] + (list(m.groups()) if m else ['-'] * 5) + [whole]
        rows.append(row)
        note = ''
        if tag in old and old[tag][1] == 'closes' and row[1] != 'closes':
            note, bad = '  <- closed before', bad + 1
        if whole.startswith('NOT'):
            note, bad = note + '  <- the board written is not whole', bad + 1
        print('%-5s %-7s %-5s r%-2s %5ss  %2s nets %7s mm/%-3s -> %7s mm/%-3s  %s%s' % (*row, note), flush=True)
    open(os.path.join(out, 'moves.tsv'), 'w').write(''.join('\t'.join(r) + '\n' for r in rows))
    sys.exit(1 if bad else 0)

main()
