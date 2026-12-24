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

/// A board of `board` made 30 mm by 12 mm: room for a pair laid side by side.
fn wide(text: String) -> String {
    let made = text.replace(r#"{"line": [0, 0, 20, 0]}, {"line": [20, 0, 20, 10]}, {"line": [20, 10, 0, 10]}, {"line": [0, 10, 0, 0]}"#, r#"{"line": [0, 0, 30, 0]}, {"line": [30, 0, 30, 12]}, {"line": [30, 12, 0, 12]}, {"line": [0, 12, 0, 0]}"#);
    assert!(made.contains("[30, 12, 0, 12]"));
    made
}

/// The nets DP and DM as a pair, 0.2 mm wide and 0.2 mm apart.
const USB: &str = r#", "pairs": [{"name": "USB", "p": "DP", "n": "DM", "width": 0.2, "gap": 0.2}]"#;

/// What the plan says of its pair.
fn pair_said(plan: &J) -> String {
    plan.get("notes").arr().iter().find(|n| n.get("kind").s() == Some("pair")).map(|n| n.get("detail").s().unwrap().to_string()).unwrap_or_default()
}

/// The long piece of each net of the pair DP and DM: where the lower runs, and how far the two are
/// apart, middle to middle.
fn pair_runs(plan: &J) -> (f64, f64) {
    let long = |net: &str| pieces(plan, net, "F.Cu").into_iter().max_by(|a, b| (a.1 .0 - a.0 .0).abs().total_cmp(&(b.1 .0 - b.0 .0).abs())).unwrap();
    let (a, b) = (long("DP"), long("DM"));
    assert!(a.0 .1 == a.1 .1 && b.0 .1 == b.1 .1, "{:?} {:?}", a, b);
    (b.0 .1, b.0 .1 - a.0 .1)
}

/// Scene 10. A differential pair of two QUIET nets keeps its own gap, 0.2 mm: the rule asks nothing
/// between the two. A LOUD pad stands 0.3 mm from the pair's lower track where the pair runs with
/// nothing near it. With no rule the pair runs there still; with the rule it goes by the pad side by
/// side, its nearer track 0.5 mm from the pad or more, and the check finds nothing.
#[test]
fn a_pair_of_two_quiet_nets_keeps_its_gap_and_the_rule_from_a_loud_pad() {
    let nets = [("DP", "QUIET"), ("DM", "QUIET"), ("L", "LOUD")];
    // the board with the LOUD pad's middle at y: the scene, and that pad
    let with = |y: f64, pairs: &str| -> (String, [(f64, f64); 4]) {
        let pads = [("J1.1", "DP", 4.0, 5.6, 1.0, 0.4), ("J1.2", "DM", 4.0, 6.4, 1.0, 0.4), ("U1.1", "DP", 26.0, 5.6, 1.0, 0.4), ("U1.2", "DM", 26.0, 6.4, 1.0, 0.4), ("L1", "L", 15.0, y, 1.0, 1.0), ("L2", "L", 15.0, 10.5, 1.0, 1.0)];
        let text = wide(board("", CLASSES, pairs, &nets, &pads, USB));
        let r = rect(&pads[4]);
        (text, [r[0], r[1], r[2], r[3]])
    };
    let (plan, _) = routed(&with(9.0, "").0);
    let (at, apart) = pair_runs(&plan);
    assert!((apart - 0.4).abs() < 1e-6, "DM runs {:.4} below DP", apart);
    let y = at + 0.1 + 0.3 + 0.5;
    for (pairs, ruled) in [("", false), (PAIR, true)] {
        let (text, pad) = with(y, pairs);
        let (plan, rep) = routed(&text);
        assert!(rep.clean(), "{}", said(&rep));
        assert!(pair_said(&plan).starts_with("laid as a pair on F.Cu"), "{}", pair_said(&plan));
        assert!((pair_runs(&plan).1 - 0.4).abs() < 1e-6, "DM runs {:.4} below DP", pair_runs(&plan).1);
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

/// Where a net's tracks on the front cross the line x = `x`: each crossing's y.
fn crossings(plan: &J, net: &str, x: f64) -> Vec<f64> {
    pieces(plan, net, "F.Cu")
        .iter()
        .filter(|&&(a, b, _)| (a.0 - x) * (b.0 - x) <= 0.0 && a.0 != b.0)
        .map(|&(a, b, _)| a.1 + (b.1 - a.1) * (x - a.0) / (b.0 - a.0))
        .collect()
}

/// Scene 11. A wall with two gaps, on a board whose back takes no track across it. The first gap,
/// 0.9 mm, is on the short way of both nets and has room for the two at the board's 0.2 mm, not at the
/// rule's 0.5 mm. The second is between two pads of LOUD nets 1.0 mm apart: the LOUD net fits there
/// and the QUIET net, which keeps 0.5 mm from each pad, does not. Laid first, the LOUD net takes the
/// first gap, and the QUIET net then has no way that is clear of it: it is laid through the gap all
/// the same, the two are found too near each other by the rule, and the LOUD net goes round by its
/// own gap. Whichever is laid first, the QUIET net ends in the first gap, the LOUD net in the second,
/// and the check finds nothing.
#[test]
fn a_net_with_no_way_but_the_one_gap_gets_it_and_the_other_goes_round() {
    let wall = r#", "keepouts": [{"layers": ["F.Cu"], "poly": [[9.5, 0], [10.5, 0], [10.5, 4.55], [9.5, 4.55]], "forbid": ["tracks"]},
        {"layers": ["F.Cu"], "poly": [[9.5, 5.45], [10.5, 5.45], [10.5, 7.0], [9.5, 7.0]], "forbid": ["tracks"]},
        {"layers": ["F.Cu"], "poly": [[9.5, 9.1], [10.5, 9.1], [10.5, 10], [9.5, 10]], "forbid": ["tracks"]},
        {"layers": ["B.Cu"], "poly": [[9.5, 0], [10.5, 0], [10.5, 10], [9.5, 10]], "forbid": ["tracks"]}]"#;
    let pads = [
        ("L1", "L", 2.0, 6.0, 1.0, 0.3),
        ("L2", "L", 18.0, 6.0, 1.0, 0.3),
        ("Q1", "Q", 2.0, 4.0, 1.0, 0.3),
        ("Q2", "Q", 18.0, 4.0, 1.0, 0.3),
        ("X1", "XA", 10.0, 7.25, 1.0, 0.5),
        ("X2", "XB", 10.0, 8.8, 1.0, 0.6),
    ];
    let first = |y: &f64| *y > 4.55 && *y < 5.45;
    let second = |y: &f64| *y > 7.5 && *y < 8.5;
    for nets in [[("L", "LOUD"), ("Q", "QUIET"), ("XA", "LOUD"), ("XB", "LOUD")], [("Q", "QUIET"), ("L", "LOUD"), ("XA", "LOUD"), ("XB", "LOUD")]] {
        // with no rule both take the first gap
        let (plan, rep) = routed(&board("", CLASSES, "", &nets, &pads, wall));
        assert!(rep.clean(), "{}", said(&rep));
        let (l, q) = (crossings(&plan, "L", 10.0), crossings(&plan, "Q", 10.0));
        assert!(l.len() == 1 && q.len() == 1 && first(&l[0]) && first(&q[0]), "{} first: L {:?}, Q {:?}", nets[0].0, l, q);
        let (plan, rep) = routed(&board("", CLASSES, PAIR, &nets, &pads, wall));
        assert!(rep.clean(), "{} first: {}", nets[0].0, said(&rep));
        let (l, q) = (crossings(&plan, "L", 10.0), crossings(&plan, "Q", 10.0));
        assert!(l.len() == 1 && q.len() == 1 && second(&l[0]) && first(&q[0]), "{} first: L {:?}, Q {:?}", nets[0].0, l, q);
        assert!(air_between(&plan, "L", "Q", "F.Cu") >= 0.5 - TOL, "{:.4}", air_between(&plan, "L", "Q", "F.Cu"));
        assert!(vias(&plan, "L").is_empty() && vias(&plan, "Q").is_empty());
    }
}

/// A board closed to vias everywhere but in one place, 0.7 mm square about (10, 5).
const ONE_VIA: &str = r#", "keepouts": [
        {"layers": ["F.Cu", "B.Cu"], "poly": [[0, 0], [9.65, 0], [9.65, 10], [0, 10]], "forbid": ["vias"]},
        {"layers": ["F.Cu", "B.Cu"], "poly": [[10.35, 0], [20, 0], [20, 10], [10.35, 10]], "forbid": ["vias"]},
        {"layers": ["F.Cu", "B.Cu"], "poly": [[9.65, 0], [10.35, 0], [10.35, 4.65], [9.65, 4.65]], "forbid": ["vias"]},
        {"layers": ["F.Cu", "B.Cu"], "poly": [[9.65, 5.35], [10.35, 5.35], [10.35, 10], [9.65, 10]], "forbid": ["vias"]}]"#;

/// Scene 12. A QUIET net from a pad on the front to a pad on the back, on a board with one place where
/// a via may stand (everywhere else is closed to vias), and a LOUD net whose straight way on the front
/// passes 0.4 mm from the copper of a via in that place: room at the board's 0.2 mm and not at the
/// rule's 0.5 mm. With no rule the LOUD net runs straight past the via. With the rule, whichever of the
/// two is laid first (the shorter is: the LOUD net between pads 5 mm apart, then between pads 16 mm
/// apart), the via stands in its place and the LOUD net's track keeps 0.5 mm from it: laid first, the
/// track is found too near the via by the rule, and is laid again round it.
#[test]
fn a_via_with_one_place_to_stand_gets_it_and_a_track_laid_before_it_moves_off() {
    let nets = [("L", "LOUD"), ("Q", "QUIET")];
    // the least air between the LOUD net's tracks on the front and the QUIET net's vias (0.6 mm across)
    let via_air = |plan: &J| -> f64 {
        let l = pieces(plan, "L", "F.Cu");
        vias(plan, "Q").iter().flat_map(|v| l.iter().map(|&(a, b, half)| seg_seg_dist2(a, b, (v[0], v[1]), (v[0], v[1])).sqrt() - half - 0.3).collect::<Vec<_>>()).fold(f64::MAX, f64::min)
    };
    for (x1, x2) in [(7.5, 12.5), (2.0, 18.0)] {
        let pads = [("L1", "L", x1, 5.8, 1.0, 0.3), ("L2", "L", x2, 5.8, 1.0, 0.3), ("Q1", "Q", 10.0, 2.0, 0.6, 0.6), ("Q2", "Q", 10.0, 8.0, 0.6, 0.6)];
        let (plan, rep) = routed(&board_on("", CLASSES, "", &nets, &pads, &["Q2"], ONE_VIA));
        assert!(rep.clean(), "{}", said(&rep));
        assert_eq!(vias(&plan, "Q"), [vec![10.0, 5.0]]);
        assert!((via_air(&plan) - 0.4).abs() < TOL, "L from {}: {:.4}", x1, via_air(&plan));
        let (plan, rep) = routed(&board_on("", CLASSES, PAIR, &nets, &pads, &["Q2"], ONE_VIA));
        assert!(rep.clean(), "L from {}: {}", x1, said(&rep));
        assert_eq!(vias(&plan, "Q"), [vec![10.0, 5.0]]);
        assert!(via_air(&plan) >= 0.5 - TOL, "L from {}: {:.4}", x1, via_air(&plan));
    }
}

/// Scene 13. A board that has a smaller via (0.35 mm) beside its own (0.6 mm), and one place where a
/// via may stand. A QUIET net, laid first (the shorter), whose straight way on the front passes 0.5 mm
/// from the middle of that place: room beside it for the small via at the board's 0.2 mm, none for the
/// full one. A LOUD net from a pad on the front to a pad on the back. With no rule the LOUD net lays
/// the small via and the QUIET track stays straight. With the rule the small via is not the LOUD
/// net's to lay (the places it may stand are found with the board's clearance alone): its via is the
/// full one, and the QUIET track goes round it, 0.5 mm off or more.
#[test]
fn a_net_that_a_rule_asks_more_of_lays_its_own_via_not_the_small_one() {
    let small = r#", "floors": {"via": 0.35, "drill": 0.15}"#;
    let nets = [("Q", "QUIET"), ("L", "LOUD")];
    let pads = [("Q1", "Q", 7.5, 5.5, 1.0, 0.3), ("Q2", "Q", 12.5, 5.5, 1.0, 0.3), ("L1", "L", 10.0, 2.0, 0.6, 0.6), ("L2", "L", 10.0, 8.0, 0.6, 0.6)];
    // the LOUD net's vias, each with its size, and the least air between them and the QUIET net's tracks
    let via_of = |plan: &J| -> Vec<(Vec<f64>, f64)> {
        plan.get("nets").arr().iter().find(|n| n.get("name").s() == Some("L")).map_or(Vec::new(), |n| n.get("vias").arr().iter().map(|v| (v.get("at").nums(), v.get("size").f().unwrap())).collect())
    };
    let via_air = |plan: &J| -> f64 {
        let q = pieces(plan, "Q", "F.Cu");
        via_of(plan).iter().flat_map(|(at, size)| q.iter().map(|&(a, b, half)| seg_seg_dist2(a, b, (at[0], at[1]), (at[0], at[1])).sqrt() - half - size / 2.0).collect::<Vec<_>>()).fold(f64::MAX, f64::min)
    };
    let (plan, rep) = routed(&board_on(small, CLASSES, "", &nets, &pads, &["L2"], ONE_VIA));
    assert!(rep.clean(), "{}", said(&rep));
    let v = via_of(&plan);
    assert!(v.len() == 1 && v[0].1 == 0.35 && (v[0].0[0] - 10.0).abs() < 0.11 && (v[0].0[1] - 5.0).abs() < 0.11, "{:?}", v);
    assert_eq!(crossings(&plan, "Q", 10.0), [5.5]);
    let (plan, rep) = routed(&board_on(small, CLASSES, PAIR, &nets, &pads, &["L2"], ONE_VIA));
    assert!(rep.clean(), "{}", said(&rep));
    assert_eq!(via_of(&plan), [(vec![10.0, 5.0], 0.6)]);
    assert!(via_air(&plan) >= 0.5 - TOL, "{:.4}", via_air(&plan));
}

/// A plan but for the times the run took, which no two runs share.
fn untimed(plan: &str) -> String {
    let kept: Vec<&str> = plan.lines().filter(|l| !l.contains("\"timing_s\"") && !l.trim_start().starts_with("\"passes\"")).collect();
    assert_eq!(kept.len() + 2, plan.lines().count(), "the plan's times are two lines");
    kept.join("\n")
}

/// A rule that asks no more than the nets keep already changes nothing. Scene 4's board, where with no
/// rule both nets go through the gap. With 0.2 mm between the two classes, the board's own clearance,
/// the plan is the plan with no rule to the byte, but for the times. With 0.1 mm, less than the nets keep of every net,
/// the copper is the same again and the plan says, once, that the route keeps the larger. A rule that
/// asks more is not spoken of so.
#[test]
fn a_rule_that_asks_no_more_than_the_nets_keep_changes_nothing_and_one_that_asks_less_is_said() {
    let wall = r#", "keepouts": [{"layers": ["F.Cu"], "poly": [[9.5, 0], [10.5, 0], [10.5, 4.55], [9.5, 4.55]], "forbid": ["tracks"]}, {"layers": ["F.Cu"], "poly": [[9.5, 5.45], [10.5, 5.45], [10.5, 10], [9.5, 10]], "forbid": ["tracks"]}]"#;
    let pads = [("A1", "A", 2.0, 4.4, 1.0, 0.3), ("A2", "A", 18.0, 4.4, 1.0, 0.3), ("B1", "B", 2.0, 5.6, 1.0, 0.3), ("B2", "B", 18.0, 5.6, 1.0, 0.3)];
    let nets = [("A", "QUIET"), ("B", "LOUD")];
    let rule_said = |plan: &str| -> Vec<String> {
        astar::json::parse(plan).unwrap().get("notes").arr().iter().filter(|n| n.get("kind").s() == Some("rule")).map(|n| n.get("detail").s().unwrap().to_string()).collect()
    };
    let none = plan_of(&board("", CLASSES, "", &nets, &pads, wall));
    assert!(rule_said(&none).is_empty());
    let same = plan_of(&board("", CLASSES, r#"{"a": "QUIET", "b": "LOUD", "clearance": 0.2}"#, &nets, &pads, wall));
    assert!(untimed(&same) == untimed(&none), "0.2 mm between the classes on a board of 0.2 mm: the plan is not the plan with no rule");
    let less = plan_of(&board("", CLASSES, r#"{"a": "QUIET", "b": "LOUD", "clearance": 0.1}"#, &nets, &pads, wall));
    let (a, b) = (astar::json::parse(&none).unwrap(), astar::json::parse(&less).unwrap());
    for net in ["A", "B"] {
        assert!(!pieces(&a, net, "F.Cu").is_empty() && pieces(&a, net, "F.Cu") == pieces(&b, net, "F.Cu"), "{}", net);
        assert!(vias(&a, net).is_empty() && vias(&b, net).is_empty(), "{}", net);
    }
    let said = rule_said(&less);
    assert!(said.len() == 1 && said[0].contains("between QUIET and LOUD: 0.1 mm asked, 0.2 mm kept"), "{:?}", said);
    assert!(rule_said(&plan_of(&board("", CLASSES, PAIR, &nets, &pads, wall))).is_empty());
}

/// Scene 14. A pair laid side by side whose own two nets a rule holds apart: one net QUIET and the
/// other LOUD, or both of a class HV with 0.5 mm asked between HV and itself. The pair states a gap of
/// 0.2 mm; its pads have 0.5 mm of air between them. With no rule it runs 0.2 mm apart. With the rule
/// it is laid as a pair still, 0.5 mm apart, and its two tracks have 0.5 mm of air between them from
/// end to end, the turns from the pads onto the pair's line included: the check finds nothing.
#[test]
fn the_two_halves_of_a_pair_keep_the_rule_between_their_own_classes() {
    let hv = r#"{"name": "HV"}"#;
    let pads = [("J1.1", "DP", 4.0, 5.5, 1.0, 0.4), ("J1.2", "DM", 4.0, 6.4, 1.0, 0.4), ("U1.1", "DP", 26.0, 5.5, 1.0, 0.4), ("U1.2", "DM", 26.0, 6.4, 1.0, 0.4)];
    for (classes, pairs, p, n, gap) in [(hv, "", "HV", "HV", 0.2), (CLASSES, PAIR, "QUIET", "LOUD", 0.5), (hv, r#"{"a": "HV", "b": "HV", "clearance": 0.5}"#, "HV", "HV", 0.5)] {
        let (plan, rep) = routed(&wide(board("", classes, pairs, &[("DP", p), ("DM", n)], &pads, USB)));
        assert!(rep.clean(), "{} and {}: {}", p, n, said(&rep));
        assert!(pair_said(&plan).starts_with("laid as a pair on F.Cu"), "{} and {}: {}", p, n, pair_said(&plan));
        assert!((pair_runs(&plan).1 - 0.2 - gap).abs() < 1e-6, "{} and {}: DM runs {:.4} below DP", p, n, pair_runs(&plan).1);
        let air = air_between(&plan, "DP", "DM", "F.Cu");
        assert!(air >= gap - TOL && air < gap + 1e-6, "{} and {}: {:.4} of air between the two", p, n, air);
    }
}

/// Scene 15. A rule of a class with itself, on scene 4's board: two nets of a class HV at the one gap
/// in the wall, 0.9 mm, and 0.5 mm asked between HV and HV. With no rule both go through the gap. With
/// the rule one goes through and the other round by the back, the two keep 0.5 mm on the front, and
/// the check finds nothing.
#[test]
fn a_rule_of_a_class_with_itself_is_kept_between_two_nets_of_it() {
    let wall = r#", "keepouts": [{"layers": ["F.Cu"], "poly": [[9.5, 0], [10.5, 0], [10.5, 4.55], [9.5, 4.55]], "forbid": ["tracks"]}, {"layers": ["F.Cu"], "poly": [[9.5, 5.45], [10.5, 5.45], [10.5, 10], [9.5, 10]], "forbid": ["tracks"]}]"#;
    let pads = [("A1", "A", 2.0, 4.4, 1.0, 0.3), ("A2", "A", 18.0, 4.4, 1.0, 0.3), ("B1", "B", 2.0, 5.6, 1.0, 0.3), ("B2", "B", 18.0, 5.6, 1.0, 0.3)];
    let (nets, hv) = ([("A", "HV"), ("B", "HV")], r#"{"name": "HV"}"#);
    let (plan, rep) = routed(&board("", hv, "", &nets, &pads, wall));
    assert!(rep.clean(), "{}", said(&rep));
    assert!(vias(&plan, "A").is_empty() && vias(&plan, "B").is_empty(), "both through the gap");
    let (plan, rep) = routed(&board("", hv, r#"{"a": "HV", "b": "HV", "clearance": 0.5}"#, &nets, &pads, wall));
    assert!(rep.clean(), "{}", said(&rep));
    assert!(vias(&plan, "A").is_empty() != vias(&plan, "B").is_empty(), "one of the two goes round: {:?} {:?}", vias(&plan, "A"), vias(&plan, "B"));
    assert!(air_between(&plan, "A", "B", "F.Cu") >= 0.5 - TOL, "{:.4}", air_between(&plan, "A", "B", "F.Cu"));
}

/// Scene 16. A pair of two nets of a class HV, 0.5 mm asked between HV and itself, on pads 1.0 mm by
/// 0.1 mm at a pitch of 0.66 mm, the whole turned 45 degrees and each pad drawn with a fifth point.
/// A pad of more than four points is measured by its bounding box, so these pass for pads as wide as
/// the pair's 0.2 mm track, and nothing before the last test of the two halves against each other
/// refuses them. Out of such pads the two tracks, turned onto the pair's line, would stand 0.46 mm
/// apart. With no rule the pair is laid, 0.2 mm apart. With the rule it is not laid as a pair: the
/// two nets are joined each on its own, 0.5 mm of air between them or more, and the check finds
/// nothing.
#[test]
fn a_pair_is_not_laid_where_its_halves_would_stand_nearer_at_the_pads_than_the_rule() {
    let c = std::f64::consts::FRAC_1_SQRT_2;
    // (about the middle of the four pads, to the middle of a board 30 mm square)
    let turn = |x: f64, y: f64| (15.0 + (x - 15.0) * c - (y - 5.83) * c, 15.0 + (x - 15.0) * c + (y - 5.83) * c);
    let pad = |name: &str, net: &str, x: f64, y: f64| {
        let pts: Vec<String> = [(x - 0.5, y - 0.05), (x, y - 0.05), (x + 0.5, y - 0.05), (x + 0.5, y + 0.05), (x - 0.5, y + 0.05)].iter().map(|&(px, py)| format!("[{:.9}, {:.9}]", turn(px, py).0, turn(px, py).1)).collect();
        let (part, num) = name.split_once('.').unwrap();
        format!(r#"{{"ref": "{}", "num": "{}", "net": "{}", "at": [{:.9}, {:.9}], "tht": false, "side": "F", "shape": {{"poly": [{}]}}}}"#, part, num, net, turn(x, y).0, turn(x, y).1, pts.join(", "))
    };
    let scene = |pairs: &str| {
        format!(
            r#"{{"version": 2, "stack": {{"copper": ["F.Cu", "B.Cu"]}},
               "rules": {{"track": 0.2, "clearance": 0.2, "via": 0.6, "drill": 0.3, "edge": 0.3, "hole_clearance": 0.25}},
               "classes": [{{"name": "HV"}}], "class_pairs": [{}],
               "outline": [{{"line": [0, 0, 30, 0]}}, {{"line": [30, 0, 30, 30]}}, {{"line": [30, 30, 0, 30]}}, {{"line": [0, 30, 0, 0]}}],
               "nets": [{{"name": "DP", "class": "HV"}}, {{"name": "DM", "class": "HV"}}],
               "pads": [{}, {}, {}, {}]{}}}"#,
            pairs,
            pad("J1.1", "DP", 8.0, 5.5),
            pad("J1.2", "DM", 8.0, 6.16),
            pad("U1.1", "DP", 22.0, 5.5),
            pad("U1.2", "DM", 22.0, 6.16),
            USB
        )
    };
    let (plan, rep) = routed(&scene(""));
    assert!(rep.clean(), "{}", said(&rep));
    assert!(pair_said(&plan).starts_with("laid as a pair on F.Cu"), "{}", pair_said(&plan));
    let air = air_between(&plan, "DP", "DM", "F.Cu");
    assert!(air >= 0.2 - TOL && air < 0.2 + 1e-6, "{:.4} of air between the two", air);
    let (plan, rep) = routed(&scene(r#"{"a": "HV", "b": "HV", "clearance": 0.5}"#));
    assert!(rep.clean(), "{}", said(&rep));
    assert!(pair_said(&plan).starts_with("routed as two nets, not as a pair: its two tracks side by side do not fit among the copper at its pads"), "{}", pair_said(&plan));
    assert!(air_between(&plan, "DP", "DM", "F.Cu") >= 0.5 - TOL, "{:.4}", air_between(&plan, "DP", "DM", "F.Cu"));
}
