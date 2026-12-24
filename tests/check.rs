//! astar check (src/check/): what it must call clean, and what it must catch, on a board small enough
//! to check by hand. 20 x 10 mm, two layers, track 0.2, clearance 0.2, edge 0.3, hole clearance 0.25:
//!
//!     A1 (2, 2) ......................... A2 (18, 2)     A2 goes through the board
//!     B1 (2, 6) ......................... B2 (18, 6)     a keep-out for tracks at x 8..12, y 4.5..5.2
//!     G1 (5, 8.6)          hole (10, 8.5) d 1             G has the back layer as its plane
//!                                         G2 (15, 8.6)   G2 goes through the board

use astar::check::plan::Plan;
use astar::check::{check, scene_planes, Report};
use astar::Scene;

fn scene_text(extra_net: &str) -> String {
    let sq = |x: f64, y: f64| format!("{{\"poly\": [[{}, {}], [{}, {}], [{}, {}], [{}, {}]]}}", x - 0.5, y - 0.5, x + 0.5, y - 0.5, x + 0.5, y + 0.5, x - 0.5, y + 0.5);
    let pad = |r: &str, n: &str, net: &str, x: f64, y: f64, tht: bool| format!("{{\"ref\": \"{}\", \"num\": \"{}\", \"net\": \"{}\", \"at\": [{}, {}], \"tht\": {}, \"shape\": {}}}", r, n, net, x, y, tht, sq(x, y));
    format!(
        "{{\"version\": 1, \"stack\": {{\"copper\": [\"F.Cu\", \"B.Cu\"], \"planes\": [{{\"net\": \"G\", \"layer\": \"B.Cu\"}}]}},
          \"rules\": {{\"track\": 0.2, \"clearance\": 0.2, \"via\": 0.6, \"drill\": 0.3, \"edge\": 0.3, \"hole_clearance\": 0.25}},
          \"outline\": [{{\"line\": [0, 0, 20, 0]}}, {{\"line\": [20, 0, 20, 10]}}, {{\"line\": [20, 10, 0, 10]}}, {{\"line\": [0, 10, 0, 0]}}],
          \"nets\": [{{\"name\": \"A\"}}, {{\"name\": \"B\"{}}}, {{\"name\": \"G\", \"class\": \"ground\"}}],
          \"pads\": [{}, {}, {}, {}, {}, {}],
          \"holes\": [[10, 8.5, 1.0]],
          \"keepouts\": [{{\"layers\": [\"F.Cu\"], \"poly\": [[8, 4.5], [12, 4.5], [12, 5.2], [8, 5.2]]}}]}}",
        extra_net,
        pad("RA", "1", "A", 2.0, 2.0, false),
        pad("JA", "2", "A", 18.0, 2.0, true),
        pad("RB", "1", "B", 2.0, 6.0, false),
        pad("RB", "2", "B", 18.0, 6.0, false),
        pad("CG", "1", "G", 5.0, 8.6, false),
        pad("JG", "2", "G", 15.0, 8.6, true)
    )
}

/// A track of 0.2 through these points.
fn track(layer: &str, pts: &[(f64, f64)]) -> String {
    let lines: Vec<String> = pts.windows(2).map(|w| format!("{{\"line\": [{}, {}, {}, {}]}}", w[0].0, w[0].1, w[1].0, w[1].1)).collect();
    format!("{{\"layer\": \"{}\", \"width\": 0.2, \"path\": [{}]}}", layer, lines.join(", "))
}

fn net(name: &str, tracks: &[String], vias: &[(f64, f64)]) -> String {
    let v: Vec<String> = vias.iter().map(|(x, y)| format!("{{\"at\": [{}, {}]}}", x, y)).collect();
    format!("{{\"name\": \"{}\", \"tracks\": [{}], \"vias\": [{}]}}", name, tracks.join(", "), v.join(", "))
}

const A: &[(f64, f64)] = &[(2.0, 2.0), (18.0, 2.0)];
const B: &[(f64, f64)] = &[(2.0, 6.0), (18.0, 6.0)];
/// G1 by a stub and a via into the plane; G2 goes through the board and is in the plane as it stands.
fn g() -> String {
    net("G", &[track("F.Cu", &[(5.0, 8.6), (6.5, 8.6)])], &[(6.5, 8.6)])
}

fn run_with(extra_net: &str, nets: &[String], rest: &str) -> Report {
    let text = scene_text(extra_net);
    let sc = Scene::parse(&text).expect("the scene reads");
    let planes = scene_planes(&astar::json::parse(&text).unwrap(), &sc);
    let plan = Plan::from_json(&astar::json::parse(&format!("{{\"version\": 1, \"nets\": [{}]{}}}", nets.join(", "), rest)).unwrap()).expect("the plan reads");
    check(&sc, &plan, &planes)
}

fn run(nets: &[String]) -> Report {
    run_with("", nets, "")
}

fn kinds(r: &Report) -> Vec<&'static str> {
    let mut k: Vec<&'static str> = r.findings.iter().map(|f| f.kind).collect();
    k.dedup();
    k
}

fn said(r: &Report) -> String {
    r.findings.iter().map(|f| f.to_string()).collect::<Vec<_>>().join("\n")
}

#[test]
fn a_right_plan_is_clean() {
    let r = run(&[net("A", &[track("F.Cu", A)], &[]), net("B", &[track("F.Cu", B)], &[]), g()]);
    assert!(r.clean(), "{}", said(&r));
    assert_eq!((r.nets, r.joined), (3, 3));
}

#[test]
fn a_net_without_copper_is_open_and_the_plan_is_held_to_its_word() {
    let nets = [net("A", &[track("F.Cu", A)], &[]), g()];
    let r = run(&nets);
    assert_eq!(kinds(&r), ["open-unsaid"], "{}", said(&r));
    assert!(r.findings[0].net == "B" && r.findings[0].detail.contains("[RB.1] [RB.2]"), "{}", said(&r));
    // the same copper with the plan's own word that B is left out: open, and said
    let r = run_with("", &nets, ", \"left_out\": [{\"net\": \"B\", \"reason\": \"1 of 2 pads joined\"}]");
    assert_eq!(kinds(&r), ["open"], "{}", said(&r));
}

#[test]
fn copper_must_overlap_to_join() {
    // two pieces that end half a millimetre apart
    let r = run(&[net("A", &[track("F.Cu", &[(2.0, 2.0), (9.0, 2.0)]), track("F.Cu", &[(9.5, 2.0), (18.0, 2.0)])], &[]), net("B", &[track("F.Cu", B)], &[]), g()]);
    assert_eq!(kinds(&r), ["open-unsaid"], "{}", said(&r));
    // end on end they are one
    let r = run(&[net("A", &[track("F.Cu", &[(2.0, 2.0), (9.0, 2.0)]), track("F.Cu", &[(9.0, 2.0), (18.0, 2.0)])], &[]), net("B", &[track("F.Cu", B)], &[]), g()]);
    assert!(r.clean(), "{}", said(&r));
    // a track on the back reaches a pad that goes through the board, but only through a via
    let back = [track("F.Cu", &[(2.0, 2.0), (10.0, 2.0)]), track("B.Cu", &[(10.0, 2.0), (18.0, 2.0)])];
    let r = run(&[net("A", &back, &[]), net("B", &[track("F.Cu", B)], &[]), g()]);
    assert_eq!(kinds(&r), ["open-unsaid"], "{}", said(&r));
    let r = run(&[net("A", &back, &[(10.0, 2.0)]), net("B", &[track("F.Cu", B)], &[]), g()]);
    assert!(r.clean(), "{}", said(&r));
}

#[test]
fn a_plane_joins_what_reaches_it() {
    // without its via G1 is not in the plane
    let r = run(&[net("A", &[track("F.Cu", A)], &[]), net("B", &[track("F.Cu", B)], &[]), net("G", &[track("F.Cu", &[(5.0, 8.6), (6.5, 8.6)])], &[])]);
    assert_eq!(kinds(&r), ["open-unsaid"], "{}", said(&r));
    assert_eq!(r.findings[0].net, "G");
}

#[test]
fn an_arc_is_copper() {
    // a quarter turn of radius 2 about (8, 4), from (8, 2) to (10, 4)
    let arc = "{\"layer\": \"F.Cu\", \"width\": 0.2, \"path\": [{\"line\": [2, 2, 8, 2]}, {\"arc\": [8, 2, 9.414214, 2.585786, 10, 4]}, {\"line\": [10, 4, 16, 4]}, {\"line\": [16, 4, 18, 2]}]}".to_string();
    let r = run(&[net("A", &[arc.clone()], &[]), net("B", &[track("F.Cu", B)], &[]), g()]);
    assert!(r.clean(), "{}", said(&r));
    // a stub of B along the outside of the bend, its centre line 2.3 from (8, 4): 0.1 of air to the arc
    let stub = track("F.Cu", &[(9.4263, 2.1737), (9.8263, 2.5737)]);
    let r = run(&[net("A", &[arc], &[]), net("B", &[track("F.Cu", B), stub], &[]), g()]);
    assert_eq!(kinds(&r), ["clearance"], "{}", said(&r));
    assert!(r.findings[0].detail.contains("0.1000 mm"), "{}", said(&r));
}

#[test]
fn a_short_and_a_clearance_error_are_told_apart() {
    // A run down over B1
    let r = run(&[net("A", &[track("F.Cu", A), track("F.Cu", &[(2.0, 2.0), (2.0, 6.0)])], &[]), net("B", &[track("F.Cu", B)], &[]), g()]);
    assert!(kinds(&r).contains(&"short"), "{}", said(&r));
    assert!(r.findings.iter().any(|f| f.kind == "short" && f.detail.contains("pad RB.1")), "{}", said(&r));
    // B beside A with 0.15 of air where 0.2 is asked
    let near = [(2.0, 6.0), (4.0, 6.0), (4.0, 2.35), (16.0, 2.35), (16.0, 6.0), (18.0, 6.0)];
    let r = run(&[net("A", &[track("F.Cu", A)], &[]), net("B", &[track("F.Cu", &near)], &[]), g()]);
    assert_eq!(kinds(&r), ["clearance"], "{}", said(&r));
    assert!(r.findings[0].detail.contains("0.1500 mm") && r.findings[0].detail.contains("asks 0.2000"), "{}", said(&r));
    // with 0.2 of air it is clean, and half a micron short of that still is (KiCad's own slack)
    for y in [2.4, 2.3996] {
        let ok = [(2.0, 6.0), (4.0, 6.0), (4.0, y), (16.0, y), (16.0, 6.0), (18.0, 6.0)];
        let r = run(&[net("A", &[track("F.Cu", A)], &[]), net("B", &[track("F.Cu", &ok)], &[]), g()]);
        assert!(r.clean(), "{}", said(&r));
    }
}

#[test]
fn the_larger_of_two_nets_clearances_holds() {
    // B asks 0.4 of every other net: 0.25 of air beside A is not enough, though the board's rule is 0.2
    let near = [(2.0, 6.0), (4.0, 6.0), (4.0, 2.45), (16.0, 2.45), (16.0, 6.0), (18.0, 6.0)];
    let nets = [net("A", &[track("F.Cu", A)], &[]), net("B", &[track("F.Cu", &near)], &[]), g()];
    assert!(run(&nets).clean());
    let r = run_with(", \"clearance\": 0.4", &nets, "");
    assert_eq!(kinds(&r), ["clearance"], "{}", said(&r));
    assert!(r.findings[0].detail.contains("asks 0.4000"), "{}", said(&r));
}

/// The board with two nets in classes, as scene 2 states them: Q from (2, 2) to (18, 2) and L (class
/// LOUD) from (2, 6) to (18, 6), L's track run beside Q's with 0.3 mm of air between the two (the
/// board asks 0.2). `q` is what Q's net says of its class and its own clearance.
fn classed(classes: &str, pairs: &str, q: &str) -> Report {
    ruled("", classes, pairs, q, "")
}

/// The same board with more said: `rules` is added to the board's rules, `q_pad` to each pad of Q.
fn ruled(rules: &str, classes: &str, pairs: &str, q: &str, q_pad: &str) -> Report {
    let sq = |x: f64, y: f64| format!("{{\"poly\": [[{}, {}], [{}, {}], [{}, {}], [{}, {}]]}}", x - 0.5, y - 0.5, x + 0.5, y - 0.5, x + 0.5, y + 0.5, x - 0.5, y + 0.5);
    let pad = |r: &str, net: &str, x: f64, y: f64, more: &str| format!("{{\"ref\": \"{}\", \"num\": \"1\", \"net\": \"{}\", \"at\": [{}, {}], \"tht\": false, \"shape\": {}{}}}", r, net, x, y, sq(x, y), more);
    let text = format!(
        "{{\"version\": 2, \"stack\": {{\"copper\": [\"F.Cu\", \"B.Cu\"]}},
          \"rules\": {{\"track\": 0.2, \"clearance\": 0.2, \"via\": 0.6, \"drill\": 0.3, \"edge\": 0.3, \"hole_clearance\": 0.25{}}},
          \"classes\": [{}], \"class_pairs\": [{}],
          \"outline\": [{{\"line\": [0, 0, 20, 0]}}, {{\"line\": [20, 0, 20, 10]}}, {{\"line\": [20, 10, 0, 10]}}, {{\"line\": [0, 10, 0, 0]}}],
          \"nets\": [{{\"name\": \"Q\"{}}}, {{\"name\": \"L\", \"class\": \"LOUD\"}}],
          \"pads\": [{}, {}, {}, {}]}}",
        rules,
        classes,
        pairs,
        q,
        pad("Q1", "Q", 2.0, 2.0, q_pad),
        pad("Q2", "Q", 18.0, 2.0, q_pad),
        pad("L1", "L", 2.0, 6.0, ""),
        pad("L2", "L", 18.0, 6.0, "")
    );
    let sc = Scene::parse(&text).expect("the scene reads");
    let planes = scene_planes(&astar::json::parse(&text).unwrap(), &sc);
    let beside = [(2.0, 6.0), (4.0, 6.0), (4.0, 2.5), (16.0, 2.5), (16.0, 6.0), (18.0, 6.0)];
    let nets = [net("Q", &[track("F.Cu", A)], &[]), net("L", &[track("F.Cu", &beside)], &[])];
    let plan = Plan::from_json(&astar::json::parse(&format!("{{\"version\": 1, \"nets\": [{}]}}", nets.join(", "))).unwrap()).expect("the plan reads");
    check(&sc, &plan, &planes)
}

const THREE: &str = r#"{"name": "QUIET"}, {"name": "SURGE", "clearance": 0.25}, {"name": "LOUD"}"#;
/// (the class of a net in QUIET and in SURGE, as a scene made from a board states it)
const MADE: &str = r#"{"name": "QUIET"}, {"name": "SURGE", "clearance": 0.25}, {"name": "LOUD"}, {"name": "SURGE,QUIET", "clearance": 0.25, "of": ["SURGE", "QUIET"]}"#;

/// A clearance between two classes holds between a net in the one and a net in the other, and a net
/// in several classes is in each of them: its class in the scene is made of them (`of`), and a pair
/// that names one of those holds for it, as KiCad's `A.NetClass == 'X'` is true of such a net.
#[test]
fn a_class_pair_holds_for_a_net_in_several_classes() {
    let pair = r#"{"a": "QUIET", "b": "LOUD", "clearance": 0.5}"#;
    let asks = |r: &Report, mm: &str| {
        assert_eq!(kinds(r), ["clearance"], "{}", said(r));
        assert!(r.findings[0].detail.contains(mm), "{}", said(r));
    };
    // no pair: 0.3 mm of air is more than either net asks
    let r = classed(MADE, "", r#", "class": "SURGE,QUIET""#);
    assert!(r.clean(), "{}", said(&r));
    // the pair, and the net in QUIET alone
    asks(&classed(THREE, pair, r#", "class": "QUIET""#), "the rule between the classes QUIET and LOUD asks 0.5000");
    // the net in QUIET and in SURGE
    asks(&classed(MADE, pair, r#", "class": "SURGE,QUIET""#), "the rule between the classes QUIET and LOUD asks 0.5000");
    // and with its class's clearance as its own, as a scene made from a board gives it one
    asks(&classed(MADE, pair, r#", "class": "SURGE,QUIET", "clearance": 0.25"#), "the rule between the classes QUIET and LOUD asks 0.5000");
    // the pair the other way round, and a pair that names no class of the net
    asks(&classed(MADE, r#"{"a": "LOUD", "b": "SURGE", "clearance": 0.5}"#, r#", "class": "SURGE,QUIET""#), "the rule between the classes LOUD and SURGE asks 0.5000");
    let r = classed(MADE, r#"{"a": "LOUD", "b": "SURGE", "clearance": 0.5}"#, r#", "class": "QUIET""#);
    assert!(r.clean(), "{}", said(&r));
}

/// Of several pairs that name a class of each net the last in the list holds, and it holds larger or
/// smaller than a class's clearance or a net's own: KiCad's order, where of the custom rules that
/// match the last in the file replaces what the classes ask.
#[test]
fn the_last_of_several_class_pairs_holds() {
    let (wide, fine) = (r#"{"a": "QUIET", "b": "LOUD", "clearance": 0.5}"#, r#"{"a": "LOUD", "b": "SURGE", "clearance": 0.25}"#);
    let q = r#", "class": "SURGE,QUIET""#;
    let r = classed(MADE, &format!("{}, {}", wide, fine), q);
    assert!(r.clean(), "{}", said(&r));
    let r = classed(MADE, &format!("{}, {}", fine, wide), q);
    assert_eq!(kinds(&r), ["clearance"], "{}", said(&r));
    assert!(r.findings[0].detail.contains("asks 0.5000"), "{}", said(&r));
    // a net that asks 0.4 of every other net, and a pair that asks 0.25 of these two
    let own = r#", "class": "SURGE,QUIET", "clearance": 0.4"#;
    let r = classed(MADE, "", own);
    assert_eq!(kinds(&r), ["clearance"], "{}", said(&r));
    assert!(r.findings[0].detail.contains("; the rule asks 0.4000"), "{}", said(&r));
    let r = classed(MADE, fine, own);
    assert!(r.clean(), "{}", said(&r));
}

/// A layer's own clearance and a pair: of the two, the later in the board's rules file holds, larger
/// or smaller, and a pair says on which layers it is the later (`over`). Where it does not say so
/// the layer's rule holds, and a finding there is the layer's: it names no classes.
#[test]
fn a_pair_holds_over_a_layers_rule_only_where_it_says_so() {
    let q = r#", "class": "QUIET""#;
    let layer = |mm: f64| format!(r#", "layers": [{{"layer": "F.Cu", "clearance": {}}}]"#, mm);
    let pair = |mm: f64, over: &str| format!(r#"{{"a": "QUIET", "b": "LOUD", "clearance": {}{}}}"#, mm, over);
    let asks = |r: &Report, said_as: &str| {
        assert_eq!(kinds(r), ["clearance"], "{}", said(r));
        assert!(r.findings[0].detail.contains(said_as), "{}", said(r));
    };
    // the layer asks 0.25 and the pair does not say it holds over it: 0.3 mm of air is enough
    let r = ruled(&layer(0.25), THREE, &pair(0.5, ""), q, "");
    assert!(r.clean(), "{}", said(&r));
    // the layer asks 0.4, or what the pair asks: the finding is the layer's
    asks(&ruled(&layer(0.4), THREE, &pair(0.5, ""), q, ""), "; the rule asks 0.4000");
    asks(&ruled(&layer(0.5), THREE, &pair(0.5, ""), q, ""), "; the rule asks 0.5000");
    // a pair that holds over another layer's rule: the same
    asks(&ruled(&layer(0.4), THREE, &pair(0.5, r#", "over": ["B.Cu"]"#), q, ""), "; the rule asks 0.4000");
    // the pair over this layer's rule: the pair's, where it is larger than the layer's
    asks(&ruled(&layer(0.25), THREE, &pair(0.5, r#", "over": ["F.Cu"]"#), q, ""), "the rule between the classes QUIET and LOUD asks 0.5000");
    // and where it is smaller
    let r = ruled(&layer(0.4), THREE, &pair(0.25, r#", "over": ["F.Cu"]"#), q, "");
    assert!(r.clean(), "{}", said(&r));
}

/// A pad's own clearance is asked beside the rule between the two nets, the larger of the two, and a
/// finding by it is the pad's: it names no classes, though a pair holds between the two nets.
#[test]
fn a_pads_own_clearance_is_not_the_pairs_finding() {
    let (q, pair) = (r#", "class": "QUIET""#, r#"{"a": "QUIET", "b": "LOUD", "clearance": 0.5}"#);
    // L's track is 1.4 mm from each pad of Q and 0.3 mm from Q's track: each pad asks 1.5 of it
    let r = ruled("", THREE, pair, q, r#", "clearance": 1.5"#);
    assert_eq!((kinds(&r), r.findings.len()), (vec!["clearance"], 3), "{}", said(&r));
    for pad in ["pad Q1.1", "pad Q2.1"] {
        let f: Vec<&str> = r.findings.iter().map(|f| f.detail.as_str()).filter(|d| d.contains(pad)).collect();
        assert!(f.len() == 1 && f[0].contains("is 1.4000 mm from") && f[0].ends_with("; the rule asks 1.5000"), "{}", said(&r));
    }
    let f: Vec<&str> = r.findings.iter().map(|f| f.detail.as_str()).filter(|d| !d.contains("pad Q")).collect();
    assert!(f.len() == 1 && f[0].contains("is 0.3000 mm from") && f[0].ends_with("; the rule between the classes QUIET and LOUD asks 0.5000"), "{}", said(&r));
    // a pad that asks less than its 1.4 mm of air adds no finding: the tracks' alone, the pair's
    let r = ruled("", THREE, pair, q, r#", "clearance": 1.3"#);
    assert_eq!((kinds(&r), r.findings.len()), (vec!["clearance"], 1), "{}", said(&r));
    assert!(r.findings[0].detail.ends_with("; the rule between the classes QUIET and LOUD asks 0.5000"), "{}", said(&r));
}

#[test]
fn holes_the_edge_keep_outs_and_the_outside() {
    let a = net("A", &[track("F.Cu", A)], &[]);
    // B round by the hole: 0.1 from it where 0.25 is asked
    let r = run(&[a.clone(), net("B", &[track("F.Cu", &[(2.0, 6.0), (2.0, 7.8), (18.0, 7.8), (18.0, 6.0)])], &[]), g()]);
    assert!(r.findings.iter().any(|f| f.kind == "hole" && f.detail.contains("0.1000 mm from a hole")), "{}", said(&r));
    // A along the edge with 0.2 to it where 0.3 is asked
    let r = run(&[net("A", &[track("F.Cu", &[(2.0, 2.0), (2.0, 0.3), (18.0, 0.3), (18.0, 2.0)])], &[]), net("B", &[track("F.Cu", B)], &[]), g()]);
    assert_eq!(kinds(&r), ["edge"], "{}", said(&r));
    // A through the keep-out
    let r = run(&[net("A", &[track("F.Cu", &[(2.0, 2.0), (6.0, 2.0), (6.0, 5.0), (14.0, 5.0), (14.0, 2.0), (18.0, 2.0)])], &[]), net("B", &[track("F.Cu", B)], &[]), g()]);
    assert_eq!(kinds(&r), ["keepout"], "{}", said(&r));
    // a via of G off the board
    let r = run(&[a.clone(), net("B", &[track("F.Cu", B)], &[]), net("G", &[track("F.Cu", &[(5.0, 8.6), (6.5, 8.6)])], &[(6.5, 8.6), (25.0, 5.0)])]);
    assert_eq!(kinds(&r), ["outside"], "{}", said(&r));
    // a via's hole too near another net's copper: hole 0.3, so 0.15 + 0.25 from its centre is asked
    let r = run(&[a, net("B", &[track("F.Cu", B)], &[]), net("G", &[track("F.Cu", &[(5.0, 8.6), (6.5, 8.6)])], &[(6.5, 8.6), (10.0, 6.4)])]);
    assert!(r.findings.iter().any(|f| f.kind == "hole" && f.detail.contains("the hole of a via of G")), "{}", said(&r));
}

#[test]
fn a_plan_that_does_not_fit_the_scene() {
    let r = run(&[net("A", &[track("In7.Cu", A)], &[]), net("B", &[track("F.Cu", B)], &[]), g(), net("NOPE", &[track("F.Cu", &[(4.0, 4.0), (5.0, 4.0)])], &[])]);
    let k = kinds(&r);
    assert!(k.contains(&"plan") && k.contains(&"open-unsaid"), "{}", said(&r));
    assert_eq!(r.findings.iter().filter(|f| f.kind == "plan").count(), 2, "{}", said(&r));
}

/// A run checks the plan it wrote before it reports. A net the plan itself says is open is no fault;
/// copper that breaks a rule is, and so is a net called joined that is not.
#[test]
fn a_run_finds_fault_with_its_own_plan() {
    let text = scene_text("");
    let sc = Scene::parse(&text).unwrap();
    let scene_json = astar::json::parse(&text).unwrap();
    let plan = |nets: &[String], rest: &str| format!("{{\"version\": 1, \"nets\": [{}]{}}}", nets.join(", "), rest);
    // right
    let (said, faults) = astar::check::of_run(&scene_json, &sc, &plan(&[net("A", &[track("F.Cu", A)], &[]), net("B", &[track("F.Cu", B)], &[]), g()], ""));
    assert_eq!((said.len(), faults), (0, 0), "{:?}", said);
    // B left out and said so: open, and no fault
    let (said, faults) = astar::check::of_run(&scene_json, &sc, &plan(&[net("A", &[track("F.Cu", A)], &[]), g()], ", \"left_out\": [{\"net\": \"B\"}]"));
    assert_eq!((said.len(), faults), (0, 0), "{:?}", said);
    // B left out and not said; and A laid across B
    let (_, faults) = astar::check::of_run(&scene_json, &sc, &plan(&[net("A", &[track("F.Cu", A)], &[]), g()], ""));
    assert_eq!(faults, 1);
    // (counted by kind, as a move says them of a level its own check fails)
    assert_eq!(astar::check::of_run_by_kind(&scene_json, &sc, &plan(&[net("A", &[track("F.Cu", A)], &[]), g()], "")).2, "1 open-unsaid");
    let (said, faults) = astar::check::of_run(&scene_json, &sc, &plan(&[net("A", &[track("F.Cu", &[(2.0, 2.0), (18.0, 6.0)])], &[]), net("B", &[track("F.Cu", B)], &[]), g()], ""));
    assert!(faults >= 1 && said[0].contains("ITS OWN CHECK FINDS FAULT") && said.iter().any(|l| l.contains("short")), "{:?}", said);
}

/// Plans kept as they were written, each with what the check must find in it: `NAME.scene.json`,
/// `NAME.plan.json` and `NAME.expect` (one kind a line) in tests/fixtures/check/.
#[test]
fn the_kept_plans() {
    let dir = format!("{}/tests/fixtures/check", env!("CARGO_MANIFEST_DIR"));
    let mut n = 0;
    let mut names: Vec<String> = std::fs::read_dir(&dir).expect("tests/fixtures/check").filter_map(|e| e.ok()).filter_map(|e| e.file_name().to_str().and_then(|s| s.strip_suffix(".expect")).map(|s| s.to_string())).collect();
    names.sort();
    for name in names {
        let text = std::fs::read_to_string(format!("{}/{}.scene.json", dir, name)).unwrap();
        let sc = Scene::parse(&text).unwrap();
        let planes = scene_planes(&astar::json::parse(&text).unwrap(), &sc);
        let plan = Plan::load(&format!("{}/{}.plan.json", dir, name)).unwrap();
        let r = check(&sc, &plan, &planes);
        let mut got: Vec<&str> = r.findings.iter().map(|f| f.kind).collect();
        got.sort();
        got.dedup();
        let want = std::fs::read_to_string(format!("{}/{}.expect", dir, name)).unwrap();
        let mut want: Vec<&str> = want.lines().map(|l| l.trim()).filter(|l| !l.is_empty() && !l.starts_with('#')).collect();
        want.sort();
        assert_eq!(got, want, "{}: {}", name, said(&r));
        n += 1;
    }
    assert!(n >= 2, "no kept plans in {}", dir);
}

/// A track of the given width through these points.
fn track_of(width: f64, pts: &[(f64, f64)]) -> String {
    track("F.Cu", pts).replace("\"width\": 0.2", &format!("\"width\": {}", width))
}

#[test]
fn a_net_narrower_than_it_asks_away_from_its_pads_is_named() {
    // B asks 0.4 mm. The plan says a stub reaches 2.5 mm from a pad
    let wide = ", \"width\": 0.4";
    let rest = ", \"stub\": 2.5";
    let others = || [net("A", &[track("F.Cu", A)], &[]), g()];
    let with = |b: String| {
        let [a, g] = others();
        run_with(wide, &[a, b, g], rest)
    };
    // narrow at both pads and at its width between: stubs, and clean
    let stubs = [track_of(0.2, &[(2.0, 6.0), (4.0, 6.0)]), track_of(0.4, &[(4.0, 6.0), (16.0, 6.0)]), track_of(0.2, &[(16.0, 6.0), (18.0, 6.0)])];
    let r = with(net("B", &stubs, &[]));
    assert!(r.clean(), "{}", said(&r));
    // at its width from the pads and narrow in the middle of the run: a width, with the net, the layer and
    // the place furthest from a pad
    let neck = [track_of(0.4, &[(2.0, 6.0), (9.0, 6.0)]), track_of(0.2, &[(9.0, 6.0), (11.0, 6.0)]), track_of(0.4, &[(11.0, 6.0), (18.0, 6.0)])];
    let r = with(net("B", &neck, &[]));
    assert_eq!(kinds(&r), ["width"], "{}", said(&r));
    let f = &r.findings[0];
    assert!(f.net == "B" && f.layer == "F.Cu" && f.detail.contains("the net asks 0.4 mm") && f.detail.contains("within 2.5 mm of a pad"), "{}", said(&r));
    let at = f.at.unwrap();
    assert!((9.0..=11.0).contains(&at.0) && (at.1 - 6.0).abs() < 1e-9, "{:?}", at);
    // narrow all the way is no stub either
    let r = with(net("B", &[track_of(0.2, B)], &[]));
    assert_eq!(kinds(&r), ["width"], "{}", said(&r));
    // a plan that names no stub reach is not held to one (a plan another router wrote)
    let [a, g] = others();
    let r = run_with(wide, &[a, net("B", &neck, &[]), g], "");
    assert!(r.clean(), "{}", said(&r));
}
