#!/usr/bin/env python3
"""A move on every corpus board. Each board is routed as the corpus gate routes it (corpus/run.py: astar's own
scene of the board, the plan laid on the bare board, KiCad's DRC), then on the routed board:

  the routed board routed again: the board back to the byte, as many nets joined as the route that made it
  said, and an exit that is a route's (corpus/run.py, ROUTED);
  the move by nothing: exit 0, and the board written back to the byte;
  a few moves picked by one rule, the same on every board and keyed to no name. Of the parts that are not locked
  (the board file's own lock: astar's scene calls a part with a hole fixed too, and such a part is moved here)
  and have routed copper at a pad, in the board's order: the first with two pads, the first with more than two,
  the first on the other side of the board from the first picked, the first with a through-hole pad. Each is
  moved STEP mm to +x, and where astar refuses the place itself (the part on its neighbour) to +y, -x, -y in
  turn; the first picked is also turned 90 degrees about its own place.

    tests/corpus_moves.py OUTDIR [NAME ...] [--step 0.3] [--budget 60]
    tests/corpus_moves.py --units      (how astar's refusals are read, with no board)

A row a move (OUTDIR/moves.jsonl, and a table): astar's exit, the lift that closed it (the least, legs, whole
nets), rounds, seconds beside the board's own route time, the nets and copper before and after, whether the
board written is whole (a move by nothing on it exits 0 and writes it back to the byte, as tests/moves.py
asks), and KiCad's DRC of the board written against the routed board it started from, counted as the corpus
gate counts (tests/judge.py): the errors between things that had none, and the unconnected items.
Exit 1 for what is a fault of the move and not of the step picked: an exit of 2 on a board the route read, an
exit other than 0, 1 and 4, a board written that is not whole, one with an error or an unconnected item
KiCad did not find on the routed board, or astar's word after the route that what moved stands too near what
stayed. Only the place astar refuses before the route (the part on its neighbour's pads) is the step's. A courtyard KiCad finds on another's is the step's own where astar's own
line names it (`X's courtyard is N mm into Y's, which it was not before the move`), and is counted apart.
$ASTAR names the binary (else target/release/astar), $KICAD_CLI KiCad's. Each board's routed copy is
corpus/out/NAME/ as the gate leaves it; the moved boards and astar's lines are OUTDIR/NAME/.
"""
import argparse, collections, filecmp, json, os, re, statistics, subprocess, sys, time

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(HERE)
sys.path[:0] = [HERE, os.path.join(ROOT, "corpus")]
import judge as J
import run as R

WAYS = (("+x", 1, 0), ("+y", 0, 1), ("-x", -1, 0), ("-y", 0, -1))
PLACE = "would stand on another part's pads"      # astar's words for a place it refuses, before the route (free.rs begin)
NEAR = "stands too near what stayed"              # its words after the route (free.rs unwritten): a fault of the move
JOINED = re.compile(r"\d+ of \d+ nets joined")
WHY = ("is left open", "stands within", "in pieces", "is not whole at", "the board as it would be written", "is locked")


def kids(text, i):
    """the direct children of the list that opens at text[i]: [(start, end)], each a list of its own"""
    out, depth, start, quoted, j = [], 0, None, False, i
    while j < len(text):
        c = text[j]
        if quoted:
            if c == "\\":
                j += 1
            elif c == '"':
                quoted = False
        elif c == '"':
            quoted = True
        elif c == "(":
            depth += 1
            if depth == 2:
                start = j
        elif c == ")":
            depth -= 1
            if depth == 1:
                out.append((start, j + 1))
            elif depth == 0:
                break
        j += 1
    return out


def locked(board):
    """the references of the footprints the board file itself locks"""
    text = open(board).read()
    out = set()
    for a, b in kids(text, text.index("(kicad_pcb")):
        if not text.startswith("(footprint", a):
            continue
        own = [text[c:d] for c, d in kids(text, a)]
        head = re.sub(r'"[^"]*"', "", text[a:b].split("(", 2)[1])      # (KiCad 7 and before: the word in the footprint's own line)
        if not (any(re.fullmatch(r"\(locked\s+yes\)", k) for k in own) or re.search(r"\blocked\b", head)):
            continue
        for k in own:
            m = re.match(r'\((?:property\s+"Reference"|fp_text\s+reference)\s+"([^"]*)"', k)
            if m:
                out.add(m.group(1))
    return out


def ends(seg):
    v = seg.get("line") or seg.get("arc") or []
    return [(v[0], v[1]), (v[-2], v[-1])] if len(v) >= 4 else []


def picks(scene, locks):
    """([(roles, ref)] by the rule, in its order, a part picked twice once with both roles; the first picked)"""
    parts = {p["ref"]: p for p in scene.get("parts", [])}
    pads = {}
    for p in scene["pads"]:
        pads.setdefault(p["ref"], []).append(p)                  # (a dict keeps the board's order)
    at = collections.defaultdict(list)                           # a net's routed copper: each point with its layer (None: a via)
    for t in scene.get("copper", {}).get("tracks", []):
        if t.get("net") and not t.get("drawn"):
            for seg in t["path"]:
                at[t["net"]] += [(xy, t["layer"]) for xy in ends(seg)]
    for v in scene.get("copper", {}).get("vias", []):
        if v.get("net"):
            at[v["net"]].append((tuple(v["at"]), None))

    def copper(p):
        """routed copper of the pad's net at the pad: a track's end or corner on its layer, or a via"""
        poly = p.get("shape", {}).get("poly")
        if poly:
            box = (min(q[0] for q in poly), min(q[1] for q in poly), max(q[0] for q in poly), max(q[1] for q in poly))
        else:
            r = max(p["size"]) / 2
            box = (p["at"][0] - r, p["at"][1] - r, p["at"][0] + r, p["at"][1] + r)
        layer = None if p.get("tht") else "B.Cu" if p.get("side") == "B" else "F.Cu"
        return any(box[0] <= x <= box[2] and box[1] <= y <= box[3] and (layer is None or l is None or l == layer)
                   for (x, y), l in at.get(p.get("net"), ()))

    side = lambda r: parts.get(r, {}).get("side") or pads[r][0].get("side") or "F"
    free = [r for r, ps in pads.items() if r not in locks and any(copper(p) for p in ps)]
    two = next((r for r in free if len(pads[r]) == 2), None)
    more = next((r for r in free if len(pads[r]) > 2), None)
    first = two or more
    other = next((r for r in free if first and side(r) != side(first)), None)
    hole = next((r for r in free if any(p.get("tht") for p in pads[r])), None)
    got = {}
    for role, r in (("two pads", two), ("more than two", more), ("the other side", other), ("through-hole", hole)):
        if r:
            got.setdefault(r, []).append(role)
    return [(", ".join(roles), r) for r, roles in got.items()], first


def move(astar, board, out, args):
    t = time.time()
    r = subprocess.run(["nice", "-n", "10", astar, "move", board, "-o", out, *args], capture_output=True, text=True)
    return r.returncode, r.stdout + r.stderr, time.time() - t


STRIP = re.compile(r"@-?\d+\.\d+,-?\d+\.\d+")           # where a thing of an error is: a moved part's own error goes with it


def one(astar, routed, base, folder, tag, ref, args):
    """One move of the routed board: its row."""
    out = os.path.join(folder, tag + ".kicad_pcb")
    rc, log, secs = move(astar, routed, out, args)
    open(os.path.join(folder, tag + ".log"), "w").write(log)
    said = [l for l in log.split("\n") if l.startswith("astar: move:")]
    lines = [l for l in log.split("\n") if l.strip()]
    panic = next((l.strip() for l in lines if "panicked at" in l), None)
    m = re.search(r"these (\d+) nets together: ([\d.]+) mm and (\d+) via\(s\) before, ([\d.]+) mm and (\d+) after", log)
    lifted = re.search(r"of (\d+) nets? lifted and laid again in (\d+) round", log)
    row = {"tag": tag, "ref": ref, "args": args, "exit": rc, "s": round(secs, 2), "last": (panic or (said or lines or [""])[-1])[:300],
           "way": None, "rounds": int(lifted.group(2)) if lifted else None, "nets": int(lifted.group(1)) if lifted else None,
           "copper": [float(m.group(2)), int(m.group(3)), float(m.group(4)), int(m.group(5))] if m else None, "panic": bool(panic),
           "place": None, "near_after": None,
           "yards": [l for l in lines if "courtyard is" in l and "which it was not before the move" in l][:4]}
    if rc != 0:
        # what stood in the way, in astar's own words: the lines that name it, then its last line
        named = [l.replace("astar: move: ", "") for l in lines if any(w in l for w in WHY)]
        row["why"] = ("; ".join(named[:3]) or row["last"])[:300]
        row["place"], row["near_after"] = refusal(rc, log)
        return row
    row["way"] = "whole" if "routed again with every net whole" in log else "legs" if "routed again with the nets it unsettles lifted whole" in log else "least"
    # whole: a move by nothing on the board written exits 0 and writes it back to the byte
    back = out[:-len(".kicad_pcb")] + ".back.kicad_pcb"
    zc, _, _ = move(astar, out, back, ["--part", ref, "--by", "0,0"])
    row["whole"] = f"exit {zc}" if zc else "whole" if filecmp.cmp(out, back, shallow=False) else "a move by nothing changed it"
    if os.path.exists(back):
        os.remove(back)
    # KiCad's word, as the corpus gate counts it, against the routed board
    J.copy_project(routed, out)
    try:
        now = J.drc(out, os.path.join(folder, tag + ".drc.json"), 900)
    except RuntimeError as e:
        row["kicad"] = f"did not run: {e}"[:200]
        return row
    strict = collections.Counter(now["ids"]) - collections.Counter(base["ids"])
    loose = collections.Counter(STRIP.sub("", i) for i in now["ids"]) - collections.Counter(STRIP.sub("", i) for i in base["ids"])
    row["kicad_new"] = dict(collections.Counter(k.split("|", 1)[0] for k in loose.elements()))
    row["kicad_new_ids"] = sorted(loose.elements())[:6]
    row["kicad_went_with_the_part"] = sum(strict.values()) - sum(loose.values())
    row["unconnected"] = [base["unconnected"], now["unconnected"]]
    return row


def refusal(rc, log):
    """(place, near): the place astar refused before the route, as the step's own ("on another part's pads"
    and the lines that name the pads), else None; and what moved standing too near what stayed after the
    route, a fault of the move (the lines that name it), else None. A place is refused with exit 1; what
    stands too near after the route is said with exit 1, or 4 where the move's own check finds more."""
    if rc == 0:
        return None, None
    named = "; ".join(l.replace("astar: move: ", "").strip() for l in log.split("\n") if "stands within" in l)[:300]
    if rc == 1 and PLACE in log:
        return "on another part's pads" + (f": {named}" if named else ""), None
    if NEAR in log:
        return None, named or NEAR
    return None, None


def units():
    """corpus_moves.py --units: the refusals are read as astar writes them (src/io/free.rs)"""
    src = open(os.path.join(ROOT, "src", "io", "free.rs")).read()
    assert PLACE in src and NEAR in src, "astar's words are not in src/io/free.rs"
    begin = "P1.1 stands within 0.2 mm of pad Q3.1\nastar: move: P1 would stand on another part's pads there: o.kicad_pcb is not written\n"
    assert refusal(1, begin) == ("on another part's pads: P1.1 stands within 0.2 mm of pad Q3.1", None), refusal(1, begin)
    after = "P1.1 stands within 0.2 mm of a track of b at 5.55,2.00@F.Cu\nastar: move: P1 moved: ...; 0 pad(s) open, and what moved stands too near what stayed: o.kicad_pcb is not written\n"
    for rc in (1, 4):
        place, near = refusal(rc, after)
        assert place is None and near == "P1.1 stands within 0.2 mm of a track of b at 5.55,2.00@F.Cu", (rc, place, near)
        row = {"exit": rc, "place": place, "near_after": near}
        assert any("too near what stayed" in x for x in faults(row)), faults(row)
    both = "astar: move: P1 moved: ...; 2 pad(s) open, and what moved stands too near what stayed: o.kicad_pcb is not written\n"
    assert refusal(1, both) == (None, NEAR), refusal(1, both)
    assert refusal(1, "astar: move: P1 moved: ...; 1 pad(s) open: o.kicad_pcb is not written\n") == (None, None)
    assert refusal(0, after) == (None, None)
    assert not faults({"exit": 1, "place": "on another part's pads", "near_after": None})
    print("ok   corpus moves: the place refused before the route is the step's, what stands too near after it a fault")
    return 0


def faults(row):
    """what in a row is a fault of the move, not of the step picked"""
    f = []
    if row.get("near_after"):
        f.append(f"what moved stands too near what stayed, after the route ({row['near_after']})")
    if row.get("panic"):
        f.append("a panic")
    if row["exit"] == 2:
        f.append("exit 2 on a board the route read")
    elif row["exit"] not in (0, 1, 4):
        f.append(f"exit {row['exit']}")
    if row["exit"] == 0:
        if row.get("whole") != "whole":
            f.append(f"the board written is not whole ({row.get('whole')})")
        new = {k: v for k, v in (row.get("kicad_new") or {}).items() if not (k == "courtyards_overlap" and row.get("yards"))}
        if new:
            f.append("KiCad finds what the routed board has not: " + ", ".join(f"{v} {k}" for k, v in sorted(new.items())))
        if row.get("unconnected") and row["unconnected"][1] > row["unconnected"][0]:
            f.append(f"unconnected items {row['unconnected'][0]} before, {row['unconnected'][1]} after")
        if isinstance(row.get("kicad"), str):
            f.append("KiCad's DRC " + row["kicad"])
    return f


def board(entry, astar, budget, step, outdir):
    """One board: routed as the gate routes it, the move by nothing, the picked moves."""
    name = entry["name"]
    r = R.run_one(entry, astar, budget, R.commit(), 3)
    routed = os.path.join(R.OUT, name, name + ".kicad_pcb")
    got = {"board": name, "layers": r.get("layers"), "status": r["status"], "route_s": r.get("seconds"), "nets": r.get("nets"), "moves": []}
    if "landed" not in r or not os.path.exists(routed) or not os.path.exists(os.path.join(R.OUT, name, "drc.json")):
        return dict(got, skipped=f"no routed board ({r['status']}: {(r.get('why') or '')[:120]})")     # (the judge did not get to lay one)
    base = J.tally(json.load(open(os.path.join(R.OUT, name, "drc.json"))))
    folder = os.path.join(outdir, name)
    os.makedirs(folder, exist_ok=True)
    scene = os.path.join(folder, "routed.scene.json")
    s = subprocess.run([astar, "scene", routed, "-o", scene], capture_output=True, text=True)
    if s.returncode != 0 or not os.path.exists(scene):
        return dict(got, skipped="astar scene would not read the routed board: " + (s.stderr.strip().split("\n") or [""])[-1][:160])
    picked, first = picks(json.load(open(scene)), locked(routed))
    got["picked"] = picked
    # the routed board routed again: it lays nothing, the board comes back to the byte, and astar reads on it
    # the nets joined that its route said it joined
    again = os.path.join(folder, "again.kicad_pcb")
    joined = lambda text: (JOINED.search(text) or [None])[0]
    said = joined(open(os.path.join(R.OUT, name, "astar.log")).read())
    t = time.time()
    ar = subprocess.run(["nice", "-n", "10", astar, "route", routed, "-o", again], capture_output=True, text=True)
    same = os.path.exists(again) and filecmp.cmp(routed, again, shallow=False)
    reads = joined(ar.stdout + ar.stderr)
    row = {"tag": "again", "role": "the routed board routed again", "ref": "-", "args": ["", "", "astar route"], "exit": ar.returncode, "s": round(time.time() - t, 2),
           "last": ([l for l in (ar.stdout + ar.stderr).split("\n") if l.strip()] or [""])[-1][:300], "whole": "the same bytes" if same else "NOT THE SAME BYTES", "panic": "panicked at" in ar.stderr,
           "joined": [said, reads]}
    row["faults"] = (["a panic"] if row["panic"] else []) + ([f"exit {ar.returncode}"] if ar.returncode not in R.ROUTED else []) \
        + ([] if same else ["a route of the routed board does not give it back to the byte"]) \
        + ([] if reads == said else [f"the route said {said}, and astar reads on the board it made {reads}"])
    got["moves"].append(row)
    if os.path.exists(again):
        os.remove(again)
    if not first:
        return dict(got, skipped="no part that is not locked has routed copper at a pad")
    zero = os.path.join(folder, "nothing.kicad_pcb")
    zc, zlog, zs = move(astar, routed, zero, ["--part", first, "--by", "0,0"])
    open(os.path.join(folder, "nothing.log"), "w").write(zlog)
    same = zc == 0 and filecmp.cmp(routed, zero, shallow=False)
    row = {"tag": "nothing", "role": "the move by nothing", "ref": first, "args": ["--part", first, "--by", "0,0"], "exit": zc, "s": round(zs, 2),
           "last": ([l for l in zlog.split("\n") if l.strip()] or [""])[-1][:300], "whole": "the same bytes" if same else "NOT THE SAME BYTES" if zc == 0 else None,
           "panic": "panicked at" in zlog}
    row["faults"] = faults(dict(row, whole="whole"))        # (its exit, a panic; its bytes are the next line's)
    if zc == 0 and not same:
        row["faults"].append("a move by nothing does not write the board back to the byte")
    if zc != 0 and not row["faults"]:
        row["faults"].append(f"exit {zc} for a move by nothing")
    got["moves"].append(row)
    if os.path.exists(zero):
        os.remove(zero)
    for k, (role, ref) in enumerate(picked):
        refused = []
        for way, dx, dy in WAYS:
            tag = f"{k + 1}-{ref}"
            row = one(astar, routed, base, folder, tag, ref, ["--part", ref, "--by", f"{dx * step:g},{dy * step:g}"])
            if row["place"]:
                refused.append(f"{way} ({row['place']})")
                os.replace(os.path.join(folder, tag + ".log"), os.path.join(folder, f"{tag}.refused{len(refused)}.log"))
                continue
            break
        row.update(role=role, way_tried=way, place_refused=refused)
        row["faults"] = faults(row)
        got["moves"].append(row)
    row = one(astar, routed, base, folder, f"turn-{first}", first, ["--part", first, "--turn", "90"])
    row.update(role="the first picked, turned 90", place_refused=[])
    row["faults"] = faults(row)
    got["moves"].append(row)
    return got


def line(b, m):
    c = m.get("copper")
    own = m.get("kicad_new", {}).get("courtyards_overlap") if m.get("yards") else None
    new = {k: v for k, v in (m.get("kicad_new") or {}).items() if not (own and k == "courtyards_overlap")}
    kic = "-" if m["exit"] != 0 or m["tag"] in ("nothing", "again") else m["kicad"][:30] if isinstance(m.get("kicad"), str) else \
        (", ".join(f"{v} {k}" for k, v in sorted(new.items())) or "0 new") + (f", {own} courtyards_overlap astar's line names" if own else "") \
        + (f", {m['kicad_went_with_the_part']} went with the part" if m.get("kicad_went_with_the_part") else "")
    by = " ".join(m["args"][2:])
    return (f"{b['board'][:34]:34s} {b['layers'] or '-':>2} {'%.3f' % b['route_s'] if b['route_s'] is not None else '-':>6} {m['role'][:29]:29s} {m['ref'][:8]:8s} {by:14s} "
            f"{m['exit']:>4} {m.get('way') or '-':5s} {m['rounds'] if m.get('rounds') is not None else '-':>3} {m['s']:>6.2f} {m['nets'] if m.get('nets') is not None else '-':>4} "
            f"{'%.1f/%d -> %.1f/%d' % tuple(c) if c else '-':24s} {m.get('whole') or '-':14s} {kic}"
            + (f"  [place refused: {', '.join(m['place_refused'])}]" if m.get("place_refused") else "")
            + ("" if m["exit"] == 0 else f"  {m['last'][:150]}") + ("".join(f"  <- {x}" for x in m["faults"])))


def main():
    if sys.argv[1:] == ["--units"]:
        return units()
    ap = argparse.ArgumentParser()
    ap.add_argument("outdir")
    ap.add_argument("names", nargs="*")
    ap.add_argument("--step", type=float, default=0.3, help="each picked part's step, mm (0.3)")
    ap.add_argument("--budget", type=float, default=60, help="astar's seconds a board's route (60, the gate's)")
    a = ap.parse_args()
    astar = os.environ.get("ASTAR") or os.path.join(ROOT, "target", "release", "astar")
    if not os.path.exists(astar):
        print(f"FAIL corpus moves: no binary at {astar}")
        return 2
    entries = {e["name"]: e for e in json.load(open(R.MANIFEST))["boards"]}
    unknown = [n for n in a.names if n not in entries]
    if unknown:
        print(f"FAIL corpus moves: not in the manifest: {', '.join(unknown)}")
        return 2
    R.OWN_SCENE = True                                   # (the gate's own way: astar's scene of the board itself)
    os.makedirs(a.outdir, exist_ok=True)
    os.makedirs(R.OUT, exist_ok=True)
    rows = []
    print(f"{'board':34s} {'L':>2} {'route':>6} {'move':29s} {'part':8s} {'by':14s} exit {'lift':5s} {'rd':>3} {'s':>6} nets {'mm/vias before -> after':24s} {'written':14s} KiCad, against the routed board")
    with open(os.path.join(a.outdir, "moves.jsonl"), "w") as f:
        for e in ([entries[n] for n in a.names] if a.names else list(entries.values())):
            b = board(e, astar, a.budget, a.step, a.outdir)
            rows.append(b)
            f.write(json.dumps(b) + "\n")
            f.flush()
            if b.get("skipped"):
                print(f"{b['board'][:34]:34s} {b['layers'] or '-':>2} {'-':>6} {b['skipped']}", flush=True)
            for m in b["moves"]:
                print(line(b, m), flush=True)
    moved = [b for b in rows if any(m["tag"] == "nothing" for m in b["moves"])]
    ms = [m for b in moved for m in b["moves"] if m["tag"] not in ("nothing", "again")]
    zs = [m for b in moved for m in b["moves"] if m["tag"] == "nothing"]
    ag = [m for b in rows for m in b["moves"] if m["tag"] == "again"]
    closed = [m for m in ms if m["exit"] == 0]
    med = lambda v: f"{statistics.median(v):.2f}" if v else "-"
    role = lambda w: sum(w in m["role"] for m in ms)
    print(f"\n{len(rows)} boards; {len(moved)} with a move run; {len(rows) - len(moved)} without: " + (", ".join(f"{b['board']} ({b.get('skipped')})" for b in rows if b not in moved)[:600] or "none"))
    print(f"the routed board routed again: {sum(m['whole'] == 'the same bytes' for m in ag)} of {len(ag)} back to the byte")
    print(f"{len(ms)} moves ({role('two pads')} of a part of two pads, {role('more than two')} of more than two, {role('the other side')} on the other side, {role('through-hole')} with a through-hole pad, "
          f"{role('turned')} turned): {len(closed)} closed ({sum(m['way'] == 'least' for m in closed)} with the least lifted, {sum(m['way'] == 'legs' for m in closed)} at legs, "
          f"{sum(m['way'] == 'whole' for m in closed)} at whole nets); {sum(m['exit'] == 4 for m in ms)} not closed, by astar's own check (exit 4); "
          f"{sum(m['exit'] == 1 and not m.get('place') and not m.get('near_after') for m in ms)} with a pad left open (exit 1); "
          f"{sum(m['exit'] == 1 and bool(m.get('near_after')) for m in ms)} with what moved too near what stayed after the route (exit 1, a fault); "
          f"{sum(m['exit'] == 1 and bool(m.get('place')) for m in ms)} whose place astar refused, every way tried; {sum(m['exit'] not in (0, 1, 4) for m in ms)} other exits")
    print(f"the move by nothing: {sum(m['whole'] == 'the same bytes' for m in zs)} of {len(zs)} exit 0 with the board back to the byte; median {med([m['s'] for m in zs])} s, "
          f"a move {med([m['s'] for m in ms])} s, the board's own route {med([b['route_s'] for b in moved if b['route_s'] is not None])} s")
    yards = [m for m in closed if m.get("yards") and (m.get("kicad_new") or {}).get("courtyards_overlap")]
    print(f"KiCad on the {len(closed)} boards written: {sum(any(not (k == 'courtyards_overlap' and m.get('yards')) for k in (m.get('kicad_new') or {})) for m in closed)} with an error between things that had none, "
          f"{sum(bool(m.get('unconnected')) and m['unconnected'][1] > m['unconnected'][0] for m in closed)} with more unconnected items; "
          f"{len(yards)} with a courtyard on another's that astar's own line names (the step's own)")
    for b in moved:
        for m in b["moves"]:
            if m["tag"] not in ("nothing", "again") and m["exit"] != 0:
                print(f"not closed: {b['board']} {m['tag']} ({' '.join(m['args'])}), exit {m['exit']}: {m.get('why') or m['last']}"[:420])
    bad = [(b["board"], m) for b in rows for m in b["moves"] if m["faults"]]
    for name, m in bad:
        print(f"FAULT {name} {m['tag']} ({' '.join(m['args'])}): {'; '.join(m['faults'])}")
    print(f"{'FAIL' if bad else 'ok  '} corpus moves: {len(bad)} fault(s) of the move; rows: {os.path.join(a.outdir, 'moves.jsonl')}")
    return 1 if bad else 0


if __name__ == "__main__":
    sys.exit(main())
