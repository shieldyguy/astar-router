//! What the route keeps between the nets of two classes (`route::pairs`): each scene is routed, and
//! astar's own check, which holds every rule where it holds (`check::rules`), is the judge beside a
//! measure of the copper itself.
//!
//! The board is 20 x 10 mm, two layers, track 0.2, clearance 0.2. QUIET and LOUD are two classes with
//! a rule between them that asks 0.5 mm.

use astar::check::plan::Plan;
use astar::check::{check, scene_planes, Report};
use astar::geom::{arc_points, seg_seg_dist2, Shape};
use astar::json::J;
use astar::{route, Cfg, Scene};

const CLASSES: &str = r#"{"name": "QUIET"}, {"name": "LOUD"}"#;
const PAIR: &str = r#"{"a": "QUIET", "b": "LOUD", "clearance": 0.5}"#;

/// A pad: its reference (REF for pad 1 of a part, or REF.NUM), its net, its middle, its width and
/// height. On the front, or on the back where `board_on` is told so.
type Pad<'a> = (&'a str, &'a str, f64, f64, f64, f64);

fn rect(p: &Pad) -> Vec<(f64, f64)> {
    let (x, y, w, h) = (p.2, p.3, p.4 / 2.0, p.5 / 2.0);
    vec![(x - w, y - h), (x + w, y - h), (x + w, y + h), (x - w, y + h)]
}

/// The board as scene 2 states it: `rules` is added to the board's rules, `more` to the scene.
fn board(rules: &str, classes: &str, pairs: &str, nets: &[(&str, &str)], pads: &[Pad], more: &str) -> String {
    board_on(rules, classes, pairs, nets, pads, &[], more)
}

/// `board`, with the pads named in `back` on the back.
fn board_on(rules: &str, classes: &str, pairs: &str, nets: &[(&str, &str)], pads: &[Pad], back: &[&str], more: &str) -> String {
    let nets_j: Vec<String> = nets.iter().map(|(n, c)| format!(r#"{{"name": "{}", "class": "{}"}}"#, n, c)).collect();
    let pads_j: Vec<String> = pads
        .iter()
        .map(|p| {
            let pts: Vec<String> = rect(p).iter().map(|(x, y)| format!("[{}, {}]", x, y)).collect();
            let (part, num) = p.0.split_once('.').unwrap_or((p.0, "1"));
            let side = if back.contains(&p.0) { "B" } else { "F" };
            format!(r#"{{"ref": "{}", "num": "{}", "net": "{}", "at": [{}, {}], "tht": false, "side": "{}", "shape": {{"poly": [{}]}}}}"#, part, num, p.1, p.2, p.3, side, pts.join(", "))
        })
        .collect();
    format!(
        r#"{{"version": 2, "stack": {{"copper": ["F.Cu", "B.Cu"]}},
           "rules": {{"track": 0.2, "clearance": 0.2, "via": 0.6, "drill": 0.3, "edge": 0.3, "hole_clearance": 0.25{}}},
           "classes": [{}], "class_pairs": [{}],
           "outline": [{{"line": [0, 0, 20, 0]}}, {{"line": [20, 0, 20, 10]}}, {{"line": [20, 10, 0, 10]}}, {{"line": [0, 10, 0, 0]}}],
           "nets": [{}], "pads": [{}]{}}}"#,
        rules,
        classes,
        pairs,
        nets_j.join(", "),
        pads_j.join(", "),
        more
    )
}

/// The scene routed with every net joined: its plan, as the route writes it.
fn plan_of(text: &str) -> String {
    let r = route(Scene::parse(text).expect("the scene reads"), &Cfg::default()).expect("the route runs");
    assert!(r.open_nets().is_empty(), "open: {:?}", r.open_nets());
    r.plan()
}

/// What astar's check says of a plan on a scene.
fn judged(text: &str, plan: &str) -> Report {
    let sc = Scene::parse(text).expect("the scene reads");
    let planes = scene_planes(&astar::json::parse(text).unwrap(), &sc);
    check(&sc, &Plan::from_json(&astar::json::parse(plan).unwrap()).expect("the plan reads"), &planes)
}

/// The scene routed with every net joined: the plan, and what the check says of it.
fn routed(text: &str) -> (J, Report) {
    let plan = plan_of(text);
    (astar::json::parse(&plan).unwrap(), judged(text, &plan))
}

fn said(r: &Report) -> String {
    r.findings.iter().map(|f| f.to_string()).collect::<Vec<_>>().join("\n")
}

/// Every straight piece of a net's tracks on a layer, an arc as its chords, each with half the
/// track's width.
fn pieces(plan: &J, net: &str, layer: &str) -> Vec<((f64, f64), (f64, f64), f64)> {
    // (a net with no copper laid is not in the plan)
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

/// The least air between a net's tracks on the front and a pad.
fn air_to_pad(plan: &J, net: &str, pad: &Pad) -> f64 {
    let shape = Shape::Poly { pts: rect(pad), r: 0.0 };
    pieces(plan, net, "F.Cu").iter().map(|&(a, b, half)| shape.dist_seg(a, b) - half).fold(f64::MAX, f64::min)
}

/// The least air between a net's vias and a pad.
fn via_air_to_pad(plan: &J, net: &str, pad: &Pad) -> f64 {
    let shape = Shape::Poly { pts: rect(pad), r: 0.0 };
    let Some(n) = plan.get("nets").arr().iter().find(|n| n.get("name").s() == Some(net)) else { return f64::MAX };
    n.get("vias").arr().iter().map(|v| shape.dist(v.get("at").nums()[0], v.get("at").nums()[1]) - v.get("size").f().unwrap() / 2.0).fold(f64::MAX, f64::min)
}

/// The least air between the tracks of two nets on a layer.
fn air_between(plan: &J, a: &str, b: &str, layer: &str) -> f64 {
    let (pa, pb) = (pieces(plan, a, layer), pieces(plan, b, layer));
    let mut least = f64::MAX;
    for &(a0, a1, ha) in &pa {
        for &(b0, b1, hb) in &pb {
            least = least.min(seg_seg_dist2(a0, a1, b0, b1).sqrt() - ha - hb);
        }
    }
    least
}

fn vias(plan: &J, net: &str) -> Vec<Vec<f64>> {
    plan.get("nets").arr().iter().find(|n| n.get("name").s() == Some(net)).map_or(Vec::new(), |n| n.get("vias").arr().iter().map(|v| v.get("at").nums()).collect())
}

/// (to the tolerance everything is measured to)
const TOL: f64 = astar::geom::SLACK + 1e-9;

/// Scene 3. A pad of a QUIET net in the middle of the board; a LOUD net whose straight way passes
/// 0.2 mm above it, and a net of no class whose straight way passes 0.2 mm below it. The LOUD net keeps
/// the 0.5 mm of the rule from the pad and the check finds nothing; the other net runs straight, at the
/// board's 0.2 mm: the rule is between QUIET and LOUD, and asks nothing of a third net.
#[test]
fn a_loud_net_keeps_the_rule_from_a_quiet_pad_and_a_third_net_does_not() {
    let q: Pad = ("Q1", "Q", 10.0, 5.0, 1.0, 1.0);
    let pads = [q, ("L1", "L", 2.0, 4.2, 1.0, 0.6), ("L2", "L", 18.0, 4.2, 1.0, 0.6), ("D1", "D", 2.0, 5.8, 1.0, 0.6), ("D2", "D", 18.0, 5.8, 1.0, 0.6)];
    let nets = [("Q", "QUIET"), ("L", "LOUD"), ("D", "Default")];
    let (plan, rep) = routed(&board("", CLASSES, PAIR, &nets, &pads, ""));
    assert!(rep.clean(), "{}", said(&rep));
    let (loud, third) = (air_to_pad(&plan, "L", &q), air_to_pad(&plan, "D", &q));
    assert!(loud >= 0.5 - TOL, "the LOUD net passes the QUIET pad at {:.4}", loud);
    assert!((third - 0.2).abs() < TOL, "the third net passes it at {:.4}", third);
    assert!(vias(&plan, "L").is_empty() && vias(&plan, "D").is_empty(), "both on the front");
    // without the rule both run straight, the LOUD net 0.2 mm from the pad: the rule is what moved it
    let (plan, rep) = routed(&board("", CLASSES, "", &nets, &pads, ""));
    assert!(rep.clean(), "{}", said(&rep));
    assert!((air_to_pad(&plan, "L", &q) - 0.2).abs() < TOL && (air_to_pad(&plan, "D", &q) - 0.2).abs() < TOL);
}

/// Scene 1. A QUIET net whose straight way passes a pad of a net of no class with 0.25 mm of air: it
/// runs straight. The rule asks nothing between QUIET and that net.
#[test]
fn a_quiet_net_passes_a_third_nets_pad_at_the_boards_clearance() {
    let d: Pad = ("D1", "D", 10.0, 5.0, 1.0, 0.9);
    let pads = [d, ("Q1", "Q", 2.0, 4.2, 1.0, 0.6), ("Q2", "Q", 18.0, 4.2, 1.0, 0.6), ("L1", "L", 2.0, 9.0, 1.0, 0.6), ("L2", "L", 18.0, 9.0, 1.0, 0.6)];
    let (plan, rep) = routed(&board("", CLASSES, PAIR, &[("Q", "QUIET"), ("L", "LOUD"), ("D", "Default")], &pads, ""));
    assert!(rep.clean(), "{}", said(&rep));
    let got = pieces(&plan, "Q", "F.Cu");
    assert!(!got.is_empty() && got.iter().all(|&(a, b, _)| (a.1 - 4.2).abs() < 1e-6 && (b.1 - 4.2).abs() < 1e-6), "straight from pad to pad: {:?}", got);
    assert!((air_to_pad(&plan, "Q", &d) - 0.25).abs() < TOL, "{:.4}", air_to_pad(&plan, "Q", &d));
}

/// Scene 2. Two QUIET nets whose straight ways lie 0.3 mm of air apart: both run straight. The rule
/// is between QUIET and LOUD, and asks nothing between two nets of one class.
#[test]
fn two_quiet_nets_run_as_near_as_the_board_lets_any_two() {
    let pads = [("A1", "QA", 2.0, 4.0, 1.0, 0.3), ("A2", "QA", 18.0, 4.0, 1.0, 0.3), ("B1", "QB", 2.0, 4.5, 1.0, 0.3), ("B2", "QB", 18.0, 4.5, 1.0, 0.3), ("L1", "L", 2.0, 9.0, 1.0, 0.6), ("L2", "L", 18.0, 9.0, 1.0, 0.6)];
    let (plan, rep) = routed(&board("", CLASSES, PAIR, &[("QA", "QUIET"), ("QB", "QUIET"), ("L", "LOUD")], &pads, ""));
    assert!(rep.clean(), "{}", said(&rep));
    assert!((air_between(&plan, "QA", "QB", "F.Cu") - 0.3).abs() < TOL, "{:.4}", air_between(&plan, "QA", "QB", "F.Cu"));
}

/// Scene 4. Two nets whose ways both pass the one gap in a wall that keeps tracks off the front:
/// 0.9 mm, room for the two side by side at the board's 0.2 mm and not at the rule's 0.5 mm. With the
/// rule one goes through and the other round by the back, whichever of the two is laid first (the
/// classes are swapped for the second run): both are joined, and the check finds nothing.
#[test]
fn of_two_nets_at_one_gap_the_rule_sends_one_round_by_the_back() {
    let wall = r#", "keepouts": [{"layers": ["F.Cu"], "poly": [[9.5, 0], [10.5, 0], [10.5, 4.55], [9.5, 4.55]], "forbid": ["tracks"]}, {"layers": ["F.Cu"], "poly": [[9.5, 5.45], [10.5, 5.45], [10.5, 10], [9.5, 10]], "forbid": ["tracks"]}]"#;
    let pads = [("A1", "A", 2.0, 4.4, 1.0, 0.3), ("A2", "A", 18.0, 4.4, 1.0, 0.3), ("B1", "B", 2.0, 5.6, 1.0, 0.3), ("B2", "B", 18.0, 5.6, 1.0, 0.3)];
    for (a, b) in [("QUIET", "LOUD"), ("LOUD", "QUIET")] {
        let nets = [("A", a), ("B", b)];
        // with no rule both go through the gap, on the front
        let (plan, rep) = routed(&board("", CLASSES, "", &nets, &pads, wall));
        assert!(rep.clean(), "{}", said(&rep));
        assert!(vias(&plan, "A").is_empty() && vias(&plan, "B").is_empty(), "A {}, B {}: both through the gap", a, b);
        let (plan, rep) = routed(&board("", CLASSES, PAIR, &nets, &pads, wall));
        assert!(rep.clean(), "A {}, B {}: {}", a, b, said(&rep));
        assert!(vias(&plan, "A").is_empty() != vias(&plan, "B").is_empty(), "A {}, B {}: one of the two goes round: {:?} {:?}", a, b, vias(&plan, "A"), vias(&plan, "B"));
        assert!(air_between(&plan, "A", "B", "F.Cu") >= 0.5 - TOL, "{:.4}", air_between(&plan, "A", "B", "F.Cu"));
    }
}

/// Scene 5. A net in two classes, QUIET and SURGE, is in each of them (its class is made of the two):
/// the rule between QUIET and LOUD holds for it. The LOUD net as it is laid with no rule, 0.3 mm from
/// that net's pad, is reported by the check under the rule, and the route under the rule keeps 0.5 mm.
#[test]
fn the_rule_holds_for_a_net_in_two_classes() {
    let classes = r#"{"name": "QUIET"}, {"name": "LOUD"}, {"name": "SURGE"}, {"name": "SURGE,QUIET", "of": ["SURGE", "QUIET"]}"#;
    let q: Pad = ("Q1", "QS", 10.0, 5.0, 1.0, 1.0);
    let pads = [q, ("L1", "L", 2.0, 4.1, 1.0, 0.6), ("L2", "L", 18.0, 4.1, 1.0, 0.6)];
    let nets = [("QS", "SURGE,QUIET"), ("L", "LOUD")];
    let (free, ruled) = (board("", classes, "", &nets, &pads, ""), board("", classes, PAIR, &nets, &pads, ""));
    let straight = plan_of(&free);
    assert!((air_to_pad(&astar::json::parse(&straight).unwrap(), "L", &q) - 0.3).abs() < TOL);
    let rep = judged(&ruled, &straight);
    assert!(said(&rep).contains("the rule between the classes QUIET and LOUD asks 0.5"), "{}", said(&rep));
    let (plan, rep) = routed(&ruled);
    assert!(rep.clean(), "{}", said(&rep));
    assert!(air_to_pad(&plan, "L", &q) >= 0.5 - TOL, "{:.4}", air_to_pad(&plan, "L", &q));
}

/// Scene 6. A LOUD net from a pad on the front to a pad on the back, a QUIET pad on the front between
/// the two, and the back shut to tracks and vias up to 0.7 mm short of that pad's near edge. With no
/// rule the via stands on the straight way, between the shut part and the pad, nearer the pad than
/// 0.5 mm. With the rule there is no room for it there: it stands off the straight way, 0.5 mm from
/// the pad or more, and the check finds nothing.
#[test]
fn a_loud_via_keeps_the_rule_from_a_quiet_pad() {
    let q: Pad = ("Q1", "Q", 10.7, 5.0, 1.0, 1.0);
    let pads = [q, ("L1", "L", 8.0, 5.0, 0.6, 0.6), ("L2", "L", 12.0, 5.0, 0.6, 0.6)];
    let nets = [("Q", "QUIET"), ("L", "LOUD")];
    let shut = r#", "keepouts": [{"layers": ["B.Cu"], "poly": [[0, 0], [9.2, 0], [9.2, 10], [0, 10]], "forbid": ["tracks", "vias"]}]"#;
    let (plan, rep) = routed(&board_on("", CLASSES, "", &nets, &pads, &["L2"], shut));
    assert!(rep.clean(), "{}", said(&rep));
    assert_eq!(vias(&plan, "L").len(), 1);
    let air = via_air_to_pad(&plan, "L", &q);
    assert!(air >= 0.2 - TOL && air < 0.5 - TOL, "with no rule the via stands {:.4} from the pad", air);
    let (plan, rep) = routed(&board_on("", CLASSES, PAIR, &nets, &pads, &["L2"], shut));
    assert!(rep.clean(), "{}", said(&rep));
    assert_eq!(vias(&plan, "L").len(), 1);
    assert!(via_air_to_pad(&plan, "L", &q) >= 0.5 - TOL, "{:.4}", via_air_to_pad(&plan, "L", &q));
    assert!(air_to_pad(&plan, "L", &q) >= 0.5 - TOL, "{:.4}", air_to_pad(&plan, "L", &q));
}

/// Scene 7. A LOUD pour on the front that joins its net's two pads by reliefs, through a neck 0.9 mm
/// wide between two QUIET pads: fill passes a neck that leaves it its 0.2 mm from each pad, and none
/// passes at the rule's 0.5 mm. With no rule the pour joins the two pads and nothing is laid. With the
/// rule the fill is in two, the net is joined by track round the neck, by the back, and the check,
/// which fills the pour by the same rule, finds every net joined and nothing too near.
#[test]
fn a_loud_pour_keeps_the_rule_from_quiet_pads() {
    let pads = [("L1", "L", 3.0, 5.0, 1.0, 1.0), ("L2", "L", 17.0, 5.0, 1.0, 1.0), ("QA", "QA", 10.0, 2.525, 1.0, 4.05), ("QB", "QB", 10.0, 7.475, 1.0, 4.05)];
    let nets = [("L", "LOUD"), ("QA", "QUIET"), ("QB", "QUIET")];
    let pour = r#", "copper": {"zones": [{"net": "L", "layer": "F.Cu", "outline": [[1, 1], [19, 1], [19, 9], [1, 9]], "pads": "thermal", "min_width": 0.25}]}"#;
    let laid = |plan: &J| (pieces(plan, "L", "F.Cu").len() + pieces(plan, "L", "B.Cu").len(), vias(plan, "L").len());
    let (plan, rep) = routed(&board("", CLASSES, "", &nets, &pads, pour));
    assert!(rep.clean(), "{}", said(&rep));
    assert_eq!(laid(&plan), (0, 0), "the pour joins the two pads");
    let (plan, rep) = routed(&board("", CLASSES, PAIR, &nets, &pads, pour));
    assert!(rep.clean(), "{}", said(&rep));
    assert!(!pieces(&plan, "L", "B.Cu").is_empty() && vias(&plan, "L").len() >= 2, "the net goes round the neck by the back: {:?}", laid(&plan));
    for q in &pads[2..] {
        assert!(air_to_pad(&plan, "L", q) >= 0.5 - TOL && via_air_to_pad(&plan, "L", q) >= 0.5 - TOL);
    }
}

/// Scene 10. A differential pair of two QUIET nets keeps its own gap, 0.2 mm: the rule asks nothing
/// between the two. A LOUD pad stands 0.3 mm from the pair's lower track where the pair runs with
/// nothing near it. With no rule the pair runs there still; with the rule it goes by the pad side by
/// side, its nearer track 0.5 mm from the pad or more, and the check finds nothing.
#[test]
fn a_pair_of_two_quiet_nets_keeps_its_gap_and_the_rule_from_a_loud_pad() {
    let nets = [("DP", "QUIET"), ("DM", "QUIET"), ("L", "LOUD")];
    let wide = |text: String| text.replace(r#"{"line": [0, 0, 20, 0]}, {"line": [20, 0, 20, 10]}, {"line": [20, 10, 0, 10]}, {"line": [0, 10, 0, 0]}"#, r#"{"line": [0, 0, 30, 0]}, {"line": [30, 0, 30, 12]}, {"line": [30, 12, 0, 12]}, {"line": [0, 12, 0, 0]}"#);
    let usb = r#", "pairs": [{"name": "USB", "p": "DP", "n": "DM", "width": 0.2, "gap": 0.2}]"#;
    let pair_said = |plan: &J| plan.get("notes").arr().iter().find(|n| n.get("kind").s() == Some("pair")).map(|n| n.get("detail").s().unwrap().to_string()).unwrap_or_default();
    // the long piece of each net of the pair: where the lower runs, and how far the two are apart
    let runs = |plan: &J| {
        let long = |net: &str| pieces(plan, net, "F.Cu").into_iter().max_by(|a, b| (a.1 .0 - a.0 .0).abs().total_cmp(&(b.1 .0 - b.0 .0).abs())).unwrap();
        let (a, b) = (long("DP"), long("DM"));
        assert!(a.0 .1 == a.1 .1 && b.0 .1 == b.1 .1, "{:?} {:?}", a, b);
        (b.0 .1, b.0 .1 - a.0 .1)
    };
    // the board with the LOUD pad's middle at y: the scene, and that pad
    let with = |y: f64, pairs: &str| -> (String, [(f64, f64); 4]) {
        let pads = [("J1.1", "DP", 4.0, 5.6, 1.0, 0.4), ("J1.2", "DM", 4.0, 6.4, 1.0, 0.4), ("U1.1", "DP", 26.0, 5.6, 1.0, 0.4), ("U1.2", "DM", 26.0, 6.4, 1.0, 0.4), ("L1", "L", 15.0, y, 1.0, 1.0), ("L2", "L", 15.0, 10.5, 1.0, 1.0)];
        let text = wide(board("", CLASSES, pairs, &nets, &pads, usb));
        assert!(text.contains("[30, 12, 0, 12]"));
        let r = rect(&pads[4]);
        (text, [r[0], r[1], r[2], r[3]])
    };
    let (plan, _) = routed(&with(9.0, "").0);
    let (at, apart) = runs(&plan);
    assert!((apart - 0.4).abs() < 1e-6, "DM runs {:.4} below DP", apart);
    let y = at + 0.1 + 0.3 + 0.5;
    for (pairs, ruled) in [("", false), (PAIR, true)] {
        let (text, pad) = with(y, pairs);
        let (plan, rep) = routed(&text);
        assert!(rep.clean(), "{}", said(&rep));
        assert!(pair_said(&plan).starts_with("laid as a pair on F.Cu"), "{}", pair_said(&plan));
        assert!((runs(&plan).1 - 0.4).abs() < 1e-6, "DM runs {:.4} below DP", runs(&plan).1);
        let shape = Shape::Poly { pts: pad.to_vec(), r: 0.0 };
        let air = pieces(&plan, "DM", "F.Cu").iter().map(|&(a, b, half)| shape.dist_seg(a, b) - half).fold(f64::MAX, f64::min);
        assert!(if ruled { air >= 0.5 - TOL } else { (air - 0.3).abs() < TOL }, "{}: DM passes the LOUD pad at {:.4}", if ruled { "with the rule" } else { "with no rule" }, air);
    }
}

/// A rule between two classes that holds over the front only, 0.3 mm (the front's own clearance came
/// before it in the rules), and a later rule for the back that asks 0.6 mm of everything there. The
/// route keeps between the two nets the most any layer asks. Two nets of the two classes on the back,
/// at the one gap in a wall that keeps tracks off the back: 0.9 mm, room for the two at 0.3 mm and not
/// at 0.6 mm. With the rule between the classes alone both go through; with the rule for the back
/// one goes round by the front, the two are 0.6 mm apart on the back or more, and the check, which
/// holds each rule on its layer, finds nothing.
#[test]
fn a_later_rule_for_a_layer_that_asks_more_than_the_pair_is_kept() {
    let wall = r#", "keepouts": [{"layers": ["B.Cu"], "poly": [[9.5, 0], [10.5, 0], [10.5, 4.55], [9.5, 4.55]], "forbid": ["tracks"]}, {"layers": ["B.Cu"], "poly": [[9.5, 5.45], [10.5, 5.45], [10.5, 10], [9.5, 10]], "forbid": ["tracks"]}]"#;
    let pads = [("A1", "A", 2.0, 4.4, 1.0, 0.3), ("A2", "A", 18.0, 4.4, 1.0, 0.3), ("B1", "B", 2.0, 5.6, 1.0, 0.3), ("B2", "B", 18.0, 5.6, 1.0, 0.3)];
    let (nets, back) = ([("A", "QUIET"), ("B", "LOUD")], ["A1", "A2", "B1", "B2"]);
    let (plan, rep) = routed(&board_on("", CLASSES, r#"{"a": "QUIET", "b": "LOUD", "clearance": 0.3}"#, &nets, &pads, &back, wall));
    assert!(rep.clean(), "{}", said(&rep));
    assert!(vias(&plan, "A").is_empty() && vias(&plan, "B").is_empty(), "both through the gap");
    assert!(air_between(&plan, "A", "B", "B.Cu") >= 0.3 - TOL, "{:.4}", air_between(&plan, "A", "B", "B.Cu"));
    let rules = r#", "layers": [{"layer": "F.Cu", "clearance": 0.2}, {"layer": "B.Cu", "clearance": 0.6}]"#;
    let (plan, rep) = routed(&board_on(rules, CLASSES, r#"{"a": "QUIET", "b": "LOUD", "clearance": 0.3, "over": ["F.Cu"]}"#, &nets, &pads, &back, wall));
    assert!(rep.clean(), "{}", said(&rep));
    assert!(vias(&plan, "A").is_empty() != vias(&plan, "B").is_empty(), "one of the two goes round: {:?} {:?}", vias(&plan, "A"), vias(&plan, "B"));
    assert!(air_between(&plan, "A", "B", "B.Cu") >= 0.6 - TOL, "{:.4}", air_between(&plan, "A", "B", "B.Cu"));
}
