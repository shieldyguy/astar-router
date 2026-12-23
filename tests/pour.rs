//! How a pour is used: copper to go down into, crossed only where the way round is dearer; and what
//! is said of a ground the board draws no pour for.
//!
//! The scenes are one 20 x 10 mm board of two layers: a wall down the middle of the front that SIG can
//! pass only on the back, and GND's four pads in the corners of the front.

use astar::json::J;
use astar::{route, Cfg, Scene};

fn plan(name: &str, cfg: &Cfg) -> J {
    let routed = route(Scene::load(&format!("{}/tests/scenes/{}", env!("CARGO_MANIFEST_DIR"), name)).unwrap(), cfg).unwrap();
    assert!(routed.open_nets().is_empty());
    astar::json::parse(&routed.plan()).unwrap()
}

/// A net's track length on one layer, mm, and how many vias it has.
fn copper(plan: &J, net: &str, layer: &str) -> (f64, usize) {
    let n = plan.get("nets").arr().iter().find(|n| n.get("name").s() == Some(net)).unwrap();
    let mut mm = 0.0;
    for t in n.get("tracks").arr().iter().filter(|t| t.get("layer").s() == Some(layer)) {
        for s in t.get("path").arr() {
            let v = if s.get("line").arr().is_empty() { s.get("arc").nums() } else { s.get("line").nums() };
            mm += (v[v.len() - 2] - v[0]).hypot(v[v.len() - 1] - v[1]);
        }
    }
    (mm, n.get("vias").arr().len())
}

fn note<'a>(plan: &'a J, kind: &str) -> Option<&'a J> {
    plan.get("notes").arr().iter().find(|n| n.get("kind").s() == Some(kind))
}

#[test]
fn a_pour_is_gone_down_into_and_crossed_no_further_than_it_must_be() {
    let p = plan("pour_bottom.json", &Cfg::default());
    // GND is poured on the back: each of its pads goes down to it by a via beside itself, and no pad is
    // wired to another
    let (front, vias) = copper(&p, "GND", "F.Cu");
    assert_eq!(vias, 4);
    assert!(front < 4.0 && copper(&p, "GND", "B.Cu").0 == 0.0, "{} mm on the front", front);
    // SIG crosses the wall on the back and comes straight up again: it does not run on across the pour
    let (back, _) = copper(&p, "SIG", "B.Cu");
    assert!(back < 2.5, "{} mm of SIG on the back", back);
    assert!(note(&p, "ground").is_none());
}

#[test]
fn a_fill_piece_cut_off_from_the_rest_is_linked_once_and_its_pads_go_down_into_it() {
    // pour_bottom.json without its wall, and the back's pour cut in two down the middle by an area that
    // bars fill (x 9.6 to 10.4): the pads on the left stand over one piece, those on the right over the
    // other, and no fill joins the two
    let name = format!("{}/tests/scenes/pour_cut.json", env!("CARGO_MANIFEST_DIR"));
    let text = std::fs::read_to_string(&name).unwrap();
    let sc = Scene::parse(&text).unwrap();
    let routed = route(sc.clone(), &Cfg::default()).unwrap();
    assert!(routed.open_nets().is_empty(), "{:?}", routed.open_nets());
    let plan = routed.plan();
    let p = astar::json::parse(&plan).unwrap();
    let gnd = p.get("nets").arr().iter().find(|n| n.get("name").s() == Some("GND")).unwrap();
    // every pad goes down into the piece under it, by a via beside itself
    let vias: Vec<(f64, f64)> = gnd.get("vias").arr().iter().map(|v| (v.get("at").arr()[0].f().unwrap(), v.get("at").arr()[1].f().unwrap())).collect();
    assert_eq!(vias.len(), 4, "{:?}", vias);
    for pad in [(2.0, 2.0), (18.0, 8.0), (2.0, 8.0), (18.0, 2.0)] {
        assert!(vias.iter().any(|v| (v.0 - pad.0).hypot(v.1 - pad.1) < 1.5), "no via at {:?}: {:?}", pad, vias);
    }
    // and the two pieces are joined once, by one track that crosses the cut: fill to fill, and no pad
    // is wired to a pad across it
    let crossing: Vec<Vec<f64>> = gnd.get("tracks").arr().iter().map(|t| t.get("path").arr().iter().flat_map(|s| if s.get("line").arr().is_empty() { s.get("arc").nums() } else { s.get("line").nums() }).collect::<Vec<f64>>()).filter(|v| v.iter().step_by(2).any(|&x| x < 9.6) && v.iter().step_by(2).any(|&x| x > 10.4)).collect();
    assert_eq!(crossing.len(), 1, "{}", plan);
    // astar's own check, which works the joins out apart from the router, finds every net whole
    let planes = astar::check::scene_planes(&astar::json::parse(&text).unwrap(), &sc);
    let read = astar::check::plan::Plan::from_json(&p).unwrap();
    let r = astar::check::check(&sc, &read, &planes);
    assert_eq!(r.joined, r.nets, "{:?}", r.findings);
}

fn wired() -> Cfg {
    Cfg { tracks: vec!["GND".into()], ..Cfg::default() }
}

#[test]
fn a_board_poured_on_every_layer_is_priced_as_one_with_no_pour() {
    // with GND poured on both layers no layer is the better one to cross on: SIG runs as it does on the
    // bare board
    let (both, none) = (plan("pour_both.json", &Cfg::default()), plan("pour_none.json", &wired()));
    for layer in ["F.Cu", "B.Cu"] {
        assert_eq!(copper(&both, "SIG", layer), copper(&none, "SIG", layer));
    }
}

fn refusal(sc: Scene, cfg: &Cfg) -> String {
    match route(sc, cfg) {
        Err(astar::Error::BadInput(said)) => said,
        _ => panic!("routed"),
    }
}

#[test]
fn a_ground_the_board_draws_no_pour_for_is_refused_and_the_refusal_names_the_verb() {
    // two layers and four: no pour is drawn and no layer picked, on either
    let two = Scene::load(&format!("{}/tests/scenes/pour_none.json", env!("CARGO_MANIFEST_DIR"))).unwrap();
    for sc in [two, four_layers_no_ground()] {
        let said = refusal(sc, &Cfg::default());
        assert!(said.starts_with("GND has no pour on this board, and astar draws none: pcb pour BOARD --add GND LAYER draws it"), "{}", said);
        assert!(said.contains("pcb via BOARD GND") && said.contains("--tracks GND") && said.contains("--drops GND"), "{}", said);
    }
    // the same board with the pour drawn is routed, and the plan draws nothing
    let p = plan("pour_bottom.json", &Cfg::default());
    assert!(p.get("planes").arr().is_empty());
    // a net the board does not have cannot be wired
    let two = Scene::load(&format!("{}/tests/scenes/pour_none.json", env!("CARGO_MANIFEST_DIR"))).unwrap();
    assert!(refusal(two, &Cfg { tracks: vec!["NOPE".into()], ..Cfg::default() }).starts_with("--tracks NOPE"));
}

#[test]
fn a_ground_can_be_wired_as_a_net_and_that_is_said() {
    let p = plan("pour_none.json", &wired());
    assert!(p.get("planes").arr().is_empty());
    let n = note(&p, "ground").expect("the ground note");
    assert_eq!(n.get("net").s(), Some("GND"));
    assert!(copper(&p, "GND", "F.Cu").0 + copper(&p, "GND", "B.Cu").0 > 20.0);
}

/// every_field.json, four layers, with the ground plane its designer drew taken off.
fn four_layers_no_ground() -> Scene {
    let text = std::fs::read_to_string(format!("{}/tests/scenes/every_field.json", env!("CARGO_MANIFEST_DIR"))).unwrap();
    let mut j = astar::json::parse(&text).unwrap();
    let empty = |j: &mut J, a: &str, b: &str| {
        let J::Obj(top) = j else { panic!() };
        let J::Obj(inner) = &mut top.iter_mut().find(|(k, _)| k == a).unwrap().1 else { panic!() };
        inner.iter_mut().find(|(k, _)| k == b).unwrap().1 = J::Arr(Vec::new());
    };
    empty(&mut j, "stack", "planes");
    empty(&mut j, "copper", "zones");
    Scene::from_json(&j).unwrap()
}

#[test]
fn a_wired_ground_on_four_layers_gets_no_layer() {
    let routed = route(four_layers_no_ground(), &wired()).unwrap();
    let p = astar::json::parse(&routed.plan()).unwrap();
    assert!(p.get("planes").arr().is_empty());
}

#[test]
fn a_net_joined_off_the_board_gets_a_via_a_pad_and_nothing_else() {
    let cfg = Cfg { drops: vec!["GND".to_string()], ..Cfg::default() };
    let p = plan("pour_none.json", &cfg);
    let planes = p.get("planes").arr();
    assert_eq!(planes.len(), 1);
    assert_eq!((planes[0].get("net").s(), planes[0].get("layer").s(), planes[0].get("host").b()), (Some("GND"), Some("B.Cu"), true));
    let (front, vias) = copper(&p, "GND", "F.Cu");
    assert_eq!(vias, 4);
    assert!(front < 4.0 && copper(&p, "GND", "B.Cu").0 == 0.0);
    assert!(note(&p, "drops").is_some() && note(&p, "ground").is_none());
    // the host's pour is under the whole board: SIG crosses it no further than it must, as it does a
    // pour drawn on the board
    assert!(copper(&p, "SIG", "B.Cu").0 < 2.5);
    // a net the board does not have is refused
    let bad = Cfg { drops: vec!["NOPE".to_string()], ..Cfg::default() };
    assert!(route(Scene::load(&format!("{}/tests/scenes/pour_none.json", env!("CARGO_MANIFEST_DIR"))).unwrap(), &bad).is_err());
}

/// The vias of a net joined off the board stand on a layer that carries other nets' tracks (a plane's own
/// layer carries none): astar's exact check finds them legal.
#[test]
fn the_drops_of_a_hosted_net_are_legal() {
    let dir = std::env::temp_dir().join(format!("astar-pour-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let (scene, plan) = (format!("{}/tests/scenes/pour_none.json", env!("CARGO_MANIFEST_DIR")), dir.join("plan.json"));
    let run = |args: &[&str]| std::process::Command::new(env!("CARGO_BIN_EXE_astar")).args(args).output().unwrap();
    let routed = run(&["route", &scene, plan.to_str().unwrap(), "--drops", "GND"]);
    assert_eq!(routed.status.code(), Some(0), "{}", String::from_utf8_lossy(&routed.stderr));
    let checked = run(&["check", &scene, plan.to_str().unwrap()]);
    std::fs::remove_dir_all(&dir).ok();
    assert_eq!(checked.status.code(), Some(0), "{}{}", String::from_utf8_lossy(&checked.stdout), String::from_utf8_lossy(&checked.stderr));
}

/// The plane scene (`plane_relief.json`) with a fourth neighbour's pin, of no net, where the last spoke
/// of J1.2's relief ran: no spoke is left, and whatever else the route lays the pin needs two tracks.
fn relief_with_a_fourth_pin() -> J {
    let text = std::fs::read_to_string(format!("{}/tests/scenes/plane_relief.json", env!("CARGO_MANIFEST_DIR"))).unwrap();
    let mut j = astar::json::parse(&text).unwrap();
    let J::Obj(top) = &mut j else { panic!() };
    let J::Arr(pads) = &mut top.iter_mut().find(|(k, _)| k == "pads").unwrap().1 else { panic!() };
    pads.push(astar::json::parse(r#"{"ref": "J1", "num": "5", "net": "", "at": [11.42, 7.42], "fp": [11.42, 7.42], "size": [1.7, 1.7], "tht": true, "drill": 1.0, "spoke_angle": 45, "shape": {"circle": [11.42, 7.42, 0.85]}}"#).unwrap());
    j
}

/// A plane meets its net's through-hole pins by reliefs, and KiCad wants two spokes of a relief to
/// reach the fill. J1.2 is a ground pin whose spokes three neighbours' pins cut (KiCad: one left, a
/// starved relief). It gets short tracks of its own on the plane's layer, each a different way, which
/// KiCad counts as spokes: as many as make two ways into the fill with the spokes it has left. One
/// where the last spoke is whole, as on this board, whose route stands no via; two where a via of
/// another net stands in that one too, or where a fourth neighbour's pin cuts it. A pin with room all
/// round gets none.
#[test]
fn a_plane_pin_with_too_few_spokes_gets_tracks_of_its_own_on_the_plane_layer() {
    let stubs_of = |p: &J| -> Vec<Vec<f64>> {
        p.get("nets").arr().iter().filter(|n| n.get("name").s() == Some("GND")).flat_map(|n| n.get("tracks").arr().to_vec()).filter(|t| t.get("layer").s() == Some("In1.Cu")).map(|t| t.get("path").arr()[0].get("line").arr().iter().map(|v| v.f().unwrap()).collect()).collect()
    };
    let way = |s: &Vec<f64>| {
        let (dx, dy) = (s[2] - s[0], s[3] - s[1]);
        let l = (dx * dx + dy * dy).sqrt();
        (dx / l, dy / l)
    };
    // three neighbours, and no via on the board: the last spoke is whole, and one track is laid. (A
    // route that stands a via by the pin is another board: with the via in the last spoke the pin
    // needs two, and this case is to be looked at again)
    let p = plan("plane_relief.json", &Cfg::default());
    assert!(p.get("nets").arr().iter().all(|n| n.get("vias").arr().is_empty()), "the route of this board stands a via");
    let stubs = stubs_of(&p);
    assert_eq!(stubs.len(), 1, "{:?}", stubs);
    for s in &stubs {
        assert_eq!((s[0], s[1]), (10.0, 6.0), "from the pin's middle");
    }
    // a fourth neighbour's pin, of no net, where the last spoke ran: two tracks, two ways
    let routed = route(Scene::from_json(&relief_with_a_fourth_pin()).unwrap(), &Cfg::default()).unwrap();
    assert!(routed.open_nets().is_empty());
    let stubs = stubs_of(&astar::json::parse(&routed.plan()).unwrap());
    assert_eq!(stubs.len(), 2, "{:?}", stubs);
    for s in &stubs {
        assert_eq!((s[0], s[1]), (10.0, 6.0), "from the pin's middle");
    }
    let (a, b) = (way(&stubs[0]), way(&stubs[1]));
    assert!(a.0 * b.0 + a.1 * b.1 < 0.7, "two ways, not one track twice: {:?}", stubs);
    // without the neighbours the relief has its four spokes and nothing is laid
    let text = std::fs::read_to_string(format!("{}/tests/scenes/plane_relief.json", env!("CARGO_MANIFEST_DIR"))).unwrap();
    let mut j = astar::json::parse(&text).unwrap();
    let J::Obj(top) = &mut j else { panic!() };
    let J::Arr(pads) = &mut top.iter_mut().find(|(k, _)| k == "pads").unwrap().1 else { panic!() };
    pads.retain(|q| q.get("net").s() == Some("GND"));
    let routed = route(Scene::from_json(&j).unwrap(), &Cfg::default()).unwrap();
    let free = astar::json::parse(&routed.plan()).unwrap();
    assert!(free.get("nets").arr().iter().all(|n| n.get("tracks").arr().iter().all(|t| t.get("layer").s() != Some("In1.Cu"))));
}

/// A scene with a plan's copper as the board's own: each net's tracks and vias, with its net.
fn carrying(scene: &J, plan: &J) -> Scene {
    let mut j = scene.clone();
    let with_net = |x: &J, net: &str| {
        let J::Obj(o) = x else { panic!() };
        J::Obj(o.iter().cloned().chain(std::iter::once(("net".to_string(), J::Str(net.to_string())))).collect())
    };
    let J::Obj(top) = &mut j else { panic!() };
    let J::Obj(copper) = &mut top.iter_mut().find(|(k, _)| k == "copper").unwrap().1 else { panic!() };
    for (key, of) in [("tracks", "tracks"), ("vias", "vias")] {
        let J::Arr(own) = &mut copper.iter_mut().find(|(k, _)| k == key).unwrap().1 else { panic!() };
        for n in plan.get("nets").arr() {
            own.extend(n.get(of).arr().iter().map(|x| with_net(x, n.get("name").s().unwrap())));
        }
    }
    Scene::from_json(&j).unwrap()
}

/// A board that was routed carries the tracks that run gave a starved relief, and they are spokes as
/// they were when they were laid: a route of that board lays none again. (Counted as the run's own
/// tracks only, each read of such a board laid them once more on top, and a part moved by nothing on
/// it wrote a board that differed.) The plane scene of the test above with its fourth pin, where the
/// relief needs two tracks on any route, with its plan's copper as the board's own.
#[test]
fn a_board_that_carries_its_relief_tracks_is_given_none_again() {
    let scene = relief_with_a_fourth_pin();
    let routed = route(Scene::from_json(&scene).unwrap(), &Cfg::default()).unwrap();
    assert!(routed.open_nets().is_empty());
    let first = astar::json::parse(&routed.plan()).unwrap();
    let gnd = first.get("nets").arr().iter().find(|n| n.get("name").s() == Some("GND")).unwrap();
    assert_eq!(gnd.get("tracks").arr().iter().filter(|t| t.get("layer").s() == Some("In1.Cu")).count(), 2, "the scene's relief gets its two tracks");
    assert_eq!(gnd.get("tracks").arr().len(), 2, "and GND has no other track");
    let again = route(carrying(&scene, &first), &Cfg::default()).unwrap();
    assert!(again.open_nets().is_empty());
    let p = astar::json::parse(&again.plan()).unwrap();
    for n in p.get("nets").arr() {
        assert!(n.get("tracks").arr().is_empty() && n.get("vias").arr().is_empty(), "{} is laid copper on a board that is joined: {:?}", n.get("name").s().unwrap_or(""), astar::json::write(n.get("tracks")));
    }
    // and with one of the two taken off the board, the one that is missing is laid, another way than
    // the one that stands
    let mut one = first.clone();
    let J::Obj(top) = &mut one else { panic!() };
    let J::Arr(nets) = &mut top.iter_mut().find(|(k, _)| k == "nets").unwrap().1 else { panic!() };
    let J::Obj(gnd) = nets.iter_mut().find(|n| n.get("name").s() == Some("GND")).unwrap() else { panic!() };
    let J::Arr(tracks) = &mut gnd.iter_mut().find(|(k, _)| k == "tracks").unwrap().1 else { panic!() };
    let stood = tracks.remove(0);
    let stands = tracks[0].get("path").arr()[0].get("line").nums();
    let p = astar::json::parse(&route(carrying(&scene, &one), &Cfg::default()).unwrap().plan()).unwrap();
    let laid: Vec<Vec<f64>> = p.get("nets").arr().iter().filter(|n| n.get("name").s() == Some("GND")).flat_map(|n| n.get("tracks").arr().to_vec()).map(|t| t.get("path").arr()[0].get("line").nums()).collect();
    assert_eq!(laid.len(), 1, "one spoke is missing and one track is laid: {:?} (taken off: {})", laid, astar::json::write(&stood));
    let way = |s: &[f64]| {
        let (dx, dy) = (s[2] - s[0], s[3] - s[1]);
        let l = (dx * dx + dy * dy).sqrt();
        (dx / l, dy / l)
    };
    let (a, b) = (way(&laid[0]), way(&stands));
    assert!(a.0 * b.0 + a.1 * b.1 < 0.7, "laid {:?} on the way of the one that stands, {:?}", laid[0], stands);
}
