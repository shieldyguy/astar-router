#!/usr/bin/env python3
"""draw.py SCENE.json PLAN.json OUT.svg [--title TEXT] [--mark X,Y ...]: a scene and the copper a plan lays on it,
as a picture. Front copper red, back copper blue, pads grey (named), keep-outs hatched, copper the board came
with darker, vias as rings; each --mark is a checkpoint, drawn as a cross in the round the track may pass in
(--within MM, 0.5). The repo has no drawing of a scene of its own: this is the examples' own."""
import json, math, sys

args = sys.argv[1:]
title, marks, within = "", [], 0.5
files = []
i = 0
while i < len(args):
    if args[i] == "--title":
        title = args[i + 1]; i += 2
    elif args[i] == "--within":
        within = float(args[i + 1]); i += 2
    elif args[i] == "--mark":
        i += 1
        while i < len(args) and not args[i].startswith("--"):
            x, y = args[i].split("@")[0].split(",")
            marks.append((float(x), float(y))); i += 1
    else:
        files.append(args[i]); i += 1
scene, plan, out = json.load(open(files[0])), json.load(open(files[1])), files[2]

xs = [v for e in scene["outline"] for v in e["line"][0::2]]
ys = [v for e in scene["outline"] for v in e["line"][1::2]]
x0, y0, W, H = min(xs), min(ys), max(xs) - min(xs), max(ys) - min(ys)
Z, PAD, TOP = 60, 20, 44          # pixels a mm, margin, room for the title
COL = {"F.Cu": "#d0342c", "B.Cu": "#2f6fd0"}
def X(x): return PAD + (x - x0) * Z
def Y(y): return TOP + (y - y0) * Z

def arc(s, m, e):
    """An arc through three points, as an SVG arc."""
    ax, ay, bx, by, cx, cy = *s, *m, *e
    d = 2 * (ax * (by - cy) + bx * (cy - ay) + cx * (ay - by))
    if abs(d) < 1e-12:
        return f"L {X(cx):.2f} {Y(cy):.2f}"
    ux = ((ax * ax + ay * ay) * (by - cy) + (bx * bx + by * by) * (cy - ay) + (cx * cx + cy * cy) * (ay - by)) / d
    uy = ((ax * ax + ay * ay) * (cx - bx) + (bx * bx + by * by) * (ax - cx) + (cx * cx + cy * cy) * (bx - ax)) / d
    r = math.hypot(ax - ux, ay - uy)
    sweep = 1 if (bx - ax) * (cy - ay) - (by - ay) * (cx - ax) > 0 else 0
    return f"A {r * Z:.2f} {r * Z:.2f} 0 0 {sweep} {X(cx):.2f} {Y(cy):.2f}"

def path(pieces):
    d, at = "", None
    for p in pieces:
        v = p.get("line") or p.get("arc")
        if at != (v[0], v[1]):
            d += f"M {X(v[0]):.2f} {Y(v[1]):.2f} "
        d += (f"L {X(v[2]):.2f} {Y(v[3]):.2f} " if "line" in p else arc((v[0], v[1]), (v[2], v[3]), (v[4], v[5])) + " ")
        at = (v[-2], v[-1])
    return d

o = [f'<svg xmlns="http://www.w3.org/2000/svg" width="{W * Z + 2 * PAD:.0f}" height="{H * Z + PAD + TOP:.0f}" font-family="Helvetica, Arial, sans-serif">',
     '<defs><pattern id="hatch" width="8" height="8" patternUnits="userSpaceOnUse" patternTransform="rotate(45)"><rect width="8" height="8" fill="#f3e9c6"/><line x1="0" y1="0" x2="0" y2="8" stroke="#b89a2e" stroke-width="2"/></pattern></defs>',
     '<rect width="100%" height="100%" fill="white"/>',
     f'<text x="{PAD}" y="28" font-size="18" fill="#222">{title}</text>',
     f'<rect x="{X(x0)}" y="{Y(y0)}" width="{W * Z}" height="{H * Z}" fill="#f7f7f4" stroke="#444" stroke-width="2"/>']
for k in scene.get("keepouts", []):
    o.append('<polygon points="' + " ".join(f"{X(p[0]):.1f},{Y(p[1]):.1f}" for p in k["poly"]) + '" fill="url(#hatch)" stroke="#b89a2e"/>')
for t in scene.get("copper", {}).get("tracks", []):
    o.append(f'<path d="{path(t["path"])}" fill="none" stroke="#7a4a1a" stroke-width="{t["width"] * Z:.1f}" stroke-linecap="round" stroke-linejoin="round" opacity="0.85"/>')
for p in scene["pads"]:
    pts = p["shape"].get("poly")
    if pts:
        o.append('<polygon points="' + " ".join(f"{X(q[0]):.1f},{Y(q[1]):.1f}" for q in pts) + '" fill="#9a9a9a" stroke="#555"/>')
    o.append(f'<text x="{X(p["at"][0]):.1f}" y="{Y(p["at"][1] - p["size"][1] / 2) - 6:.1f}" font-size="13" text-anchor="middle" fill="#333">{p["ref"]} ({p.get("net", "")})</text>')
for layer in ("B.Cu", "F.Cu"):
    for n in plan["nets"]:
        for t in n["tracks"]:
            if t["layer"] == layer:
                o.append(f'<path d="{path(t["path"])}" fill="none" stroke="{COL.get(layer, "#3a9a3a")}" stroke-width="{t["width"] * Z:.1f}" stroke-linecap="round" stroke-linejoin="round" opacity="0.9"/>')
for n in plan["nets"]:
    for v in n.get("vias", []):
        at = v["at"]
        o.append(f'<circle cx="{X(at[0]):.1f}" cy="{Y(at[1]):.1f}" r="{v.get("size", 0.6) / 2 * Z:.1f}" fill="#d9b23a" stroke="#6b5510"/><circle cx="{X(at[0]):.1f}" cy="{Y(at[1]):.1f}" r="{v.get("drill", 0.3) / 2 * Z:.1f}" fill="white"/>')
for k, (mx, my) in enumerate(marks):
    cx, cy = X(mx), Y(my)
    o.append(f'<circle cx="{cx:.1f}" cy="{cy:.1f}" r="{within * Z:.1f}" fill="#1a8f3c" fill-opacity="0.12" stroke="#1a8f3c" stroke-dasharray="5 4"/>')
    o.append(f'<path d="M {cx - 7} {cy - 7} L {cx + 7} {cy + 7} M {cx - 7} {cy + 7} L {cx + 7} {cy - 7}" stroke="#0d6b2a" stroke-width="2.5"/>')
    o.append(f'<text x="{cx + within * Z + 4:.1f}" y="{cy - within * Z + 4:.1f}" font-size="13" fill="#0d6b2a">{k + 1}</text>')
o.append("</svg>")
open(out, "w").write("\n".join(o) + "\n")
