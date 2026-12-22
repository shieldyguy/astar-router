//! Free: a pad the route leaves shut in gets the copper round it lifted and laid again.
//!
//! ```text
//! astar free IN.kicad_pcb -o OUT.kicad_pcb [--pin REF.NUM[,REF.NUM]] [--reach MM] [astar route's flags]
//! ```
//!
//! 1. The board is routed as it stands, the once (`Cfg::once`), and what that joins is kept. The pads it leaves unjoined are the
//!    pads to free (`--pin` names them instead, and nothing is routed first).
//! 2. Round each such pad the copper within a reach is lifted, whichever net's it is and whoever laid
//!    it (`scoot::lift_window`: a track is cut where it crosses the reach and its stump stays; a tap's
//!    run in its keep-out stays).
//! 3. That patch is routed again: the nets that lost copper and the pads' own nets find their ways
//!    together, by the route's own negotiation. No other net gets copper, and nothing outside the reach
//!    has changed.
//! 4. The first reach is 2 mm. A pad still open gets a millimetre more, up to `--reach` (3). A pad open
//!    that was not freed: where its net lost copper to a pad that was, that one reaches further (the net
//!    is open there, not at the far pad the route names); a pad the new copper shut in starts at 2. The board with the fewest pads open is the one written; when lifting joined no
//!    more than the board as routed, that board is.
//!    Where the pads are named (`--pin`, `--move`) the board is taken as it is: a net the route would
//!    count as apart on the board as it came (a pour KiCad fills can join what the route's model of the
//!    fill does not) keeps its copper and is not laid again, since laid again it is wired whole, across
//!    the board; a freed pad's own net is laid all the same, and the run says so. No net that lost no
//!    copper gets any.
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
    /// `astar move`: these parts moved as one, and the copper round their pads laid again, the once
    pub shift: Option<(Vec<String>, super::scoot::Shift)>,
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

/// `astar move`: parts moved as one body, and the copper round their pads laid again, in one pass.
///
/// The parts go where they are told (`scoot::move_parts`), with the vias in their pads. The copper
/// within `reach` mm of each of their pads, where it was and where it is, is lifted (`scoot::lift_window`),
/// and the nets that lost copper and the pads' own nets are routed, the rest of the board as it lies.
/// A net that loses copper is lifted whole unless it has a pour. One route, the once: no second reach,
/// no route of the whole board after.
/// Nothing is written where a moved pad stands on another part's pad, a pad is left open, what moved
/// stands too near what stayed, or astar's check finds fault: exit 1 (4 for the check), and the lines
/// say which. `--plan` gets the patch's plan, the stated pairs' rows in it.
pub fn move_board(run: &BoardRun, cfg: &Cfg, parts: &[String], how: &super::scoot::Shift, reach: Option<f64>) -> i32 {
    let reach = reach.unwrap_or(2.0);
    let t0 = std::time::Instant::now();
    let tick = |what: &str| {
        if cfg.verbose {
            eprintln!("astar: move: {:7.2} s: {}", t0.elapsed().as_secs_f64(), what);
        }
    };
    let names = parts.join(" ");
    let rd_in = match read(run.board) {
        Ok(rd) => rd,
        Err(e) => return fail(&e.to_string()),
    };
    let sc_in = match rd_in.to_scene() {
        Ok(sc) => sc,
        Err(e) => return fail(&format!("{}: {}", run.board, e)),
    };
    tick("the board read");
    let moved = match super::scoot::move_parts(&rd_in, &sc_in, parts, how) {
        Ok(m) => m,
        Err(e) => return fail(&format!("move: {}", e)),
    };
    let (rd0, sc0) = match reread(moved.text, run.board) {
        Ok(x) => x,
        Err(e) => return fail(&format!("move: the board with {} moved: {}", names, e)),
    };
    let on_pads: Vec<String> = parts.iter().flat_map(|n| super::scoot::pads_stand(&sc0, n)).filter(|l| l.contains(" mm of pad ")).collect();
    if !on_pads.is_empty() {
        for l in &on_pads {
            eprintln!("{}", l);
        }
        eprintln!("astar: move: {} would stand on another part's pads there: {} is not written", names, run.out);
        return exit::OPEN;
    }
    tick("the parts moved and the board read again");
    let windows: Vec<((f64, f64), f64)> = moved.pads.iter().flat_map(|(_, old, new)| [(*old, reach), (*new, reach)]).collect();
    let mut lifted = match super::scoot::lift_window(&rd0, &sc0, &windows) {
        Ok(l) => l,
        Err(e) => return fail(&format!("move: {}", e)),
    };
    // A track cut at the window's edge would be held there, and what the patch can lay would turn on where
    // the cut fell. So a net that loses copper is lifted whole and laid as the route lays a net, a pair as
    // a pair; a net with a pour keeps what lies outside the window, since its pour joins it there.
    let whole: Vec<String> = lifted.nets.iter().filter(|n| sc0.nets.iter().position(|m| m.name == **n).map_or(false, |k| !sc0.copper.zones.iter().any(|z| z.net as usize == k))).cloned().collect();
    if !whole.is_empty() {
        let spare: Vec<String> = sc0.nets.iter().map(|n| n.name.clone()).filter(|n| !whole.contains(n)).collect();
        let all = reread(lifted.text.clone(), run.board).and_then(|(rd1, sc1)| super::scoot::lift_window_sparing(&rd1, &sc1, &[((0.0, 0.0), 1e9)], &spare));
        match all {
            Ok(l) => {
                lifted.text = l.text;
                lifted.tracks += l.tracks;
                lifted.vias += l.vias;
            }
            Err(e) => return fail(&format!("move: {}", e)),
        }
    }
    let mut nets: Vec<String> = lifted.nets.iter().cloned().chain(sc0.pads.iter().filter(|p| p.net != 0 && parts.iter().any(|n| *n == p.ref_)).map(|p| sc0.nets[p.net as usize].name.clone())).collect();
    nets.sort();
    nets.dedup();
    tick("lifted");
    // (what hung loose on these nets as the board came is the board's own, and no trim takes it)
    let spare = super::scoot::loose_ends(&rd_in, &sc_in, &nets);
    tick("loose ends");
    let (rd, sc) = match reread(lifted.text, run.board) {
        Ok(x) => x,
        Err(e) => return fail(&format!("move: the board as lifted: {}", e)),
    };
    tick("the lifted board read");
    let mut patch = cfg.clone();
    patch.nets = nets.clone();
    patch.except = Vec::new();
    // (routed the once: a patch that does not close is said, and nothing wider is tried)
    patch.once = true;
    let routed = match crate::route(sc.clone(), &patch) {
        Ok(r) => r,
        Err(e) => return fail(&format!("move: the board as lifted: {}", e)),
    };
    tick("the patch routed");
    // (the board as it came, read by the same route for the same nets: which stated pairs had their track)
    let had = crate::route(sc_in.clone(), &patch).map(|r| pair_tracks(&r.plan())).unwrap_or_default();
    tick("the pairs the board came with read");
    let open = open_pads(&routed);
    let plan = routed.plan();
    let (said, faults) = crate::check::of_run(&rd.scene, &sc, &plan);
    tick("checked");
    let done = laid(&rd, &routed, run.seed).and_then(|t| { tick("laid"); reread(t, run.board) }).and_then(|(rd2, sc2)| { tick("read"); super::scoot::trim_tails(&rd2, &sc2, &nets, &spare) }).and_then(|t| { tick("trimmed"); reread(t.text.clone(), run.board).map(|(_, sc3)| (t.text, sc3)) });
    let (text, sc3) = match done {
        Ok(x) => x,
        Err(e) => return fail(&format!("move: {}", e)),
    };
    tick("checked, laid, trimmed");
    for l in routed.lines(cfg.verbose).iter().filter(|l| l.contains("nets joined") || l.starts_with("astar: open:") || l.starts_with("astar: bypass:")).chain(said.iter()) {
        eprintln!("{}", l);
    }
    let near: Vec<String> = parts.iter().flat_map(|n| super::scoot::pads_stand(&sc3, n)).collect();
    let what = format!("{} moved: {} pieces of track and {} vias of {} nets with copper within {} mm of its pads lifted and laid again, a net with no pour whole ({})", names, lifted.tracks, lifted.vias, nets.len(), reach, nets.join(" "));
    if !open.is_empty() || !near.is_empty() || faults > 0 {
        for l in &near {
            eprintln!("{}", l);
        }
        for &p in &open {
            eprintln!("astar: move: {} at {:.2},{:.2} is left open", pad_name(&sc, p), sc.pads[p].x, sc.pads[p].y);
        }
        eprintln!("astar: move: {}; {} pad(s) open{}: {} is not written; {:.2} s", what, open.len(), if near.is_empty() { "" } else { ", and what moved stands too near what stayed" }, run.out, t0.elapsed().as_secs_f64());
        return if faults > 0 { exit::FAULT } else { exit::OPEN };
    }
    // each net laid again, as it was and as it is: the caller's evidence of what the move did
    let has = pair_tracks(&plan);
    let none: Vec<String> = Vec::new();
    let (mut all0, mut all1) = ((0.0, 0), (0.0, 0));
    for n in &nets {
        let ((mm0, v0), (mm1, v1)) = (copper_of(&sc_in, n), copper_of(&sc3, n));
        all0 = (all0.0 + mm0, all0.1 + v0);
        all1 = (all1.0 + mm1, all1.1 + v1);
        let (p0, p1) = (had.get(n).unwrap_or(&none), has.get(n).unwrap_or(&none));
        let lost: Vec<&String> = p0.iter().filter(|x| !p1.contains(x)).collect();
        let won: Vec<&String> = p1.iter().filter(|x| !p0.contains(x)).collect();
        let pairs = if p0.is_empty() && p1.is_empty() {
            String::new()
        } else {
            format!("; {} of its stated pairs with a track, {} before{}{}", p1.len(), p0.len(), if lost.is_empty() { String::new() } else { format!(", lost: {}", lost.iter().map(|x| x.as_str()).collect::<Vec<_>>().join(" ")) }, if won.is_empty() { String::new() } else { format!(", new: {}", won.iter().map(|x| x.as_str()).collect::<Vec<_>>().join(" ")) })
        };
        eprintln!("astar: move: {}: {:.1} mm and {} via(s) before, {:.1} mm and {} after{}", n, mm0, v0, mm1, v1, pairs);
    }
    eprintln!("astar: move: these {} nets together: {:.1} mm and {} via(s) before, {:.1} mm and {} after", nets.len(), all0.0, all0.1, all1.0, all1.1);
    for l in routed.lines(true).iter().filter(|l| l.starts_with("astar: pair:")) {
        eprintln!("{}", l);
    }
    if let Some(p) = run.plan {
        if let Err(e) = std::fs::write(p, &plan) {
            return fail(&format!("cannot write {}: {}", p, e));
        }
    }
    if let Err(e) = std::fs::write(run.out, text).map_err(|e| format!("cannot write {}: {}", run.out, e)).and_then(|_| copy_siblings(run.board, run.out).map(|_| ())) {
        return fail(&e);
    }
    if sc.copper.zones.iter().any(|z| z.net != 0 && z.outline.len() >= 3) {
        eprintln!("astar: REFILL: {} has pours, and astar fills none: their fill is as the board came. Refill before the board is judged or made", run.out);
    }
    eprintln!("astar: move: {}; {:.2} s", what, t0.elapsed().as_secs_f64());
    exit::WHOLE
}

/// A net's copper on a board: mm of track and its vias.
fn copper_of(sc: &Scene, name: &str) -> (f64, usize) {
    let Some(k) = sc.nets.iter().position(|n| n.name == name) else { return (0.0, 0) };
    let piece = |p: &crate::scene::PathPiece| match p {
        crate::scene::PathPiece::Line(a) => (a[2] - a[0]).hypot(a[3] - a[1]),
        // (start, middle, end: the arc as its two chords' arcs on the circle through the three)
        crate::scene::PathPiece::Arc(a) => {
            let d = 2.0 * (a[0] * (a[3] - a[5]) + a[2] * (a[5] - a[1]) + a[4] * (a[1] - a[3]));
            if d.abs() < 1e-12 {
                return (a[4] - a[0]).hypot(a[5] - a[1]);
            }
            let sq = |i: usize| a[i] * a[i] + a[i + 1] * a[i + 1];
            let (ux, uy) = ((sq(0) * (a[3] - a[5]) + sq(2) * (a[5] - a[1]) + sq(4) * (a[1] - a[3])) / d, (sq(0) * (a[4] - a[2]) + sq(2) * (a[0] - a[4]) + sq(4) * (a[2] - a[0])) / d);
            let r = (a[0] - ux).hypot(a[1] - uy);
            let half = |c: f64| (c / 2.0 / r).min(1.0).asin();
            2.0 * r * (half((a[2] - a[0]).hypot(a[3] - a[1])) + half((a[4] - a[2]).hypot(a[5] - a[3])))
        }
    };
    (sc.copper.tracks.iter().filter(|t| t.net as usize == k && !t.drawn).map(|t| t.path.iter().map(piece).sum::<f64>()).sum(), sc.copper.vias.iter().filter(|v| v.net as usize == k).count())
}

/// The stated pairs of a plan that have their track, by net: "CAP=PIN".
fn pair_tracks(plan: &str) -> std::collections::BTreeMap<String, Vec<String>> {
    let mut out: std::collections::BTreeMap<String, Vec<String>> = Default::default();
    if let Ok(j) = crate::json::parse(plan) {
        for r in j.get("bypass").arr().iter().filter(|r| r.get("laid").b()) {
            if let (Some(n), Some(c), Some(p)) = (r.get("net").s(), r.get("cap").s(), r.get("pin").s()) {
                out.entry(n.to_string()).or_default().push(format!("{}={}", c, p));
            }
        }
    }
    out
}

/// `astar free`: see the module's words. Exit 0 every pad joined, 1 pads still open, 2 the input could
/// not be taken, 4 astar's own check found fault with what it wrote.
pub fn free_board(run: &BoardRun, cfg: &Cfg, ask: &Ask) -> i32 {
    if let Some((parts, how)) = &ask.shift {
        return move_board(run, cfg, parts, how, ask.reach);
    }
    let far = ask.reach.unwrap_or(3.0).max(1.0);
    // (the first lift is 2 mm: on the audio board 1 mm freed no pad, and a round that frees none is the dear one)
    let near = far.min(2.0);
    let t0 = std::time::Instant::now();
    let tick = |what: &str| {
        if cfg.verbose {
            eprintln!("astar: free: {:7.2} s: {}", t0.elapsed().as_secs_f64(), what);
        }
    };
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
    tick("the board read");
    let spare = super::scoot::loose_ends(&rd_in, &sc_in, &all_nets);
    tick("its loose ends taken");
    // (the board before any part moved: what was joined on it as it came is asked of this one)
    let sc_came = sc_in.clone();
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
        // (routed the once: what it leaves open is lifted round, and the board is routed whole at the end)
        let mut first = cfg.clone();
        first.once = true;
        let routed = match crate::route(sc_in.clone(), &first) {
            Ok(r) => r,
            Err(e) => return fail(&format!("{}: {}", run.board, e)),
        };
        tick("the board routed");
        let open = open_pads(&routed);
        eprintln!("astar: free: the board as routed leaves {} pad(s) open{}", open.len(), if open.is_empty() { String::new() } else { format!(": {}", open.iter().map(|&p| pad_name(&sc_in, p)).collect::<Vec<_>>().join(" ")) });
        reach.extend(open.iter().map(|&p| (p, near)));
        match laid(&rd_in, &routed, run.seed) {
            Ok(t) => (t, open.len()),
            Err(e) => return fail(&format!("free: {}", e)),
        }
    } else {
        for name in &pins {
            match (0..sc_in.pads.len()).find(|&p| pad_name(&sc_in, p) == *name) {
                Some(p) => {
                    reach.insert(p, near);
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
    tick("the base laid and read");
    let at = |p: usize| (sc0.pads[p].x, sc0.pads[p].y);
    let was: Vec<(usize, (f64, f64))> = was.iter().filter_map(|(n, old)| (0..sc0.pads.len()).find(|&p| pad_name(&sc0, p) == *n).map(|p| (p, *old))).collect();

    struct Round {
        rd: Read,
        sc: Scene,
        routed: Routed,
        nets: Vec<String>,
        open: Vec<usize>,
        reach: BTreeMap<usize, f64>,
        left: Vec<String>,
        whole: Vec<String>,
    }
    // per net, when the pads are named: was it apart on the board as it came, by the route's own count
    // (a route of it would lay copper)? A pour KiCad fills can join what the route's model of the fill
    // does not, and such a net laid again is wired whole, across the board
    let mut apart: BTreeMap<String, bool> = BTreeMap::new();
    // the places a pad is freed at: where it is, and where it was when its part moved
    let places = |p: usize, r: f64| -> Vec<((f64, f64), f64)> { std::iter::once((at(p), r)).chain(was.iter().filter(|(q, _)| *q == p).map(|(_, old)| (*old, r))).collect() };
    let mut best: Option<Round> = None;
    let mut tried: BTreeMap<usize, f64> = BTreeMap::new();
    // (a round whose pads can reach further is routed the once: what stays open is lifted wider, which
    // is this command's own answer to it; at the full reach the route tries all it knows)
    let mut all = false;
    for _ in 0..12 {
        if reach.is_empty() {
            break;
        }
        let windows: Vec<((f64, f64), f64)> = reach.iter().flat_map(|(&p, &r)| places(p, r)).collect();
        let mut lifted = match super::scoot::lift_window(&rd0, &sc0, &windows) {
            Ok(l) => l,
            Err(e) => return fail(&format!("free: {}", e)),
        };
        let own: Vec<String> = reach.keys().map(|&p| sc0.nets[sc0.pads[p].net as usize].name.clone()).collect();
        let (mut left, mut whole): (Vec<String>, Vec<String>) = (Vec::new(), Vec::new());
        if !pins.is_empty() {
            let mut ask_of: Vec<String> = lifted.nets.iter().chain(own.iter()).filter(|n| !apart.contains_key(*n)).cloned().collect();
            ask_of.sort();
            ask_of.dedup();
            if !ask_of.is_empty() {
                let mut probe = cfg.clone();
                probe.nets = ask_of.clone();
                probe.except = Vec::new();
                probe.once = true;
                let came = match crate::route(sc_came.clone(), &probe) {
                    Ok(r) => r,
                    Err(e) => return fail(&format!("{}: {}", run.board, e)),
                };
                let r = &came.router;
                for n in ask_of {
                    let a = r.jobs.iter().any(|j| r.sc.nets[j.net as usize].name == n && !(j.done && j.open.is_empty() && j.tracks.is_empty() && j.vias.is_empty()));
                    apart.insert(n, a);
                }
            }
            // a net that was apart keeps its copper, and is not laid again; a freed pad's own net must be
            left = lifted.nets.iter().filter(|n| apart[*n] && !own.contains(n)).cloned().collect();
            // (said of a moved part's pad; a pad named by --pin is one the run was asked to join)
            let named: Vec<&String> = reach.keys().filter(|&&p| ask.pins.contains(&pad_name(&sc0, p))).map(|&p| &sc0.nets[sc0.pads[p].net as usize].name).collect();
            whole = own.iter().filter(|n| apart[*n] && !named.contains(n)).cloned().collect();
            whole.sort();
            whole.dedup();
            if !left.is_empty() {
                lifted = match super::scoot::lift_window_sparing(&rd0, &sc0, &windows, &left) {
                    Ok(l) => l,
                    Err(e) => return fail(&format!("free: {}", e)),
                };
            }
        }
        tick("lifted");
        let (rd, sc) = match reread(lifted.text, run.board) {
            Ok(x) => x,
            Err(e) => return fail(&format!("free: the board as lifted: {}", e)),
        };
        tick("the lifted board read");
        // only the patch is routed: the nets that lost copper and the nets of the pads to free
        // (whatever nets the run was asked for: a net that lost copper is laid again)
        let mut patch = cfg.clone();
        let mut names: Vec<String> = lifted.nets.iter().cloned().chain(own.iter().cloned()).collect();
        names.sort();
        names.dedup();
        patch.nets = names;
        patch.except = Vec::new();
        patch.once = !all;
        let routed = match crate::route(sc.clone(), &patch) {
            Ok(r) => r,
            Err(e) => return fail(&format!("free: the board as lifted: {}", e)),
        };
        tick("the patch routed");
        for (&p, &r) in &reach {
            let t = tried.entry(p).or_insert(0.0);
            *t = t.max(r);
        }
        let open = open_pads(&routed);
        eprintln!("astar: free: {} pad(s) freed, {:.0} mm at most: {} pieces of track and {} vias of {} nets lifted and laid again: {} pad(s) open", reach.len(), reach.values().cloned().fold(0.0, f64::max), lifted.tracks, lifted.vias, lifted.nets.len(), open.len());
        // a pad still open reaches further. A pad open that was not freed: where its net lost copper
        // to a pad that was, the net is open there and not at this pad, and that one reaches further;
        // a pad the new copper shut in starts
        let mut next = reach.clone();
        for &p in &open {
            if let Some(r) = next.get_mut(&p) {
                *r = (reach[&p] + 1.0).min(far);
                continue;
            }
            let net = &sc0.nets[sc0.pads[p].net as usize].name;
            let mut lost = false;
            if lifted.nets.contains(net) {
                for (&q, &r) in &reach {
                    if super::scoot::lift_window_sparing(&rd0, &sc0, &places(q, r), &left).map_or(false, |l| l.nets.contains(net)) {
                        lost = true;
                        *next.get_mut(&q).unwrap() = (r + 1.0).min(far);
                    }
                }
            }
            if !lost {
                next.insert(p, near);
            }
        }
        let grew = next != reach;
        if best.as_ref().map_or(open.len() < was_open, |b| open.len() < b.open.len()) {
            best = Some(Round { rd, sc, routed, nets: patch.nets.clone(), open: open.clone(), reach: reach.clone(), left, whole });
        }
        if open.is_empty() {
            break;
        }
        if !grew {
            if all {
                break;
            }
            all = true;
            continue;
        }
        reach = next;
    }
    // the round kept is checked, laid and trimmed: what the route did not come back to is a tail by
    // KiCad's count, and goes; what hung loose on the board as it came stays
    struct Kept {
        text: String,
        open: Vec<usize>,
        reach: BTreeMap<usize, f64>,
        lines: Vec<String>,
        faults: usize,
        pours: bool,
        nets: Vec<String>,
        left: Vec<String>,
        whole: Vec<String>,
    }
    let best: Option<Kept> = match best {
        None => None,
        Some(b) => {
            let (said, faults) = crate::check::of_run(&b.rd.scene, &b.sc, &b.routed.plan());
            let text = laid(&b.rd, &b.routed, run.seed).and_then(|t| reread(t, run.board)).and_then(|(rd2, sc2)| super::scoot::trim_tails(&rd2, &sc2, &b.nets, &spare));
            let (text, trimmed) = match text {
                Ok(t) => (t.text, (t.tracks, t.vias)),
                Err(e) => return fail(&format!("free: {}", e)),
            };
            tick("checked, laid, trimmed");
            let mut lines = b.routed.lines(cfg.verbose);
            lines.extend(said);
            if trimmed.0 + trimmed.1 > 0 {
                lines.push(format!("astar: free: {} pieces of track and {} vias the new copper did not come back to are taken off", trimmed.0, trimmed.1));
            }
            Some(Kept { text, open: b.open, reach: b.reach, lines, faults, pours: b.sc.copper.zones.iter().any(|z| z.net != 0 && z.outline.len() >= 3), nets: b.nets, left: b.left, whole: b.whole })
        }
    };

    let (text, open, faults) = match &best {
        Some(b) => {
            for l in b.lines.iter().filter(|l| l.starts_with("astar: free:")) {
                eprintln!("{}", l);
            }
            // what was done, a line a pad
            for (&p, &r) in &b.reach {
                let one = super::scoot::lift_window_sparing(&rd0, &sc0, &[(at(p), r)], &b.left).ok();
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
            for n in &b.left {
                eprintln!("astar: free: {} is left where it lies, in the way or not: by astar's count it was not all joined on the board as it came (a pour KiCad fills may join it), and laid again it would be wired whole, across the board", n);
            }
            for n in &b.whole {
                eprintln!("astar: free: {} is a freed pad's net and was not all joined on the board as it came, by astar's count (a pour KiCad fills may join it): it is wired whole, and may have copper far from the pad that it did not need", n);
            }
            if b.pours {
                eprintln!("astar: REFILL: {} has pours, and astar fills none: their fill is as the board came. Refill before the board is judged or made", run.out);
            }
            (b.text.clone(), b.open.clone(), b.faults)
        }
        None => {
            if was_open > 0 {
                eprintln!("astar: free: lifting joined no more than the board as {0}: it is written as {0}, nothing lifted", if pins.is_empty() { "routed" } else if ask.moved.is_some() { "moved" } else { "it came" });
            }
            (base_text, reach.keys().copied().collect(), 0)
        }
    };
    tick("the pads' lines said");
    // the whole board routed once more as it now stands: a patch is routed with the other nets left out,
    // and what the board as a whole still wants (a piece left apart, a drop to a plane) is laid here
    let (text, open, faults) = if best.is_some() {
        let done = reread(text, run.board).and_then(|(rd, sc)| {
            // (a run asked for some nets only still answers for the nets it lifted; one whose pads were
            // named took the board as it is, and lays nothing for a net it did not lift)
            let mut whole = cfg.clone();
            let lifted = best.as_ref().map_or(Vec::new(), |b| b.nets.clone());
            if !pins.is_empty() {
                whole.nets = lifted;
                whole.except.clear();
            } else if !whole.nets.is_empty() {
                whole.nets.extend(lifted);
            }
            let routed = crate::route(sc.clone(), &whole).map_err(|e| e.to_string())?;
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
    tick("the whole board routed once more");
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
