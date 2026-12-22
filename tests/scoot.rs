//! Scoot (`io::scoot`): a part, or a stretch of a track, moved aside on a routed board with the copper
//! on it kept joined. The board is dock as astar itself routes it: no copper here is laid by hand.

use astar::scene::PathPiece;
use astar::Scene;
use std::path::{Path, PathBuf};
use std::process::Command;

fn astar(args: &[&str]) -> (Option<i32>, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_astar")).args(args).output().unwrap();
    (out.status.code(), String::from_utf8_lossy(&out.stderr).to_string())
}

/// A folder of the test's own, with dock routed in it.
fn routed(name: &str) -> (PathBuf, String) {
    let dir = std::env::temp_dir().join(format!("astar-scoot-{}-{}", name, std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let board = dir.join("dock.kicad_pcb").to_str().unwrap().to_string();
    let (code, said) = astar(&["route", "corpus/boards/dock/dock.kicad_pcb", "-o", &board]);
    assert_eq!(code, Some(0), "{}", said);
    (dir, board)
}

fn scene(board: &str) -> Scene {
    astar::io::read(board).unwrap().to_scene().unwrap()
}

fn pad(sc: &Scene, name: &str) -> (f64, f64) {
    let p = sc.pads.iter().find(|p| format!("{}.{}", p.ref_, p.num) == name).unwrap();
    (p.x, p.y)
}

/// The tracks of a scene as text, one a track: the nets named, or all but those.
fn tracks(sc: &Scene, nets: &[&str], only: bool) -> Vec<String> {
    let mut out: Vec<String> = sc.copper.tracks.iter().filter(|t| nets.contains(&sc.nets[t.net as usize].name.as_str()) == only).map(|t| format!("{} {} {} {:?}", sc.nets[t.net as usize].name, t.layer, t.width, t.path)).collect();
    out.sort();
    out
}

/// Every net of the board is joined by the copper it has: a route of it lays nothing.
fn whole(dir: &Path, board: &str) {
    let again = dir.join("again.kicad_pcb");
    let (code, said) = astar(&["route", board, "-o", again.to_str().unwrap()]);
    assert_eq!(code, Some(0), "{}", said);
    assert!(said.contains("28 of 28 nets joined, 0.0 mm, 0 vias"), "{}", said);
}

#[test]
fn a_part_moves_and_its_tracks_are_laid_again_from_where_they_were_cut() {
    let (dir, board) = routed("part");
    let out = dir.join("out.kicad_pcb").to_str().unwrap().to_string();
    let (code, said) = astar(&["scoot", &board, "-o", &out, "--part", "C1", "--by", "0,-0.5"]);
    assert_eq!(code, Some(0), "{}", said);
    assert!(said.contains("astar: scoot: C1 moved 0, -0.5 mm: 3 tracks cut 1.00 mm back and laid again"), "{}", said);
    let (before, after) = (scene(&board), scene(&out));
    for name in ["C1.1", "C1.2"] {
        let (a, b) = (pad(&before, name), pad(&after, name));
        assert!((b.0 - a.0).abs() < 1e-6 && (b.1 - a.1 + 0.5).abs() < 1e-6, "{} went from {:?} to {:?}", name, a, b);
    }
    // nothing of any other net is touched, and every net is joined as it was
    assert_eq!(tracks(&before, &["+5V", "GND"], false), tracks(&after, &["+5V", "GND"], false));
    whole(&dir, &out);
    // the same scoot gives the same board
    let twice = dir.join("twice.kicad_pcb").to_str().unwrap().to_string();
    assert_eq!(astar(&["scoot", &board, "-o", &twice, "--part", "C1", "--by", "0,-0.5"]).0, Some(0));
    assert_eq!(std::fs::read(&out).unwrap(), std::fs::read(&twice).unwrap());
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn copper_that_hangs_on_the_part_alone_moves_with_it() {
    let (dir, board) = routed("alone");
    let out = dir.join("out.kicad_pcb").to_str().unwrap().to_string();
    let (code, said) = astar(&["scoot", &board, "-o", &out, "--part", "J5", "--by", "0,-0.5"]);
    assert_eq!(code, Some(0), "{}", said);
    let (before, after) = (scene(&board), scene(&out));
    // its drops to the ground pour went with it: as many vias as before, each one that is not where it
    // was is one that was there, half a millimetre on
    assert_eq!(before.copper.vias.len(), after.copper.vias.len());
    let at = |sc: &Scene, x: f64, y: f64| sc.copper.vias.iter().any(|v| (v.x - x).abs() < 1e-6 && (v.y - y).abs() < 1e-6);
    let moved: Vec<(f64, f64)> = after.copper.vias.iter().filter(|v| !at(&before, v.x, v.y)).map(|v| (v.x, v.y)).collect();
    assert!(!moved.is_empty());
    for (x, y) in moved {
        assert!(at(&before, x, y + 0.5), "the via at ({}, {}) is not one that moved with J5", x, y);
    }
    whole(&dir, &out);
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn a_stretch_of_a_track_moves_as_it_is_and_is_joined_at_both_ends() {
    let (dir, board) = routed("stretch");
    let out = dir.join("out.kicad_pcb").to_str().unwrap().to_string();
    let (code, said) = astar(&["scoot", &board, "-o", &out, "--net", "HP_OUT_R", "--at", "30.05,23@B.Cu", "--by", "0.4,0", "--over", "4"]);
    assert_eq!(code, Some(0), "{}", said);
    assert!(said.contains("astar: scoot: HP_OUT_R at (30.05, 23): a stretch of its track moved 0.4, 0 mm"), "{}", said);
    let (before, after) = (scene(&board), scene(&out));
    // the four millimetres about the place stand 0.4 mm to the right, straight as they were
    let x = before.copper.tracks.iter().filter(|t| before.nets[t.net as usize].name == "HP_OUT_R").flat_map(|t| t.path.iter()).find_map(|p| match p {
        PathPiece::Line(v) if (v[0] - v[2]).abs() < 1e-9 && v[1].min(v[3]) < 21.0 && v[1].max(v[3]) > 25.0 => Some(v[0]),
        _ => None,
    });
    let x = x.expect("HP_OUT_R runs straight down past y 21 to 25 on the routed board");
    let stands = after.copper.tracks.iter().filter(|t| after.nets[t.net as usize].name == "HP_OUT_R").flat_map(|t| t.path.iter()).any(|p| match p {
        PathPiece::Line(v) => (v[0] - x - 0.4).abs() < 1e-6 && (v[2] - x - 0.4).abs() < 1e-6 && (v[1].min(v[3]) - 21.0).abs() < 1e-6 && (v[1].max(v[3]) - 25.0).abs() < 1e-6,
        _ => false,
    });
    assert!(stands, "{:?}", tracks(&after, &["HP_OUT_R"], true));
    assert_eq!(tracks(&before, &["HP_OUT_R"], false), tracks(&after, &["HP_OUT_R"], false));
    whole(&dir, &out);
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn a_scoot_into_a_neighbour_is_said_and_nothing_is_written() {
    let (dir, board) = routed("refused");
    let out = dir.join("out.kicad_pcb");
    // (onto R2's pads: no copper lifted and laid again makes room there)
    let (code, said) = astar(&["scoot", &board, "-o", out.to_str().unwrap(), "--part", "U1", "--by", "3,0"]);
    assert_eq!(code, Some(1), "{}", said);
    assert!(said.contains("astar: scoot: U1.") && said.contains("stands within"), "{}", said);
    assert!(said.contains("astar: scoot: not done:") && said.contains("is not written"), "{}", said);
    assert!(!out.exists());
    let (code, said) = astar(&["scoot", &board, "-o", out.to_str().unwrap(), "--part", "Q99", "--by", "0.5,0"]);
    assert_eq!(code, Some(2), "{}", said);
    assert!(said.contains("the board has no part Q99"), "{}", said);
    std::fs::remove_dir_all(&dir).ok();
}

/// The cutter on its own (`lift_window`): the copper within a reach of a place comes off, cut exactly
/// where it crosses the reach, what is left stays as it was, and a route of the board joins it again.
#[test]
fn the_copper_within_a_reach_of_a_place_is_lifted_and_the_rest_stays() {
    let (dir, board) = routed("window");
    let rd = astar::io::read(&board).unwrap();
    let sc = rd.to_scene().unwrap();
    let at = pad(&sc, "C1.1");
    // (2 mm: at 1.5 two +5V branches that meet at an acute angle are cut 0.18 mm apart, and two 0.5 mm
    // stumps that near stand on each other, which is copper joined and no tail)
    let reach = 2.0;
    let l = astar::io::scoot::lift_window(&rd, &sc, &[(at, reach)]).unwrap();
    assert!(l.tracks > 0 && !l.nets.is_empty() && !l.stumps.is_empty(), "{} tracks, {:?}", l.tracks, l.nets);
    assert_eq!(l.text, astar::io::scoot::lift_window(&rd, &sc, &[(at, reach)]).unwrap().text);
    let out = dir.join("lifted.kicad_pcb");
    std::fs::write(&out, &l.text).unwrap();
    std::fs::copy(dir.join("dock.kicad_pro"), dir.join("lifted.kicad_pro")).unwrap();
    let after = scene(out.to_str().unwrap());
    // no straight track is left inside the reach, and each stump ends on it
    let d = |p: (f64, f64)| ((p.0 - at.0).powi(2) + (p.1 - at.1).powi(2)).sqrt();
    for t in &after.copper.tracks {
        for p in &t.path {
            if let PathPiece::Line(q) = p {
                let (a, b) = ((q[0], q[1]), (q[2], q[3]));
                let (dx, dy) = (b.0 - a.0, b.1 - a.1);
                let s = (((at.0 - a.0) * dx + (at.1 - a.1) * dy) / (dx * dx + dy * dy)).clamp(0.0, 1.0);
                assert!(d((a.0 + dx * s, a.1 + dy * s)) > reach - 1e-4, "{} is left at {:?} to {:?}", after.nets[t.net as usize].name, a, b);
            }
        }
    }
    for (net, x, y, _) in &l.stumps {
        assert!((d((*x, *y)) - reach).abs() < 1e-6, "the stump of {} at {}, {}", net, x, y);
    }
    // the nets it did not name keep every track
    let names: Vec<&str> = l.nets.iter().map(|n| n.as_str()).collect();
    assert_eq!(tracks(&sc, &names, false), tracks(&after, &names, false));
    assert_eq!(after.copper.vias.len() + l.vias, sc.copper.vias.len());
    // and the board is whole again when it is routed
    let again = dir.join("again.kicad_pcb");
    let (code, said) = astar(&["route", out.to_str().unwrap(), "-o", again.to_str().unwrap()]);
    assert_eq!(code, Some(0), "{}", said);
    assert!(said.contains("28 of 28 nets joined"), "{}", said);

    // the tails (`trim_tails`). What dangled on the board before the lift is spared
    let spare = astar::io::scoot::loose_ends(&rd, &sc, &l.nets);
    // on the lifted board before any route every stump is a tail: each goes back to what holds it, no
    // track is left ending at a stump, and a route still joins the board
    let rd4 = astar::io::read(out.to_str().unwrap()).unwrap();
    let bare = astar::io::scoot::trim_tails(&rd4, &after, &l.nets, &spare).unwrap();
    assert!(bare.tracks >= l.stumps.len() / 2, "{} tracks trimmed for {} stumps", bare.tracks, l.stumps.len());
    let cut = dir.join("cut.kicad_pcb");
    std::fs::write(&cut, &bare.text).unwrap();
    std::fs::copy(dir.join("dock.kicad_pro"), dir.join("cut.kicad_pro")).unwrap();
    let cut_sc = scene(cut.to_str().unwrap());
    // (a net with a pour aside: a track that ends in its pour stands on it)
    for t in cut_sc.copper.tracks.iter().filter(|t| !cut_sc.copper.zones.iter().any(|z| z.net == t.net)) {
        for p in &t.path {
            if let PathPiece::Line(q) = p {
                for (net, x, y, _) in &l.stumps {
                    let ends = [(q[0], q[1]), (q[2], q[3])];
                    assert!(*net != cut_sc.nets[t.net as usize].name || ends.iter().all(|e| (e.0 - x).hypot(e.1 - y) > 1e-3), "a tail of {} is left at {}, {}", net, x, y);
                }
            }
        }
    }
    assert_eq!(tracks(&after, &names, false), tracks(&cut_sc, &names, false));
    let rd5 = astar::io::read(cut.to_str().unwrap()).unwrap();
    let more = astar::io::scoot::trim_tails(&rd5, &cut_sc, &l.nets, &spare).unwrap();
    assert_eq!((more.tracks, more.vias, more.split), (0, 0, 0), "a second trim finds more");
    let (code, said) = astar(&["route", cut.to_str().unwrap(), "-o", dir.join("cut-routed.kicad_pcb").to_str().unwrap()]);
    assert_eq!(code, Some(0), "{}", said);
    assert!(said.contains("28 of 28 nets joined"), "{}", said);
    // on the board routed again, a trim leaves every net joined
    let again = again.to_str().unwrap();
    let rd2 = astar::io::read(again).unwrap();
    let sc2 = rd2.to_scene().unwrap();
    let t = astar::io::scoot::trim_tails(&rd2, &sc2, &l.nets, &spare).unwrap();
    let trimmed = dir.join("trimmed.kicad_pcb");
    std::fs::write(&trimmed, &t.text).unwrap();
    std::fs::copy(dir.join("dock.kicad_pro"), dir.join("trimmed.kicad_pro")).unwrap();
    let last = scene(trimmed.to_str().unwrap());
    assert_eq!(tracks(&sc2, &names, false), tracks(&last, &names, false));
    let (code, said) = astar(&["route", trimmed.to_str().unwrap(), "-o", dir.join("last.kicad_pcb").to_str().unwrap()]);
    assert_eq!(code, Some(0), "{}", said);
    assert!(said.contains("28 of 28 nets joined, 0.0 mm, 0 vias"), "{}", said);
    // and a board nothing was lifted from loses nothing: all that dangles on it is spared
    let same = astar::io::scoot::trim_tails(&rd, &sc, &l.nets, &spare).unwrap();
    assert_eq!((same.tracks, same.vias, same.split), (0, 0, 0));
    std::fs::remove_dir_all(&dir).ok();
}

/// The part move on its own (`move_part`): the part and nothing else, with where its pads were and are.
#[test]
fn a_part_is_moved_in_the_text_and_no_track_is_touched() {
    let (dir, board) = routed("move");
    let rd = astar::io::read(&board).unwrap();
    let sc = rd.to_scene().unwrap();
    let m = astar::io::scoot::move_part(&rd, &sc, "C1", (0.5, -0.25)).unwrap();
    let out = dir.join("moved.kicad_pcb");
    std::fs::write(&out, &m.text).unwrap();
    std::fs::copy(dir.join("dock.kicad_pro"), dir.join("moved.kicad_pro")).unwrap();
    let after = scene(out.to_str().unwrap());
    assert_eq!(m.pads.len(), 2);
    for (name, was, is) in &m.pads {
        assert_eq!(pad(&sc, name), *was);
        let now = pad(&after, name);
        assert!((now.0 - is.0).abs() < 1e-6 && (now.1 - is.1).abs() < 1e-6 && (is.0 - was.0 - 0.5).abs() < 1e-9 && (is.1 - was.1 + 0.25).abs() < 1e-9, "{} is at {:?}, said {:?}", name, now, is);
    }
    assert_eq!(tracks(&sc, &[], false), tracks(&after, &[], false));
    assert!(astar::io::scoot::move_part(&rd, &sc, "Q99", (0.5, 0.0)).is_err());
    std::fs::remove_dir_all(&dir).ok();
}

/// Several parts as one (`move_parts`): turned a quarter about the middle of their places, each pad is where
/// the turn puts it and the board read again agrees.
#[test]
fn parts_turned_together_about_one_point_keep_their_places_against_each_other() {
    let (dir, board) = routed("turn");
    let rd = astar::io::read(&board).unwrap();
    let sc = rd.to_scene().unwrap();
    let mut refs: Vec<String> = sc.pads.iter().filter(|p| p.ref_.starts_with('C')).map(|p| p.ref_.clone()).collect();
    refs.dedup();
    refs.truncate(2);
    assert_eq!(refs.len(), 2);
    let how = astar::io::scoot::Shift::By { by: (0.0, 0.0), turn: 90.0, about: None };
    let m = astar::io::scoot::move_parts(&rd, &sc, &refs, &how).unwrap();
    let out = dir.join("turned.kicad_pcb");
    std::fs::write(&out, &m.text).unwrap();
    std::fs::copy(dir.join("dock.kicad_pro"), dir.join("turned.kicad_pro")).unwrap();
    let after = scene(out.to_str().unwrap());
    let d = |a: (f64, f64), b: (f64, f64)| (a.0 - b.0).hypot(a.1 - b.1);
    for (name, _, is) in &m.pads {
        assert!(d(pad(&after, name), *is) < 1e-6, "{} is at {:?}, said {:?}", name, pad(&after, name), is);
    }
    // a turn keeps every distance between the pads that moved
    for (a, wa, ia) in &m.pads {
        for (b, wb, ib) in &m.pads {
            assert!((d(*wa, *wb) - d(*ia, *ib)).abs() < 1e-6, "{} and {}", a, b);
        }
    }
    assert!(m.pads.iter().any(|(_, was, is)| d(*was, *is) > 0.1));
    std::fs::remove_dir_all(&dir).ok();
}

/// `astar move`: the part moved, the copper round its pads lifted and laid again, every net joined.
#[test]
fn a_move_lifts_the_copper_round_the_part_and_lays_it_again() {
    let (dir, board) = routed("verb");
    let before = scene(&board);
    let out = dir.join("moved.kicad_pcb").to_str().unwrap().to_string();
    let (code, said) = astar(&["move", &board, "-o", &out, "--part", "C1", "--by", "0.5,-0.25"]);
    assert_eq!(code, Some(0), "{}", said);
    assert!(said.contains("astar: move: C1 moved"), "{}", said);
    let after = scene(&out);
    let (was, is) = (pad(&before, "C1.1"), pad(&after, "C1.1"));
    assert!((is.0 - was.0 - 0.5).abs() < 1e-6 && (is.1 - was.1 + 0.25).abs() < 1e-6);
    whole(&dir, &out);
    std::fs::remove_dir_all(&dir).ok();
}

/// A move says where it leaves the moved part's courtyard further into another's than the board came
/// with, and writes the board all the same. C1's courtyard is 0.44 mm under U1's.
#[test]
fn a_move_says_the_courtyards_it_leaves_on_each_other() {
    let (dir, board) = routed("yards");
    let at = |n: &str| dir.join(n).to_str().unwrap().to_string();
    let (code, said) = astar(&["move", &board, "-o", &at("in.kicad_pcb"), "--part", "C1", "--by", "0,-0.5"]);
    assert_eq!(code, Some(0), "{}", said);
    assert!(said.contains("astar: move: C1's courtyard is 0.060 mm into U1's, which it was not before the move"), "{}", said);
    whole(&dir, &at("in.kicad_pcb"));
    // further in from there: how far it was is said. Out again by less than it went in: nothing is
    let (code, said) = astar(&["move", &at("in.kicad_pcb"), "-o", &at("further.kicad_pcb"), "--part", "C1", "--by", "0,-0.2"]);
    assert_eq!(code, Some(0), "{}", said);
    assert!(said.contains("astar: move: C1's courtyard is 0.260 mm into U1's, 0.060 mm before the move"), "{}", said);
    let (code, said) = astar(&["move", &at("further.kicad_pcb"), "-o", &at("back.kicad_pcb"), "--part", "C1", "--by", "0,0.1"]);
    assert_eq!(code, Some(0), "{}", said);
    assert!(!said.contains("courtyard"), "{}", said);
    // 0.005 mm in passes, as it passes KiCad's check
    let (code, said) = astar(&["move", &board, "-o", &at("just.kicad_pcb"), "--part", "C1", "--by", "0,-0.445"]);
    assert_eq!(code, Some(0), "{}", said);
    assert!(!said.contains("courtyard"), "{}", said);
    std::fs::remove_dir_all(&dir).ok();
}

/// A moved pad's own way down to its net's pour (a track from the pad to a via beside it) comes up whole
/// with the pad. Cut at the reach round the pad, the via and a stub of its track stood on where the
/// part had been, on nothing: here nearer R8's other pad, with the part 2 mm up, than the clearance,
/// and the move did not close.
#[test]
fn a_moved_pads_old_way_down_comes_up_with_the_pad() {
    let (dir, board) = routed("drop");
    let before = scene(&board);
    let gnd = before.nets.iter().position(|n| n.name == "GND").unwrap() as u16;
    let ends = |sc: &Scene| -> Vec<(f64, f64)> {
        let of = |q: &PathPiece| match q {
            PathPiece::Line(v) => [(v[0], v[1]), (v[2], v[3])],
            PathPiece::Arc(v) => [(v[0], v[1]), (v[4], v[5])],
        };
        sc.copper.tracks.iter().filter(|t| t.net == gnd).flat_map(|t| t.path.iter().flat_map(of).collect::<Vec<_>>()).collect()
    };
    // (the via beside R8's ground pad that a track of ground ends on: the pad's way down)
    let p = before.pads.iter().find(|p| p.ref_ == "R8" && p.num == "2").unwrap();
    let on = |e: &(f64, f64), v: &astar::scene::OldVia| (e.0 - v.x).hypot(e.1 - v.y) < v.size / 2.0;
    let via = before.copper.vias.iter().find(|v| v.net == gnd && p.shape.dist(v.x, v.y) > 0.0 && (v.x - p.x).hypot(v.y - p.y) < 1.5 && ends(&before).iter().any(|e| on(e, v))).expect("R8.2 goes down to GND by a via beside it").clone();
    let out = dir.join("moved.kicad_pcb").to_str().unwrap().to_string();
    let (code, said) = astar(&["move", &board, "-o", &out, "--part", "R8", "--by", "0,-2"]);
    assert_eq!(code, Some(0), "{}", said);
    let after = scene(&out);
    assert!(!after.copper.vias.iter().any(|v| v.net == gnd && (v.x - via.x).hypot(v.y - via.y) < 1e-6), "the via of the old way down stands yet at {}, {}\n{}", via.x, via.y, said);
    assert!(!ends(&after).iter().any(|e| on(e, &via)), "track of the old way down is left at {}, {}\n{}", via.x, via.y, said);
    whole(&dir, &out);
    std::fs::remove_dir_all(&dir).ok();
}

/// The trim after a route (`trim_tails`) and a pour whose fill is as the board came: a pad's way down
/// ends in a via that stands in a hole of the old fill (other copper stood there when the board was last
/// filled). The via is on its pour by the pour's outline, and it and its track stay: taken off, the pad
/// is left with no way down and the net is parted.
#[test]
fn the_trim_keeps_a_via_that_stands_in_a_hole_of_a_stale_fill() {
    let (dir, board) = routed("stale");
    let rd = astar::io::read(&board).unwrap();
    let mut sc = rd.to_scene().unwrap();
    let gnd = sc.nets.iter().position(|n| n.name == "GND").unwrap() as u16;
    let spare = astar::io::scoot::loose_ends(&rd, &sc, &["GND".to_string()]);
    // (a via of GND off every pad, with a track on it: a pad's way down)
    let v = sc.copper.vias.iter().find(|v| v.net == gnd && sc.pads.iter().all(|p| p.shape.dist(v.x, v.y) > v.size) && sc.copper.tracks.iter().any(|t| t.net == gnd && t.path.iter().any(|p| matches!(p, PathPiece::Line(q) if (q[0] - v.x).hypot(q[1] - v.y) < 1e-6 || (q[2] - v.x).hypot(q[3] - v.y) < 1e-6)))).expect("dock routed has a GND pad's way down").clone();
    let hole = vec![(v.x - 0.6, v.y - 0.6), (v.x + 0.6, v.y - 0.6), (v.x + 0.6, v.y + 0.6), (v.x - 0.6, v.y + 0.6)];
    let mut holed = 0;
    for z in sc.copper.zones.iter_mut().filter(|z| z.net == gnd) {
        z.fill = vec![astar::scene::Island { outline: z.outline.clone(), holes: vec![hole.clone()] }];
        holed += 1;
    }
    assert!(holed > 0, "dock has a GND pour");
    let t = astar::io::scoot::trim_tails(&rd, &sc, &["GND".to_string()], &spare).unwrap();
    assert_eq!((t.tracks, t.vias), (0, 0), "the trim took off copper of a net that was whole");
    std::fs::remove_dir_all(&dir).ok();
}

/// `astar move --again NET` with no part: nothing moves, the named net is lifted and laid again, the
/// rest stands, every net joined.
#[test]
fn a_named_net_is_laid_again_with_nothing_moved() {
    let (dir, board) = routed("again");
    let before = scene(&board);
    let net = before.nets.iter().find(|n| n.pads.len() == 2 && n.plane.is_none() && !before.copper.zones.iter().any(|z| before.nets[z.net as usize].name == n.name) && before.copper.tracks.iter().any(|t| before.nets[t.net as usize].name == n.name)).unwrap().name.clone();
    let out = dir.join("again.kicad_pcb").to_str().unwrap().to_string();
    let (code, said) = astar(&["move", &board, "-o", &out, "--again", &net]);
    assert_eq!(code, Some(0), "{}", said);
    assert!(said.contains("astar: move: nothing moved") && said.contains(&format!("for {}:", net)), "{}", said);
    whole(&dir, &out);
    std::fs::remove_dir_all(&dir).ok();
}

/// `astar move` by nothing: no pad has moved, so nothing is unsettled, no net is routed and the board
/// is written back as it was read, to the byte (`route::warm`).
#[test]
fn a_move_of_nothing_writes_the_board_back_as_it_was() {
    let (dir, board) = routed("zero");
    let out = dir.join("moved.kicad_pcb").to_str().unwrap().to_string();
    let (code, said) = astar(&["move", &board, "-o", &out, "--part", "C1", "--by", "0,0"]);
    assert_eq!(code, Some(0), "{}", said);
    assert!(said.contains("0 nets lifted and laid again"), "{}", said);
    assert!(std::fs::read(&board).unwrap() == std::fs::read(&out).unwrap(), "the board written differs from the board read\n{}", said);
    std::fs::remove_dir_all(&dir).ok();
}
