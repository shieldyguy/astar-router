//! Free: a pad the route leaves shut in gets the copper round it lifted and laid again.
//!
//! ```text
//! astar free IN.kicad_pcb -o OUT.kicad_pcb [--pin REF.NUM[,REF.NUM]] [--reach MM] [astar route's flags]
//! ```
//!
//! 1. The board is routed as it stands. The pads it leaves unjoined are the pads to free (`--pin` names
//!    them instead, and nothing is routed first).
//! 2. Round each such pad the copper within a reach is lifted, whichever net's it is and whoever laid
//!    it: a track or arc with an end within the reach, or whose line passes within half a millimetre of
//!    the pad; a via within the reach.
//! 3. What stays: copper that is locked, a via that stands in a pad of its own net (an exposed pad's),
//!    and copper inside a keep-out named `tap ...` (a tap's run is the circuit's, not the route's).
//! 4. The board is routed again: the nets that lost copper and the shut-in pad's net find their ways
//!    together, by the route's own negotiation. Nothing outside the reach has changed.
//! 5. A pad still open gets a reach a millimetre longer, up to `--reach` (3); a pad the new copper shut
//!    in starts at one. The board with the fewest pads open is the one written; when lifting joined no
//!    more than the board as it stood, the board as it stood is.
//!
//! The lift here takes whole pieces. A track cut where it leaves the reach, its stump kept, is
//! `scoot`'s cutter.

use super::cli::BoardRun;
use super::scene::Read;
use super::sexpr::Edits;
use super::{copy_siblings, read, write};
use crate::geom::seg_dist2;
use crate::{exit, Cfg, Routed, Scene};
use std::collections::BTreeMap;

/// What `astar free` is asked beside the route's own flags.
#[derive(Default)]
pub struct Ask {
    /// pads to free, `REF.NUM`; none: the pads the route leaves open
    pub pins: Vec<String>,
    /// the longest reach, mm
    pub reach: Option<f64>,
}

/// The line of a track that passes this near a pad is in its mouth, however long the track.
const MOUTH: f64 = 0.5;

/// What one lift took, for the report.
#[derive(Default, Clone)]
struct Took {
    pieces: usize,
    vias: usize,
    nets: Vec<String>,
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

/// The boxes of the keep-outs named `tap ...`.
fn tap_boxes(rd: &Read) -> Vec<(f64, f64, f64, f64)> {
    let (b, d) = (&rd.board, &rd.board.doc);
    let mut out = Vec::new();
    for z in d.all(b.root, "zone") {
        if !d.str_of(z, "name").map_or(false, |n| n.starts_with("tap ")) {
            continue;
        }
        let mut bx = (f64::MAX, f64::MAX, f64::MIN, f64::MIN);
        for poly in d.all(z, "polygon") {
            let Some(pts) = d.find(poly, "pts") else { continue };
            for xy in d.all(pts, "xy") {
                if let (Some(x), Some(y)) = (d.arg_num(xy, 0), d.arg_num(xy, 1)) {
                    bx = (bx.0.min(x), bx.1.min(y), bx.2.max(x), bx.3.max(y));
                }
            }
        }
        if bx.0 <= bx.2 {
            out.push((bx.0 - 0.05, bx.1 - 0.05, bx.2 + 0.05, bx.3 + 0.05));
        }
    }
    out
}

/// The board's text with the copper round the pads lifted, and what was taken round each pad.
fn lift(rd: &Read, sc: &Scene, reach: &BTreeMap<usize, f64>) -> Result<(String, BTreeMap<usize, Took>), String> {
    let (b, d) = (&rd.board, &rd.board.doc);
    let taps = tap_boxes(rd);
    let in_tap = |p: (f64, f64)| taps.iter().any(|t| p.0 >= t.0 && p.0 <= t.2 && p.1 >= t.1 && p.1 <= t.3);
    let mm = |p: (i64, i64)| (super::num::mm(p.0), super::num::mm(p.1));
    let mut edits = Edits::new();
    let mut took: BTreeMap<usize, Took> = reach.keys().map(|&p| (p, Took::default())).collect();
    // the pad a place is within reach of: the first in pad order, so the same board gives the same lift
    let within = |p: (f64, f64)| reach.iter().find(|(&c, &r)| (sc.pads[c].x - p.0).powi(2) + (sc.pads[c].y - p.1).powi(2) <= r * r).map(|(&c, _)| c);
    for k in d.lists(b.root) {
        let head = d.head(k);
        let net = b.net_of(k);
        if net.is_empty() || b.locked(k) {
            continue;
        }
        let by = match head {
            "segment" | "arc" => {
                let (Some(a), Some(e)) = (b.xy(k, "start").map(mm), b.xy(k, "end").map(mm)) else { continue };
                if in_tap(a) && in_tap(e) {
                    continue;
                }
                within(a).or_else(|| within(e)).or_else(|| reach.keys().copied().find(|&c| seg_dist2(sc.pads[c].x, sc.pads[c].y, a.0, a.1, e.0, e.1) <= MOUTH * MOUTH))
            }
            "via" => {
                let Some(at) = b.xy(k, "at").map(mm) else { continue };
                // a via in a pad of its own net is the pad's
                let own = sc.pads.iter().any(|p| sc.nets[p.net as usize].name == net && p.shape.dist(at.0, at.1) <= 0.0);
                if in_tap(at) || own {
                    continue;
                }
                within(at)
            }
            _ => continue,
        };
        let Some(c) = by else { continue };
        edits.remove(d, k);
        let t = took.get_mut(&c).unwrap();
        if head == "via" {
            t.vias += 1;
        } else {
            t.pieces += 1;
        }
        if !t.nets.contains(&net) {
            t.nets.push(net);
        }
    }
    Ok((edits.apply(d)?, took))
}

struct Round {
    rd: Read,
    sc: Scene,
    routed: Routed,
    open: Vec<usize>,
    reach: BTreeMap<usize, f64>,
    took: BTreeMap<usize, Took>,
}

fn fail(what: &str) -> i32 {
    eprintln!("astar: {}", what);
    exit::BAD_INPUT
}

/// `astar free`: see the module's words. The exit code is the route's.
pub fn free_board(run: &BoardRun, cfg: &Cfg, ask: &Ask) -> i32 {
    let far = ask.reach.unwrap_or(3.0).max(1.0);
    let rd0 = match read(run.board) {
        Ok(rd) => rd,
        Err(e) => return fail(&e.to_string()),
    };
    let sc0 = match rd0.to_scene() {
        Ok(sc) => sc,
        Err(e) => return fail(&format!("{}: {}", run.board, e)),
    };
    let file = std::path::Path::new(run.board).file_name().map_or(String::new(), |f| f.to_string_lossy().into_owned());
    let pad_of = |name: &str| (0..sc0.pads.len()).find(|&p| pad_name(&sc0, p) == name);

    // the pads to free, each with its reach
    let mut reach: BTreeMap<usize, f64> = BTreeMap::new();
    let mut best: Option<Round> = None;
    if ask.pins.is_empty() {
        let routed = match crate::route(sc0.clone(), cfg) {
            Ok(r) => r,
            Err(e) => return fail(&format!("{}: {}", run.board, e)),
        };
        let open = open_pads(&routed);
        eprintln!("astar: free: the board as it stands: {} pad(s) left open{}", open.len(), if open.is_empty() { String::new() } else { format!(": {}", open.iter().map(|&p| pad_name(&sc0, p)).collect::<Vec<_>>().join(" ")) });
        reach.extend(open.iter().map(|&p| (p, 1.0)));
        best = Some(Round { rd: read(run.board).unwrap(), sc: sc0.clone(), routed, open, reach: BTreeMap::new(), took: BTreeMap::new() });
    } else {
        for name in &ask.pins {
            match pad_of(name) {
                Some(p) => {
                    reach.insert(p, 1.0);
                }
                None => return fail(&format!("free: the board has no pad {}", name)),
            }
        }
    }

    // the same board and the same pads give the same pad numbers in every round: nothing but copper is lifted
    let mut tried: BTreeMap<usize, f64> = BTreeMap::new();
    for _ in 0..12 {
        if reach.is_empty() {
            break;
        }
        let (text, took) = match lift(&rd0, &sc0, &reach) {
            Ok(x) => x,
            Err(e) => return fail(&format!("free: {}", e)),
        };
        let rd = match super::project::Project::beside(run.board).and_then(|pro| super::scene::from_text(text, pro, &file)) {
            Ok(r) => r,
            Err(e) => return fail(&format!("free: the board as lifted: {}", e)),
        };
        let sc = match rd.to_scene() {
            Ok(s) => s,
            Err(e) => return fail(&format!("free: the board as lifted: {}", e)),
        };
        // only the patch is routed: the nets that lost copper and the nets of the pads to free
        let mut patch = cfg.clone();
        if patch.nets.is_empty() {
            let mut names: Vec<String> = took.values().flat_map(|t| t.nets.iter().cloned()).chain(reach.keys().map(|&p| sc0.nets[sc0.pads[p].net as usize].name.clone())).collect();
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
        let (pieces, vias): (usize, usize) = (took.values().map(|t| t.pieces).sum(), took.values().map(|t| t.vias).sum());
        eprintln!("astar: free: {} pad(s) freed to {:.0} mm at most, {} track pieces and {} vias lifted: {} pad(s) left open", reach.len(), reach.values().cloned().fold(0.0, f64::max), pieces, vias, open.len());
        // a pad still open reaches further; a pad newly shut in starts
        let mut next = reach.clone();
        for &p in &open {
            let r = next.entry(p).or_insert(0.0);
            *r = (*r + 1.0).min(far);
        }
        let grew = next != reach;
        let better = best.as_ref().map_or(true, |b| open.len() < b.open.len());
        if better {
            best = Some(Round { rd, sc, routed, open: open.clone(), reach: reach.clone(), took });
        }
        if open.is_empty() || !grew {
            break;
        }
        reach = next;
    }

    let Some(mut won) = best else { return fail("free: nothing to free") };
    // what was done, a line a pad
    for (&p, &r) in &won.reach {
        let t = won.took.get(&p).cloned().unwrap_or_default();
        let net = &sc0.nets[sc0.pads[p].net as usize].name;
        let state = if won.open.contains(&p) { "still open" } else { "joined" };
        eprintln!(
            "astar: free: {} ({}) at {:.2},{:.2}: {} track pieces and {} vias lifted within {:.0} mm{}: {}",
            pad_name(&sc0, p),
            net,
            sc0.pads[p].x,
            sc0.pads[p].y,
            t.pieces,
            t.vias,
            r,
            if t.nets.is_empty() { String::new() } else { format!(" ({})", t.nets.join(" ")) },
            state
        );
    }
    if won.reach.is_empty() && !won.open.is_empty() {
        eprintln!("astar: free: lifting joined no more than the board as it stood: it is written as routed, nothing lifted");
    }
    let plan = won.routed.plan();
    if let Some(p) = run.plan {
        if let Err(e) = std::fs::write(p, &plan) {
            return fail(&format!("cannot write {}: {}", p, e));
        }
    }
    let laid = match write(&won.rd, &plan, run.out, run.seed).and_then(|l| copy_siblings(run.board, run.out).map(|_| l).map_err(crate::Error::BadInput)) {
        Ok(l) => l,
        Err(e) => return fail(&e.to_string()),
    };
    won.routed.read_s = 0.0;
    for line in won.routed.lines(cfg.verbose) {
        eprintln!("{}", line);
    }
    for n in &laid.notes {
        eprintln!("astar: note: {}", n);
    }
    for &p in &won.open {
        eprintln!("astar: free: {} at {:.2},{:.2} is still open with the copper up to {:.0} mm round it lifted: more room is wanted there (a part or a track moved: astar scoot)", pad_name(&sc0, p), sc0.pads[p].x, sc0.pads[p].y, tried.get(&p).copied().unwrap_or(0.0));
    }
    if won.sc.copper.zones.iter().any(|z| z.net != 0 && z.outline.len() >= 3) {
        eprintln!("astar: REFILL: {} has pours, and astar fills none: their fill is as the board came. Refill before the board is judged or made", run.out);
    }
    let (said, faults) = crate::check::of_run(&won.rd.scene, &won.sc, &plan);
    for line in &said {
        eprintln!("{}", line);
    }
    if faults > 0 {
        return exit::FAULT;
    }
    won.routed.exit_code(run.strict)
}
