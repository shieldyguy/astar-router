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
const RULE: &str = "(version 1)\n(rule \"under\"\n\t(condition \"A.NetClass == 'LOUD' && A.existsOnLayer('F.Cu') && (A.intersectsFrontCourtyard('U1') || A.intersectsFrontCourtyard('U9')) && A.NetName != 'm'\")\n\t(constraint disallow track via))\n";

/// The project and, where `ruled`, the rule beside a board of the folder.
fn beside(dir: &std::path::Path, stem: &str, ruled: bool) {
    std::fs::write(dir.join(format!("{}.kicad_pro", stem)), PRO).unwrap();
    if ruled {
        std::fs::write(dir.join(format!("{}.kicad_dru", stem)), RULE).unwrap();
    }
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
/// has x's track in the area and nothing else. A part the rule names that is not on the board is said.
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
    // the route keeps it, says nothing is unheld, and says the part that is not there
    let (code, said) = astar(&["route", &bare, "-o", &file("ruled.kicad_pcb"), "--plan", &file("ruled.json"), "--scene", &file("scene.json")]);
    assert_eq!(code, Some(0), "{}", said);
    assert!(!said.contains("NOT HELD TO"), "{}", said);
    assert!(said.contains("the custom rule \"under\" names a part that is not on the board or draws no courtyard on its own side: U9"), "{}", said);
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
