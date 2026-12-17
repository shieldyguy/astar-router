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
