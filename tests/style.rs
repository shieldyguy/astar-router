//! How copper is drawn: a net keeps its width (narrower only in a stub at a pad; where it cannot pass it is
//! left open and the pinch is said), and a long pad is left by an end where the run asks for that.

use astar::{route, Cfg, Scene};

fn fixture(name: &str) -> String {
    format!("{}/tests/scenes/{}", env!("CARGO_MANIFEST_DIR"), name)
}

/// The settings of a run that asks for the pass that leaves a long pad by an end (`--with exits`).
fn by_ends() -> Cfg {
    Cfg { with: vec!["exits".to_string()], ..Cfg::default() }
}

/// The plan's tracks: (net, width, the points of its path in order).
fn tracks(plan: &str) -> Vec<(String, f64, Vec<(f64, f64)>)> {
    let plan = astar::json::parse(plan).unwrap();
    let mut out = Vec::new();
    for n in plan.get("nets").arr() {
        for t in n.get("tracks").arr() {
            let mut pts = Vec::new();
            for s in t.get("path").arr() {
                let piece = if s.get("line").arr().is_empty() { s.get("arc") } else { s.get("line") };
                let v: Vec<f64> = piece.arr().iter().map(|x| x.f().unwrap()).collect();
                pts.extend(v.chunks(2).map(|c| (c[0], c[1])));
            }
            out.push((n.get("name").s().unwrap().to_string(), t.get("width").f().unwrap(), pts));
        }
    }
    out
}

#[test]
fn a_net_goes_round_a_gap_too_tight_for_it() {
    let routed = route(Scene::load(&fixture("gap_round.json")).unwrap(), &Cfg::default()).unwrap();
    assert!(routed.open_nets().is_empty());
    let plan = routed.plan();
    // the gap in the wall is straight ahead and a narrower track would fit through it: the net goes
    // round the wall, at its width all the way
    let t = tracks(&plan);
    assert!(t.iter().all(|t| (t.1 - 0.3).abs() < 1e-9), "{:?}", t);
    assert!(t.iter().any(|t| t.2.iter().any(|p| p.1 > 5.6)), "{:?}", t);
    assert_eq!(routed.exit_code(true), astar::exit::WHOLE);
}

/// The plan's pinches: (net, pad, x, y, layer, asks, fits, missing, between).
#[allow(clippy::type_complexity)]
fn pinches(plan: &str) -> Vec<(String, String, f64, f64, String, f64, f64, f64, Vec<String>)> {
    let plan = astar::json::parse(plan).unwrap();
    let s = |j: &astar::json::J| j.s().unwrap().to_string();
    plan.get("pinches")
        .arr()
        .iter()
        .map(|q| {
            let at = q.get("at").arr();
            (s(q.get("net")), s(q.get("pad")), at[0].f().unwrap(), at[1].f().unwrap(), s(q.get("layer")), q.get("asks").f().unwrap(), q.get("fits").f().unwrap(), q.get("missing").f().unwrap(), q.get("between").arr().iter().map(s).collect())
        })
        .collect()
}

#[test]
fn a_net_that_cannot_pass_at_its_width_is_left_open_and_the_pinch_is_said() {
    // the wall from edge to edge on both layers: the 0.5 mm gap is the only way, and a 0.2 mm track
    // would pass it (the fab's floor is 0.127). The net asks 0.3: it is not narrowed to get through
    let routed = route(Scene::load(&fixture("gap_pinch.json")).unwrap(), &Cfg::default()).unwrap();
    assert_eq!(routed.open_nets().len(), 1);
    assert_eq!(routed.exit_code(false), astar::exit::OPEN);
    let plan = routed.plan();
    assert!(tracks(&plan).is_empty(), "{}", plan);
    // where, on which layer, what fits there and how much room is missing: in the gap (x 5.7 to 6.3,
    // y 4), 0.5 mm less the clearance of 0.15 on both sides
    let p = pinches(&plan);
    assert_eq!(p.len(), 1, "{}", plan);
    let (net, pad, x, y, layer, asks, fits, missing, between) = p[0].clone();
    assert_eq!((net.as_str(), pad.as_str(), layer.as_str()), ("SIG", "B.1", "F.Cu"));
    assert!((5.7..=6.3).contains(&x) && (y - 4.0).abs() < 1e-9, "{:?}", p);
    assert!((asks - 0.3).abs() < 1e-9 && (fits - 0.2).abs() < 1e-9 && (missing - 0.1).abs() < 1e-9, "{:?}", p);
    assert_eq!(between, ["pad W.1", "pad W.2"]);
    // the note says the same in words, and the open net's own note carries it
    let notes = astar::json::parse(&plan).unwrap();
    let said = |kind: &str| notes.get("notes").arr().iter().find(|n| n.get("kind").s() == Some(kind)).map(|n| n.get("detail").s().unwrap().to_string()).unwrap_or_default();
    assert!(said("pinch").contains("its 0.3 mm track does not pass at") && said("pinch").contains("on F.Cu, between pad W.1 and pad W.2") && said("pinch").contains("0.2 mm fits there, 0.1 mm of room is missing"), "{}", said("pinch"));
    assert!(said("open").contains("at the net's width") && said("open").contains("0.1 mm of room is missing"), "{}", said("open"));
    assert!(routed.lines(false).iter().any(|l| l.starts_with("astar: pinch: SIG: its 0.3 mm track does not pass at")));
    // at the gap's width the same board routes whole, at one width
    let mut thin = Scene::load(&fixture("gap_pinch.json")).unwrap();
    thin.rules.track = 0.2;
    for n in thin.nets.iter_mut() {
        n.width = 0.2;
    }
    let routed = route(thin, &Cfg::default()).unwrap();
    assert!(routed.open_nets().is_empty());
    let plan = routed.plan();
    assert!(tracks(&plan).iter().all(|t| (t.1 - 0.2).abs() < 1e-9) && pinches(&plan).is_empty(), "{}", plan);
}

/// How far a point is from a rectangle given by its corners.
fn off(p: (f64, f64), r: (f64, f64, f64, f64)) -> f64 {
    let (dx, dy) = ((r.0 - p.0).max(p.0 - r.2).max(0.0), (r.1 - p.1).max(p.1 - r.3).max(0.0));
    dx.hypot(dy)
}

#[test]
fn a_fine_pitch_pin_is_left_by_a_stub_and_the_run_keeps_its_width() {
    // PWR asks 0.5 mm; its pin, U.2, is 0.3 mm wide between two others at 0.5 mm pitch, where 0.5 mm does
    // not fit. It leaves the pin narrow and is at its width from where the pins end to its other pad
    let routed = route(Scene::load(&fixture("stub_pin.json")).unwrap(), &Cfg::default()).unwrap();
    assert!(routed.open_nets().is_empty());
    let plan = routed.plan();
    let t: Vec<_> = tracks(&plan).into_iter().filter(|t| t.0 == "PWR").collect();
    let (narrow, full): (Vec<_>, Vec<_>) = t.iter().partition(|t| t.1 < 0.5 - 1e-9);
    // one stub, and it stands on the pin (x 3.5 to 4.5, y 3.85 to 4.15)
    assert_eq!(narrow.len(), 1, "{:?}", t);
    let pin = (3.5, 3.85, 4.5, 4.15);
    assert!(off(narrow[0].2[0], pin) < 1e-6 || off(*narrow[0].2.last().unwrap(), pin) < 1e-6, "{:?}", narrow);
    // no part of it further from the pin than a stub reaches
    let reach = Cfg::default().stub_mm;
    assert!(narrow[0].2.iter().all(|&p| off(p, pin) <= reach), "{:?}", narrow);
    // the rest is at the net's width, and it is most of the way: the pads are 6 mm apart
    let len = |t: &&(String, f64, Vec<(f64, f64)>)| t.2.windows(2).map(|w| (w[1].0 - w[0].0).hypot(w[1].1 - w[0].1)).sum::<f64>();
    assert!(full.iter().all(|t| (t.1 - 0.5).abs() < 1e-9) && full.iter().map(len).sum::<f64>() > 4.0, "{:?}", t);
    assert!(narrow.iter().map(len).sum::<f64>() < reach, "{:?}", narrow);
    // it is said as a stub, and counts under --strict
    let notes = astar::json::parse(&plan).unwrap();
    assert!(notes.get("notes").arr().iter().any(|n| n.get("kind").s() == Some("stub") && n.get("net").s() == Some("PWR") && n.get("detail").s().unwrap().starts_with("1 stub at its pads")), "{}", plan);
    assert!(pinches(&plan).is_empty());
    assert_eq!((routed.exit_code(false), routed.exit_code(true)), (astar::exit::WHOLE, astar::exit::NARROWED));
}

#[test]
fn a_stub_that_leaves_across_the_grid_ends_within_its_reach() {
    // PWR asks 0.5 mm; its pin, U.1, is shut in but for a way out 0.66 mm wide that runs across the grid,
    // at 45 degrees, where 0.5 mm does not fit. The stub's pocket ends 2.05 mm from the pin. A narrow
    // piece is drawn three nodes past its pocket and ends on the node after: four steps, which across
    // the grid would end it 2.62 mm from the pin. It ends a node sooner, within a stub's reach
    let text = std::fs::read_to_string(fixture("stub_across.json")).unwrap();
    let sc = Scene::parse(&text).unwrap();
    let routed = route(sc.clone(), &Cfg::default()).unwrap();
    assert!(routed.open_nets().is_empty());
    let plan = routed.plan();
    let t = tracks(&plan);
    let (narrow, full): (Vec<_>, Vec<_>) = t.iter().partition(|t| t.1 < 0.5 - 1e-9);
    // one stub, and it stands on the pin (2.75 to 3.25 both ways)
    assert_eq!(narrow.len(), 1, "{:?}", t);
    let pin = (2.75, 2.75, 3.25, 3.25);
    assert!(narrow[0].2.iter().any(|&p| off(p, pin) < 1e-6), "{:?}", narrow);
    // no part of it further from the pin than a stub reaches, and it is narrow as far as its pocket goes
    let reach = Cfg::default().stub_mm;
    let far = narrow[0].2.iter().map(|&p| off(p, pin)).fold(0.0, f64::max);
    assert!(far <= reach && far > 2.0, "{} mm: {:?}", far, narrow);
    // the rest is at the net's width
    assert!(!full.is_empty() && full.iter().all(|t| (t.1 - 0.5).abs() < 1e-9), "{:?}", t);
    // and astar's own check, which measures it apart from the router, finds no width to name
    let planes = astar::check::scene_planes(&astar::json::parse(&text).unwrap(), &sc);
    let read = astar::check::plan::Plan::from_json(&astar::json::parse(&plan).unwrap()).unwrap();
    let r = astar::check::check(&sc, &read, &planes);
    assert!(r.findings.iter().all(|f| f.kind != "width"), "{:?}", r.findings);
}

#[test]
fn a_gap_near_a_pad_is_no_stub() {
    // the wall and its gap 1.4 mm from pad A: nearer than a stub reaches (2.5 mm), but the board between
    // the pad and the gap is open, so a narrow piece there would be a narrowing in the middle of the
    // run. The net is left open and the gap is the pinch
    let routed = route(Scene::load(&fixture("gap_near.json")).unwrap(), &Cfg::default()).unwrap();
    assert_eq!(routed.open_nets().len(), 1);
    let plan = routed.plan();
    assert!(tracks(&plan).is_empty(), "{}", plan);
    let p = pinches(&plan);
    assert_eq!(p.len(), 1, "{}", plan);
    assert!((3.7..=4.3).contains(&p[0].2) && (p[0].3 - 4.0).abs() < 1e-9 && (p[0].7 - 0.1).abs() < 1e-9, "{:?}", p);
}

#[test]
fn every_narrow_track_of_a_routed_board_is_a_stub_at_a_pad() {
    // the fixture with every field: four of its nets leave a fine-pitch pin. Whatever is narrower than
    // its net asks is a stub at a pad of that net: astar's own check, which measures it apart from the
    // router, finds no width to name
    let text = std::fs::read_to_string(fixture("every_field.json")).unwrap();
    let sc = Scene::parse(&text).unwrap();
    let routed = route(sc.clone(), &Cfg::default()).unwrap();
    let plan = routed.plan();
    let narrow = tracks(&plan).iter().filter(|t| t.1 < sc.nets.iter().find(|n| n.name == t.0).unwrap().width - 1e-9).count();
    assert!(narrow > 0, "{}", plan);
    let planes = astar::check::scene_planes(&astar::json::parse(&text).unwrap(), &sc);
    let read = astar::check::plan::Plan::from_json(&astar::json::parse(&plan).unwrap()).unwrap();
    let r = astar::check::check(&sc, &read, &planes);
    assert!(r.findings.iter().all(|f| f.kind != "width"), "{:?}", r.findings);
}

/// On the board of exit_end.json: where a track is beside a pad of J (within its length, but for the
/// last 0.3 mm at each end, where a track may come in over the corner) and neither on that pad's middle
/// line nor in line with its centre. J's three pads stand in a row, each 0.6 by 2 mm, long in y, centres
/// at y = 4.
fn off_its_pads_lines(plan: &str) -> Vec<String> {
    let mut off = Vec::new();
    for (net, _, pts) in tracks(plan) {
        let x = match net.as_str() {
            "A" => 3.0,
            "SIG" => 4.0,
            _ => 5.0,
        };
        for w in pts.windows(2) {
            for k in 0..=20 {
                let p = (w[0].0 + (w[1].0 - w[0].0) * k as f64 / 20.0, w[0].1 + (w[1].1 - w[0].1) * k as f64 / 20.0);
                if (p.0 - x).abs() < 0.3 + 0.2 && (p.1 - 4.0).abs() < 0.7 && !((p.0 - x).abs() < 0.051 || (p.1 - 4.0).abs() < 0.051) {
                    off.push(format!("net {} is at ({:.2}, {:.2}), beside its pad at x = {}", net, p.0, p.1, x));
                }
            }
        }
    }
    off
}

#[test]
fn a_long_pad_is_left_by_an_end() {
    let routed = route(Scene::load(&fixture("exit_end.json")).unwrap(), &by_ends()).unwrap();
    assert!(routed.open_nets().is_empty());
    // every net's other pad lies off to the side and far enough that the way by an end is as short. The
    // end is taken: where a track is beside a pad of J, it is on that pad's middle line. The one other
    // way in is straight across the side, in line with the pad's centre (y = 4): an outer pad whose ends
    // are shut by the tracks laid before is reached so
    let off = off_its_pads_lines(&routed.plan());
    assert!(off.is_empty(), "{:?}", off);
}

#[test]
fn a_long_pad_is_left_by_an_end_only_where_the_run_asks() {
    // the same board. A run that does not ask for the pass goes to each pad's centre the way the search
    // finds: a track comes in over its pad's side off the line of the pad's centre, where the pass has
    // it go round to an end or get in line first. The plan and the run's lines say which run it was
    let sc = || Scene::load(&fixture("exit_end.json")).unwrap();
    let (plain, asked) = (route(sc(), &Cfg::default()).unwrap(), route(sc(), &by_ends()).unwrap());
    assert!(plain.open_nets().is_empty());
    assert!(!off_its_pads_lines(&plain.plan()).is_empty(), "every track is on its pad's lines, as with the pass");
    assert!(plain.plan().contains("\"asked\": []") && asked.plan().contains("\"asked\": [\"exits\"]"));
    assert!(!plain.lines(false).iter().any(|l| l.contains("asked for")), "{:?}", plain.lines(false));
    assert!(asked.lines(false).iter().any(|l| l == "astar: passes asked for: exits"), "{:?}", asked.lines(false));
    // a pass that is both asked for and left out is left out
    let both = route(sc(), &Cfg { skip: vec!["exits".to_string()], ..by_ends() }).unwrap();
    assert_eq!(tracks(&both.plan()), tracks(&plain.plan()));
    assert!(both.plan().contains("\"asked\": []") && !both.lines(false).iter().any(|l| l.contains("asked for")));
    // and only a pass that is made so can be asked for
    let err = route(sc(), &Cfg { with: vec!["fences".to_string()], ..Cfg::default() }).err().map(|e| e.to_string()).unwrap_or_default();
    assert_eq!(err, "fences is not a pass that runs only where it is asked for: those are exits");
}

#[test]
fn a_long_pad_is_reached_by_its_near_end_down_its_middle() {
    // J's four pads stand in a row, each 0.8 by 3.5 mm, long in y, centres at y = 3; every net's other pad
    // lies far off to one side and below the row, and the search starts there. Each track comes in by
    // its pad's lower end, the near one, and down the pad's middle: it does not go on up beside the pad
    // and in over the far end, and nowhere beside its pad is it off the pad's middle line
    let routed = route(Scene::load(&fixture("exit_row.json")).unwrap(), &by_ends()).unwrap();
    assert!(routed.open_nets().is_empty());
    let t = tracks(&routed.plan());
    assert_eq!(t.len(), 4, "{:?}", t);
    for (net, _, pts) in t {
        let x = match net.as_str() {
            "N1" => 10.0,
            "N2" => 11.5,
            "N3" => 13.0,
            _ => 14.5,
        };
        for w in pts.windows(2) {
            for k in 0..=20 {
                let p = (w[0].0 + (w[1].0 - w[0].0) * k as f64 / 20.0, w[0].1 + (w[1].1 - w[0].1) * k as f64 / 20.0);
                if p.1 < 3.0 || ((p.0 - x).abs() < 0.4 + 0.2 && (p.1 - 3.0).abs() < 1.75) {
                    assert!((p.0 - x).abs() < 0.051, "net {} is at ({:.2}, {:.2}), off the middle of its pad at x = {}", net, p.0, p.1, x);
                }
            }
        }
    }
}

#[test]
fn a_pad_is_left_by_its_side_straight_toward_what_lies_off_it() {
    // two six-pin parts, one above the other, pins 0.35 by 1.025 mm at 0.65 mm, long in x. LINK is the
    // upper part's last pin on the right and the lower part's first, 1.2 mm straight below it: the track
    // is that one straight piece, not a hook out of both pins' ends
    let sc = || Scene::load(&fixture("exit_side.json")).unwrap();
    let routed = route(sc(), &by_ends()).unwrap();
    assert!(routed.open_nets().is_empty());
    let t = tracks(&routed.plan());
    let link: Vec<_> = t.iter().filter(|t| t.0 == "LINK").collect();
    assert_eq!(link.len(), 1, "{:?}", t);
    let pts = &link[0].2;
    assert!(pts.iter().all(|p| (p.0 - 5.8375).abs() < 1e-6 && p.1 > 3.65 - 1e-6 && p.1 < 4.85 + 1e-6), "{:?}", pts);
    // PAIR is two neighbouring pins of the upper part's left row, 0.65 mm apart: straight from one to
    // the other, between the pins
    let pair: Vec<_> = t.iter().filter(|t| t.0 == "PAIR").collect();
    assert_eq!(pair.len(), 1, "{:?}", t);
    assert!(pair[0].2.iter().all(|p| (p.0 - 4.1625).abs() < 0.52 && p.1 > 3.0 - 1e-6 && p.1 < 3.65 + 1e-6), "{:?}", pair);
    // N5 is the middle pin of that row and a pad straight off the pin's end: a middle pin has a pin on
    // both sides, and its track comes in by the end as before (within the pin's width of its middle line
    // wherever it is beside the pin)
    for (_, _, pts) in t.iter().filter(|t| t.0 == "N5") {
        for w in pts.windows(2) {
            for k in 0..=20 {
                let p = (w[0].0 + (w[1].0 - w[0].0) * k as f64 / 20.0, w[0].1 + (w[1].1 - w[0].1) * k as f64 / 20.0);
                assert!(p.0 > 6.35 + 0.3 || (p.1 - 3.0).abs() < 0.175, "N5 is at ({:.2}, {:.2}), beside its pin", p.0, p.1);
            }
        }
    }
    // with a pad's side dear to cross (what a board that stays open is routed with once more), the same
    // net goes round by the ends
    let ends = route(sc(), &Cfg { exit_mm: Cfg::default().exit_firm_mm, ..by_ends() }).unwrap();
    let len = |plan: &str| tracks(plan).iter().filter(|t| t.0 == "LINK").map(|t| t.2.windows(2).map(|w| (w[1].0 - w[0].0).hypot(w[1].1 - w[0].1)).sum::<f64>()).sum::<f64>();
    assert!(len(&ends.plan()) > 1.5 * len(&routed.plan()), "{} against {}", len(&ends.plan()), len(&routed.plan()));
}

/// The copper of net SIDE on a routed board: its tracks' points, and their length in all.
fn of_side(plan: &str) -> (Vec<Vec<(f64, f64)>>, f64) {
    let t: Vec<Vec<(f64, f64)>> = tracks(plan).into_iter().filter(|t| t.0 == "SIDE").map(|t| t.2).collect();
    let len = t.iter().map(|p| p.windows(2).map(|w| (w[1].0 - w[0].0).hypot(w[1].1 - w[0].1)).sum::<f64>()).sum();
    (t, len)
}

#[test]
fn a_fine_pitch_pin_is_left_by_its_open_side_when_its_net_is_laid_once_more() {
    // U's four pins stand in a row, each 0.3 by 1.5 mm at 0.5 mm, long in y, centres at y = 3: too narrow
    // for the grid, so each is left by an exact stub along its middle line. SIDE is the last pin (x = 7.5)
    // and a pad 2.5 mm straight off its outer side, where no pin stands. No search of the rounds is given
    // that side: with the last lay left out the track leaves the pin by an end and comes back round its
    // corner
    let rounds = route(Scene::load(&fixture("fence_side.json")).unwrap(), &Cfg { skip: vec!["last".to_string()], ..Cfg::default() }).unwrap();
    assert!(rounds.open_nets().is_empty());
    let (hook, long) = of_side(&rounds.plan());
    assert!(long > 3.0 && hook.iter().flatten().any(|p| (p.1 - 3.0).abs() > 0.75), "{:?}", hook);
    // the last lay searches with the side open (`route::last`), and lays the one straight piece from the
    // pin's centre across it
    let routed = route(Scene::load(&fixture("fence_side.json")).unwrap(), &Cfg::default()).unwrap();
    assert!(routed.open_nets().is_empty());
    let (side, len) = of_side(&routed.plan());
    assert_eq!(side.len(), 1, "{:?}", side);
    assert!((len - 2.5).abs() < 1e-6 && side[0].iter().all(|p| (p.1 - 3.0).abs() < 1e-6 && p.0 > 7.5 - 1e-6 && p.0 < 10.0 + 1e-6), "{:?}", side);
}

#[test]
fn a_side_that_another_nets_pad_stands_beside_is_not_offered() {
    // the row of fence_side.json, and a pad of another net 0.3 mm off the last pin's open side, as long
    // as the pin: a track across that side would end 0.05 mm from it, so the side is not offered. Nothing
    // is laid for a side, shut or clear (the two boards have the same stubs), and SIDE leaves its pin
    // down the middle line, by the end, and goes round the pad: nowhere is it in the gap between the two
    let fences = |plan: &str| astar::json::parse(plan).unwrap().get("summary").get("fences").f().unwrap();
    let clear = route(Scene::load(&fixture("fence_side.json")).unwrap(), &Cfg::default()).unwrap();
    let routed = route(Scene::load(&fixture("fence_shut.json")).unwrap(), &Cfg::default()).unwrap();
    assert!(routed.open_nets().is_empty());
    let plan = routed.plan();
    assert_eq!(fences(&plan), fences(&clear.plan()), "{}", plan);
    let t = tracks(&plan);
    let side: Vec<_> = t.iter().filter(|t| t.0 == "SIDE").collect();
    assert!(!side.is_empty(), "{:?}", t);
    let mut at_pin = 0;
    for (_, _, pts) in &side {
        for w in pts.windows(2) {
            for k in 0..=20 {
                let p = (w[0].0 + (w[1].0 - w[0].0) * k as f64 / 20.0, w[0].1 + (w[1].1 - w[0].1) * k as f64 / 20.0);
                assert!(p.1 < 2.25 - 0.1 || p.0 > 8.55 || (p.0 - 7.5).abs() < 1e-6, "SIDE is at ({:.3}, {:.3}), beside its pin", p.0, p.1);
            }
        }
        at_pin += pts.iter().filter(|p| (p.0 - 7.5).abs() < 1e-6 && (p.1 - 3.0).abs() < 1e-6).count();
    }
    assert_eq!(at_pin, 1, "{:?}", side);
}

#[test]
fn a_pin_at_the_corner_of_two_rows_is_left_by_its_open_side() {
    // the row of fence_side.json, and two pins of the part's next row round the corner from the last
    // pin: they lie off its open side but past its length, so no pin stands beside it. The side is as
    // open as with no row there, and SIDE is the one straight piece from the pin's centre across it
    let routed = route(Scene::load(&fixture("fence_corner.json")).unwrap(), &Cfg::default()).unwrap();
    assert!(routed.open_nets().is_empty());
    let (side, len) = of_side(&routed.plan());
    assert_eq!(side.len(), 1, "{:?}", side);
    assert!((len - 2.5).abs() < 1e-6 && side[0].iter().all(|p| (p.1 - 3.0).abs() < 1e-6 && p.0 > 7.5 - 1e-6 && p.0 < 10.0 + 1e-6), "{:?}", side);
}

#[test]
fn a_corner_pin_goes_straight_to_the_via_beside_it() {
    // the same corner, and SIDE's other pad is a through pad 1 mm straight off the pin's open side: what
    // a via beside the pin is to a track. The rounds leave the pin by an end and come back down to it,
    // over twice the copper
    let rounds = route(Scene::load(&fixture("fence_corner_via.json")).unwrap(), &Cfg { skip: vec!["last".to_string()], ..Cfg::default() }).unwrap();
    assert!(rounds.open_nets().is_empty());
    let (hook, long) = of_side(&rounds.plan());
    assert!(long > 2.0 && hook.iter().flatten().any(|p| (p.1 - 3.0).abs() > 0.75), "{:?}", hook);
    // laid once more with the side open, it is the one straight millimetre from the pin's centre
    let routed = route(Scene::load(&fixture("fence_corner_via.json")).unwrap(), &Cfg::default()).unwrap();
    assert!(routed.open_nets().is_empty());
    let (side, len) = of_side(&routed.plan());
    assert_eq!(side.len(), 1, "{:?}", side);
    assert!((len - 1.0).abs() < 1e-6 && side[0].iter().all(|p| (p.1 - 3.0).abs() < 1e-6 && p.0 > 7.5 - 1e-6 && p.0 < 8.5 + 1e-6), "{:?}", side);
}

#[test]
fn nothing_is_laid_or_kept_at_a_fine_pitch_pins_open_side() {
    // the row of fence_side.json. X is a pad of another net 0.7 mm off the last pin's open side, as long
    // as the pin, and THRU's two pads stand above and below the gap between the two. The side is open,
    // and nothing is laid or kept there for the pin: THRU is the one straight piece down the gap, 0.25 mm
    // clear of the pin and of X. SIDE's pad lies below its pin's end, and SIDE comes up the pin's middle
    // line
    let routed = route(Scene::load(&fixture("fence_passage.json")).unwrap(), &Cfg::default()).unwrap();
    assert!(routed.open_nets().is_empty());
    let t = tracks(&routed.plan());
    let thru: Vec<_> = t.iter().filter(|t| t.0 == "THRU").collect();
    assert_eq!(thru.len(), 1, "{:?}", t);
    assert!(thru[0].2.iter().all(|p| (p.0 - 8.0).abs() < 1e-6 && p.1 > 0.6 - 1e-6 && p.1 < 5.6 + 1e-6), "{:?}", thru);
    let side: Vec<_> = t.iter().filter(|t| t.0 == "SIDE").collect();
    assert!(!side.is_empty(), "{:?}", t);
    for (_, _, pts) in &side {
        for w in pts.windows(2) {
            for k in 0..=20 {
                let p = (w[0].0 + (w[1].0 - w[0].0) * k as f64 / 20.0, w[0].1 + (w[1].1 - w[0].1) * k as f64 / 20.0);
                assert!(p.1 < 2.25 - 0.1 || (p.0 - 7.5).abs() < 1e-6, "SIDE is at ({:.3}, {:.3}), beside its pin", p.0, p.1);
            }
        }
    }
}

#[test]
fn a_fine_pitch_pin_with_no_room_off_its_end_is_left_by_its_open_side() {
    // a row as fence_side.json's with its pins' centres off the grid (x = 6.03 and on, y = 3.02), and a
    // pad of another net 0.2 mm off the last pin's outer end: no track fits out of that end. SIDE is the
    // last pin and a pad 2.5 mm straight off its open side: the one straight piece on the pin's own line
    // across, from its true centre, and not a way round by the pin's other end. The same with the whole
    // board turned 45 degrees
    for (scene, pad, pin) in [("fence_side_only.json", (10.03, 3.02), (7.53, 3.02)), ("fence_side_only_45.json", (9.835, 7.864), (8.068, 6.096))] {
        let routed = route(Scene::load(&fixture(scene)).unwrap(), &Cfg::default()).unwrap();
        assert!(routed.open_nets().is_empty(), "{}", scene);
        let t = tracks(&routed.plan());
        let side: Vec<_> = t.iter().filter(|t| t.0 == "SIDE").collect();
        assert_eq!(side.len(), 1, "{}: {:?}", scene, t);
        let pts = &side[0].2;
        let near = |a: (f64, f64), b: (f64, f64)| (a.0 - b.0).hypot(a.1 - b.1) < 2e-3;
        assert!(pts.len() == 2 && ((near(pts[0], pad) && near(pts[1], pin)) || (near(pts[0], pin) && near(pts[1], pad))), "{}: {:?}", scene, pts);
    }
}

#[test]
fn a_pin_turned_off_the_grids_headings_is_offered_no_side() {
    // the same board turned 30 degrees: a pin's side is offered where the pin lies along one of the
    // grid's eight headings, and this one does not. Every net is joined all the same, and SIDE comes to
    // its pin's centre along the pin's middle line
    let routed = route(Scene::load(&fixture("fence_side_only_30.json")).unwrap(), &Cfg::default()).unwrap();
    assert!(routed.open_nets().is_empty());
    let t = tracks(&routed.plan());
    let side: Vec<_> = t.iter().filter(|t| t.0 == "SIDE").collect();
    assert_eq!(side.len(), 1, "{:?}", t);
    let pin = (8.315, 5.782);
    let mut pts = side[0].2.clone();
    if (pts[0].0 - pin.0).hypot(pts[0].1 - pin.1) < 2e-3 {
        pts.reverse();
    }
    let (b, c) = (pts[pts.len() - 2], pts[pts.len() - 1]);
    assert!((c.0 - pin.0).hypot(c.1 - pin.1) < 2e-3, "{:?}", pts);
    // (the pin's long axis, turned with it: (-sin 30, cos 30))
    let (dx, dy, len) = (c.0 - b.0, c.1 - b.1, (c.0 - b.0).hypot(c.1 - b.1));
    assert!(len > 0.3 && ((dx * 0.866_025 + dy * 0.5) / len).abs() < 0.01, "{:?}", pts);
}

#[test]
fn a_track_ends_on_its_pads_line_whatever_the_grid() {
    // two rows of pins, 0.3 by 1.5 mm, long in y; the upper row's lie 0.03 mm off multiples of 0.1 in x,
    // the lower row's 0.07: the grid cannot stand on both. Every pin's track runs out on one of the pin's
    // own two lines all the same: along its middle line, or, from a row's first or last pin, straight
    // across its open side through its centre. Where the track leaves that line it is clear of the pin
    // and it turns: it does not step over to a grid line beside it
    let routed = route(Scene::load(&fixture("true_ends.json")).unwrap(), &Cfg { radius_mm: 0.0, ..Cfg::default() }).unwrap();
    assert!(routed.open_nets().is_empty());
    let plan = routed.plan();
    let notes = astar::json::parse(&plan).unwrap();
    assert!(notes.get("notes").arr().iter().all(|n| !matches!(n.get("kind").s(), Some("ends") | Some("stub") | Some("pinch"))), "{}", plan);
    let pins = [("A", 6.03, 3.0), ("B", 6.53, 3.0), ("C", 7.03, 3.0), ("D", 6.07, 9.0), ("E", 6.57, 9.0), ("F", 7.07, 9.0)];
    let t = tracks(&plan);
    for (net, x, y) in pins {
        let at_pin = |p: &(f64, f64)| (p.0 - x).abs() < 1e-9 && (p.1 - y).abs() < 1e-9;
        let (_, _, pts) = t.iter().find(|t| t.0 == net && (at_pin(&t.2[0]) || at_pin(&t.2[t.2.len() - 1]))).unwrap_or_else(|| panic!("no track of {} ends at its pin's centre: {:?}", net, t));
        // the track's points from the pin on, each once
        let mut from: Vec<(f64, f64)> = if at_pin(&pts[0]) { pts.clone() } else { pts.iter().rev().copied().collect() };
        from.dedup_by(|a, b| (a.0 - b.0).abs() < 1e-9 && (a.1 - b.1).abs() < 1e-9);
        // the line it leaves its pin on: the pin's middle line, or the one across the pin where the last
        // lay took that way. A pin with a pin on each side of it has no side to cross
        let across = (from[1].1 - y).abs() < 1e-9;
        assert!(!across || !matches!(net, "B" | "E"), "net {} crosses its pin's side, where a pin stands: {:?}", net, from);
        let off = |p: &(f64, f64)| if across { (p.1 - y).abs() } else { (p.0 - x).abs() };
        let k = from.iter().position(|p| off(p) > 1e-9).unwrap_or_else(|| panic!("net {} never leaves its pin's line: {:?}", net, from));
        let (corner, next) = (from[k - 1], from[k]);
        // (the pin's copper ends 0.75 mm along from its centre and 0.15 mm across)
        let clear = if across { (corner.0 - x).abs() > 0.15 } else { (corner.1 - y).abs() > 0.75 };
        assert!(clear, "net {} leaves its pin's line at ({}, {}), on the pin", net, corner.0, corner.1);
        let (dx, dy) = ((next.0 - corner.0).abs(), (next.1 - corner.1).abs());
        assert!(if across { dy } else { dx } > 0.5 * dx.hypot(dy), "net {} steps from ({}, {}) to ({}, {}): a jog, not a turn", net, corner.0, corner.1, next.0, next.1);
    }
}

#[test]
fn neighbouring_pins_on_one_net_are_joined_straight_across() {
    // U has two rows of eight pins, 0.28 by 0.8 mm at 0.5 mm, long in x: the left row's centres at
    // x = 8.575, the right row's at 11.425. Left: pins 2 and 3 are GND (a plane), 5 and 6 PWR (a track
    // net whose third pad, a capacitor's, lies 3 mm off the pins' outer ends). Right: pins 16 and 15 are
    // TRI, 13, 12 and 11 VDD (a plane)
    let routed = route(Scene::load(&fixture("tie_row.json")).unwrap(), &Cfg { radius_mm: 0.0, ..Cfg::default() }).unwrap();
    assert!(routed.open_nets().is_empty());
    let plan = routed.plan();
    let t = tracks(&plan);
    let same = |a: (f64, f64), b: (f64, f64)| (a.0 - b.0).abs() < 1e-6 && (a.1 - b.1).abs() < 1e-6;
    // each pair is joined by one straight piece from the one pin's centre to the other's, no wider than
    // the pins
    let tie = |net: &str, x: f64, y: f64| t.iter().any(|t| t.0 == net && t.1 <= 0.28 + 1e-9 && t.2.len() == 2 && ((same(t.2[0], (x, y)) && same(t.2[1], (x, y + 0.5))) || (same(t.2[1], (x, y)) && same(t.2[0], (x, y + 0.5)))));
    for (net, x, y) in [("GND", 8.575, 6.75), ("PWR", 8.575, 8.25), ("TRI", 11.425, 6.25), ("VDD", 11.425, 7.75), ("VDD", 11.425, 8.25)] {
        assert!(tie(net, x, y), "{} has no straight piece from ({}, {}) to ({}, {}): {:?}", net, x, y, x, y + 0.5, t.iter().filter(|t| t.0 == net).collect::<Vec<_>>());
    }
    // PWR leaves its two pins once, toward its capacitor: one track besides the piece between them, and
    // nothing of it past the pins' inner ends (x = 8.975), where the two were joined before
    let pwr: Vec<_> = t.iter().filter(|t| t.0 == "PWR").collect();
    assert_eq!(pwr.len(), 2, "{:?}", pwr);
    assert!(pwr.iter().all(|t| t.2.iter().all(|p| p.0 < 8.975 + 1e-6)), "{:?}", pwr);
    // a plane's pins that are tied go down by one via: GND's two, VDD's three (each net's other via is
    // its capacitor's or its resistor's, 3 mm and more away)
    let plan = astar::json::parse(&plan).unwrap();
    let vias = |net: &str, x: f64, y: f64| {
        let n = plan.get("nets").arr().iter().find(|n| n.get("name").s() == Some(net)).unwrap();
        n.get("vias").arr().iter().filter(|v| (v.get("at").arr()[0].f().unwrap() - x).hypot(v.get("at").arr()[1].f().unwrap() - y) < 2.0).count()
    };
    assert_eq!((vias("GND", 8.575, 7.0), vias("VDD", 11.425, 8.25)), (1, 1));
    assert!(plan.get("notes").arr().iter().any(|n| n.get("kind").s() == Some("ties") && n.get("detail").s().unwrap().starts_with("5 pairs")), "the plan does not say its ties");
    // with the pass left out each pin is a pad of its own again
    let apart = route(Scene::load(&fixture("tie_row.json")).unwrap(), &Cfg { skip: vec!["ties".to_string()], ..Cfg::default() }).unwrap();
    assert!(apart.open_nets().is_empty());
    assert!(tracks(&apart.plan()).iter().filter(|t| t.0 == "GND" || t.0 == "VDD").all(|t| !(t.2.len() == 2 && same((t.2[0].0, 0.0), (t.2[1].0, 0.0)) && ((t.2[0].1 - t.2[1].1).abs() - 0.5).abs() < 1e-6 && (t.2[0].0 - 10.0).abs() > 1.0 && (t.2[0].0 - 10.0).abs() < 2.0)));
}

#[test]
fn a_pin_goes_straight_into_the_pad_it_points_at() {
    // U is a 48-pin QFN at (12, 12): pins 0.28 by 0.7 mm at 0.5 mm, their centres 3.4275 mm from the
    // part's middle, round a 5.1 mm exposed pad on GND (a plane) that four vias take down. Each pin's
    // inner end is 0.5275 mm off the exposed pad: a 0.127 mm track could pass there, a via could not.
    // Ground pins: 2, 7, 11 on the bottom row, 18 on the right, 30, 31, 32 side by side on top, 43 on
    // the left, and the two corner pins 1 and 12, whose middle lines pass 0.2 mm beside the exposed pad.
    // Q.2 points at Q's tab, 0.26 mm off, on NEG, a track net
    let routed = route(Scene::load(&fixture("tie_pad.json")).unwrap(), &Cfg { radius_mm: 0.0, ..Cfg::default() }).unwrap();
    assert!(routed.open_nets().is_empty());
    let plan = routed.plan();
    let t = tracks(&plan);
    let same = |a: (f64, f64), b: (f64, f64)| (a.0 - b.0).abs() < 1e-6 && (a.1 - b.1).abs() < 1e-6;
    let piece = |net: &str, a: (f64, f64), b: (f64, f64)| t.iter().any(|t| t.0 == net && t.1 <= 0.28 + 1e-9 && t.2.len() == 2 && ((same(t.2[0], a) && same(t.2[1], b)) || (same(t.2[1], a) && same(t.2[0], b))));
    // each pin that points at the exposed pad: one straight piece from its centre along its own line,
    // ending where the piece's round end (0.1 mm) lies just inside the pad's edge, 2.55 mm from the middle
    let inside = 2.55 - 0.1 - 1e-4;
    for (x, y) in [(9.75, 15.4275), (12.25, 15.4275), (14.25, 15.4275), (12.25, 8.5725), (11.75, 8.5725), (11.25, 8.5725)] {
        let end = (x, if y > 12.0 { 12.0 + inside } else { 12.0 - inside });
        assert!(piece("GND", (x, y), end), "no piece from ({}, {}) to {:?}: {:?}", x, y, end, t.iter().filter(|t| t.0 == "GND").collect::<Vec<_>>());
    }
    for (x, y) in [(15.4275, 12.25), (8.5725, 12.25)] {
        let end = (if x > 12.0 { 12.0 + inside } else { 12.0 - inside }, y);
        assert!(piece("GND", (x, y), end), "no piece from ({}, {}) to {:?}", x, y, end);
    }
    // a corner pin points past the pad: it is joined to the pin beside it, centre to centre
    assert!(piece("GND", (9.25, 15.4275), (9.75, 15.4275)) && piece("GND", (14.75, 15.4275), (14.25, 15.4275)));
    // three pins side by side that each point at the pad are not joined to each other as well
    assert!(!piece("GND", (11.25, 8.5725), (11.75, 8.5725)) && !piece("GND", (11.75, 8.5725), (12.25, 8.5725)));
    // that is all the ground copper at the part, and no via but the exposed pad's four the board came with
    let near = |p: &(f64, f64)| (p.0 - 12.0).abs() < 5.0 && (p.1 - 12.0).abs() < 5.0;
    assert_eq!(t.iter().filter(|t| t.0 == "GND" && t.2.iter().any(near)).count(), 10, "{:?}", t.iter().filter(|t| t.0 == "GND").collect::<Vec<_>>());
    let parsed = astar::json::parse(&plan).unwrap();
    let gnd = parsed.get("nets").arr().iter().find(|n| n.get("name").s() == Some("GND")).unwrap();
    assert!(gnd.get("vias").arr().iter().all(|v| !near(&(v.get("at").arr()[0].f().unwrap(), v.get("at").arr()[1].f().unwrap()))));
    // Q.2 into its tab (the tab's edge at x = 22.74), not on to the tab's middle
    assert!(piece("NEG", (23.4, 10.0), (22.74 - 0.1 - 1e-4, 10.0)), "{:?}", t.iter().filter(|t| t.0 == "NEG").collect::<Vec<_>>());
    assert!(parsed.get("notes").arr().iter().any(|n| n.get("kind").s() == Some("ties") && n.get("detail").s().unwrap().starts_with("11 pairs") && n.get("detail").s().unwrap().contains("9 a pin into")), "the plan does not say its ties");
}

#[test]
fn a_tapped_pin_a_near_pad_a_lone_pin_and_a_wide_net_on_thin_pins() {
    // tie_pad.json's parts, with: U.18 (the right row, pointing at the exposed pad) a sense tap of R3.2,
    // its run from R3.2 on the board already; U.13, a ground corner pin with no ground pin beside it;
    // U.21 and U.22, 0.28 mm pins side by side on VCC, a 0.5 mm net, with C2; C1.1 on NEG named near Q.2,
    // whose tab is 0.26 mm off it, NEG a 0.5 mm net; Q.3, the pin beside Q.2, on S9
    let routed = route(Scene::load(&fixture("tie_rules.json")).unwrap(), &Cfg { radius_mm: 0.0, ..Cfg::default() }).unwrap();
    assert!(routed.open_nets().is_empty(), "{:?}", routed.open_nets());
    let plan = routed.plan();
    let t = tracks(&plan);
    let same = |a: (f64, f64), b: (f64, f64)| (a.0 - b.0).abs() < 1e-6 && (a.1 - b.1).abs() < 1e-6;
    let piece = |net: &str, w: f64, a: (f64, f64), b: (f64, f64)| t.iter().any(|t| t.0 == net && (t.1 - w).abs() < 1e-9 && t.2.len() == 2 && ((same(t.2[0], a) && same(t.2[1], b)) || (same(t.2[1], a) && same(t.2[0], b))));
    let of = |net: &str| t.iter().filter(|t| t.0 == net).collect::<Vec<_>>();
    let parsed = astar::json::parse(&plan).unwrap();
    let vias = |net: &str| -> Vec<(f64, f64)> { parsed.get("nets").arr().iter().find(|n| n.get("name").s() == Some(net)).unwrap().get("vias").arr().iter().map(|v| (v.get("at").arr()[0].f().unwrap(), v.get("at").arr()[1].f().unwrap())).collect() };
    // the tapped pin: no tie into the exposed pad, no via, no new copper at all
    let tap = (15.4275, 12.25);
    assert!(!of("GND").iter().any(|t| t.2.iter().any(|&p| (p.0 - tap.0).hypot(p.1 - tap.1) < 0.4)), "{:?}", of("GND"));
    assert!(!vias("GND").iter().any(|v| (v.0 - tap.0).hypot(v.1 - tap.1) < 1.0), "{:?}", vias("GND"));
    // the corner pin with no partner in its own row: a conductor of one pad, with ground that is down
    // beside it (the corner pin of the row round the corner, (14.75, 15.4275), tied to its neighbour and
    // through it to the exposed pad and its four vias). It leaves once and ends on that pad, and no via
    // is made for it: a conductor ends on a pad or a via of its net that is down, at the price of
    // sharing, where that is nearer than a via of its own
    let lone: Vec<_> = of("GND").into_iter().filter(|t| t.2.iter().any(|&p| same(p, (15.4275, 14.75)))).collect();
    assert!(lone.len() == 1 && same(lone[0].2[0], (15.4275, 14.75)) && same(*lone[0].2.last().unwrap(), (14.75, 15.4275)), "{:?}", lone);
    // (and its shape: in along the pin's own line, one step at 45 degrees where the two lines meet, out
    // along the other pin's line; nothing else)
    let mut shape = lone[0].2.clone();
    shape.dedup_by(|a, b| same(*a, *b));
    let want = [(15.4275, 14.75), (14.85, 14.75), (14.75, 14.85), (14.75, 15.4275)];
    assert!(shape.len() == want.len() && shape.iter().zip(want.iter()).all(|(a, b)| same(*a, *b)), "{:?}", shape);
    assert!(!vias("GND").iter().any(|v| (v.0 - 15.4275).hypot(v.1 - 14.75) < 2.0), "{:?}", vias("GND"));
    // Q.2 into its tab at the pin's width, and the near pad C1.1 straight up into the tab at the net's
    // width, ending in the tab's edge (its lower edge at y = 11.2): no via, nothing else on the net
    assert!(piece("NEG", 0.28, (23.4, 10.0), (22.74 - 0.14 - 1e-4, 10.0)), "{:?}", of("NEG"));
    assert!(piece("NEG", 0.5, (21.85, 14.0), (21.85, 11.2 - 0.25)), "{:?}", of("NEG"));
    assert!(of("NEG").len() == 2 && vias("NEG").is_empty(), "{:?}", of("NEG"));
    // the pins beside Q.2 (0.28 mm wide, 0.95 mm apart) have their sides clear, and their nets lie off
    // their outer sides: each is left straight across that side from its centre, Q.3 down and Q.1 up,
    // and not out of its end, away from the part, and back round it
    let leaves = |net: &str, pin: (f64, f64), way: f64| {
        of(net).iter().any(|t| {
            let n = t.2.len();
            [(t.2[0], t.2[1]), (t.2[n - 1], t.2[n - 2])].iter().any(|&(a, b)| same(a, pin) && (b.0 - pin.0).abs() < 1e-9 && (b.1 - pin.1) * way > 0.14)
        })
    };
    assert!(leaves("S9", (23.4, 10.95), 1.0), "{:?}", of("S9"));
    assert!(leaves("S4", (23.4, 9.05), -1.0), "{:?}", of("S4"));
    // VCC's two pins tied at the pin's width; no piece of the net that stands on a pin is wider than
    // the pin, and the run to C2 is at the net's width
    assert!(piece("VCC", 0.28, (15.4275, 10.75), (15.4275, 10.25)), "{:?}", of("VCC"));
    let on_pin = |p: (f64, f64)| (p.0 - 15.4275).abs() <= 0.35 && ((p.1 - 10.25).abs() <= 0.14 || (p.1 - 10.75).abs() <= 0.14);
    assert!(of("VCC").iter().all(|t| !t.2.iter().any(|&p| on_pin(p)) || t.1 <= 0.28 + 1e-9), "{:?}", of("VCC"));
    assert!(of("VCC").iter().any(|t| (t.1 - 0.5).abs() < 1e-9 && t.2.iter().any(|&p| same(p, (18.75, 9.0)))), "{:?}", of("VCC"));
}

#[test]
fn a_pin_tied_into_fill_holds_no_lane_as_one_tied_into_a_plane_holds_none() {
    // tie_rules.json: U's ground pins are tied to its exposed pad, which four vias take down to
    // In1.Cu, where GND is a plane. The same board with GND a pour drawn on In1.Cu instead: a pin tied
    // into copper that is down holds no lane in either, so the lanes of the two boards are the same
    let lanes = |sc: Scene| -> usize {
        let routed = route(sc, &Cfg { radius_mm: 0.0, ..Cfg::default() }).unwrap();
        let said = routed.lines(true);
        let l = said.iter().find(|l| l.trim_start().starts_with("cost terms: lane (")).unwrap_or_else(|| panic!("{:?}", said));
        l.trim_start()["cost terms: lane (".len()..].split(' ').next().unwrap().parse().unwrap()
    };
    let plane = Scene::load(&fixture("tie_rules.json")).unwrap();
    let mut pour = plane.clone();
    let gnd = pour.nets.iter().position(|n| n.name == "GND").unwrap();
    pour.nets[gnd].plane = None;
    pour.draw_pour(gnd, 1);
    let (a, b) = (lanes(plane), lanes(pour));
    assert!(a > 0 && a == b, "{} lane nodes with a plane, {} with a pour", a, b);
}

#[test]
fn a_wide_pad_with_open_exit_does_not_narrow_behind_a_hole() {
    // USB-C VBUS geometry: J1.A4B9 and J1.B4A9 are 0.55x1.10 mm pads (wider than 0.508 mm VBUS),
    // completely open out the front (+X) at full width, with 0.70 mm NPTH alignment holes tight
    // behind them (-X). VBUS must leave at full 0.508 mm width and never narrow into a stub
    // behind the NPTH holes.
    let text = std::fs::read_to_string(fixture("stub_wide_open_exit.json")).unwrap();
    let sc = Scene::parse(&text).unwrap();
    let routed = route(sc.clone(), &Cfg::default()).unwrap();
    assert!(routed.open_nets().is_empty());
    let plan = routed.plan();
    let t: Vec<_> = tracks(&plan).into_iter().filter(|t| t.0 == "VBUS").collect();
    assert!(!t.is_empty(), "{}", plan);
    assert!(t.iter().all(|t| (t.1 - 0.508).abs() < 1e-9), "VBUS narrowed unexpectedly: {:?}", t);
    assert_eq!(routed.exit_code(true), astar::exit::WHOLE, "{}", plan);
    let planes = astar::check::scene_planes(&astar::json::parse(&text).unwrap(), &sc);
    let read = astar::check::plan::Plan::from_json(&astar::json::parse(&plan).unwrap()).unwrap();
    let r = astar::check::check(&sc, &read, &planes);
    assert!(r.findings.is_empty(), "{:?}", r.findings);
}

#[test]
fn a_shut_in_pad_keeps_its_stub_beside_an_open_pad_of_its_net() {
    // stub_across's pin, shut in but for a way out 0.66 mm wide where PWR's 0.5 mm does not fit, with a
    // second pad of PWR 0.7 mm from it outside the walls, in the open. Whether the full width leaves a
    // pad is asked of that pad's own copper, not of its net's copper beside it: the pin keeps its
    // pocket, is left by its stub, and every pad of the net is joined
    let text = std::fs::read_to_string(fixture("stub_shut_beside_open.json")).unwrap();
    let sc = Scene::parse(&text).unwrap();
    let routed = route(sc.clone(), &Cfg::default()).unwrap();
    assert!(routed.open_nets().is_empty());
    let plan = routed.plan();
    let t = tracks(&plan);
    let pin = (2.75, 2.75, 3.25, 3.25);
    assert!(t.iter().any(|t| t.1 < 0.5 - 1e-9 && t.2.iter().any(|&p| off(p, pin) < 1e-6)), "{:?}", t);
    let planes = astar::check::scene_planes(&astar::json::parse(&text).unwrap(), &sc);
    let read = astar::check::plan::Plan::from_json(&astar::json::parse(&plan).unwrap()).unwrap();
    let r = astar::check::check(&sc, &read, &planes);
    assert!(r.findings.is_empty(), "{:?}", r.findings);
}

#[test]
fn an_end_pin_whose_way_out_stands_narrow_keeps_its_stub() {
    // SIG asks 0.2 mm. Its pin, U.3, is the end one of a row of pins 0.28 mm wide, as wide as the net
    // and more, and a via of ground stands by the mouth of its way out: the way out is laid at the
    // narrowest track, and the full width does not start from its end. Off the pin's outer side the
    // full width fits, and no track of the rounds leaves a pin by its side. Whether the full width
    // leaves a pad is asked from where that pad's track starts: the pin keeps its pocket, is left by a
    // stub, and SIG is joined
    let text = std::fs::read_to_string(fixture("stub_end_pin.json")).unwrap();
    let sc = Scene::parse(&text).unwrap();
    let routed = route(sc.clone(), &Cfg::default()).unwrap();
    assert!(routed.open_nets().is_empty());
    let plan = routed.plan();
    let t = tracks(&plan);
    let pin = (5.62, 4.86, 6.42, 5.14);
    assert!(t.iter().any(|t| t.1 < 0.2 - 1e-9 && t.2.iter().any(|&p| off(p, pin) < 1e-6)), "{:?}", t);
    let planes = astar::check::scene_planes(&astar::json::parse(&text).unwrap(), &sc);
    let read = astar::check::plan::Plan::from_json(&astar::json::parse(&plan).unwrap()).unwrap();
    let r = astar::check::check(&sc, &read, &planes);
    assert!(r.findings.is_empty(), "{:?}", r.findings);
}
