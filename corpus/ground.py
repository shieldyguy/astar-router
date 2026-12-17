"""ground: the pours a corpus board is routed with where it draws none for its ground.

astar draws no pour and refuses a ground without one. The corpus boards are placed boards, many with no
pour drawn yet, so the harness draws the ground the way the house does, before the route: on four layers
the first free inner layer as a plane and a pour on each outer layer, on two a pour on the side with
fewer surface pads. `draw(scene)` adds the zones to a version 2 scene (as astar reads a zone the board
draws, 10 mil spokes over a 10 mil gap) and returns them as the plan's `planes`, which `given(plan, ...)`
writes into the plan so the judge lays them on the bare board. A board that draws its ground is left as it is.
"""

POUR = {"clearance": 0.2, "min_width": 0.2, "pads": "thermal", "thermal_gap": 0.254, "spoke_width": 0.254}


def draw(scene):
    """The planes drawn for the scene's ground, as plan entries; the scene gets their zones."""
    if scene.get("version") != 2:
        return []
    layers = scene["stack"]["copper"]
    zones = scene.setdefault("copper", {}).setdefault("zones", [])
    planes = scene["stack"].setdefault("planes", [])
    pads = {}
    for p in scene.get("pads", []):
        pads[p.get("net")] = pads.get(p.get("net"), 0) + 1
    grounds = [n["name"] for n in scene.get("nets", []) if n.get("role") == "ground" and pads.get(n["name"], 0) >= 3]
    if not grounds:
        return []
    g = max(grounds, key=lambda n: pads[n])
    if any(z.get("net") == g for z in zones) or any(q.get("net") == g for q in planes):
        return []
    pts = [v for o in scene.get("outline", []) for v in (o.get("line") or o.get("arc") or [])]
    if not pts:
        return []
    xs, ys = pts[0::2], pts[1::2]
    box = [[min(xs) - 1, min(ys) - 1], [max(xs) + 1, min(ys) - 1], [max(xs) + 1, max(ys) + 1], [min(xs) - 1, max(ys) + 1]]
    taken = {q.get("layer") for q in planes} | {z.get("layer") for z in zones if z.get("net")}
    inner = [l for l in layers[1:-1] if l not in taken]
    if inner:
        on = [inner[0]] + [l for l in (layers[0], layers[-1]) if not any(z.get("layer") == l and z.get("net") and not z.get("priority") for z in zones)]
    else:
        smd = [p for p in scene.get("pads", []) if not p.get("tht")]
        back = sum(1 for p in smd if p.get("side") == "B")
        on = [layers[0] if len(smd) - back < back else layers[-1]]
    out = []
    for l in on:
        zones.append(dict(POUR, net=g, layer=l, outline=box))
        if l in layers[1:-1]:
            planes.append({"net": g, "layer": l})
            out.append({"net": g, "layer": l})
        else:
            out.append(dict(POUR, net=g, layer=l, pour=True))
    return out


def given(plan, planes):
    """The plan with the planes the harness drew, for the check and the judge."""
    plan["planes"] = planes + [q for q in plan.get("planes", []) if (q.get("net"), q.get("layer")) not in {(x["net"], x["layer"]) for x in planes}]
    return plan
