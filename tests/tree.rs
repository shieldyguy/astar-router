//! A net's copper is a tree: a stated pair's own track is laid only where no copper that stands joins
//! its two pads already (`Router::joined`, and in a net's job the tracks of the pairs laid before it).

use astar::scene::{Forbid, Keepout, OldTrack, OldVia, PathPiece};
use astar::{route, Cfg, Routed, Scene};

fn pad(r: &str, net: &str, x: f64, y: f64) -> String {
    let h = 0.3;
    format!(
        r#"{{"ref": "{r}", "num": "1", "net": "{net}", "at": [{x}, {y}], "fp": [{x}, {y}], "size": [0.6, 0.6], "tht": false, "shape": {{"poly": [[{}, {}], [{}, {}], [{}, {}], [{}, {}]], "r": 0}}}}"#,
        x - h, y - h, x + h, y - h, x + h, y + h, x - h, y + h
    )
}

/// 12 x 10 mm, two layers, one net N. `one_layer`: the bottom is kept out.
fn scene(pads: &[String], one_layer: bool) -> Scene {
    let keep = if one_layer { r#"{"layers": ["B.Cu"], "poly": [[0, 0], [12, 0], [12, 10], [0, 10]], "forbid": ["tracks", "vias"]}"# } else { "" };
    let text = format!(
        r#"{{"version": 2, "units": "mm", "stack": {{"copper": ["F.Cu", "B.Cu"]}},
 "outline": [{{"line": [0, 0, 12, 0]}}, {{"line": [12, 0, 12, 10]}}, {{"line": [12, 10, 0, 10]}}, {{"line": [0, 10, 0, 0]}}],
 "rules": {{"track": 0.2, "clearance": 0.2, "via": 0.6, "drill": 0.3, "edge": 0.3, "hole_clearance": 0.25}},
 "nets": [{{"name": "N"}}],
 "pads": [{}],
 "keepouts": [{}],
 "copper": {{"tracks": [], "vias": [], "zones": []}}}}"#,
        pads.join(", "),
        keep
    );
    Scene::from_json(&astar::json::parse(&text).unwrap()).unwrap()
}

fn near(v: &[(&str, &str)]) -> Vec<(String, String)> {
    v.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect()
}

/// The net's new copper: every piece as (x0, y0, x1, y1), and how many vias.
fn copper(r: &Routed) -> (Vec<[f64; 4]>, usize) {
    let p = astar::json::parse(&r.plan()).unwrap();
    let mut pieces = Vec::new();
    let Some(n) = p.get("nets").arr().iter().find(|n| n.get("name").s() == Some("N")) else { return (pieces, 0) };
    for t in n.get("tracks").arr() {
        for s in t.get("path").arr() {
            let v = if s.get("line").arr().is_empty() { s.get("arc").nums() } else { s.get("line").nums() };
            pieces.push([v[0], v[1], v[v.len() - 2], v[v.len() - 1]]);
        }
    }
    (pieces, n.get("vias").arr().len())
}

fn track(net: u16, layer: usize, a: (f64, f64), b: (f64, f64)) -> OldTrack {
    OldTrack { net, layer, width: 0.2, path: vec![PathPiece::Line([a.0, a.1, b.0, b.1])], locked: false, drawn: false }
}

fn via(net: u16, at: (f64, f64)) -> OldVia {
    OldVia { net, x: at.0, y: at.1, size: 0.6, drill: 0.3, span: None, locked: false }
}

#[test]
fn a_pad_an_earlier_pairs_track_lies_on_gets_no_second_track_to_its_mate() {
    // U, D and T in a column, C beside it between D and T. U stands by T, C by T, D by C. U's track
    // to T runs down the column through D's pad, and C's goes to T: D is joined to C by those two, and
    // its own track to C would close a loop of the three.
    let pads = [pad("U", "N", 5.0, 2.0), pad("D", "N", 5.0, 4.0), pad("T", "N", 5.0, 7.0), pad("C", "N", 6.3, 5.6)];
    let cfg = Cfg { near: near(&[("U.1", "T.1"), ("C.1", "T.1"), ("D.1", "C.1")]), radius_mm: 0.0, ..Cfg::default() };
    let r = route(scene(&pads, true), &cfg).unwrap();
    assert!(r.open_nets().is_empty(), "{:?}", r.lines(false));
    let (pieces, vias) = copper(&r);
    assert_eq!(vias, 0);
    // (the column once, as the two tracks it is, one from U and one to T that end in D, and C's to T:
    // nothing from D to C, and nothing laid along the column again)
    let mut column: Vec<(f64, f64)> = pieces.iter().filter(|s| (s[0] - 5.0).abs() < 1e-6 && (s[2] - 5.0).abs() < 1e-6).map(|s| (s[1].min(s[3]), s[1].max(s[3]))).collect();
    column.sort_by(|a, b| a.partial_cmp(b).unwrap());
    assert!(column.len() == 2 && (column[0].0 - 2.0).abs() < 1e-6 && (column[0].1 - 4.0).abs() < 1e-6 && (column[1].0 - 4.0).abs() < 1e-6 && (column[1].1 - 7.0).abs() < 1e-6, "{:?}", pieces);
    let mm: f64 = pieces.iter().map(|s| (s[2] - s[0]).hypot(s[3] - s[1])).sum();
    assert!(mm < 7.2, "{} mm: {:?}", mm, pieces);
}

#[test]
fn a_pair_old_copper_joins_the_long_way_is_laid_no_track_and_a_read_notes_its_room() {
    // A and B, 2 mm apart on the front, A stated to stand by B. The board came with them joined round
    // the back: a track from each to a via, and a track between the vias on the bottom. A track from A
    // straight to B would be a second way between them.
    let board = || {
        let mut sc = scene(&[pad("A", "N", 4.0, 4.0), pad("B", "N", 6.0, 4.0)], false);
        sc.copper.tracks.push(track(1, 0, (4.0, 4.0), (2.0, 4.0)));
        sc.copper.tracks.push(track(1, 0, (6.0, 4.0), (8.0, 4.0)));
        sc.copper.tracks.push(track(1, 1, (2.0, 4.0), (2.0, 6.0)));
        sc.copper.tracks.push(track(1, 1, (2.0, 6.0), (8.0, 6.0)));
        sc.copper.tracks.push(track(1, 1, (8.0, 6.0), (8.0, 4.0)));
        sc.copper.vias.push(via(1, (2.0, 4.0)));
        sc.copper.vias.push(via(1, (8.0, 4.0)));
        sc
    };
    assert_eq!(board().nets[1].name, "N");
    let pair = near(&[("A.1", "B.1")]);
    let r = route(board(), &Cfg { near: pair.clone(), ..Cfg::default() }).unwrap();
    assert!(r.open_nets().is_empty());
    assert_eq!(copper(&r), (Vec::new(), 0));
    assert!(r.router.room.is_empty());
    // a caller that says where copper changed has the pair looked at there: it has room, and is laid none
    let at = |name: &str| r.router.sc.pads.iter().position(|p| p.ref_ == name).unwrap();
    let (a, b) = (at("A"), at("B"));
    let r = route(board(), &Cfg { near: pair.clone(), pairs_at: Some(vec![(3.0, 3.0, 7.0, 5.0)]), ..Cfg::default() }).unwrap();
    assert_eq!(copper(&r), (Vec::new(), 0));
    assert_eq!(r.router.room, vec![(a, b)]);
    // and not where nothing changed
    let r = route(board(), &Cfg { near: pair, pairs_at: Some(vec![(9.0, 8.0, 11.0, 9.0)]), ..Cfg::default() }).unwrap();
    assert_eq!(copper(&r), (Vec::new(), 0));
    assert!(r.router.room.is_empty());
}

#[test]
fn what_a_read_says_of_a_pair_is_kept_by_the_pair_where_a_pad_stands_in_two() {
    // P is stated to stand by A and by B. The board came whole round the back: a track from each pad
    // to a via, and tracks between the vias on the bottom. P has a way to A on the front, and none to
    // B: a strip of the front between them is kept out. A read that says copper changed there looks
    // at both pairs, and says of each what it found, whichever is looked at first: the room noted for
    // the pair with A, the reason for the pair with B. The look at one says nothing of the other.
    let board = || {
        let mut sc = scene(&[pad("P", "N", 5.0, 3.0), pad("A", "N", 7.0, 3.0), pad("B", "N", 5.0, 7.0)], false);
        for (at, v) in [((5.0, 3.0), (3.0, 3.0)), ((7.0, 3.0), (9.0, 3.0)), ((5.0, 7.0), (3.0, 7.0))] {
            sc.copper.tracks.push(track(1, 0, at, v));
            sc.copper.vias.push(via(1, v));
        }
        sc.copper.tracks.push(track(1, 1, (3.0, 3.0), (9.0, 3.0)));
        sc.copper.tracks.push(track(1, 1, (3.0, 3.0), (3.0, 7.0)));
        let forbid = Forbid { tracks: true, vias: true, zones: false, pads: false, footprints: false };
        sc.keepouts.push(Keepout { layers: vec![0], poly: vec![(0.0, 4.6), (12.0, 4.6), (12.0, 5.4), (0.0, 5.4)], forbid, name: String::new(), net: 0, class: None, lets: Vec::new() });
        sc
    };
    for pairs in [[("P.1", "A.1"), ("P.1", "B.1")], [("P.1", "B.1"), ("P.1", "A.1")]] {
        let r = route(board(), &Cfg { near: near(&pairs), pairs_at: Some(vec![(0.0, 0.0, 12.0, 10.0)]), ..Cfg::default() }).unwrap();
        let at = |name: &str| r.router.sc.pads.iter().position(|p| p.ref_ == name).unwrap();
        let (p, a, b) = (at("P"), at("A"), at("B"));
        assert!(r.open_nets().is_empty(), "{:?}", pairs);
        assert_eq!(copper(&r), (Vec::new(), 0), "{:?}", pairs);
        assert_eq!(r.router.room, vec![(p, a)], "{:?}", pairs);
        let not: Vec<(usize, usize)> = r.router.near_not.iter().map(|x| (x.0, x.1)).collect();
        assert_eq!(not, vec![(p, b)], "{:?}: {:?}", pairs, r.router.near_not);
    }
}

#[test]
fn a_bypass_pair_whose_pads_each_stand_in_the_pour_by_their_own_way_down_is_laid_no_track() {
    // N poured on the bottom. C1 is U1's capacitor, each with a way down of its own beside it: a stub
    // and a via. Standing, the two are joined through the pour, and the pair's track would be a
    // second way. With the capacitor's way down not there, the pair is laid its track.
    let ways = [((4.0, 4.0), (4.0, 3.0)), ((5.4, 4.0), (5.4, 3.0))];
    let board = |old: &[usize], warm: &[usize]| {
        let mut sc = scene(&[pad("C1", "N", 4.0, 4.0), pad("U1", "N", 5.4, 4.0)], false);
        sc.draw_pour(1, 1);
        for &i in old {
            sc.copper.tracks.push(track(1, 0, ways[i].0, ways[i].1));
            sc.copper.vias.push(via(1, ways[i].1));
        }
        for &i in warm {
            let p = sc.pads.iter().position(|p| p.ref_ == ["C1", "U1"][i]).unwrap();
            sc.warm.push((1, Some(p), vec![track(1, 0, ways[i].0, ways[i].1)], vec![via(1, ways[i].1)]));
        }
        sc
    };
    let pair = near(&[("C1.1", "U1.1")]);
    let cfg = Cfg { near: pair.clone(), bypass: pair, ..Cfg::default() };
    let said = |r: &Routed, starts: &str| r.lines(false).into_iter().find(|l| l.starts_with(starts));
    // (the pair alone, nothing standing: its track is laid)
    let r = route(board(&[], &[]), &cfg).unwrap();
    assert!(r.open_nets().is_empty());
    assert!(said(&r, "astar: bypass: 1 of 1 stated pairs").is_some(), "{:?}", r.lines(false));
    for (old, warm) in [(&[0usize, 1][..], &[][..]), (&[][..], &[0usize, 1][..]), (&[0][..], &[1][..])] {
        let r = route(board(old, warm), &cfg).unwrap();
        assert!(r.open_nets().is_empty(), "{:?} {:?}: {:?}", old, warm, r.lines(false));
        assert_eq!(copper(&r), (Vec::new(), 0), "{:?} {:?}", old, warm);
        let why = said(&r, "astar: bypass: C1.1=U1.1 (N) has no track of its own").unwrap_or_else(|| panic!("{:?}", r.lines(false)));
        assert!(why.contains("joined already by copper that stands"), "{why}");
    }
    // the pin's way down alone stands: the capacitor is joined to the pin by the pair's track
    let r = route(board(&[1], &[]), &cfg).unwrap();
    assert!(r.open_nets().is_empty());
    assert!(said(&r, "astar: bypass: 1 of 1 stated pairs").is_some(), "{:?}", r.lines(false));
}

#[test]
fn a_near_pairs_track_ends_on_the_mates_copper_where_that_is_nearer_than_the_mate() {
    // P is to stand by T. T's own track on the front runs 7 mm past P, a millimetre from it. The
    // pair's track goes that millimetre, onto the track: joined to T on the layer with no via between,
    // as the pair asks. It does not run back along the track to T's pad
    let mut sc = scene(&[pad("T", "N", 2.0, 4.0), pad("P", "N", 8.0, 5.0)], true);
    sc.copper.tracks.push(track(1, 0, (2.0, 4.0), (9.0, 4.0)));
    let r = route(sc, &Cfg { near: near(&[("P.1", "T.1")]), ..Cfg::default() }).unwrap();
    assert!(r.open_nets().is_empty(), "{:?}", r.lines(false));
    let (pieces, vias) = copper(&r);
    let mm: f64 = pieces.iter().map(|s| (s[2] - s[0]).hypot(s[3] - s[1])).sum();
    assert!(vias == 0 && mm > 0.5 && mm < 1.5, "{} mm, {} vias: {:?}", mm, vias, pieces);
    assert!(pieces.iter().all(|s| s[0] > 7.0 && s[2] > 7.0), "{:?}", pieces);
}

/// The pieces of the net's new copper that lie in the column x = 5, each as (from y, to y), sorted.
fn column(pieces: &[[f64; 4]]) -> Vec<(f64, f64)> {
    let mut v: Vec<(f64, f64)> = pieces.iter().filter(|s| (s[0] - 5.0).abs() < 1e-6 && (s[2] - 5.0).abs() < 1e-6).map(|s| (s[1].min(s[3]), s[1].max(s[3]))).collect();
    v.sort_by(|a, b| a.partial_cmp(b).unwrap());
    v
}

#[test]
fn a_pairs_way_through_a_pad_joined_to_its_mate_ends_in_that_pad() {
    // D, Q and T in a column. Q stands by T and D stands by T. Q's track to T is laid first. D's way
    // to T runs down the column through Q's pad, which that track joins to T already: it ends in Q's
    // pad, and nothing is laid from Q to T a second time.
    let pads = [pad("D", "N", 5.0, 2.0), pad("Q", "N", 5.0, 4.5), pad("T", "N", 5.0, 7.0)];
    let cfg = Cfg { near: near(&[("Q.1", "T.1"), ("D.1", "T.1")]), radius_mm: 0.0, ..Cfg::default() };
    let r = route(scene(&pads, true), &cfg).unwrap();
    assert!(r.open_nets().is_empty(), "{:?}", r.lines(false));
    let (pieces, vias) = copper(&r);
    assert_eq!(vias, 0);
    let col = column(&pieces);
    assert!(col.len() == 2 && (col[0].0 - 2.0).abs() < 1e-6 && (col[0].1 - 4.5).abs() < 1e-6 && (col[1].0 - 4.5).abs() < 1e-6 && (col[1].1 - 7.0).abs() < 1e-6, "{:?}", pieces);
    let mm: f64 = pieces.iter().map(|s| (s[2] - s[0]).hypot(s[3] - s[1])).sum();
    assert!(mm < 5.2, "{} mm: {:?}", mm, pieces);
}

#[test]
fn a_pairs_way_ends_in_the_first_pad_that_is_joined_to_its_mate_through_another() {
    // D, P, Q and T in a column, and P, Q and D each stand by T. P's track to T runs through Q's pad
    // and is laid as the two tracks that end in it, so Q is laid none of its own. D's way to T runs
    // through P's pad, which is joined to T through Q's: it ends in P's pad.
    let pads = [pad("D", "N", 5.0, 1.5), pad("P", "N", 5.0, 3.5), pad("Q", "N", 5.0, 5.5), pad("T", "N", 5.0, 8.0)];
    let cfg = Cfg { near: near(&[("P.1", "T.1"), ("Q.1", "T.1"), ("D.1", "T.1")]), radius_mm: 0.0, ..Cfg::default() };
    let r = route(scene(&pads, true), &cfg).unwrap();
    assert!(r.open_nets().is_empty(), "{:?}", r.lines(false));
    let (pieces, vias) = copper(&r);
    assert_eq!(vias, 0);
    let col = column(&pieces);
    let want = [(1.5, 3.5), (3.5, 5.5), (5.5, 8.0)];
    assert!(col.len() == 3 && col.iter().zip(&want).all(|(a, b)| (a.0 - b.0).abs() < 1e-6 && (a.1 - b.1).abs() < 1e-6), "{:?}", pieces);
    let mm: f64 = pieces.iter().map(|s| (s[2] - s[0]).hypot(s[3] - s[1])).sum();
    assert!(mm < 6.7, "{} mm: {:?}", mm, pieces);
}
