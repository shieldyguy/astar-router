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
    let (code, said) = astar(&["scoot", &board, "-o", &out, "--part", "C1", "--by", "-0.5,0"]);
    assert_eq!(code, Some(0), "{}", said);
    assert!(said.contains("astar: scoot: C1 moved -0.5, 0 mm: 3 tracks cut 2.00 mm back and laid again"), "{}", said);
    let (before, after) = (scene(&board), scene(&out));
    for name in ["C1.1", "C1.2"] {
        let (a, b) = (pad(&before, name), pad(&after, name));
        assert!((b.0 - a.0 + 0.5).abs() < 1e-6 && (b.1 - a.1).abs() < 1e-6, "{} went from {:?} to {:?}", name, a, b);
    }
    // nothing of any other net is touched, and every net is joined as it was
    assert_eq!(tracks(&before, &["+5V", "GND"], false), tracks(&after, &["+5V", "GND"], false));
    whole(&dir, &out);
    // the same scoot gives the same board
    let twice = dir.join("twice.kicad_pcb").to_str().unwrap().to_string();
    assert_eq!(astar(&["scoot", &board, "-o", &twice, "--part", "C1", "--by", "-0.5,0"]).0, Some(0));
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

/// The cutter on its own (`lift_window`): the copper within a reach of a place comes off, a track cut
/// exactly where its copper crosses the reach (its middle line the reach and half its own width from
/// the place), what is left stays as it was, and a route of the board joins it again.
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
    // no copper of a straight track is left inside the reach, and each stump's copper ends on it
    let d = |p: (f64, f64)| ((p.0 - at.0).powi(2) + (p.1 - at.1).powi(2)).sqrt();
    for t in &after.copper.tracks {
        for p in &t.path {
            if let PathPiece::Line(q) = p {
                let (a, b) = ((q[0], q[1]), (q[2], q[3]));
                let (dx, dy) = (b.0 - a.0, b.1 - a.1);
                let s = (((at.0 - a.0) * dx + (at.1 - a.1) * dy) / (dx * dx + dy * dy)).clamp(0.0, 1.0);
                assert!(d((a.0 + dx * s, a.1 + dy * s)) > reach + t.width / 2.0 - 1e-4, "{} is left at {:?} to {:?}", after.nets[t.net as usize].name, a, b);
            }
        }
    }
    for (net, x, y, layer) in &l.stumps {
        let ends_there = |p: &PathPiece| matches!(p, PathPiece::Line(q) if (q[0] - x).hypot(q[1] - y) < 1e-6 || (q[2] - x).hypot(q[3] - y) < 1e-6);
        let w = after.copper.tracks.iter().filter(|t| after.nets[t.net as usize].name == *net && after.layers[t.layer] == *layer).find(|t| t.path.iter().any(ends_there)).map(|t| t.width);
        let w = w.unwrap_or_else(|| panic!("the stump of {} at {}, {} is the end of no track left", net, x, y));
        assert!((d((*x, *y)) - reach - w / 2.0).abs() < 1e-6, "the stump of {} at {}, {}, {} mm wide", net, x, y, w);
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

/// How many footprints of a board's text state their place by `(at ...)`, and how many it has.
fn placed_by_at(text: &str) -> (usize, usize) {
    let (mut in_fp, mut at, mut all) = (false, 0, 0);
    for line in text.lines() {
        if line.starts_with("\t(") {
            in_fp = line.starts_with("\t(footprint ");
            all += in_fp as usize;
        }
        at += (in_fp && line.starts_with("\t\t(at ")) as usize;
    }
    (at, all)
}

/// The board's text with every footprint placed as the house format places it: `(transform (translate
/// x y) (rotate deg) (scale 1 1))` where `(at x y [deg])` stood, each list on a line of its own and
/// `(rotate 0)` for a part that is not turned. KiCad 10.99 saves a board so (its writer prints the
/// three lists always), and nothing else of a footprint changes with it but the points of a rule area
/// it carries (`house_area`).
fn house_form(text: &str) -> String {
    let (mut out, mut in_fp, mut n) = (String::new(), false, 0);
    for line in text.lines() {
        if line.starts_with("\t(") {
            in_fp = line.starts_with("\t(footprint ");
        }
        match line.strip_prefix("\t\t(at ").and_then(|l| l.strip_suffix(')')).filter(|_| in_fp) {
            Some(at) => {
                let v: Vec<&str> = at.split(' ').collect();
                out.push_str(&format!("\t\t(transform\n\t\t\t(translate {} {})\n\t\t\t(rotate {})\n\t\t\t(scale 1 1)\n\t\t)\n", v[0], v[1], v.get(2).unwrap_or(&"0")));
                n += 1;
            }
            None => {
                out.push_str(line);
                out.push('\n');
            }
        }
    }
    assert!(n > 0 && placed_by_at(&out) == (0, n) && placed_by_at(text) == (n, n));
    out
}

/// The lines that place each footprint of a board's text by `transform`, in the board's order.
fn seats(text: &str) -> Vec<String> {
    let (mut out, mut cur): (Vec<String>, Option<String>) = (Vec::new(), None);
    for line in text.lines() {
        if line == "\t\t(transform" {
            cur = Some(String::new());
        }
        if let Some(c) = cur.as_mut() {
            c.push_str(line);
            c.push('\n');
            if line == "\t\t)" {
                out.push(cur.take().unwrap());
            }
        }
    }
    out
}

/// A footprint placed by `transform` is moved and turned as one placed by `(at ...)`: by a distance,
/// by a turn about the middle of the parts and about a point given, and to a place with an angle, the
/// same pads go to the same places; its place and its angle are each written where they stood, as
/// KiCad writes them; a move by nothing writes the board back to the byte; and `astar move` closes on
/// such a board.
#[test]
fn a_part_placed_by_transform_is_moved_as_one_placed_by_at() {
    use astar::io::scoot::{move_parts, Shift};
    let (dir, board) = routed("house");
    let house = dir.join("house.kicad_pcb").to_str().unwrap().to_string();
    std::fs::write(&house, house_form(&std::fs::read_to_string(&board).unwrap())).unwrap();
    std::fs::copy(dir.join("dock.kicad_pro"), dir.join("house.kicad_pro")).unwrap();
    let came = std::fs::read_to_string(&house).unwrap();
    let (rd, rdh) = (astar::io::read(&board).unwrap(), astar::io::read(&house).unwrap());
    let (sc, sch) = (rd.to_scene().unwrap(), rdh.to_scene().unwrap());
    // the two boards are one board to the reader
    assert_eq!(sc.pads.len(), sch.pads.len());
    for (p, q) in sc.pads.iter().zip(&sch.pads) {
        assert_eq!((&p.ref_, &p.num, p.x, p.y), (&q.ref_, &q.num, q.x, q.y));
    }
    let refs: Vec<String> = vec!["C1".into(), "R1".into()];
    let d = |a: (f64, f64), b: (f64, f64)| (a.0 - b.0).hypot(a.1 - b.1);
    let hows = [Shift::By { by: (0.5, -0.25), turn: 0.0, about: None }, Shift::By { by: (0.0, 0.0), turn: 90.0, about: None }, Shift::By { by: (0.3, 0.2), turn: -90.0, about: Some((12.0, 9.0)) }, Shift::To { at: (20.0, 20.0), rot: Some(-90.0) }];
    for (k, how) in hows.iter().enumerate() {
        let (m, mh) = (move_parts(&rd, &sc, &refs, how).unwrap(), move_parts(&rdh, &sch, &refs, how).unwrap());
        assert_eq!(m.pads, mh.pads, "move {}", k);
        assert!(m.pads.iter().any(|(_, was, is)| d(*was, *is) > 0.1));
        let out = dir.join(format!("house-{}.kicad_pcb", k));
        std::fs::write(&out, &mh.text).unwrap();
        std::fs::copy(dir.join("dock.kicad_pro"), dir.join(format!("house-{}.kicad_pro", k))).unwrap();
        let after = scene(out.to_str().unwrap());
        for (name, _, is) in &mh.pads {
            assert!(d(pad(&after, name), *is) < 1e-6, "move {}: {} is at {:?}, said {:?}", k, name, pad(&after, name), is);
        }
        // the form it came in: no footprint is given an `(at ...)` of its own, and each list of a place
        // stands where it stood, on its own line
        assert!(placed_by_at(&mh.text).0 == 0 && mh.text.matches("(transform").count() == came.matches("(transform").count(), "move {}", k);
        for list in ["\n\t\t(transform\n", "\n\t\t\t(translate ", "\n\t\t\t(rotate ", "\n\t\t\t(scale 1 1)\n"] {
            assert_eq!(mh.text.matches(list).count(), came.matches(list).count(), "move {}: {:?}", k, list);
        }
        assert_eq!(seats(&mh.text).len(), seats(&came).len(), "move {}", k);
    }
    // turned a quarter and turned back, every footprint's place is written as it came: C1, at 0
    // degrees, says `(rotate 0)` again, and R1, at -90, said it in between
    let quarter = |t: f64| Shift::By { by: (0.0, 0.0), turn: t, about: None };
    let there = move_parts(&rdh, &sch, &refs, &quarter(90.0)).unwrap().text;
    let changed = |a: &str, b: &str| seats(a).iter().zip(seats(b)).filter(|(x, y)| **x != *y).count();
    assert_eq!(changed(&there, &came), 2);
    assert_eq!(there.matches("\t\t\t(rotate 0)\n").count(), came.matches("\t\t\t(rotate 0)\n").count(), "C1 leaves 0 and R1 comes to it");
    assert_eq!(there.matches("\t\t\t(rotate 90)\n").count(), came.matches("\t\t\t(rotate 90)\n").count() + 1, "C1 comes to 90");
    let turned = dir.join("there.kicad_pcb").to_str().unwrap().to_string();
    std::fs::write(&turned, &there).unwrap();
    std::fs::copy(dir.join("dock.kicad_pro"), dir.join("there.kicad_pro")).unwrap();
    let rdt = astar::io::read(&turned).unwrap();
    let back = move_parts(&rdt, &rdt.to_scene().unwrap(), &refs, &quarter(-90.0)).unwrap().text;
    assert_eq!(seats(&back), seats(&came));
    // moved by nothing, the text is the text
    assert!(move_parts(&rdh, &sch, &refs, &Shift::By { by: (0.0, 0.0), turn: 0.0, about: None }).unwrap().text == came);
    // the verb: by nothing the board is written back to the byte; by something it closes and every net is joined
    let zero = dir.join("zero.kicad_pcb").to_str().unwrap().to_string();
    let (code, said) = astar(&["move", &house, "-o", &zero, "--part", "C1", "--by", "0,0"]);
    assert_eq!(code, Some(0), "{}", said);
    assert!(std::fs::read_to_string(&zero).unwrap() == came, "a move by nothing changed a board placed by transform");
    let out = dir.join("moved.kicad_pcb").to_str().unwrap().to_string();
    let (code, said) = astar(&["move", &house, "-o", &out, "--part", "C1", "--by", "0.5,-0.25"]);
    assert_eq!(code, Some(0), "{}", said);
    assert!(said.contains("astar: move: C1 moved"), "{}", said);
    let after = scene(&out);
    let (was, is) = (pad(&sch, "C1.1"), pad(&after, "C1.1"));
    assert!((is.0 - was.0 - 0.5).abs() < 1e-6 && (is.1 - was.1 + 0.25).abs() < 1e-6);
    whole(&dir, &out);
    // and it is the board the same move writes from `(at ...)`, but for where the footprints' places stand
    let plain = dir.join("plain.kicad_pcb").to_str().unwrap().to_string();
    let (code, said) = astar(&["move", &board, "-o", &plain, "--part", "C1", "--by", "0.5,-0.25"]);
    assert_eq!(code, Some(0), "{}", said);
    assert!(house_form(&std::fs::read_to_string(&plain).unwrap()) == std::fs::read_to_string(&out).unwrap(), "the two forms are moved to two boards");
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

/// A board drawn for one test, where the case is the copper itself and no route makes it: 14 x 10 mm,
/// two layers, R1.1 at 2,5 and R2.1 at 12,5 on the front, both of net N, and the copper given (`seg`,
/// `arc`, `via_at`).
fn drawn(name: &str, copper: &[String]) -> (PathBuf, String) {
    let dir = std::env::temp_dir().join(format!("astar-scoot-{}-{}", name, std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let id = |n: usize| format!("00000000-0000-4000-8000-{:012}", n);
    let part = |r: &str, x: f64, n: usize| {
        format!(
            "\t(footprint \"t:pad\"\n\t\t(layer \"F.Cu\")\n\t\t(uuid \"{}\")\n\t\t(at {} 5)\n\t\t(property \"Reference\" \"{}\"\n\t\t\t(at 0 -2 0)\n\t\t\t(layer \"F.SilkS\")\n\t\t\t(uuid \"{}\")\n\t\t)\n\t\t(pad \"1\" smd rect\n\t\t\t(at 0 0)\n\t\t\t(size 0.8 0.8)\n\t\t\t(layers \"F.Cu\")\n\t\t\t(net \"N\")\n\t\t\t(uuid \"{}\")\n\t\t)\n\t)\n",
            id(n),
            x,
            r,
            id(n + 1),
            id(n + 2)
        )
    };
    let mut text = String::from("(kicad_pcb\n\t(version 20260206)\n\t(generator \"pcbnew\")\n\t(generator_version \"10.0\")\n\t(general\n\t\t(thickness 1.6)\n\t\t(legacy_teardrops no)\n\t)\n\t(paper \"A4\")\n\t(layers\n\t\t(0 \"F.Cu\" signal)\n\t\t(2 \"B.Cu\" signal)\n\t\t(25 \"Edge.Cuts\" user)\n\t)\n");
    text += &part("R1", 2.0, 10);
    text += &part("R2", 12.0, 20);
    let c = [(0.0, 0.0), (14.0, 0.0), (14.0, 10.0), (0.0, 10.0)];
    for k in 0..4 {
        text += &format!("\t(gr_line\n\t\t(start {} {})\n\t\t(end {} {})\n\t\t(stroke\n\t\t\t(width 0.1)\n\t\t\t(type default)\n\t\t)\n\t\t(layer \"Edge.Cuts\")\n\t\t(uuid \"{}\")\n\t)\n", c[k].0, c[k].1, c[(k + 1) % 4].0, c[(k + 1) % 4].1, id(30 + k));
    }
    for (k, item) in copper.iter().enumerate() {
        text += &item.replace("UUID", &id(100 + k));
    }
    text += ")\n";
    let board = dir.join("drawn.kicad_pcb");
    std::fs::write(&board, text).unwrap();
    (dir, board.to_str().unwrap().to_string())
}

fn seg(a: (f64, f64), b: (f64, f64), layer: &str) -> String {
    format!("\t(segment\n\t\t(start {} {})\n\t\t(end {} {})\n\t\t(width 0.2)\n\t\t(layer \"{}\")\n\t\t(net \"N\")\n\t\t(uuid \"UUID\")\n\t)\n", a.0, a.1, b.0, b.1, layer)
}

fn arc(a: (f64, f64), m: (f64, f64), b: (f64, f64)) -> String {
    format!("\t(arc\n\t\t(start {} {})\n\t\t(mid {} {})\n\t\t(end {} {})\n\t\t(width 0.2)\n\t\t(layer \"F.Cu\")\n\t\t(net \"N\")\n\t\t(uuid \"UUID\")\n\t)\n", a.0, a.1, m.0, m.1, b.0, b.1)
}

fn via_at(x: f64, y: f64) -> String {
    format!("\t(via\n\t\t(at {} {})\n\t\t(size 0.6)\n\t\t(drill 0.3)\n\t\t(layers \"F.Cu\" \"B.Cu\")\n\t\t(net \"N\")\n\t\t(uuid \"UUID\")\n\t)\n", x, y)
}

/// The straight pieces of a scene on one layer, each from its lower end: (x0, y0, x1, y1).
fn lines_on(sc: &Scene, layer: usize) -> Vec<[f64; 4]> {
    let mut out: Vec<[f64; 4]> = sc
        .copper
        .tracks
        .iter()
        .filter(|t| t.layer == layer)
        .flat_map(|t| t.path.iter())
        .filter_map(|p| match p {
            PathPiece::Line(q) => Some(if (q[0], q[1]) <= (q[2], q[3]) { *q } else { [q[2], q[3], q[0], q[1]] }),
            PathPiece::Arc(_) => None,
        })
        .collect();
    out.sort_by(|a, b| a.partial_cmp(b).unwrap());
    out
}

/// The trim and a dead end that turns a corner. The corner is a small arc with a lead-in after it that
/// is shorter than half the track is wide (a corner begun off the grid), so both ends of the lead-in
/// are within reach of the arc and of the straight piece before the arc. With the tail past it gone
/// the lead-in is a spur back onto those two, which are joined without it, and the whole branch goes,
/// back to the track it left.
#[test]
fn the_trim_takes_a_dead_end_back_round_a_corner_with_a_short_lead_in() {
    let copper = [
        seg((2.0, 5.0), (12.0, 5.0), "F.Cu"),
        seg((7.0, 5.0), (7.0, 7.0), "F.Cu"),
        arc((7.0, 7.0), (7.0293, 7.0707), (7.1, 7.1)),
        seg((7.1, 7.1), (7.15, 7.1), "F.Cu"),
        seg((7.15, 7.1), (11.0, 7.1), "F.Cu"),
    ];
    let (dir, board) = drawn("spur", &copper);
    let rd = astar::io::read(&board).unwrap();
    let sc = rd.to_scene().unwrap();
    assert_eq!(sc.copper.tracks.iter().map(|t| t.path.len()).sum::<usize>(), 5);
    let t = astar::io::scoot::trim_tails(&rd, &sc, &["N".to_string()], &[]).unwrap();
    assert_eq!((t.tracks, t.vias, t.split), (4, 0, 0));
    let out = dir.join("trimmed.kicad_pcb");
    std::fs::write(&out, &t.text).unwrap();
    let after = scene(out.to_str().unwrap());
    assert_eq!(after.copper.tracks.iter().map(|t| t.path.len()).sum::<usize>(), 1);
    assert_eq!(lines_on(&after, 0), vec![[2.0, 5.0, 12.0, 5.0]]);
    // a dead end that dangled as the board came is the board's own, and stays
    let spare = astar::io::scoot::loose_ends(&rd, &sc, &["N".to_string()]);
    let t = astar::io::scoot::trim_tails(&rd, &sc, &["N".to_string()], &spare).unwrap();
    assert_eq!((t.tracks, t.vias, t.split), (0, 0, 0));
    std::fs::remove_dir_all(&dir).ok();
}

/// The trim and a track that goes on past its joint. Where a track ends on another a little short of
/// that one's end, the stretch past the joint is within the track's reach: KiCad counts the end as
/// joined, and it carries nothing. It goes, back to the joint. A stump so short that the track is on
/// both its ends (its far end is one KiCad calls dangling) goes whole, and what it stood on is joined
/// without it. What the board came with stays.
#[test]
fn the_trim_takes_a_track_back_to_its_joint_where_what_is_past_it_carries_nothing() {
    let nets = ["N".to_string()];
    let joined = |dir: &Path, text: &str| {
        let (out, again) = (dir.join("trimmed.kicad_pcb"), dir.join("again.kicad_pcb"));
        std::fs::write(&out, text).unwrap();
        let (code, said) = astar(&["route", out.to_str().unwrap(), "-o", again.to_str().unwrap()]);
        assert_eq!(code, Some(0), "{}", said);
        assert!(said.contains("1 of 1 nets joined, 0.0 mm, 0 vias"), "{}", said);
        scene(out.to_str().unwrap())
    };
    // a tail of 0.15 mm past a T
    let copper = [seg((2.0, 5.0), (7.15, 5.0), "F.Cu"), seg((7.0, 5.0), (7.0, 6.0), "F.Cu"), seg((7.0, 6.0), (12.0, 6.0), "F.Cu"), seg((12.0, 6.0), (12.0, 5.0), "F.Cu")];
    let (dir, board) = drawn("tail", &copper);
    let rd = astar::io::read(&board).unwrap();
    let sc = rd.to_scene().unwrap();
    let t = astar::io::scoot::trim_tails(&rd, &sc, &nets, &[]).unwrap();
    assert_eq!((t.tracks, t.vias, t.split), (1, 0, 0));
    assert_eq!(lines_on(&joined(&dir, &t.text), 0), vec![[2.0, 5.0, 7.0, 5.0], [7.0, 5.0, 7.0, 6.0], [7.0, 6.0, 12.0, 6.0], [12.0, 5.0, 12.0, 6.0]]);
    let spare = astar::io::scoot::loose_ends(&rd, &sc, &nets);
    assert_eq!(spare.len(), 1, "{:?}", spare);
    let t = astar::io::scoot::trim_tails(&rd, &sc, &nets, &spare).unwrap();
    assert_eq!((t.tracks, t.vias, t.split), (0, 0, 0));
    std::fs::remove_dir_all(&dir).ok();
    // a stump of 0.22 mm, and the track that leaves it 0.03 mm along it
    let copper = [seg((2.0, 5.0), (6.8, 5.0), "F.Cu"), seg((6.8, 5.0), (7.02, 5.0), "F.Cu"), seg((6.83, 5.0), (7.4, 5.6), "F.Cu"), seg((7.4, 5.6), (12.0, 5.6), "F.Cu"), seg((12.0, 5.6), (12.0, 5.0), "F.Cu")];
    let (dir, board) = drawn("stump", &copper);
    let rd = astar::io::read(&board).unwrap();
    let sc = rd.to_scene().unwrap();
    let t = astar::io::scoot::trim_tails(&rd, &sc, &nets, &[]).unwrap();
    assert_eq!((t.tracks, t.vias, t.split), (1, 0, 0));
    assert_eq!(lines_on(&joined(&dir, &t.text), 0), vec![[2.0, 5.0, 6.8, 5.0], [6.83, 5.0, 7.4, 5.6], [7.4, 5.6, 12.0, 5.6], [12.0, 5.0, 12.0, 5.6]]);
    let spare = astar::io::scoot::loose_ends(&rd, &sc, &nets);
    assert_eq!(spare.len(), 1, "{:?}", spare);
    let t = astar::io::scoot::trim_tails(&rd, &sc, &nets, &spare).unwrap();
    assert_eq!((t.tracks, t.vias, t.split), (0, 0, 0));
    std::fs::remove_dir_all(&dir).ok();
}

/// The trim and a tie. A piece 0.1 mm long stands past a track's end with its two ends as far from
/// that end, to the nanometre. KiCad counts in whole nanometres and gives a tie to the piece's far end,
/// so its near end dangles, and the trim takes the piece: the track and what the piece led to are
/// joined without it. (As plain doubles the near end is the nearer by a hair, and nothing would go.)
#[test]
fn the_trim_breaks_a_tie_between_a_short_pieces_ends_as_kicad_does() {
    let nets = ["N".to_string()];
    let copper = [
        seg((2.0, 5.0), (2.0, 6.1), "F.Cu"),
        seg((2.0, 6.1), (7.0, 6.1), "F.Cu"),
        seg((7.05, 6.05), (7.05, 6.15), "F.Cu"),
        seg((7.05, 6.15), (7.05, 7.5), "F.Cu"),
        seg((7.05, 7.5), (12.0, 7.5), "F.Cu"),
        seg((12.0, 7.5), (12.0, 5.0), "F.Cu"),
    ];
    let (dir, board) = drawn("tie", &copper);
    let rd = astar::io::read(&board).unwrap();
    let sc = rd.to_scene().unwrap();
    let t = astar::io::scoot::trim_tails(&rd, &sc, &nets, &[]).unwrap();
    assert_eq!((t.tracks, t.vias, t.split), (1, 0, 0));
    let (out, again) = (dir.join("trimmed.kicad_pcb"), dir.join("again.kicad_pcb"));
    std::fs::write(&out, &t.text).unwrap();
    let (code, said) = astar(&["route", out.to_str().unwrap(), "-o", again.to_str().unwrap()]);
    assert_eq!(code, Some(0), "{}", said);
    assert!(said.contains("1 of 1 nets joined, 0.0 mm, 0 vias"), "{}", said);
    assert_eq!(lines_on(&scene(out.to_str().unwrap()), 0), vec![[2.0, 5.0, 2.0, 6.1], [2.0, 6.1, 7.0, 6.1], [7.05, 6.15, 7.05, 7.5], [7.05, 7.5, 12.0, 7.5], [12.0, 5.0, 12.0, 7.5]]);
    std::fs::remove_dir_all(&dir).ok();
}

/// What the least lifts of a moved pad's own net where the pad stood (`lift_at` with the pad's shape):
/// the track on the pad, by its middle line, on the pad's own layers. The via beside the pad stays,
/// and the track under the pad on the other side of the board. A circle about the pad takes the via
/// with the track, the track as far as its copper is in the circle, and through the board the track
/// under the pad too.
#[test]
fn of_a_pads_own_net_the_track_on_the_pad_comes_up_and_the_via_beside_it_stays() {
    let copper = [seg((2.0, 5.0), (12.0, 5.0), "F.Cu"), via_at(2.5, 5.0), seg((1.7, 5.0), (2.5, 5.0), "B.Cu")];
    let (dir, board) = drawn("shape", &copper);
    let rd = astar::io::read(&board).unwrap();
    let sc = rd.to_scene().unwrap();
    let p = sc.pads.iter().position(|p| p.ref_ == "R1").unwrap();
    let (at, mask) = ((sc.pads[p].x, sc.pads[p].y), astar::io::scoot::pad_mask(&sc, p));
    assert_eq!(mask, 1);
    let read = |name: &str, text: &str| {
        let out = dir.join(name);
        std::fs::write(&out, text).unwrap();
        scene(out.to_str().unwrap())
    };
    let close = |a: &[[f64; 4]], b: &[[f64; 4]]| a.len() == b.len() && a.iter().zip(b).all(|(x, y)| (0..4).all(|k| (x[k] - y[k]).abs() < 1e-4));
    let under = [[1.7, 5.0, 2.5, 5.0]];
    // by the pad's shape: the track from the pad's middle to its edge, and nothing else
    let l = astar::io::scoot::lift_at(&rd, &sc, &[(at, 0.0, mask, None, Some(sc.pads[p].shape.clone()))], &[]).unwrap();
    assert_eq!((l.tracks, l.vias), (1, 0));
    let after = read("shape.kicad_pcb", &l.text);
    assert!(close(&lines_on(&after, 0), &[[2.4, 5.0, 12.0, 5.0]]), "{:?}", lines_on(&after, 0));
    assert!(close(&lines_on(&after, 1), &under) && after.copper.vias.len() == 1);
    // a circle about the pad, on the pad's layers: the via's copper is in it, and the via goes; the
    // track is cut where its copper leaves the circle, 0.6 mm and half its 0.2 mm from the pad's middle
    let l = astar::io::scoot::lift_at(&rd, &sc, &[(at, 0.6, mask, None, None)], &[]).unwrap();
    assert_eq!((l.tracks, l.vias), (1, 1));
    let after = read("circle.kicad_pcb", &l.text);
    assert!(close(&lines_on(&after, 0), &[[2.7, 5.0, 12.0, 5.0]]), "{:?}", lines_on(&after, 0));
    assert!(close(&lines_on(&after, 1), &under) && after.copper.vias.is_empty());
    // the circle through the board
    let l = astar::io::scoot::lift_at(&rd, &sc, &[(at, 0.6, u32::MAX, None, None)], &[]).unwrap();
    assert_eq!((l.tracks, l.vias), (2, 1));
    assert!(lines_on(&read("through.kicad_pcb", &l.text), 1).is_empty());
    // and a place that leaves a net's copper where it lies takes none of it
    let l = astar::io::scoot::lift_at(&rd, &sc, &[(at, 0.6, mask, Some("N".to_string()), None)], &[]).unwrap();
    assert_eq!((l.tracks, l.vias), (0, 0));
    std::fs::remove_dir_all(&dir).ok();
}

/// A pad moved by less than its own size still has its old track on it, or against it. That track is
/// no joint: it ends off the pad's middle (R1 0.3 mm aside: the track cut where the pad stood ends on
/// the pad's edge) or only touches the pad by its rim (0.45 mm aside: its middle line is 0.05 mm off
/// the pad). It comes up as far as the clearance from the pad and the pad's way is laid from the pad's
/// middle; the rest of the track stands.
#[test]
fn a_moved_pads_track_is_laid_again_from_the_pads_middle() {
    let copper = [seg((2.0, 5.0), (2.0, 7.0), "F.Cu"), seg((2.0, 7.0), (12.0, 7.0), "F.Cu"), seg((12.0, 7.0), (12.0, 5.0), "F.Cu")];
    for by in [0.3, 0.45] {
        let (dir, board) = drawn(&format!("middle{}", (by * 100.0) as usize), &copper);
        let out = dir.join("moved.kicad_pcb").to_str().unwrap().to_string();
        let (code, said) = astar(&["move", &board, "-o", &out, "--part", "R1", "--by", &format!("{},0", by)]);
        assert_eq!(code, Some(0), "{}", said);
        let after = scene(&out);
        let lines = lines_on(&after, 0);
        let mid = (2.0 + by, 5.0);
        assert_eq!(pad(&after, "R1.1"), mid);
        // a track ends at the pad's middle
        assert!(lines.iter().any(|v| [(v[0], v[1]), (v[2], v[3])].iter().any(|e| (e.0 - mid.0).hypot(e.1 - mid.1) < 1e-6)), "by {}: {:?}\n{}", by, lines, said);
        // what stands of the old track stops short of the pad: its copper (0.1 mm to its edge) is off
        // the pad, whose lower edge is at 5.4
        let old = lines.iter().find(|v| v[0] == 2.0 && v[2] == 2.0 && v[3] == 7.0);
        assert!(old.map_or(false, |v| v[1] >= 5.5), "by {}: {:?}\n{}", by, lines, said);
        // the track past the pad stands as it was drawn
        assert!(lines.contains(&[2.0, 7.0, 12.0, 7.0]) && lines.contains(&[12.0, 5.0, 12.0, 7.0]), "by {}: {:?}", by, lines);
        assert!(!said.contains("is joined by") && !said.contains("stands on the rim"), "{}", said);
        let (code, said) = astar(&["route", &out, "-o", dir.join("again.kicad_pcb").to_str().unwrap()]);
        assert_eq!(code, Some(0), "{}", said);
        assert!(said.contains("1 of 1 nets joined, 0.0 mm, 0 vias"), "{}", said);
        std::fs::remove_dir_all(&dir).ok();
    }
}

/// A via stays where a moved pad comes to stand on its rim, by an edge (0.3 mm aside) or by a corner
/// (0.45 mm aside and down): the pad's old track to it comes up, and the overlap of the two is no
/// joint to the route (`Scene::rim`), so the pad's own job lays one track from the pad's middle to the
/// via's.
#[test]
fn a_pad_set_down_on_the_rim_of_its_nets_via_is_joined_to_it_by_a_track() {
    let copper = [seg((2.0, 5.0), (2.9, 5.0), "F.Cu"), via_at(2.9, 5.0), seg((2.9, 5.0), (11.0, 5.0), "B.Cu"), via_at(11.0, 5.0), seg((11.0, 5.0), (12.0, 5.0), "F.Cu")];
    for (name, by) in [("rimedge", "0.3,0"), ("rimcorner", "0.45,0.45")] {
        let (dir, board) = drawn(name, &copper);
        let out = dir.join("moved.kicad_pcb").to_str().unwrap().to_string();
        let (code, said) = astar(&["move", &board, "-o", &out, "--part", "R1", "--by", by]);
        assert_eq!(code, Some(0), "{}", said);
        assert!(!said.contains("stands on the rim") && !said.contains("is joined by"), "{}", said);
        let after = scene(&out);
        let mid = pad(&after, "R1.1");
        // (the via's copper lies on the pad and its middle does not)
        let p = after.pads.iter().find(|p| p.ref_ == "R1").unwrap();
        assert!(p.shape.dist(2.9, 5.0) > 0.0 && p.shape.dist(2.9, 5.0) < 0.3, "by {}: {}", by, p.shape.dist(2.9, 5.0));
        assert_eq!(lines_on(&after, 0), vec![[mid.0, mid.1, 2.9, 5.0], [11.0, 5.0, 12.0, 5.0]], "by {}\n{}", by, said);
        assert_eq!(lines_on(&after, 1), vec![[2.9, 5.0, 11.0, 5.0]], "by {}", by);
        assert_eq!(after.copper.vias.len(), 2);
        let (code, said) = astar(&["route", &out, "-o", dir.join("again.kicad_pcb").to_str().unwrap()]);
        assert_eq!(code, Some(0), "{}", said);
        assert!(said.contains("1 of 1 nets joined, 0.0 mm, 0 vias"), "{}", said);
        std::fs::remove_dir_all(&dir).ok();
    }
}

/// Where that track cannot be laid (a rule area over the place lets no track and no via in), the board
/// is routed as KiCad reads it: the pad is joined by the via's copper on it, nothing is laid, and the
/// move says so.
#[test]
fn a_move_says_a_pad_left_standing_on_the_rim_of_its_nets_via() {
    let area = "\t(zone\n\t\t(net 0)\n\t\t(net_name \"\")\n\t\t(layers \"F.Cu\" \"B.Cu\")\n\t\t(uuid \"UUID\")\n\t\t(name \"K\")\n\t\t(hatch edge 0.5)\n\t\t(connect_pads\n\t\t\t(clearance 0)\n\t\t)\n\t\t(min_thickness 0.25)\n\t\t(keepout\n\t\t\t(tracks not_allowed)\n\t\t\t(vias not_allowed)\n\t\t\t(pads allowed)\n\t\t\t(copperpour allowed)\n\t\t\t(footprints allowed)\n\t\t)\n\t\t(fill\n\t\t\t(thermal_gap 0.5)\n\t\t\t(thermal_bridge_width 0.5)\n\t\t)\n\t\t(polygon\n\t\t\t(pts\n\t\t\t\t(xy 1.5 4) (xy 3.5 4) (xy 3.5 6) (xy 1.5 6)\n\t\t\t)\n\t\t)\n\t)\n".to_string();
    let copper = [seg((2.0, 5.0), (2.9, 5.0), "F.Cu"), via_at(2.9, 5.0), seg((2.9, 5.0), (11.0, 5.0), "B.Cu"), via_at(11.0, 5.0), seg((11.0, 5.0), (12.0, 5.0), "F.Cu"), area];
    let (dir, board) = drawn("rim", &copper);
    let out = dir.join("moved.kicad_pcb").to_str().unwrap().to_string();
    let (code, said) = astar(&["move", &board, "-o", &out, "--part", "R1", "--by", "0.3,0"]);
    assert_eq!(code, Some(0), "{}", said);
    assert!(said.contains("astar: move: R1.1 stands on the rim of a via of its net (N, the via at 2.90,5.00) and is joined by that alone: no track comes onto the pad"), "{}", said);
    let after = scene(&out);
    assert_eq!(lines_on(&after, 0), vec![[11.0, 5.0, 12.0, 5.0]]);
    assert_eq!(after.copper.vias.len(), 2);
    std::fs::remove_dir_all(&dir).ok();
}

/// Copper of a moved pad's own net is not in the pad's way, here on a net whose copper is fixed (by a
/// locked piece at R2: nothing of it is laid again but at the pad). A via of the net 0.2 mm from where
/// the pad comes to stand stays, and the pad is joined to it by a track. A via 0.1 mm from where the pad stood
/// that other copper of the net ends on stays, with the pad's track to it as far as the pad's old
/// edge, and the pad is joined to that. A via that was the pad's alone comes up, with the rest of the
/// pad's track to it.
#[test]
fn copper_of_a_moved_pads_own_net_is_not_in_the_pads_way() {
    let locked = |a: (f64, f64), b: (f64, f64)| seg(a, b, "F.Cu").replace("\t\t(width 0.2)\n", "\t\t(width 0.2)\n\t\t(locked yes)\n");
    let moved = |name: &str, copper: &[String], by: &str| {
        let (dir, board) = drawn(name, copper);
        assert!(scene(&board).copper.tracks.iter().any(|t| t.locked), "the board's last piece is locked");
        let out = dir.join("moved.kicad_pcb").to_str().unwrap().to_string();
        let (code, said) = astar(&["move", &board, "-o", &out, "--part", "R1", "--by", by]);
        assert_eq!(code, Some(0), "{}", said);
        assert!(!said.contains("is joined by") && !said.contains("stands on the rim"), "{}", said);
        let after = scene(&out);
        let (code, again) = astar(&["route", &out, "-o", dir.join("again.kicad_pcb").to_str().unwrap()]);
        assert_eq!(code, Some(0), "{}", again);
        assert!(again.contains("1 of 1 nets joined, 0.0 mm, 0 vias"), "{}\n{}", said, again);
        std::fs::remove_dir_all(&dir).ok();
        (after, said)
    };
    let vias = |sc: &Scene| {
        let mut v: Vec<(f64, f64)> = sc.copper.vias.iter().map(|v| (v.x, v.y)).collect();
        v.sort_by(|a, b| a.partial_cmp(b).unwrap());
        v
    };
    // where the pad comes to stand: the via beside it and the track under the board stay as drawn, and
    // one straight track joins the pad's middle to the via
    let (after, said) = moved("ownbeside", &[seg((2.0, 5.0), (3.2, 5.0), "F.Cu"), via_at(3.2, 5.0), seg((3.2, 5.0), (11.0, 5.0), "B.Cu"), via_at(11.0, 5.0), locked((11.0, 5.0), (12.0, 5.0))], "0.3,0");
    assert_eq!(vias(&after), vec![(3.2, 5.0), (11.0, 5.0)], "{}", said);
    assert_eq!(lines_on(&after, 0), vec![[2.3, 5.0, 3.2, 5.0], [11.0, 5.0, 12.0, 5.0]], "{}", said);
    assert_eq!(lines_on(&after, 1), vec![[3.2, 5.0, 11.0, 5.0]], "{}", said);
    // where the pad stood: the via the track under the board ends on stays, and the pad's track to it
    // from the pad's old edge (5.4); the pad is joined to that end
    let (after, said) = moved("ownstood", &[seg((2.0, 5.0), (2.0, 5.8), "F.Cu"), via_at(2.0, 5.8), seg((2.0, 5.8), (12.0, 5.8), "B.Cu"), via_at(12.0, 5.8), locked((12.0, 5.8), (12.0, 5.0))], "0,-2");
    assert_eq!(vias(&after), vec![(2.0, 5.8), (12.0, 5.8)], "{}", said);
    assert_eq!(lines_on(&after, 0), vec![[2.0, 3.0, 2.0, 5.4], [2.0, 5.4, 2.0, 5.8], [12.0, 5.0, 12.0, 5.8]], "{}", said);
    assert_eq!(lines_on(&after, 1), vec![[2.0, 5.8, 12.0, 5.8]], "{}", said);
    // a via nothing but the pad's track ends on: it and that track go with the pad
    let (after, said) = moved("ownalone", &[seg((2.0, 5.0), (11.0, 5.0), "F.Cu"), locked((11.0, 5.0), (12.0, 5.0)), seg((2.0, 5.0), (2.0, 5.8), "F.Cu"), via_at(2.0, 5.8)], "0,-2");
    assert!(vias(&after).is_empty(), "{:?}\n{}", vias(&after), said);
    let lines = lines_on(&after, 0);
    assert!(!lines.iter().any(|v| v[1].max(v[3]) > 5.0 + 1e-9), "track is left below where the pad stood: {:?}\n{}", lines, said);
}

/// A move lifts the least. C1 half a millimetre aside: its own net is cut where its pad stood and
/// joined again there, the ground under its other pad is cut at the pad, and that is all. Nothing
/// is laid further than 2 mm from where C1's pads were or are, the rest of +5V stands as the board
/// had it, and no other net is touched.
#[test]
fn a_move_lifts_only_the_copper_at_the_moved_pads() {
    let (dir, board) = routed("least");
    let before = scene(&board);
    let out = dir.join("moved.kicad_pcb").to_str().unwrap().to_string();
    let (code, said) = astar(&["move", &board, "-o", &out, "--part", "C1", "--by", "-0.5,-0.25"]);
    assert_eq!(code, Some(0), "{}", said);
    assert!(said.contains("Cut at the moved pads, where they stood and where they stand, and joined again (+5V)"), "{}", said);
    assert!(!said.contains("does not close"), "{}", said);
    let after = scene(&out);
    assert_eq!(tracks(&before, &["+5V", "GND"], false), tracks(&after, &["+5V", "GND"], false));
    let places: Vec<(f64, f64)> = ["C1.1", "C1.2"].iter().flat_map(|n| [pad(&before, n), pad(&after, n)]).collect();
    let pieces = |sc: &Scene| -> (Vec<[f64; 4]>, Vec<[f64; 6]>) {
        let k = sc.nets.iter().position(|n| n.name == "+5V").unwrap() as u16;
        let all: Vec<PathPiece> = sc.copper.tracks.iter().filter(|t| t.net == k).flat_map(|t| t.path.iter().copied()).collect();
        (all.iter().filter_map(|p| if let PathPiece::Line(v) = p { Some(*v) } else { None }).collect(), all.iter().filter_map(|p| if let PathPiece::Arc(v) = p { Some(*v) } else { None }).collect())
    };
    let far = |q: (f64, f64)| places.iter().all(|c| (q.0 - c.0).hypot(q.1 - c.1) > 2.0);
    let on = |lines: &[[f64; 4]], q: (f64, f64)| {
        lines.iter().any(|v| {
            let (dx, dy) = (v[2] - v[0], v[3] - v[1]);
            let s = (((q.0 - v[0]) * dx + (q.1 - v[1]) * dy) / (dx * dx + dy * dy).max(1e-18)).clamp(0.0, 1.0);
            (q.0 - v[0] - dx * s).hypot(q.1 - v[1] - dy * s) < 1e-4
        })
    };
    let (was, is) = (pieces(&before), pieces(&after));
    // every place of +5V's track further than that from the pads is on the one board as on the other:
    // none lifted there, none laid there
    for (a, b, what) in [(&was, &is, "lifted"), (&is, &was, "laid")] {
        for v in &a.0 {
            let n = ((v[2] - v[0]).hypot(v[3] - v[1]) / 0.05).ceil().max(1.0) as usize;
            for q in (0..=n).map(|k| (v[0] + (v[2] - v[0]) * k as f64 / n as f64, v[1] + (v[3] - v[1]) * k as f64 / n as f64)) {
                assert!(!far(q) || on(&b.0, q), "+5V is {} at {:?}, further than 2 mm from the moved pads\n{}", what, q, said);
            }
        }
        for v in &a.1 {
            assert!(!(far((v[0], v[1])) && far((v[4], v[5]))) || b.1.contains(v), "an arc of +5V is {} at {:?}\n{}", what, v, said);
        }
    }
    assert!(was != is);
    whole(&dir, &out);
    std::fs::remove_dir_all(&dir).ok();
}

/// A board of one differential pair, drawn bare for the test and routed by astar: 14 x 10 mm, two
/// layers, J1 at 2,5 and U1 at 12,5 on the front, pad 1 of each on USB_P and pad 2, 1 mm below it, on
/// USB_N.
fn pair_board(name: &str) -> (PathBuf, String) {
    pair_board_with(name, &[])
}

/// `pair_board` with one-pad parts beside the pair (`one_pad`).
fn pair_board_with(name: &str, others: &[(&str, f64, f64, &str)]) -> (PathBuf, String) {
    pair_board_stated(name, others, &[])
}

/// `pair_board_with`, routed with these flags too (the pairs the run states).
fn pair_board_stated(name: &str, others: &[(&str, f64, f64, &str)], flags: &[&str]) -> (PathBuf, String) {
    let dir = std::env::temp_dir().join(format!("astar-scoot-{}-{}", name, std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let id = |n: usize| format!("00000000-0000-4000-8000-{:012}", n);
    let pad = |num: usize, y: f64, net: &str, n: usize| format!("\t\t(pad \"{}\" smd rect\n\t\t\t(at 0 {})\n\t\t\t(size 0.6 0.6)\n\t\t\t(layers \"F.Cu\")\n\t\t\t(net \"{}\")\n\t\t\t(uuid \"{}\")\n\t\t)\n", num, y, net, id(n));
    let part = |r: &str, x: f64, n: usize| {
        format!(
            "\t(footprint \"t:pads\"\n\t\t(layer \"F.Cu\")\n\t\t(uuid \"{}\")\n\t\t(at {} 5)\n\t\t(property \"Reference\" \"{}\"\n\t\t\t(at 0 -2 0)\n\t\t\t(layer \"F.SilkS\")\n\t\t\t(uuid \"{}\")\n\t\t)\n{}{}\t)\n",
            id(n),
            x,
            r,
            id(n + 1),
            pad(1, -0.5, "USB_P", n + 2),
            pad(2, 0.5, "USB_N", n + 3)
        )
    };
    let mut text = String::from("(kicad_pcb\n\t(version 20260206)\n\t(generator \"pcbnew\")\n\t(generator_version \"10.0\")\n\t(general\n\t\t(thickness 1.6)\n\t\t(legacy_teardrops no)\n\t)\n\t(paper \"A4\")\n\t(layers\n\t\t(0 \"F.Cu\" signal)\n\t\t(2 \"B.Cu\" signal)\n\t\t(25 \"Edge.Cuts\" user)\n\t)\n");
    text += &part("J1", 2.0, 10);
    text += &part("U1", 12.0, 20);
    for (k, (r, x, y, net)) in others.iter().enumerate() {
        text += &one_pad(r, *x, *y, net, 200 + 10 * k);
    }
    let c = [(0.0, 0.0), (14.0, 0.0), (14.0, 10.0), (0.0, 10.0)];
    for k in 0..4 {
        text += &format!("\t(gr_line\n\t\t(start {} {})\n\t\t(end {} {})\n\t\t(stroke\n\t\t\t(width 0.1)\n\t\t\t(type default)\n\t\t)\n\t\t(layer \"Edge.Cuts\")\n\t\t(uuid \"{}\")\n\t)\n", c[k].0, c[k].1, c[(k + 1) % 4].0, c[(k + 1) % 4].1, id(30 + k));
    }
    text += ")\n";
    let bare = dir.join("bare.kicad_pcb");
    std::fs::write(&bare, text).unwrap();
    let board = dir.join("pair.kicad_pcb").to_str().unwrap().to_string();
    let args: Vec<&str> = ["route", bare.to_str().unwrap(), "-o", &board, "-v"].into_iter().chain(flags.iter().copied()).collect();
    let (code, said) = astar(&args);
    assert_eq!(code, Some(0), "{}", said);
    assert!(said.contains("USB_P and its mate: laid as a pair on F.Cu"), "{}", said);
    (dir, board)
}

/// One half of a differential pair named to be laid again takes its mate: both come up, and the two
/// are laid as the pair again. (Laid alone beside its standing mate the half is no pair.)
#[test]
fn a_pairs_half_named_to_be_laid_again_is_laid_with_its_mate_as_the_pair() {
    let (dir, board) = pair_board("half");
    for half in ["USB_P", "USB_N"] {
        let out = dir.join(format!("again-{}.kicad_pcb", half)).to_str().unwrap().to_string();
        let (code, said) = astar(&["move", &board, "-o", &out, "--again", half, "-v"]);
        assert_eq!(code, Some(0), "{}", said);
        assert!(said.contains("astar: move: nothing moved") && said.contains("of 2 nets lifted and laid again"), "{}", said);
        assert!(said.contains("USB_P and its mate: laid as a pair on F.Cu"), "{}", said);
        let (code, said) = astar(&["route", &out, "-o", dir.join("whole.kicad_pcb").to_str().unwrap()]);
        assert_eq!(code, Some(0), "{}", said);
        assert!(said.contains("2 of 2 nets joined, 0.0 mm, 0 vias"), "{}", said);
    }
    std::fs::remove_dir_all(&dir).ok();
}

/// Every net of a board is joined by the copper it has: a route of it lays nothing.
fn lays_nothing(dir: &Path, board: &str) {
    let again = dir.join("again.kicad_pcb");
    let (code, said) = astar(&["route", board, "-o", again.to_str().unwrap()]);
    assert_eq!(code, Some(0), "{}", said);
    assert!(said.contains(" nets joined, 0.0 mm, 0 vias"), "{}", said);
}

/// How far a board carries USB_P and USB_N side by side, and how far apart, mm: the straight track
/// of the one along straight track of the other on one layer, the two the same distance apart from
/// end to end of what they share; of the distances found, the one the most track lies at.
fn side_by_side(sc: &Scene) -> (f64, f64) {
    let lines = |net: &str| -> Vec<(usize, [f64; 4])> {
        let k = sc.nets.iter().position(|n| n.name == net).unwrap() as u16;
        sc.copper.tracks.iter().filter(|t| t.net == k).flat_map(|t| t.path.iter().filter_map(move |q| match q {
            PathPiece::Line(v) => Some((t.layer, *v)),
            _ => None,
        })).collect()
    };
    // (mm, by the distance in microns)
    let mut at_pitch: std::collections::BTreeMap<i64, f64> = std::collections::BTreeMap::new();
    for (la, a) in lines("USB_P") {
        let len = (a[2] - a[0]).hypot(a[3] - a[1]);
        let u = ((a[2] - a[0]) / len, (a[3] - a[1]) / len);
        let at = |x: f64, y: f64| ((x - a[0]) * u.0 + (y - a[1]) * u.1, (y - a[1]) * u.0 - (x - a[0]) * u.1);
        for (_, b) in lines("USB_N").into_iter().filter(|b| b.0 == la) {
            let ((s0, e0), (s1, e1)) = (at(b[0], b[1]), at(b[2], b[3]));
            let (lo, hi) = (s0.min(s1).max(0.0), s0.max(s1).min(len));
            if hi - lo > 1e-6 && (e0 - e1).abs() < 1e-3 {
                *at_pitch.entry((e0.abs() * 1000.0).round() as i64).or_default() += hi - lo;
            }
        }
    }
    at_pitch.into_iter().map(|(um, mm)| (mm, um as f64 / 1000.0)).fold((0.0, 0.0), |a, b| if b.0 > a.0 { b } else { a })
}

/// A move that sets a pad down on a pair the board carries side by side lays the pair again as a
/// pair: both its nets come up, and the two tracks go round the pad together. (Each half cut at the
/// pad and joined again as a net alone, the pair was torn there.)
#[test]
fn a_move_that_cuts_a_pair_the_board_carries_side_by_side_lays_it_again_as_a_pair() {
    let (dir, board) = pair_board_with("torn", &[("M1", 10.0, 2.0, "Q")]);
    let (was, pitch) = side_by_side(&scene(&board));
    assert!(was > 7.0, "{} mm at {}", was, pitch);
    let out = dir.join("moved.kicad_pcb").to_str().unwrap().to_string();
    let (code, said) = astar(&["move", &board, "-o", &out, "--part", "M1", "--to", "7,5"]);
    assert_eq!(code, Some(0), "{}", said);
    assert!(said.contains("USB_P and its mate: laid as a pair on F.Cu"), "{}", said);
    assert!(said.contains("Laid again whole: the halves of a pair the cut took track of (USB_N USB_P)"), "{}", said);
    // (round the pad, the two still side by side for most of the way, and on the front alone)
    let after = scene(&out);
    let (mm, as_laid) = side_by_side(&after);
    assert!(mm > was / 2.0 && as_laid == pitch, "{} mm at {}, {} mm at {} before: {}", mm, as_laid, was, pitch, said);
    assert!(after.copper.vias.is_empty(), "{}", said);
    lays_nothing(&dir, &out);
    std::fs::remove_dir_all(&dir).ok();
}

/// A pair laid again by a move that the board leaves no way takes with it the nets with track that
/// stays on the rim of what its two tracks can reach. V and W each have a stated near pair, so
/// their track is fixed in a move: a column down the board with one lane in it, where the pair
/// runs. A pad set down in the lane cuts the pair. Laid again as a pair it has no way through the
/// column as it stands; V and W come up with it, the pair goes between V's two pads or W's, and V
/// and W are joined again. The last line says why each net was laid again whole.
#[test]
fn a_pair_laid_again_takes_the_nets_whose_track_shuts_it_in() {
    let column = [("V1", 7.0, 0.8, "V"), ("V2", 7.0, 4.1, "V"), ("W2", 7.0, 5.9, "W"), ("W1", 7.0, 9.2, "W"), ("M1", 10.0, 2.0, "Q")];
    let stated = ["--near", "V2.1=V1.1", "--near", "W2.1=W1.1"];
    let (dir, board) = pair_board_stated("shut", &column, &stated);
    let before = scene(&board);
    assert!(straight(&before, "V", (7.0, 0.8), (7.0, 4.1)) && straight(&before, "W", (7.0, 5.9), (7.0, 9.2)), "the column stands as two straight tracks");
    let (was, pitch) = side_by_side(&before);
    let out = dir.join("moved.kicad_pcb").to_str().unwrap().to_string();
    let args: Vec<&str> = ["move", &board, "-o", &out, "--part", "M1", "--to", "7,5"].into_iter().chain(stated).collect();
    let (code, said) = astar(&args);
    assert_eq!(code, Some(0), "{}", said);
    let line = said.lines().find(|l| l.contains("what stays on the board leaves the two tracks no way")).unwrap_or_else(|| panic!("{}", said));
    assert_eq!(line, "astar: move: USB_P and its mate, laid again as a pair: what stays on the board leaves the two tracks no way, with track or a via of V, W on the rim of what they can reach: routed again with those nets laid again whole too", "{}", said);
    assert!(said.contains("USB_P and its mate: laid as a pair on F.Cu"), "{}", said);
    assert!(said.contains("Laid again whole: the halves of a pair the cut took track of (USB_N USB_P), those with track or a via on the rim of a pair laid again that the board left no way (V W)"), "{}", said);
    let (mm, as_laid) = side_by_side(&scene(&out));
    assert!(mm > was / 2.0 && as_laid == pitch, "{} mm at {}, {} mm at {} before: {}", mm, as_laid, was, pitch, said);
    lays_nothing(&dir, &out);
    std::fs::remove_dir_all(&dir).ok();
}

/// A pair the move takes up that has no way as a pair is cut at the moved pads and joined as its
/// two nets, as a net is. The column is pads alone here, of nets with no track: nothing can come up
/// to let the pair through, and the move says why it is not laid again as a pair.
#[test]
fn a_pair_with_no_way_as_a_pair_after_a_move_is_cut_and_joined_as_its_nets() {
    let ys = [0.5, 1.4, 2.3, 3.2, 4.1, 5.9, 6.8, 7.7, 8.6, 9.5];
    let names: Vec<(String, String)> = (0..ys.len()).map(|k| (format!("K{}", k + 1), format!("K{}", k + 1))).collect();
    let mut column: Vec<(&str, f64, f64, &str)> = names.iter().zip(ys).map(|((r, n), y)| (r.as_str(), 7.0, y, n.as_str())).collect();
    column.push(("M1", 10.0, 2.0, "Q"));
    let (dir, board) = pair_board_with("apart", &column);
    let out = dir.join("moved.kicad_pcb").to_str().unwrap().to_string();
    let (code, said) = astar(&["move", &board, "-o", &out, "--part", "M1", "--to", "7,5"]);
    assert_eq!(code, Some(0), "{}", said);
    assert!(said.contains("astar: move: USB_P and its mate are not laid again as a pair (the two tracks side by side find no way on F.Cu from its pads to its pads): routed again with the pair cut at the moved pads and joined as its two nets"), "{}", said);
    assert!(said.contains("USB_P and its mate: the board carries track of it already"), "{}", said);
    assert!(!said.to_lowercase().contains("laid again whole"), "{}", said);
    lays_nothing(&dir, &out);
    std::fs::remove_dir_all(&dir).ok();
}

/// What came up for a pair that then has no way as a pair stands again, and the move says which.
/// The column of V and W as above, and behind it a second column of pads alone, of nets with no
/// track, its lane level with the first's: with V and W up the pair has a way through the first
/// column and none on to the lane of the second, between the two. It is cut at the moved pads and
/// joined as its nets, and V and W stand as they lay.
#[test]
fn what_came_up_for_a_pair_that_is_then_set_apart_stands_again() {
    let ys = [0.5, 1.4, 2.3, 3.2, 4.1, 5.9, 6.8, 7.7, 8.6, 9.5];
    let names: Vec<(String, String)> = (0..ys.len()).map(|k| (format!("K{}", k + 1), format!("K{}", k + 1))).collect();
    let mut column: Vec<(&str, f64, f64, &str)> = vec![("V1", 5.0, 0.8, "V"), ("V2", 5.0, 4.1, "V"), ("W2", 5.0, 5.9, "W"), ("W1", 5.0, 9.2, "W")];
    column.extend(names.iter().zip(ys).map(|((r, n), y)| (r.as_str(), 6.2, y, n.as_str())));
    column.push(("M1", 10.0, 2.0, "Q"));
    let stated = ["--near", "V2.1=V1.1", "--near", "W2.1=W1.1"];
    let (dir, board) = pair_board_stated("back", &column, &stated);
    let stands = |sc: &Scene| straight(sc, "V", (5.0, 0.8), (5.0, 4.1)) && straight(sc, "W", (5.0, 5.9), (5.0, 9.2));
    assert!(stands(&scene(&board)), "the column stands as two straight tracks");
    let out = dir.join("moved.kicad_pcb").to_str().unwrap().to_string();
    let args: Vec<&str> = ["move", &board, "-o", &out, "--part", "M1", "--to", "5,5"].into_iter().chain(stated).collect();
    let (code, said) = astar(&args);
    assert_eq!(code, Some(0), "{}", said);
    assert!(said.contains("with track or a via of V, W on the rim of what they can reach: routed again with those nets laid again whole too"), "{}", said);
    assert!(said.contains("astar: move: USB_P and its mate are not laid again as a pair (the two tracks side by side find no way on F.Cu from its pads to its pads): routed again with the pair cut at the moved pads and joined as its two nets; V, W, that came up for it, stand again"), "{}", said);
    assert!(!said.to_lowercase().contains("laid again whole:"), "{}", said);
    assert!(stands(&scene(&out)), "V and W stand as they lay: {}", said);
    lays_nothing(&dir, &out);
    std::fs::remove_dir_all(&dir).ok();
}

/// A pair that is routed first anyway, here named to be laid again with the move that cuts it, and
/// has no way as a pair is two nets as the route leaves them: it is not set apart, there being
/// nothing to route again without it, and its own line says why it is no pair.
#[test]
fn a_pair_routed_first_anyway_that_has_no_way_is_not_set_apart() {
    let ys = [0.5, 1.4, 2.3, 3.2, 4.1, 5.9, 6.8, 7.7, 8.6, 9.5];
    let names: Vec<(String, String)> = (0..ys.len()).map(|k| (format!("K{}", k + 1), format!("K{}", k + 1))).collect();
    let mut column: Vec<(&str, f64, f64, &str)> = names.iter().zip(ys).map(|((r, n), y)| (r.as_str(), 7.0, y, n.as_str())).collect();
    column.push(("M1", 10.0, 2.0, "Q"));
    let (dir, board) = pair_board_with("anyway", &column);
    let out = dir.join("moved.kicad_pcb").to_str().unwrap().to_string();
    let (code, said) = astar(&["move", &board, "-o", &out, "--part", "M1", "--to", "7,5", "--again", "USB_P"]);
    assert_eq!(code, Some(0), "{}", said);
    assert!(!said.contains("are not laid again as a pair"), "{}", said);
    assert!(said.contains("USB_P and its mate: routed as two nets, not as a pair: the two tracks side by side find no way on F.Cu from its pads to its pads"), "{}", said);
    lays_nothing(&dir, &out);
    std::fs::remove_dir_all(&dir).ok();
}

/// A part of one pad, 0.6 mm square, on the front at its place, on its net (`n`: where its ids begin).
fn one_pad(r: &str, x: f64, y: f64, net: &str, n: usize) -> String {
    let id = |n: usize| format!("00000000-0000-4000-8000-{:012}", n);
    format!(
        "\t(footprint \"t:pad\"\n\t\t(layer \"F.Cu\")\n\t\t(uuid \"{}\")\n\t\t(at {} {})\n\t\t(property \"Reference\" \"{}\"\n\t\t\t(at 0 -1 0)\n\t\t\t(layer \"F.SilkS\")\n\t\t\t(uuid \"{}\")\n\t\t)\n\t\t(pad \"1\" smd rect\n\t\t\t(at 0 0)\n\t\t\t(size 0.6 0.6)\n\t\t\t(layers \"F.Cu\")\n\t\t\t(net \"{}\")\n\t\t\t(uuid \"{}\")\n\t\t)\n\t)\n",
        id(n),
        x,
        y,
        r,
        id(n + 1),
        net,
        id(n + 2)
    )
}

/// A board of one-pad parts, drawn bare for a test: 20 x 12 mm, two layers, each part a 0.6 mm square
/// pad on the front at its place, on its net.
fn pads_board(dir: &Path, parts: &[(&str, f64, f64, &str)]) -> String {
    let id = |n: usize| format!("00000000-0000-4000-8000-{:012}", n);
    let mut text = String::from("(kicad_pcb\n\t(version 20260206)\n\t(generator \"pcbnew\")\n\t(generator_version \"10.0\")\n\t(general\n\t\t(thickness 1.6)\n\t\t(legacy_teardrops no)\n\t)\n\t(paper \"A4\")\n\t(layers\n\t\t(0 \"F.Cu\" signal)\n\t\t(2 \"B.Cu\" signal)\n\t\t(25 \"Edge.Cuts\" user)\n\t)\n");
    for (k, (r, x, y, net)) in parts.iter().enumerate() {
        text += &one_pad(r, *x, *y, net, 10 * (k + 1));
    }
    let c = [(0.0, 0.0), (20.0, 0.0), (20.0, 12.0), (0.0, 12.0)];
    for k in 0..4 {
        text += &format!("\t(gr_line\n\t\t(start {} {})\n\t\t(end {} {})\n\t\t(stroke\n\t\t\t(width 0.1)\n\t\t\t(type default)\n\t\t)\n\t\t(layer \"Edge.Cuts\")\n\t\t(uuid \"{}\")\n\t)\n", c[k].0, c[k].1, c[(k + 1) % 4].0, c[(k + 1) % 4].1, id(900 + k));
    }
    text += ")\n";
    let bare = dir.join("bare.kicad_pcb");
    std::fs::write(&bare, text).unwrap();
    bare.to_str().unwrap().to_string()
}

/// The board of the two tests below, routed: P1 and P2, a stated pair of net V, 1.5 mm apart at y 3
/// with V's third pad off to the right, and net X as one straight track down x 7.25 from y 4.5 to
/// y 10. Moved 4 mm down, the pair stands either side of X's track, 0.35 mm clear of it.
fn astride(name: &str) -> (PathBuf, String) {
    let dir = std::env::temp_dir().join(format!("astar-scoot-{}-{}", name, std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let bare = pads_board(&dir, &[("P1", 6.5, 3.0, "V"), ("P2", 8.0, 3.0, "V"), ("T1", 16.0, 3.0, "V"), ("X1", 7.25, 4.5, "X"), ("X2", 7.25, 10.0, "X")]);
    let board = dir.join("routed.kicad_pcb").to_str().unwrap().to_string();
    let (code, said) = astar(&["route", &bare, "-o", &board, "--near", "P2.1=P1.1"]);
    assert_eq!(code, Some(0), "{}", said);
    (dir, board)
}

/// Is there one straight piece of the net's track from the one place to the other?
fn straight(sc: &Scene, net: &str, a: (f64, f64), b: (f64, f64)) -> bool {
    let k = sc.nets.iter().position(|n| n.name == net).unwrap() as u16;
    let at = |p: (f64, f64), q: (f64, f64)| (p.0 - q.0).hypot(p.1 - q.1) < 1e-6;
    sc.copper.tracks.iter().filter(|t| t.net == k).flat_map(|t| t.path.iter()).any(|p| matches!(p, PathPiece::Line(v) if (at((v[0], v[1]), a) && at((v[2], v[3]), b)) || (at((v[0], v[1]), b) && at((v[2], v[3]), a))))
}

/// A move lays the stated pairs' tracks before it joins any net it cut. The cut takes X's track
/// between the pair's new places; X is the shorter net and is joined before V. Joined before the
/// pair's track is laid it runs straight on between the two pads, and the pair is left the way round.
#[test]
fn a_move_lays_its_stated_pairs_before_it_joins_a_net_it_cut() {
    let (dir, board) = astride("pairs-first");
    let out = dir.join("moved.kicad_pcb").to_str().unwrap().to_string();
    let (code, said) = astar(&["move", &board, "-o", &out, "--part", "P1,P2", "--by", "0,4", "--reach", "1", "--near", "P2.1=P1.1"]);
    assert_eq!(code, Some(0), "{}", said);
    let sc = scene(&out);
    assert!(straight(&sc, "V", pad(&sc, "P1.1"), pad(&sc, "P2.1")), "no straight track of V between P1.1 and P2.1\n{}", said);
    assert!(!said.contains("the stated pair"), "{}", said);
    let (code, said) = astar(&["route", &out, "-o", dir.join("whole.kicad_pcb").to_str().unwrap(), "--near", "P2.1=P1.1"]);
    assert_eq!(code, Some(0), "{}", said);
    assert!(said.contains("2 of 2 nets joined, 0.0 mm, 0 vias"), "{}", said);
    std::fs::remove_dir_all(&dir).ok();
}

/// A stated pair of a moved pad left with another net's copper between its two pads, where it came
/// with none, is said. (Without `--reach` X's track is clear of both pads and stands: the pair's
/// track goes round its end.)
#[test]
fn a_move_says_a_stated_pair_left_with_another_net_between_its_pads() {
    let (dir, board) = astride("pair-said");
    let out = dir.join("moved.kicad_pcb").to_str().unwrap().to_string();
    let (code, said) = astar(&["move", &board, "-o", &out, "--part", "P1,P2", "--by", "0,4", "--near", "P2.1=P1.1"]);
    assert_eq!(code, Some(0), "{}", said);
    assert!(said.contains("astar: move: the stated pair P2.1=P1.1 (V): X's track between its two pads, near 7.25,7.00@F.Cu, none before the move"), "{}", said);
    let sc = scene(&out);
    assert!(!straight(&sc, "V", pad(&sc, "P1.1"), pad(&sc, "P2.1")));
    // (and a second move that leaves it as it is says nothing of it)
    let again = dir.join("again.kicad_pcb").to_str().unwrap().to_string();
    let (code, said) = astar(&["move", &out, "-o", &again, "--part", "T1", "--by", "0,0.5", "--near", "P2.1=P1.1"]);
    assert_eq!(code, Some(0), "{}", said);
    assert!(!said.contains("the stated pair"), "{}", said);
    std::fs::remove_dir_all(&dir).ok();
}

/// A board drawn as a move's lifts left it (`cut`) and the same with what the route laid (`laid`),
/// trimmed as a move trims it: what was taken, and the straight pieces left on the front and the vias.
fn trimmed_after(name: &str, cut: &[String], laid: &[String]) -> ((usize, usize, usize), Vec<[f64; 4]>, usize) {
    let nets = ["N".to_string()];
    let (cdir, cboard) = drawn(&format!("{}-cut", name), cut);
    let rd_cut = astar::io::read(&cboard).unwrap();
    let came = astar::io::scoot::came(&rd_cut, &rd_cut.to_scene().unwrap(), &nets);
    let all: Vec<String> = cut.iter().chain(laid).cloned().collect();
    let (dir, board) = drawn(name, &all);
    let rd = astar::io::read(&board).unwrap();
    let t = astar::io::scoot::trim_moved(&rd, &rd.to_scene().unwrap(), &nets, &[], &came).unwrap();
    let out = dir.join("trimmed.kicad_pcb");
    std::fs::write(&out, &t.text).unwrap();
    let after = scene(out.to_str().unwrap());
    std::fs::remove_dir_all(&cdir).ok();
    std::fs::remove_dir_all(&dir).ok();
    ((t.tracks, t.vias, t.split), lines_on(&after, 0), after.copper.vias.len())
}

/// After a move, track the route laid on track of its own net is not written. R1's old track stands
/// as the cut left it, its end at 7,5 on nothing. R2's new track laid back along it for a millimetre
/// loses that millimetre and ends on the old track's end; the old piece written a second time is
/// written once. Track on track that stood through the lifts is the board's own, and stays.
#[test]
fn the_trim_after_a_move_takes_track_laid_on_track_of_its_own_net() {
    let old = seg((2.0, 5.0), (7.0, 5.0), "F.Cu");
    let joined = vec![[2.0, 5.0, 7.0, 5.0], [7.0, 5.0, 12.0, 5.0]];
    let (n, lines, _) = trimmed_after("on-along", &[old.clone()], &[seg((12.0, 5.0), (6.0, 5.0), "F.Cu")]);
    assert_eq!((n, &lines), ((1, 0, 0), &joined));
    let (n, lines, _) = trimmed_after("on-twice", &[old.clone()], &[old.clone(), seg((7.0, 5.0), (12.0, 5.0), "F.Cu")]);
    assert_eq!((n, &lines), ((1, 0, 0), &joined));
    let (n, lines, _) = trimmed_after("on-came", &[old.clone(), old.clone()], &[seg((7.0, 5.0), (12.0, 5.0), "F.Cu")]);
    assert_eq!((n, lines.len()), ((0, 0, 0), 3));
}

/// After a move, an end the lifts left on nothing is held by what it is joined to and by nothing that
/// only comes within its reach. A stub the cut left on R1's pad, with the new track laid 0.07 mm
/// beside it, joins nothing the pad does not, and goes. A track that ends on the cut end, or with its
/// own end in the cut end's copper, joins it, and the old track keeps its end. A cut end in the copper
/// of a via laid since is joined where the track is nearest the via's middle: the 0.1 mm that goes on
/// past it goes, and a track that stops short of the middle keeps its end.
#[test]
fn the_trim_after_a_move_holds_a_cut_end_by_what_joins_it_alone() {
    let round = |x: f64| vec![seg((x, 5.0), (x, 6.5), "F.Cu"), seg((x, 6.5), (12.0, 6.5), "F.Cu"), seg((12.0, 6.5), (12.0, 5.0), "F.Cu")];
    let (n, lines, _) = trimmed_after("end-beside", &[seg((2.0, 5.0), (2.0, 6.0), "F.Cu")], &round(2.07));
    assert_eq!((n, lines), ((1, 0, 0), vec![[2.07, 5.0, 2.07, 6.5], [2.07, 6.5, 12.0, 6.5], [12.0, 5.0, 12.0, 6.5]]));
    let old = seg((2.0, 5.0), (7.0, 5.0), "F.Cu");
    for x in [7.0, 7.066] {
        let (n, lines, _) = trimmed_after("end-joined", &[old.clone()], &round(x));
        assert_eq!((n, lines.len()), ((0, 0, 0), 4), "a join that ends {} mm from the cut end", x - 7.0);
    }
    let down = |x: f64| [via_at(x, 5.0), seg((x, 5.0), (11.0, 5.0), "B.Cu"), via_at(11.0, 5.0), seg((11.0, 5.0), (12.0, 5.0), "F.Cu")];
    let (n, lines, vias) = trimmed_after("end-via", &[old], &down(6.9));
    assert_eq!((n, lines, vias), ((1, 0, 0), vec![[2.0, 5.0, 6.9, 5.0], [11.0, 5.0, 12.0, 5.0]], 2));
    // (and one that stops 0.015 mm short of the via's middle is joined where it ends)
    let (n, lines, vias) = trimmed_after("end-short", &[seg((2.0, 5.0), (6.985, 5.0), "F.Cu")], &down(7.0));
    assert_eq!((n, lines, vias), ((0, 0, 0), vec![[2.0, 5.0, 6.985, 5.0], [11.0, 5.0, 12.0, 5.0]], 2));
}

/// What a pad or a via holds of a track that stands in its copper is the end that is in that copper.
/// A stub from R1's middle to 0.05 mm past the pad's edge has its far end within its own reach of the
/// pad and on nothing: it goes. A piece that lies in the pad whole, with nothing else on it, goes; one
/// that a track goes on from stays. And a via with copper on one layer goes where its tracks stay
/// joined without it (each ends at its middle, or goes on end to end from one that does), and stays
/// where one of them is joined through it alone.
#[test]
fn the_trim_takes_what_a_pad_or_a_via_does_not_hold() {
    let nets = ["N".to_string()];
    let trimmed = |name: &str, copper: &[String]| {
        let (dir, board) = drawn(name, copper);
        let rd = astar::io::read(&board).unwrap();
        let t = astar::io::scoot::trim_tails(&rd, &rd.to_scene().unwrap(), &nets, &[]).unwrap();
        let out = dir.join("trimmed.kicad_pcb");
        std::fs::write(&out, &t.text).unwrap();
        let after = scene(out.to_str().unwrap());
        std::fs::remove_dir_all(&dir).ok();
        ((t.tracks, t.vias, t.split), lines_on(&after, 0), after.copper.vias.len())
    };
    let way = [seg((2.0, 5.0), (2.0, 7.0), "F.Cu"), seg((2.0, 7.0), (12.0, 7.0), "F.Cu"), seg((12.0, 7.0), (12.0, 5.0), "F.Cu")];
    let whole = vec![[2.0, 5.0, 2.0, 7.0], [2.0, 7.0, 12.0, 7.0], [12.0, 5.0, 12.0, 7.0]];
    let with = |more: String| way.iter().cloned().chain([more]).collect::<Vec<String>>();
    let (n, lines, _) = trimmed("held-past", &with(seg((2.0, 5.0), (2.45, 5.0), "F.Cu")));
    assert_eq!((n, &lines), ((1, 0, 0), &whole));
    let (n, lines, _) = trimmed("held-in", &with(seg((2.1, 4.8), (2.3, 4.8), "F.Cu")));
    assert_eq!((n, &lines), ((1, 0, 0), &whole));
    let on = [seg((2.0, 5.0), (2.3, 5.0), "F.Cu"), seg((2.3, 5.0), (2.3, 7.0), "F.Cu"), seg((2.3, 7.0), (12.0, 7.0), "F.Cu"), seg((12.0, 7.0), (12.0, 5.0), "F.Cu")];
    let (n, lines, _) = trimmed("held-on", &on);
    assert_eq!((n, lines.len()), ((0, 0, 0), 4));
    let (n, lines, vias) = trimmed("via-chain", &[seg((2.0, 5.0), (7.0, 5.0), "F.Cu"), via_at(7.0, 5.0), seg((7.0, 5.0), (7.2, 5.0), "F.Cu"), seg((7.2, 5.0), (12.0, 5.0), "F.Cu")]);
    assert_eq!((n, lines.len(), vias), ((0, 1, 0), 3, 0));
    let (n, lines, vias) = trimmed("via-joins", &[seg((2.0, 5.0), (7.0, 5.0), "F.Cu"), via_at(7.0, 5.0), seg((7.25, 5.0), (12.0, 5.0), "F.Cu")]);
    assert_eq!((n, lines.len(), vias), ((0, 0, 0), 2, 1));
}

/// Track on track that the board came with is the board's own after a move that cut it. R1's track
/// is drawn twice, one on the other; R1 moves 0.3 mm, both are cut at the pad, and what is left of the
/// two lies within the stretch the board came with: the move does not call it track laid on track.
#[test]
fn a_move_does_not_call_the_boards_own_doubled_track_laid() {
    let copper = [seg((2.0, 5.0), (2.0, 7.0), "F.Cu"), seg((2.0, 5.0), (2.0, 7.0), "F.Cu"), seg((2.0, 7.0), (12.0, 7.0), "F.Cu"), seg((12.0, 7.0), (12.0, 5.0), "F.Cu")];
    let (dir, board) = drawn("own-twice", &copper);
    let out = dir.join("moved.kicad_pcb").to_str().unwrap().to_string();
    let (code, said) = astar(&["move", &board, "-o", &out, "--part", "R1", "--by", "0.3,0"]);
    assert_eq!(code, Some(0), "{}", said);
    assert!(!said.contains("laid on track"), "{}", said);
    let lines = lines_on(&scene(&out), 0);
    assert_eq!(lines.iter().filter(|v| v[0] == 2.0 && v[2] == 2.0 && v[3] == 7.0).count(), 2, "{:?}\n{}", lines, said);
    std::fs::remove_dir_all(&dir).ok();
}

/// A footprint may have several pads of one name, and each moved pad is the pad of its place, not
/// the first of that name. U1 has a pin 2, 0.4 mm square, and a tab numbered 2 as well, 3 mm by
/// 1 mm. Moved 3.5 mm down, the tab's end stands on X's straight track, 1.2 mm from the tab's
/// middle: X is cut by the tab's own reach and goes round its end. (By the pin's reach X's track
/// stayed under the tab.)
#[test]
fn a_moved_pad_is_the_pad_of_its_place_and_not_the_first_of_its_name() {
    let dir = std::env::temp_dir().join(format!("astar-scoot-same-name-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let bare = pads_board(&dir, &[("T1", 16.0, 2.0, "V"), ("X1", 8.2, 10.0, "X"), ("X2", 8.2, 5.0, "X")]);
    let id = |n: usize| format!("00000000-0000-4000-8000-{:012}", n);
    let pin = |at: &str, size: &str, n: usize| format!("\t\t(pad \"2\" smd rect\n\t\t\t(at {})\n\t\t\t(size {})\n\t\t\t(layers \"F.Cu\")\n\t\t\t(net \"V\")\n\t\t\t(uuid \"{}\")\n\t\t)\n", at, size, id(n));
    let u1 = format!(
        "\t(footprint \"t:tab\"\n\t\t(layer \"F.Cu\")\n\t\t(uuid \"{}\")\n\t\t(at 7 2)\n\t\t(property \"Reference\" \"U1\"\n\t\t\t(at 0 -1 0)\n\t\t\t(layer \"F.SilkS\")\n\t\t\t(uuid \"{}\")\n\t\t)\n{}{}\t)\n",
        id(500),
        id(501),
        pin("0 0", "0.4 0.4", 502),
        pin("0 1.5", "3 1", 503)
    );
    let text = std::fs::read_to_string(&bare).unwrap();
    assert!(text.contains("\t(gr_line"));
    std::fs::write(&bare, text.replacen("\t(gr_line", &format!("{}\t(gr_line", u1), 1)).unwrap();
    let board = dir.join("routed.kicad_pcb").to_str().unwrap().to_string();
    let (code, said) = astar(&["route", &bare, "-o", &board]);
    assert_eq!(code, Some(0), "{}", said);
    assert!(straight(&scene(&board), "X", (8.2, 5.0), (8.2, 10.0)), "X is one straight track as the board comes");
    let out = dir.join("moved.kicad_pcb").to_str().unwrap().to_string();
    let (code, said) = astar(&["move", &board, "-o", &out, "--part", "U1", "--by", "0,3.5"]);
    assert_eq!(code, Some(0), "{}", said);
    assert!(!said.contains("stands too near"), "{}", said);
    // the tab stands at 7,7, from 5.5 to 8.5 and from 6.5 to 7.5: X's track keeps off it
    let after = scene(&out);
    let x = after.nets.iter().position(|n| n.name == "X").unwrap() as u16;
    let tab = after.pads.iter().find(|p| p.ref_ == "U1" && (p.y - 7.0).abs() < 1e-6).unwrap();
    for t in after.copper.tracks.iter().filter(|t| t.net == x) {
        for piece in &t.path {
            if let PathPiece::Line(v) = piece {
                assert!(tab.shape.dist_seg((v[0], v[1]), (v[2], v[3])) > t.width / 2.0 + 0.1, "X at {:?} is on the tab\n{}", v, said);
            }
        }
    }
    let (code, said) = astar(&["route", &out, "-o", dir.join("whole.kicad_pcb").to_str().unwrap()]);
    assert_eq!(code, Some(0), "{}", said);
    assert!(said.contains("2 of 2 nets joined, 0.0 mm, 0 vias"), "{}", said);
    std::fs::remove_dir_all(&dir).ok();
}

/// A footprint's own rule area goes with it. K1 at 5,5 carries a keep-out for tracks and vias, 2 mm
/// by 1 mm, below it: KiCad writes its points in board coordinates. Moved, the area is where the part
/// is; turned a quarter, it is turned about the part with it.
#[test]
fn a_parts_own_rule_area_moves_and_turns_with_it() {
    let dir = std::env::temp_dir().join(format!("astar-scoot-area-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let bare = pads_board(&dir, &[("K1", 5.0, 5.0, "V"), ("T1", 15.0, 5.0, "V")]);
    let zone = "\t\t(zone\n\t\t\t(net 0)\n\t\t\t(net_name \"\")\n\t\t\t(layers \"F.Cu\" \"B.Cu\")\n\t\t\t(uuid \"00000000-0000-4000-8000-000000000700\")\n\t\t\t(name \"K\")\n\t\t\t(hatch edge 0.5)\n\t\t\t(connect_pads\n\t\t\t\t(clearance 0)\n\t\t\t)\n\t\t\t(min_thickness 0.25)\n\t\t\t(keepout\n\t\t\t\t(tracks not_allowed)\n\t\t\t\t(vias not_allowed)\n\t\t\t\t(pads allowed)\n\t\t\t\t(copperpour allowed)\n\t\t\t\t(footprints allowed)\n\t\t\t)\n\t\t\t(fill\n\t\t\t\t(thermal_gap 0.5)\n\t\t\t\t(thermal_bridge_width 0.5)\n\t\t\t)\n\t\t\t(polygon\n\t\t\t\t(pts\n\t\t\t\t\t(xy 4 6) (xy 6 6) (xy 6 7) (xy 4 7)\n\t\t\t\t)\n\t\t\t)\n\t\t)\n";
    let text = std::fs::read_to_string(&bare).unwrap();
    // (into K1, the first footprint: before the line that closes it)
    let k1 = text.find("\t(footprint").unwrap();
    let at = k1 + text[k1..].find("\t)\n\t(footprint").unwrap();
    std::fs::write(&bare, format!("{}{}{}", &text[..at], zone, &text[at..])).unwrap();
    let board = dir.join("routed.kicad_pcb").to_str().unwrap().to_string();
    let (code, said) = astar(&["route", &bare, "-o", &board]);
    assert_eq!(code, Some(0), "{}", said);
    let area = |b: &str| -> (f64, f64, f64, f64) {
        let sc = scene(b);
        let k: Vec<_> = sc.keepouts.iter().filter(|k| !k.name.starts_with("tap ")).collect();
        assert_eq!(k.len(), 1, "{:?}", k.iter().map(|k| &k.name).collect::<Vec<_>>());
        let (xs, ys): (Vec<f64>, Vec<f64>) = k[0].poly.iter().copied().unzip();
        let r = |v: f64| (v * 1e6).round() / 1e6;
        (r(xs.iter().cloned().fold(f64::MAX, f64::min)), r(ys.iter().cloned().fold(f64::MAX, f64::min)), r(xs.iter().cloned().fold(f64::MIN, f64::max)), r(ys.iter().cloned().fold(f64::MIN, f64::max)))
    };
    assert_eq!(area(&board), (4.0, 6.0, 6.0, 7.0));
    let out = dir.join("moved.kicad_pcb").to_str().unwrap().to_string();
    let (code, said) = astar(&["move", &board, "-o", &out, "--part", "K1", "--by", "3,1"]);
    assert_eq!(code, Some(0), "{}", said);
    assert_eq!(pad(&scene(&out), "K1.1"), (8.0, 6.0));
    assert_eq!(area(&out), (7.0, 7.0, 9.0, 8.0));
    // a quarter turn about the part: the area that was below it is beside it, 1 mm by 2 mm
    let turned = dir.join("turned.kicad_pcb").to_str().unwrap().to_string();
    let (code, said) = astar(&["move", &board, "-o", &turned, "--part", "K1", "--turn", "90"]);
    assert_eq!(code, Some(0), "{}", said);
    assert_eq!(pad(&scene(&turned), "K1.1"), (5.0, 5.0));
    assert_eq!(area(&turned), (6.0, 4.0, 7.0, 6.0));
    // and a slide by `astar free --move` takes it too
    let slid = dir.join("slid.kicad_pcb").to_str().unwrap().to_string();
    let (code, said) = astar(&["free", &board, "-o", &slid, "--move", "K1", "--by", "0,-2"]);
    assert_eq!(code, Some(0), "{}", said);
    assert_eq!(area(&slid), (4.0, 4.0, 6.0, 5.0));
    // and a nudge by `astar scoot --part`, its track drawn along with it
    let nudged = dir.join("nudged.kicad_pcb").to_str().unwrap().to_string();
    let (code, said) = astar(&["scoot", &board, "-o", &nudged, "--part", "K1", "--by", "0,-0.5"]);
    assert_eq!(code, Some(0), "{}", said);
    assert_eq!(pad(&scene(&nudged), "K1.1"), (5.0, 4.5));
    assert_eq!(area(&nudged), (4.0, 5.5, 6.0, 6.5));
    std::fs::remove_dir_all(&dir).ok();
}

/// A board in the house format with the rule area of the test above: where a footprint is placed by
/// `transform`, KiCad writes the points of a rule area it carries in the footprint's own coordinates.
/// K1 stands at 5,5 unturned, so its area, 4,6 to 6,7 on the board, is -1,1 to 1,2 from it.
fn house_area(text: &str) -> String {
    let (board, own) = ("(xy 4 6) (xy 6 6) (xy 6 7) (xy 4 7)", "(xy -1 1) (xy 1 1) (xy 1 2) (xy -1 2)");
    assert_eq!(text.matches(board).count(), 1);
    house_form(text).replace(board, own)
}

/// A rule area a footprint placed by `transform` carries goes with it and is not written again: its
/// points are in the footprint's own coordinates, so the footprint's place and angle carry them. The
/// board of the test above in the house format: the reader sees the one area, and after each move
/// the area that the same move leaves on the board placed by `(at ...)`.
#[test]
fn a_rule_area_of_a_part_placed_by_transform_goes_with_it_and_is_not_written_again() {
    let dir = std::env::temp_dir().join(format!("astar-scoot-house-area-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let bare = pads_board(&dir, &[("K1", 5.0, 5.0, "V"), ("T1", 15.0, 5.0, "V")]);
    let zone = "\t\t(zone\n\t\t\t(net 0)\n\t\t\t(net_name \"\")\n\t\t\t(layers \"F.Cu\" \"B.Cu\")\n\t\t\t(uuid \"00000000-0000-4000-8000-000000000700\")\n\t\t\t(name \"K\")\n\t\t\t(hatch edge 0.5)\n\t\t\t(connect_pads\n\t\t\t\t(clearance 0)\n\t\t\t)\n\t\t\t(min_thickness 0.25)\n\t\t\t(keepout\n\t\t\t\t(tracks not_allowed)\n\t\t\t\t(vias not_allowed)\n\t\t\t\t(pads allowed)\n\t\t\t\t(copperpour allowed)\n\t\t\t\t(footprints allowed)\n\t\t\t)\n\t\t\t(fill\n\t\t\t\t(thermal_gap 0.5)\n\t\t\t\t(thermal_bridge_width 0.5)\n\t\t\t)\n\t\t\t(polygon\n\t\t\t\t(pts\n\t\t\t\t\t(xy 4 6) (xy 6 6) (xy 6 7) (xy 4 7)\n\t\t\t\t)\n\t\t\t)\n\t\t)\n";
    let text = std::fs::read_to_string(&bare).unwrap();
    let k1 = text.find("\t(footprint").unwrap();
    let at = k1 + text[k1..].find("\t)\n\t(footprint").unwrap();
    std::fs::write(&bare, format!("{}{}{}", &text[..at], zone, &text[at..])).unwrap();
    let plain = dir.join("routed.kicad_pcb").to_str().unwrap().to_string();
    let (code, said) = astar(&["route", &bare, "-o", &plain]);
    assert_eq!(code, Some(0), "{}", said);
    let board = dir.join("house.kicad_pcb").to_str().unwrap().to_string();
    std::fs::write(&board, house_area(&std::fs::read_to_string(&plain).unwrap())).unwrap();
    let area = |b: &str| -> (f64, f64, f64, f64) {
        let sc = scene(b);
        let k: Vec<_> = sc.keepouts.iter().filter(|k| !k.name.starts_with("tap ")).collect();
        assert_eq!(k.len(), 1, "{:?}", k.iter().map(|k| &k.name).collect::<Vec<_>>());
        let (xs, ys): (Vec<f64>, Vec<f64>) = k[0].poly.iter().copied().unzip();
        let r = |v: f64| (v * 1e6).round() / 1e6;
        (r(xs.iter().cloned().fold(f64::MAX, f64::min)), r(ys.iter().cloned().fold(f64::MAX, f64::min)), r(xs.iter().cloned().fold(f64::MIN, f64::max)), r(ys.iter().cloned().fold(f64::MIN, f64::max)))
    };
    // the one area to the reader, in either form
    assert_eq!(area(&plain), (4.0, 6.0, 6.0, 7.0));
    assert_eq!(area(&board), (4.0, 6.0, 6.0, 7.0));
    // each call on both boards: the pad and the area the same, and the house board's points as they came
    let own = "(xy -1 1) (xy 1 1) (xy 1 2) (xy -1 2)";
    let calls: [(&str, &[&str], (f64, f64), (f64, f64, f64, f64)); 5] = [
        ("moved", &["move", "--part", "K1", "--by", "3,1"], (8.0, 6.0), (7.0, 7.0, 9.0, 8.0)),
        ("turned", &["move", "--part", "K1", "--turn", "90"], (5.0, 5.0), (6.0, 4.0, 7.0, 6.0)),
        ("both", &["move", "--part", "K1", "--by", "3,1", "--turn", "90"], (8.0, 6.0), (9.0, 5.0, 10.0, 7.0)),
        ("slid", &["free", "--move", "K1", "--by", "0,-2"], (5.0, 3.0), (4.0, 4.0, 6.0, 5.0)),
        ("nudged", &["scoot", "--part", "K1", "--by", "0,-0.5"], (5.0, 4.5), (4.0, 5.5, 6.0, 6.5)),
    ];
    for (name, call, k1_at, want) in calls {
        for (form, from) in [("at", &plain), ("house", &board)] {
            let out = dir.join(format!("{}-{}.kicad_pcb", name, form)).to_str().unwrap().to_string();
            let mut args = vec![call[0], from.as_str(), "-o", out.as_str()];
            args.extend_from_slice(&call[1..]);
            let (code, said) = astar(&args);
            assert_eq!(code, Some(0), "{} on the board placed by {}: {}", name, form, said);
            assert_eq!(pad(&scene(&out), "K1.1"), k1_at, "{} on the board placed by {}", name, form);
            assert_eq!(area(&out), want, "{} on the board placed by {}", name, form);
            if form == "house" {
                let t = std::fs::read_to_string(&out).unwrap();
                assert!(t.matches(own).count() == 1 && placed_by_at(&t).0 == 0, "{}: the area's points or the form changed", name);
            }
        }
    }
    std::fs::remove_dir_all(&dir).ok();
}

/// KiCad writes a rotate list in every `transform`. A file that has none (not KiCad's) is read as a
/// part at 0 degrees: slid, the part gains no list; turned, it gains the list after its place, set
/// off from it as the place is from what stands before it, so a transform on several lines gets a
/// line and one on one line a space.
#[test]
fn a_turned_part_whose_transform_had_no_angle_gains_it_after_its_place() {
    use astar::io::scoot::{move_parts, Shift};
    let dir = std::env::temp_dir().join(format!("astar-scoot-house-bare-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let bare = pads_board(&dir, &[("K1", 5.0, 5.0, "V"), ("T1", 15.0, 5.0, "V")]);
    let house = house_form(&std::fs::read_to_string(&bare).unwrap());
    let k1 = "\t\t(transform\n\t\t\t(translate 5 5)\n\t\t\t(rotate 0)\n\t\t\t(scale 1 1)\n\t\t)\n";
    assert_eq!(house.matches(k1).count(), 1);
    let refs: Vec<String> = vec!["K1".into()];
    let slide = Shift::By { by: (1.0, 0.0), turn: 0.0, about: None };
    let turn = Shift::By { by: (0.0, 0.0), turn: 90.0, about: None };
    let lines = ("\t\t(transform\n\t\t\t(translate 5 5)\n\t\t\t(scale 1 1)\n\t\t)\n", "\t\t(transform\n\t\t\t(translate 6 5)\n\t\t\t(scale 1 1)\n\t\t)\n", "\t\t(transform\n\t\t\t(translate 5 5)\n\t\t\t(rotate 90)\n\t\t\t(scale 1 1)\n\t\t)\n");
    let line = ("\t\t(transform (translate 5 5) (scale 1 1))\n", "\t\t(transform (translate 6 5) (scale 1 1))\n", "\t\t(transform (translate 5 5) (rotate 90) (scale 1 1))\n");
    for (k, (came, slid, turned)) in [lines, line].iter().copied().enumerate() {
        let board = dir.join(format!("bare-{}.kicad_pcb", k)).to_str().unwrap().to_string();
        std::fs::write(&board, house.replace(k1, came)).unwrap();
        let rd = astar::io::read(&board).unwrap();
        let sc = rd.to_scene().unwrap();
        assert_eq!(pad(&sc, "K1.1"), (5.0, 5.0));
        let s = move_parts(&rd, &sc, &refs, &slide).unwrap();
        assert!(s.text.matches(slid).count() == 1 && s.text.matches("(rotate ").count() == 1, "form {}: slid, K1 is written {:?}", k, seats(&s.text).first());
        let t = move_parts(&rd, &sc, &refs, &turn).unwrap();
        assert!(t.text.matches(turned).count() == 1 && t.text.matches("(rotate ").count() == 2, "form {}: turned, the text has no {:?}", k, turned);
        // and its pad and its text say the angle, as a footprint's children do
        assert!(t.text.contains("\t\t\t(at 0 0 90)\n") && t.text.contains("\t\t\t(at 0 -1 90)\n"), "form {}", k);
        // the board read again has the part where the move said, in either case
        for (name, m) in [("slid", &s), ("turned", &t)] {
            let out = dir.join(format!("{}-{}.kicad_pcb", name, k)).to_str().unwrap().to_string();
            std::fs::write(&out, &m.text).unwrap();
            assert_eq!(pad(&scene(&out), "K1.1"), m.pads[0].2, "form {}: {}", k, name);
        }
    }
    std::fs::remove_dir_all(&dir).ok();
}

/// A track of a net on the front, as `seg`.
fn seg_of(net: &str, a: (f64, f64), b: (f64, f64)) -> String {
    seg(a, b, "F.Cu").replace("(net \"N\")", &format!("(net \"{}\")", net))
}

/// A board of one-pad parts (`pads_board`) with copper drawn on it: each net's track through the
/// points given, on the front.
fn pads_drawn(name: &str, parts: &[(&str, f64, f64, &str)], ways: &[(&str, &[(f64, f64)])]) -> (PathBuf, String) {
    let dir = std::env::temp_dir().join(format!("astar-scoot-{}-{}", name, std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let bare = pads_board(&dir, parts);
    let mut text = std::fs::read_to_string(&bare).unwrap();
    assert!(text.ends_with(")\n"));
    text.truncate(text.len() - 2);
    let mut k = 0;
    for (net, pts) in ways {
        for w in pts.windows(2) {
            text += &seg_of(net, w[0], w[1]).replace("UUID", &format!("00000000-0000-4000-8000-{:012}", 2000 + k));
            k += 1;
        }
    }
    text += ")\n";
    let board = dir.join("drawn.kicad_pcb");
    std::fs::write(&board, text).unwrap();
    (dir, board.to_str().unwrap().to_string())
}

/// A net is said to have gone round a moved pad where the pad stood on its straight way and the
/// net's copper passes the place with no room between the two for a track of its own. A goes round
/// B1, 0.5 mm from its pad: said, with its length on the moved board and how it is laid again. C has
/// D1 on its straight way and goes round D2 below it, 1.6 mm from D1: not said.
#[test]
fn a_net_went_round_a_moved_pad_only_where_its_copper_passes_the_place_it_stood() {
    let parts = [("A1", 2.0, 6.0, "A"), ("A2", 18.0, 6.0, "A"), ("B1", 10.0, 6.0, "B"), ("B2", 10.0, 3.0, "B"), ("C1", 2.0, 9.0, "C"), ("C2", 18.0, 9.0, "C"), ("D1", 10.0, 9.0, "D"), ("D2", 10.0, 10.0, "D")];
    let ways: [(&str, &[(f64, f64)]); 4] = [
        ("A", &[(2.0, 6.0), (9.0, 6.0), (9.0, 6.9), (11.0, 6.9), (11.0, 6.0), (18.0, 6.0)]),
        ("B", &[(10.0, 6.0), (10.0, 3.0)]),
        ("C", &[(2.0, 9.0), (6.0, 9.0), (8.0, 11.0), (12.0, 11.0), (14.0, 9.0), (18.0, 9.0)]),
        ("D", &[(10.0, 9.0), (10.0, 10.0)]),
    ];
    let (dir, board) = pads_drawn("went-round", &parts, &ways);
    let out = dir.join("moved.kicad_pcb").to_str().unwrap().to_string();
    let (code, said) = astar(&["move", &board, "-o", &out, "--part", "B1", "--by", "0,-1.5"]);
    assert_eq!(code, Some(0), "{}", said);
    assert!(said.contains("astar: move: A went round B1.1 where it stood, 17.8 mm for 16.0 mm straight: astar move --again A on that board lays the net again"), "{}", said);
    // (B1 stands on its own track, clear of the place it stood: B is as short as track can be, and
    // is not named to be laid again)
    assert!(said.contains("for B: 3.0 mm and 0 via(s) for 3.0 mm straight before, 1.5 mm and 0 for 1.5 mm straight after\n"), "{}", said);
    assert!(!said.contains("stands on none of the place it stood"), "{}", said);
    // (and the command named lays A straight)
    let again = dir.join("again.kicad_pcb").to_str().unwrap().to_string();
    let (code, said) = astar(&["move", &out, "-o", &again, "--again", "A"]);
    assert_eq!(code, Some(0), "{}", said);
    assert!(said.contains("for A: 17.8 mm and 0 via(s) for 16.0 mm straight before, 16.0 mm and 0 for 16.0 mm straight after"), "{}", said);
    let (code, said) = astar(&["move", &board, "-o", &out, "--part", "D1", "--by", "0,-1.2"]);
    assert_eq!(code, Some(0), "{}", said);
    assert!(!said.contains("went round") && !said.contains("--again"), "{}", said);
    std::fs::remove_dir_all(&dir).ok();
}

/// A net cut at a moved pad and joined again is named to be laid again where it comes back with more
/// vias, or longer by more than the moved pads account for: the way round a pad set down on it, and
/// for a moved pad of its own the track from where the pad stood to where it stands. M1 set down on
/// X's track: X goes round it, 0.9 mm longer, and is not named; M, laid after X and the long way round
/// X's end, is. Set down there between two rows of pads no track passes, X comes back through two
/// vias and is named; M, joined from the end of its old track by no more track than the pad went, is
/// named in the line of a pad that stands clear of the place it stood, and the command named lays it
/// shorter.
#[test]
fn a_net_back_the_long_way_from_a_moved_pad_is_named_to_be_laid_again() {
    let base = [("X1", 7.25, 2.0, "X"), ("X2", 7.25, 10.0, "X"), ("M1", 2.0, 8.0, "M"), ("M2", 2.0, 10.0, "M")];
    let ways: [(&str, &[(f64, f64)]); 2] = [("X", &[(7.25, 2.0), (7.25, 10.0)]), ("M", &[(2.0, 8.0), (2.0, 10.0)])];
    let walls = [("W1", 6.4, 6.0, "W1"), ("W2", 5.6, 6.0, "W2"), ("W3", 4.8, 6.0, "W3"), ("W4", 4.0, 6.0, "W4"), ("W5", 8.1, 6.0, "W5"), ("W6", 8.9, 6.0, "W6"), ("W7", 9.7, 6.0, "W7"), ("W8", 10.5, 6.0, "W8")];
    let again = |n: &str| format!(": astar move --again {} on that board lays the net again\n", n);
    let clear = "astar: move: a moved pad of M stands on none of the place it stood, and its net is joined from the copper that stood there: astar move --again M on that board lays the net again\n";

    let (dir, board) = pads_drawn("back-round", &base, &ways);
    let out = dir.join("moved.kicad_pcb").to_str().unwrap().to_string();
    let (code, said) = astar(&["move", &board, "-o", &out, "--part", "M1", "--by", "5.25,-2"]);
    assert_eq!(code, Some(0), "{}", said);
    assert!(said.contains("astar: move: X: 8.0 mm and 0 via(s) before, 8.9 mm and 0 after\n"), "{}", said);
    assert!(said.contains(&format!("for M: 2.0 mm and 0 via(s) for 2.0 mm straight before, 10.8 mm and 0 for 6.6 mm straight after{}", again("M"))), "{}", said);
    assert!(!said.contains(clear), "{}", said);
    // (what came up is counted off the two boards, and a clause is said only of nets it names)
    assert!(said.contains("M1 moved: 2 pieces of track and 0 vias of 2 nets lifted and laid again in 0 round(s), 2 routing(s). Cut at the moved pads, where they stood and where they stand, and joined again (M X); "), "{}", said);
    assert!(!said.contains("()"), "{}", said);
    std::fs::remove_dir_all(&dir).ok();

    let parts: Vec<(&str, f64, f64, &str)> = base.iter().chain(walls.iter()).copied().collect();
    let (dir, board) = pads_drawn("back-long", &parts, &ways);
    let out = dir.join("moved.kicad_pcb").to_str().unwrap().to_string();
    let (code, said) = astar(&["move", &board, "-o", &out, "--part", "M1", "--by", "5.25,-2"]);
    assert_eq!(code, Some(0), "{}", said);
    assert!(said.contains(&format!("astar: move: X: 8.0 mm and 0 via(s) before, 8.5 mm and 2 after{}", again("X"))), "{}", said);
    assert!(said.contains("for M: 2.0 mm and 0 via(s) for 2.0 mm straight before, 8.0 mm and 0 for 6.6 mm straight after\n"), "{}", said);
    assert!(said.contains(clear), "{}", said);
    assert!(said.contains("joined again (M X); given way where a net was laid through them, and joined again (X); "), "{}", said);
    let relaid = dir.join("again.kicad_pcb").to_str().unwrap().to_string();
    let (code, said) = astar(&["move", &out, "-o", &relaid, "--again", "M"]);
    assert_eq!(code, Some(0), "{}", said);
    assert!(said.contains("for M: 8.0 mm and 0 via(s) for 6.6 mm straight before, 7.0 mm and 0 for 6.6 mm straight after"), "{}", said);
    std::fs::remove_dir_all(&dir).ok();
}

/// A pair's line is said by a move of a pair the move opened: none for a pair whose nets it lifted
/// nothing of.
#[test]
fn a_move_says_a_pairs_line_only_of_a_pair_it_opened() {
    let (dir, board) = pair_board_with("pair-untouched", &[("S1", 5.0, 8.5, "S"), ("S2", 9.0, 8.5, "S")]);
    let out = dir.join("moved.kicad_pcb").to_str().unwrap().to_string();
    let (code, said) = astar(&["move", &board, "-o", &out, "--part", "S1", "--by", "0.3,0", "-v"]);
    assert_eq!(code, Some(0), "{}", said);
    assert!(said.contains("S1 moved: 1 pieces of track and 0 vias of 1 nets lifted and laid again"), "{}", said);
    assert!(!said.contains("astar: pair:") && !said.contains("its mate"), "{}", said);
    std::fs::remove_dir_all(&dir).ok();
}

/// A part named twice is one part; and a place with no part to go there is refused, not dropped.
#[test]
fn a_part_named_twice_moves_once_and_a_place_with_no_part_is_refused() {
    let (dir, board) = routed("twice");
    let out = dir.join("moved.kicad_pcb").to_str().unwrap().to_string();
    let (code, said) = astar(&["move", &board, "-o", &out, "--part", "C1,C1", "--part", "C1", "--by", "0.5,-0.25"]);
    assert_eq!(code, Some(0), "{}", said);
    assert!(said.contains("astar: move: C1 moved: "), "{}", said);
    let once = dir.join("once.kicad_pcb").to_str().unwrap().to_string();
    let (code, said) = astar(&["move", &board, "-o", &once, "--part", "C1", "--by", "0.5,-0.25"]);
    assert_eq!(code, Some(0), "{}", said);
    assert_eq!(std::fs::read_to_string(&out).unwrap(), std::fs::read_to_string(&once).unwrap());
    for place in [vec!["--by", "1,0"], vec!["--to", "5,5"], vec!["--turn", "90"]] {
        let mut args = vec!["move", &board, "-o", &out, "--again", "+5V"];
        args.extend(place);
        let (code, said) = astar(&args);
        assert_eq!(code, Some(2), "{}", said);
        assert!(said.contains("say where the parts named by --part go, and no part is named"), "{}", said);
    }
    std::fs::remove_dir_all(&dir).ok();
}

/// A stated pair whose track finds no way on its layer, and is not laid, is said with why. P1 and P2
/// move to stand either side of X's track, which runs the height of the board: no track of V passes
/// it on the front, and V is joined through vias.
#[test]
fn a_move_says_a_stated_pair_whose_track_is_not_laid() {
    let dir = std::env::temp_dir().join(format!("astar-scoot-pair-not-laid-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let bare = pads_board(&dir, &[("P1", 4.5, 6.0, "V"), ("P2", 6.0, 6.0, "V"), ("X1", 7.25, 0.5, "X"), ("X2", 7.25, 11.5, "X")]);
    let board = dir.join("routed.kicad_pcb").to_str().unwrap().to_string();
    let (code, said) = astar(&["route", &bare, "-o", &board, "--near", "P2.1=P1.1"]);
    assert_eq!(code, Some(0), "{}", said);
    let out = dir.join("moved.kicad_pcb").to_str().unwrap().to_string();
    let (code, said) = astar(&["move", &board, "-o", &out, "--part", "P1,P2", "--by", "2,0", "--near", "P2.1=P1.1"]);
    assert_eq!(code, Some(0), "{}", said);
    assert!(said.contains("astar: move: the stated pair P2.1=P1.1 (V): no track of its own is laid: no way that stays on F.Cu; joined through 2 via(s), 0 before the move; X's track between its two pads, near 7.30,6.00@F.Cu, none before the move\n"), "{}", said);
    assert_eq!(said.matches("the stated pair").count(), 1, "{}", said);
    std::fs::remove_dir_all(&dir).ok();
}

/// The board of the test below, its copper drawn: A1 of net N shut in on the front by four pads of
/// other nets 0.22 mm from it, A2 its other pad; V1 and V2 joined by a straight track; and round 12,8
/// four pads that leave a pad set down between them no way out. With the back closed to tracks N
/// cannot be joined: the board comes with A1 and A2 open.
fn shut_in(name: &str) -> (PathBuf, String) {
    let parts = [
        ("A1", 5.0, 6.0, "N"),
        ("A2", 5.0, 10.0, "N"),
        ("C1", 5.82, 6.0, "c1"),
        ("C2", 4.18, 6.0, "c2"),
        ("C3", 5.0, 5.18, "c3"),
        ("C4", 5.0, 6.82, "c4"),
        ("V1", 12.0, 3.0, "V"),
        ("V2", 16.0, 3.0, "V"),
        ("D1", 12.82, 8.0, "d1"),
        ("D2", 11.18, 8.0, "d2"),
        ("D3", 12.0, 7.18, "d3"),
        ("D4", 12.0, 8.82, "d4"),
    ];
    let ways: [(&str, &[(f64, f64)]); 1] = [("V", &[(12.0, 3.0), (16.0, 3.0)])];
    pads_drawn(name, &parts, &ways)
}

/// A pad that was open as the board came and is open still is named, and keeps no move back: the
/// move is held to the pads that were joined. A move by nothing gives the board back to the byte; a
/// move of another part is written; a move that leaves a pad that was joined open is refused as
/// before, and the pads that came open are not counted with it.
#[test]
fn a_pad_open_as_the_board_came_is_named_and_keeps_no_move_back() {
    let (dir, board) = shut_in("came-open");
    let out = dir.join("moved.kicad_pcb").to_str().unwrap().to_string();
    let closed = ["--closed", "B.Cu"];
    // (the board as it comes: N open, by the route's own word)
    let (code, said) = astar(&["route", &board, "-o", &out, closed[0], closed[1]]);
    assert_eq!(code, Some(1), "{}", said);
    assert!(said.contains("1 of 2 nets joined, 0.0 mm, 0 vias"), "{}", said);
    std::fs::remove_file(&out).ok();
    let (code, said) = astar(&["move", &board, "-o", &out, "--part", "V1", "--by", "0,0", closed[0], closed[1]]);
    assert_eq!(code, Some(0), "{}", said);
    assert!(said.contains("astar: move: the board as it came was not whole: N (open)"), "{}", said);
    assert!(said.contains("astar: move: A1.1 at 5.00,6.00 was open as the board came and is open still"), "{}", said);
    assert!(said.contains("2 pad(s) that were open as the board came are open still"), "{}", said);
    assert_eq!(std::fs::read(&out).unwrap(), std::fs::read(&board).unwrap());
    // a part moved: written, V joined where its pad stands, N as it came
    let (code, said) = astar(&["move", &board, "-o", &out, "--part", "V1", "--by", "0,0.5", closed[0], closed[1]]);
    assert_eq!(code, Some(0), "{}", said);
    assert!(said.contains("2 pad(s) that were open as the board came are open still"), "{}", said);
    assert_eq!(pad(&scene(&out), "V1.1"), (12.0, 3.5));
    let (code, said) = astar(&["route", &out, "-o", dir.join("again.kicad_pcb").to_str().unwrap(), closed[0], closed[1]]);
    assert_eq!(code, Some(1), "{}", said);
    assert!(said.contains("1 of 2 nets joined, 0.0 mm, 0 vias"), "{}", said);
    // a pad that was joined and is left open: refused, and N's pads are not counted with it
    std::fs::remove_file(&out).ok();
    let (code, said) = astar(&["move", &board, "-o", &out, "--part", "V1", "--to", "12,8", closed[0], closed[1]]);
    assert_eq!(code, Some(4), "{}", said);
    assert!(said.contains("astar: move: the board as it would be written has V in pieces: 1 of its 2 pads joined"), "{}", said);
    assert!(said.contains("astar: move: V1.1 at 12.00,8.00 is left open"), "{}", said);
    assert!(!said.contains("A1.1 at 5.00,6.00 is left open"), "{}", said);
    assert!(said.contains("; 2 pad(s) open: "), "{}", said);
    assert!(!Path::new(&out).exists());
    std::fs::remove_dir_all(&dir).ok();
}

/// The standing check is against the board as it came: a pad that stood nearer another part's pad
/// than its clearance before the move is kept back only where the move brings it nearer. P1.1 stands
/// 0.1 mm from Q1.1 as the board comes, the clearance 0.2 mm.
#[test]
fn a_part_that_came_too_near_another_moves_where_it_comes_no_nearer() {
    let parts = [("P1", 5.0, 6.0, "a"), ("P2", 5.0, 10.0, "a"), ("Q1", 5.7, 6.0, "b"), ("Q2", 9.0, 6.0, "b"), ("R1", 10.0, 10.0, "c"), ("R2", 14.0, 10.0, "c")];
    let ways: [(&str, &[(f64, f64)]); 3] = [("a", &[(5.0, 6.0), (5.0, 10.0)]), ("b", &[(5.7, 6.0), (9.0, 6.0)]), ("c", &[(10.0, 10.0), (14.0, 10.0)])];
    let (dir, board) = pads_drawn("came-near", &parts, &ways);
    let out = dir.join("moved.kicad_pcb").to_str().unwrap().to_string();
    // by nothing: the board back to the byte
    let (code, said) = astar(&["move", &board, "-o", &out, "--part", "P1", "--by", "0,0"]);
    assert_eq!(code, Some(0), "{}", said);
    assert_eq!(std::fs::read(&out).unwrap(), std::fs::read(&board).unwrap());
    // away from Q1 and still nearer than the clearance: written, and whole
    let (code, said) = astar(&["move", &board, "-o", &out, "--part", "P1", "--by", "-0.05,0"]);
    assert_eq!(code, Some(0), "{}", said);
    assert!(!said.contains("stands within"), "{}", said);
    lays_nothing(&dir, &out);
    // nearer: kept back, the pad named
    std::fs::remove_file(&out).ok();
    let (code, said) = astar(&["move", &board, "-o", &out, "--part", "P1", "--by", "0.05,0"]);
    assert_eq!(code, Some(1), "{}", said);
    assert!(said.contains("P1.1 stands within 0.2 mm of pad Q1.1"), "{}", said);
    assert!(said.contains("astar: move: P1 would stand on another part's pads there"), "{}", said);
    assert!(!Path::new(&out).exists());
    // and a part that came clear is kept back as before
    let (code, said) = astar(&["move", &board, "-o", &out, "--part", "R1", "--to", "9.7,6"]);
    assert_eq!(code, Some(1), "{}", said);
    assert!(said.contains("R1.1 stands within 0.2 mm of pad Q2.1"), "{}", said);
    assert!(!Path::new(&out).exists());
    std::fs::remove_dir_all(&dir).ok();
}

/// What a pad came too near is excused for that thing alone. P1.1 stands 0.1 mm from Q1.1 (net b) as
/// the board comes, the clearance 0.2 mm. Moved 4 mm up it would stand 0.15 mm from Q3.1, another pad
/// of b, and far from Q1: kept back, as a pad that came clear is.
#[test]
fn a_pad_that_came_too_near_one_thing_is_held_to_its_clearance_from_another_of_that_net() {
    let parts = [("P1", 5.0, 6.0, "a"), ("P2", 5.0, 10.0, "a"), ("Q1", 5.7, 6.0, "b"), ("Q2", 9.0, 6.0, "b"), ("Q3", 5.75, 2.0, "b")];
    let ways: [(&str, &[(f64, f64)]); 2] = [("a", &[(5.0, 6.0), (5.0, 10.0)]), ("b", &[(5.7, 6.0), (9.0, 6.0), (9.0, 2.0), (5.75, 2.0)])];
    let (dir, board) = pads_drawn("came-near-other", &parts, &ways);
    let out = dir.join("moved.kicad_pcb").to_str().unwrap().to_string();
    // by nothing: the board back to the byte (what it came with is its own)
    let (code, said) = astar(&["move", &board, "-o", &out, "--part", "P1", "--by", "0,0"]);
    assert_eq!(code, Some(0), "{}", said);
    assert_eq!(std::fs::read(&out).unwrap(), std::fs::read(&board).unwrap());
    std::fs::remove_file(&out).ok();
    // up beside Q3: kept back, the pad named
    let (code, said) = astar(&["move", &board, "-o", &out, "--part", "P1", "--by", "0,-4"]);
    assert_eq!(code, Some(1), "{}", said);
    assert!(said.contains("P1.1 stands within 0.2 mm of pad Q3.1"), "{}", said);
    assert!(said.contains("astar: move: P1 would stand on another part's pads there"), "{}", said);
    assert!(!Path::new(&out).exists());
    std::fs::remove_dir_all(&dir).ok();
}

/// A gap is short where the board's own check finds it short: the route lays to within less of a
/// clearance than the check lets pass, and what moved is not kept back for that. A track of x passes
/// P1.1 at its clearance less 0.4 um, and less 1 um.
#[test]
fn what_stands_too_near_is_measured_as_the_check_measures_it() {
    for (short, said) in [(0.0004, false), (0.001, true)] {
        let y = 5.4 + short;
        let parts = [("P1", 5.0, 6.0, "a"), ("X1", 2.0, y, "x"), ("X2", 8.0, y, "x")];
        let ways: [(&str, &[(f64, f64)]); 1] = [("x", &[(2.0, y), (8.0, y)])];
        let (dir, board) = pads_drawn(&format!("eps-{}", said), &parts, &ways);
        let lines = astar::io::scoot::pads_stand(&scene(&board), "P1");
        let want = if said { vec!["P1.1 stands within 0.2 mm of a track of x at 5.00,5.40@F.Cu".to_string()] } else { Vec::new() };
        assert_eq!(lines, want, "short by {} mm", short);
        std::fs::remove_dir_all(&dir).ok();
    }
}

/// What a moved pad and the copper beside it ask is the pair's, as the board's own check asks it: a
/// net of a class that asks 0.4 mm stands 0.3 mm from P1.1, a pad of a net that asks the board's 0.2.
/// Its track, its pad and its via are each too near.
#[test]
fn what_stands_too_near_is_what_the_pair_asks() {
    let parts = [("P1", 5.0, 6.0, "a"), ("X1", 2.0, 6.7, "x"), ("X2", 8.0, 6.7, "x"), ("X3", 5.0, 5.1, "x")];
    let ways: [(&str, &[(f64, f64)]); 1] = [("x", &[(2.0, 6.7), (8.0, 6.7)])];
    let (dir, board) = pads_drawn("pair-asks", &parts, &ways);
    let text = std::fs::read_to_string(&board).unwrap();
    let via = "\t(via\n\t\t(at 4.2 6.0)\n\t\t(size 0.4)\n\t\t(drill 0.2)\n\t\t(layers \"F.Cu\" \"B.Cu\")\n\t\t(net \"x\")\n\t\t(uuid \"00000000-0000-4000-8000-000000003000\")\n\t)\n";
    std::fs::write(&board, format!("{}{})\n", &text[..text.len() - 2], via)).unwrap();
    let pro = r#"{"net_settings": {"classes": [{"name": "Default", "clearance": 0.2, "track_width": 0.2, "priority": 2147483647}, {"name": "Wide", "clearance": 0.4, "priority": 0}], "netclass_assignments": {"x": ["Wide"]}}}"#;
    std::fs::write(dir.join("drawn.kicad_pro"), pro).unwrap();
    let lines = astar::io::scoot::pads_stand(&scene(&board), "P1");
    let want = ["P1.1 stands within 0.4 mm of a track of x at 5.00,6.70@F.Cu", "P1.1 stands within 0.4 mm of a via of x at 4.20,6.00", "P1.1 stands within 0.4 mm of pad X3.1"];
    assert_eq!(lines, want.map(String::from).to_vec());
    std::fs::remove_dir_all(&dir).ok();
}

/// A net in two classes (KiCad 9 on) is in each of them, and a rule of the .kicad_dru that names one
/// of them holds for it, as KiCad's `A.NetClass == 'X'` is true of such a net. The scene from the
/// board gives the net one class, made of the two, which says what it is made of; a rule that names
/// one class is a pair with every class, as it was; and of the rules that match two nets the last in
/// the file holds. P1.1 (net a, in QUIET and in SURGE) stands 0.3 mm from the track of x
/// (LOUD): within the 0.5 mm the rule of the two classes asks, and not within the 0.25 mm a later
/// rule that names LOUD alone asks.
#[test]
fn a_rule_that_names_one_class_of_a_net_in_two_holds_for_it() {
    let parts = [("P1", 5.0, 6.0, "a"), ("X1", 2.0, 6.7, "x"), ("X2", 8.0, 6.7, "x")];
    let ways: [(&str, &[(f64, f64)]); 1] = [("x", &[(2.0, 6.7), (8.0, 6.7)])];
    let (dir, board) = pads_drawn("two-classes", &parts, &ways);
    let pro = r#"{"net_settings": {"classes": [{"name": "Default", "clearance": 0.2, "track_width": 0.2, "priority": 2147483647}, {"name": "QUIET", "clearance": 0.2, "priority": 2147483647}, {"name": "SURGE", "clearance": 0.25, "priority": 9}, {"name": "LOUD", "clearance": 0.2, "priority": 2147483647}], "netclass_assignments": {"a": ["QUIET", "SURGE"], "x": ["LOUD"]}}}"#;
    std::fs::write(dir.join("drawn.kicad_pro"), pro).unwrap();
    let two = "(rule \"loud off quiet\" (condition \"A.NetClass == 'QUIET' && B.NetClass == 'LOUD'\") (constraint clearance (min 0.5mm)))\n";
    let one = "(rule \"loud alone\" (condition \"A.NetClass == 'LOUD'\") (constraint clearance (min 0.25mm)))\n";
    let near = ["P1.1 stands within 0.5 mm of a track of x at 5.00,6.70@F.Cu".to_string()];
    // the rule of the two classes
    std::fs::write(dir.join("drawn.kicad_dru"), format!("(version 1)\n{}", two)).unwrap();
    let sc = scene(&board);
    let a = &sc.classes[sc.nets.iter().find(|n| n.name == "a").unwrap().netclass];
    assert_eq!((a.name.as_str(), a.of.iter().map(|&k| sc.classes[k].name.as_str()).collect::<Vec<_>>()), ("SURGE,QUIET", vec!["SURGE", "QUIET"]));
    assert_eq!(astar::io::scoot::pads_stand(&sc, "P1"), near);
    // the rule of one class after it: a pair with every class, the net's own among them, and the last holds
    std::fs::write(dir.join("drawn.kicad_dru"), format!("(version 1)\n{}{}", two, one)).unwrap();
    let sc = scene(&board);
    let named: Vec<(&str, &str)> = sc.class_pairs.iter().map(|p| (sc.classes[p.a].name.as_str(), sc.classes[p.b].name.as_str())).collect();
    assert_eq!(named, [("QUIET", "LOUD"), ("LOUD", "Default"), ("LOUD", "QUIET"), ("LOUD", "SURGE"), ("LOUD", "LOUD"), ("LOUD", "SURGE,QUIET")]);
    assert_eq!(astar::io::scoot::pads_stand(&sc, "P1"), Vec::<String>::new());
    // and before it: the rule of the two classes is the last that matches
    std::fs::write(dir.join("drawn.kicad_dru"), format!("(version 1)\n{}{}", one, two)).unwrap();
    assert_eq!(astar::io::scoot::pads_stand(&scene(&board), "P1"), near);
    std::fs::remove_dir_all(&dir).ok();
}

/// The rules of the .kicad_dru hold in the file's order, as KiCad holds them: of two that match, the
/// later. A rule with no condition is a layer's rule, on every layer when it names none, and the scene
/// says of a pair on which layers it came after the layer's clearance (`over`). P1.1 (net a, QUIET)
/// stands 0.3 mm from the track of x (LOUD) on the front; the board's rule asks 0.25 mm, the rule
/// between the two classes 0.5 mm.
#[test]
fn the_rules_of_the_file_hold_in_its_order() {
    let parts = [("P1", 5.0, 6.0, "a"), ("X1", 2.0, 6.7, "x"), ("X2", 8.0, 6.7, "x")];
    let ways: [(&str, &[(f64, f64)]); 1] = [("x", &[(2.0, 6.7), (8.0, 6.7)])];
    let (dir, board) = pads_drawn("rules-order", &parts, &ways);
    let pro = r#"{"net_settings": {"classes": [{"name": "Default", "clearance": 0.2, "track_width": 0.2, "priority": 2147483647}, {"name": "QUIET", "clearance": 0.2, "priority": 0}, {"name": "LOUD", "clearance": 0.2, "priority": 1}], "netclass_assignments": {"a": ["QUIET"], "x": ["LOUD"]}}}"#;
    std::fs::write(dir.join("drawn.kicad_pro"), pro).unwrap();
    let all = "(rule \"board\" (constraint clearance (min 0.25mm)))\n";
    let pair = "(rule \"loud off quiet\" (condition \"A.NetClass == 'QUIET' && B.NetClass == 'LOUD'\") (constraint clearance (min 0.5mm)))\n";
    let back = "(rule \"back\" (layer \"B.Cu\") (constraint clearance (min 0.3mm)))\n";
    let front_width = "(rule \"front\" (layer \"F.Cu\") (constraint track_width (min 0.2mm)))\n";
    // what the pad stands too near, and the layers the pair says it holds over
    let read = |rules: &[&str]| -> (Vec<String>, Vec<String>) {
        std::fs::write(dir.join("drawn.kicad_dru"), format!("(version 1)\n{}", rules.concat())).unwrap();
        let sc = scene(&board);
        assert_eq!(sc.class_pairs.len(), 1);
        (astar::io::scoot::pads_stand(&sc, "P1"), sc.class_pairs[0].over.iter().map(|&l| sc.layers[l].clone()).collect())
    };
    let near = vec!["P1.1 stands within 0.5 mm of a track of x at 5.00,6.70@F.Cu".to_string()];
    let layers = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    // the pair alone: no layer has a rule for it to hold over
    assert_eq!(read(&[pair]), (near.clone(), layers(&[])));
    // the board's rule, then the pair: the pair is the later on every layer
    assert_eq!(read(&[all, pair]), (near.clone(), layers(&["F.Cu", "B.Cu"])));
    // the pair, then the board's rule: the board's rule is the later, and 0.3 mm is enough for it
    assert_eq!(read(&[pair, all]), (Vec::new(), layers(&[])));
    // a rule for the back after the pair: the pair is still the later on the front
    assert_eq!(read(&[all, pair, back]), (near.clone(), layers(&["F.Cu"])));
    // a later rule that gives the front only a width leaves its clearance where it stood, before the pair
    assert_eq!(read(&[all, pair, front_width]), (near.clone(), layers(&["F.Cu", "B.Cu"])));
    // and a layer with a width alone has no clearance for a pair to hold over
    assert_eq!(read(&[front_width, pair]), (near.clone(), layers(&[])));
    std::fs::remove_dir_all(&dir).ok();
}

/// A part set down where its pad stands nearer another net's track than a rule between the two nets'
/// classes asks: the track comes up and is laid again as far off as the rule asks. P1.1 (net a,
/// QUIET) comes to stand 0.3 mm from the track of x (LOUD): clear of it by the board's 0.2 mm, within
/// the rule's 0.5 mm. With no rule the track stays as it was drawn.
#[test]
fn a_pad_moved_within_a_rule_between_classes_of_a_track_has_the_track_laid_again() {
    let parts = [("P1", 5.0, 4.0, "a"), ("X1", 2.0, 6.7, "x"), ("X2", 8.0, 6.7, "x")];
    let ways: [(&str, &[(f64, f64)]); 1] = [("x", &[(2.0, 6.7), (8.0, 6.7)])];
    let pro = r#"{"net_settings": {"classes": [{"name": "Default", "clearance": 0.2, "track_width": 0.2, "priority": 2147483647}, {"name": "QUIET", "clearance": 0.2, "priority": 0}, {"name": "LOUD", "clearance": 0.2, "priority": 1}], "netclass_assignments": {"a": ["QUIET"], "x": ["LOUD"]}}}"#;
    let rule = "(version 1)\n(rule \"loud off quiet\" (condition \"A.NetClass == 'QUIET' && B.NetClass == 'LOUD'\") (constraint clearance (min 0.5mm)))\n";
    // the least air between the track of x and P1.1, on the board a move wrote
    let moved = |name: &str, ruled: bool| -> (f64, Vec<[f64; 4]>, String) {
        let (dir, board) = pads_drawn(name, &parts, &ways);
        std::fs::write(dir.join("drawn.kicad_pro"), pro).unwrap();
        if ruled {
            std::fs::write(dir.join("drawn.kicad_dru"), rule).unwrap();
        }
        let out = dir.join("moved.kicad_pcb").to_str().unwrap().to_string();
        let (code, said) = astar(&["move", &board, "-o", &out, "--part", "P1", "--by", "0,2"]);
        assert_eq!(code, Some(0), "{}", said);
        // (the moved board's project is the board's own: the classes and the rule go with it)
        std::fs::copy(dir.join("drawn.kicad_pro"), dir.join("moved.kicad_pro")).unwrap();
        if ruled {
            std::fs::copy(dir.join("drawn.kicad_dru"), dir.join("moved.kicad_dru")).unwrap();
        }
        let sc = scene(&out);
        assert_eq!(pad(&sc, "P1.1"), (5.0, 6.0));
        let shape = &sc.pads.iter().find(|p| p.ref_ == "P1").unwrap().shape;
        let x = sc.nets.iter().position(|n| n.name == "x").unwrap() as u16;
        let mut air = f64::MAX;
        for t in sc.copper.tracks.iter().filter(|t| t.net == x) {
            for q in &t.path {
                let pts = match q {
                    PathPiece::Line(v) => vec![(v[0], v[1]), (v[2], v[3])],
                    PathPiece::Arc(v) => astar::geom::arc_points((v[0], v[1]), (v[2], v[3]), (v[4], v[5]), 0.0005),
                };
                for w in pts.windows(2) {
                    air = air.min(shape.dist_seg(w[0], w[1]) - t.width / 2.0);
                }
            }
        }
        // x is joined by the copper the move left: a route of the board lays nothing
        let (code, again) = astar(&["route", &out, "-o", dir.join("again.kicad_pcb").to_str().unwrap()]);
        assert_eq!(code, Some(0), "{}", again);
        assert!(again.contains("1 of 1 nets joined, 0.0 mm, 0 vias"), "{}\n{}", said, again);
        let lines = lines_on(&sc, 0);
        std::fs::remove_dir_all(&dir).ok();
        (air, lines, said)
    };
    let (air, lines, said) = moved("rule-move-free", false);
    assert!((air - 0.3).abs() < 1e-6, "{:.4}\n{}", air, said);
    // (cut at the moved pad and joined again where it lay: one straight line from X1 to X2 still)
    assert!(lines.iter().all(|v| v[1] == 6.7 && v[3] == 6.7) && lines.first().map(|v| v[0]) == Some(2.0) && lines.last().map(|v| v[2]) == Some(8.0), "the track stays where it was drawn: {:?}\n{}", lines, said);
    let (air, _, said) = moved("rule-move", true);
    assert!(air >= 0.5 - astar::geom::SLACK - 1e-9, "the track of x is {:.4} mm from P1.1\n{}", air, said);
}

/// A stayed track of a class that asks more than the board's clearance, which a moved pad comes to
/// stand within that class's ask of, is lifted and laid again round the pad: the move closes and what
/// it writes has no pad too near. x asks 0.4 mm; P1 is set down 0.35 mm from x's track, its edge past
/// the board's 0.2 mm reach from the pad's half diagonal.
#[test]
fn a_stayed_track_of_a_class_that_asks_more_comes_up_for_a_moved_pad() {
    let parts = [("P1", 5.0, 6.0, "a"), ("P2", 5.0, 10.0, "a"), ("X1", 2.0, 3.0, "x"), ("X2", 8.0, 3.0, "x")];
    let ways: [(&str, &[(f64, f64)]); 2] = [("a", &[(5.0, 6.0), (5.0, 10.0)]), ("x", &[(2.0, 3.0), (8.0, 3.0)])];
    let (dir, board) = pads_drawn("class-comes-up", &parts, &ways);
    let pro = r#"{"net_settings": {"classes": [{"name": "Default", "clearance": 0.2, "track_width": 0.2, "priority": 2147483647}, {"name": "Wide", "clearance": 0.4, "priority": 0}], "netclass_assignments": {"x": ["Wide"]}}}"#;
    std::fs::write(dir.join("drawn.kicad_pro"), pro).unwrap();
    let out = dir.join("moved.kicad_pcb").to_str().unwrap().to_string();
    let (code, said) = astar(&["move", &board, "-o", &out, "--part", "P1", "--by", "0,-2.25"]);
    assert_eq!(code, Some(0), "{}", said);
    assert!(!said.contains("stands within"), "{}", said);
    assert_eq!(pad(&scene(&out), "P1.1"), (5.0, 3.75));
    assert_eq!(astar::io::scoot::pads_stand(&scene(&out), "P1"), Vec::<String>::new());
    std::fs::remove_dir_all(&dir).ok();
}

/// A scene of one pad P1 (net a, Default) at 5,5, 0.6 mm square, through the board when `tht`, on
/// `layers`, with the rules, classes and pair given, and `copper` (scene 2's) on it.
fn one_pad_scene(layers: &str, tht: bool, extra_pads: &str, copper: &str) -> String {
    format!(
        r#"{{"version": 2, "stack": {{"copper": [{}]}},
          "rules": {{"track": 0.2, "clearance": 0.2, "via": 0.6, "drill": 0.3, "edge": 0.3, "hole_clearance": 0.1, "layers": [{{"layer": "B.Cu", "clearance": 0.3}}]}},
          "classes": [{{"name": "Wide", "clearance": 0.4}}, {{"name": "Fine", "clearance": 0.15}}],
          "class_pairs": [{{"a": "Default", "b": "Fine", "clearance": 0.1}}],
          "outline": [{{"line": [0, 0, 10, 0]}}, {{"line": [10, 0, 10, 10]}}, {{"line": [10, 10, 0, 10]}}, {{"line": [0, 10, 0, 0]}}],
          "nets": [{{"name": "a"}}, {{"name": "w", "class": "Wide"}}, {{"name": "f", "class": "Fine"}}, {{"name": "b"}}, {{"name": "v"}}, {{"name": "o"}}],
          "pads": [{{"ref": "P1", "num": "1", "net": "a", "at": [5, 5], "tht": {}, "shape": {{"poly": [[4.7, 4.7], [5.3, 4.7], [5.3, 5.3], [4.7, 5.3]]}}}}{}]{}}}"#,
        layers, tht, extra_pads, copper
    )
}

/// What a moved pad stands too near is what astar's check finds of the same copper beside it, on the
/// same board: a track of a class that asks 0.4 mm 0.3 mm off (said), one whose class pair with the
/// pad's asks 0.1 mm 0.15 mm off (not said, under the board's 0.2), and on the back, where a layer rule
/// asks 0.3 mm, one 0.25 mm off (said). stands_near reads them as copper on the board, the check as
/// the plan's.
#[test]
fn what_stands_too_near_is_what_the_check_finds() {
    let line = |y0: f64, x0: f64, x1: f64, y1: f64| format!("{{\"line\": [{}, {}, {}, {}]}}", x0, y0, x1, y1);
    let w = format!("{{\"layer\": \"F.Cu\", \"width\": 0.2, \"path\": [{}]}}", line(4.3, 3.0, 7.0, 4.3));
    let f = format!("{{\"layer\": \"F.Cu\", \"width\": 0.2, \"path\": [{}]}}", line(5.55, 3.0, 7.0, 5.55));
    let b = "{\"layer\": \"B.Cu\", \"width\": 0.2, \"path\": [{\"line\": [5.65, 3, 5.65, 7]}]}".to_string();
    let with_net = |t: &str, n: &str| t.replacen("{", &format!("{{\"net\": \"{}\", ", n), 1);
    let board = one_pad_scene("\"F.Cu\", \"B.Cu\"", true, "", &format!(", \"copper\": {{\"tracks\": [{}, {}, {}]}}", with_net(&w, "w"), with_net(&f, "f"), with_net(&b, "b")));
    let sc = Scene::parse(&board).expect("the scene reads");
    let mut said: Vec<String> = astar::io::scoot::stands_near(&sc, "P1").into_iter().map(|n| sc.nets[n.net as usize].name.clone()).collect();
    said.sort();
    let bare = one_pad_scene("\"F.Cu\", \"B.Cu\"", true, "", "");
    let sc2 = Scene::parse(&bare).expect("the scene reads");
    let plan = format!("{{\"version\": 1, \"nets\": [{{\"name\": \"w\", \"tracks\": [{}]}}, {{\"name\": \"f\", \"tracks\": [{}]}}, {{\"name\": \"b\", \"tracks\": [{}]}}]}}", w, f, b);
    let plan = astar::check::plan::Plan::from_json(&astar::json::parse(&plan).unwrap()).expect("the plan reads");
    let r = astar::check::check(&sc2, &plan, &[]);
    let mut found: Vec<String> = r.findings.iter().filter(|x| x.kind == "clearance" && x.detail.contains("pad P1.1")).map(|x| x.net.clone()).collect();
    found.sort();
    assert_eq!(said, vec!["b".to_string(), "w".to_string()]);
    assert_eq!(said, found, "{}", r.findings.iter().map(|x| x.to_string()).collect::<Vec<_>>().join("\n"));
}

/// The other pad's own clearance is asked, and a via is held to a pad only where the two share a
/// layer: on three layers, X1.1 (net o, its own clearance 0.4) 0.3 mm from P1.1 is said; a via of v on
/// In1.Cu to B.Cu 0.1 mm from P1.1 on the front is not, a through via of v 0.1 mm off is.
#[test]
fn a_pads_own_clearance_and_a_blind_vias_layers_are_asked() {
    let pads = r#", {"ref": "X1", "num": "1", "net": "o", "at": [5, 5.9], "clearance": 0.4, "shape": {"poly": [[4.7, 5.6], [5.3, 5.6], [5.3, 6.2], [4.7, 6.2]]}}"#;
    let copper = r#", "copper": {"vias": [{"net": "v", "at": [5, 4.4], "size": 0.4, "drill": 0.2, "layers": ["In1.Cu", "B.Cu"]}, {"net": "v", "at": [4.4, 5], "size": 0.4, "drill": 0.2}]}"#;
    let sc = Scene::parse(&one_pad_scene("\"F.Cu\", \"In1.Cu\", \"B.Cu\"", false, pads, copper)).expect("the scene reads");
    let lines = astar::io::scoot::pads_stand(&sc, "P1");
    assert_eq!(lines, vec!["P1.1 stands within 0.2 mm of a via of v at 4.40,5.00".to_string(), "P1.1 stands within 0.4 mm of pad X1.1".to_string()]);
}

/// A moved part's bare hole is kept off copper that stays as its pads are: H1, a pad of net a and a
/// hole 1 mm across, moved up to stand with its hole 0.1 mm from x's track. The move closes only with
/// the hole its clearance from every track of another net. It does not yet: the move closes with the
/// hole 0.1 mm from x's track, under a rule of 0.25 (a moved part's bare holes are in no lift and no
/// near measure of the move, and astar's check holds a bare hole only against the plan's copper).
#[test]
#[ignore = "a moved part's bare hole is not kept off copper that stays: an open finding"]
fn a_moved_parts_bare_hole_is_kept_off_copper_that_stays() {
    let dir = std::env::temp_dir().join(format!("astar-scoot-npth-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let bare = pads_board(&dir, &[("A2", 10.0, 8.0, "a"), ("X1", 2.0, 4.0, "x"), ("X2", 18.0, 4.0, "x")]);
    let mut text = std::fs::read_to_string(&bare).unwrap();
    text.truncate(text.len() - 2);
    text += "\t(footprint \"t:hole\"\n\t\t(layer \"F.Cu\")\n\t\t(uuid \"00000000-0000-4000-8000-000000004000\")\n\t\t(at 5 6)\n\t\t(property \"Reference\" \"H1\"\n\t\t\t(at 0 -1 0)\n\t\t\t(layer \"F.SilkS\")\n\t\t\t(uuid \"00000000-0000-4000-8000-000000004001\")\n\t\t)\n\t\t(pad \"1\" smd rect\n\t\t\t(at 0 2)\n\t\t\t(size 0.6 0.6)\n\t\t\t(layers \"F.Cu\")\n\t\t\t(net \"a\")\n\t\t\t(uuid \"00000000-0000-4000-8000-000000004002\")\n\t\t)\n\t\t(pad \"\" np_thru_hole circle\n\t\t\t(at 0 0)\n\t\t\t(size 1 1)\n\t\t\t(drill 1)\n\t\t\t(layers \"*.Cu\" \"*.Mask\")\n\t\t\t(uuid \"00000000-0000-4000-8000-000000004003\")\n\t\t)\n\t)\n";
    text += &seg_of("a", (5.0, 8.0), (10.0, 8.0)).replace("UUID", "00000000-0000-4000-8000-000000004100");
    text += &seg_of("x", (2.0, 4.0), (18.0, 4.0)).replace("UUID", "00000000-0000-4000-8000-000000004101");
    text += ")\n";
    let board = dir.join("hole.kicad_pcb").to_str().unwrap().to_string();
    std::fs::write(&board, text).unwrap();
    let sc = scene(&board);
    assert!(sc.holes.iter().any(|h| (h.0 - 5.0).abs() < 1e-9 && (h.1 - 6.0).abs() < 1e-9), "{:?}", sc.holes);
    let out = dir.join("moved.kicad_pcb").to_str().unwrap().to_string();
    let (code, said) = astar(&["move", &board, "-o", &out, "--part", "H1", "--by", "0,-1.3"]);
    if code == Some(0) {
        let sc = scene(&out);
        let need = sc.rules.hole_clearance;
        for &(hx, hy, d) in &sc.holes {
            for t in sc.copper.tracks.iter().filter(|t| t.net != 0) {
                for piece in &t.path {
                    if let PathPiece::Line(v) = piece {
                        let gap = astar::geom::seg_dist2(hx, hy, v[0], v[1], v[2], v[3]).sqrt() - d / 2.0 - t.width / 2.0;
                        assert!(gap >= need - 1e-6, "the hole at {},{} stands {:.3} mm from a track of {}, the rule {}\n{}", hx, hy, gap, sc.nets[t.net as usize].name, need, said);
                    }
                }
            }
        }
    }
    std::fs::remove_dir_all(&dir).ok();
}

/// A board with T1, a custom pad of net a whose copper reaches 2.6 mm to the right of its place, at 5,6
/// with A2 below it on a track, and net x's track through `x` (X1 and X2 its pads at its two ends).
fn hung_pad(name: &str, x: &[(f64, f64)]) -> (PathBuf, String) {
    let (first, last) = (x[0], x[x.len() - 1]);
    let (dir, board) = pads_drawn(name, &[("A2", 5.0, 10.0, "a"), ("X1", first.0, first.1, "x"), ("X2", last.0, last.1, "x")], &[("a", &[(5.0, 6.0), (5.0, 10.0)]), ("x", x)]);
    let mut text = std::fs::read_to_string(&board).unwrap();
    text.truncate(text.len() - 2);
    text += "\t(footprint \"t:hung\"\n\t\t(layer \"F.Cu\")\n\t\t(uuid \"00000000-0000-4000-8000-000000005000\")\n\t\t(at 5 6)\n\t\t(property \"Reference\" \"T1\"\n\t\t\t(at 0 -1 0)\n\t\t\t(layer \"F.SilkS\")\n\t\t\t(uuid \"00000000-0000-4000-8000-000000005001\")\n\t\t)\n\t\t(pad \"1\" smd custom\n\t\t\t(at 0 0)\n\t\t\t(size 0.4 0.4)\n\t\t\t(layers \"F.Cu\")\n\t\t\t(net \"a\")\n\t\t\t(options\n\t\t\t\t(clearance outline)\n\t\t\t\t(anchor rect)\n\t\t\t)\n\t\t\t(primitives\n\t\t\t\t(gr_poly\n\t\t\t\t\t(pts\n\t\t\t\t\t\t(xy -0.2 -0.2) (xy 2.6 -0.2) (xy 2.6 0.2) (xy -0.2 0.2)\n\t\t\t\t\t)\n\t\t\t\t\t(width 0)\n\t\t\t\t\t(fill yes)\n\t\t\t\t)\n\t\t\t)\n\t\t\t(uuid \"00000000-0000-4000-8000-000000005002\")\n\t\t)\n\t)\n)\n";
    std::fs::write(&board, text).unwrap();
    (dir, board)
}

/// The least gap between a pad's copper and a track of the front through `pts`, 0.2 mm wide.
fn gap_to(sc: &Scene, pad_name: &str, pts: &[(f64, f64)]) -> f64 {
    let p = sc.pads.iter().find(|p| format!("{}.{}", p.ref_, p.num) == pad_name).unwrap();
    pts.windows(2).map(|w| p.shape.dist_seg(w[0], w[1]) - 0.1).fold(f64::INFINITY, f64::min)
}

/// A pad whose copper is not centred on its place is reached by the lift at its far end: T1.1 moved up
/// 3 mm stands with its far end 0.1 mm from x's track, which is 2.6 mm from the pad's place, past half
/// the pad's box's diagonal and the clearance. The track comes up and the move closes clean.
#[test]
fn a_track_too_near_the_far_end_of_a_pad_hung_off_its_place_comes_up() {
    let x = [(10.0, 1.0), (7.8, 1.0), (7.8, 4.5), (10.0, 4.5)];
    let (dir, board) = hung_pad("hung", &x);
    let out = dir.join("moved.kicad_pcb").to_str().unwrap().to_string();
    let (code, said) = astar(&["move", &board, "-o", &out, "--part", "T1", "--by", "0,-3"]);
    assert_eq!(code, Some(0), "{}", said);
    let sc = scene(&out);
    assert!(gap_to(&sc, "T1.1", &x) < 0.2, "x's track as it was would stand too near: {}", gap_to(&sc, "T1.1", &x));
    assert_eq!(astar::io::scoot::pads_stand(&sc, "T1"), Vec::<String>::new());
    std::fs::remove_dir_all(&dir).ok();
}

/// The same pad set down turned 30 degrees, its far end 0.1 mm from x's track: it comes up and the
/// move closes clean.
#[test]
fn a_track_too_near_a_hung_pad_turned_by_an_odd_angle_comes_up() {
    let x = [(10.0, 0.5), (7.552, 0.5), (7.552, 5.0), (10.0, 5.0)];
    let (dir, board) = hung_pad("hung-turned", &x);
    let out = dir.join("moved.kicad_pcb").to_str().unwrap().to_string();
    let (code, said) = astar(&["move", &board, "-o", &out, "--part", "T1", "--to", "5,3,30"]);
    assert_eq!(code, Some(0), "{}", said);
    let sc = scene(&out);
    assert!(gap_to(&sc, "T1.1", &x) < 0.2, "x's track as it was would stand too near: {}", gap_to(&sc, "T1.1", &x));
    assert_eq!(astar::io::scoot::pads_stand(&sc, "T1"), Vec::<String>::new());
    std::fs::remove_dir_all(&dir).ok();
}

/// A scene of P1 (net a, 0.6 mm square on the front at 5,5) and copper of w, whose class asks 0.4 mm.
fn wide_beside(copper: &str) -> Scene {
    let text = format!(
        r#"{{"version": 2, "stack": {{"copper": ["F.Cu", "B.Cu"]}}, "rules": {{"track": 0.2, "clearance": 0.2, "via": 0.6, "drill": 0.3, "edge": 0.1, "hole_clearance": 0.1}},
          "classes": [{{"name": "Wide", "clearance": 0.4}}], "outline": [{{"line": [0, 0, 10, 0]}}, {{"line": [10, 0, 10, 10]}}, {{"line": [10, 10, 0, 10]}}, {{"line": [0, 10, 0, 0]}}],
          "nets": [{{"name": "a"}}, {{"name": "w", "class": "Wide"}}],
          "pads": [{{"ref": "P1", "num": "1", "net": "a", "at": [5, 5], "shape": {{"poly": [[4.7, 4.7], [5.3, 4.7], [5.3, 5.3], [4.7, 5.3]]}}}}],
          "copper": {}}}"#,
        copper
    );
    Scene::parse(&text).unwrap()
}

/// How far past a pad's reach the lift round it goes is what the copper about it asks: a via of w 0.5
/// mm off asks 0.4; an arc of w whose middle passes 0.5 mm off, its ends far, asks 0.4; a track of w
/// on the back beside a pad on the front asks nothing of it, and the board's 0.2 holds.
#[test]
fn the_lift_round_a_pad_reaches_what_a_via_an_arc_and_only_its_own_layers_ask() {
    let corner = 0.3f64.hypot(0.3);
    let via = wide_beside(r#"{"vias": [{"net": "w", "at": [5, 5.7], "size": 0.4, "drill": 0.2}]}"#);
    assert_eq!(astar::io::scoot::asks_round(&via, 0, (5.0, 5.0), corner), 0.4);
    let arc = wide_beside(r#"{"tracks": [{"net": "w", "layer": "F.Cu", "width": 0.2, "path": [{"arc": [2, 6.0, 5, 5.6, 8, 6.0]}]}]}"#);
    assert_eq!(astar::io::scoot::asks_round(&arc, 0, (5.0, 5.0), corner), 0.4);
    let back = wide_beside(r#"{"tracks": [{"net": "w", "layer": "B.Cu", "width": 0.2, "path": [{"line": [2, 5.5, 8, 5.5]}]}]}"#);
    assert_eq!(astar::io::scoot::asks_round(&back, 0, (5.0, 5.0), corner), 0.2);
}

/// What is the same copper for a pad's old shortfall: a track of the same net, layer and width each of
/// whose pieces lies on one of the old track's, both its ends; nothing else.
#[test]
fn the_same_copper_is_the_same_net_layer_and_width_lying_on_it() {
    use astar::io::scoot::Near;
    let near = |net: u16, layer: usize, width: f64, piece: [f64; 4]| Near { pad: 0, net, to_pad: false, of: format!("{:?}", (net, layer, width, piece)), track: Some((layer, width, vec![piece])), gap: 0.1, line: String::new() };
    let was = near(1, 0, 0.2, [0.0, 0.0, 10.0, 0.0]);
    assert!(near(1, 0, 0.2, [2.0, 0.0, 5.0, 0.0]).same_copper(&was));
    assert!(!near(1, 1, 0.2, [2.0, 0.0, 5.0, 0.0]).same_copper(&was), "another layer");
    assert!(!near(1, 0, 0.25, [2.0, 0.0, 5.0, 0.0]).same_copper(&was), "another width");
    assert!(!near(2, 0, 0.2, [2.0, 0.0, 5.0, 0.0]).same_copper(&was), "another net");
    assert!(!near(1, 0, 0.2, [2.0, 1.0, 5.0, 0.0]).same_copper(&was), "its first end off the old track");
    assert!(!near(1, 0, 0.2, [2.0, 0.0, 5.0, 1.0]).same_copper(&was), "its second end off the old track");
}

/// A lift's reach is to copper. A track 0.6 mm wide whose middle line passes 0.7 mm from a place is
/// in a reach of 0.65 mm by its edge, and is cut where its copper leaves the reach; a track 0.2 mm
/// wide that passes 0.8 mm from a place is not in it.
#[test]
fn a_lift_reaches_a_track_by_its_copper() {
    let parts = [("W1", 2.0, 5.0, "w"), ("W2", 18.0, 5.0, "w"), ("T1", 2.0, 8.0, "t"), ("T2", 18.0, 8.0, "t")];
    let ways: [(&str, &[(f64, f64)]); 2] = [("w", &[(2.0, 5.0), (18.0, 5.0)]), ("t", &[(2.0, 8.0), (18.0, 8.0)])];
    let (dir, board) = pads_drawn("by-copper", &parts, &ways);
    let text = std::fs::read_to_string(&board).unwrap();
    let wide = text.replacen("(end 18 5)\n\t\t(width 0.2)", "(end 18 5)\n\t\t(width 0.6)", 1);
    assert_ne!(wide, text);
    std::fs::write(&board, wide).unwrap();
    let rd = astar::io::read(&board).unwrap();
    let sc = rd.to_scene().unwrap();
    let l = astar::io::scoot::lift_at(&rd, &sc, &[((10.0, 5.7), 0.65, u32::MAX, None, None), ((10.0, 8.8), 0.65, u32::MAX, None, None)], &[]).unwrap();
    assert_eq!((l.tracks, l.vias, l.nets.clone()), (1, 0, vec!["w".to_string()]));
    let out = dir.join("lifted.kicad_pcb");
    std::fs::write(&out, &l.text).unwrap();
    // (0.7 mm off the place, the middle line is the reach and half the track from it 0.6423 mm along)
    let half = (0.95f64 * 0.95 - 0.7 * 0.7).sqrt();
    let got = lines_on(&scene(out.to_str().unwrap()), 0);
    let want = [[2.0, 5.0, 10.0 - half, 5.0], [2.0, 8.0, 18.0, 8.0], [10.0 + half, 5.0, 18.0, 5.0]];
    assert!(got.len() == 3 && got.iter().zip(&want).all(|(a, b)| (0..4).all(|k| (a[k] - b[k]).abs() < 1e-4)), "{:?}", got);
    std::fs::remove_dir_all(&dir).ok();
}

/// A lift reaches an arc by its copper too, and lifts it whole: an arc 0.6 mm wide whose middle line
/// passes 0.7 mm from a place comes up in a reach of 0.65 mm; 1 mm off, it stays.
#[test]
fn a_lift_reaches_an_arc_by_its_copper() {
    let parts = [("W1", 2.0, 5.0, "w"), ("W2", 18.0, 5.0, "w")];
    let (dir, board) = pads_drawn("arc-by-copper", &parts, &[]);
    let text = std::fs::read_to_string(&board).unwrap();
    let arc = "\t(arc\n\t\t(start 2 5)\n\t\t(mid 10 6)\n\t\t(end 18 5)\n\t\t(width 0.6)\n\t\t(layer \"F.Cu\")\n\t\t(net \"w\")\n\t\t(uuid \"00000000-0000-4000-8000-000000003100\")\n\t)\n";
    std::fs::write(&board, format!("{}{})\n", &text[..text.len() - 2], arc)).unwrap();
    let rd = astar::io::read(&board).unwrap();
    let sc = rd.to_scene().unwrap();
    for (y, lifted) in [(6.7, 1), (7.0, 0)] {
        let l = astar::io::scoot::lift_at(&rd, &sc, &[((10.0, y), 0.65, u32::MAX, None, None)], &[]).unwrap();
        assert_eq!((l.tracks, l.vias), (lifted, 0), "the place 10,{}", y);
    }
    std::fs::remove_dir_all(&dir).ok();
}

/// A part of two pads 1.5 mm apart, each 0.6 mm square, at its place and angle on one side of the
/// board, a net each (`n`: where its ids begin). KiCad writes a footprint's children with the
/// footprint's angle in theirs, and a part on the back as one on the front but for its layers.
fn two_pads(r: &str, at: (f64, f64, f64), back: bool, nets: (&str, &str), n: usize) -> String {
    let id = |n: usize| format!("00000000-0000-4000-8000-{:012}", n);
    let side = if back { "B" } else { "F" };
    let place = if at.2 == 0.0 { format!("{} {}", at.0, at.1) } else { format!("{} {} {}", at.0, at.1, at.2) };
    let pin = |num: usize, x: f64, net: &str, n: usize| format!("\t\t(pad \"{}\" smd rect\n\t\t\t(at {} 0 {})\n\t\t\t(size 0.6 0.6)\n\t\t\t(layers \"{}.Cu\")\n\t\t\t(net \"{}\")\n\t\t\t(uuid \"{}\")\n\t\t)\n", num, x, at.2, side, net, id(n));
    format!(
        "\t(footprint \"t:two\"\n\t\t(layer \"{}.Cu\")\n\t\t(uuid \"{}\")\n\t\t(at {})\n\t\t(property \"Reference\" \"{}\"\n\t\t\t(at 0 -1 {})\n\t\t\t(layer \"{}.SilkS\")\n\t\t\t(uuid \"{}\")\n\t\t)\n{}{}\t)\n",
        side,
        id(n),
        place,
        r,
        at.2,
        side,
        id(n + 1),
        pin(1, 0.0, nets.0, n + 2),
        pin(2, 1.5, nets.1, n + 3)
    )
}

/// A rule area for a footprint to carry: no track and no via inside these points.
fn keep_out(pts: &str) -> String {
    format!("\t\t(zone\n\t\t\t(net 0)\n\t\t\t(net_name \"\")\n\t\t\t(layers \"F.Cu\" \"B.Cu\")\n\t\t\t(uuid \"00000000-0000-4000-8000-000000000700\")\n\t\t\t(name \"K\")\n\t\t\t(hatch edge 0.5)\n\t\t\t(connect_pads\n\t\t\t\t(clearance 0)\n\t\t\t)\n\t\t\t(min_thickness 0.25)\n\t\t\t(keepout\n\t\t\t\t(tracks not_allowed)\n\t\t\t\t(vias not_allowed)\n\t\t\t\t(pads allowed)\n\t\t\t\t(copperpour allowed)\n\t\t\t\t(footprints allowed)\n\t\t\t)\n\t\t\t(fill\n\t\t\t\t(thermal_gap 0.5)\n\t\t\t\t(thermal_bridge_width 0.5)\n\t\t\t)\n\t\t\t(polygon\n\t\t\t\t(pts\n\t\t\t\t\t{}\n\t\t\t\t)\n\t\t\t)\n\t\t)\n", pts)
}

/// The box round the one rule area a board carries, as the reader sees it.
fn rule_area(board: &str) -> (f64, f64, f64, f64) {
    let sc = scene(board);
    let k: Vec<_> = sc.keepouts.iter().filter(|k| !k.name.starts_with("tap ")).collect();
    assert_eq!(k.len(), 1, "{:?}", k.iter().map(|k| &k.name).collect::<Vec<_>>());
    let (xs, ys): (Vec<f64>, Vec<f64>) = k[0].poly.iter().copied().unzip();
    let r = |v: f64| (v * 1e6).round() / 1e6;
    (r(xs.iter().cloned().fold(f64::MAX, f64::min)), r(ys.iter().cloned().fold(f64::MAX, f64::min)), r(xs.iter().cloned().fold(f64::MIN, f64::max)), r(ys.iter().cloned().fold(f64::MIN, f64::max)))
}

/// A footprint that states its place both ways is one placed by `(at ...)`: the reader takes the `at`,
/// a rule area it carries is in board coordinates, and a move writes the `at` and the area's points
/// and leaves the transform as it stood.
#[test]
fn a_part_with_both_an_at_and_a_transform_is_moved_by_its_at() {
    use astar::io::scoot::{move_part, move_parts, Shift};
    let dir = std::env::temp_dir().join(format!("astar-scoot-both-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let bare = pads_board(&dir, &[("K1", 5.0, 5.0, "V"), ("T1", 15.0, 5.0, "V")]);
    let stray = "\t\t(transform\n\t\t\t(translate 9 9)\n\t\t\t(rotate 90)\n\t\t\t(scale 1 1)\n\t\t)\n";
    let text = std::fs::read_to_string(&bare).unwrap();
    assert_eq!(text.matches("\t\t(at 5 5)\n").count(), 1);
    let text = text.replacen("\t\t(at 5 5)\n", &format!("\t\t(at 5 5)\n{}", stray), 1);
    // (its rule area into K1, the first footprint: before the line that closes it)
    let k1 = text.find("\t(footprint").unwrap();
    let at = k1 + text[k1..].find("\t)\n\t(footprint").unwrap();
    std::fs::write(&bare, format!("{}{}{}", &text[..at], keep_out("(xy 4 6) (xy 6 6) (xy 6 7) (xy 4 7)"), &text[at..])).unwrap();
    let board = dir.join("routed.kicad_pcb").to_str().unwrap().to_string();
    let (code, said) = astar(&["route", &bare, "-o", &board]);
    assert_eq!(code, Some(0), "{}", said);
    let rd = astar::io::read(&board).unwrap();
    let sc = rd.to_scene().unwrap();
    assert_eq!(pad(&sc, "K1.1"), (5.0, 5.0));
    assert_eq!(rule_area(&board), (4.0, 6.0, 6.0, 7.0));
    let came = std::fs::read_to_string(&board).unwrap();
    let refs: Vec<String> = vec!["K1".into()];
    let written = |name: &str, text: &str, place: &str, k1: (f64, f64), area: (f64, f64, f64, f64)| {
        assert!(text.matches(place).count() == 1 && text.matches(stray).count() == 1, "{}: no {:?}, or the transform changed", name, place);
        let out = dir.join(format!("{}.kicad_pcb", name)).to_str().unwrap().to_string();
        std::fs::write(&out, text).unwrap();
        assert_eq!(pad(&scene(&out), "K1.1"), k1, "{}", name);
        assert_eq!(rule_area(&out), area, "{}", name);
    };
    let slid = move_parts(&rd, &sc, &refs, &Shift::By { by: (3.0, 1.0), turn: 0.0, about: None }).unwrap();
    written("slid", &slid.text, "\t\t(at 8 6)\n", (8.0, 6.0), (7.0, 7.0, 9.0, 8.0));
    let turned = move_parts(&rd, &sc, &refs, &Shift::By { by: (0.0, 0.0), turn: 90.0, about: None }).unwrap();
    written("turned", &turned.text, "\t\t(at 5 5 90)\n", (5.0, 5.0), (6.0, 4.0, 7.0, 6.0));
    let one = move_part(&rd, &sc, "K1", (0.0, -2.0)).unwrap();
    written("one", &one.text, "\t\t(at 5 3)\n", (5.0, 3.0), (4.0, 4.0, 6.0, 5.0));
    assert!(move_parts(&rd, &sc, &refs, &Shift::By { by: (0.0, 0.0), turn: 0.0, about: None }).unwrap().text == came);
    // the verb: the part where the `at` says, its track laid again, the transform as it stood
    let out = dir.join("moved.kicad_pcb").to_str().unwrap().to_string();
    let (code, said) = astar(&["move", &board, "-o", &out, "--part", "K1", "--by", "3,1"]);
    assert_eq!(code, Some(0), "{}", said);
    let moved = std::fs::read_to_string(&out).unwrap();
    assert!(moved.matches("\t\t(at 8 6)\n").count() == 1 && moved.matches(stray).count() == 1);
    assert_eq!(pad(&scene(&out), "K1.1"), (8.0, 6.0));
    assert_eq!(rule_area(&out), (7.0, 7.0, 9.0, 8.0));
    std::fs::remove_dir_all(&dir).ok();
}

/// A footprint whose `transform` has no `translate` has no place to move from. The reader sets it at
/// 0,0; a move of it is refused in the words of a part with no place, by each way a part is moved,
/// and no board is written. The part beside it, which has its place, moves.
#[test]
fn a_transform_with_no_place_is_refused() {
    use astar::io::scoot::{move_part, move_parts, Shift};
    let dir = std::env::temp_dir().join(format!("astar-scoot-house-noplace-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let bare = pads_board(&dir, &[("K1", 5.0, 5.0, "V"), ("T1", 15.0, 5.0, "V")]);
    let house = house_form(&std::fs::read_to_string(&bare).unwrap());
    let k1 = "\t\t(transform\n\t\t\t(translate 5 5)\n\t\t\t(rotate 0)\n\t\t\t(scale 1 1)\n\t\t)\n";
    assert_eq!(house.matches(k1).count(), 1);
    let board = dir.join("noplace.kicad_pcb").to_str().unwrap().to_string();
    std::fs::write(&board, house.replace(k1, "\t\t(transform\n\t\t\t(rotate 0)\n\t\t\t(scale 1 1)\n\t\t)\n")).unwrap();
    let rd = astar::io::read(&board).unwrap();
    let sc = rd.to_scene().unwrap();
    assert_eq!(pad(&sc, "K1.1"), (0.0, 0.0));
    let why = "K1 has no place on the board to move from";
    let refs: Vec<String> = vec!["K1".into()];
    for how in [Shift::By { by: (1.0, 0.0), turn: 0.0, about: None }, Shift::By { by: (0.0, 0.0), turn: 90.0, about: None }, Shift::To { at: (8.0, 6.0), rot: None }] {
        assert_eq!(move_parts(&rd, &sc, &refs, &how).err().as_deref(), Some(why), "{:?}", how);
    }
    assert_eq!(move_part(&rd, &sc, "K1", (1.0, 0.0)).err().as_deref(), Some(why));
    let calls: [&[&str]; 3] = [&["move", "--part", "K1", "--by", "1,0"], &["free", "--move", "K1", "--by", "1,0"], &["scoot", "--part", "K1", "--by", "1,0"]];
    for call in calls {
        let out = dir.join(format!("{}.kicad_pcb", call[0])).to_str().unwrap().to_string();
        let mut args = vec![call[0], board.as_str(), "-o", out.as_str()];
        args.extend_from_slice(&call[1..]);
        let (code, said) = astar(&args);
        assert!(code == Some(2) && said.contains(why) && !Path::new(&out).exists(), "astar {}: exit {:?}\n{}", call[0], code, said);
    }
    assert!(move_parts(&rd, &sc, &["T1".to_string()], &Shift::By { by: (0.0, 1.0), turn: 0.0, about: None }).is_ok());
    std::fs::remove_dir_all(&dir).ok();
}

/// A part placed by `transform` that stands turned and carries a rule area: turned again, turned back,
/// slid, and set to a place and an angle, its pads and its area go where the same call takes them on
/// the board placed by `(at ...)`, the two boards carry the same copper, and the area's points are
/// not written again. K1 stands at 5,5 turned 90 with its second pad 1.5 mm off its place, so the pad
/// shows which way a turn goes as the area does. Its area, 2 mm by 1 mm, is -1,1 to 1,2 in the
/// footprint's own coordinates and 6,4 to 7,6 on the board: a point x,y of a footprint at 90 degrees
/// stands y to the right of its place and x above it. (KiCad 10.99 writes a turned footprint's area
/// so: J10 of the 4x4 stands at 2.9,19.8456 turned 90, and the board's point 1.27,-0.635 is saved as
/// its 20.4806,-1.63.)
#[test]
fn a_turned_part_placed_by_transform_takes_its_rule_area_through_a_turn() {
    let dir = std::env::temp_dir().join(format!("astar-scoot-house-turned-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let bare = pads_board(&dir, &[("T1", 15.0, 5.0, "V"), ("T2", 15.0, 2.0, "W")]);
    let (on_board, own) = ("(xy 6 6) (xy 6 4) (xy 7 4) (xy 7 6)", "(xy -1 1) (xy 1 1) (xy 1 2) (xy -1 2)");
    let k1 = two_pads("K1", (5.0, 5.0, 90.0), false, ("V", "W"), 500);
    let k1 = format!("{}{}\t)\n", k1.strip_suffix("\t)\n").unwrap(), keep_out(on_board));
    let text = std::fs::read_to_string(&bare).unwrap();
    assert!(text.contains("\t(gr_line"));
    std::fs::write(&bare, text.replacen("\t(gr_line", &format!("{}\t(gr_line", k1), 1)).unwrap();
    let plain = dir.join("routed.kicad_pcb").to_str().unwrap().to_string();
    let (code, said) = astar(&["route", &bare, "-o", &plain]);
    assert_eq!(code, Some(0), "{}", said);
    let came = std::fs::read_to_string(&plain).unwrap();
    assert_eq!(came.matches(on_board).count(), 1);
    let board = dir.join("house.kicad_pcb").to_str().unwrap().to_string();
    std::fs::write(&board, house_form(&came).replace(on_board, own)).unwrap();
    let near = |a: (f64, f64), b: (f64, f64)| (a.0 - b.0).hypot(a.1 - b.1) < 1e-6;
    // the one board to the reader, in either form
    for b in [&plain, &board] {
        let sc = scene(b);
        assert!(near(pad(&sc, "K1.1"), (5.0, 5.0)) && near(pad(&sc, "K1.2"), (5.0, 3.5)), "{:?}", pad(&sc, "K1.2"));
        assert_eq!(rule_area(b), (6.0, 4.0, 7.0, 6.0));
    }
    // each call on both boards: K1's two pads, its area, and how its place is written in the house form
    let calls: [(&str, &[&str], [(f64, f64); 2], (f64, f64, f64, f64), &str); 6] = [
        ("turned", &["move", "--part", "K1", "--turn", "90"], [(5.0, 5.0), (3.5, 5.0)], (4.0, 3.0, 6.0, 4.0), "(translate 5 5)\n\t\t\t(rotate 180)\n"),
        ("back", &["move", "--part", "K1", "--turn", "-90"], [(5.0, 5.0), (6.5, 5.0)], (4.0, 6.0, 6.0, 7.0), "(translate 5 5)\n\t\t\t(rotate 0)\n"),
        ("both", &["move", "--part", "K1", "--by", "3,1", "--turn", "90"], [(8.0, 6.0), (6.5, 6.0)], (7.0, 4.0, 9.0, 5.0), "(translate 8 6)\n\t\t\t(rotate 180)\n"),
        ("set", &["move", "--part", "K1", "--to", "8,6,0"], [(8.0, 6.0), (9.5, 6.0)], (7.0, 7.0, 9.0, 8.0), "(translate 8 6)\n\t\t\t(rotate 0)\n"),
        ("slid", &["free", "--move", "K1", "--by", "0,-2"], [(5.0, 3.0), (5.0, 1.5)], (6.0, 2.0, 7.0, 4.0), "(translate 5 3)\n\t\t\t(rotate 90)\n"),
        ("nudged", &["scoot", "--part", "K1", "--by", "0,-0.5"], [(5.0, 4.5), (5.0, 3.0)], (6.0, 3.5, 7.0, 5.5), "(translate 5 4.5)\n\t\t\t(rotate 90)\n"),
    ];
    for (name, call, pads, area, seat) in calls {
        let mut copper = Vec::new();
        for (form, from) in [("at", &plain), ("house", &board)] {
            let out = dir.join(format!("{}-{}.kicad_pcb", name, form)).to_str().unwrap().to_string();
            let mut args = vec![call[0], from.as_str(), "-o", out.as_str()];
            args.extend_from_slice(&call[1..]);
            let (code, said) = astar(&args);
            assert_eq!(code, Some(0), "{} on the board placed by {}: {}", name, form, said);
            let sc = scene(&out);
            assert!(near(pad(&sc, "K1.1"), pads[0]) && near(pad(&sc, "K1.2"), pads[1]), "{} on the board placed by {}: K1 is at {:?} and {:?}", name, form, pad(&sc, "K1.1"), pad(&sc, "K1.2"));
            assert_eq!(rule_area(&out), area, "{} on the board placed by {}", name, form);
            copper.push(tracks(&sc, &[], false));
            if form == "house" {
                let t = std::fs::read_to_string(&out).unwrap();
                assert!(t.matches(own).count() == 1 && placed_by_at(&t).0 == 0, "{}: the area's points or the form changed", name);
                assert_eq!(t.matches(seat).count(), 1, "{}: K1's place is written {:?}", name, seats(&t).last());
            }
        }
        assert_eq!(copper[0], copper[1], "{}: the two forms carry two coppers", name);
    }
    std::fs::remove_dir_all(&dir).ok();
}

/// A part on the back of the board placed by `transform` is moved as one placed by `(at ...)`. KiCad
/// writes a place the same on either side of the board (`(scale 1 1)` on the back too), so the board
/// each call writes is the board the same call writes from `(at ...)`, but for where the footprints'
/// places stand. B1 is on the back at 6,6, its pads on B.Cu, each joined to a pad on the front.
#[test]
fn a_part_on_the_back_placed_by_transform_is_moved_as_one_placed_by_at() {
    let dir = std::env::temp_dir().join(format!("astar-scoot-house-back-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let bare = pads_board(&dir, &[("T1", 15.0, 4.0, "V"), ("T2", 15.0, 8.0, "W")]);
    let text = std::fs::read_to_string(&bare).unwrap();
    assert!(text.contains("\t(gr_line"));
    std::fs::write(&bare, text.replacen("\t(gr_line", &format!("{}\t(gr_line", two_pads("B1", (6.0, 6.0, 0.0), true, ("V", "W"), 500)), 1)).unwrap();
    let plain = dir.join("routed.kicad_pcb").to_str().unwrap().to_string();
    let (code, said) = astar(&["route", &bare, "-o", &plain]);
    assert_eq!(code, Some(0), "{}", said);
    assert!(said.contains("2 of 2 nets joined"), "{}", said);
    let board = dir.join("house.kicad_pcb").to_str().unwrap().to_string();
    std::fs::write(&board, house_form(&std::fs::read_to_string(&plain).unwrap())).unwrap();
    let near = |a: (f64, f64), b: (f64, f64)| (a.0 - b.0).hypot(a.1 - b.1) < 1e-6;
    let calls: [(&str, &[&str], [(f64, f64); 2]); 5] = [
        ("moved", &["move", "--part", "B1", "--by", "0.5,-0.25"], [(6.5, 5.75), (8.0, 5.75)]),
        ("turned", &["move", "--part", "B1", "--turn", "90"], [(6.0, 6.0), (6.0, 4.5)]),
        ("set", &["move", "--part", "B1", "--to", "9,7,-90"], [(9.0, 7.0), (9.0, 8.5)]),
        ("slid", &["free", "--move", "B1", "--by", "0,1"], [(6.0, 7.0), (7.5, 7.0)]),
        ("nudged", &["scoot", "--part", "B1", "--by", "0,-0.5"], [(6.0, 5.5), (7.5, 5.5)]),
    ];
    for (name, call, pads) in calls {
        let mut texts = Vec::new();
        for (form, from) in [("at", &plain), ("house", &board)] {
            let out = dir.join(format!("{}-{}.kicad_pcb", name, form)).to_str().unwrap().to_string();
            let mut args = vec![call[0], from.as_str(), "-o", out.as_str()];
            args.extend_from_slice(&call[1..]);
            let (code, said) = astar(&args);
            assert_eq!(code, Some(0), "{} on the board placed by {}: {}", name, form, said);
            let sc = scene(&out);
            assert!(near(pad(&sc, "B1.1"), pads[0]) && near(pad(&sc, "B1.2"), pads[1]), "{} on the board placed by {}: B1 is at {:?} and {:?}", name, form, pad(&sc, "B1.1"), pad(&sc, "B1.2"));
            // (on the back still)
            let b1: Vec<_> = sc.pads.iter().filter(|p| p.ref_ == "B1").collect();
            assert!(b1.len() == 2 && b1.iter().all(|p| p.back && !p.tht) && sc.parts.iter().any(|p| p.ref_ == "B1" && p.back), "{} on the board placed by {}: B1 is not on the back", name, form);
            texts.push(std::fs::read_to_string(&out).unwrap());
        }
        assert!(house_form(&texts[0]) == texts[1], "{}: the two forms are moved to two boards", name);
    }
    std::fs::remove_dir_all(&dir).ok();
}

/// A locked part is refused by `astar move` and by `astar free --move`, and no board is written. The
/// lock is the board file's own: a part with a hole, which the scene calls fixed as it does a locked
/// one, moves. K1 is locked as KiCad writes it; H1 has one through-hole pad.
#[test]
fn a_locked_part_is_refused_and_a_part_with_a_hole_moves() {
    let dir = std::env::temp_dir().join(format!("astar-scoot-locked-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let bare = pads_board(&dir, &[("K1", 5.0, 5.0, "V"), ("T1", 15.0, 5.0, "V"), ("T2", 15.0, 9.0, "W")]);
    let id = |n: usize| format!("00000000-0000-4000-8000-{:012}", n);
    let h1 = format!(
        "\t(footprint \"t:hole\"\n\t\t(layer \"F.Cu\")\n\t\t(uuid \"{}\")\n\t\t(at 5 9)\n\t\t(property \"Reference\" \"H1\"\n\t\t\t(at 0 -1.5 0)\n\t\t\t(layer \"F.SilkS\")\n\t\t\t(uuid \"{}\")\n\t\t)\n\t\t(pad \"1\" thru_hole circle\n\t\t\t(at 0 0)\n\t\t\t(size 1.6 1.6)\n\t\t\t(drill 0.8)\n\t\t\t(layers \"*.Cu\")\n\t\t\t(net \"W\")\n\t\t\t(uuid \"{}\")\n\t\t)\n\t)\n",
        id(500),
        id(501),
        id(502)
    );
    let text = std::fs::read_to_string(&bare).unwrap();
    let open = "\t(footprint \"t:pad\"\n\t\t(layer \"F.Cu\")\n";
    assert!(text.find(open) == text.find("\t(footprint") && text.contains("\t(gr_line"));
    let text = text.replacen(open, "\t(footprint \"t:pad\"\n\t\t(locked yes)\n\t\t(layer \"F.Cu\")\n", 1).replacen("\t(gr_line", &format!("{}\t(gr_line", h1), 1);
    std::fs::write(&bare, text).unwrap();
    let board = dir.join("routed.kicad_pcb").to_str().unwrap().to_string();
    let (code, said) = astar(&["route", &bare, "-o", &board]);
    assert_eq!(code, Some(0), "{}", said);
    let sc = scene(&board);
    let fixed = |r: &str| sc.parts.iter().find(|p| p.ref_ == r).unwrap().fixed;
    assert!(fixed("K1") && fixed("H1") && !fixed("T1"), "the scene calls the locked part and the part with a hole fixed");
    let calls: [&[&str]; 2] = [&["move", "--part", "K1", "--by", "1,0"], &["free", "--move", "K1", "--by", "1,0"]];
    for call in calls {
        let out = dir.join(format!("{}.kicad_pcb", call[0])).to_str().unwrap().to_string();
        let mut args = vec![call[0], board.as_str(), "-o", out.as_str()];
        args.extend_from_slice(&call[1..]);
        let (code, said) = astar(&args);
        assert!(code == Some(2) && said.contains("K1 is locked") && !Path::new(&out).exists(), "astar {}: exit {:?}\n{}", call[0], code, said);
    }
    // the part with a hole: moved, its net joined again
    let out = dir.join("holed.kicad_pcb").to_str().unwrap().to_string();
    let (code, said) = astar(&["move", &board, "-o", &out, "--part", "H1", "--by", "0.3,0"]);
    assert_eq!(code, Some(0), "{}", said);
    assert!(said.contains("astar: move: H1 moved"), "{}", said);
    assert_eq!(pad(&scene(&out), "H1.1"), (5.3, 9.0));
    let (code, said) = astar(&["route", &out, "-o", dir.join("whole.kicad_pcb").to_str().unwrap()]);
    assert_eq!(code, Some(0), "{}", said);
    assert!(said.contains("2 of 2 nets joined, 0.0 mm, 0 vias"), "{}", said);
    std::fs::remove_dir_all(&dir).ok();
}
