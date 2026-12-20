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
    let (code, said) = astar(&["scoot", &board, "-o", &out, "--part", "C1", "--by", "0.5,0"]);
    assert_eq!(code, Some(0), "{}", said);
    assert!(said.contains("astar: scoot: C1 moved 0.5, 0 mm: 3 tracks cut 1.00 mm back and laid again"), "{}", said);
    let (before, after) = (scene(&board), scene(&out));
    for name in ["C1.1", "C1.2"] {
        let (a, b) = (pad(&before, name), pad(&after, name));
        assert!((b.0 - a.0 - 0.5).abs() < 1e-6 && (b.1 - a.1).abs() < 1e-6, "{} went from {:?} to {:?}", name, a, b);
    }
    // nothing of any other net is touched, and every net is joined as it was
    assert_eq!(tracks(&before, &["+5V", "GND"], false), tracks(&after, &["+5V", "GND"], false));
    whole(&dir, &out);
    // the same scoot gives the same board
    let twice = dir.join("twice.kicad_pcb").to_str().unwrap().to_string();
    assert_eq!(astar(&["scoot", &board, "-o", &twice, "--part", "C1", "--by", "0.5,0"]).0, Some(0));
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
    let (code, said) = astar(&["scoot", &board, "-o", out.to_str().unwrap(), "--part", "U1", "--by", "0.5,0"]);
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
    let reach = 1.5;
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
    std::fs::remove_dir_all(&dir).ok();
}
