//! What stands in a net's way: its track as laid against the straight way between its pads, and the
//! copper of other nets that lies on that straight way.
//!
//! The straight way is the shortest tree over the net's pad centres. Along each of its legs, on the
//! layer of the pads it joins, every other net's track, via and pad the leg passes through is named with
//! how much of the leg it covers. Copper that a rule between the two nets' classes holds the net further
//! off than their own clearances do is as much wider as the rule asks more, and is named with the rule.
//! A net with a pour is left out (its pour is its way), and so is one with no track. Going round a thing that covers `c` mm of the leg costs a track about `(sqrt 2 - 1)(c + w +
//! 2 clearance)` more than the straight leg (out and back at 45 degrees past its near and far edge); a
//! net longer than its straight way by more than that sum over what stands in it has a detour its
//! blockers do not account for, and gets a line.

use crate::geom::hypot;
use crate::route::job::Piece;
use crate::route::Router;
use std::collections::HashMap;

pub struct Blocker {
    /// "track", "via" or "pad"
    pub what: &'static str,
    pub net: String,
    /// the pad's name (REF.NUM) where it is one
    pub pad: Option<String>,
    /// where the leg first meets it, and how much of the leg it covers, mm
    pub at: (f64, f64),
    pub mm: f64,
    /// where a rule between the two nets' classes asks more between them than their own clearances:
    /// the rule's two classes by name, and what it asks, mm
    pub rule: Option<(String, String, f64)>,
}

pub struct Row {
    pub net: String,
    /// its track as laid and as the board came, and the straight way, mm
    pub mm: f64,
    pub straight: f64,
    /// the straight way as track runs it, each leg of the shortest tree over the pads along the board
    /// and at 45 degrees, mm: between two pads no track is shorter; among three or more a track can
    /// be, by a branch off another track or by joining the pads in another order (the tree is the
    /// shortest in straight lines, and another can be shorter at 45 degrees)
    pub run: f64,
    /// what going round the blockers accounts for, mm
    pub round: f64,
    pub way: Vec<Blocker>,
}

impl Row {
    pub fn over(&self) -> f64 {
        self.mm - self.straight
    }
    /// longer than its straight way by more than going round what stands in it accounts for
    pub fn detours(&self) -> bool {
        !self.way.is_empty() && self.over() > self.round
    }
    pub fn line(&self) -> String {
        let way: Vec<String> = self
            .way
            .iter()
            .map(|b| {
                let it = match (&b.pad, b.what) {
                    (Some(p), _) => format!("pad {} ({}) at {:.1},{:.1}", p, if b.net.is_empty() { "no net" } else { &b.net }, b.at.0, b.at.1),
                    (None, what) => format!("a {} of {} at {:.1},{:.1}", what, b.net, b.at.0, b.at.1),
                };
                match &b.rule {
                    Some((x, y, mm)) => format!("{}, kept {:.2} mm off by the rule between the classes {} and {}", it, mm, x, y),
                    None => it,
                }
            })
            .collect();
        format!("astar: in the way: {}: {:.1} mm laid for {:.1} mm straight between its pads; on the straight way: {}", self.net, self.mm, self.straight, way.join("; "))
    }
}

enum Thing {
    Seg { a: (f64, f64), b: (f64, f64), half: f64, layer: u8, via: bool },
    Pad(usize),
}

pub fn rows(r: &Router) -> Vec<Row> {
    let sc = &r.sc;
    let nl = sc.layers.len();
    let back = (nl - 1) as u8;
    let poured: Vec<bool> = (0..sc.nets.len()).map(|n| sc.nets[n].plane.is_some() || sc.copper.zones.iter().any(|z| z.net as usize == n)).collect();
    // every net's copper, the board's and the run's: (net, thing), and its length
    let mut things: Vec<(u16, Thing)> = Vec::new();
    let mut laid = vec![0.0f64; sc.nets.len()];
    let seg = |net: u16, a: (f64, f64), b: (f64, f64), w: f64, layer: u8| (net, Thing::Seg { a, b, half: w / 2.0, layer, via: false });
    for t in sc.copper.tracks.iter().filter(|t| !t.drawn) {
        for p in &t.path {
            match p {
                crate::scene::PathPiece::Line(a) => {
                    laid[t.net as usize] += hypot(a[2] - a[0], a[3] - a[1]);
                    things.push(seg(t.net, (a[0], a[1]), (a[2], a[3]), t.width, t.layer as u8));
                }
                crate::scene::PathPiece::Arc(a) => {
                    for w in crate::geom::arc_points((a[0], a[1]), (a[2], a[3]), (a[4], a[5]), 0.005).windows(2) {
                        laid[t.net as usize] += hypot(w[1].0 - w[0].0, w[1].1 - w[0].1);
                        things.push(seg(t.net, w[0], w[1], t.width, t.layer as u8));
                    }
                }
            }
        }
    }
    for v in &sc.copper.vias {
        things.push((v.net, Thing::Seg { a: (v.x, v.y), b: (v.x, v.y), half: v.size / 2.0, layer: 0, via: true }));
    }
    // (a tie between two pads of one part is in the board's copper above: `passes::ties` lays it there)
    for (net, t) in r.jobs.iter().flat_map(|j| j.tracks.iter().map(move |t| (j.net, t))) {
        for p in t.pieces() {
            let pts = match p {
                Piece::Line(a, b) => vec![a, b],
                Piece::Arc(s, m, e) => crate::geom::arc_points(s, m, e, 0.005),
            };
            for w in pts.windows(2) {
                laid[net as usize] += hypot(w[1].0 - w[0].0, w[1].1 - w[0].1);
                things.push(seg(net, w[0], w[1], t.width, t.layer));
            }
        }
    }
    for j in &r.jobs {
        for &(x, y) in &j.vias {
            let at = (r.f.wx(x as usize), r.f.wy(y as usize));
            things.push((j.net, Thing::Seg { a: at, b: at, half: r.kind(j.net).size / 2.0, layer: 0, via: true }));
        }
    }
    for (pi, p) in sc.pads.iter().enumerate() {
        things.push((p.net, Thing::Pad(pi)));
    }
    // buckets a millimetre square (a thing in each it may reach: its copper, and as far beyond as a rule
    // between classes can hold a net off it)
    let key = |x: f64, y: f64| ((x.floor() as i32), (y.floor() as i32));
    let mut grid: HashMap<(i32, i32), Vec<usize>> = HashMap::new();
    for (i, (net, t)) in things.iter().enumerate() {
        let (x0, y0, x1, y1) = match t {
            Thing::Seg { a, b, half, .. } => (a.0.min(b.0) - half, a.1.min(b.1) - half, a.0.max(b.0) + half, a.1.max(b.1) + half),
            Thing::Pad(pi) => sc.pads[*pi].shape.bbox(),
        };
        let more = r.most_asked(*net);
        let ((kx0, ky0), (kx1, ky1)) = (key(x0 - more, y0 - more), key(x1 + more, y1 + more));
        for kx in kx0..=kx1 {
            for ky in ky0..=ky1 {
                grid.entry((kx, ky)).or_default().push(i);
            }
        }
    }
    // (`wider`: how much further than the two nets' own clearances a rule holds the leg's net off the thing)
    let on = |t: &Thing, x: f64, y: f64, front: bool, rear: bool, wider: f64| -> bool {
        match t {
            Thing::Seg { a, b, half, layer, via } => {
                if !*via && !((front && *layer == 0) || (rear && *layer == back)) {
                    return false;
                }
                let (dx, dy) = (b.0 - a.0, b.1 - a.1);
                let l = dx * dx + dy * dy;
                let u = if l == 0.0 { 0.0 } else { (((x - a.0) * dx + (y - a.1) * dy) / l).clamp(0.0, 1.0) };
                hypot(x - a.0 - u * dx, y - a.1 - u * dy) <= *half + wider
            }
            Thing::Pad(pi) => {
                let p = &sc.pads[*pi];
                (p.tht || (front && !p.back) || (rear && p.back)) && p.shape.dist(x, y) <= wider
            }
        }
    };
    const STEP: f64 = 0.05;
    let mut out = Vec::new();
    for (ni, n) in sc.nets.iter().enumerate().skip(1) {
        if poured[ni] || n.pads.len() < 2 || laid[ni] <= 0.0 {
            continue;
        }
        let wider = |of: u16| (r.asked(ni as u16, of) - r.net_clr(ni as u16).max(r.net_clr(of))).max(0.0);
        // the shortest tree over the pad centres
        let k = n.pads.len();
        let at = |i: usize| (sc.pads[n.pads[i]].x, sc.pads[n.pads[i]].y);
        let (mut inn, mut d, mut par) = (vec![false; k], vec![f64::MAX; k], vec![usize::MAX; k]);
        d[0] = 0.0;
        let mut legs: Vec<(usize, usize)> = Vec::new();
        for _ in 0..k {
            let i = (0..k).filter(|&i| !inn[i]).min_by(|&a, &b| d[a].partial_cmp(&d[b]).unwrap()).unwrap();
            inn[i] = true;
            if par[i] != usize::MAX {
                legs.push((par[i], i));
            }
            for j in (0..k).filter(|&j| !inn[j]) {
                let w = hypot(at(i).0 - at(j).0, at(i).1 - at(j).1);
                if w < d[j] {
                    d[j] = w;
                    par[j] = i;
                }
            }
        }
        let straight: f64 = legs.iter().map(|&(a, b)| hypot(at(a).0 - at(b).0, at(a).1 - at(b).1)).sum();
        let run: f64 = legs.iter().map(|&(a, b)| crate::geom::run(at(a).0 - at(b).0, at(a).1 - at(b).1)).sum();
        let mut way: Vec<(usize, (f64, f64), f64)> = Vec::new();
        for &(a, b) in &legs {
            let (pa, pb) = (&sc.pads[n.pads[a]], &sc.pads[n.pads[b]]);
            let (front, rear) = (pa.tht || pb.tht || !pa.back || !pb.back, pa.tht || pb.tht || pa.back || pb.back);
            let (p, q) = (at(a), at(b));
            let len = hypot(q.0 - p.0, q.1 - p.1);
            let steps = (len / STEP).ceil().max(1.0) as usize;
            for s in 0..=steps {
                let (x, y) = (p.0 + (q.0 - p.0) * s as f64 / steps as f64, p.1 + (q.1 - p.1) * s as f64 / steps as f64);
                let Some(cell) = grid.get(&key(x, y)) else { continue };
                for &ti in cell {
                    if things[ti].0 as usize == ni || !on(&things[ti].1, x, y, front, rear, wider(things[ti].0)) {
                        continue;
                    }
                    match way.iter_mut().find(|w| w.0 == ti) {
                        Some(w) => w.2 += len / steps as f64,
                        None => way.push((ti, (x, y), len / steps as f64)),
                    }
                }
            }
        }
        // one entry a net's track or a pad or a via: the pieces of one net's track met in one stretch are one thing
        let mut seen: Vec<Blocker> = Vec::new();
        for (ti, pt, mm) in way {
            let (net, t) = &things[ti];
            let name = sc.nets[*net as usize].name.clone();
            let (what, pad) = match t {
                Thing::Seg { via: true, .. } => ("via", None),
                Thing::Seg { .. } => ("track", None),
                Thing::Pad(pi) => ("pad", Some(format!("{}.{}", sc.pads[*pi].ref_, sc.pads[*pi].num))),
            };
            match seen.iter_mut().find(|b| b.what == what && b.net == name && b.pad == pad && (what != "via" || hypot(b.at.0 - pt.0, b.at.1 - pt.1) < 1.0)) {
                Some(b) if what == "track" => b.mm += mm,
                Some(b) => b.mm = b.mm.max(mm),
                None => {
                    let rule = (wider(*net) > 0.0).then(|| crate::route::pairs::holds(sc, n.netclass, sc.nets[*net as usize].netclass)).flatten().map(|p| (sc.classes[p.a].name.clone(), sc.classes[p.b].name.clone(), p.clearance));
                    seen.push(Blocker { what, net: name, pad, at: pt, mm, rule })
                }
            }
        }
        let round: f64 = seen.iter().map(|b| (std::f64::consts::SQRT_2 - 1.0) * (b.mm + n.width + 2.0 * r.net_clr(ni as u16))).sum();
        out.push(Row { net: n.name.clone(), mm: laid[ni], straight, run, round, way: seen });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::rows;
    use crate::route::{route, Cfg};
    use crate::scene::{PathPiece, Scene};

    /// A net's length in its row is its copper counted once: the board's own, where the ties are
    /// (`passes::ties`), and what the run laid.
    #[test]
    fn a_tie_is_counted_once_in_its_nets_length() {
        for name in ["tie_row.json", "tie_rules.json"] {
            let text = std::fs::read_to_string(format!("{}/tests/scenes/{}", env!("CARGO_MANIFEST_DIR"), name)).unwrap();
            let r = route(Scene::from_json(&crate::json::parse(&text).unwrap()).unwrap(), &Cfg { radius_mm: 0.0, ..Cfg::default() }).unwrap().router;
            assert!(!r.ties.is_empty());
            let mut tied = 0;
            for row in rows(&r) {
                let net = r.sc.nets.iter().position(|n| n.name == row.net).unwrap() as u16;
                let came: f64 = r.sc.copper.tracks.iter().filter(|t| t.net == net && !t.drawn).flat_map(|t| t.path.iter()).map(|p| match p {
                    PathPiece::Line(a) => (a[2] - a[0]).hypot(a[3] - a[1]),
                    PathPiece::Arc(a) => crate::geom::arc_points((a[0], a[1]), (a[2], a[3]), (a[4], a[5]), 0.005).windows(2).map(|w| (w[1].0 - w[0].0).hypot(w[1].1 - w[0].1)).sum(),
                }).sum();
                let laid: f64 = r.jobs.iter().filter(|j| j.net == net).flat_map(|j| j.tracks.iter()).map(|t| t.length()).sum();
                assert!((row.mm - came - laid).abs() < 0.02, "{} in {}: {} mm in its row, {} mm on the board", row.net, name, row.mm, came + laid);
                tied += usize::from(r.ties.iter().any(|t| t.0 == net));
            }
            assert!(tied > 0, "{}: no row of a net with a tie", name);
        }
    }

    /// Copper that a rule between classes holds a net further off than their clearances do stands in
    /// the net's way from as far off as the rule asks more, and its line names the rule. A QUIET net's
    /// straight way passes 0.25 mm from the pad of a LOUD net. With no rule nothing stands in its way.
    /// With 0.5 mm between the two classes, 0.3 mm more than the board's 0.2 mm, the pad does, for as
    /// much of the leg as lies within 0.3 mm of it.
    #[test]
    fn a_pad_that_a_rule_holds_a_net_off_stands_in_its_way_as_far_off_as_the_rule_asks_more() {
        let routed = |pairs: &str| {
            let pad = |r: &str, net: &str, x: f64, y: f64, w: f64, h: f64| {
                format!(
                    r#"{{"ref": "{r}", "num": "1", "net": "{net}", "at": [{x}, {y}], "tht": false, "side": "F", "shape": {{"poly": [[{}, {}], [{}, {}], [{}, {}], [{}, {}]]}}}}"#,
                    x - w / 2.0,
                    y - h / 2.0,
                    x + w / 2.0,
                    y - h / 2.0,
                    x + w / 2.0,
                    y + h / 2.0,
                    x - w / 2.0,
                    y + h / 2.0
                )
            };
            let text = format!(
                r#"{{"version": 2, "stack": {{"copper": ["F.Cu", "B.Cu"]}},
 "rules": {{"track": 0.2, "clearance": 0.2, "via": 0.6, "drill": 0.3, "edge": 0.3, "hole_clearance": 0.25}},
 "classes": [{{"name": "QUIET"}}, {{"name": "LOUD"}}], "class_pairs": [{}],
 "outline": [{{"line": [0, 0, 20, 0]}}, {{"line": [20, 0, 20, 10]}}, {{"line": [20, 10, 0, 10]}}, {{"line": [0, 10, 0, 0]}}],
 "nets": [{{"name": "Q", "class": "QUIET"}}, {{"name": "L", "class": "LOUD"}}],
 "pads": [{}, {}, {}]}}"#,
                pairs,
                pad("Q1", "Q", 2.0, 5.1, 1.0, 0.3),
                pad("Q2", "Q", 18.0, 5.1, 1.0, 0.3),
                pad("L1", "L", 10.0, 4.65, 1.0, 0.4)
            );
            route(Scene::from_json(&crate::json::parse(&text).unwrap()).unwrap(), &Cfg::default()).unwrap().router
        };
        let r = routed("");
        let q = rows(&r).into_iter().find(|w| w.net == "Q").expect("a row for Q");
        assert!(q.way.is_empty(), "{}", q.line());
        let r = routed(r#"{"a": "QUIET", "b": "LOUD", "clearance": 0.5}"#);
        let q = rows(&r).into_iter().find(|w| w.net == "Q").expect("a row for Q");
        assert_eq!(q.way.len(), 1, "{}", q.line());
        let b = &q.way[0];
        assert!(b.what == "pad" && b.net == "L" && b.pad.as_deref() == Some("L1.1"), "{}", q.line());
        assert_eq!(b.rule, Some(("QUIET".to_string(), "LOUD".to_string(), 0.5)));
        // (the pad is 1.0 mm long: 0.25 mm off it the leg is within 0.3 mm of it for 0.17 mm past each end)
        assert!((b.mm - 1.33).abs() < 0.11, "{} mm", b.mm);
        assert!(q.line().contains("kept 0.50 mm off by the rule between the classes QUIET and LOUD"), "{}", q.line());
    }
}
