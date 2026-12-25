//! A run: the board through the passes, in order. One board is routed, with the pours it draws and no
//! other: astar draws none.

use super::{Cfg, Router};
use crate::passes::{on, Step, FIELD, PASSES};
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

/// The style passes a run with these settings goes through (`passes::on`), each with what it asks in
/// the words of the run's note.
fn style(cfg: &Cfg) -> Vec<(&'static str, &'static str)> {
    const STYLE: [(&str, &str); 3] = [("exits", "a pad left by its end"), ("cross", "a pour not crossed for nothing"), ("pairs", "a pair side by side")];
    STYLE.iter().copied().filter(|p| crate::passes::index(p.0).map_or(false, |i| on(cfg, i))).collect()
}

/// Which routing a board gets after its first: `Ends`, with every long pad left by its end; `Free`,
/// without the style passes.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Again {
    Ends,
    Free,
}

/// The routings a board that stays open gets after its first, in order, each with the settings it is
/// routed with. Where `passes::exits` is on and a pad's side is not yet as dear to cross as
/// `Cfg::exit_firm_mm`, one with it that dear; then one without the style passes the run goes through
/// (`style`). None where the run goes through no style pass, and none under `Cfg::once`.
fn again(cfg: &Cfg) -> Vec<(Again, Cfg)> {
    let style = style(cfg);
    if cfg.once || style.is_empty() {
        return Vec::new();
    }
    let mut out = Vec::new();
    if style.iter().any(|p| p.0 == "exits") && cfg.exit_mm < cfg.exit_firm_mm {
        out.push((Again::Ends, Cfg { exit_mm: cfg.exit_firm_mm, ..cfg.clone() }));
    }
    let mut free = cfg.clone();
    free.skip.extend(style.iter().map(|p| p.0.to_string()));
    out.push((Again::Free, free));
    out
}

/// One board through the plan passes and the route.
///
/// Which layer a pour is crossed on, whether a pair runs side by side and, where the run asks for
/// `passes::exits`, how a pad is left are matters of style, and style does not cost a net: a board that
/// stays open with the style rules on (`passes::cross`, `passes::pairs`, `passes::exits`) is routed
/// once more without them, in what is left of the time; where `passes::exits` is on, first once more
/// with every long pad left by its end (its side dear to cross, `Cfg::exit_firm_mm`). `again` says
/// which routings those are. Each is kept when fewer of its nets are open (`Router::by_ends`,
/// `Router::sides` then say how many the board before it had left open).
/// Only when a net is open for want of room among the others: a net the board itself walls in
/// (`Job::walled`) is open either way, and a board with none but such nets is routed once. Nor is a
/// board whose time ran out routed again.
fn board(sc: Scene, cfg: &Cfg) -> Result<Router, String> {
    let t = Instant::now();
    let mut r = board_once(sc.clone(), cfg)?;
    let mut open = r.open_nets().len();
    let more = again(cfg);
    if open == 0 || r.out_of_time() || !r.open_for_room() || more.is_empty() {
        return Ok(r);
    }
    if cfg.verbose {
        for j in (0..r.jobs.len()).filter(|&j| r.for_room(j)) {
            let job = &r.jobs[j];
            eprintln!("  open for want of room: {} {} ({} pads open, {} of them walled in; {} loose pieces, {} walled in)", job.kind.name, r.sc.nets[job.net as usize].name, job.open.len(), job.walled.len(), job.loose.len(), job.walled_loose);
        }
    }
    for (which, mut c) in more {
        // (0 would mean no limit)
        if cfg.budget_s > 0.0 {
            c.budget_s = (cfg.budget_s - t.elapsed().as_secs_f64()).max(0.01);
        }
        // (with every long pad left by its end, the ends keep the room beside a part free, and that
        // can be the room a net wanted)
        let mut other = board_once(sc.clone(), &c)?;
        if other.open_nets().len() < open {
            match which {
                Again::Ends => other.by_ends = Some(open),
                Again::Free => other.sides = Some(open),
            }
            open = other.open_nets().len();
            r = other;
            if open == 0 || r.out_of_time() || !r.open_for_room() {
                break;
            }
        }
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
        let how = format!("the style rules are left out ({}): with them {} nets stayed open", style(cfg).iter().map(|p| p.1).collect::<Vec<_>>().join(", "), open);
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_style_passes_of_a_run_are_those_it_goes_through() {
        let names = |cfg: &Cfg| style(cfg).iter().map(|p| p.0).collect::<Vec<_>>();
        let (exits, cross, pairs) = ("exits".to_string(), "cross".to_string(), "pairs".to_string());
        // the pass that leaves a long pad by an end is not one of them unless the run asks for it
        assert_eq!(names(&Cfg::default()), ["cross", "pairs"]);
        assert_eq!(names(&Cfg { with: vec![exits.clone()], ..Cfg::default() }), ["exits", "cross", "pairs"]);
        // one left out is not, asked for or not
        assert_eq!(names(&Cfg { with: vec![exits.clone()], skip: vec![exits, cross.clone()], ..Cfg::default() }), ["pairs"]);
        // with none on there is nothing to leave out
        assert!(names(&Cfg { skip: vec![cross, pairs], ..Cfg::default() }).is_empty());
        // and the words of the note are the passes' own
        assert_eq!(style(&Cfg::default()).iter().map(|p| p.1).collect::<Vec<_>>().join(", "), "a pour not crossed for nothing, a pair side by side");
    }

    #[test]
    fn a_board_that_stays_open_is_routed_again_by_the_style_passes_the_run_goes_through() {
        let (exits, cross, pairs) = ("exits".to_string(), "cross".to_string(), "pairs".to_string());
        // each routing after the first: which it is, what it leaves out, what a pad's side costs to cross
        let said = |cfg: &Cfg| again(cfg).iter().map(|(w, c)| (*w, c.skip.clone(), c.exit_mm)).collect::<Vec<_>>();
        // a run that asks for nothing: once more, without the two style passes it goes through, and no
        // routing with every long pad left by its end
        let plain = Cfg::default();
        assert_eq!(said(&plain), [(Again::Free, vec![cross.clone(), pairs.clone()], plain.exit_mm)]);
        // one that asks for the pass: first with a pad's side dear to cross and nothing left out, then
        // without the three
        let asked = Cfg { with: vec![exits.clone()], ..Cfg::default() };
        assert!(asked.exit_mm < asked.exit_firm_mm);
        assert_eq!(said(&asked), [(Again::Ends, vec![], asked.exit_firm_mm), (Again::Free, vec![exits.clone(), cross.clone(), pairs.clone()], asked.exit_mm)]);
        // the side already that dear: the one routing, without the three
        let firm = Cfg { exit_mm: asked.exit_firm_mm, ..asked.clone() };
        assert_eq!(said(&firm), [(Again::Free, vec![exits.clone(), cross.clone(), pairs.clone()], firm.exit_mm)]);
        // asked for and left out: as a run that asks for nothing, with what it left out
        let both = Cfg { skip: vec![exits.clone()], ..asked.clone() };
        assert_eq!(said(&both), [(Again::Free, vec![exits.clone(), cross.clone(), pairs.clone()], both.exit_mm)]);
        // a pass the run leaves out is not left out twice
        let one = Cfg { skip: vec![cross.clone()], ..Cfg::default() };
        assert_eq!(said(&one), [(Again::Free, vec![cross.clone(), pairs.clone()], one.exit_mm)]);
        // no style pass on, or the run says once: the board is routed the once
        assert!(again(&Cfg { skip: vec![cross, pairs], ..Cfg::default() }).is_empty());
        assert!(again(&Cfg { once: true, ..Cfg::default() }).is_empty());
        assert!(again(&Cfg { once: true, with: vec![exits], ..Cfg::default() }).is_empty());
    }
}
