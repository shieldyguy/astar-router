//! A run: the board through the passes, in order. One board is routed: what the board passes draw on
//! it (the ground's copper, the rails' planes) is the board.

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
    /// the rails left as track, and why (`passes::pour`)
    pub rails: Vec<String>,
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
fn board(sc: Scene, cfg: &Cfg, poured: Vec<(u16, usize)>) -> Result<Router, String> {
    const STYLE: [&str; 3] = ["exits", "cross", "pairs"];
    let t = Instant::now();
    let r = board_once(sc.clone(), cfg, poured.clone())?;
    let open = r.open_nets().len();
    if open == 0 || r.out_of_time() || !r.open_for_room() || STYLE.iter().all(|p| cfg.skip.iter().any(|s| s == p)) {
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
        let mut other = board_once(sc.clone(), &ends, poured.clone())?;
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
    let mut other = board_once(sc, &free, poured)?;
    if other.open_nets().len() < open {
        other.sides = Some(open);
        return Ok(other);
    }
    Ok(r)
}

fn board_once(sc: Scene, cfg: &Cfg, poured: Vec<(u16, usize)>) -> Result<Router, String> {
    let t = Instant::now();
    let mut r = Router::new(sc, cfg.clone(), poured)?;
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
        Routed { router, note, rails: Vec::new(), seconds: 0.0, read_s: 0.0 }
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
        } else if self.router.notes.iter().any(|n| n.kind == "short") {
            crate::exit::UNSURE
        } else {
            crate::exit::WHOLE
        }
    }
}

/// The board as it is routed: what the board passes draw on it is the board from here on (the ground's
/// copper, the planes the run names, the rails' planes). Returns the board, what was given to nets as
/// (net, layer), and what the run has to say of the rails left as track. A drawing the router cannot
/// take (`check`) is left out: the ground's in silence, as before; a rail's with a line that says so.
pub(crate) fn drawn(sc: Scene, cfg: &Cfg) -> (Scene, Vec<(u16, usize)>, Vec<String>) {
    let (mut sc, mut drawn, mut rails) = (sc, Vec::new(), Vec::new());
    for (i, p) in PASSES.iter().enumerate() {
        if let (Step::Draw(f), true) = (p.step, on(cfg, i)) {
            let pour = p.name == crate::passes::pour::PASS.name;
            if pour {
                rails = crate::passes::pour::plan(&sc, cfg).said;
            }
            let mut next = sc.clone();
            let got = f(&mut next, cfg);
            if got.is_empty() {
                continue;
            }
            match super::check(&next, cfg) {
                Ok(()) => {
                    sc = next;
                    drawn.extend(got);
                }
                Err(why) if pour => {
                    let names: Vec<String> = got.iter().map(|&(n, l)| format!("{} on {}", sc.nets[n as usize].name, sc.layers[l])).collect();
                    rails.push(format!("the board cannot be routed with its rails poured ({}): {}. They are routed as track", names.join(", "), why));
                }
                Err(_) => {}
            }
        }
    }
    (sc, drawn, rails)
}

fn routed(sc: Scene, cfg: &Cfg) -> Result<Routed, Error> {
    let (sc, drawn, rails) = drawn(sc, cfg);
    let mut out = Routed::of(board(sc, cfg, drawn).map_err(Error::BadInput)?, String::new());
    out.rails = rails;
    Ok(out)
}

/// Route a scene: the board passes, the field, the plan passes, the route, the finish. An error is a
/// scene or settings the router cannot take; nets left open are not an error (`Routed::exit_code`).
pub fn route(mut sc: Scene, cfg: &Cfg) -> Result<Routed, Error> {
    let t0 = Instant::now();
    super::check(&sc, cfg).map_err(Error::BadInput)?;
    super::ask(&mut sc, cfg);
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
        if let (Step::Finish(f), true) = (p.step, on(cfg, i)) {
            r.clock.enter(i);
            f(r);
            r.clock.leave();
        }
    }
    if !out.note.is_empty() {
        r.note("choice", 0, None, out.note.clone());
    }
    for line in &out.rails {
        r.note("rail", 0, None, line.clone());
    }
    for line in r.sc.carried_unused() {
        r.note("unused", 0, None, format!("the scene carries {}: not used yet", line));
    }
    r.close_report();
    out.seconds = t0.elapsed().as_secs_f64();
    Ok(out)
}
