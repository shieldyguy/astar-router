//! Copper already on the board is part of its net: what it joins is joined, and new copper starts and
//! ends on it.
//!
//! The scene (tests/scenes/old_copper.json), 20 x 10 mm, tracks on the front only (the back is G's plane):
//!
//!     A1 ====== A2            A3 ==== (a stub out of A3, to x = 14)        y = 3.03, off the grid
//!     B1                                              B2                   y = 6
//!                    ----  a piece of B no pad stands on, x 9..11          y = 7.537, off the grid
//!     G1 === via                 G3 ========= G2                           y = 9

use astar::json::J;
use astar::{route, Cfg, Scene};

fn scene() -> String {
    format!("{}/tests/scenes/old_copper.json", env!("CARGO_MANIFEST_DIR"))
}

fn plan() -> J {
    let routed = route(Scene::load(&scene()).unwrap(), &Cfg::default()).unwrap();
    assert!(routed.open_nets().is_empty());
    astar::json::parse(&routed.plan()).unwrap()
}

/// A net's new copper: every piece as (x0, y0, x1, y1), and its vias.
fn copper(plan: &J, net: &str) -> (Vec<[f64; 4]>, usize) {
    let n = plan.get("nets").arr().iter().find(|n| n.get("name").s() == Some(net)).unwrap();
    let mut pieces = Vec::new();
    for t in n.get("tracks").arr() {
        for s in t.get("path").arr() {
            let v = if s.get("line").arr().is_empty() { s.get("arc").nums() } else { s.get("line").nums() };
            pieces.push([v[0], v[1], v[v.len() - 2], v[v.len() - 1]]);
        }
    }
    (pieces, n.get("vias").arr().len())
}

fn length(pieces: &[[f64; 4]]) -> f64 {
    pieces.iter().map(|p| (p[2] - p[0]).hypot(p[3] - p[1])).sum()
}

#[test]
fn pads_that_old_copper_joins_get_no_track_and_a_stub_is_gone_on_from() {
    let p = plan();
    // A1 and A2 are joined already; A3's stub ends at x = 14. All that is laid is the 6 mm between the
    // stub's end and A2, on the old copper's own line (which is off the grid)
    let (a, vias) = copper(&p, "A");
    assert_eq!(vias, 0);
    assert!((length(&a) - 6.0).abs() < 0.3, "{:?}", a);
    assert!(a.iter().all(|s| s[0] > 7.6 && s[2] > 7.6 && s[0] < 14.1 && s[2] < 14.1), "{:?}", a);
    assert!(a.iter().all(|s| (s[1] - 3.03).abs() < 1e-6 && (s[3] - 3.03).abs() < 1e-6), "{:?}", a);
    let kept = p.get("notes").arr().iter().find(|n| n.get("kind").s() == Some("kept")).expect("the kept note");
    assert!(kept.get("detail").s().unwrap().contains("5 tracks and 1 vias"));
}

#[test]
fn old_copper_no_pad_stands_on_is_joined_to_its_net() {
    let p = plan();
    // B's own two pads take 16 mm; the piece at y = 7.5 is reached by a branch that ends on it
    let (b, _) = copper(&p, "B");
    // (on its own middle line, which no node stands on: y = 7.537)
    assert!(b.iter().any(|s| [(s[0], s[1]), (s[2], s[3])].iter().any(|e| (e.1 - 7.537).abs() < 1e-6 && e.0 > 8.9 && e.0 < 11.2)), "{:?}", b);
    assert!(length(&b) < 19.0, "{:?}", b);
    assert!(p.get("notes").arr().iter().all(|n| n.get("kind").s() != Some("loose")));
}

#[test]
fn a_plane_pad_old_copper_takes_down_gets_no_via_of_its_own() {
    let p = plan();
    // G1 has a track to a via in the plane: nothing is laid for it. G2 and G3 are joined by a track:
    // one via takes both down, from a point on that track
    let (g, vias) = copper(&p, "G");
    assert_eq!(vias, 1);
    assert!(length(&g) < 1.5 && g.iter().all(|s| s[0] > 11.9 && s[0] < 16.1), "{:?}", g);
}

/// astar's own exact check takes the board's copper with the plan's: the nets are whole and clear.
#[test]
fn the_board_with_its_old_copper_checks_clean() {
    let dir = std::env::temp_dir().join(format!("astar-old-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let plan = dir.join("plan.json");
    let run = |args: &[&str]| std::process::Command::new(env!("CARGO_BIN_EXE_astar")).args(args).output().unwrap();
    let routed = run(&["route", &scene(), plan.to_str().unwrap()]);
    assert_eq!(routed.status.code(), Some(0), "{}", String::from_utf8_lossy(&routed.stderr));
    let checked = run(&["check", &scene(), plan.to_str().unwrap()]);
    std::fs::remove_dir_all(&dir).ok();
    assert_eq!(checked.status.code(), Some(0), "{}{}", String::from_utf8_lossy(&checked.stdout), String::from_utf8_lossy(&checked.stderr));
}

/// tests/scenes/old_touch.json: copper that touches is joined, as KiCad counts it (the gate asks KiCad the
/// same of this scene, tests/touch_judge.py). E: a tie from a pin whose round end lies on the thermal pad,
/// its middle line 0.05 mm short of it. C: a track that runs over a pad, off its middle, with no end on it.
/// X: two tracks that cross. P: pads that lie on each other with no track at all. None of them gets new
/// copper. N: a tie that stops 0.01 mm clear of its pad is not joined, and is.
#[test]
fn copper_that_touches_is_joined_as_kicad_counts_it() {
    let path = format!("{}/tests/scenes/old_touch.json", env!("CARGO_MANIFEST_DIR"));
    let routed = route(Scene::load(&path).unwrap(), &Cfg::default()).unwrap();
    assert!(routed.open_nets().is_empty());
    let plan = astar::json::parse(&routed.plan()).unwrap();
    for net in ["E", "C", "X", "P"] {
        let new = plan.get("nets").arr().iter().find(|n| n.get("name").s() == Some(net)).map_or(0, |n| n.get("tracks").arr().len() + n.get("vias").arr().len());
        assert_eq!(new, 0, "{} is joined as it stands, and got new copper", net);
    }
    let (pieces, _) = copper(&plan, "N");
    assert!(!pieces.is_empty(), "N's tie stops clear of its pad: it is to be joined");
    // astar's own check, which reads the copper anew, finds the nets whole
    let dir = std::env::temp_dir().join(format!("astar-touch-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("plan.json");
    std::fs::write(&file, routed.plan()).unwrap();
    let checked = std::process::Command::new(env!("CARGO_BIN_EXE_astar")).args(["check", &path, file.to_str().unwrap()]).output().unwrap();
    std::fs::remove_dir_all(&dir).ok();
    assert_eq!(checked.status.code(), Some(0), "{}{}", String::from_utf8_lossy(&checked.stdout), String::from_utf8_lossy(&checked.stderr));
}

/// A pad that lies on old copper of another net is a short the board came with. astar moves no old
/// copper: it says so, and the run is not called whole (exit 5, `exit::UNSURE`).
#[test]
fn a_short_the_board_came_with_is_said_and_the_run_is_not_whole() {
    let text = std::fs::read_to_string(scene()).unwrap();
    // a track of A over B's pad RB.1 at (2, 6)
    let shorted = text.replacen("\"tracks\": [", "\"tracks\": [{\"net\": \"A\", \"layer\": \"F.Cu\", \"width\": 0.2, \"path\": [{\"line\": [2, 3.03, 2, 6]}]}, ", 1);
    assert_ne!(text, shorted);
    let run = |scene: &str| {
        let dir = std::env::temp_dir().join(format!("astar-short-test-{}-{}", std::process::id(), scene.len()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("scene.json");
        std::fs::write(&file, scene).unwrap();
        let routed = route(Scene::load(file.to_str().unwrap()).unwrap(), &Cfg::default()).unwrap();
        std::fs::remove_dir_all(&dir).ok();
        let plan = astar::json::parse(&routed.plan()).unwrap();
        let shorts: Vec<String> = plan.get("notes").arr().iter().filter(|n| n.get("kind").s() == Some("short")).map(|n| n.get("detail").s().unwrap().to_string()).collect();
        (routed.exit_code(false), shorts)
    };
    assert_eq!(run(&text), (astar::exit::WHOLE, vec![]));
    let (code, shorts) = run(&shorted);
    assert_eq!(code, astar::exit::UNSURE);
    assert!(shorts.len() == 1 && shorts[0].contains("RB.1 lies on copper of A"), "{:?}", shorts);
}

/// An exposed pad whose thermal vias stand on the board already (`pcb thermal`, before the route) is down
/// to its pour on the other side: it gets no via of its own, as a plane's pad gets none. The scene: 20 x 10
/// mm, two layers, GND poured on the back; U1's 2.8 mm exposed pad at (10, 5) on GND inside a ring of its
/// part's pins, four vias of GND in it, and a GND pad at (3, 5) on the front.
#[test]
fn an_exposed_pad_old_vias_take_down_to_an_outer_pour_gets_no_via_of_its_own() {
    let pad = |r: &str, num: &str, net: &str, x: f64, y: f64, w: f64, h: f64| {
        let net = if net.is_empty() { String::new() } else { format!(r#", "net": "{net}""#) };
        let (x0, y0, x1, y1) = (x - w / 2.0, y - h / 2.0, x + w / 2.0, y + h / 2.0);
        format!(
            r#"{{"ref": "{r}", "num": "{num}", "at": [{x}, {y}], "fp": [10, 5], "size": [{w}, {h}], "tht": false, "shape": {{"poly": [[{x0}, {y0}], [{x1}, {y0}], [{x1}, {y1}], [{x0}, {y1}]], "r": 0}}{net}}}"#
        )
    };
    let pads = [
        pad("U1", "29", "GND", 10.0, 5.0, 2.8, 2.8),
        pad("U1", "1", "", 7.9, 5.0, 0.8, 0.25),
        pad("U1", "8", "", 10.0, 7.1, 0.25, 0.8),
        pad("U1", "15", "", 12.1, 5.0, 0.8, 0.25),
        pad("U1", "22", "", 10.0, 2.9, 0.25, 0.8),
        pad("C1", "2", "GND", 3.0, 5.0, 0.6, 0.6),
    ];
    let vias: Vec<String> = [(9.4, 4.4), (10.6, 4.4), (9.4, 5.6), (10.6, 5.6)]
        .iter()
        .map(|(x, y)| format!(r#"{{"net": "GND", "at": [{x}, {y}], "size": 0.6, "drill": 0.3}}"#))
        .collect();
    let text = format!(
        r#"{{"version": 2, "units": "mm", "source": {{"name": "thermal"}}, "stack": {{"copper": ["F.Cu", "B.Cu"], "planes": []}},
        "outline": [{{"line": [0, 0, 20, 0]}}, {{"line": [20, 0, 20, 10]}}, {{"line": [20, 10, 0, 10]}}, {{"line": [0, 10, 0, 0]}}],
        "rules": {{"track": 0.2, "clearance": 0.15, "via": 0.6, "drill": 0.3, "edge": 0.3, "hole_clearance": 0.25, "hole_to_hole": 0.25}},
        "nets": [{{"name": "GND", "role": "ground"}}],
        "pads": [{}],
        "copper": {{"tracks": [], "vias": [{}], "zones": [{{"net": "GND", "layer": "B.Cu", "outline": [[0.3, 0.3], [19.7, 0.3], [19.7, 9.7], [0.3, 9.7]], "clearance": 0.2, "min_width": 0.2, "pads": "solid"}}]}}}}"#,
        pads.join(", "),
        vias.join(", ")
    );
    let j = astar::json::parse(&text).unwrap();
    let routed = route(Scene::from_json(&j).unwrap(), &Cfg::default()).unwrap();
    assert!(routed.open_nets().is_empty());
    let plan = astar::json::parse(&routed.plan()).unwrap();
    let n = plan.get("nets").arr().iter().find(|n| n.get("name").s() == Some("GND")).unwrap();
    let at: Vec<Vec<f64>> = n.get("vias").arr().iter().map(|v| v.get("at").nums()).collect();
    // C1 goes down by a via beside itself; none of GND's new vias is in U1's exposed pad
    assert!(at.iter().all(|v| (v[0] - 10.0).abs() > 1.4 || (v[1] - 5.0).abs() > 1.4), "{:?}", at);
    assert_eq!(at.len(), 1, "{:?}", at);
}
