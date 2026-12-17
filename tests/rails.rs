//! A rail is a net the design declares one, and its pour is declared too: astar routes into what is
//! declared and draws no rail pour of its own (`Router::rails`, the `rail` note).

use astar::scene::Class;
use astar::{route, Cfg, Routed, Scene};

/// every_field.json: four layers, GND's plane on In1.Cu, In2.Cu empty; the scene declares VCC a rail.
fn four_layers() -> Scene {
    Scene::load(&format!("{}/tests/scenes/every_field.json", env!("CARGO_MANIFEST_DIR"))).unwrap()
}

/// The same board with nothing declared.
fn none_declared() -> Scene {
    let mut sc = four_layers();
    for n in sc.nets.iter_mut().filter(|n| n.class == Class::Rail) {
        n.class = Class::Signal;
    }
    sc
}

fn whole(sc: Scene, cfg: &Cfg) -> Routed {
    let routed = route(sc, cfg).unwrap();
    assert!(routed.open_nets().is_empty());
    assert_eq!(routed.exit_code(false), astar::exit::WHOLE);
    routed
}

/// What the run says of the rails, and the nets it drew copper for (the plan's `planes`).
fn said(r: &Routed) -> (Vec<String>, Vec<String>) {
    let p = astar::json::parse(&r.plan()).unwrap();
    (r.lines(false).into_iter().filter(|l| l.starts_with("astar: rail:")).collect(), p.get("planes").arr().iter().map(|q| q.get("net").s().unwrap().to_string()).collect())
}

/// A net's track length in the plan, mm.
fn track(r: &Routed, net: &str) -> f64 {
    let p = astar::json::parse(&r.plan()).unwrap();
    let n = p.get("nets").arr().iter().find(|n| n.get("name").s() == Some(net)).unwrap();
    n.get("tracks").arr().iter().flat_map(|t| t.get("path").arr()).map(|s| if s.get("line").arr().is_empty() { s.get("arc").nums() } else { s.get("line").nums() }).map(|v| (v[v.len() - 2] - v[0]).hypot(v[v.len() - 1] - v[1])).sum()
}

#[test]
fn a_board_that_declares_no_rail_has_none_and_the_run_says_so() {
    // VCC is still in a class with a wider track, still has seven pads and still has its name
    let (lines, drew) = said(&whole(none_declared(), &Cfg::default()));
    assert_eq!(lines, ["astar: rail: the design declares no rails (--rails NET[,NET]: the circuit file's power line, as pcb astar passes it)"]);
    assert!(drew.iter().all(|n| n == "GND"), "{:?}", drew);
    // a net the board does not have cannot be declared
    assert!(route(none_declared(), &Cfg { rails: vec!["NOPE".into()], ..Cfg::default() }).is_err());
}

#[test]
fn a_declared_rail_with_no_pour_declared_is_track_and_no_pour_is_drawn_for_it() {
    // declared by the scene, and the same board declared by the run: In2.Cu is empty, and stays empty
    for (sc, cfg) in [(four_layers(), Cfg::default()), (none_declared(), Cfg { rails: vec!["VCC".into()], ..Cfg::default() })] {
        let r = whole(sc, &cfg);
        let (lines, drew) = said(&r);
        assert_eq!(lines.len(), 1);
        assert!(lines[0].starts_with("astar: rail: no pour is declared for VCC: routed as track. A rail's pour is a zone drawn on the board"), "{}", lines[0]);
        assert!(drew.iter().all(|n| n == "GND"), "{:?}", drew);
        assert!(track(&r, "VCC") > 10.0);
    }
}

#[test]
fn rails_poured_as_the_design_declares_are_used_several_on_one_layer() {
    // the board draws two pours on In2.Cu: VCC's over the whole board, and AUX's over a region of it,
    // filled first. Both are rails, both lean on their pours, and nothing is said
    let mut sc = four_layers();
    let (vcc, aux) = (sc.nets.iter().position(|n| n.name == "VCC").unwrap(), sc.nets.iter().position(|n| n.name == "AUX").unwrap());
    sc.draw_pour(vcc, 2);
    sc.draw_pour(aux, 2);
    let z = sc.copper.zones.last_mut().unwrap();
    z.outline = vec![(9.0, 5.5), (12.0, 5.5), (12.0, 10.0), (9.0, 10.0)];
    z.priority = 1;
    let wired = whole(four_layers(), &Cfg { rails: vec!["AUX".into()], ..Cfg::default() });
    let r = whole(sc, &Cfg { rails: vec!["AUX".into()], ..Cfg::default() });
    assert!(said(&r).0.is_empty(), "{:?}", said(&r).0);
    assert!(track(&r, "VCC") < 0.5 * track(&wired, "VCC"), "VCC: {} mm poured, {} mm wired", track(&r, "VCC"), track(&wired, "VCC"));
    // a layer the run names outright is a declaration too
    let r = whole(four_layers(), &Cfg { planes: vec![("VCC".into(), vec!["In2.Cu".into()])], ..Cfg::default() });
    assert!(said(&r).0.is_empty());
}
