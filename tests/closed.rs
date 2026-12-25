//! Areas that keep out the nets of one class only: a scene's `keepouts` with `class` and `lets`
//! (docs/scene.md), and what a board's `disallow` rule by a part's courtyard is read as (docs/parity.md).
//! Each scene is routed, and astar's own check, which reads whom an area keeps out for itself
//! (`check::rules`), is the judge beside a measure of the copper.
//!
//! The scenes' board is 20 x 10 mm, two layers, track 0.2, clearance 0.2, and LOUD is a class.

use astar::check::plan::Plan;
use astar::check::{check, scene_planes, Report};
use astar::geom::{arc_points, Shape};
use astar::json::J;
use astar::scene::PathPiece;
use astar::{route, Cfg, Scene};
use std::path::PathBuf;
use std::process::Command;

/// A pad: its reference (REF for pad 1 of a part), its net, its middle, its width and height.
type Pad<'a> = (&'a str, &'a str, f64, f64, f64, f64);

/// (to the tolerance everything is measured to)
const TOL: f64 = astar::geom::SLACK + 1e-9;

/// An area over x0..x1 and y0..y1 on a layer that forbids tracks and vias, with what more is said of it.
fn area(name: &str, layer: &str, x: (f64, f64), y: (f64, f64), more: &str) -> String {
    format!(r#"{{"name": "{}", "layers": ["{}"], "poly": [[{}, {}], [{}, {}], [{}, {}], [{}, {}]], "forbid": ["tracks", "vias"]{}}}"#, name, layer, x.0, y.0, x.1, y.0, x.1, y.1, x.0, y.1, more)
}

fn square(x: (f64, f64), y: (f64, f64)) -> Shape {
    Shape::Poly { pts: vec![(x.0, y.0), (x.1, y.0), (x.1, y.1), (x.0, y.1)], r: 0.0 }
}

/// The board: its nets with their classes, its pads (those named in `back` on the back), its areas.
fn board(nets: &[(&str, &str)], pads: &[Pad], back: &[&str], areas: &[String]) -> String {
    let nets_j: Vec<String> = nets.iter().map(|(n, c)| format!(r#"{{"name": "{}", "class": "{}"}}"#, n, c)).collect();
    let pads_j: Vec<String> = pads
        .iter()
        .map(|p| {
            let (x, y, w, h) = (p.2, p.3, p.4 / 2.0, p.5 / 2.0);
            let side = if back.contains(&p.0) { "B" } else { "F" };
            format!(
                r#"{{"ref": "{}", "num": "1", "net": "{}", "at": [{}, {}], "tht": false, "side": "{}", "shape": {{"poly": [[{}, {}], [{}, {}], [{}, {}], [{}, {}]]}}}}"#,
                p.0,
                p.1,
                x,
                y,
                side,
                x - w,
                y - h,
                x + w,
                y - h,
                x + w,
                y + h,
                x - w,
                y + h
            )
        })
        .collect();
    format!(
        r#"{{"version": 2, "stack": {{"copper": ["F.Cu", "B.Cu"]}},
           "rules": {{"track": 0.2, "clearance": 0.2, "via": 0.6, "drill": 0.3, "edge": 0.3, "hole_clearance": 0.25}},
           "classes": [{{"name": "LOUD"}}],
           "outline": [{{"line": [0, 0, 20, 0]}}, {{"line": [20, 0, 20, 10]}}, {{"line": [20, 10, 0, 10]}}, {{"line": [0, 10, 0, 0]}}],
           "nets": [{}], "pads": [{}], "keepouts": [{}]}}"#,
        nets_j.join(", "),
        pads_j.join(", "),
        areas.join(", ")
    )
}

/// The scene routed: its plan, as the route writes it, and the nets left open.
fn plan_of(text: &str) -> (J, Vec<String>) {
    let r = route(Scene::parse(text).expect("the scene reads"), &Cfg::default()).expect("the route runs");
    let open = r.open_nets().iter().map(|o| o.0.to_string()).collect();
    (astar::json::parse(&r.plan()).unwrap(), open)
}

/// What astar's check says of a plan on a scene.
fn judged(text: &str, plan: &J) -> Report {
    let sc = Scene::parse(text).expect("the scene reads");
    let planes = scene_planes(&astar::json::parse(text).unwrap(), &sc);
    check(&sc, &Plan::from_json(plan).expect("the plan reads"), &planes)
}

fn said(r: &Report) -> String {
    r.findings.iter().map(|f| f.to_string()).collect::<Vec<_>>().join("\n")
}

/// Every straight piece of a net's tracks on a layer, an arc as its chords, each with half the
/// track's width.
fn pieces(plan: &J, net: &str, layer: &str) -> Vec<((f64, f64), (f64, f64), f64)> {
    let mut out = Vec::new();
    let Some(n) = plan.get("nets").arr().iter().find(|n| n.get("name").s() == Some(net)) else { return out };
    for t in n.get("tracks").arr().iter().filter(|t| t.get("layer").s() == Some(layer)) {
        let half = t.get("width").f().unwrap() / 2.0;
        for s in t.get("path").arr() {
            let pts = if !s.get("line").arr().is_empty() {
                let v = s.get("line").nums();
                vec![(v[0], v[1]), (v[2], v[3])]
            } else {
                let v = s.get("arc").nums();
                arc_points((v[0], v[1]), (v[2], v[3]), (v[4], v[5]), 0.0005)
            };
            for w in pts.windows(2) {
                out.push((w[0], w[1], half));
            }
        }
    }
    out
}

/// The least air between a net's tracks on a layer and a shape: below 0 where copper lies in it.
fn air(plan: &J, net: &str, layer: &str, shape: &Shape) -> f64 {
    pieces(plan, net, layer).iter().map(|&(a, b, half)| shape.dist_seg(a, b) - half).fold(f64::MAX, f64::min)
}

/// The vias of a net: where, and how wide.
fn vias(plan: &J, net: &str) -> Vec<(f64, f64, f64)> {
    plan.get("nets").arr().iter().find(|n| n.get("name").s() == Some(net)).map_or(Vec::new(), |n| n.get("vias").arr().iter().map(|v| (v.get("at").nums()[0], v.get("at").nums()[1], v.get("size").f().unwrap())).collect())
}

/// The least air between a net's vias and a shape.
fn via_air(plan: &J, net: &str, shape: &Shape) -> f64 {
    vias(plan, net).iter().map(|&(x, y, size)| shape.dist(x, y) - size / 2.0).fold(f64::MAX, f64::min)
}

/// Does the net run as one straight line along y on the front, from pad to pad?
fn straight(plan: &J, net: &str, y: f64) -> bool {
    let got = pieces(plan, net, "F.Cu");
    !got.is_empty() && got.iter().all(|&(a, b, _)| (a.1 - y).abs() < 1e-6 && (b.1 - y).abs() < 1e-6) && vias(plan, net).is_empty()
}

fn open_note(p: &J) -> String {
    let notes: Vec<&J> = p.get("notes").arr().iter().filter(|n| n.get("kind").s() == Some("open")).collect();
    assert_eq!(notes.len(), 1);
    notes[0].get("detail").s().unwrap().to_string()
}

/// Three nets run side by side across the board, and an area on the front lies across the straight way
/// of all three: it keeps out the nets of LOUD, but for M. L (LOUD) goes round it; D (of no class) and
/// M (LOUD, let through) run straight through it. With no area all three run straight, and with the
/// same area for every net none does: whom it keeps out is what moved the copper.
#[test]
fn the_nets_of_the_class_go_round_an_area_and_every_other_net_runs_through() {
    let pads = [("L1", "L", 2.0, 4.0, 1.0, 0.6), ("L2", "L", 18.0, 4.0, 1.0, 0.6), ("D1", "D", 2.0, 5.0, 1.0, 0.6), ("D2", "D", 18.0, 5.0, 1.0, 0.6), ("M1", "M", 2.0, 6.0, 1.0, 0.6), ("M2", "M", 18.0, 6.0, 1.0, 0.6)];
    let nets = [("L", "LOUD"), ("D", "Default"), ("M", "LOUD")];
    let (x, y) = ((8.0, 12.0), (2.0, 8.0));
    let closed = board(&nets, &pads, &[], &[area("under (U1)", "F.Cu", x, y, r#", "class": "LOUD", "lets": ["M"]"#)]);
    let (plan, open) = plan_of(&closed);
    assert!(open.is_empty(), "open: {:?}", open);
    let rep = judged(&closed, &plan);
    assert!(rep.clean(), "{}", said(&rep));
    assert!(straight(&plan, "D", 5.0), "the net of no class: {:?}", pieces(&plan, "D", "F.Cu"));
    assert!(straight(&plan, "M", 6.0), "the net let through: {:?}", pieces(&plan, "M", "F.Cu"));
    let (track, via) = (air(&plan, "L", "F.Cu", &square(x, y)), via_air(&plan, "L", &square(x, y)));
    assert!(track > -TOL && via > -TOL, "the LOUD net's copper stands {:.4} (tracks) and {:.4} (vias) from the area", track, via);
    assert!(!straight(&plan, "L", 4.0));
    // no area: all three straight, and that plan on the board with the area has L in it and no other
    let (bare, open) = plan_of(&board(&nets, &pads, &[], &[]));
    assert!(open.is_empty() && straight(&bare, "L", 4.0) && straight(&bare, "D", 5.0) && straight(&bare, "M", 6.0));
    let rep = judged(&closed, &bare);
    assert!(!rep.findings.is_empty() && rep.findings.iter().all(|f| f.kind == "keepout" && f.net == "L" && f.to_string().contains("the keep-out \"under (U1)\"")), "{}", said(&rep));
    // the area with no class and nobody let through is every net's: none runs straight
    let all = board(&nets, &pads, &[], &[area("under (U1)", "F.Cu", x, y, "")]);
    let (plan, open) = plan_of(&all);
    assert!(open.is_empty(), "open: {:?}", open);
    assert!(judged(&all, &plan).clean());
    assert!(!straight(&plan, "L", 4.0) && !straight(&plan, "D", 5.0) && !straight(&plan, "M", 6.0));
}

/// A via has copper on every layer: one of a net of the class stands outside an area whichever side
/// the area is on. L goes from a pad on the front, which lies over an area on the back, to a pad on
/// the back beside the area: its via stands clear of the area, where with no area it stands in it.
#[test]
fn a_via_of_the_class_stands_outside_an_area_on_the_other_side() {
    let pads = [("L1", "L", 10.0, 5.0, 1.0, 0.6), ("L2", "L", 14.0, 5.0, 1.0, 0.6), ("D1", "D", 10.0, 3.0, 1.0, 0.6), ("D2", "D", 14.0, 3.0, 1.0, 0.6)];
    let nets = [("L", "LOUD"), ("D", "Default")];
    let (x, y) = ((7.0, 12.9), (1.0, 9.0));
    let closed = board(&nets, &pads, &["L2", "D2"], &[area("under (U1)", "B.Cu", x, y, r#", "class": "LOUD""#)]);
    let (plan, open) = plan_of(&closed);
    assert!(open.is_empty(), "open: {:?}", open);
    let rep = judged(&closed, &plan);
    assert!(rep.clean(), "{}", said(&rep));
    let sq = square(x, y);
    assert!(!vias(&plan, "L").is_empty() && via_air(&plan, "L", &sq) > -TOL && air(&plan, "L", "B.Cu", &sq) > -TOL, "vias {:?}", vias(&plan, "L"));
    // the net of no class may stand in it, and the judge has nothing to say of it wherever it stands
    assert!(!vias(&plan, "D").is_empty());
    // with no area L's via stands where the area was, and the judge says so of that plan
    let (bare, open) = plan_of(&board(&nets, &pads, &["L2", "D2"], &[]));
    assert!(open.is_empty());
    assert!(via_air(&bare, "L", &sq) < -TOL, "with no area the via stands at {:?}", vias(&bare, "L"));
    let rep = judged(&closed, &bare);
    assert!(rep.findings.iter().any(|f| f.kind == "keepout" && f.net == "L" && f.to_string().contains("via")), "{}", said(&rep));
    assert!(rep.findings.iter().all(|f| f.kind == "keepout" && f.net == "L"), "{}", said(&rep));
}

/// A pad of a net of the class that stands in an area cannot be joined there: the net is left open and
/// said, with the area by its name. The pad of a net of no class and the pad of a net let through, in
/// the same area, are joined.
#[test]
fn a_pad_of_the_class_in_an_area_is_left_open_and_the_area_is_named() {
    let pads = [("L1", "L", 2.0, 3.5, 1.0, 0.6), ("L2", "L", 10.0, 3.5, 1.0, 0.6), ("D1", "D", 2.0, 5.0, 1.0, 0.6), ("D2", "D", 10.0, 5.0, 1.0, 0.6), ("M1", "M", 2.0, 6.5, 1.0, 0.6), ("M2", "M", 10.0, 6.5, 1.0, 0.6)];
    let nets = [("L", "LOUD"), ("D", "Default"), ("M", "LOUD")];
    let closed = board(&nets, &pads, &[], &[area("under (U1)", "F.Cu", (8.0, 12.0), (2.0, 8.0), r#", "class": "LOUD", "lets": ["M"]"#)]);
    let (plan, open) = plan_of(&closed);
    assert_eq!(open, ["L"]);
    let why = open_note(&plan);
    assert!(why.contains("the board itself leaves no way to L2.1") && why.contains("L2.1 is shut in by the keep-out \"under (U1)\""), "{}", why);
    assert!(straight(&plan, "D", 5.0) && straight(&plan, "M", 6.5));
    // (the open net is the judge's one finding: no copper lies where it may not)
    let rep = judged(&closed, &plan);
    assert!(rep.findings.iter().all(|f| f.kind != "keepout"), "{}", said(&rep));
}

/// What shuts a pad in is named by what is in its net's way. D (of no class) has a pad inside an area
/// that keeps LOUD out, with keep-outs for every net round it and under it: it is left open, and what
/// walls it in is said (a keep-out), not the area by its name, which is nothing to D.
#[test]
fn an_area_is_not_named_as_what_shuts_in_a_pad_of_a_net_it_lets_be() {
    let pads = [("D1", "D", 2.0, 5.0, 1.0, 0.6), ("D2", "D", 10.0, 5.0, 1.0, 0.6), ("L1", "L", 2.0, 8.5, 1.0, 0.6), ("L2", "L", 6.0, 8.5, 1.0, 0.6)];
    let nets = [("D", "Default"), ("L", "LOUD")];
    let walls = [
        area("under (U1)", "F.Cu", (8.0, 12.0), (2.0, 8.0), r#", "class": "LOUD""#),
        area("wall", "F.Cu", (8.6, 8.9), (3.9, 6.1), ""),
        area("wall", "F.Cu", (11.1, 11.4), (3.9, 6.1), ""),
        area("wall", "F.Cu", (8.6, 11.4), (3.9, 4.2), ""),
        area("wall", "F.Cu", (8.6, 11.4), (5.8, 6.1), ""),
        area("floor", "B.Cu", (8.0, 12.0), (2.0, 8.0), ""),
    ];
    let (plan, open) = plan_of(&board(&nets, &pads, &[], &walls));
    assert_eq!(open, ["D"]);
    let why = open_note(&plan);
    assert!(why.contains("D2.1 is shut in by a keep-out") && !why.contains("under (U1)"), "{}", why);
}

/// Three areas in a row across the way of four nets of the class. The first two reach from edge to
/// edge of the board: the first lets M and P through, the second N and P. The third, which a track can
/// pass round, lets nobody through. P runs on the front through the two that let it and round the
/// third; each other net stays out of every area that keeps it out, tracks and vias. (P is let through
/// by areas that do not let the same nets through: it reads the one area that keeps it out alone,
/// `route::pairs`.)
#[test]
fn areas_that_let_different_nets_through_each_keep_out_the_rest() {
    let rows = [("P", 4.2), ("M", 5.0), ("N", 5.8), ("L", 3.4)];
    let mut pads: Vec<Pad> = Vec::new();
    let names = [("P1", "P2"), ("M1", "M2"), ("N1", "N2"), ("L1", "L2")];
    for (k, (net, y)) in rows.iter().enumerate() {
        pads.push((names[k].0, net, 1.5, *y, 1.0, 0.4));
        pads.push((names[k].1, net, 18.5, *y, 1.0, 0.4));
    }
    let nets = [("P", "LOUD"), ("M", "LOUD"), ("N", "LOUD"), ("L", "LOUD")];
    let (y, whole) = ((2.6, 6.6), (0.0, 10.0));
    let (xa, xb, xc) = ((4.0, 6.0), (9.0, 11.0), (14.0, 16.0));
    let areas = [
        area("first", "F.Cu", xa, whole, r#", "class": "LOUD", "lets": ["M", "P"]"#),
        area("second", "F.Cu", xb, whole, r#", "class": "LOUD", "lets": ["N", "P"]"#),
        area("third", "F.Cu", xc, y, r#", "class": "LOUD""#),
    ];
    let text = board(&nets, &pads, &[], &areas);
    let (plan, open) = plan_of(&text);
    assert!(open.is_empty(), "open: {:?}", open);
    let rep = judged(&text, &plan);
    assert!(rep.clean(), "{}", said(&rep));
    let (a, b, c) = (square(xa, whole), square(xb, whole), square(xc, y));
    let stands = |net: &str, sq: &Shape| air(&plan, net, "F.Cu", sq).min(via_air(&plan, net, sq));
    // whom each keeps out stays out
    for (net, out) in [("P", vec![&c]), ("M", vec![&b, &c]), ("N", vec![&a, &c]), ("L", vec![&a, &b, &c])] {
        for sq in out {
            assert!(stands(net, sq) > -TOL, "{} stands {:.4} from an area that keeps it out", net, stands(net, sq));
        }
    }
    // P passes the two that let it through on the front, with no via; the others go under what keeps
    // them out
    assert!(stands("P", &a) < -TOL && stands("P", &b) < -TOL && vias(&plan, "P").is_empty(), "P: vias {:?}, {:?}", vias(&plan, "P"), pieces(&plan, "P", "F.Cu"));
    assert!(!vias(&plan, "M").is_empty() && !vias(&plan, "N").is_empty() && !vias(&plan, "L").is_empty());
}

/// A scene's `class` and `lets` are read of an area that forbids tracks, and a class or a net there is
/// not is said.
#[test]
fn what_a_scene_says_of_an_area_is_read_or_refused() {
    let pads = [("L1", "L", 2.0, 4.0, 1.0, 0.6), ("L2", "L", 18.0, 4.0, 1.0, 0.6)];
    let nets = [("L", "LOUD")];
    let with = |more: &str, forbid: &str| board(&nets, &pads, &[], &[area("a", "F.Cu", (8.0, 12.0), (2.0, 8.0), more).replace(r#""forbid": ["tracks", "vias"]"#, forbid)]);
    let sc = Scene::parse(&with(r#", "class": "LOUD", "lets": ["L", "L"]"#, r#""forbid": ["tracks", "vias"]"#)).expect("reads");
    let l = sc.nets.iter().position(|n| n.name == "L").unwrap() as u16;
    assert_eq!((sc.keepouts[0].class.map(|c| sc.classes[c].name.as_str()), &sc.keepouts[0].lets), (Some("LOUD"), &vec![l]));
    let sc = Scene::parse(&with("", r#""forbid": ["tracks", "vias"]"#)).expect("reads");
    assert_eq!((sc.keepouts[0].class, sc.keepouts[0].lets.len()), (None, 0));
    for (more, forbid, says) in [
        (r#", "class": "LOUD""#, r#""forbid": ["vias"]"#, "class and lets are read of an area that forbids tracks"),
        (r#", "lets": ["L"]"#, r#""forbid": ["zones"]"#, "class and lets are read of an area that forbids tracks"),
        (r#", "class": "NONE""#, r#""forbid": ["tracks"]"#, "NONE"),
        (r#", "lets": ["X"]"#, r#""forbid": ["tracks"]"#, "X"),
    ] {
        let err = Scene::parse(&with(more, forbid)).err().map_or(String::new(), |e| e.to_string());
        assert!(err.contains(says), "{} {}: {}", more, forbid, err);
    }
}

/// The pair's board of tests/scenes/pair.json (30 x 12 mm, a connector's two pads at the left and a
/// chip's two at the right, DP above DM at both, the pair 0.2 mm wide and 0.2 apart), with a class for
/// each of its two nets and areas.
fn pair_board(class: (&str, &str), areas: &[String]) -> String {
    let pad = |r: &str, num: &str, net: &str, x: f64, y: f64| {
        format!(
            r#"{{"ref": "{}", "num": "{}", "net": "{}", "at": [{}, {}], "fp": [{}, 6], "size": [1.0, 0.4], "tht": false, "side": "F", "shape": {{"poly": [[{}, {}], [{}, {}], [{}, {}], [{}, {}]]}}}}"#,
            r,
            num,
            net,
            x,
            y,
            x,
            x - 0.5,
            y - 0.2,
            x + 0.5,
            y - 0.2,
            x + 0.5,
            y + 0.2,
            x - 0.5,
            y + 0.2
        )
    };
    format!(
        r#"{{"version": 2, "stack": {{"copper": ["F.Cu", "B.Cu"]}},
           "rules": {{"track": 0.2, "clearance": 0.15, "via": 0.6, "drill": 0.3, "edge": 0.3, "hole_clearance": 0.25, "hole_to_hole": 0.25}},
           "classes": [{{"name": "LOUD"}}],
           "outline": [{{"line": [0, 0, 30, 0]}}, {{"line": [30, 0, 30, 12]}}, {{"line": [30, 12, 0, 12]}}, {{"line": [0, 12, 0, 0]}}],
           "nets": [{{"name": "DP", "class": "{}"}}, {{"name": "DM", "class": "{}"}}],
           "pads": [{}, {}, {}, {}],
           "pairs": [{{"name": "USB", "p": "DP", "n": "DM", "width": 0.2, "gap": 0.2}}],
           "keepouts": [{}]}}"#,
        class.0,
        class.1,
        pad("J1", "1", "DP", 4.0, 5.6),
        pad("J1", "2", "DM", 4.0, 6.4),
        pad("U1", "1", "DP", 26.0, 5.6),
        pad("U1", "2", "DM", 26.0, 6.4),
        areas.join(", ")
    )
}

/// What the plan says of its pair.
fn pair_said(plan: &J) -> String {
    plan.get("notes").arr().iter().find(|n| n.get("kind").s() == Some("pair")).map(|n| n.get("detail").s().unwrap().to_string()).unwrap_or_default()
}

/// A differential pair and an area on the front across its straight run. With no area the two tracks
/// run through where it will be, side by side. With the area closed to the class of both, or of the
/// one or of the other alone, no track or via of a net it keeps out lies in it, whichever net the
/// pair's line is sought for, and the judge finds nothing; the plan laid with no area, judged with the
/// area, has each net the area keeps out named and no other.
#[test]
fn the_two_tracks_of_a_pair_keep_out_of_an_area_that_keeps_their_nets_out() {
    let (x, y) = ((13.0, 17.0), (4.0, 8.0));
    let sq = square(x, y);
    let (bare, open) = plan_of(&pair_board(("LOUD", "LOUD"), &[]));
    assert!(open.is_empty() && pair_said(&bare).starts_with("laid as a pair on F.Cu"), "{:?} {}", open, pair_said(&bare));
    assert!(air(&bare, "DP", "F.Cu", &sq) < -TOL && air(&bare, "DM", "F.Cu", &sq) < -TOL);
    for (class, kept) in [(("LOUD", "LOUD"), &["DP", "DM"][..]), (("LOUD", "Default"), &["DP"][..]), (("Default", "LOUD"), &["DM"][..])] {
        let closed = pair_board(class, &[area("off", "F.Cu", x, y, r#", "class": "LOUD""#)]);
        let (plan, open) = plan_of(&closed);
        assert!(open.is_empty(), "{:?}: open {:?}", class, open);
        for net in kept {
            let (track, via) = (air(&plan, net, "F.Cu", &sq), via_air(&plan, net, &sq));
            assert!(track > -TOL && via > -TOL, "{:?}: {} stands {:.4} (tracks) and {:.4} (vias) from the area; the pair: {}", class, net, track, via, pair_said(&plan));
        }
        let rep = judged(&closed, &plan);
        assert!(rep.clean(), "{:?}: {}", class, said(&rep));
        let rep = judged(&closed, &bare);
        assert!(rep.findings.iter().all(|f| f.kind == "keepout" && kept.contains(&f.net.as_str())), "{:?}: {}", class, said(&rep));
        assert!(kept.iter().all(|net| rep.findings.iter().any(|f| f.net == *net)), "{:?}: {}", class, said(&rep));
    }
    // with both of the class the two go round the area as a pair still
    let (plan, _) = plan_of(&pair_board(("LOUD", "LOUD"), &[area("off", "F.Cu", x, y, r#", "class": "LOUD""#)]));
    assert!(pair_said(&plan).starts_with("laid as a pair on F.Cu"), "{}", pair_said(&plan));
}

// ---- a board: the rule of the .kicad_dru, the route, the check, a move ----

fn astar(args: &[&str]) -> (Option<i32>, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_astar")).args(args).output().unwrap();
    (out.status.code(), format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr)))
}

fn scene(board: &str) -> Scene {
    astar::io::read(board).unwrap().to_scene().unwrap()
}

/// A part on the front: one 0.6 mm square pad at `pad` from its middle, on its net, and where `yard`
/// is given a courtyard that far each way from its middle.
fn part(r: &str, at: (f64, f64), pad: (f64, f64), net: &str, yard: Option<(f64, f64)>, n: usize) -> String {
    let id = |n: usize| format!("00000000-0000-4000-8000-{:012}", n);
    let yard = yard.map_or(String::new(), |(w, h)| {
        format!("\t\t(fp_rect\n\t\t\t(start {} {})\n\t\t\t(end {} {})\n\t\t\t(stroke\n\t\t\t\t(width 0.05)\n\t\t\t\t(type solid)\n\t\t\t)\n\t\t\t(fill no)\n\t\t\t(layer \"F.CrtYd\")\n\t\t\t(uuid \"{}\")\n\t\t)\n", -w, -h, w, h, id(n + 3))
    });
    format!(
        "\t(footprint \"t:part\"\n\t\t(layer \"F.Cu\")\n\t\t(uuid \"{}\")\n\t\t(at {} {})\n\t\t(property \"Reference\" \"{}\"\n\t\t\t(at 0 -1 0)\n\t\t\t(layer \"F.SilkS\")\n\t\t\t(uuid \"{}\")\n\t\t)\n{}\t\t(pad \"1\" smd rect\n\t\t\t(at {} {})\n\t\t\t(size 0.6 0.6)\n\t\t\t(layers \"F.Cu\")\n\t\t\t(net \"{}\")\n\t\t\t(uuid \"{}\")\n\t\t)\n\t)\n",
        id(n),
        at.0,
        at.1,
        r,
        id(n + 1),
        yard,
        pad.0,
        pad.1,
        net,
        id(n + 2)
    )
}

/// The board of the tests below, in a folder of the test's own: 20 x 12 mm, two layers. U1 stands at
/// x 10 and `u1_y` with a courtyard 3 mm wide and 4 mm high and its one pad low in it; three nets cross
/// the board 0.8 mm apart, through the courtyard where U1 stands at y 6: d (of no class) at y 4.6, x
/// (LOUD) at y 5.4, m (LOUD) at y 6.2. Bare, or with each of the three drawn as one straight track.
fn crossed(name: &str, u1_y: f64, drawn: bool) -> (PathBuf, String) {
    let dir = std::env::temp_dir().join(format!("astar-closed-{}-{}", name, std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let id = |n: usize| format!("00000000-0000-4000-8000-{:012}", n);
    let mut text = String::from(
        "(kicad_pcb\n\t(version 20260206)\n\t(generator \"pcbnew\")\n\t(generator_version \"10.0\")\n\t(general\n\t\t(thickness 1.6)\n\t\t(legacy_teardrops no)\n\t)\n\t(paper \"A4\")\n\t(layers\n\t\t(0 \"F.Cu\" signal)\n\t\t(2 \"B.Cu\" signal)\n\t\t(25 \"Edge.Cuts\" user)\n\t\t(31 \"F.CrtYd\" user \"F.Courtyard\")\n\t)\n",
    );
    text += &part("U1", (10.0, u1_y), (0.0, 1.5), "u", Some((1.5, 2.0)), 10);
    for (k, (r, x, y, net)) in [("D1", 2.0, 4.6, "d"), ("D2", 18.0, 4.6, "d"), ("X1", 2.0, 5.4, "x"), ("X2", 18.0, 5.4, "x"), ("M1", 2.0, 6.2, "m"), ("M2", 18.0, 6.2, "m")].iter().enumerate() {
        text += &part(r, (*x, *y), (0.0, 0.0), net, None, 100 + 10 * k);
    }
    if drawn {
        for (k, (net, y)) in [("d", 4.6), ("x", 5.4), ("m", 6.2)].iter().enumerate() {
            text += &format!("\t(segment\n\t\t(start 2 {})\n\t\t(end 18 {})\n\t\t(width 0.2)\n\t\t(layer \"F.Cu\")\n\t\t(net \"{}\")\n\t\t(uuid \"{}\")\n\t)\n", y, y, net, id(2000 + k));
        }
    }
    let c = [(0.0, 0.0), (20.0, 0.0), (20.0, 12.0), (0.0, 12.0)];
    for k in 0..4 {
        text += &format!("\t(gr_line\n\t\t(start {} {})\n\t\t(end {} {})\n\t\t(stroke\n\t\t\t(width 0.1)\n\t\t\t(type default)\n\t\t)\n\t\t(layer \"Edge.Cuts\")\n\t\t(uuid \"{}\")\n\t)\n", c[k].0, c[k].1, c[(k + 1) % 4].0, c[(k + 1) % 4].1, id(900 + k));
    }
    text += ")\n";
    let board = dir.join(if drawn { "drawn.kicad_pcb" } else { "bare.kicad_pcb" });
    std::fs::write(&board, text).unwrap();
    (dir, board.to_str().unwrap().to_string())
}

const PRO: &str = r#"{"net_settings": {"classes": [{"name": "Default", "clearance": 0.2, "track_width": 0.2, "priority": 2147483647}, {"name": "LOUD", "clearance": 0.2, "track_width": 0.2, "priority": 0}], "netclass_assignments": {"x": ["LOUD"], "m": ["LOUD"]}}}"#;
const RULE: &str = "(version 1)\n(rule \"under\"\n\t(condition \"A.NetClass == 'LOUD' && A.existsOnLayer('F.Cu') && A.intersectsFrontCourtyard('U1') && A.NetName != 'm'\")\n\t(constraint disallow track via))\n";

/// The rule with U9 named beside U1, in one bracket.
fn rule2() -> String {
    let both = RULE.replace("A.intersectsFrontCourtyard('U1')", "(A.intersectsFrontCourtyard('U1') || A.intersectsFrontCourtyard('U9'))");
    assert_ne!(both, RULE);
    both
}

/// The project and, where `ruled`, the rule beside a board of the folder.
fn beside(dir: &std::path::Path, stem: &str, ruled: bool) {
    std::fs::write(dir.join(format!("{}.kicad_pro", stem)), PRO).unwrap();
    if ruled {
        std::fs::write(dir.join(format!("{}.kicad_dru", stem)), RULE).unwrap();
    }
}

/// Text put into a board file before its end.
fn add(board: &str, more: &str) {
    let text = std::fs::read_to_string(board).unwrap();
    let at = text.trim_end().rfind(')').unwrap();
    std::fs::write(board, format!("{}{}{}", &text[..at], more, &text[at..])).unwrap();
}

/// A straight track 0.2 mm wide, as a board file writes it.
fn seg(a: (f64, f64), b: (f64, f64), layer: &str, net: &str, n: usize, locked: bool) -> String {
    format!(
        "\t(segment\n\t\t(start {} {})\n\t\t(end {} {})\n\t\t(width 0.2)\n{}\t\t(layer \"{}\")\n\t\t(net \"{}\")\n\t\t(uuid \"00000000-0000-4000-8000-{:012}\")\n\t)\n",
        a.0,
        a.1,
        b.0,
        b.1,
        if locked { "\t\t(locked yes)\n" } else { "" },
        layer,
        net,
        n
    )
}

/// An arc 0.2 mm wide on the front through three points, as a board file writes it.
fn bend(a: (f64, f64), mid: (f64, f64), b: (f64, f64), net: &str, n: usize) -> String {
    format!(
        "\t(arc\n\t\t(start {} {})\n\t\t(mid {} {})\n\t\t(end {} {})\n\t\t(width 0.2)\n\t\t(layer \"F.Cu\")\n\t\t(net \"{}\")\n\t\t(uuid \"00000000-0000-4000-8000-{:012}\")\n\t)\n",
        a.0, a.1, mid.0, mid.1, b.0, b.1, net, n
    )
}

/// A via through the board, 0.6 mm on a 0.3 mm hole, as a board file writes it.
fn through(at: (f64, f64), net: &str, n: usize) -> String {
    format!("\t(via\n\t\t(at {} {})\n\t\t(size 0.6)\n\t\t(drill 0.3)\n\t\t(layers \"F.Cu\" \"B.Cu\")\n\t\t(net \"{}\")\n\t\t(uuid \"00000000-0000-4000-8000-{:012}\")\n\t)\n", at.0, at.1, net, n)
}

/// The least air between a net's copper on the front (tracks, and vias on any layer) and a box.
fn stands(sc: &Scene, net: &str, x: (f64, f64), y: (f64, f64)) -> f64 {
    let k = sc.nets.iter().position(|n| n.name == net).unwrap() as u16;
    let sq = square(x, y);
    let mut least = f64::MAX;
    for t in sc.copper.tracks.iter().filter(|t| t.net == k && t.layer == 0) {
        for p in &t.path {
            let pts = match p {
                PathPiece::Line(v) => vec![(v[0], v[1]), (v[2], v[3])],
                PathPiece::Arc(v) => arc_points((v[0], v[1]), (v[2], v[3]), (v[4], v[5]), 0.0005),
            };
            for w in pts.windows(2) {
                least = least.min(sq.dist_seg(w[0], w[1]) - t.width / 2.0);
            }
        }
    }
    for v in sc.copper.vias.iter().filter(|v| v.net == k) {
        least = least.min(sq.dist(v.x, v.y) - v.size / 2.0);
    }
    least
}

/// A rule of the board's .kicad_dru that closes a part's courtyard to the tracks and vias of a class,
/// but for a net, is read as an area: the part's courtyard on its side, by the rule's name and the
/// part's. The route keeps it and the check judges it: x (LOUD) goes round U1's courtyard, d (of no
/// class) and m (LOUD, let in) run through it, and the board routed with no rule, judged with the rule,
/// has x's track in the area and nothing else. A part the rule names that is not on the board: the
/// rule keeps nothing out there, and that is said NOT HELD TO, with exit 5.
#[test]
fn a_rule_that_closes_a_courtyard_to_a_class_is_read_kept_and_judged() {
    let (dir, bare) = crossed("rule", 6.0, false);
    let file = |n: &str| dir.join(n).to_str().unwrap().to_string();
    let (x, y) = ((8.5, 11.5), (4.0, 8.0));
    // no rule: no area, and all three run straight through the courtyard
    beside(&dir, "bare", false);
    assert!(scene(&bare).keepouts.is_empty());
    let (code, said) = astar(&["route", &bare, "-o", &file("plain.kicad_pcb"), "--plan", &file("plain.json")]);
    assert_eq!(code, Some(0), "{}", said);
    let sc = scene(&file("plain.kicad_pcb"));
    assert!(stands(&sc, "x", x, y) < -TOL && stands(&sc, "d", x, y) < -TOL && stands(&sc, "m", x, y) < -TOL);
    // the rule: one area, as the rule says it
    beside(&dir, "bare", true);
    let sc = scene(&bare);
    assert_eq!(sc.keepouts.len(), 1);
    let k = &sc.keepouts[0];
    let mut corners = k.poly.clone();
    corners.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let at = |p: (f64, f64), q: (f64, f64)| (p.0 - q.0).abs() < 0.03 && (p.1 - q.1).abs() < 0.03;
    assert!(corners.len() == 4 && at(corners[0], (8.5, 4.0)) && at(corners[1], (8.5, 8.0)) && at(corners[2], (11.5, 4.0)) && at(corners[3], (11.5, 8.0)), "{:?}", corners);
    let m = sc.nets.iter().position(|n| n.name == "m").unwrap() as u16;
    assert_eq!((k.name.as_str(), k.layers.as_slice(), k.class.map(|c| sc.classes[c].name.as_str()), k.lets.as_slice(), k.net), ("under (U1)", &[0usize][..], Some("LOUD"), &[m][..], 0));
    assert!(k.forbid.tracks && k.forbid.vias && !k.forbid.zones && !k.forbid.pads && !k.forbid.footprints);
    // the route keeps it and says nothing is unheld
    let (code, said) = astar(&["route", &bare, "-o", &file("ruled.kicad_pcb"), "--plan", &file("ruled.json"), "--scene", &file("scene.json")]);
    assert_eq!(code, Some(0), "{}", said);
    assert!(!said.contains("NOT HELD TO") && !said.contains("the custom rule"), "{}", said);
    // the rule with U9 beside U1, a part the board does not have: U1's area and the routed board as
    // before, and the run says what the rule does not keep, by the rule's name and the part's, and ends 5
    std::fs::write(dir.join("bare.kicad_dru"), rule2()).unwrap();
    let rd = astar::io::read(&bare).unwrap();
    let unkept = "the custom rule \"under\" names a part that is not on the board or draws no courtyard on its own side: U9. The rule keeps nothing out there, in KiCad's DRC as here (a part's reference is matched with regard to case)";
    assert_eq!((rd.doubts.as_slice(), rd.to_scene().unwrap().keepouts.len()), (&[unkept.to_string()][..], 1));
    assert!(!rd.notes.iter().any(|n| n.contains("the custom rule")), "{:?}", rd.notes);
    let (code, said) = astar(&["route", &bare, "-o", &file("two.kicad_pcb")]);
    assert_eq!(code, Some(5), "{}", said);
    assert_eq!(said.lines().filter(|l| l.contains("NOT HELD TO")).collect::<Vec<_>>(), [format!("astar: NOT HELD TO: {}.", unkept)], "{}", said);
    assert!(std::fs::read(file("two.kicad_pcb")).unwrap() == std::fs::read(file("ruled.kicad_pcb")).unwrap(), "the board is the one routed with U1 alone named");
    beside(&dir, "bare", true);
    let sc = scene(&file("ruled.kicad_pcb"));
    assert!(stands(&sc, "x", x, y) > -TOL, "x stands {:.4} from the courtyard", stands(&sc, "x", x, y));
    assert!(stands(&sc, "d", x, y) < -TOL && stands(&sc, "m", x, y) < -TOL);
    let (code, said) = astar(&["check", &file("scene.json"), &file("ruled.json")]);
    assert_eq!(code, Some(0), "{}", said);
    // the plan routed with no rule, judged on the board with the rule: x's track lies in the area, and
    // nothing else is said
    let (code, said) = astar(&["check", &file("scene.json"), &file("plain.json")]);
    assert_eq!(code, Some(1), "{}", said);
    let found: Vec<&str> = said.lines().filter(|l| l.starts_with("keepout ")).collect();
    assert!(!found.is_empty() && found.iter().all(|l| l.contains("the keep-out \"under (U1)\"") && l.starts_with("keepout x ")), "{}", said);
    assert!(!said.contains("clearance") && !said.contains("open"), "{}", said);
    std::fs::remove_dir_all(&dir).ok();
}

/// What a rule names that the board does not have, and a part with a courtyard on each side. A net let
/// in that is no net of the board is left out of the area's list and said in a note; a name is matched
/// without regard to case. A rule on a class the project does not have, or on a layer the board does
/// not have, or with a name KiCad reads as a pattern, is not read, and is said as any rule that is not
/// read and may ask more than is kept. A part that draws a courtyard on the back as well gives one
/// area, the courtyard on its own side.
#[test]
fn what_a_rule_names_that_the_board_has_not_is_left_out_or_said() {
    let (dir, bare) = crossed("names", 6.0, false);
    beside(&dir, "bare", false);
    let rule = |cond: &str| std::fs::write(dir.join("bare.kicad_dru"), format!("(version 1)\n(rule \"under\"\n\t(condition \"{}\")\n\t(constraint disallow track via))\n", cond)).unwrap();
    // a net let in that the board does not have: left out, and said in a note. A name is a net's
    // whatever its case, as KiCad compares names, and a net named twice is let in once
    rule("A.NetClass == 'LOUD' && A.existsOnLayer('F.Cu') && A.intersectsFrontCourtyard('U1') && A.NetName != 'M' && A.NetName != 'nosuch' && A.NetName != 'm'");
    let rd = astar::io::read(&bare).unwrap();
    assert!(rd.doubts.is_empty(), "{:?}", rd.doubts);
    assert!(rd.notes.iter().any(|n| n == "the custom rule \"under\" lets in a net that the board does not have: nosuch"), "{:?}", rd.notes);
    let sc = rd.to_scene().unwrap();
    let m = sc.nets.iter().position(|n| n.name == "m").unwrap() as u16;
    assert_eq!(sc.keepouts.len(), 1);
    assert_eq!(sc.keepouts[0].lets, vec![m]);
    let lets: Vec<&str> = rd.scene.get("keepouts").arr()[0].get("lets").arr().iter().filter_map(|n| n.s()).collect();
    assert_eq!(lets, vec!["m"], "once in the scene as it is written, too");
    rule("A.NetClass == 'LOUD' && A.existsOnLayer('F.Cu') && A.intersectsFrontCourtyard('U1') && A.NetName != 'm'");
    let rd = astar::io::read(&bare).unwrap();
    assert!(!rd.notes.iter().any(|n| n.contains("lets in")), "{:?}", rd.notes);
    // a class the project does not have, a layer the board does not have, and what KiCad reads as a
    // pattern (a net let in, a layer): not read, and said
    for cond in [
        "A.NetClass == 'NOSUCH' && A.existsOnLayer('F.Cu') && A.intersectsFrontCourtyard('U1')",
        "A.NetClass == 'LOUD' && A.existsOnLayer('In1.Cu') && A.intersectsFrontCourtyard('U1')",
        "A.NetClass == 'LOUD' && A.existsOnLayer('F.Cu') && A.intersectsFrontCourtyard('U1') && A.NetName != 'm*'",
        "A.NetClass == 'LOUD' && A.existsOnLayer('F.Cu') && A.intersectsFrontCourtyard('U1') && A.NetName != '?'",
        "A.NetClass == 'LOUD' && A.existsOnLayer('*.Cu') && A.intersectsFrontCourtyard('U1')",
    ] {
        rule(cond);
        let rd = astar::io::read(&bare).unwrap();
        assert!(rd.doubts.iter().any(|d| d.contains("under") && d.contains("disallow")), "{}: {:?}", cond, rd.doubts);
        assert!(rd.to_scene().unwrap().keepouts.is_empty(), "{}", cond);
    }
    // U1 with a second courtyard, on the back, 5 mm each way: the area is the one on its own side
    let text = std::fs::read_to_string(&bare).unwrap();
    let at = text.find("\t\t(fp_rect\n").unwrap();
    let end = at + text[at..].find("\n\t\t)\n").unwrap() + 5;
    let back = text[at..end].replace("F.CrtYd", "B.CrtYd").replace("(start -1.5 -2)", "(start -5 -5)").replace("(end 1.5 2)", "(end 5 5)").replace("000000000013", "000000000019");
    assert!(back.contains("B.CrtYd") && back.contains("(start -5 -5)") && back.contains("(end 5 5)") && back.contains("000000000019"), "{}", back);
    let text = format!("{}{}{}", &text[..end], back, &text[end..]).replace("\t\t(31 \"F.CrtYd\" user \"F.Courtyard\")\n", "\t\t(29 \"B.CrtYd\" user \"B.Courtyard\")\n\t\t(31 \"F.CrtYd\" user \"F.Courtyard\")\n");
    std::fs::write(&bare, text).unwrap();
    std::fs::write(dir.join("bare.kicad_dru"), RULE).unwrap();
    let rd = astar::io::read(&bare).unwrap();
    assert!(rd.yards.iter().any(|y| y.0 == "U1" && y.1) && rd.yards.iter().any(|y| y.0 == "U1" && !y.1), "U1 draws a courtyard on each side: {:?}", rd.yards.iter().map(|y| (&y.0, y.1, y.2.len())).collect::<Vec<_>>());
    let sc = rd.to_scene().unwrap();
    assert_eq!(sc.keepouts.len(), 1);
    let (lo, hi) = sc.keepouts[0].poly.iter().fold(((f64::MAX, f64::MAX), (f64::MIN, f64::MIN)), |(lo, hi), p| ((lo.0.min(p.0), lo.1.min(p.1)), (hi.0.max(p.0), hi.1.max(p.1))));
    assert!((lo.0 - 8.5).abs() < 0.03 && (hi.0 - 11.5).abs() < 0.03 && (lo.1 - 4.0).abs() < 0.03 && (hi.1 - 8.0).abs() < 0.03, "{:?} {:?}", lo, hi);
    std::fs::remove_dir_all(&dir).ok();
}

/// An area follows its part. The three nets are drawn straight across the board and U1 stands below
/// them; it is moved 3.5 mm up, and its courtyard comes to lie across all three. x (LOUD) comes up and
/// is laid again outside the courtyard where it is now; d (of no class) and m (LOUD, let in) stay as
/// they were drawn. With no rule all three stay.
#[test]
fn an_area_follows_its_part_and_a_move_keeps_it() {
    let (x, y) = ((8.5, 11.5), (4.0, 8.0));
    for ruled in [true, false] {
        let (dir, drawn) = crossed(if ruled { "move" } else { "move-plain" }, 9.5, true);
        beside(&dir, "drawn", ruled);
        let sc = scene(&drawn);
        assert!(stands(&sc, "x", x, y) < -TOL && stands(&sc, "x", x, (7.5, 11.5)) > 1.0, "drawn across where the courtyard will be, clear of where it is");
        let moved = dir.join("moved.kicad_pcb").to_str().unwrap().to_string();
        let (code, said) = astar(&["move", &drawn, "-o", &moved, "--part", "U1", "--by", "0,-3.5"]);
        assert_eq!(code, Some(0), "{}", said);
        beside(&dir, "moved", ruled);
        let sc = scene(&moved);
        assert_eq!(sc.keepouts.len(), ruled as usize);
        if ruled {
            let (lo, hi) = sc.keepouts[0].poly.iter().fold(((f64::MAX, f64::MAX), (f64::MIN, f64::MIN)), |(lo, hi), p| ((lo.0.min(p.0), lo.1.min(p.1)), (hi.0.max(p.0), hi.1.max(p.1))));
            assert!((lo.0 - x.0).abs() < 0.03 && (hi.0 - x.1).abs() < 0.03 && (lo.1 - y.0).abs() < 0.03 && (hi.1 - y.1).abs() < 0.03, "{:?} {:?}", lo, hi);
            assert!(stands(&sc, "x", x, y) > -TOL, "x stands {:.4} from the courtyard where it is now", stands(&sc, "x", x, y));
        } else {
            assert!(stands(&sc, "x", x, y) < -TOL);
        }
        assert!(stands(&sc, "d", x, y) < -TOL && stands(&sc, "m", x, y) < -TOL);
        std::fs::remove_dir_all(&dir).ok();
    }
}

/// A move takes a route's flags, the nets named to give way among them (`--slow`, `--yield`; the
/// flags themselves are tests/slow.rs's). The board of `crossed`, drawn, with no rule: x is laid
/// again by `astar move --again x`, x and d named, and the move's plan says the names and the
/// factor as a route's does. A name no net of the board has is refused by a move as by a route.
#[test]
fn a_move_takes_the_nets_named_to_give_way() {
    let (dir, drawn) = crossed("slow-move", 9.5, true);
    beside(&dir, "drawn", false);
    let file = |n: &str| dir.join(n).to_str().unwrap().to_string();
    let notes = |plan: &str| -> Vec<String> {
        let p = astar::json::parse(&std::fs::read_to_string(plan).unwrap()).unwrap();
        p.get("notes").arr().iter().filter(|n| n.get("kind").s() == Some("gives way")).map(|n| n.get("detail").s().unwrap().to_string()).collect()
    };
    let (code, said) = astar(&["move", &drawn, "-o", &file("plain.kicad_pcb"), "--again", "x", "--plan", &file("plain.plan.json")]);
    assert_eq!(code, Some(0), "{}", said);
    assert!(notes(&file("plain.plan.json")).is_empty(), "none named: {}", said);
    let (code, said) = astar(&["move", &drawn, "-o", &file("again.kicad_pcb"), "--again", "x", "--slow", "x,d", "--yield", "8", "--plan", &file("again.plan.json")]);
    assert_eq!(code, Some(0), "{}", said);
    assert_eq!(notes(&file("again.plan.json")), ["named to give way, of the nets asked for: d, x; 2 in all. --yield is 8"], "{}", said);
    let (code, said) = astar(&["move", &drawn, "-o", &file("no.kicad_pcb"), "--again", "x", "--slow", "nope"]);
    assert_eq!(code, Some(2), "{}", said);
    assert!(said.contains("--slow nope: the board has no net of that name"), "{}", said);
    std::fs::remove_dir_all(&dir).ok();
}

/// The board of `crossed` with two parts on the back: U2 at (5, 9.5), its courtyard 1 mm each way on
/// the back, and U3 at (15, 9.5), which draws a courtyard on the front only.
fn with_back_parts(bare: &str) {
    let back = |text: String, yard_too: bool| {
        let t = text.replace("\"F.Cu\"", "\"B.Cu\"").replace("F.SilkS", "B.SilkS");
        if yard_too { t.replace("F.CrtYd", "B.CrtYd") } else { t }
    };
    add(bare, &(back(part("U2", (5.0, 9.5), (0.0, 0.0), "u2", Some((1.0, 1.0)), 300), true) + &back(part("U3", (15.0, 9.5), (0.0, 0.0), "u3", Some((1.0, 1.0)), 310), false)));
    let text = std::fs::read_to_string(bare).unwrap().replace("\t\t(31 \"F.CrtYd\" user \"F.Courtyard\")\n", "\t\t(29 \"B.CrtYd\" user \"B.Courtyard\")\n\t\t(31 \"F.CrtYd\" user \"F.Courtyard\")\n");
    std::fs::write(bare, text).unwrap();
}

/// A part on the back: its area is the courtyard it draws on the back, on the layer the rule names; a
/// part on the back that draws a courtyard on the front only has none on its own side, and is said.
/// A layer the rule names by the board's own name for it is that layer: the scene carries the layer's
/// canonical name, and the board is read.
#[test]
fn a_part_on_the_back_gives_the_courtyard_of_its_side_and_a_layer_goes_by_the_boards_name_for_it() {
    let (dir, bare) = crossed("back", 6.0, false);
    with_back_parts(&bare);
    beside(&dir, "bare", false);
    let rule = |layer: &str| std::fs::write(dir.join("bare.kicad_dru"), format!("(version 1)\n(rule \"below\"\n\t(condition \"A.NetClass == 'LOUD' && A.existsOnLayer('{}') && (A.intersectsFrontCourtyard('U2') || A.intersectsFrontCourtyard('U3'))\")\n\t(constraint disallow track via))\n", layer)).unwrap();
    let held = |what: &str| {
        let rd = astar::io::read(&bare).unwrap();
        assert_eq!(rd.doubts, ["the custom rule \"below\" names a part that is not on the board or draws no courtyard on its own side: U3. The rule keeps nothing out there, in KiCad's DRC as here (a part's reference is matched with regard to case)"], "{}", what);
        assert!(!rd.notes.iter().any(|n| n.contains("the custom rule")), "{}: {:?}", what, rd.notes);
        let sc = rd.to_scene().unwrap_or_else(|e| panic!("{}: {}", what, e));
        assert_eq!(sc.keepouts.len(), 1, "{}", what);
        let k = &sc.keepouts[0];
        assert_eq!((k.name.as_str(), k.layers.as_slice()), ("below (U2)", &[1usize][..]), "{}", what);
        let (lo, hi) = k.poly.iter().fold(((f64::MAX, f64::MAX), (f64::MIN, f64::MIN)), |(lo, hi), p| ((lo.0.min(p.0), lo.1.min(p.1)), (hi.0.max(p.0), hi.1.max(p.1))));
        assert!((lo.0 - 4.0).abs() < 0.03 && (hi.0 - 6.0).abs() < 0.03 && (lo.1 - 8.5).abs() < 0.03 && (hi.1 - 10.5).abs() < 0.03, "{}: {:?} {:?}", what, lo, hi);
    };
    rule("B.Cu");
    held("the layer by its canonical name");
    // the back layer given a name of the board's own, and the rule naming it so
    let text = std::fs::read_to_string(&bare).unwrap();
    assert!(text.contains("\t\t(2 \"B.Cu\" signal)\n"));
    std::fs::write(&bare, text.replace("\t\t(2 \"B.Cu\" signal)\n", "\t\t(2 \"B.Cu\" signal \"Bottom\")\n")).unwrap();
    rule("Bottom");
    held("the layer by the board's name for it");
    let (code, said) = astar(&["scene", &bare, "-o", dir.join("scene.json").to_str().unwrap()]);
    assert_eq!(code, Some(0), "{}", said);
    std::fs::remove_dir_all(&dir).ok();
}

/// Copper the board came with that lies in an area that keeps its net out stays where it is, and is
/// said: by a route, by a scoot that lays nothing and one that lifts, and by a move that may not lift
/// it. The run ends as one with a doubt does (5) and the board is written. What the line names,
/// `astar move --again`, lays the net again outside. Copper on the other side of the board from the
/// area is not in it.
#[test]
fn copper_the_board_came_with_that_lies_in_an_area_is_said_and_stays() {
    let (x, y) = ((8.5, 11.5), (4.0, 8.0));
    let head = "astar: IN AN AREA: 1 piece of copper the board came with lies in an area that keeps it out: of x, in \"under (U1)\"; the first, of x, at (";
    let tail = "), on F.Cu. It stays as it came, and KiCad's DRC will count it: astar move --again NET lays a net again outside the area, or says why it does not";
    let found = |said: &str| {
        let lines: Vec<&str> = said.lines().filter(|l| l.contains("IN AN AREA")).collect();
        assert!(lines.len() == 1 && lines[0].starts_with(head) && lines[0].ends_with(tail), "{}", said);
        let at: Vec<f64> = lines[0][head.len()..lines[0].len() - tail.len()].split(", ").map(|v| v.parse().unwrap()).collect();
        assert!(at.len() == 2 && at[0] > x.0 - 0.01 && at[0] < x.1 + 0.01 && (at[1] - 5.4).abs() < 1e-9, "the place is on x's track where it lies in the courtyard: {}", lines[0]);
    };
    // a route of the board with all three nets drawn through the courtyard: nothing is laid
    let (dir, drawn) = crossed("stood", 6.0, true);
    let file = |n: &str| dir.join(n).to_str().unwrap().to_string();
    beside(&dir, "drawn", false);
    let (code, said) = astar(&["route", &drawn, "-o", &file("plain.kicad_pcb")]);
    assert_eq!(code, Some(0), "{}", said);
    assert!(!said.contains("IN AN AREA"), "{}", said);
    beside(&dir, "drawn", true);
    let (code, said) = astar(&["route", &drawn, "-o", &file("ruled.kicad_pcb")]);
    assert_eq!(code, Some(5), "{}", said);
    found(&said);
    beside(&dir, "ruled", true);
    let sc = scene(&file("ruled.kicad_pcb"));
    assert!(stands(&sc, "x", x, y) < -TOL && stands(&sc, "d", x, y) < -TOL && stands(&sc, "m", x, y) < -TOL, "all three stay as drawn");
    // what the line names does it: x is laid again outside the courtyard, and nothing is left to say
    let (code, said) = astar(&["move", &file("ruled.kicad_pcb"), "-o", &file("again.kicad_pcb"), "--again", "x"]);
    assert_eq!(code, Some(0), "{}", said);
    assert!(!said.contains("IN AN AREA"), "{}", said);
    beside(&dir, "again", true);
    assert!(stands(&scene(&file("again.kicad_pcb")), "x", x, y) > -TOL, "x is laid again outside the courtyard");
    // with no net let in, and a via of m's in the courtyard beside its track: three pieces of two nets
    std::fs::write(dir.join("drawn.kicad_dru"), RULE.replace(" && A.NetName != 'm'", "")).unwrap();
    add(&drawn, &through((10.0, 7.0), "m", 3100));
    let (code, said) = astar(&["route", &drawn, "-o", &file("both.kicad_pcb")]);
    assert_eq!(code, Some(5), "{}", said);
    assert!(said.contains("astar: IN AN AREA: 3 pieces of copper the board came with lie in an area that keeps them out: of m, x, in \"under (U1)\"; the first, of x, at ("), "{}", said);
    // m's via alone, its track let in again: a via is a piece, said as one
    std::fs::write(dir.join("drawn.kicad_dru"), RULE.replace(" && A.NetName != 'm'", " && A.NetName != 'x'")).unwrap();
    let text = std::fs::read_to_string(&drawn).unwrap();
    let track = seg((2.0, 6.2), (18.0, 6.2), "F.Cu", "m", 2002, false);
    assert_eq!(text.matches(track.as_str()).count(), 1, "m's track as `crossed` draws it");
    std::fs::write(&drawn, text.replace(track.as_str(), &[seg((2.0, 6.2), (2.0, 9.0), "F.Cu", "m", 2002, false), seg((2.0, 9.0), (18.0, 9.0), "F.Cu", "m", 3101, false), seg((18.0, 9.0), (18.0, 6.2), "F.Cu", "m", 3102, false)].concat())).unwrap();
    let (code, said) = astar(&["route", &drawn, "-o", &file("via.kicad_pcb")]);
    assert_eq!(code, Some(5), "{}", said);
    assert!(said.contains("astar: IN AN AREA: 1 piece of copper the board came with lies in an area that keeps it out: of m, in \"under (U1)\"; the first, of m, at (10.00, 7.00), a via. It stays as it came, and KiCad's DRC will count it: astar move --again NET lays a net again outside the area, or says why it does not"), "{}", said);
    std::fs::remove_dir_all(&dir).ok();
    // x drawn on the back where it passes under the courtyard, the rule being of the front: not said
    let (dir, bare) = crossed("stood-back", 6.0, false);
    let file = |n: &str| dir.join(n).to_str().unwrap().to_string();
    add(&bare, &[seg((2.0, 5.4), (3.0, 5.4), "F.Cu", "x", 3000, false), through((3.0, 5.4), "x", 3001), seg((3.0, 5.4), (17.0, 5.4), "B.Cu", "x", 3002, false), through((17.0, 5.4), "x", 3003), seg((17.0, 5.4), (18.0, 5.4), "F.Cu", "x", 3004, false)].concat());
    beside(&dir, "bare", true);
    let (code, said) = astar(&["route", &bare, "-o", &file("ruled.kicad_pcb")]);
    assert_eq!(code, Some(0), "{}", said);
    assert!(!said.contains("IN AN AREA"), "{}", said);
    beside(&dir, "ruled", true);
    let sc = scene(&file("ruled.kicad_pcb"));
    let k = sc.nets.iter().position(|n| n.name == "x").unwrap() as u16;
    assert!(sc.copper.tracks.iter().any(|t| t.net == k && t.layer == 1) && sc.copper.vias.iter().filter(|v| v.net == k).count() == 2, "x is as it was drawn");
    std::fs::remove_dir_all(&dir).ok();
    // a scoot of U1 to where the three tracks run: no track is cut, the board is written, and x's is said
    let (dir, drawn) = crossed("stood-scoot", 9.5, true);
    let file = |n: &str| dir.join(n).to_str().unwrap().to_string();
    beside(&dir, "drawn", true);
    let (code, said) = astar(&["scoot", &drawn, "-o", &file("scooted.kicad_pcb"), "--part", "U1", "--by", "0,-3.5"]);
    assert_eq!(code, Some(5), "{}", said);
    found(&said);
    beside(&dir, "scooted", true);
    assert!(stands(&scene(&file("scooted.kicad_pcb")), "x", x, y) < -TOL);
    std::fs::remove_dir_all(&dir).ok();
    // a move of U1 to there with x's track locked: x stays, and is said; d and m stay as they may
    let (dir, drawn) = crossed("stood-move", 9.5, true);
    let file = |n: &str| dir.join(n).to_str().unwrap().to_string();
    let text = std::fs::read_to_string(&drawn).unwrap();
    let free = "\t\t(width 0.2)\n\t\t(layer \"F.Cu\")\n\t\t(net \"x\")\n";
    assert_eq!(text.matches(free).count(), 1);
    std::fs::write(&drawn, text.replace(free, "\t\t(width 0.2)\n\t\t(locked yes)\n\t\t(layer \"F.Cu\")\n\t\t(net \"x\")\n")).unwrap();
    beside(&dir, "drawn", true);
    let (code, said) = astar(&["move", &drawn, "-o", &file("moved.kicad_pcb"), "--part", "U1", "--by", "0,-3.5"]);
    assert_eq!(code, Some(5), "{}", said);
    found(&said);
    beside(&dir, "moved", true);
    let sc = scene(&file("moved.kicad_pcb"));
    assert!(stands(&sc, "x", x, y) < -TOL && stands(&sc, "d", x, y) < -TOL && stands(&sc, "m", x, y) < -TOL);
    // `astar free --move` of U1 the same way: the same line and the same end
    let (code, said) = astar(&["free", &drawn, "-o", &file("freed.kicad_pcb"), "--move", "U1", "--by", "0,-3.5"]);
    assert_eq!(code, Some(5), "{}", said);
    found(&said);
    beside(&dir, "freed", true);
    assert!(stands(&scene(&file("freed.kicad_pcb")), "x", x, y) < -TOL);
    std::fs::remove_dir_all(&dir).ok();
    // a scoot of U1 to where its pad would stand on m's track, m drawn round by there: U1 cannot move as
    // it is, so the copper round its pad is lifted and laid again. x's track lies in the courtyard
    // further from the pad than that lift reaches: it stays and is said, and the scoot says the part
    // moved, as it did
    let (dir, drawn) = crossed("stood-lifted", 9.5, true);
    let file = |n: &str| dir.join(n).to_str().unwrap().to_string();
    let text = std::fs::read_to_string(&drawn).unwrap();
    let track = seg((2.0, 6.2), (18.0, 6.2), "F.Cu", "m", 2002, false);
    assert_eq!(text.matches(track.as_str()).count(), 1, "m's track as `crossed` draws it");
    let round = [seg((2.0, 6.2), (4.0, 6.2), "F.Cu", "m", 2002, false), seg((4.0, 6.2), (4.0, 8.3), "F.Cu", "m", 3101, false), seg((4.0, 8.3), (16.0, 8.3), "F.Cu", "m", 3102, false), seg((16.0, 8.3), (16.0, 6.2), "F.Cu", "m", 3103, false), seg((16.0, 6.2), (18.0, 6.2), "F.Cu", "m", 3104, false)];
    std::fs::write(&drawn, text.replace(track.as_str(), &round.concat())).unwrap();
    beside(&dir, "drawn", true);
    let (code, said) = astar(&["scoot", &drawn, "-o", &file("lifted.kicad_pcb"), "--part", "U1", "--by", "0,-2.7"]);
    assert_eq!(code, Some(5), "{}", said);
    assert!(said.contains("it is moved all the same and the copper round its pads lifted and laid again"), "the scoot lifts: {}", said);
    assert!(said.contains("astar: scoot: U1 moved 0, -2.7 mm, with the copper round it laid again") && !said.contains("cannot be moved"), "{}", said);
    assert_eq!(said.lines().filter(|l| l.starts_with("astar: IN AN AREA: 1 piece of copper the board came with lies in an area that keeps it out: of x,")).count(), 1, "{}", said);
    beside(&dir, "lifted", true);
    assert!(stands(&scene(&file("lifted.kicad_pcb")), "x", x, (4.8, 8.8)) < -TOL, "x stays where it was drawn");
    std::fs::remove_dir_all(&dir).ok();
}

/// `astar free` says the copper of the board it writes that lies in an area, whichever way that board
/// came to be so, and of a board it does not write it says nothing. With nothing lifted the board is
/// written as it was routed, as it came or as it was moved, and is read for the line: no pad named
/// and none open, the run ends 5; a pad left open, named or not, the line stands beside the run's 1.
/// With no rule beside the board nothing is said, and the run ends 0.
#[test]
fn free_says_the_copper_in_an_area_of_the_board_it_writes_and_of_no_other() {
    let (x, y) = ((8.5, 11.5), (4.0, 8.0));
    let head = "astar: IN AN AREA: 1 piece of copper the board came with lies in an area that keeps it out: of x, in \"under (U1)\"; the first, of x, at (";
    let tail = "), on F.Cu. It stays as it came, and KiCad's DRC will count it: astar move --again NET lays a net again outside the area, or says why it does not";
    let found = |said: &str| {
        let lines: Vec<&str> = said.lines().filter(|l| l.contains("IN AN AREA")).collect();
        assert!(lines.len() == 1 && lines[0].starts_with(head) && lines[0].ends_with(tail), "{}", said);
    };
    // a routed board with x's track through the courtyard, no pad open and none named: nothing is lifted
    let (dir, drawn) = crossed("freed", 6.0, true);
    let file = |n: &str| dir.join(n).to_str().unwrap().to_string();
    let as_it_came = |n: &str| std::fs::read(&drawn).unwrap() == std::fs::read(file(n)).unwrap();
    beside(&dir, "drawn", false);
    let (code, said) = astar(&["free", &drawn, "-o", &file("plain.kicad_pcb")]);
    assert_eq!(code, Some(0), "{}", said);
    assert!(!said.contains("IN AN AREA") && said.contains("astar: free: 0 pad(s) were open, 0 are") && as_it_came("plain.kicad_pcb"), "{}", said);
    beside(&dir, "drawn", true);
    let (code, said) = astar(&["free", &drawn, "-o", &file("ruled.kicad_pcb")]);
    assert_eq!(code, Some(5), "{}", said);
    found(&said);
    assert!(said.contains("astar: free: the board as routed leaves 0 pad(s) open") && said.contains("astar: free: 0 pad(s) were open, 0 are") && as_it_came("ruled.kicad_pcb"), "{}", said);
    // a pad of x's in the courtyard, where no copper of x's may come to it: it stays open however much
    // is lifted, the board is written as it was routed, and the line stands beside the run's 1
    add(&drawn, &part("X3", (9.0, 7.2), (0.0, 0.0), "x", None, 300));
    let (code, said) = astar(&["free", &drawn, "-o", &file("open.kicad_pcb")]);
    assert_eq!(code, Some(1), "{}", said);
    found(&said);
    assert!(said.contains("astar: free: lifting joined no more than the board as routed: it is written as routed, nothing lifted") && said.contains("astar: free: 1 pad(s) were open, 1 are"), "{}", said);
    beside(&dir, "open", true);
    assert!(stands(&scene(&file("open.kicad_pcb")), "x", x, y) < -TOL, "x stays as it was drawn");
    // the pad named: the board is taken as it came, and is written so
    let (code, said) = astar(&["free", &drawn, "-o", &file("named.kicad_pcb"), "--pin", "X3.1"]);
    assert_eq!(code, Some(1), "{}", said);
    found(&said);
    assert!(said.contains("astar: free: lifting joined no more than the board as it came: it is written as it came, nothing lifted") && as_it_came("named.kicad_pcb"), "{}", said);
    std::fs::remove_dir_all(&dir).ok();
    // U1 with its pad on x, moved to where x's track runs through its courtyard: the pad lies in its own
    // part's courtyard and stays open, nothing is lifted, and the board is written as moved. The line is
    // of that board: before the move no copper of x's lay in the courtyard
    let (dir, drawn) = crossed("freed-moved", 9.5, true);
    let file = |n: &str| dir.join(n).to_str().unwrap().to_string();
    let text = std::fs::read_to_string(&drawn).unwrap();
    assert_eq!(text.matches("(net \"u\")").count(), 1, "U1's pad as `crossed` draws it");
    std::fs::write(&drawn, text.replace("(net \"u\")", "(net \"x\")")).unwrap();
    beside(&dir, "drawn", true);
    let (code, said) = astar(&["route", &drawn, "-o", &file("as-drawn.kicad_pcb")]);
    assert_eq!(code, Some(1), "{}", said);
    assert!(!said.contains("IN AN AREA"), "x's track is not in the courtyard where U1 stands: {}", said);
    let (code, said) = astar(&["free", &drawn, "-o", &file("moved.kicad_pcb"), "--move", "U1", "--by", "0,-3.5"]);
    assert_eq!(code, Some(1), "{}", said);
    found(&said);
    assert!(said.contains("astar: free: lifting joined no more than the board as moved: it is written as moved, nothing lifted"), "{}", said);
    beside(&dir, "moved", true);
    assert!(stands(&scene(&file("moved.kicad_pcb")), "x", x, y) < -TOL, "x stays as it was drawn");
    std::fs::remove_dir_all(&dir).ok();
    // X2 scooted into the courtyard, where no copper of x's may come to its pad: it cannot move as it is,
    // lifting joins no more, and the board is not written. Of a board that is not written nothing is
    // said of an area, though x's track lies in one on the board as moved
    let (dir, drawn) = crossed("freed-not", 6.0, true);
    let file = |n: &str| dir.join(n).to_str().unwrap().to_string();
    beside(&dir, "drawn", true);
    let (code, said) = astar(&["scoot", &drawn, "-o", &file("not.kicad_pcb"), "--part", "X2", "--by", "-9,1.8"]);
    assert_eq!(code, Some(1), "{}", said);
    assert!(said.contains("astar: free: lifting joined no more than the board as moved") && said.contains("astar: scoot: X2 cannot be moved -9, 1.8 mm") && !std::path::Path::new(&file("not.kicad_pcb")).exists(), "{}", said);
    assert!(!said.contains("IN AN AREA"), "{}", said);
    std::fs::remove_dir_all(&dir).ok();
}

/// A part that draws its courtyard as two outlines is one area in the line, by the one name the two
/// have: a track through both is one piece in an area.
#[test]
fn a_courtyard_drawn_as_two_outlines_is_one_area_in_the_line() {
    let (dir, drawn) = crossed("two-outlines", 6.0, true);
    let file = |n: &str| dir.join(n).to_str().unwrap().to_string();
    // (a second outline 0.5 mm to the right of the first, as high: all three tracks run through both)
    let text = std::fs::read_to_string(&drawn).unwrap();
    let first = "\t\t\t(layer \"F.CrtYd\")\n\t\t\t(uuid \"00000000-0000-4000-8000-000000000013\")\n\t\t)\n";
    assert_eq!(text.matches(first).count(), 1, "U1's courtyard as `part` draws it");
    let second = "\t\t(fp_rect\n\t\t\t(start 2 -2)\n\t\t\t(end 3 2)\n\t\t\t(stroke\n\t\t\t\t(width 0.05)\n\t\t\t\t(type solid)\n\t\t\t)\n\t\t\t(fill no)\n\t\t\t(layer \"F.CrtYd\")\n\t\t\t(uuid \"00000000-0000-4000-8000-000000000014\")\n\t\t)\n";
    std::fs::write(&drawn, text.replace(first, &format!("{}{}", first, second))).unwrap();
    beside(&dir, "drawn", true);
    let sc = scene(&drawn);
    assert_eq!(sc.keepouts.iter().filter(|k| k.name == "under (U1)").count(), 2, "the two outlines are two keep-outs of one name");
    let (code, said) = astar(&["route", &drawn, "-o", &file("ruled.kicad_pcb")]);
    assert_eq!(code, Some(5), "{}", said);
    let lines: Vec<&str> = said.lines().filter(|l| l.contains("IN AN AREA")).collect();
    assert!(lines.len() == 1, "{}", said);
    assert!(lines[0].starts_with("astar: IN AN AREA: 1 piece of copper the board came with lies in an area that keeps it out: of x, in \"under (U1)\"; the first, of x, at (8.50, 5.40), on F.Cu. It stays as it came,"), "{}", said);
    assert!(lines[0].ends_with("astar move --again NET lays a net again outside the area, or says why it does not"), "{}", said);
    // with U9 on the board and in the rule, x's track through its courtyard too: three keep-outs, two
    // areas by name
    add(&drawn, &part("U9", (15.0, 6.0), (0.0, 1.5), "v", Some((1.0, 2.0)), 400));
    std::fs::write(dir.join("drawn.kicad_dru"), rule2()).unwrap();
    let (code, said) = astar(&["route", &drawn, "-o", &file("two.kicad_pcb")]);
    assert_eq!(code, Some(5), "{}", said);
    let lines: Vec<&str> = said.lines().filter(|l| l.contains("IN AN AREA")).collect();
    assert!(lines.len() == 1, "{}", said);
    assert_eq!(
        lines[0],
        "astar: IN AN AREA: 1 piece of copper the board came with lies in 2 areas that keep it out: of x, in \"under (U1)\", \"under (U9)\"; the first, of x, at (8.50, 5.40), on F.Cu, in \"under (U1)\". It stays as it came, and KiCad's DRC will count it: astar move --again NET lays a net again outside the areas, or says why it does not"
    );
    std::fs::remove_dir_all(&dir).ok();
}

/// A footprint's drawing in copper is no track: one of a net an area keeps out, lying in the area, is
/// not said, as KiCad's rule counts tracks and vias only. A track of the net there is said.
#[test]
fn a_footprints_drawing_in_copper_that_lies_in_an_area_is_not_said() {
    let text = board(&[("L", "LOUD")], &[("L1", "L", 2.0, 5.0, 0.6, 0.6), ("L2", "L", 18.0, 5.0, 0.6, 0.6)], &[], &[area("A", "F.Cu", (8.0, 12.0), (3.0, 7.0), r#", "class": "LOUD""#)]);
    let with = |drawn: bool| {
        let copper = format!(r#""copper": {{"tracks": [{{"net": "L", "layer": "F.Cu", "width": 0.2, "path": [{{"line": [9, 5, 11, 5]}}], "locked": false, "drawn": {}}}]}}, "keepouts""#, drawn);
        assert_eq!(text.matches(r#""keepouts""#).count(), 1);
        text.replace(r#""keepouts""#, &copper)
    };
    let inside = |text: &str| -> Vec<String> {
        let (p, _) = plan_of(text);
        p.get("notes").arr().iter().filter(|n| n.get("kind").s() == Some("inside")).map(|n| n.get("detail").s().unwrap().to_string()).collect()
    };
    assert!(inside(&with(true)).is_empty(), "{:?}", inside(&with(true)));
    let said = inside(&with(false));
    assert!(said.len() == 1 && said[0].starts_with("1 piece of copper the board came with lies in an area that keeps it out: of L, in \"A\"; the first, of L, at ("), "{:?}", said);
}

/// A via and an arc that a part comes to stand over. x is drawn round where the courtyard will be,
/// below it, with one piece of its copper there: a via of its own, or an arc that bends up into it. U1
/// is moved and its courtyard comes to lie over that piece: x comes up whole and is laid again outside
/// the courtyard, as it does for a straight track. And an arc that lies in the courtyard as the board
/// came, with the part where it is: said by a route, and laid again by a move elsewhere on the board.
#[test]
fn a_via_or_an_arc_a_part_comes_to_stand_over_comes_up_with_its_net() {
    let (x, y) = ((8.5, 11.5), (4.0, 8.0));
    // x from pad to pad by y 3, clear of the other nets' pads, with `piece` for its run from x 3 to x 17
    let round = |piece: String| [seg((2.0, 5.4), (3.0, 5.4), "F.Cu", "x", 3000, false), seg((3.0, 5.4), (3.0, 3.0), "F.Cu", "x", 3006, false), piece, seg((17.0, 3.0), (17.0, 5.4), "F.Cu", "x", 3005, false), seg((17.0, 5.4), (18.0, 5.4), "F.Cu", "x", 3007, false)].concat();
    // (that run with an arc in it that bends 1.5 mm towards the courtyard, its ends at y 3)
    let bowed = || [seg((3.0, 3.0), (9.0, 3.0), "F.Cu", "x", 3001, false), bend((9.0, 3.0), (10.0, 4.5), (11.0, 3.0), "x", 3002), seg((11.0, 3.0), (17.0, 3.0), "F.Cu", "x", 3004, false)].concat();
    for what in ["via", "arc"] {
        let (dir, bare) = crossed(&format!("over-{}", what), 9.5, false);
        let piece = match what {
            "via" => [seg((3.0, 3.0), (17.0, 3.0), "F.Cu", "x", 3001, false), through((10.0, 6.0), "x", 3002)].concat(),
            _ => bowed(),
        };
        add(&bare, &round(piece));
        beside(&dir, "bare", true);
        let sc = scene(&bare);
        assert!(stands(&sc, "x", x, y) < -TOL && stands(&sc, "x", x, (7.5, 11.5)) > 1.0, "{}: drawn into where the courtyard will be, clear of where it is", what);
        let moved = dir.join("moved.kicad_pcb").to_str().unwrap().to_string();
        let (code, said) = astar(&["move", &bare, "-o", &moved, "--part", "U1", "--by", "0,-3.5"]);
        assert_eq!(code, Some(0), "{}: {}", what, said);
        assert!(!said.contains("IN AN AREA"), "{}: {}", what, said);
        beside(&dir, "moved", true);
        let sc = scene(&moved);
        assert!(stands(&sc, "x", x, y) > -TOL, "{}: x stands {:.4} from the courtyard where it is now", what, stands(&sc, "x", x, y));
        let k = sc.nets.iter().position(|n| n.name == "x").unwrap() as u16;
        assert!(sc.copper.tracks.iter().any(|t| t.net == k), "{}: x is laid again", what);
        std::fs::remove_dir_all(&dir).ok();
    }
    // an arc that lies in the courtyard as the board came, its ends and the straight way between them
    // outside it: a route says it, where the arc comes in, and a move of a part far from it lays x again
    let (dir, bare) = crossed("arc-as-came", 6.0, false);
    let file = |n: &str| dir.join(n).to_str().unwrap().to_string();
    add(&bare, &round(bowed()));
    beside(&dir, "bare", true);
    let (code, said) = astar(&["route", &bare, "-o", &file("routed.kicad_pcb")]);
    assert_eq!(code, Some(5), "{}", said);
    let head = "astar: IN AN AREA: 1 piece of copper the board came with lies in an area that keeps it out: of x, in \"under (U1)\"; the first, of x, at (";
    let line = said.lines().find(|l| l.starts_with(head)).unwrap_or_else(|| panic!("{}", said));
    let at: Vec<f64> = line[head.len()..line.find("), on F.Cu").unwrap()].split(", ").map(|v| v.parse().unwrap()).collect();
    assert!(at[0] > 9.0 && at[0] < 9.2 && at[1] > 3.88 && at[1] < 4.01, "where the arc comes into the courtyard, 0.1 mm of track over its edge at y 4: {}", line);
    beside(&dir, "routed", true);
    let (code, said) = astar(&["move", &file("routed.kicad_pcb"), "-o", &file("moved.kicad_pcb"), "--part", "D1", "--by", "0,0"]);
    assert_eq!(code, Some(0), "{}", said);
    assert!(!said.contains("IN AN AREA"), "{}", said);
    beside(&dir, "moved", true);
    assert!(stands(&scene(&file("moved.kicad_pcb")), "x", x, y) > -TOL, "x is laid again outside the courtyard");
    std::fs::remove_dir_all(&dir).ok();
}

/// A net in two classes is kept out by a rule on either: x is in PWR and LOUD, and the rule that closes
/// U1's courtyard to LOUD holds of it in the route and in the check.
#[test]
fn a_net_in_two_classes_is_kept_out_by_a_rule_on_one_of_them() {
    const TWO: &str = r#"{"net_settings": {"classes": [{"name": "Default", "clearance": 0.2, "track_width": 0.2, "priority": 2147483647}, {"name": "LOUD", "clearance": 0.2, "track_width": 0.2, "priority": 1}, {"name": "PWR", "clearance": 0.2, "track_width": 0.2, "priority": 0}], "netclass_assignments": {"x": ["PWR", "LOUD"], "m": ["LOUD"]}}}"#;
    let (dir, bare) = crossed("two", 6.0, false);
    let file = |n: &str| dir.join(n).to_str().unwrap().to_string();
    let (x, y) = ((8.5, 11.5), (4.0, 8.0));
    std::fs::write(dir.join("bare.kicad_pro"), TWO).unwrap();
    let (code, said) = astar(&["route", &bare, "-o", &file("plain.kicad_pcb"), "--plan", &file("plain.json")]);
    assert_eq!(code, Some(0), "{}", said);
    std::fs::write(dir.join("plain.kicad_pro"), TWO).unwrap();
    assert!(stands(&scene(&file("plain.kicad_pcb")), "x", x, y) < -TOL);
    std::fs::write(dir.join("bare.kicad_dru"), RULE).unwrap();
    let sc = scene(&bare);
    let k = sc.nets.iter().position(|n| n.name == "x").unwrap();
    assert!(sc.classes[sc.nets[k].netclass].name.contains("PWR") && sc.classes[sc.nets[k].netclass].name.contains("LOUD"), "x is in a class made of the two: {}", sc.classes[sc.nets[k].netclass].name);
    let (code, said) = astar(&["route", &bare, "-o", &file("ruled.kicad_pcb"), "--plan", &file("ruled.json"), "--scene", &file("scene.json")]);
    assert_eq!(code, Some(0), "{}", said);
    std::fs::write(dir.join("ruled.kicad_pro"), TWO).unwrap();
    std::fs::write(dir.join("ruled.kicad_dru"), RULE).unwrap();
    let sc = scene(&file("ruled.kicad_pcb"));
    assert!(stands(&sc, "x", x, y) > -TOL, "x stands {:.4} from the courtyard", stands(&sc, "x", x, y));
    assert!(stands(&sc, "d", x, y) < -TOL && stands(&sc, "m", x, y) < -TOL);
    let (code, said) = astar(&["check", &file("scene.json"), &file("ruled.json")]);
    assert_eq!(code, Some(0), "{}", said);
    let (code, said) = astar(&["check", &file("scene.json"), &file("plain.json")]);
    assert_eq!(code, Some(1), "{}", said);
    let found: Vec<&str> = said.lines().filter(|l| l.starts_with("keepout ")).collect();
    assert!(!found.is_empty() && found.iter().all(|l| l.starts_with("keepout x ")), "{}", said);
    std::fs::remove_dir_all(&dir).ok();
}


/// An area that lets a net in beside one of the same class that keeps it out. U1's courtyard is closed
/// to LOUD but for m, U9's to all of LOUD: m runs through U1's and round U9's, x round both, and d (of
/// no class) through both. Copper the board came with that lies in both is said once a piece, with both
/// areas.
#[test]
fn a_net_let_into_one_area_is_kept_out_of_another_of_its_class() {
    let (dir, bare) = crossed("beside", 6.0, false);
    add(&bare, &part("U9", (15.0, 6.0), (0.0, 1.2), "u9", Some((0.8, 1.5)), 400));
    beside(&dir, "bare", false);
    let rule = |name: &str, cond: &str| format!("(rule \"{}\"\n\t(condition \"A.NetClass == 'LOUD' && A.existsOnLayer('F.Cu') && {}\")\n\t(constraint disallow track via))\n", name, cond);
    std::fs::write(dir.join("bare.kicad_dru"), format!("(version 1)\n{}{}", rule("under", "A.intersectsFrontCourtyard('U1') && A.NetName != 'm'"), rule("shut", "A.intersectsFrontCourtyard('U9')"))).unwrap();
    let rd = astar::io::read(&bare).unwrap();
    assert!(rd.doubts.is_empty(), "{:?}", rd.doubts);
    assert_eq!(rd.to_scene().unwrap().keepouts.len(), 2);
    let out = dir.join("ruled.kicad_pcb").to_str().unwrap().to_string();
    let (code, said) = astar(&["route", &bare, "-o", &out]);
    assert_eq!(code, Some(0), "{}", said);
    let sc = scene(&out);
    let (u1, u9) = (((8.5, 11.5), (4.0, 8.0)), ((14.2, 15.8), (4.5, 7.5)));
    assert!(stands(&sc, "m", u1.0, u1.1) < -TOL, "m runs through the courtyard that lets it in");
    assert!(stands(&sc, "m", u9.0, u9.1) > -TOL, "m stands {:.4} from the courtyard that keeps it out", stands(&sc, "m", u9.0, u9.1));
    assert!(stands(&sc, "x", u1.0, u1.1) > -TOL && stands(&sc, "x", u9.0, u9.1) > -TOL);
    assert!(stands(&sc, "d", u1.0, u1.1) < -TOL && stands(&sc, "d", u9.0, u9.1) < -TOL);
    std::fs::remove_dir_all(&dir).ok();
    // the three drawn straight through both: x's track lies in both areas and m's in U9's, and each area
    // is named once; the first piece's place is said with the area it is in
    let (dir, drawn) = crossed("beside-drawn", 6.0, true);
    add(&drawn, &part("U9", (15.0, 6.0), (0.0, 1.2), "u9", Some((0.8, 1.5)), 400));
    beside(&dir, "drawn", false);
    std::fs::write(dir.join("drawn.kicad_dru"), format!("(version 1)\n{}{}", rule("under", "A.intersectsFrontCourtyard('U1') && A.NetName != 'm'"), rule("shut", "A.intersectsFrontCourtyard('U9')"))).unwrap();
    let (code, said) = astar(&["route", &drawn, "-o", dir.join("ruled.kicad_pcb").to_str().unwrap()]);
    assert_eq!(code, Some(5), "{}", said);
    assert!(
        said.contains("astar: IN AN AREA: 2 pieces of copper the board came with lie in 2 areas that keep them out: of m, x, in \"shut (U9)\", \"under (U1)\"; the first, of x, at (8.50, 5.40), on F.Cu, in \"under (U1)\". They stay as they came, and KiCad's DRC will count them: astar move --again NET lays a net again outside the areas, or says why it does not"),
        "{}",
        said
    );
    // with m let into U9's too: x's one piece in the two
    std::fs::write(dir.join("drawn.kicad_dru"), format!("(version 1)\n{}{}", rule("under", "A.intersectsFrontCourtyard('U1') && A.NetName != 'm'"), rule("shut", "A.intersectsFrontCourtyard('U9') && A.NetName != 'm'"))).unwrap();
    let (code, said) = astar(&["route", &drawn, "-o", dir.join("ruled.kicad_pcb").to_str().unwrap()]);
    assert_eq!(code, Some(5), "{}", said);
    assert!(said.contains("astar: IN AN AREA: 1 piece of copper the board came with lies in 2 areas that keep it out: of x, in \"shut (U9)\", \"under (U1)\"; the first, of x, at (8.50, 5.40), on F.Cu, in \"under (U1)\". It stays as it came, and KiCad's DRC will count it: astar move --again NET lays a net again outside the areas, or says why it does not"), "{}", said);
    std::fs::remove_dir_all(&dir).ok();
}

// ---- a named area of the board: the rule by `A.intersectsArea('NAME')` ----

/// A zone as a board file writes it, over x0..x1 and y0..y1 on these copper layers: with `net`, a pour
/// of that net; with none, a rule area that keeps out what `keeps` lists (KiCad's words: tracks, vias,
/// pads, copperpour, footprints) and nothing else. Named where `name` is not empty.
fn zone(name: &str, layers: &[&str], x: (f64, f64), y: (f64, f64), keeps: &[&str], net: Option<&str>, n: usize) -> String {
    let on = if layers.len() == 1 { format!("(layer \"{}\")", layers[0]) } else { format!("(layers {})", layers.iter().map(|l| format!("\"{}\"", l)).collect::<Vec<_>>().join(" ")) };
    let mut t = String::from("\t(zone\n");
    if let Some(net) = net {
        t += &format!("\t\t(net \"{}\")\n", net);
    }
    t += &format!("\t\t{}\n\t\t(uuid \"00000000-0000-4000-8000-{:012}\")\n", on, n);
    if !name.is_empty() {
        t += &format!("\t\t(name \"{}\")\n", name);
    }
    t += "\t\t(hatch edge 0.5)\n\t\t(connect_pads\n\t\t\t(clearance 0.2)\n\t\t)\n\t\t(min_thickness 0.25)\n";
    if net.is_none() {
        t += "\t\t(keepout\n";
        for what in ["tracks", "vias", "pads", "copperpour", "footprints"] {
            t += &format!("\t\t\t({} {})\n", what, if keeps.contains(&what) { "not_allowed" } else { "allowed" });
        }
        t += "\t\t)\n\t\t(placement\n\t\t\t(enabled no)\n\t\t\t(sheetname \"\")\n\t\t)\n";
    }
    t += "\t\t(fill\n\t\t\t(thermal_gap 0.5)\n\t\t\t(thermal_bridge_width 0.5)\n\t\t\t(island_removal_mode 0)\n\t\t)\n\t\t(polygon\n\t\t\t(pts\n";
    for p in [(x.0, y.0), (x.1, y.0), (x.1, y.1), (x.0, y.1)] {
        t += &format!("\t\t\t\t(xy {} {})\n", p.0, p.1);
    }
    t + "\t\t\t)\n\t\t)\n\t)\n"
}

/// A zone's text with a hole cut in it over x0..x1 and y0..y1: a second polygon, as KiCad writes one.
fn holed(zone: &str, x: (f64, f64), y: (f64, f64)) -> String {
    let mut t = format!("{}\t\t(polygon\n\t\t\t(pts\n", zone.strip_suffix("\t)\n").unwrap());
    for p in [(x.0, y.0), (x.1, y.0), (x.1, y.1), (x.0, y.1)] {
        t += &format!("\t\t\t\t(xy {} {})\n", p.0, p.1);
    }
    t + "\t\t\t)\n\t\t)\n\t)\n"
}

/// The rule "off" beside a board of the folder, with this condition.
fn off(dir: &std::path::Path, stem: &str, cond: &str) {
    std::fs::write(dir.join(format!("{}.kicad_dru", stem)), format!("(version 1)\n(rule \"off\"\n\t(condition \"{}\")\n\t(constraint disallow track via))\n", cond)).unwrap();
}

const KEEP: &str = "A.NetClass == 'LOUD' && A.intersectsArea('keep') && A.NetName != 'm'";
const IDLE: &str = "rule areas keep out neither tracks nor vias (only zones, pads or footprints): not in the scene";

/// The least air between a net's tracks on a copper layer and a box (`stands` is the front's, with the vias).
fn stands_on(sc: &Scene, net: &str, layer: usize, x: (f64, f64), y: (f64, f64)) -> f64 {
    let k = sc.nets.iter().position(|n| n.name == net).unwrap() as u16;
    let sq = square(x, y);
    let mut least = f64::MAX;
    for t in sc.copper.tracks.iter().filter(|t| t.net == k && t.layer == layer) {
        for p in &t.path {
            let pts = match p {
                PathPiece::Line(v) => vec![(v[0], v[1]), (v[2], v[3])],
                PathPiece::Arc(v) => arc_points((v[0], v[1]), (v[2], v[3]), (v[4], v[5]), 0.0005),
            };
            for w in pts.windows(2) {
                least = least.min(sq.dist_seg(w[0], w[1]) - t.width / 2.0);
            }
        }
    }
    least
}

/// The box round a keep-out's outline.
fn box_of(k: &astar::scene::Keepout) -> ((f64, f64), (f64, f64)) {
    k.poly.iter().fold(((f64::MAX, f64::MIN), (f64::MAX, f64::MIN)), |(x, y), p| ((x.0.min(p.0), x.1.max(p.0)), (y.0.min(p.1), y.1.max(p.1))))
}

/// A rule of the board's .kicad_dru that closes a named area of the board to the tracks and vias of a
/// class, but for a net, is read as an area: the zone of that name as it is drawn, on the zone's
/// layer, by the rule's name and the zone's. A rule area that by itself keeps nothing out is not in
/// the scene, and is said, until such a rule names it. The route keeps the area and the check judges
/// it: x (LOUD) goes round, d (of no class) and m (LOUD, let in) run through, and the board routed
/// with no rule, judged with the rule, has x's track in the area and nothing else. A rule on parts'
/// courtyards beside it is read as before.
#[test]
fn a_rule_that_closes_a_named_area_to_a_class_is_read_kept_and_judged() {
    let (dir, bare) = crossed("area", 9.5, false);
    let file = |n: &str| dir.join(n).to_str().unwrap().to_string();
    let (x, y) = ((8.5, 11.5), (4.0, 8.0));
    add(&bare, &zone("keep", &["F.Cu"], x, y, &[], None, 5000));
    // no rule: the area is no keep-out and is said as one that is not in the scene; all three run
    // straight through it
    beside(&dir, "bare", false);
    let rd = astar::io::read(&bare).unwrap();
    assert!(rd.notes.iter().any(|n| *n == format!("1 {}", IDLE)), "{:?}", rd.notes);
    assert!(rd.to_scene().unwrap().keepouts.is_empty());
    let (code, said) = astar(&["route", &bare, "-o", &file("plain.kicad_pcb"), "--plan", &file("plain.json")]);
    assert_eq!(code, Some(0), "{}", said);
    let sc = scene(&file("plain.kicad_pcb"));
    assert!(stands(&sc, "x", x, y) < -TOL && stands(&sc, "d", x, y) < -TOL && stands(&sc, "m", x, y) < -TOL);
    // the rule: one area, as the zone is drawn, and nothing is said of an area that is not in the scene
    off(&dir, "bare", KEEP);
    let rd = astar::io::read(&bare).unwrap();
    assert!(rd.doubts.is_empty() && !rd.notes.iter().any(|n| n.contains("not in the scene") || n.contains("the custom rule")), "{:?} {:?}", rd.doubts, rd.notes);
    let sc = rd.to_scene().unwrap();
    assert_eq!(sc.keepouts.len(), 1);
    let k = &sc.keepouts[0];
    let mut corners = k.poly.clone();
    corners.sort_by(|a, b| a.partial_cmp(b).unwrap());
    assert_eq!(corners, [(8.5, 4.0), (8.5, 8.0), (11.5, 4.0), (11.5, 8.0)]);
    let m = sc.nets.iter().position(|n| n.name == "m").unwrap() as u16;
    assert_eq!((k.name.as_str(), k.layers.as_slice(), k.class.map(|c| sc.classes[c].name.as_str()), k.lets.as_slice(), k.net), ("off (keep)", &[0usize][..], Some("LOUD"), &[m][..], 0));
    assert!(k.forbid.tracks && k.forbid.vias && !k.forbid.zones && !k.forbid.pads && !k.forbid.footprints);
    // the route keeps it and says nothing is unheld
    let (code, said) = astar(&["route", &bare, "-o", &file("ruled.kicad_pcb"), "--plan", &file("ruled.json"), "--scene", &file("scene.json")]);
    assert_eq!(code, Some(0), "{}", said);
    assert!(!said.contains("NOT HELD TO") && !said.contains("IN AN AREA") && !said.contains("not in the scene"), "{}", said);
    let sc = scene(&file("ruled.kicad_pcb"));
    assert!(stands(&sc, "x", x, y) > -TOL, "x stands {:.4} from the area", stands(&sc, "x", x, y));
    assert!(stands(&sc, "d", x, y) < -TOL && stands(&sc, "m", x, y) < -TOL);
    let (code, said) = astar(&["check", &file("scene.json"), &file("ruled.json")]);
    assert_eq!(code, Some(0), "{}", said);
    // the plan routed with no rule, judged on the board with the rule: x's track lies in the area, and
    // nothing else is said
    let (code, said) = astar(&["check", &file("scene.json"), &file("plain.json")]);
    assert_eq!(code, Some(1), "{}", said);
    let found: Vec<&str> = said.lines().filter(|l| l.starts_with("keepout ")).collect();
    assert!(!found.is_empty() && found.iter().all(|l| l.contains("the keep-out \"off (keep)\"") && l.starts_with("keepout x ")), "{}", said);
    assert!(!said.contains("clearance") && !said.contains("open"), "{}", said);
    // with the rule on U1's courtyard beside it: two areas, each its rule's, and nothing unread
    std::fs::write(dir.join("bare.kicad_dru"), format!("{}{}", RULE, "(rule \"off\"\n\t(condition \"A.NetClass == 'LOUD' && A.intersectsArea('keep')\")\n\t(constraint disallow track via))\n")).unwrap();
    let rd = astar::io::read(&bare).unwrap();
    assert!(rd.doubts.is_empty(), "{:?}", rd.doubts);
    let sc = rd.to_scene().unwrap();
    let names: Vec<(&str, &[u16])> = sc.keepouts.iter().map(|k| (k.name.as_str(), k.lets.as_slice())).collect();
    assert_eq!(names, [("under (U1)", &[m][..]), ("off (keep)", &[][..])]);
    std::fs::remove_dir_all(&dir).ok();
}

/// An area is closed on the layers its zone is drawn on. A zone on the back: a track of the class on
/// the front runs across it, and a via of the class that passes the back does not stand in it. A zone
/// on both layers keeps the class out on both: where every track has to pass on the back, the
/// class's passes outside the area there. Of copper the board came with, a track on a layer the
/// zone is not on is not in the area, and a via is in it where it passes a layer of the zone: a via
/// through the board in any area, a blind one in the areas of the layers it reaches and no other.
#[test]
fn an_area_is_closed_on_the_layers_its_zone_is_drawn_on() {
    let (x, y) = ((8.5, 11.5), (4.0, 8.0));
    // on the back: x runs straight across on the front, with no via
    let (dir, bare) = crossed("area-back", 9.5, false);
    let file = |n: &str| dir.join(n).to_str().unwrap().to_string();
    add(&bare, &zone("keep", &["B.Cu"], x, y, &[], None, 5000));
    beside(&dir, "bare", false);
    off(&dir, "bare", KEEP);
    let sc = scene(&bare);
    assert_eq!((sc.keepouts.len(), sc.keepouts[0].layers.as_slice()), (1, &[1usize][..]));
    let (code, said) = astar(&["route", &bare, "-o", &file("ruled.kicad_pcb")]);
    assert_eq!(code, Some(0), "{}", said);
    let sc = scene(&file("ruled.kicad_pcb"));
    let k = sc.nets.iter().position(|n| n.name == "x").unwrap() as u16;
    assert!(stands(&sc, "x", x, y) < -TOL && sc.copper.vias.iter().all(|v| v.net != k), "x runs across on the front");
    std::fs::remove_dir_all(&dir).ok();
    // the three drawn across on the front: none is in the area on the back. A via of x's through the
    // board, on its track there: it is, and is said as a via
    let (dir, drawn) = crossed("area-back-drawn", 9.5, true);
    let file = |n: &str| dir.join(n).to_str().unwrap().to_string();
    add(&drawn, &zone("keep", &["B.Cu"], x, y, &[], None, 5000));
    beside(&dir, "drawn", false);
    off(&dir, "drawn", KEEP);
    let (code, said) = astar(&["route", &drawn, "-o", &file("ruled.kicad_pcb")]);
    assert_eq!(code, Some(0), "{}", said);
    assert!(!said.contains("IN AN AREA"), "{}", said);
    add(&drawn, &through((10.0, 5.4), "x", 3100));
    let (code, said) = astar(&["route", &drawn, "-o", &file("via.kicad_pcb")]);
    assert_eq!(code, Some(5), "{}", said);
    assert!(said.contains("astar: IN AN AREA: 1 piece of copper the board came with lies in an area that keeps it out: of x, in \"off (keep)\"; the first, of x, at (10.00, 5.40), a via. It stays as it came, and KiCad's DRC will count it: astar move --again NET lays a net again outside the area, or says why it does not"), "{}", said);
    std::fs::remove_dir_all(&dir).ok();
    // on both layers: x goes round on whichever it runs, and the check finds nothing
    let (dir, bare) = crossed("area-both", 9.5, false);
    let file = |n: &str| dir.join(n).to_str().unwrap().to_string();
    add(&bare, &zone("keep", &["F.Cu", "B.Cu"], x, y, &[], None, 5000));
    beside(&dir, "bare", false);
    off(&dir, "bare", KEEP);
    let sc = scene(&bare);
    assert_eq!((sc.keepouts.len(), sc.keepouts[0].layers.as_slice()), (1, &[0usize, 1][..]));
    let (code, said) = astar(&["route", &bare, "-o", &file("ruled.kicad_pcb"), "--plan", &file("ruled.json"), "--scene", &file("scene.json")]);
    assert_eq!(code, Some(0), "{}", said);
    let sc = scene(&file("ruled.kicad_pcb"));
    assert!(stands(&sc, "x", x, y) > -TOL && stands_on(&sc, "x", 1, x, y) > -TOL, "x stands {:.4} from the area on the front and {:.4} on the back", stands(&sc, "x", x, y), stands_on(&sc, "x", 1, x, y));
    assert!(stands(&sc, "d", x, y) < -TOL && stands(&sc, "m", x, y) < -TOL);
    let (code, said) = astar(&["check", &file("scene.json"), &file("ruled.json")]);
    assert_eq!(code, Some(0), "{}", said);
    std::fs::remove_dir_all(&dir).ok();
    // on both layers, with a wall across the front that keeps every net's track out, so each has to
    // pass on the back: x passes outside the area there, d and m inside it
    let (dir, bare) = crossed("area-wall", 9.5, false);
    let file = |n: &str| dir.join(n).to_str().unwrap().to_string();
    add(&bare, &[zone("keep", &["F.Cu", "B.Cu"], x, y, &[], None, 5000), zone("wall", &["F.Cu"], (9.8, 10.2), (0.0, 12.0), &["tracks"], None, 5001)].concat());
    beside(&dir, "bare", false);
    off(&dir, "bare", KEEP);
    let (code, said) = astar(&["route", &bare, "-o", &file("ruled.kicad_pcb"), "--plan", &file("ruled.json"), "--scene", &file("scene.json")]);
    assert_eq!(code, Some(0), "{}", said);
    let sc = scene(&file("ruled.kicad_pcb"));
    let k = sc.nets.iter().position(|n| n.name == "x").unwrap() as u16;
    assert!(sc.copper.tracks.iter().any(|t| t.net == k && t.layer == 1), "x has track on the back");
    assert!(stands(&sc, "x", x, y) > -TOL && stands_on(&sc, "x", 1, x, y) > -TOL, "x stands {:.4} from the area on the front and {:.4} on the back", stands(&sc, "x", x, y), stands_on(&sc, "x", 1, x, y));
    assert!(stands_on(&sc, "d", 1, x, y) < -TOL && stands_on(&sc, "m", 1, x, y) < -TOL, "d and m pass on the back inside the area");
    let (code, said) = astar(&["check", &file("scene.json"), &file("ruled.json")]);
    assert_eq!(code, Some(0), "{}", said);
    std::fs::remove_dir_all(&dir).ok();
    // four layers, the three drawn across on the front, and a blind via of x's from the front to the
    // first inner layer: in an area of that inner layer, in none of the back's
    for (layer, shut) in [("In1.Cu", true), ("B.Cu", false), ("In2.Cu", false), ("F.Cu", true)] {
        let (dir, drawn) = crossed(&format!("area-blind-{}", layer), 9.5, true);
        let text = std::fs::read_to_string(&drawn).unwrap();
        assert_eq!(text.matches("\t\t(2 \"B.Cu\" signal)\n").count(), 1);
        std::fs::write(&drawn, text.replace("\t\t(2 \"B.Cu\" signal)\n", "\t\t(4 \"In1.Cu\" signal)\n\t\t(6 \"In2.Cu\" signal)\n\t\t(2 \"B.Cu\" signal)\n")).unwrap();
        // (the area where only the via is: x's track on the front runs through it in every case, and is
        // in it when the area is the front's)
        let (bx, by) = ((9.0, 11.0), (4.9, 5.9));
        add(&drawn, &zone("keep", &[layer], bx, by, &[], None, 5000));
        add(&drawn, &through((10.0, 5.4), "x", 3100).replace("(via\n", "(via blind\n").replace("(layers \"F.Cu\" \"B.Cu\")", "(layers \"F.Cu\" \"In1.Cu\")"));
        beside(&dir, "drawn", false);
        off(&dir, "drawn", KEEP);
        let sc = scene(&drawn);
        assert_eq!(sc.copper.vias.iter().map(|v| v.span).collect::<Vec<_>>(), [Some((0, 1))], "the via is read as a blind one");
        let out = dir.join("ruled.kicad_pcb").to_str().unwrap().to_string();
        let (code, said) = astar(&["route", &drawn, "-o", &out]);
        let pieces = if layer == "F.Cu" { "2 pieces of copper the board came with lie in an area that keeps them out: of x," } else { "1 piece of copper the board came with lies in an area that keeps it out: of x, in \"off (keep)\"; the first, of x, at (10.00, 5.40), a via." };
        assert_eq!((code, said.contains("IN AN AREA"), said.contains(pieces)), if shut { (Some(5), true, true) } else { (Some(0), false, false) }, "{}: {}", layer, said);
        std::fs::remove_dir_all(&dir).ok();
    }
}

/// What a rule on areas names. Every zone of the name is the rule's, whatever else it is: two of one
/// name, a rule area that keeps out vias for every net, a pour, a zone a footprint carries. A name
/// goes with regard to case, as KiCad matches a zone's. A name that no zone on a copper layer has is
/// said NOT HELD TO, with exit 5: the rule keeps nothing out there, and it holds of the others. The
/// rule areas that keep nothing out and that no rule names are still said as not in the scene. A class
/// the project does not have or writes in another case, a net let in by a pattern, the function's name
/// in another case: the rule is not read, and is said as any that may ask more than is kept.
#[test]
fn what_a_rule_on_areas_names_is_every_zone_of_the_name_and_what_is_not_there_is_said() {
    let (dir, bare) = crossed("area-names", 9.5, false);
    beside(&dir, "bare", false);
    let none = |names: &str, k: usize| format!("the custom rule \"off\" names {}: {}", if k == 1 { "an area that is not on the board or is on no copper layer".to_string() } else { format!("{} areas that are not on the board or are on no copper layer", k) }, names);
    let boxes = |sc: &Scene| -> Vec<(String, Vec<usize>, ((f64, f64), (f64, f64)), bool)> { sc.keepouts.iter().map(|k| (k.name.clone(), k.layers.clone(), box_of(k), k.class.is_some())).collect() };
    let (a, b, c) = (((3.0, 4.0), (1.0, 2.0)), ((5.0, 6.0), (1.0, 2.0)), ((7.0, 8.0), (1.0, 2.0)));
    add(&bare, &[zone("keep", &["F.Cu"], a.0, a.1, &[], None, 5000), zone("keep", &["B.Cu"], b.0, b.1, &[], None, 5001), zone("other one", &["F.Cu"], c.0, c.1, &[], None, 5002), zone("silk", &["F.SilkS"], c.0, c.1, &[], None, 5003)].concat());
    // two zones of the name: two areas of one name, each on its zone's layer. The third, named by no
    // rule, is still said as not in the scene, and with it the one on the silk: that count is of every
    // rule area that keeps out neither tracks nor vias, whatever layers it is on
    off(&dir, "bare", "A.NetClass == 'LOUD' && A.intersectsArea('keep')");
    let rd = astar::io::read(&bare).unwrap();
    assert!(rd.doubts.is_empty() && !rd.notes.iter().any(|n| n.contains("the custom rule")), "{:?} {:?}", rd.doubts, rd.notes);
    assert!(rd.notes.iter().any(|n| *n == format!("2 {}", IDLE)), "{:?}", rd.notes);
    assert_eq!(boxes(&rd.to_scene().unwrap()), [("off (keep)".to_string(), vec![0], a, true), ("off (keep)".to_string(), vec![1], b, true)]);
    // several names in the one bracket, a name with a space in it: all three, and nothing is idle but the silk's
    off(&dir, "bare", "A.NetClass == 'LOUD' && (A.intersectsArea('other one') || A.intersectsArea('keep'))");
    let rd = astar::io::read(&bare).unwrap();
    assert!(rd.doubts.is_empty() && !rd.notes.iter().any(|n| n.contains("the custom rule")), "{:?} {:?}", rd.doubts, rd.notes);
    assert!(rd.notes.iter().any(|n| *n == format!("1 {}", IDLE)), "{:?}", rd.notes);
    assert_eq!(boxes(&rd.to_scene().unwrap()), [("off (other one)".to_string(), vec![0], c, true), ("off (keep)".to_string(), vec![0], a, true), ("off (keep)".to_string(), vec![1], b, true)]);
    // a name no zone has, a name in another case, a zone that is on no copper layer: the board is not
    // held to what the rule is for there, and that is said by the rule's name and each such name in
    // quotes, not in a note. The rule holds of what it does name; the route writes its board and ends 5
    let nothing = "The rule keeps nothing out there, in KiCad's DRC as here (a zone's name is matched with regard to case)";
    for (cond, said, areas) in [
        ("A.NetClass == 'LOUD' && A.intersectsArea('nosuch')", none("\"nosuch\"", 1), 0),
        ("A.NetClass == 'LOUD' && A.intersectsArea('Keep')", none("\"Keep\"", 1), 0),
        ("A.NetClass == 'LOUD' && A.intersectsArea('silk')", none("\"silk\"", 1), 0),
        ("A.NetClass == 'LOUD' && (A.intersectsArea('keep') || A.intersectsArea('other  one'))", none("\"other  one\"", 1), 2),
        ("A.NetClass == 'LOUD' && (A.intersectsArea('no such') || A.intersectsArea('keep') || A.intersectsArea('silk'))", none("\"no such\" \"silk\"", 2), 2),
    ] {
        off(&dir, "bare", cond);
        let rd = astar::io::read(&bare).unwrap();
        assert_eq!(rd.doubts, [format!("{}. {}", said, nothing)], "{}", cond);
        assert!(!rd.notes.iter().any(|n| n.contains("the custom rule")), "{}: {:?}", cond, rd.notes);
        assert_eq!(rd.to_scene().unwrap().keepouts.len(), areas, "{}", cond);
        let out = dir.join("ruled.kicad_pcb");
        std::fs::remove_file(&out).ok();
        let (code, told) = astar(&["route", &bare, "-o", out.to_str().unwrap()]);
        assert_eq!((code, out.exists()), (Some(5), true), "{}: {}", cond, told);
        assert_eq!(told.lines().filter(|l| l.contains("NOT HELD TO")).collect::<Vec<_>>(), [format!("astar: NOT HELD TO: {}. {}.", said, nothing)], "{}: {}", cond, told);
    }
    // a class the project does not have, the project's class in another case (KiCad matches a class
    // without regard to case; astar reads it as the project writes it), a net let in by a pattern: not
    // read, and said as a rule KiCad will hold the board to. The area is then neither in the scene nor
    // counted with those no rule names: the rule's line says it
    for cond in ["A.NetClass == 'NOSUCH' && A.intersectsArea('other one')", "A.NetClass == 'loud' && A.intersectsArea('other one')", "A.NetClass == 'LOUD' && A.intersectsArea('other one') && A.NetName != 'm*'"] {
        off(&dir, "bare", cond);
        let rd = astar::io::read(&bare).unwrap();
        assert!(rd.doubts.iter().any(|d| d.contains("off") && d.contains("disallow")), "{}: {:?}", cond, rd.doubts);
        assert!(rd.notes.iter().any(|n| *n == format!("3 {}", IDLE)), "{}: {:?}", cond, rd.notes);
        assert!(rd.to_scene().unwrap().keepouts.is_empty(), "{}", cond);
        let out = dir.join("ruled.kicad_pcb");
        let (code, told) = astar(&["route", &bare, "-o", out.to_str().unwrap()]);
        assert_eq!(code, Some(5), "{}: {}", cond, told);
        assert_eq!(told.lines().filter(|l| l.contains("NOT HELD TO")).collect::<Vec<_>>(), ["astar: NOT HELD TO: 1 custom rules of the .kicad_dru are not read, and may ask more than astar keeps: \"off\" (disallow). KiCad's DRC will hold the board to it."], "{}: {}", cond, told);
    }
    // the function's name in another case, which KiCad takes: no rule of this kind, so not read and
    // said, and the area it would name is counted with those no rule names
    off(&dir, "bare", "A.NetClass == 'LOUD' && A.IntersectsArea('other one')");
    let rd = astar::io::read(&bare).unwrap();
    assert!(rd.doubts.iter().any(|d| d.contains("off") && d.contains("disallow")), "{:?}", rd.doubts);
    assert!(rd.notes.iter().any(|n| *n == format!("4 {}", IDLE)), "{:?}", rd.notes);
    assert!(rd.to_scene().unwrap().keepouts.is_empty());
    std::fs::remove_dir_all(&dir).ok();
    // a rule area that keeps vias out for every net, a pour of d's, and a zone U1 carries, each named:
    // the rule's area beside what the zone is anyway (the keep-out of every net's vias stays as it was)
    let (dir, bare) = crossed("area-kinds", 9.5, false);
    beside(&dir, "bare", false);
    let text = std::fs::read_to_string(&bare).unwrap();
    let pad = "\t\t(pad \"1\" smd rect\n";
    let own: String = zone("in a part", &["F.Cu"], c.0, c.1, &[], None, 5002).lines().map(|l| format!("\t{}\n", l)).collect();
    let at = text.find(pad).unwrap();
    std::fs::write(&bare, format!("{}{}{}", &text[..at], own, &text[at..])).unwrap();
    add(&bare, &[zone("no vias", &["F.Cu"], a.0, a.1, &["vias"], None, 5000), zone("pour", &["B.Cu"], b.0, b.1, &[], Some("d"), 5001)].concat());
    off(&dir, "bare", "A.NetClass == 'LOUD' && (A.intersectsArea('no vias') || A.intersectsArea('pour') || A.intersectsArea('in a part'))");
    let rd = astar::io::read(&bare).unwrap();
    assert!(rd.doubts.is_empty() && !rd.notes.iter().any(|n| n.contains("the custom rule") || n.contains("not in the scene")), "{:?} {:?}", rd.doubts, rd.notes);
    assert_eq!(boxes(&rd.to_scene().unwrap()), [("no vias".to_string(), vec![0], a, false), ("off (no vias)".to_string(), vec![0], a, true), ("off (pour)".to_string(), vec![1], b, true), ("off (in a part)".to_string(), vec![0], c, true)]);
    std::fs::remove_dir_all(&dir).ok();
}

/// A named area is the board's: it stays where it is drawn, and a net laid again, a move and a scoot
/// keep it. The three nets are drawn straight across the board, through the area: x's track is said
/// as copper in an area and stays; laid again, or come up with a pad of its own that is moved, it is
/// laid outside; d (of no class) and m (LOUD, let in) stay as drawn. A part scooted has its track cut
/// back and laid again round an area that lies between, where with no rule it is laid through. A zone
/// that a footprint carries goes where its part goes, and is kept there.
#[test]
fn a_named_area_stays_where_it_is_drawn_and_a_net_laid_again_a_move_and_a_scoot_keep_it() {
    let (x, y) = ((8.5, 11.5), (4.0, 8.0));
    let (dir, drawn) = crossed("area-move", 9.5, true);
    let file = |n: &str| dir.join(n).to_str().unwrap().to_string();
    add(&drawn, &zone("keep", &["F.Cu"], x, y, &[], None, 5000));
    beside(&dir, "drawn", false);
    off(&dir, "drawn", KEEP);
    let ruled = |stem: &str| {
        beside(&dir, stem, false);
        off(&dir, stem, KEEP);
    };
    let kept = |board: &str| {
        let sc = scene(board);
        assert_eq!(sc.keepouts.len(), 1);
        assert_eq!((sc.keepouts[0].name.as_str(), box_of(&sc.keepouts[0])), ("off (keep)", (x, y)), "the area is where it was drawn");
        sc
    };
    // a route: x's track is in the area, is said, and stays
    let (code, said) = astar(&["route", &drawn, "-o", &file("ruled.kicad_pcb")]);
    assert_eq!(code, Some(5), "{}", said);
    assert!(said.contains("astar: IN AN AREA: 1 piece of copper the board came with lies in an area that keeps it out: of x, in \"off (keep)\"; the first, of x, at (8.50, 5.40), on F.Cu. It stays as it came"), "{}", said);
    ruled("ruled");
    assert!(stands(&kept(&file("ruled.kicad_pcb")), "x", x, y) < -TOL);
    // laid again: outside, and nothing is left to say
    let (code, said) = astar(&["move", &file("ruled.kicad_pcb"), "-o", &file("again.kicad_pcb"), "--again", "x"]);
    assert_eq!(code, Some(0), "{}", said);
    assert!(!said.contains("IN AN AREA"), "{}", said);
    ruled("again");
    let sc = kept(&file("again.kicad_pcb"));
    assert!(stands(&sc, "x", x, y) > -TOL, "x stands {:.4} from the area", stands(&sc, "x", x, y));
    assert!(stands(&sc, "d", x, y) < -TOL && stands(&sc, "m", x, y) < -TOL);
    // a move of x's own part on the board as drawn: its track comes up with the pad and is laid outside
    let (code, said) = astar(&["move", &drawn, "-o", &file("moved.kicad_pcb"), "--part", "X2", "--by", "0.5,0"]);
    assert_eq!(code, Some(0), "{}", said);
    assert!(!said.contains("IN AN AREA"), "{}", said);
    ruled("moved");
    let sc = kept(&file("moved.kicad_pcb"));
    assert!(stands(&sc, "x", x, y) > -TOL, "x stands {:.4} from the area", stands(&sc, "x", x, y));
    assert!(stands(&sc, "d", x, y) < -TOL && stands(&sc, "m", x, y) < -TOL);
    std::fs::remove_dir_all(&dir).ok();
    // a scoot: m's own part is slid 3 mm down the board, and its track is cut 6 mm back and laid again
    // from there to the pad. An area on both layers lies across every short way between the two: with
    // the rule on it (m not let in) the track goes round the area, with no rule it runs through
    let side = ((13.0, 17.0), (6.8, 8.8));
    for ruled in [true, false] {
        let (dir, drawn) = crossed(if ruled { "area-scoot" } else { "area-scoot-plain" }, 9.5, true);
        let out = dir.join("scooted.kicad_pcb").to_str().unwrap().to_string();
        add(&drawn, &zone("side", &["F.Cu", "B.Cu"], side.0, side.1, &[], None, 5000));
        for stem in ["drawn", "scooted"] {
            beside(&dir, stem, false);
            if ruled {
                off(&dir, stem, "A.NetClass == 'LOUD' && A.intersectsArea('side')");
            }
        }
        assert_eq!(scene(&drawn).keepouts.len(), ruled as usize);
        let (code, said) = astar(&["scoot", &drawn, "-o", &out, "--part", "M2", "--by", "0,3"]);
        assert_eq!(code, Some(0), "{}", said);
        assert!(!said.contains("IN AN AREA"), "{}", said);
        let sc = scene(&out);
        let air = stands(&sc, "m", side.0, side.1).min(stands_on(&sc, "m", 1, side.0, side.1));
        assert!(stands(&sc, "m", (17.7, 18.3), (8.9, 9.5)) < -TOL, "m reaches its pad where it is now");
        if ruled {
            assert!(air > -TOL, "m stands {:.4} from the area", air);
        } else {
            assert!(air < -TOL, "with no rule the track laid again runs through where the area is drawn: {:.4}", air);
        }
        std::fs::remove_dir_all(&dir).ok();
    }
    // a zone U1 carries, 3.5 mm below the three tracks: U1 is moved up and the area with it, across all
    // three. x comes up and is laid again outside the area where it is now
    let (dir, drawn) = crossed("area-part", 9.5, true);
    let moved = dir.join("moved.kicad_pcb").to_str().unwrap().to_string();
    let text = std::fs::read_to_string(&drawn).unwrap();
    let pad = "\t\t(pad \"1\" smd rect\n";
    let own: String = zone("keep", &["F.Cu"], x, (7.5, 11.5), &[], None, 5000).lines().map(|l| format!("\t{}\n", l)).collect();
    let at = text.find(pad).unwrap();
    std::fs::write(&drawn, format!("{}{}{}", &text[..at], own, &text[at..])).unwrap();
    beside(&dir, "drawn", false);
    off(&dir, "drawn", KEEP);
    let sc = scene(&drawn);
    assert_eq!((sc.keepouts.len(), box_of(&sc.keepouts[0])), (1, (x, (7.5, 11.5))));
    assert!(stands(&sc, "x", x, (7.5, 11.5)) > 1.0, "drawn clear of where the area is");
    let (code, said) = astar(&["move", &drawn, "-o", &moved, "--part", "U1", "--by", "0,-3.5"]);
    assert_eq!(code, Some(0), "{}", said);
    beside(&dir, "moved", false);
    off(&dir, "moved", KEEP);
    let sc = scene(&moved);
    assert_eq!((sc.keepouts.len(), box_of(&sc.keepouts[0])), (1, (x, y)), "the area went with its part");
    assert!(stands(&sc, "x", x, y) > -TOL, "x stands {:.4} from the area where it is now", stands(&sc, "x", x, y));
    assert!(stands(&sc, "d", x, y) < -TOL && stands(&sc, "m", x, y) < -TOL);
    std::fs::remove_dir_all(&dir).ok();
}

/// A pad of the class that lies in a named area cannot be joined: its net is left open, and the line
/// says the area by the rule's name and the zone's. The pad of a net the rule lets in, in the same
/// area, is joined. A pad that stands outside the area with the area all round it, on both layers,
/// has no way but through it: its net is left open, the area is named among what walls it in, and
/// nothing of the net is laid in the area.
#[test]
fn a_pad_of_the_class_in_a_named_area_is_left_open_and_the_rule_is_named() {
    let (dir, bare) = crossed("area-pad", 9.5, false);
    let (x, y) = ((8.5, 11.5), (4.0, 8.0));
    add(&bare, &[zone("keep", &["F.Cu"], x, y, &[], None, 5000), part("X3", (10.0, 5.0), (0.0, 0.0), "x", None, 400), part("M3", (10.0, 7.0), (0.0, 0.0), "m", None, 410)].concat());
    beside(&dir, "bare", false);
    off(&dir, "bare", KEEP);
    let out = dir.join("ruled.kicad_pcb").to_str().unwrap().to_string();
    let (code, said) = astar(&["route", &bare, "-o", &out]);
    assert_eq!(code, Some(1), "{}", said);
    let open: Vec<&str> = said.lines().filter(|l| l.contains("open")).collect();
    assert!(open.iter().any(|l| l.contains("the board itself leaves no way to X3.1") && l.contains("X3.1 is shut in by the keep-out \"off (keep)\"")), "{}", said);
    assert!(!said.contains("M3"), "m's pad in the area is joined: {}", said);
    beside(&dir, "ruled", false);
    off(&dir, "ruled", KEEP);
    let sc = scene(&out);
    assert!(stands(&sc, "x", x, y) > -TOL, "nothing of x is laid in the area: {:.4}", stands(&sc, "x", x, y));
    assert!(stands(&sc, "m", (9.7, 10.3), (6.7, 7.3)) < -TOL, "m's track reaches its pad in the area");
    std::fs::remove_dir_all(&dir).ok();
    // a pad that is not in the area, with the area all round it on both layers: it stands in the hole
    // of a zone, and its net has no way to it but through the area
    let (dir, bare) = crossed("area-ring", 9.5, false);
    let ring = holed(&zone("keep", &["F.Cu", "B.Cu"], (7.0, 13.0), (3.0, 9.0), &[], None, 5000), (9.0, 11.0), (5.0, 7.0));
    add(&bare, &[ring, part("X3", (10.0, 6.0), (0.0, 0.0), "x", None, 400)].concat());
    beside(&dir, "bare", false);
    off(&dir, "bare", KEEP);
    let out = dir.join("ruled.kicad_pcb").to_str().unwrap().to_string();
    let (code, said) = astar(&["route", &bare, "-o", &out]);
    assert_eq!(code, Some(1), "{}", said);
    let open: Vec<&str> = said.lines().filter(|l| l.contains("open")).collect();
    assert!(open.iter().any(|l| l.starts_with("astar: open: x: ") && l.contains("the board itself leaves no way to ") && l.contains("the keep-out \"off (keep)\"")), "{}", said);
    beside(&dir, "ruled", false);
    off(&dir, "ruled", KEEP);
    let sc = scene(&out);
    assert!(stands(&sc, "x", (7.0, 13.0), (3.0, 9.0)) > -TOL && stands_on(&sc, "x", 1, (7.0, 13.0), (3.0, 9.0)) > -TOL, "nothing of x is laid through the ring");
    std::fs::remove_dir_all(&dir).ok();
}

/// A zone with a hole is closed but for its hole, as KiCad reads one: copper of the class that stands
/// in the hole is not in the area, copper in the ring round it is.
#[test]
fn a_named_area_with_a_hole_is_open_in_its_hole() {
    // the three drawn across on the front; the area on the back, over x 6 to 14 and y 2.4 to 8.4, its
    // hole over x 9 to 11 and y 4.4 to 6.4
    let (dir, drawn) = crossed("area-hole", 9.5, true);
    let file = |n: &str| dir.join(n).to_str().unwrap().to_string();
    add(&drawn, &holed(&zone("keep", &["B.Cu"], (6.0, 14.0), (2.4, 8.4), &[], None, 5000), (9.0, 11.0), (4.4, 6.4)));
    beside(&dir, "drawn", false);
    off(&dir, "drawn", KEEP);
    let sc = scene(&drawn);
    assert_eq!(sc.keepouts.len(), 1);
    let ring = Shape::Poly { pts: sc.keepouts[0].poly.clone(), r: 0.0 };
    assert!((ring.dist(10.0, 5.4) - 1.0).abs() < 1e-9, "the middle of the hole is {} mm outside the area", ring.dist(10.0, 5.4));
    for (x, y) in [(7.0, 5.4), (13.0, 5.4), (10.0, 3.4), (10.0, 7.4)] {
        assert_eq!(ring.dist(x, y), 0.0, "({}, {}) of the ring is in the area", x, y);
    }
    // a via of x's through the board, in the hole: it is not in the area
    add(&drawn, &through((10.0, 5.4), "x", 3100));
    let (code, said) = astar(&["route", &drawn, "-o", &file("hole.kicad_pcb")]);
    assert_eq!(code, Some(0), "{}", said);
    assert!(!said.contains("IN AN AREA"), "{}", said);
    // one more, in the ring: that one is, and it alone
    add(&drawn, &through((7.0, 5.4), "x", 3101));
    let (code, said) = astar(&["route", &drawn, "-o", &file("ring.kicad_pcb")]);
    assert_eq!(code, Some(5), "{}", said);
    assert!(said.contains("astar: IN AN AREA: 1 piece of copper the board came with lies in an area that keeps it out: of x, in \"off (keep)\"; the first, of x, at (7.00, 5.40), a via."), "{}", said);
    std::fs::remove_dir_all(&dir).ok();
}
