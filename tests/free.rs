//! Free (`io::free`): the copper round a pad lifted and that patch routed again. The board is dock as
//! astar itself routes it.

use std::path::PathBuf;
use std::process::Command;

fn astar(args: &[&str]) -> (Option<i32>, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_astar")).args(args).output().unwrap();
    (out.status.code(), String::from_utf8_lossy(&out.stderr).to_string())
}

fn routed(name: &str) -> (PathBuf, String) {
    let dir = std::env::temp_dir().join(format!("astar-free-{}-{}", name, std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let board = dir.join("dock.kicad_pcb").to_str().unwrap().to_string();
    let (code, said) = astar(&["route", "corpus/boards/dock/dock.kicad_pcb", "-o", &board]);
    assert_eq!(code, Some(0), "{}", said);
    (dir, board)
}

/// Every net of the board is joined by the copper it has: a route of it lays nothing.
fn whole(dir: &PathBuf, board: &str) {
    let again = dir.join("again.kicad_pcb");
    let (code, said) = astar(&["route", board, "-o", again.to_str().unwrap()]);
    assert_eq!(code, Some(0), "{}", said);
    assert!(said.contains("28 of 28 nets joined, 0.0 mm, 0 vias"), "{}", said);
}

#[test]
fn a_board_with_no_pad_open_is_written_as_it_is_routed() {
    let (dir, board) = routed("none");
    let out = dir.join("out.kicad_pcb").to_str().unwrap().to_string();
    let (code, said) = astar(&["free", &board, "-o", &out]);
    assert_eq!(code, Some(0), "{}", said);
    assert!(said.contains("astar: free: the board as routed leaves 0 pad(s) open"), "{}", said);
    assert!(said.contains("astar: free: 0 pad(s) were open, 0 are"), "{}", said);
    assert_eq!(std::fs::read(&board).unwrap(), std::fs::read(&out).unwrap());
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn a_named_pad_has_the_copper_round_it_lifted_and_laid_again() {
    let (dir, board) = routed("pin");
    let out = dir.join("out.kicad_pcb").to_str().unwrap().to_string();
    let (code, said) = astar(&["free", &board, "-o", &out, "--pin", "C1.1"]);
    assert_eq!(code, Some(0), "{}", said);
    assert!(said.contains("astar: free: 1 pad(s) freed, 1 mm at most:"), "{}", said);
    assert!(said.contains("astar: free: C1.1 ("), "{}", said);
    assert!(said.contains("astar: free: 1 pad(s) were open, 0 are"), "{}", said);
    assert_ne!(std::fs::read(&board).unwrap(), std::fs::read(&out).unwrap());
    whole(&dir, &out);
    // the same board and the same pad give the same board
    let twice = dir.join("twice.kicad_pcb").to_str().unwrap().to_string();
    assert_eq!(astar(&["free", &board, "-o", &twice, "--pin", "C1.1"]).0, Some(0));
    assert_eq!(std::fs::read(&out).unwrap(), std::fs::read(&twice).unwrap());
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn a_pad_the_board_does_not_have_is_refused() {
    let (dir, board) = routed("nopad");
    let out = dir.join("out.kicad_pcb").to_str().unwrap().to_string();
    let (code, said) = astar(&["free", &board, "-o", &out, "--pin", "ZZ9.1"]);
    assert_eq!(code, Some(2), "{}", said);
    assert!(said.contains("the board has no pad ZZ9.1"), "{}", said);
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn a_part_moved_has_its_pads_freed_where_they_were_and_where_they_are() {
    let (dir, board) = routed("move");
    let out = dir.join("out.kicad_pcb").to_str().unwrap().to_string();
    let (code, said) = astar(&["free", &board, "-o", &out, "--move", "C1", "--by", "0.3,0"]);
    assert_eq!(code, Some(0), "{}", said);
    assert!(said.contains("astar: free: C1 moved by 0.3,0"), "{}", said);
    assert!(said.contains("pad(s) were open, 0 are"), "{}", said);
    whole(&dir, &out);
    // a part the board lacks, and a move with no step, are refused
    assert_eq!(astar(&["free", &board, "-o", &out, "--move", "ZZ9", "--by", "0.3,0"]).0, Some(2));
    assert_eq!(astar(&["free", &board, "-o", &out, "--move", "C1"]).0, Some(2));
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn a_part_scoot_that_is_refused_as_it_is_moves_the_part_and_frees_round_it() {
    let (dir, board) = routed("scoot");
    let out = dir.join("out.kicad_pcb").to_str().unwrap().to_string();
    let (code, said) = astar(&["scoot", &board, "-o", &out, "--part", "U1", "--by", "0.5,0"]);
    assert_eq!(code, Some(0), "{}", said);
    assert!(said.contains("astar: scoot: U1 could not move as it is"), "{}", said);
    assert!(said.contains("astar: scoot: U1 moved 0.5, 0 mm, with the copper round it laid again"), "{}", said);
    whole(&dir, &out);
    std::fs::remove_dir_all(&dir).ok();
}
