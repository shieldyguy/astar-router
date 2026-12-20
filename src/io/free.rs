//! Free: a pad the route leaves shut in gets the copper round it lifted and laid again.
//!
//! ```text
//! astar free IN.kicad_pcb -o OUT.kicad_pcb [--pin REF.NUM[,REF.NUM]] [--reach MM] [astar route's flags]
//! ```
//!
//! 1. The board is routed as it stands, and what that joins is kept. The pads it leaves unjoined are the
//!    pads to free (`--pin` names them instead, and nothing is routed first).
//! 2. Round each such pad the copper within a reach is lifted, whichever net's it is and whoever laid
//!    it (`scoot::lift_window`: a track is cut where it crosses the reach and its stump stays; a tap's
//!    run in its keep-out stays).
//! 3. That patch is routed again: the nets that lost copper and the pads' own nets find their ways
//!    together, by the route's own negotiation. No other net gets copper, and nothing outside the reach
//!    has changed.
//! 4. A pad still open gets a reach a millimetre longer, up to `--reach` (3); a pad the new copper shut
//!    in starts at one. The board with the fewest pads open is the one written; when lifting joined no
//!    more than the board as routed, that board is.
//! 5. A pad still open with 3 mm lifted round it wants room, not a route: its place is printed for
//!    `astar scoot`.

use super::cli::BoardRun;
use super::scene::Read;
use super::{copy_siblings, read};
use crate::{exit, Cfg, Routed, Scene};
use std::collections::BTreeMap;

/// What `astar free` is asked beside the route's own flags.
#[derive(Default)]
pub struct Ask {
    /// pads to free, `REF.NUM`; none: the pads the route leaves open
    pub pins: Vec<String>,
    /// the longest reach, mm
    pub reach: Option<f64>,
    /// a part moved first, by (dx, dy) mm: its pads are freed where they were and where they are
    pub moved: Option<(String, (f64, f64))>,
    /// nothing is written where a pad is left open (a scoot's way: the board whole, or as it was)
    pub whole_or_nothing: bool,
}

fn pad_name(sc: &Scene, p: usize) -> String {
    format!("{}.{}", sc.pads[p].ref_, sc.pads[p].num)
}

/// The pads a routed board leaves unjoined. A net with nothing joined gives all its pads: the one
/// counted as joined is as likely the one shut in.
fn open_pads(routed: &Routed) -> Vec<usize> {
    let r = &routed.router;
    let mut out = Vec::new();
    for j in &r.jobs {
        let all = &r.sc.nets[j.net as usize].pads;
        if !j.done {
            match j.pad {
                Some(p) => out.push(p),
                None => out.extend(all.iter().copied()),
            }
        } else if !j.open.is_empty() {
            if j.pad.is_none() && j.open.len() + 1 >= all.len() {
                out.extend(all.iter().copied());
            } else {
                out.extend(j.open.iter().copied());
            }
        }
    }
    out.sort();
    out.dedup();
    out
}

fn fail(what: &str) -> i32 {
    eprintln!("astar: {}", what);
    exit::BAD_INPUT
}

/// A board's text read as the board beside `path` is.
fn reread(text: String, path: &str) -> Result<(Read, Scene), String> {
    let file = std::path::Path::new(path).file_name().map_or(String::new(), |f| f.to_string_lossy().into_owned());
    let rd = super::project::Project::beside(path).and_then(|pro| super::scene::from_text(text, pro, &file))?;
    let sc = rd.to_scene().map_err(|e| e.to_string())?;
    Ok((rd, sc))
}

/// A routed board as text: the plan laid on the board it was made for.
fn laid(rd: &Read, routed: &Routed, seed: u64) -> Result<String, String> {
    let plan = crate::json::parse(&routed.plan()).map_err(|e| format!("the plan: {}", e))?;
    super::lay(rd, &plan, seed).map(|(text, _)| text)
}

/// `astar free`: see the module's words. Exit 0 every pad joined, 1 pads still open, 2 the input could
/// not be taken, 4 astar's own check found fault with what it wrote.
pub fn free_board(run: &BoardRun, cfg: &Cfg, ask: &Ask) -> i32 {
    let far = ask.reach.unwrap_or(3.0).max(1.0);
    let rd_in = match read(run.board) {
        Ok(rd) => rd,
        Err(e) => return fail(&e.to_string()),
    };
    let sc_in = match rd_in.to_scene() {
        Ok(sc) => sc,
        Err(e) => return fail(&format!("{}: {}", run.board, e)),
    };

    // what hung loose on the board as it came is the board's own, and no trim takes it
    let all_nets: Vec<String> = sc_in.nets.iter().map(|n| n.name.clone()).collect();
    let spare = super::scoot::loose_ends(&rd_in, &sc_in, &all_nets);
    // a part moved first: tracks stay where they were, and its pads are freed at both places
    let mut pins = ask.pins.clone();
    let mut was: Vec<(String, (f64, f64))> = Vec::new();
    let (rd_in, sc_in) = match &ask.moved {
        None => (rd_in, sc_in),
        Some((name, by)) => {
            let moved = match super::scoot::move_part(&rd_in, &sc_in, name, *by) {
                Ok(m) => m,
                Err(e) => return fail(&format!("free: {}", e)),
            };
            eprintln!("astar: free: {} moved by {},{} with {} via(s) in its pads; its {} pad(s) are freed where they were and where they are", name, by.0, by.1, moved.vias, moved.pads.len());
            for (pad, old, _) in &moved.pads {
                pins.push(pad.clone());
                was.push((pad.clone(), *old));
            }
            match reread(moved.text, run.board) {
                // (another part's pad cannot be lifted out of the way: said now, before anything is routed)
                Ok((_, sc)) if super::scoot::pads_stand(&sc, name).iter().any(|l| l.contains(" mm of pad ")) => {
                    for l in super::scoot::pads_stand(&sc, name).iter().filter(|l| l.contains(" mm of pad ")) {
                        eprintln!("{}", l);
                    }
                    eprintln!("astar: free: {} moved by {},{} stands on another part's pads: {} is not written", name, by.0, by.1, run.out);
                    return exit::OPEN;
                }
                Ok(x) => x,
                Err(e) => return fail(&format!("free: the board with {} moved: {}", name, e)),
            }
        }
    };
    pins.sort();
    pins.dedup();

    // the base: the board as routed (what that joins is kept), or as it came when the pads are named
    let mut reach: BTreeMap<usize, f64> = BTreeMap::new();
    let (base_text, was_open): (String, usize) = if pins.is_empty() {
        let routed = match crate::route(sc_in.clone(), cfg) {
            Ok(r) => r,
            Err(e) => return fail(&format!("{}: {}", run.board, e)),
        };
        let open = open_pads(&routed);
        eprintln!("astar: free: the board as routed leaves {} pad(s) open{}", open.len(), if open.is_empty() { String::new() } else { format!(": {}", open.iter().map(|&p| pad_name(&sc_in, p)).collect::<Vec<_>>().join(" ")) });
        reach.extend(open.iter().map(|&p| (p, 1.0)));
        match laid(&rd_in, &routed, run.seed) {
            Ok(t) => (t, open.len()),
            Err(e) => return fail(&format!("free: {}", e)),
        }
    } else {
        for name in &pins {
            match (0..sc_in.pads.len()).find(|&p| pad_name(&sc_in, p) == *name) {
                Some(p) => {
                    reach.insert(p, 1.0);
                }
                None => return fail(&format!("free: the board has no pad {}", name)),
            }
        }
        (rd_in.board.doc.text().to_string(), reach.len())
    };
    // (pads are the board's, and no round changes them: a pad's number is the same in every round)
    let (rd0, sc0) = match reread(base_text.clone(), run.board) {
        Ok(x) => x,
        Err(e) => return fail(&format!("free: the board as routed: {}", e)),
    };
    let at = |p: usize| (sc0.pads[p].x, sc0.pads[p].y);
    let was: Vec<(usize, (f64, f64))> = was.iter().filter_map(|(n, old)| (0..sc0.pads.len()).find(|&p| pad_name(&sc0, p) == *n).map(|p| (p, *old))).collect();

    struct Round {
        text: String,
        open: Vec<usize>,
        reach: BTreeMap<usize, f64>,
        lines: Vec<String>,
        faults: usize,
        pours: bool,
    }
    let mut best: Option<Round> = None;
    let mut tried: BTreeMap<usize, f64> = BTreeMap::new();
    for _ in 0..12 {
        if reach.is_empty() {
            break;
        }
        let mut windows: Vec<((f64, f64), f64)> = reach.iter().map(|(&p, &r)| (at(p), r)).collect();
        windows.extend(was.iter().filter_map(|(p, old)| reach.get(p).map(|&r| (*old, r))));
        let lifted = match super::scoot::lift_window(&rd0, &sc0, &windows) {
            Ok(l) => l,
            Err(e) => return fail(&format!("free: {}", e)),
        };
        let (rd, sc) = match reread(lifted.text, run.board) {
            Ok(x) => x,
            Err(e) => return fail(&format!("free: the board as lifted: {}", e)),
        };
        // only the patch is routed: the nets that lost copper and the nets of the pads to free
        let mut patch = cfg.clone();
        if patch.nets.is_empty() {
            let mut names: Vec<String> = lifted.nets.iter().cloned().chain(reach.keys().map(|&p| sc0.nets[sc0.pads[p].net as usize].name.clone())).collect();
            names.sort();
            names.dedup();
            patch.nets = names;
        }
        let routed = match crate::route(sc.clone(), &patch) {
            Ok(r) => r,
            Err(e) => return fail(&format!("free: the board as lifted: {}", e)),
        };
        for (&p, &r) in &reach {
            let t = tried.entry(p).or_insert(0.0);
            *t = t.max(r);
        }
        let open = open_pads(&routed);
        eprintln!("astar: free: {} pad(s) freed, {:.0} mm at most: {} pieces of track and {} vias of {} nets lifted and laid again: {} pad(s) open", reach.len(), reach.values().cloned().fold(0.0, f64::max), lifted.tracks, lifted.vias, lifted.nets.len(), open.len());
        // a pad still open reaches further; a pad newly shut in starts
        let mut next = reach.clone();
        for &p in &open {
            let r = next.entry(p).or_insert(0.0);
            *r = (*r + 1.0).min(far);
        }
        let grew = next != reach;
        if best.as_ref().map_or(open.len() < was_open || !ask.pins.is_empty(), |b| open.len() < b.open.len()) {
            let plan = routed.plan();
            let (said, faults) = crate::check::of_run(&rd.scene, &sc, &plan);
            // what the route did not come back to is a tail by KiCad's count, and goes; what hung loose
            // on the board as it came stays
            let text = laid(&rd, &routed, run.seed).and_then(|t| reread(t, run.board)).and_then(|(rd2, sc2)| super::scoot::trim_tails(&rd2, &sc2, &patch.nets, &spare));
            let (text, trimmed) = match text {
                Ok(t) => (t.text, (t.tracks, t.vias)),
                Err(e) => return fail(&format!("free: {}", e)),
            };
            let mut lines = routed.lines(cfg.verbose);
            lines.extend(said);
            if trimmed.0 + trimmed.1 > 0 {
                lines.push(format!("astar: free: {} pieces of track and {} vias the new copper did not come back to are taken off", trimmed.0, trimmed.1));
            }
            best = Some(Round { text, open: open.clone(), reach: reach.clone(), lines, faults, pours: sc.copper.zones.iter().any(|z| z.net != 0 && z.outline.len() >= 3) });
        }
        if open.is_empty() || !grew {
            break;
        }
        reach = next;
    }

    let (text, open, faults) = match &best {
        Some(b) => {
            for l in b.lines.iter().filter(|l| l.starts_with("astar: free:")) {
                eprintln!("{}", l);
            }
            // what was done, a line a pad
            for (&p, &r) in &b.reach {
                let one = super::scoot::lift_window(&rd0, &sc0, &[(at(p), r)]).ok();
                let (n, v, nets) = one.map_or((0, 0, String::new()), |l| (l.tracks, l.vias, l.nets.join(" ")));
                eprintln!(
                    "astar: free: {} ({}) at {:.2},{:.2}: within {:.0} mm, {} pieces of track and {} vias{}: {}",
                    pad_name(&sc0, p),
                    sc0.nets[sc0.pads[p].net as usize].name,
                    at(p).0,
                    at(p).1,
                    r,
                    n,
                    v,
                    if nets.is_empty() { String::new() } else { format!(" ({})", nets) },
                    if b.open.contains(&p) { "still open" } else { "joined" }
                );
            }
            if b.pours {
                eprintln!("astar: REFILL: {} has pours, and astar fills none: their fill is as the board came. Refill before the board is judged or made", run.out);
            }
            (b.text.clone(), b.open.clone(), b.faults)
        }
        None => {
            if was_open > 0 {
                eprintln!("astar: free: lifting joined no more than the board as routed: it is written as routed, nothing lifted");
            }
            (base_text, reach.keys().copied().collect(), 0)
        }
    };
    // the whole board routed once more as it now stands: a patch is routed with the other nets left out,
    // and what the board as a whole still wants (a piece left apart, a drop to a plane) is laid here
    let (text, open, faults) = if best.is_some() {
        let done = reread(text, run.board).and_then(|(rd, sc)| {
            let routed = crate::route(sc.clone(), cfg).map_err(|e| e.to_string())?;
            let (said, found) = crate::check::of_run(&rd.scene, &sc, &routed.plan());
            let text = laid(&rd, &routed, run.seed)?;
            Ok((text, open_pads(&routed), found, routed.lines(false), said))
        });
        match done {
            Ok((text, open2, found, lines, said)) => {
                for l in lines.iter().filter(|l| l.contains("nets joined") || l.starts_with("astar: open:")).chain(said.iter()) {
                    eprintln!("{}", l);
                }
                (text, open2, faults + found)
            }
            Err(e) => return fail(&format!("free: the board as freed: {}", e)),
        }
    } else {
        (text, open, faults)
    };
    // a part that moved must stand clear of what could not be lifted: another part's pad, copper kept
    if let Some((name, _)) = &ask.moved {
        let near = match reread(text.clone(), run.board) {
            Ok((_, sc)) => super::scoot::pads_stand(&sc, name),
            Err(e) => return fail(&format!("free: the board as freed: {}", e)),
        };
        if !near.is_empty() {
            for l in &near {
                eprintln!("{}", l);
            }
            eprintln!("astar: free: {} stands too near what stays where it was moved to: {} is not written", name, run.out);
            return exit::OPEN;
        }
    }
    if ask.whole_or_nothing && (!open.is_empty() || faults > 0) {
        for &p in &open {
            eprintln!("astar: free: {} at {:.2},{:.2} is still open with the copper up to {:.0} mm round it lifted", pad_name(&sc0, p), at(p).0, at(p).1, tried.get(&p).copied().unwrap_or(far));
        }
        return if faults > 0 { exit::FAULT } else { exit::OPEN };
    }
    if let Err(e) = std::fs::write(run.out, text).map_err(|e| format!("cannot write {}: {}", run.out, e)).and_then(|_| copy_siblings(run.board, run.out).map(|_| ())) {
        return fail(&e);
    }
    for &p in &open {
        eprintln!("astar: free: {} at {:.2},{:.2} is still open with the copper up to {:.0} mm round it lifted: more room is wanted there (a part or a track moved: astar scoot)", pad_name(&sc0, p), at(p).0, at(p).1, tried.get(&p).copied().unwrap_or(far));
    }
    eprintln!("astar: free: {} pad(s) were open, {} are", was_open, open.len());
    if faults > 0 {
        exit::FAULT
    } else if open.is_empty() {
        exit::WHOLE
    } else {
        exit::OPEN
    }
}
