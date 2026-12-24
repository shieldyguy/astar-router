//! A stated bypass pair's track (`route::bypass`): priced against the way through the board, laid and
//! locked, lifted and laid again another way when a net has no way but through it, and kept when the net has
//! another way.

use astar::scene::{Forbid, Keepout, OldTrack, OldVia, PathPiece};
use astar::{route, Cfg, Routed, Scene};

fn pad(r: &str, net: &str, x: f64, y: f64) -> String {
    let h = 0.3;
    format!(
        r#"{{"ref": "{r}", "num": "1", "net": "{net}", "at": [{x}, {y}], "fp": [{x}, {y}], "size": [0.6, 0.6], "tht": false, "shape": {{"poly": [[{}, {}], [{}, {}], [{}, {}], [{}, {}]], "r": 0}}}}"#,
        x - h, y - h, x + h, y - h, x + h, y + h, x - h, y + h
    )
}

fn wall(x0: f64, x1: f64) -> String {
    format!(r#"{{"poly": [[{x0}, 2.6], [{x1}, 2.6], [{x1}, 3.4], [{x0}, 3.4]], "forbid": ["tracks", "vias"]}}"#)
}

/// One layer to route on (the bottom is kept out), 12 x 8 mm. A wall along y = 3 with one gap, x 3.4 to
/// 6.6, that holds the capacitor C1 (4, 3) and the pin U1 (6, 3) of VCC: between their pads is room
/// for tracks across the wall, and the pair's own track lies there. SIG has a pad each side of the
/// wall, at x = 5. `more`: further pads; `open`: a second gap in the wall, x 8.1 to 8.9, one track wide.
fn board(more: &[String], open: bool) -> Scene {
    board_j1(1.5, more, open)
}

/// `board` with SIG's upper pad J1 at y `j1`.
fn board_j1(j1: f64, more: &[String], open: bool) -> Scene {
    let mut pads = vec![pad("C1", "VCC", 4.0, 3.0), pad("U1", "VCC", 6.0, 3.0), pad("J1", "SIG", 5.0, j1), pad("J2", "SIG", 5.0, 7.0)];
    pads.extend_from_slice(more);
    scene(&pads, open, true)
}

/// `one_layer`: the bottom is kept out.
fn scene(pads: &[String], open: bool, one_layer: bool) -> Scene {
    let mut keep = vec![wall(0.0, 3.4)];
    if one_layer {
        keep.push(r#"{"layers": ["B.Cu"], "poly": [[0, 0], [12, 0], [12, 8], [0, 8]], "forbid": ["tracks", "vias"]}"#.to_string());
    }
    if open {
        keep.push(wall(6.6, 8.1));
        keep.push(wall(8.9, 12.0));
    } else {
        keep.push(wall(6.6, 12.0));
    }
    let text = format!(
        r#"{{"version": 2, "units": "mm", "stack": {{"copper": ["F.Cu", "B.Cu"]}},
 "outline": [{{"line": [0, 0, 12, 0]}}, {{"line": [12, 0, 12, 8]}}, {{"line": [12, 8, 0, 8]}}, {{"line": [0, 8, 0, 0]}}],
 "rules": {{"track": 0.2, "clearance": 0.2, "via": 0.6, "drill": 0.3, "edge": 0.3, "hole_clearance": 0.25}},
 "nets": [{{"name": "VCC"}}, {{"name": "SIG"}}],
 "pads": [{}],
 "keepouts": [{}],
 "copper": {{"tracks": [], "vias": [], "zones": []}}}}"#,
        pads.join(", "),
        keep.join(", ")
    );
    Scene::from_json(&astar::json::parse(&text).unwrap()).unwrap()
}

fn pair() -> Cfg {
    let p = vec![("C1.1".to_string(), "U1.1".to_string())];
    Cfg { near: p.clone(), bypass: p, ..Cfg::default() }
}

/// C1 and C2, both stated on the pin U1.
fn two() -> Cfg {
    let p = vec![("C1.1".to_string(), "U1.1".to_string()), ("C2.1".to_string(), "U1.1".to_string())];
    Cfg { near: p.clone(), bypass: p, ..Cfg::default() }
}

fn said(r: &Routed, starts: &str) -> Option<String> {
    r.lines(false).into_iter().find(|l| l.starts_with(starts))
}

/// Does a track of the net cross the wall's line between the two pads of the pair?
fn crosses_between(r: &Routed, net: &str) -> bool {
    let p = astar::json::parse(&r.plan()).unwrap();
    let n = p.get("nets").arr().iter().find(|n| n.get("name").s() == Some(net)).unwrap();
    n.get("tracks").arr().iter().flat_map(|t| t.get("path").arr()).any(|s| {
        let v = if s.get("line").arr().is_empty() { s.get("arc").nums() } else { s.get("line").nums() };
        let (a, b) = ((v[0], v[1]), (v[v.len() - 2], v[v.len() - 1]));
        (a.1 - 3.0) * (b.1 - 3.0) <= 0.0 && a.0 > 4.3 && a.0 < 5.7 && b.0 > 4.3 && b.0 < 5.7
    })
}

#[test]
fn a_pair_is_laid_and_locked_and_a_pair_past_its_reach_is_refused_and_said() {
    // nothing has to cross: the pin is joined to the capacitor by a track of the pair's own
    let r = route(scene(&[pad("C1", "VCC", 4.0, 3.0), pad("U1", "VCC", 6.0, 3.0)], false, true), &pair()).unwrap();
    assert!(r.open_nets().is_empty());
    // (every pair joined: the line names no others)
    assert!(said(&r, "astar: bypass: 1 of 1 stated pairs").is_some_and(|l| l.ends_with("the net going on from the capacitor")), "{:?}", r.lines(false));
    // a capacitor far from its pin, and VCC poured on the bottom under both: the track is the longer
    // way, the pair is refused with the length and the other way, and the net is joined all the same
    let mut sc = scene(&[pad("C1", "VCC", 4.0, 3.0), pad("C9", "VCC", 11.0, 6.0)], false, false);
    let vcc = sc.nets.iter().position(|n| n.name == "VCC").unwrap();
    sc.draw_pour(vcc, 1);
    let p = vec![("C9.1".to_string(), "C1.1".to_string())];
    let r = route(sc, &Cfg { near: p.clone(), bypass: p, ..Cfg::default() }).unwrap();
    assert!(r.open_nets().is_empty());
    // (a pair not joined: the line leads into the others' lines)
    assert!(said(&r, "astar: bypass: 0 of 1 stated pairs").is_some_and(|l| l.ends_with("in the others the pin is a pad like any, joined as its net is:")), "{:?}", r.lines(false));
    let why = said(&r, "astar: bypass: C9.1=C1.1 (VCC) has no track of its own").unwrap();
    assert!(why.contains("a track is the longer way: two 0.60 mm vias into its pour on B.Cu"), "{why}");
}

#[test]
fn a_pair_a_net_has_no_way_but_through_gives_way_and_is_laid_again_round_it() {
    // SIG's only way across the wall is between the pair's pads, where the pair's track lies: the
    // track is lifted, SIG stands there, and the pair looks again and is laid round SIG's pad
    let r = route(board_j1(2.3, &[], false), &pair()).unwrap();
    assert!(r.open_nets().is_empty(), "{:?}", r.lines(false));
    assert!(crosses_between(&r, "SIG"));
    assert!(said(&r, "astar: bypass: 1 of 1 stated pairs").is_some(), "{:?}", r.lines(false));
    // (its row gives the track between the two pads' copper, as its reach is measured)
    let row = &rows_of(&r)[0];
    assert!(row.1 && row.4.unwrap() > 3.0 && row.4.unwrap() <= row.5.unwrap(), "{:?}", row);
}

#[test]
fn a_way_round_longer_than_the_reach_is_not_the_pairs_track() {
    // SIG's pad stands further off, and the way round it is 5.2 mm between the pair's pads where a
    // track past 4.0 mm is the longer way: every node of it is within that reach of the two pads, and
    // the way among them is not. The pair has no track of its own, with both lengths said, and its
    // net is joined like any
    let r = route(board(&[], false), &pair()).unwrap();
    assert!(r.open_nets().is_empty(), "{:?}", r.lines(false));
    assert!(crosses_between(&r, "SIG"));
    assert!(said(&r, "astar: bypass: 0 of 1 stated pairs").is_some(), "{:?}", r.lines(false));
    let why = said(&r, "astar: bypass: C1.1=U1.1 (VCC) has no track of its own").unwrap();
    assert!(why.contains("its way on F.Cu is 5.2 mm between the two pads, and past 4.0 mm a track is the longer way: two 0.60 mm vias and a track on B.Cu"), "{why}");
}

#[test]
fn a_net_with_another_way_leaves_the_pairs_track() {
    // a second gap in the wall, one track wide, and VCC has a pad each side of it. SIG has a way
    // across the wall that is not through the pair's track: the pair keeps its track and SIG goes
    // round. (This passes with the retry shutting the pair's whole net too: on this board nothing of
    // VCC is in SIG's way when SIG is laid.)
    let more = [pad("V1", "VCC", 8.5, 1.0), pad("V2", "VCC", 8.5, 5.0)];
    let r = route(board(&more, true), &pair()).unwrap();
    assert!(r.open_nets().is_empty(), "{:?}", r.lines(false));
    assert!(said(&r, "astar: bypass: 1 of 1 stated pairs").is_some(), "{:?}", r.lines(false));
    assert!(!crosses_between(&r, "SIG"));
}

#[test]
fn two_capacitors_of_one_pin_are_a_chain() {
    // C1 stands between the pin and C2: C1 has the pin's track, and C2's goes to C1's pad, not to the pin
    let sc = scene(&[pad("U1", "VCC", 6.0, 5.0), pad("C1", "VCC", 4.5, 5.0), pad("C2", "VCC", 3.0, 5.0)], false, true);
    let p = vec![("C1.1".to_string(), "U1.1".to_string()), ("C2.1".to_string(), "U1.1".to_string())];
    let r = route(sc, &Cfg { near: p.clone(), bypass: p, ..Cfg::default() }).unwrap();
    assert!(r.open_nets().is_empty());
    assert!(said(&r, "astar: bypass: 2 of 2 stated pairs").is_some(), "{:?}", r.lines(false));
    let plan = astar::json::parse(&r.plan()).unwrap();
    let rows = plan.get("bypass").arr();
    let row = |c: &str| rows.iter().find(|x| x.get("cap").s() == Some(c)).unwrap();
    assert_eq!(row("C2.1").get("by").s(), Some("C1.1"));
    assert_eq!(row("C1.1").get("by").s(), None);
}

/// A pad of any size, long in y.
fn pin(r: &str, net: &str, x: f64, y: f64, w: f64, h: f64) -> String {
    let (a, b) = (w / 2.0, h / 2.0);
    format!(
        r#"{{"ref": "{r}", "num": "1", "net": "{net}", "at": [{x}, {y}], "fp": [{x}, {y}], "size": [{w}, {h}], "tht": false, "shape": {{"poly": [[{}, {}], [{}, {}], [{}, {}], [{}, {}]], "r": 0}}}}"#,
        x - a, y - b, x + a, y - b, x + a, y + b, x - a, y + b
    )
}

#[test]
fn a_pairs_length_is_the_copper_laid_between_its_pads() {
    // U1 is a pin of a fine row: 0.25 mm wide, off the grid, a pin of SIG 0.45 mm to each side, so no
    // node in its copper holds a track and its track leaves by its own middle line to a node outside
    // it. The capacitor stands 0.7 mm above. The pair's row gives the track between the two pads as
    // its job lays it, the piece from that node into the pin with it: no less than the room between
    // them. (As the job lays it: the copper as written has its corners rounded and may have that end
    // drawn again, and differs by that shaping.)
    let pads = [pin("U1", "VCC", 6.05, 5.5, 0.25, 0.8), pin("X1", "SIG", 5.6, 5.5, 0.25, 0.8), pin("X2", "SIG", 6.5, 5.5, 0.25, 0.8), pad("C1", "VCC", 6.05, 6.9)];
    let r = route(scene(&pads, false, true), &pair()).unwrap();
    assert!(r.open_nets().is_empty(), "{:?}", r.lines(false));
    assert!(said(&r, "astar: bypass: 1 of 1 stated pairs").is_some(), "{:?}", r.lines(false));
    let plan = astar::json::parse(&r.plan()).unwrap();
    let row = &plan.get("bypass").arr()[0];
    let (mm, gap) = (row.get("mm").f().unwrap(), row.get("gap").f().unwrap());
    assert!((gap - 0.7).abs() < 1e-6 && mm >= gap - 1e-6 && mm < gap + 0.11, "mm {mm} gap {gap}");
}

/// A track the board comes with, 0.2 mm wide, and a via.
fn track(net: u16, layer: usize, a: (f64, f64), b: (f64, f64)) -> OldTrack {
    OldTrack { net, layer, width: 0.2, path: vec![PathPiece::Line([a.0, a.1, b.0, b.1])], locked: false, drawn: false }
}

fn via(net: u16, at: (f64, f64)) -> OldVia {
    OldVia { net, x: at.0, y: at.1, size: 0.6, drill: 0.3, span: None, locked: false }
}

#[test]
fn a_pair_that_stands_joined_has_room_noted_only_for_a_way_a_route_would_keep() {
    // The board comes whole, on two layers: SIG's track down the gap between the pair's pads, and
    // VCC's two pads joined round the back, a track from each to a via and a track between the vias
    // on the bottom. The pair is laid no track, and a read that says copper changed there looks at
    // it. With SIG's pad near (J1 at y 2.3) the way round it is inside the pair's reach, and its room
    // is noted. With the pad further off (y 1.5) the way round is 5.2 mm between the two pads where
    // a track past 4.0 mm is the longer way: every node of it is within that reach, a route would
    // lay it, measure it and take it up again, and no room is noted for it
    let whole = |j1: f64| {
        let mut sc = scene(&[pad("C1", "VCC", 4.0, 3.0), pad("U1", "VCC", 6.0, 3.0), pad("J1", "SIG", 5.0, j1), pad("J2", "SIG", 5.0, 7.0)], false, false);
        let net = |name: &str| sc.nets.iter().position(|n| n.name == name).unwrap() as u16;
        let (vcc, sig) = (net("VCC"), net("SIG"));
        sc.copper.tracks.push(track(sig, 0, (5.0, j1), (5.0, 7.0)));
        sc.copper.tracks.push(track(vcc, 0, (4.0, 3.0), (4.0, 5.0)));
        sc.copper.tracks.push(track(vcc, 1, (4.0, 5.0), (6.0, 5.0)));
        sc.copper.tracks.push(track(vcc, 0, (6.0, 5.0), (6.0, 3.0)));
        sc.copper.vias.push(via(vcc, (4.0, 5.0)));
        sc.copper.vias.push(via(vcc, (6.0, 5.0)));
        sc
    };
    let read = |j1: f64| route(whole(j1), &Cfg { pairs_at: Some(vec![(3.0, 0.0, 7.0, 4.0)]), ..pair() }).unwrap();
    let (near, far) = (read(2.3), read(1.5));
    let at = |name: &str| near.router.sc.pads.iter().position(|p| p.ref_ == name).unwrap();
    let (c1, u1) = (at("C1"), at("U1"));
    for r in [&near, &far] {
        assert!(r.open_nets().is_empty(), "{:?}", r.lines(false));
        // (no track is laid for it either way: its pads stand joined)
        let row = &rows_of(r)[0];
        assert!(!row.1 && row.3.as_deref().is_some_and(|w| w.contains("joined already by copper that stands")), "{:?}", row);
        let plan = astar::json::parse(&r.plan()).unwrap();
        assert!(plan.get("nets").arr().is_empty(), "{}", r.plan());
    }
    assert!(far.router.room.is_empty(), "{:?}", far.router.room);
    // (noted the once, however often the pair is looked at)
    assert_eq!(near.router.room, vec![(c1, u1)]);
}

#[test]
fn room_noted_for_a_pair_stands_where_its_capacitor_is_stated_on_a_second_pin() {
    // The board of the test above with SIG's pad near, whole, and a second pin of VCC, U2, joined to
    // the rest through a via of its own and the bottom, past a strip of the front that is kept out:
    // C1 is stated on U1 and on U2. C1 and U1 have room for a track that a route would keep, and it
    // is noted. C1 has no way to U2 on the front. That look comes after the other (the nearer pair is
    // looked at first), finds no room, and leaves what is noted of C1 and U1 as it is, in whichever
    // order the two pairs are stated
    let whole = || {
        let mut sc = scene(&[pad("C1", "VCC", 4.0, 3.0), pad("U1", "VCC", 6.0, 3.0), pad("U2", "VCC", 10.0, 5.0), pad("J1", "SIG", 5.0, 2.3), pad("J2", "SIG", 5.0, 7.0)], false, false);
        let net = |name: &str| sc.nets.iter().position(|n| n.name == name).unwrap() as u16;
        let (vcc, sig) = (net("VCC"), net("SIG"));
        sc.copper.tracks.push(track(sig, 0, (5.0, 2.3), (5.0, 7.0)));
        sc.copper.tracks.push(track(vcc, 0, (4.0, 3.0), (4.0, 5.0)));
        sc.copper.tracks.push(track(vcc, 1, (4.0, 5.0), (6.0, 5.0)));
        sc.copper.tracks.push(track(vcc, 0, (6.0, 5.0), (6.0, 3.0)));
        sc.copper.tracks.push(track(vcc, 1, (6.0, 5.0), (9.0, 5.0)));
        sc.copper.tracks.push(track(vcc, 0, (9.0, 5.0), (10.0, 5.0)));
        sc.copper.vias.push(via(vcc, (4.0, 5.0)));
        sc.copper.vias.push(via(vcc, (6.0, 5.0)));
        sc.copper.vias.push(via(vcc, (9.0, 5.0)));
        let forbid = Forbid { tracks: true, vias: true, zones: false, pads: false, footprints: false };
        sc.keepouts.push(Keepout { layers: vec![0], poly: vec![(7.2, 0.0), (7.8, 0.0), (7.8, 8.0), (7.2, 8.0)], forbid, name: String::new(), net: 0, class: None, lets: Vec::new() });
        sc
    };
    for flip in [false, true] {
        let mut p = vec![("C1.1".to_string(), "U1.1".to_string()), ("C1.1".to_string(), "U2.1".to_string())];
        if flip {
            p.reverse();
        }
        let r = route(whole(), &Cfg { near: p.clone(), bypass: p, pairs_at: Some(vec![(3.0, 0.0, 7.0, 4.0)]), ..Cfg::default() }).unwrap();
        assert!(r.open_nets().is_empty(), "{:?}", r.lines(false));
        let at = |name: &str| r.router.sc.pads.iter().position(|p| p.ref_ == name).unwrap();
        // (no track is laid for either: the pads of both stand joined)
        let plan = astar::json::parse(&r.plan()).unwrap();
        assert!(plan.get("nets").arr().is_empty(), "{}", r.plan());
        assert_eq!(r.router.room, vec![(at("C1"), at("U1"))], "U2's pair stated first: {flip}; {:?}", rows_of(&r));
    }
}

/// The plan's bypass rows: the capacitor's pad, is its track laid, the capacitor it goes on from, why
/// it has none, its length and its reach in mm.
fn rows_of(r: &Routed) -> Vec<(String, bool, Option<String>, Option<String>, Option<f64>, Option<f64>)> {
    let plan = astar::json::parse(&r.plan()).unwrap();
    plan.get("bypass").arr().iter().map(|x| (x.get("cap").s().unwrap().to_string(), x.get("laid").b(), x.get("by").s().map(str::to_string), x.get("why").s().map(str::to_string), x.get("mm").f(), x.get("reach").f())).collect()
}

#[test]
fn a_capacitor_on_the_pins_other_side_is_no_step_of_a_chain() {
    // C1 is the nearer the pin, on its right; C2 is on its left, nearer the pin than it is to C1: C2's
    // track goes to the pin, 1.4 mm, not across the pin to C1
    let sc = scene(&[pad("U1", "VCC", 6.0, 5.0), pad("C1", "VCC", 7.0, 5.0), pad("C2", "VCC", 4.0, 5.0)], false, true);
    let r = route(sc, &two()).unwrap();
    assert!(r.open_nets().is_empty());
    assert!(said(&r, "astar: bypass: 2 of 2 stated pairs").is_some(), "{:?}", r.lines(false));
    let rows = rows_of(&r);
    let row = |c: &str| rows.iter().find(|x| x.0 == c).unwrap();
    assert!(row("C1.1").1 && row("C1.1").2.is_none(), "{:?}", rows);
    assert!(row("C2.1").1 && row("C2.1").2.is_none() && (row("C2.1").4.unwrap() - 1.4).abs() < 0.01, "{:?}", rows);
}

#[test]
fn a_capacitor_that_went_on_from_one_that_gives_its_track_up_looks_again() {
    // C2 goes on from C1, which has the pin's track across the gap in the wall. SIG has no way across
    // the wall but through that track, and C1's way round SIG's pad is past its reach: C1 has no track
    // of its own. C2's track, which went on by C1's, came up with it and looked for the pin: it has
    // none of its own either, and its row does not say it is joined by C1's pad
    let r = route(board(&[pad("C2", "VCC", 4.0, 4.5)], false), &two()).unwrap();
    assert!(r.open_nets().is_empty(), "{:?}", r.lines(false));
    assert!(said(&r, "astar: bypass: 0 of 2 stated pairs").is_some(), "{:?}", r.lines(false));
    let rows = rows_of(&r);
    let row = |c: &str| rows.iter().find(|x| x.0 == c).unwrap();
    assert!(!row("C1.1").1 && row("C1.1").3.is_some(), "{:?}", rows);
    assert!(!row("C2.1").1 && row("C2.1").2.is_none() && row("C2.1").3.is_some(), "{:?}", rows);
}
