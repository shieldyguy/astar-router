//! A rail on a board with inner layers is a pour, never track (src/passes/pour.rs): which rails, which
//! layers, and what the run says of a rail it has no layer for.

use astar::json::J;
use astar::passes::pour::{plan, planes_most};
use astar::scene::Class;
use astar::{route, Cfg, Routed, Scene};

/// every_field.json: four layers, GND's plane on In1.Cu, the rail VCC (7 pads).
fn four_layers() -> Scene {
    Scene::load(&format!("{}/tests/scenes/every_field.json", env!("CARGO_MANIFEST_DIR"))).unwrap()
}

fn plan_of(r: &Routed) -> J {
    astar::json::parse(&r.plan()).unwrap()
}

/// (net, layer, is it a pour) of everything the plan draws.
fn drawn(p: &J) -> Vec<(String, String, bool)> {
    p.get("planes").arr().iter().map(|q| (q.get("net").s().unwrap().to_string(), q.get("layer").s().unwrap().to_string(), q.get("pour").b())).collect()
}

fn notes(p: &J, kind: &str) -> Vec<String> {
    p.get("notes").arr().iter().filter(|n| n.get("kind").s() == Some(kind)).map(|n| n.get("detail").s().unwrap().to_string()).collect()
}

/// A net's track length, mm.
fn track(p: &J, net: &str) -> f64 {
    let n = p.get("nets").arr().iter().find(|n| n.get("name").s() == Some(net)).unwrap();
    let mut mm = 0.0;
    for t in n.get("tracks").arr() {
        for s in t.get("path").arr() {
            let v = if s.get("line").arr().is_empty() { s.get("arc").nums() } else { s.get("line").nums() };
            mm += (v[v.len() - 2] - v[0]).hypot(v[v.len() - 1] - v[1]);
        }
    }
    mm
}

#[test]
fn on_a_board_with_inner_layers_the_rail_is_poured_and_the_run_says_so() {
    let routed = route(four_layers(), &Cfg::default()).unwrap();
    assert!(routed.open_nets().is_empty());
    let p = plan_of(&routed);
    // VCC is poured on the free inner layer, the one after the ground's
    assert!(drawn(&p).contains(&("VCC".to_string(), "In2.Cu".to_string(), true)), "{:?}", drawn(&p));
    // the plan says what was drawn and by which rule, and so does the run's own output
    let said = p.get("notes").arr().iter().find(|n| n.get("kind").s() == Some("planned") && n.get("net").s() == Some("VCC")).expect("the planned note").get("detail").s().unwrap().to_string();
    assert!(said.contains("a pour of it is drawn over the board on In2.Cu") && said.contains("on a board with inner layers a rail is a pour, never track"), "{}", said);
    assert!(routed.lines(false).iter().any(|l| l.starts_with("astar: planned: VCC: a pour of it is drawn over the board on In2.Cu")));
    // no rail is left as track, and nothing is said of a choice between two boards: there is one board
    assert!(notes(&p, "rail").is_empty() && notes(&p, "choice").is_empty(), "{:?} {:?}", notes(&p, "rail"), notes(&p, "choice"));
    assert!(!p.get("summary").get("note").s().unwrap_or("").contains("rail"));
    // the rail leans on its pour: its pads go down to it, and are not wired one to the next
    let wired = route(four_layers(), &Cfg { pour_pads: 0, ..Cfg::default() }).unwrap();
    assert!(track(&p, "VCC") < 0.5 * track(&plan_of(&wired), "VCC"), "{} mm poured, {} mm wired", track(&p, "VCC"), track(&plan_of(&wired), "VCC"));
    // astar's own check of the plan is clean
    assert_eq!(routed.exit_code(false), astar::exit::WHOLE);
}

#[test]
fn rails_wired_as_nets_because_the_run_says_so_are_named() {
    let routed = route(four_layers(), &Cfg { pour_pads: 0, ..Cfg::default() }).unwrap();
    let p = plan_of(&routed);
    assert!(!drawn(&p).iter().any(|d| d.0 == "VCC"), "{:?}", drawn(&p));
    assert_eq!(notes(&p, "rail"), ["1 rail is routed as track, as --pour 0 says: VCC (7 pads)"]);
    assert!(routed.lines(false).iter().any(|l| l == "astar: rail: 1 rail is routed as track, as --pour 0 says: VCC (7 pads)"));
}

#[test]
fn a_rail_no_inner_layer_is_free_for_is_track_and_the_run_says_why() {
    // the run gives the other inner layer to another net: nothing is left for VCC
    let routed = route(four_layers(), &Cfg { planes: vec![("AUX".into(), vec!["In2.Cu".into()])], ..Cfg::default() }).unwrap();
    let p = plan_of(&routed);
    assert!(!drawn(&p).iter().any(|d| d.0 == "VCC"), "{:?}", drawn(&p));
    let said = notes(&p, "rail");
    assert_eq!(said.len(), 1, "{:?}", said);
    assert!(said[0].starts_with("1 rail is routed as track at the class's width: no inner layer is free for it: In1.Cu GND's plane, In2.Cu AUX's plane (2 of 2 inner layers carry a plane or a pour, the most the board may have). Left as track: VCC (7 pads)."), "{}", said[0]);
    assert!(said[0].contains("--plane NET=LAYER gives one a layer"));
    assert!(track(&p, "VCC") > 5.0);
}

#[test]
fn a_board_of_two_layers_has_no_layer_for_a_rail_and_the_run_says_so() {
    // pour_none.json, two layers: its four-pad net as a rail, and four pads enough for a pour
    let mut sc = Scene::load(&format!("{}/tests/scenes/pour_none.json", env!("CARGO_MANIFEST_DIR"))).unwrap();
    let g = sc.nets.iter().position(|n| n.name == "GND").unwrap();
    sc.nets[g].class = Class::Rail;
    let routed = route(sc, &Cfg { pour_pads: 4, ..Cfg::default() }).unwrap();
    assert!(routed.open_nets().is_empty());
    let p = plan_of(&routed);
    assert!(drawn(&p).is_empty(), "{:?}", drawn(&p));
    assert_eq!(notes(&p, "rail"), ["1 rail is routed as track at the class's width: the board has no inner layer to pour a rail on: GND (4 pads)"]);
}

#[test]
fn the_rails_take_the_free_layers_most_pads_first_and_the_board_keeps_layers_for_signals() {
    assert_eq!([planes_most(1), planes_most(2), planes_most(4), planes_most(6)], [1, 2, 3, 4]);
    // the four-layer board made six: In1.Cu is GND's, In2.Cu to In4.Cu are free. Three rails: VCC (7
    // pads), AUX (3) and SIG (2)
    let mut sc = four_layers();
    sc.layers.splice(3..3, ["In3.Cu".to_string(), "In4.Cu".to_string()]);
    for t in sc.copper.tracks.iter_mut().filter(|t| t.layer == 3) {
        t.layer = 5;
    }
    for name in ["AUX", "SIG"] {
        let i = sc.nets.iter().position(|n| n.name == name).unwrap();
        sc.nets[i].class = Class::Rail;
    }
    let cfg = Cfg { pour_pads: 2, ..Cfg::default() };
    let rails = plan(&sc, &cfg);
    let given: Vec<(&str, &str)> = rails.give.iter().map(|&(n, l)| (sc.nets[n].name.as_str(), sc.layers[l].as_str())).collect();
    // three of four inner layers may carry copper for a net: the ground's and two rails'. The third
    // rail is track, and the last layer stays for signals
    assert_eq!(given, [("VCC", "In2.Cu"), ("AUX", "In3.Cu")]);
    assert_eq!(rails.said.len(), 1);
    assert!(rails.said[0].contains("In1.Cu GND's plane, In2.Cu VCC's pour, In3.Cu AUX's pour, In4.Cu stays for signals (3 of 4 inner layers carry a plane or a pour") && rails.said[0].contains("Left as track: SIG (2 pads)"), "{}", rails.said[0]);
    // a rail under the pad count is a wide track, and nothing is said of it; a rail with a pour drawn
    // on the board already has its copper
    let rails = plan(&sc, &Cfg::default());
    assert_eq!((rails.give.len(), rails.said.len()), (1, 0));
    let vcc = sc.nets.iter().position(|n| n.name == "VCC").unwrap();
    sc.draw_pour(vcc, 0);
    let rails = plan(&sc, &Cfg::default());
    assert!(rails.give.is_empty() && rails.said.is_empty());
}
