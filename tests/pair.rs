//! A differential pair: two nets laid side by side between the two parts both have a pad on.
//!
//! The scene is one 30 x 12 mm board of two layers with a connector's two pads at the left and a chip's
//! two at the right, DP above DM at both.

use astar::json::J;
use astar::{route, Cfg, Scene};

fn scene() -> J {
    astar::json::parse(&std::fs::read_to_string(format!("{}/tests/scenes/pair.json", env!("CARGO_MANIFEST_DIR"))).unwrap()).unwrap()
}

fn plan(j: &J, cfg: &Cfg) -> J {
    let routed = route(Scene::from_json(j).unwrap(), cfg).unwrap();
    assert!(routed.open_nets().is_empty());
    astar::json::parse(&routed.plan()).unwrap()
}

/// Every straight piece of a net's tracks: (x0, y0, x1, y1).
fn lines(plan: &J, net: &str) -> Vec<Vec<f64>> {
    let n = plan.get("nets").arr().iter().find(|n| n.get("name").s() == Some(net)).unwrap();
    n.get("tracks").arr().iter().flat_map(|t| t.get("path").arr().to_vec()).filter(|s| !s.get("line").arr().is_empty()).map(|s| s.get("line").nums()).collect()
}

fn said(plan: &J) -> String {
    plan.get("notes").arr().iter().find(|n| n.get("kind").s() == Some("pair")).map(|n| n.get("detail").s().unwrap().to_string()).unwrap_or_default()
}

#[test]
fn a_pair_runs_side_by_side_at_its_gap_and_both_nets_are_joined() {
    let p = plan(&scene(), &Cfg::default());
    assert!(said(&p).starts_with("laid as a pair on F.Cu"), "{}", said(&p));
    // the long piece of each net lies along the board, and the two are width + gap apart, middle to middle
    let long = |net: &str| lines(&p, net).into_iter().max_by(|a, b| (a[2] - a[0]).abs().total_cmp(&(b[2] - b[0]).abs())).unwrap();
    let (a, b) = (long("DP"), long("DM"));
    assert!((a[2] - a[0]).abs() > 15.0 && (b[2] - b[0]).abs() > 15.0, "{:?} {:?}", a, b);
    assert!(a[1] == a[3] && b[1] == b[3], "{:?} {:?}", a, b);
    assert!(((b[1] - a[1]) - 0.4).abs() < 1e-6, "DM runs 0.4 mm below DP: {:?} {:?}", a, b);
    // no via: the pair stays on its pads' layer
    assert!(p.get("nets").arr().iter().all(|n| n.get("vias").arr().is_empty()));
}

#[test]
fn a_pair_whose_pads_lie_the_other_way_round_at_one_end_comes_to_them_from_their_other_side_each_track_on_its_own_pad() {
    let mut j = scene();
    let J::Obj(top) = &mut j else { panic!() };
    let J::Arr(pads) = &mut top.iter_mut().find(|(k, _)| k == "pads").unwrap().1 else { panic!() };
    for q in pads.iter_mut().filter(|q| q.get("ref").s() == Some("U1")) {
        let other = if q.get("net").s() == Some("DP") { "DM" } else { "DP" };
        let J::Obj(o) = q else { panic!() };
        o.iter_mut().find(|(k, _)| k == "net").unwrap().1 = J::Str(other.into());
    }
    // (U1's two pads are level with its middle: a pair may leave them to either side, and the side where
    // the two tracks come in pin order is the far one. Before the pair ran pad to pad this was two nets.)
    let p = plan(&j, &Cfg::default());
    assert!(said(&p).starts_with("laid as a pair on F.Cu"), "{}", said(&p));
    assert!(p.get("nets").arr().iter().all(|n| n.get("vias").arr().is_empty()));
    // each net is one track from its pad to its pad: a line of it starts or ends on each of its pads
    let pads = j.get("pads").arr().to_vec();
    for net in ["DP", "DM"] {
        for q in pads.iter().filter(|q| q.get("net").s() == Some(net)) {
            let at = q.get("at").nums();
            assert!(lines(&p, net).iter().any(|l| ((l[0] - at[0]).abs() < 1e-6 && (l[1] - at[1]).abs() < 1e-6) || ((l[2] - at[0]).abs() < 1e-6 && (l[3] - at[1]).abs() < 1e-6)), "{} has no track end on its pad at {:?}", net, at);
        }
    }
}

#[test]
fn skipping_the_pairs_routes_them_as_plain_nets_and_says_nothing() {
    let cfg = Cfg { skip: vec!["pairs".into()], ..Cfg::default() };
    let p = plan(&scene(), &cfg);
    assert_eq!(said(&p), "");
}

#[test]
fn a_pair_the_board_carries_track_of_is_not_laid_again() {
    // the board as a first run left it: the plan's tracks written back as the scene's old copper
    let j = scene();
    let first = plan(&j, &Cfg::default());
    let mut tracks = Vec::new();
    for n in first.get("nets").arr() {
        for t in n.get("tracks").arr() {
            tracks.push(format!(r#"{{"net": "{}", "layer": "{}", "width": {}, "path": {}}}"#, n.get("name").s().unwrap(), t.get("layer").s().unwrap(), t.get("width").f().unwrap(), astar::json::write(t.get("path"))));
        }
    }
    assert!(tracks.len() >= 2);
    let text = astar::json::write(&j);
    let text = format!("{}, \"copper\": {{\"tracks\": [{}]}}}}", text.trim_end().trim_end_matches('}'), tracks.join(", "));
    let again = plan(&astar::json::parse(&text).unwrap(), &Cfg::default());
    assert!(again.get("nets").arr().iter().all(|n| n.get("tracks").arr().is_empty()), "nothing is left to lay");
    assert!(said(&again).contains("carries track of it already"), "{}", said(&again));
}

/// A pair whose two tracks the board itself leaves no way says whose copper is there: the nets with
/// track that stays on the rim of what the two tracks can reach. A and B are each a track the board
/// came with, end to end across the board between the pair's two parts, with no room for the two
/// tracks between them or past their ends: the pair is routed as two nets, and its line names A
/// and B.
#[test]
fn a_pair_shut_in_by_track_that_stays_says_whose_track() {
    let text = std::fs::read_to_string(format!("{}/tests/scenes/pair.json", env!("CARGO_MANIFEST_DIR"))).unwrap();
    let pad = |r: &str, net: &str, x: f64, y: f64| {
        format!(r#"{{"ref": "{}", "num": "1", "net": "{}", "at": [{}, {}], "fp": [{}, {}], "size": [0.4, 0.4], "tht": false, "shape": {{"poly": [[{}, {}], [{}, {}], [{}, {}], [{}, {}]], "r": 0}}}}"#, r, net, x, y, x, y, x - 0.2, y - 0.2, x + 0.2, y - 0.2, x + 0.2, y + 0.2, x - 0.2, y + 0.2)
    };
    let pads = [pad("A1", "A", 15.0, 0.6), pad("A2", "A", 15.0, 5.7), pad("B1", "B", 15.0, 6.3), pad("B2", "B", 15.0, 11.4)].join(", ");
    let more = text.replacen("\"pads\": [", &format!("\"pads\": [{}, ", pads), 1).replacen("\"nets\": [", "\"nets\": [{\"name\": \"A\", \"role\": \"signal\"}, {\"name\": \"B\", \"role\": \"signal\"}, ", 1);
    assert!(more.len() > text.len() + pads.len());
    let track = |net: &str, y0: f64, y1: f64| format!(r#"{{"net": "{}", "layer": "F.Cu", "width": 0.2, "path": [{{"line": [15, {}, 15, {}]}}]}}"#, net, y0, y1);
    let walled = format!("{}, \"copper\": {{\"tracks\": [{}, {}]}}}}", more.trim_end().trim_end_matches('}'), track("A", 0.6, 5.7), track("B", 6.3, 11.4));
    let p = plan(&astar::json::parse(&walled).unwrap(), &Cfg::default());
    let line = said(&p);
    let head = "routed as two nets, not as a pair: the two tracks side by side find no way on F.Cu from its pads to its pads: what stays on the board leaves them none, with track or a via of ";
    assert!(line.starts_with(head) && ["A, B on the rim of what they can reach", "B, A on the rim of what they can reach"].contains(&&line[head.len()..]), "{}", line);
}

/// The pair's own two nets are never among the nets named. The wall here is pads alone, of nets
/// with no track, and in it stands a via of DP that the board came with: on the rim, and the
/// pair's own. The pair is routed as two nets, and its line names no net.
#[test]
fn a_pair_the_board_leaves_no_way_does_not_name_its_own_nets() {
    let text = std::fs::read_to_string(format!("{}/tests/scenes/pair.json", env!("CARGO_MANIFEST_DIR"))).unwrap();
    let pad = |k: usize, y: f64| {
        format!(r#"{{"ref": "K{}", "num": "1", "net": "K{}", "at": [15, {}], "fp": [15, {}], "size": [0.4, 0.4], "tht": false, "shape": {{"poly": [[14.8, {}], [15.2, {}], [15.2, {}], [14.8, {}]], "r": 0}}}}"#, k, k, y, y, y - 0.2, y - 0.2, y + 0.2, y + 0.2)
    };
    // (a pad every 0.6 mm down the board, and the via in the place of one)
    let ys: Vec<(usize, f64)> = (0..19).filter(|&k| k != 4).map(|k| (k, 0.6 + 0.6 * k as f64)).collect();
    let pads = ys.iter().map(|&(k, y)| pad(k, y)).collect::<Vec<_>>().join(", ");
    let nets = ys.iter().map(|&(k, _)| format!(r#"{{"name": "K{}", "role": "signal"}}"#, k)).collect::<Vec<_>>().join(", ");
    let more = text.replacen("\"pads\": [", &format!("\"pads\": [{}, ", pads), 1).replacen("\"nets\": [", &format!("\"nets\": [{}, ", nets), 1);
    assert!(more.len() > text.len() + pads.len() + nets.len());
    let walled = format!("{}, \"copper\": {{\"vias\": [{{\"net\": \"DP\", \"at\": [15, 3], \"size\": 0.5, \"drill\": 0.3}}]}}}}", more.trim_end().trim_end_matches('}'));
    let p = plan(&astar::json::parse(&walled).unwrap(), &Cfg::default());
    assert_eq!(said(&p), "routed as two nets, not as a pair: the two tracks side by side find no way on F.Cu from its pads to its pads");
}

#[test]
fn a_pair_whose_nets_share_one_part_runs_from_its_pins_to_the_two_pads_its_legs_end_on() {
    // U1's two pads become the pads of two parts, C1 and C2: the nets share J1 alone. Before, this was two
    // nets ("share fewer than two parts").
    let mut j = scene();
    let J::Obj(top) = &mut j else { panic!() };
    let J::Arr(pads) = &mut top.iter_mut().find(|(k, _)| k == "pads").unwrap().1 else { panic!() };
    for q in pads.iter_mut().filter(|q| q.get("ref").s() == Some("U1")) {
        let name = if q.get("net").s() == Some("DP") { "C1" } else { "C2" };
        let J::Obj(o) = q else { panic!() };
        o.iter_mut().find(|(k, _)| k == "ref").unwrap().1 = J::Str(name.into());
    }
    let p = plan(&j, &Cfg::default());
    assert!(said(&p).starts_with("laid as a pair on F.Cu") && said(&p).contains("to the pads of C1 and C2"), "{}", said(&p));
}

/// A pair's run keeps the pair's width where its nets' own track is wider. DP and DM are 0.3 mm
/// nets, the pair 0.2 mm wide and 0.2 mm apart: the run is no stub to be drawn as wide as there is
/// room for, and its two tracks are laid at the pair's width with the pair's gap between them.
#[test]
fn a_pairs_run_keeps_the_pairs_width_where_its_nets_track_is_wider() {
    let text = std::fs::read_to_string(format!("{}/tests/scenes/pair.json", env!("CARGO_MANIFEST_DIR"))).unwrap();
    let wide = text.replace("\"role\": \"signal\"", "\"role\": \"signal\", \"width\": 0.3");
    assert!(wide != text);
    let p = plan(&astar::json::parse(&wide).unwrap(), &Cfg::default());
    assert!(said(&p).starts_with("laid as a pair on F.Cu"), "{}", said(&p));
    let run = |net: &str| -> (f64, Vec<f64>) {
        let n = p.get("nets").arr().iter().find(|n| n.get("name").s() == Some(net)).unwrap();
        n.get("tracks")
            .arr()
            .iter()
            .flat_map(|t| t.get("path").arr().iter().filter(|s| !s.get("line").arr().is_empty()).map(|s| (t.get("width").f_or(0.0), s.get("line").nums())).collect::<Vec<_>>())
            .max_by(|a, b| (a.1[2] - a.1[0]).abs().total_cmp(&(b.1[2] - b.1[0]).abs()))
            .unwrap()
    };
    let (a, b) = (run("DP"), run("DM"));
    assert!((a.1[2] - a.1[0]).abs() > 15.0 && (b.1[2] - b.1[0]).abs() > 15.0, "{:?} {:?}", a, b);
    assert_eq!((a.0, b.0), (0.2, 0.2), "the run's two tracks are the pair's width");
    assert!(((b.1[1] - a.1[1]) - 0.4).abs() < 1e-6, "DM runs 0.4 mm below DP: {:?} {:?}", a, b);
}
