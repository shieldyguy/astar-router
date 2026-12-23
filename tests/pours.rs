//! A pour is a zone the board draws, and nothing else is one: astar routes into and across the zones
//! and wires what no zone joins. No width, class, pad count or name gives a net a pour.

use astar::{route, Cfg, Routed, Scene};

/// every_field.json: four layers, GND's plane on In1.Cu, In2.Cu empty; VCC is in a class with a wider
/// track and has seven pads.
fn four_layers() -> Scene {
    Scene::load(&format!("{}/tests/scenes/every_field.json", env!("CARGO_MANIFEST_DIR"))).unwrap()
}

fn whole(sc: Scene, cfg: &Cfg) -> Routed {
    let routed = route(sc, cfg).unwrap();
    assert!(routed.open_nets().is_empty());
    assert_eq!(routed.exit_code(false), astar::exit::WHOLE);
    routed
}

/// A net's track length in the plan, mm.
fn track(r: &Routed, net: &str) -> f64 {
    let p = astar::json::parse(&r.plan()).unwrap();
    let n = p.get("nets").arr().iter().find(|n| n.get("name").s() == Some(net)).unwrap();
    n.get("tracks").arr().iter().flat_map(|t| t.get("path").arr()).map(|s| if s.get("line").arr().is_empty() { s.get("arc").nums() } else { s.get("line").nums() }).map(|v| (v[v.len() - 2] - v[0]).hypot(v[v.len() - 1] - v[1])).sum()
}

#[test]
fn a_net_with_no_pour_is_wired_and_no_pour_is_drawn_for_it() {
    let r = whole(four_layers(), &Cfg::default());
    let p = astar::json::parse(&r.plan()).unwrap();
    assert!(p.get("planes").arr().is_empty());
    assert!(track(&r, "VCC") > 10.0);
    assert!(r.lines(false).iter().all(|l| !l.starts_with("astar: rail:") && !l.starts_with("astar: planned:")));
}

#[test]
fn pours_drawn_on_the_board_are_used_several_on_one_layer() {
    // the board draws two pours on In2.Cu: VCC's over the whole board, and AUX's over a region of it,
    // filled first. Both lean on their pours
    let mut sc = four_layers();
    let (vcc, aux) = (sc.nets.iter().position(|n| n.name == "VCC").unwrap(), sc.nets.iter().position(|n| n.name == "AUX").unwrap());
    sc.draw_pour(vcc, 2);
    sc.draw_pour(aux, 2);
    let z = sc.copper.zones.last_mut().unwrap();
    z.outline = vec![(9.0, 5.5), (12.0, 5.5), (12.0, 10.0), (9.0, 10.0)];
    z.priority = 1;
    let wired = whole(four_layers(), &Cfg::default());
    let r = whole(sc, &Cfg::default());
    assert!(track(&r, "VCC") < 0.5 * track(&wired, "VCC"), "VCC: {} mm poured, {} mm wired", track(&r, "VCC"), track(&wired, "VCC"));
}

#[test]
fn a_bypass_pair_takes_its_pin_to_the_pour_from_the_capacitor() {
    // VCC poured on In2.Cu; C1.1 stated as U1.1's bypass capacitor. The pin is joined to the capacitor
    // on their layer, and the via down to the pour stands at the capacitor, not at the pin
    let board = || {
        let mut sc = four_layers();
        let vcc = sc.nets.iter().position(|n| n.name == "VCC").unwrap();
        sc.draw_pour(vcc, 2);
        sc
    };
    let (pin, cap) = ((3.8, 5.25), (5.25, 2.5));
    let vias = |r: &Routed| -> Vec<(f64, f64)> {
        let p = astar::json::parse(&r.plan()).unwrap();
        p.get("nets").arr().iter().find(|n| n.get("name").s() == Some("VCC")).unwrap().get("vias").arr().iter().map(|v| (v.get("at").arr()[0].f().unwrap(), v.get("at").arr()[1].f().unwrap())).collect()
    };
    let d = |a: (f64, f64), b: (f64, f64)| (a.0 - b.0).hypot(a.1 - b.1);
    let at_pin = |r: &Routed| vias(r).iter().filter(|&&v| d(v, pin) < d(v, cap) && d(v, pin) < 1.5).count();
    let plain = whole(board(), &Cfg::default());
    assert_eq!(at_pin(&plain), 1, "{:?}", vias(&plain));
    let pair = vec![("C1.1".to_string(), "U1.1".to_string())];
    let r = whole(board(), &Cfg { near: pair.clone(), bypass: pair, ..Cfg::default() });
    assert_eq!(at_pin(&r), 0, "{:?}", vias(&r));
    assert!(vias(&r).iter().any(|&v| d(v, cap) < 1.5), "{:?}", vias(&r));
    assert!(r.lines(false).iter().any(|l| l.starts_with("astar: bypass: 1 of 1 stated pairs")), "{:?}", r.lines(false));
    // the pair joined by a track the board came with: the net goes on from the capacitor all the same
    let mut sc = board();
    let vcc = sc.nets.iter().position(|n| n.name == "VCC").unwrap() as u16;
    for (a, b) in [((3.8, 5.25), (3.8, 2.5)), ((3.8, 2.5), (5.25, 2.5))] {
        sc.copper.tracks.push(astar::scene::OldTrack { net: vcc, layer: 0, width: 0.25, path: vec![astar::scene::PathPiece::Line([a.0, a.1, b.0, b.1])], locked: false, drawn: true });
    }
    let pair = vec![("C1.1".to_string(), "U1.1".to_string())];
    let r = whole(sc, &Cfg { near: pair.clone(), bypass: pair, ..Cfg::default() });
    assert_eq!(at_pin(&r), 0, "{:?}", vias(&r));
    assert!(vias(&r).iter().any(|&v| d(v, cap) < 1.5), "{:?}", vias(&r));
    assert!(r.lines(false).iter().any(|l| l.starts_with("astar: bypass: 1 of 1 stated pairs")), "{:?}", r.lines(false));
    // a pair across the board has no track on one layer: the run says so, and the pin is a pad like any
    let pair = vec![("TP1.1".to_string(), "U1.6".to_string())];
    let r = whole(board(), &Cfg { near: pair.clone(), bypass: pair, ..Cfg::default() });
    let said = r.lines(false);
    assert!(said.iter().any(|l| l.starts_with("astar: bypass: 0 of 1 stated pairs")), "{:?}", said);
    assert!(said.iter().any(|l| l.starts_with("astar: bypass: TP1.1=U1.6 (AUX) has no track of its own") && l.ends_with("opposite sides of the board")), "{:?}", said);
}

#[test]
fn a_bypass_pair_is_priced_on_six_layers_that_give_no_stackup() {
    // the same board with two more inner layers and no thicknesses: the estimate takes the plain board
    // of six layers (`Stackup::plain`), every layer at its own depth, and the pair's track is laid
    let text = std::fs::read_to_string(format!("{}/tests/scenes/every_field.json", env!("CARGO_MANIFEST_DIR"))).unwrap();
    let four = r#""copper": ["F.Cu", "In1.Cu", "In2.Cu", "B.Cu"]"#;
    assert!(text.contains(four));
    let text = text.replace(four, r#""copper": ["F.Cu", "In1.Cu", "In2.Cu", "In3.Cu", "In4.Cu", "B.Cu"]"#);
    // (and no thicknesses: the stack's own list of layers goes)
    let (a, b) = (text.find(r#", "layers": [{"name": "F.Mask""#).unwrap(), text.find(r#""name": "B.Mask""#).unwrap());
    let b = b + text[b..].find("}]").unwrap() + 2;
    let text = format!("{}{}", &text[..a], &text[b..]);
    let sc = Scene::from_json(&astar::json::parse(&text).unwrap()).unwrap();
    assert_eq!((sc.layers.len(), sc.stackup.len()), (6, 0));
    let mut sc = sc;
    let vcc = sc.nets.iter().position(|n| n.name == "VCC").unwrap();
    sc.draw_pour(vcc, 2);
    let pair = vec![("C1.1".to_string(), "U1.1".to_string())];
    let r = whole(sc, &Cfg { near: pair.clone(), bypass: pair, ..Cfg::default() });
    assert!(r.lines(false).iter().any(|l| l.starts_with("astar: bypass: 1 of 1 stated pairs")), "{:?}", r.lines(false));
}
