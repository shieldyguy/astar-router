//! A guide (`astar guide`, `route::guide`): one net taken from one pad to another through checkpoints, as
//! one track. A checkpoint is a place to pass, not a point; one no track can come to is moved to the
//! nearest place one can; a leg with no way is said and nothing is laid.

use astar::json::J;
use astar::route::Guide;
use astar::{route, Cfg, Scene};

fn scene(name: &str) -> String {
    format!("{}/tests/scenes/{}", env!("CARGO_MANIFEST_DIR"), name)
}

/// The settings of `astar guide --net S --from S1.1 --to S2.1 --through ...`.
fn guide(through: &[(f64, f64, Option<&str>)]) -> Cfg {
    let through = through.iter().map(|&(x, y, l)| (x, y, l.map(str::to_string))).collect();
    Cfg { nets: vec!["S".into()], guides: vec![Guide { net: "S".into(), from: "S1.1".into(), to: "S2.1".into(), through }], ..Cfg::default() }
}

/// S alone, with no guide.
fn plain() -> Cfg {
    Cfg { nets: vec!["S".into()], ..Cfg::default() }
}

/// A run's plan, how many faults astar's own check finds in it, and the run's exit code.
fn run(name: &str, cfg: &Cfg) -> (J, usize, i32) {
    let text = std::fs::read_to_string(scene(name)).unwrap();
    let sc = Scene::load(&scene(name)).unwrap();
    let mut asked = sc.clone();
    astar::route::ask(&mut asked, cfg);
    let routed = route(sc, cfg).unwrap();
    let plan = routed.plan();
    let (_, faults) = astar::check::of_run(&astar::json::parse(&text).unwrap(), &asked, &plan);
    (astar::json::parse(&plan).unwrap(), faults, routed.exit_code(false))
}

/// S's tracks: (layer, the pieces in order, each as its points: a line's two, an arc's three).
fn tracks(plan: &J) -> Vec<(String, Vec<Vec<(f64, f64)>>)> {
    let Some(net) = plan.get("nets").arr().iter().find(|n| n.get("name").s() == Some("S")) else { return Vec::new() };
    net.get("tracks")
        .arr()
        .iter()
        .map(|t| {
            let pieces = t.get("path").arr().iter().map(|s| {
                let piece = if s.get("line").arr().is_empty() { s.get("arc") } else { s.get("line") };
                let v: Vec<f64> = piece.arr().iter().map(|x| x.f().unwrap()).collect();
                v.chunks(2).map(|c| (c[0], c[1])).collect()
            });
            (t.get("layer").s().unwrap().to_string(), pieces.collect())
        })
        .collect()
}

fn vias(plan: &J) -> usize {
    plan.get("nets").arr().iter().find(|n| n.get("name").s() == Some("S")).unwrap().get("vias").arr().len()
}

fn note(plan: &J, kind: &str) -> String {
    let notes: Vec<&J> = plan.get("notes").arr().iter().filter(|n| n.get("kind").s() == Some(kind)).collect();
    assert_eq!(notes.len(), 1, "one {} note", kind);
    notes[0].get("detail").s().unwrap().to_string()
}

fn dist(a: (f64, f64), b: (f64, f64)) -> f64 {
    ((a.0 - b.0).powi(2) + (a.1 - b.1).powi(2)).sqrt()
}

/// How far a track's drawn points pass from a place (its lines' ends and its arcs' three points).
fn off(pieces: &[Vec<(f64, f64)>], at: (f64, f64)) -> f64 {
    let pts: Vec<(f64, f64)> = pieces.iter().flatten().copied().collect();
    pts.windows(2)
        .map(|w| {
            let (dx, dy) = (w[1].0 - w[0].0, w[1].1 - w[0].1);
            let l2 = dx * dx + dy * dy;
            let u = if l2 < 1e-12 { 0.0 } else { (((at.0 - w[0].0) * dx + (at.1 - w[0].1) * dy) / l2).clamp(0.0, 1.0) };
            dist((w[0].0 + u * dx, w[0].1 + u * dy), at)
        })
        .fold(f64::MAX, f64::min)
}

/// One track from end to end: every piece begins where the last ended (no stub, no copper laid twice).
fn chained(pieces: &[Vec<(f64, f64)>]) {
    for w in pieces.windows(2) {
        assert!(dist(w[0][w[0].len() - 1], w[1][0]) < 1e-6, "{:?} then {:?}", w[0], w[1]);
    }
}

/// And no kink in it: where one piece meets the next the heading turns by 45 degrees at most.
fn one_run(pieces: &[Vec<(f64, f64)>]) {
    chained(pieces);
    for w in pieces.windows(2) {
        let (a, b) = (&w[0], &w[1]);
        let (u, v) = ((a[a.len() - 1].0 - a[a.len() - 2].0, a[a.len() - 1].1 - a[a.len() - 2].1), (b[1].0 - b[0].0, b[1].1 - b[0].1));
        let cos = (u.0 * v.0 + u.1 * v.1) / (dist(u, (0.0, 0.0)) * dist(v, (0.0, 0.0)));
        assert!(cos > 0.7, "a turn of more than 45 degrees between {:?} and {:?}", a, b);
    }
}

/// A wall of W's copper on the front stands between S1 and S2. Round its foot is shorter than two vias
/// cost, so the plain route goes round, all on the front. A checkpoint on the back, under the wall, takes
/// the net straight across: the front to a via, the back under the wall, a via, the front to the pad.
#[test]
fn a_checkpoint_takes_a_net_the_short_way_the_plain_route_goes_round() {
    let (p, faults, code) = run("guide_round.json", &plain());
    assert_eq!((faults, code, vias(&p)), (0, 0, 0));
    let round = tracks(&p);
    assert!(round.iter().all(|t| t.0 == "F.Cu") && round.iter().any(|t| off(&t.1, (10.0, 7.7)) < 0.6), "{:?}", round);
    // the bend goes where the lines meet: the run under the wall's foot turns up to each pad by one arc,
    // and no short piece stands between the run and the diagonal
    assert_eq!(round.len(), 1);
    one_run(&round[0].1);
    assert_eq!(round[0].1.iter().filter(|q| q.len() == 3).count(), 2, "{:?}", round);
    assert!(round[0].1.iter().all(|q| q.len() == 3 || dist(q[0], q[1]) > 1.0), "{:?}", round);

    let (p, faults, code) = run("guide_round.json", &guide(&[(10.0, 3.0, Some("B.Cu"))]));
    assert_eq!((faults, code, vias(&p)), (0, 0, 2));
    let t = tracks(&p);
    // every piece of it lies on the line between the two pads, and the back carries it under the wall
    assert!(t.iter().all(|t| t.1.iter().flatten().all(|q| (q.1 - 3.0).abs() < 1e-6)), "{:?}", t);
    let back: Vec<_> = t.iter().filter(|t| t.0 == "B.Cu").collect();
    assert_eq!(back.len(), 1);
    assert!(off(&back[0].1, (10.0, 3.0)) < 1e-6);
    let said = note(&p, "guide");
    assert!(said.starts_with("S1.1 to S2.1 through 1 checkpoint: laid as one track"), "{}", said);
}

/// X1 stands in the straight way and goes down to X2; the plain route of S passes below X1, across X's way
/// down. Two checkpoints take it above. The second is given 0.1 mm off X1's edge, inside its clearance: it
/// is a place to pass, so the track passes it at its clearance, and nothing is moved. The legs are one
/// track: no stub, no kink and no doubled copper at a checkpoint.
#[test]
fn a_checkpoint_in_a_pads_clearance_is_passed_at_the_clearance() {
    let (p, _, _) = run("guide_soft.json", &plain());
    assert!(tracks(&p).iter().any(|t| off(&t.1, (8.0, 7.5)) < 0.3), "the plain route passes below X1");

    let marks = [(5.0, 6.0), (8.0, 6.0)];
    let (p, faults, code) = run("guide_soft.json", &guide(&[(5.0, 6.0, None), (8.0, 6.0, None)]));
    assert_eq!((faults, code, vias(&p)), (0, 0, 0));
    let t = tracks(&p);
    assert_eq!(t.len(), 1, "{:?}", t);
    let pieces = &t[0].1;
    one_run(pieces);
    assert_eq!((pieces[0][0], *pieces[pieces.len() - 1].last().unwrap()), ((2.0, 6.8), (14.0, 6.8)));
    for m in marks {
        assert!(off(pieces, m) <= 0.5, "{} mm off the checkpoint {:?}", off(pieces, m), m);
    }
    // above X1 all the way, and no longer than the checkpoints make it
    assert!(pieces.iter().flatten().all(|q| q.1 < 6.8 + 1e-6), "{:?}", pieces);
    let length: f64 = pieces.iter().flatten().collect::<Vec<_>>().windows(2).map(|w| dist(*w[0], *w[1])).sum();
    assert!(length < 12.0 + 1.0, "{} mm", length);
    let said = note(&p, "guide");
    assert!(said.contains("laid as one track") && !said.contains("moved"), "{}", said);
}

/// A checkpoint given on X1 itself, where no track of S can come, is moved to the nearest place one can,
/// and the run says where and what stood there.
#[test]
fn a_checkpoint_no_track_can_come_to_is_moved_to_the_nearest_place_one_can() {
    let (p, faults, code) = run("guide_soft.json", &guide(&[(8.0, 6.4, Some("F.Cu"))]));
    assert_eq!((faults, code), (0, 0));
    let t = tracks(&p);
    assert_eq!(t.len(), 1);
    one_run(&t[0].1);
    assert!(off(&t[0].1, (8.0, 5.8)) < 1e-6, "{:?}", t);
    let said = note(&p, "guide");
    assert!(said.contains("laid as one track") && said.contains("the checkpoint moved 0.60 mm to a place a track can come: pad X1.1 (X) stands where it was given"), "{}", said);
    // (further than a checkpoint may be moved: the leg has no way, and nothing is laid)
    let mut near = guide(&[(8.0, 6.4, Some("F.Cu"))]);
    near.guide_reach_mm = 0.4;
    let (p, _, code) = run("guide_soft.json", &near);
    assert_eq!(code, astar::exit::OPEN);
    assert!(tracks(&p).is_empty() && note(&p, "guide").contains("leg 1 of 2, S1.1 to checkpoint 1 (8.00, 6.40): the board leaves no way"), "{}", note(&p, "guide"));
}

/// The second checkpoint stands in a ring of keep-out. The leg to it has no way: the run says which leg,
/// how near the track comes and what stands there, lays nothing of the guide, and does not route the net
/// another way.
#[test]
fn a_leg_with_no_way_is_said_and_nothing_is_laid() {
    let (p, faults, code) = run("guide_shut.json", &guide(&[(5.0, 4.0, None), (10.0, 6.0, None), (15.0, 8.0, None)]));
    assert_eq!((faults, code), (0, astar::exit::OPEN));
    assert!(tracks(&p).is_empty());
    let said = note(&p, "guide");
    assert!(said.contains("not laid: leg 2 of 4, checkpoint 1 (5.00, 4.00) to checkpoint 2 (10.00, 6.00): the board leaves no way"), "{}", said);
    assert!(said.contains("where a keep-out stands in the way; nothing of the guide is laid"), "{}", said);
    assert!(note(&p, "open").contains("its guide has no way, and the net is not laid another way"));
    // (the board is routed once: a guide with no way is not tried with other rules)
    assert_eq!(p.get("summary").get("routings").f(), Some(1.0));
}

/// The command: `astar guide SCENE PLAN --net --from --to --through`, its lines, its exit codes.
#[test]
fn the_command_lays_a_guide_and_says_what_became_of_it() {
    let dir = std::env::temp_dir().join(format!("astar-guide-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let plan = dir.join("plan.json");
    let go = |sc: &str, more: &[&str]| {
        let out = std::process::Command::new(env!("CARGO_BIN_EXE_astar")).args(["guide", &scene(sc), plan.to_str().unwrap(), "--net", "S", "--from", "S1.1"]).args(more).output().unwrap();
        (out.status.code(), String::from_utf8_lossy(&out.stderr).to_string())
    };
    let (code, said) = go("guide_soft.json", &["--to", "S2.1", "--through", "5,6.0", "8,6.0"]);
    assert_eq!(code, Some(0), "{}", said);
    assert!(said.contains("astar: guide: S: S1.1 to S2.1 through 2 checkpoints: laid as one track"), "{}", said);
    let (code, said) = go("guide_shut.json", &["--to", "S2.1", "--through", "5,4", "10,6", "15,8"]);
    assert_eq!(code, Some(1), "{}", said);
    assert!(said.contains("astar: guide: S: S1.1 to S2.1 through 3 checkpoints: not laid: leg 2 of 4"), "{}", said);
    let (code, said) = go("guide_soft.json", &["--to", "S9.1", "--through", "5,6"]);
    assert_eq!(code, Some(2), "{}", said);
    assert!(said.contains("the board has no pad S9.1"), "{}", said);
    let (code, said) = go("guide_soft.json", &["--to", "S2.1", "--through", "50,6"]);
    assert_eq!(code, Some(2), "{}", said);
    assert!(said.contains("the checkpoint (50, 6) is not on the board"), "{}", said);
    std::fs::remove_dir_all(&dir).ok();
}
