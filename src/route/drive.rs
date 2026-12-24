//! A run: the board through the passes, in order. One board is routed, with the pours it draws and no
//! other: astar draws none.

use super::{Cfg, Router};
use crate::passes::{Step, FIELD, PASSES};
use crate::scene::Scene;
use crate::Error;
use std::time::Instant;

/// A routed board and what the run has to say about how it was routed.
pub struct Routed {
    /// the board that was kept: its scene, its jobs with their copper, its notes, its clock
    pub router: Router,
    /// which rules the run left out to join more nets, when it left any out
    pub note: String,
    /// the seconds `route` took
    pub seconds: f64,
    /// the seconds the caller spent reading the scene, for the plan's timing (0 unless the caller says)
    pub read_s: f64,
}

fn on(cfg: &Cfg, i: usize) -> bool {
    !cfg.skip.iter().any(|s| s == PASSES[i].name)
}

/// One board through the plan passes and the route.
///
/// How a pad is left, which layer a pour is crossed on and whether a pair runs side by side are matters
/// of style, and style does not cost a net: a board that stays open with the style rules on
/// (`passes::exits`, `passes::cross`, `passes::pairs`) is routed
/// once more with every long pad left by its end (its side dear to cross, `Cfg::exit_firm_mm`), and then once more
/// without the style rules, in what is left of the time; each is kept when fewer of its nets are open
/// (`Router::sides` then says how many the rules had left open).
/// Only when a net is open for want of room among the others: a net the board itself walls in
/// (`Job::walled`) is open either way, and a board with none but such nets is routed once. Nor is a
/// board whose time ran out routed again.
fn board(sc: Scene, cfg: &Cfg) -> Result<Router, String> {
    const STYLE: [&str; 3] = ["exits", "cross", "pairs"];
    let t = Instant::now();
    let r = board_once(sc.clone(), cfg)?;
    let open = r.open_nets().len();
    if open == 0 || cfg.once || r.out_of_time() || !r.open_for_room() || STYLE.iter().all(|p| cfg.skip.iter().any(|s| s == p)) {
        return Ok(r);
    }
    if cfg.verbose {
        for j in (0..r.jobs.len()).filter(|&j| r.for_room(j)) {
            let job = &r.jobs[j];
            eprintln!("  open for want of room: {} {} ({} pads open, {} of them walled in; {} loose pieces, {} walled in)", job.kind.name, r.sc.nets[job.net as usize].name, job.open.len(), job.walled.len(), job.loose.len(), job.walled_loose);
        }
    }
    // (0 would mean no limit)
    let left = |c: &mut Cfg| {
        if cfg.budget_s > 0.0 {
            c.budget_s = (cfg.budget_s - t.elapsed().as_secs_f64()).max(0.01);
        }
    };
    // first with every long pad left by its end, its side dear to cross: the ends keep the room beside
    // a part free, and that can be the room a net wanted
    let (mut r, mut open) = (r, open);
    if on(cfg, PASSES.iter().position(|p| p.name == "exits").unwrap()) && cfg.exit_mm < cfg.exit_firm_mm {
        let mut ends = cfg.clone();
        ends.exit_mm = cfg.exit_firm_mm;
        left(&mut ends);
        let mut other = board_once(sc.clone(), &ends)?;
        if other.open_nets().len() < open {
            other.by_ends = Some(open);
            open = other.open_nets().len();
            r = other;
            if open == 0 || r.out_of_time() || !r.open_for_room() {
                return Ok(r);
            }
        }
    }
    let mut free = cfg.clone();
    free.skip.extend(STYLE.iter().map(|p| p.to_string()));
    left(&mut free);
    let mut other = board_once(sc, &free)?;
    if other.open_nets().len() < open {
        other.sides = Some(open);
        return Ok(other);
    }
    Ok(r)
}

fn board_once(sc: Scene, cfg: &Cfg) -> Result<Router, String> {
    let t = Instant::now();
    let mut r = Router::new(sc, cfg.clone())?;
    r.clock.add(FIELD, t.elapsed().as_secs_f64());
    r.clock.enter(FIELD);
    for (i, p) in PASSES.iter().enumerate() {
        if let (Step::Plan(f), true) = (p.step, on(cfg, i)) {
            r.clock.enter(i);
            f(&mut r);
            r.clock.leave();
        }
    }
    // (after the plan passes: where a via may stand depends on the fixed copper they added)
    r.find_via_sites();
    r.clock.leave();
    for (i, p) in PASSES.iter().enumerate() {
        if let (Step::Path(f), true) = (p.step, on(cfg, i)) {
            r.shapers.push((i, f));
        }
    }
    r.stats.build_s = t.elapsed().as_secs_f64();
    for (i, p) in PASSES.iter().enumerate() {
        if let (Step::Route(f), true) = (p.step, on(cfg, i)) {
            r.clock.enter(i);
            f(&mut r);
            r.clock.leave();
        }
    }
    Ok(r)
}

impl Routed {
    fn of(router: Router, note: String) -> Routed {
        Routed { router, note, seconds: 0.0, read_s: 0.0 }
    }

    /// The plan as JSON: router-bench's plan (its CONTRACT.md) with the run's notes, timing and summary.
    pub fn plan(&self) -> String {
        crate::report::plan::plan_json(&self.router, &self.note, self.read_s, self.read_s + self.seconds)
    }

    /// The run in a line; with `verbose`, what lies behind it.
    pub fn lines(&self, verbose: bool) -> Vec<String> {
        crate::report::plan::lines(&self.router, &self.note, self.read_s, self.read_s + self.seconds, verbose)
    }

    /// The nets with a pad left unjoined: (name, pads joined, pads in all).
    pub fn open_nets(&self) -> Vec<(&str, usize, usize)> {
        self.router.open_nets().into_iter().map(|(n, got, all)| (self.router.sc.nets[n as usize].name.as_str(), got, all)).collect()
    }

    /// What the command exits with for this board (`crate::exit`). `strict`: a stub narrower than its net asks counts.
    pub fn exit_code(&self, strict: bool) -> i32 {
        if self.router.notes.iter().any(|n| n.kind == "open") {
            crate::exit::OPEN
        } else if strict && self.router.notes.iter().any(|n| n.kind == "stub") {
            crate::exit::NARROWED
        } else if self.router.notes.iter().any(|n| n.kind == "short" || n.kind == "inside") {
            crate::exit::UNSURE
        } else {
            crate::exit::WHOLE
        }
    }
}

/// A ground the board draws no pour for is not routed: astar draws no pour and picks no layer for one,
/// and wires a ground as a net only when the run says so (`--tracks`). The refusal names what draws it.
/// A ground of fewer than three pads, one not asked for, and one joined off this board (`--drops`) are
/// let through.
pub fn unpoured(sc: &Scene, cfg: &Cfg) -> Result<(), String> {
    for (g, net) in sc.nets.iter().enumerate().skip(1) {
        if net.class != crate::scene::Class::Ground || !net.wanted() || net.pads.len() < 3 || net.plane.is_some() {
            continue;
        }
        let n = &net.name;
        if cfg.drops.contains(n) || cfg.tracks.contains(n) || sc.copper.zones.iter().any(|z| z.net as usize == g && z.outline.len() >= 3) {
            continue;
        }
        return Err(format!(
            "{n} has no pour on this board, and astar draws none: pcb pour BOARD --add {n} LAYER draws it (a plane; --rect X,Y,W,H a region), then pcb via BOARD {n} drops a via beside each pad. --tracks {n} wires it as a net; --drops {n} is for a block whose pour is its host's"
        ));
    }
    Ok(())
}

fn routed(sc: Scene, cfg: &Cfg) -> Result<Routed, Error> {
    Ok(Routed::of(board(sc, cfg).map_err(Error::BadInput)?, String::new()))
}

/// Route a scene: the field, the plan passes, the route, the finish. An error is a
/// scene or settings the router cannot take; nets left open are not an error (`Routed::exit_code`).
pub fn route(mut sc: Scene, cfg: &Cfg) -> Result<Routed, Error> {
    let t0 = Instant::now();
    super::check(&sc, cfg).map_err(Error::BadInput)?;
    super::ask(&mut sc, cfg);
    unpoured(&sc, cfg).map_err(Error::BadInput)?;
    let mut out = routed(sc, cfg)?;
    if let Some(open) = out.router.sides {
        let how = format!("the style rules are left out (a pad left by its end, a pour not crossed for nothing, a pair side by side): with them {} nets stayed open", open);
        out.note = if out.note.is_empty() { how } else { format!("{}; {}", out.note, how) };
    }
    if let Some(open) = out.router.by_ends {
        let how = format!("every long pad is left by an end, its side dear to cross: with the side cheap {} nets stayed open", open);
        out.note = if out.note.is_empty() { how } else { format!("{}; {}", out.note, how) };
    }
    let r = &mut out.router;
    for (i, p) in PASSES.iter().enumerate() {
        // (a routing ended for the move that asked for it, `Router::halt`: nothing of it is kept)
        if r.halt {
            break;
        }
        if let (Step::Finish(f), true) = (p.step, on(cfg, i)) {
            r.clock.enter(i);
            f(r);
            r.clock.leave();
        }
    }
    if !out.note.is_empty() {
        r.note("choice", 0, None, out.note.clone());
    }
    for line in r.sc.carried_unused() {
        r.note("unused", 0, None, format!("the scene carries {}: not used yet", line));
    }
    r.close_report();
    out.seconds = t0.elapsed().as_secs_f64();
    Ok(out)
}
