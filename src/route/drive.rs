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
    /// what the run changed to join more nets, where it kept a board routed again: the nets that give
    /// way no longer, the rules left out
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

/// Which routing a board gets after its first: `Stand`, with the nets it left open giving way no
/// longer; `Ends`, with every long pad left by its end; `Free`, without the style passes.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Again {
    Stand,
    Ends,
    Free,
}

/// The routings a board that stays open gets after its first, in order. `owed`: a net that gives way
/// (`Cfg::slow`) is owed its way (`owed`). Then first one with those nets giving way no longer: a
/// net that gives way is joined after the others, and a net left open for that is no matter of
/// style. Where `passes::exits` is on and a pad's side is not yet as dear to cross as
/// `Cfg::exit_firm_mm`, one with it that dear; then one without the style passes the run goes through
/// (`style`). None under `Cfg::once`, and none where no net is owed its way and the run goes through
/// no style pass.
fn again(cfg: &Cfg, owed: bool) -> Vec<Again> {
    if cfg.once {
        return Vec::new();
    }
    let style = style(cfg);
    let mut out = Vec::new();
    if owed {
        out.push(Again::Stand);
    }
    if style.iter().any(|p| p.0 == "exits") && cfg.exit_mm < cfg.exit_firm_mm {
        out.push(Again::Ends);
    }
    if !style.is_empty() {
        out.push(Again::Free);
    }
    out
}

/// The settings of one of those routings, from the settings `base`: the run's own, or, once a board
/// routed with the `owed` nets standing was kept, those with the nets standing.
fn settings(which: Again, base: &Cfg, owed: &[String]) -> Cfg {
    let mut c = base.clone();
    match which {
        Again::Stand => c.stand.extend(owed.iter().filter(|n| !base.stand.contains(n)).cloned()),
        Again::Ends => c.exit_mm = base.exit_firm_mm,
        Again::Free => c.skip.extend(style(base).iter().map(|p| p.0.to_string())),
    }
    c
}

/// The nets owed their way, by name: the nets this board leaves open for want of room that give way
/// (`Router::slow`). A pair gives way as one or not at all (`route::check`): the other net of a pair
/// comes with its mate (`with_mates`). None where every net the run routes gives way: there no net
/// stands behind another, and the route is as with none named. (A pair is routed by the jobs of its
/// two nets: its centre line is no job's net.)
pub(crate) fn owed(r: &Router) -> Vec<String> {
    let gives = |n: u16| r.slow.get(n as usize).copied().unwrap_or(false);
    if r.jobs.iter().all(|j| gives(j.net)) {
        return Vec::new();
    }
    let mut nets: Vec<u16> = Vec::new();
    for j in (0..r.jobs.len()).filter(|&j| r.for_room(j)) {
        let n = r.jobs[j].net;
        if gives(n) && !nets.contains(&n) {
            nets.push(n);
        }
    }
    with_mates(&mut nets, &r.sc.pairs.iter().map(|p| (p.p, p.n)).collect::<Vec<_>>());
    nets.iter().map(|&n| r.sc.nets[n as usize].name.clone()).collect()
}

/// To `nets`, the other net of each pair one of them is in, and so on until no pair has one net among
/// them and one not: a net may be in two pairs.
fn with_mates(nets: &mut Vec<u16>, pairs: &[(u16, u16)]) {
    loop {
        let before = nets.len();
        for &(p, n) in pairs {
            match (nets.contains(&p), nets.contains(&n)) {
                (true, false) => nets.push(n),
                (false, true) => nets.push(p),
                _ => {}
            }
        }
        if nets.len() == before {
            return;
        }
    }
}

/// One board through the plan passes and the route.
///
/// A board that stays open is routed once more, in what is left of the time, as `again` says. A net
/// that gives way (`Cfg::slow`) and is left open is owed its way: first the board is routed with the
/// nets so left giving way no longer (`Cfg::stand`), and the routings after a board kept from that
/// keep them standing. Which layer a pour is crossed on, whether a pair runs side by side and, where
/// the run asks for `passes::exits`, how a pad is left are matters of style, and style does not cost a
/// net: a board that stays open with the style rules on (`passes::cross`, `passes::pairs`,
/// `passes::exits`) is routed once more without them; where `passes::exits` is on, first once more
/// with every long pad left by its end (its side dear to cross, `Cfg::exit_firm_mm`). Each is kept
/// when fewer of its nets are open (`tries`; `Router::stood`, `Router::by_ends`, `Router::sides` then
/// say how many the board before it had left open).
/// Only when a net is open for want of room among the others: a net the board itself walls in
/// (`Job::walled`) is open either way, and a board with none but such nets is routed once. Nor is a
/// board whose time ran out routed again.
fn board(sc: Scene, cfg: &Cfg) -> Result<Router, String> {
    let t = Instant::now();
    let r = board_once(sc.clone(), cfg)?;
    if !seen(&r).1 {
        return Ok(r);
    }
    let owed = owed(&r);
    if again(cfg, !owed.is_empty()).is_empty() {
        return Ok(r);
    }
    if cfg.verbose {
        for j in (0..r.jobs.len()).filter(|&j| r.for_room(j)) {
            let job = &r.jobs[j];
            eprintln!("  open for want of room: {} {} ({} pads open, {} of them walled in; {} loose pieces, {} walled in)", job.kind.name, r.sc.nets[job.net as usize].name, job.open.len(), job.walled.len(), job.loose.len(), job.walled_loose);
        }
    }
    // (with every long pad left by its end, the ends keep the room beside a part free, and that
    // can be the room a net wanted)
    let (mut r, kept) = tries(cfg, t, r, &owed, seen, |c| board_once(sc.clone(), c))?;
    (r.stood, r.by_ends, r.sides) = marks(&kept);
    Ok(r)
}

/// What the board kept says of the routings `tries` kept, as (`Router::stood`, `Router::by_ends`,
/// `Router::sides`): the nets open before the routing with nets standing, where its board was kept;
/// and where the last board kept is the one with every long pad left by its end, or the one without
/// the style passes, the nets open before it.
fn marks(kept: &[(Again, usize)]) -> (Option<usize>, Option<usize>, Option<usize>) {
    let stood = kept.iter().find(|k| k.0 == Again::Stand).map(|k| k.1);
    match kept.last() {
        Some(&(Again::Ends, open)) => (stood, Some(open), None),
        Some(&(Again::Free, open)) => (stood, None, Some(open)),
        _ => (stood, None, None),
    }
}

/// What `tries` asks of a routed board: how many nets it leaves open, and whether another routing
/// could join more of them (not where none is open, where its time ran out, or where none is open
/// for want of room among the others).
pub(crate) fn seen(r: &Router) -> (usize, bool) {
    let open = r.open_nets().len();
    (open, open > 0 && !r.out_of_time() && r.open_for_room())
}

/// The routings of `again` after a board's first, `first`. Each is routed by `route` with its
/// `settings`, in what is left of the run's time, and kept when fewer of its nets are open than the
/// board kept so far leaves; once a board with the `owed` nets standing is kept, the routings after
/// it start from its settings. It ends where a board kept could gain nothing more (`seen`). The
/// board kept, and for each routing whose board was kept, which it was and how many nets the board
/// before it left open.
fn tries<B>(cfg: &Cfg, t: Instant, first: B, owed: &[String], seen: impl Fn(&B) -> (usize, bool), mut route: impl FnMut(&Cfg) -> Result<B, String>) -> Result<(B, Vec<(Again, usize)>), String> {
    let mut open = seen(&first).0;
    let (mut r, mut base, mut kept) = (first, cfg.clone(), Vec::new());
    for which in again(cfg, !owed.is_empty()) {
        let mut c = settings(which, &base, owed);
        // (0 would mean no limit)
        if cfg.budget_s > 0.0 {
            c.budget_s = (cfg.budget_s - t.elapsed().as_secs_f64()).max(0.01);
        }
        let other = route(&c)?;
        let (left, more) = seen(&other);
        if left < open {
            kept.push((which, open));
            if which == Again::Stand {
                base = settings(which, &base, owed);
            }
            open = left;
            r = other;
            if !more {
                break;
            }
        }
    }
    Ok((r, kept))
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
        match (p.step, on(cfg, i)) {
            (Step::Path(f), true) => r.shapers.push((i, f)),
            (Step::Late(f), true) => r.late.push((i, f)),
            _ => {}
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

/// The run's words for a board kept with nets standing: the nets this run let stand (`stand`, the
/// kept board's, less `own`, the ones the run's settings came with), and how many nets stayed open
/// while they gave way.
fn stood_note(stand: &[String], own: &[String], open: usize) -> String {
    let names: Vec<&str> = stand.iter().filter(|n| !own.contains(n)).map(|n| n.as_str()).collect();
    let one = names.len() == 1;
    format!("{} {} way no longer: with {} giving way {} nets stayed open", names.join(", "), if one { "gives" } else { "give" }, if one { "it" } else { "them" }, open)
}

/// What the run says it changed to join more nets, from the marks the kept board carries (`marks`,
/// as (`Router::stood`, `Router::by_ends`, `Router::sides`)): the nets that give way no longer
/// (`stood_note`), then the style rules left out, then every long pad left by an end. Nothing for a
/// board kept from its first routing. `stand`: the kept board's nets that give way no longer; `cfg`:
/// the run's own settings.
fn said(marks: (Option<usize>, Option<usize>, Option<usize>), stand: &[String], cfg: &Cfg) -> String {
    let (stood, by_ends, sides) = marks;
    let mut all: Vec<String> = Vec::new();
    if let Some(open) = stood {
        all.push(stood_note(stand, &cfg.stand, open));
    }
    if let Some(open) = sides {
        all.push(format!("the style rules are left out ({}): with them {} nets stayed open", style(cfg).iter().map(|p| p.1).collect::<Vec<_>>().join(", "), open));
    }
    if let Some(open) = by_ends {
        all.push(format!("every long pad is left by an end, its side dear to cross: with the side cheap {} nets stayed open", open));
    }
    all.join("; ")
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
    out.note = said((out.router.stood, out.router.by_ends, out.router.sides), &out.router.cfg.stand, cfg);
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
    fn a_board_that_stays_open_is_routed_again_by_what_the_run_goes_through() {
        let (exits, cross, pairs) = ("exits".to_string(), "cross".to_string(), "pairs".to_string());
        let (none, owed): (Vec<String>, Vec<String>) = (Vec::new(), vec!["S".to_string()]);
        // each routing after the first: which it is, what it leaves out, what a pad's side costs to
        // cross, which nets give way no longer
        let said = |cfg: &Cfg, owed: &[String]| {
            again(cfg, !owed.is_empty())
                .into_iter()
                .map(|w| {
                    let c = settings(w, cfg, owed);
                    (w, c.skip, c.exit_mm, c.stand)
                })
                .collect::<Vec<_>>()
        };
        // a run that asks for nothing: once more, without the two style passes it goes through, and no
        // routing with every long pad left by its end
        let plain = Cfg::default();
        assert_eq!(said(&plain, &none), [(Again::Free, vec![cross.clone(), pairs.clone()], plain.exit_mm, none.clone())]);
        // one that asks for the pass: first with a pad's side dear to cross and nothing left out, then
        // without the three
        let asked = Cfg { with: vec![exits.clone()], ..Cfg::default() };
        assert!(asked.exit_mm < asked.exit_firm_mm);
        assert_eq!(
            said(&asked, &none),
            [(Again::Ends, vec![], asked.exit_firm_mm, none.clone()), (Again::Free, vec![exits.clone(), cross.clone(), pairs.clone()], asked.exit_mm, none.clone())]
        );
        // the side already that dear: the one routing, without the three
        let firm = Cfg { exit_mm: asked.exit_firm_mm, ..asked.clone() };
        assert_eq!(said(&firm, &none), [(Again::Free, vec![exits.clone(), cross.clone(), pairs.clone()], firm.exit_mm, none.clone())]);
        // asked for and left out: as a run that asks for nothing, with what it left out
        let both = Cfg { skip: vec![exits.clone()], ..asked.clone() };
        assert_eq!(said(&both, &none), [(Again::Free, vec![exits.clone(), cross.clone(), pairs.clone()], both.exit_mm, none.clone())]);
        // a pass the run leaves out is not left out twice
        let one = Cfg { skip: vec![cross.clone()], ..Cfg::default() };
        assert_eq!(said(&one, &none), [(Again::Free, vec![cross.clone(), pairs.clone()], one.exit_mm, none.clone())]);
        // a net that gives way is among those left open: first once more with it giving way no longer
        // and nothing else changed, before any style pass is left out
        assert_eq!(
            said(&plain, &owed),
            [(Again::Stand, vec![], plain.exit_mm, owed.clone()), (Again::Free, vec![cross.clone(), pairs.clone()], plain.exit_mm, none.clone())]
        );
        assert_eq!(again(&asked, true), [Again::Stand, Again::Ends, Again::Free]);
        // that is a routing even where the run goes through no style pass
        let bare = Cfg { skip: vec![cross.clone(), pairs.clone()], ..Cfg::default() };
        assert_eq!(said(&bare, &owed), [(Again::Stand, vec![cross.clone(), pairs.clone()], bare.exit_mm, owed.clone())]);
        // once such a board is kept the routings after it start from its settings: the nets stand in
        // them too, each named once
        let kept = settings(Again::Stand, &plain, &owed);
        assert_eq!(settings(Again::Free, &kept, &owed).stand, owed);
        assert_eq!(settings(Again::Ends, &kept, &owed).stand, owed);
        assert_eq!(settings(Again::Stand, &kept, &owed).stand, owed);
        // no style pass on and no net owed its way, or the run says once: the board is routed the once
        assert!(again(&bare, false).is_empty());
        assert!(again(&Cfg { once: true, ..Cfg::default() }, true).is_empty());
        assert!(again(&Cfg { once: true, with: vec![exits], ..Cfg::default() }, false).is_empty());
    }

    /// The loop of `board` (`tries`) over boards that are only a count of the nets left open: which
    /// routings it asks for, with which settings, and which board it keeps.
    #[test]
    fn a_further_routing_is_kept_when_fewer_of_its_nets_are_open() {
        let s = vec!["S".to_string()];
        let style = vec!["cross".to_string(), "pairs".to_string()];
        // (a board that leaves a net open could gain by another routing)
        let seen = |b: &usize| (*b, *b > 0);
        // `open`: the nets a routing leaves open, by whether nets stand in it and whether it leaves a
        // style pass out. The board kept, the routings kept, and of each routing asked for the nets
        // standing and the passes left out
        let run = |first: usize, owed: &[String], open: &dyn Fn(bool, bool) -> usize| {
            let mut asked: Vec<(Vec<String>, Vec<String>)> = Vec::new();
            let (b, kept) = tries(&Cfg::default(), Instant::now(), first, owed, seen, |c: &Cfg| {
                asked.push((c.stand.clone(), c.skip.clone()));
                Ok(open(!c.stand.is_empty(), !c.skip.is_empty()))
            })
            .unwrap();
            (b, kept, asked)
        };
        // S, which gives way, is left open, and with it standing every net joins: the one routing
        // more, no style pass left out, and none after it
        assert_eq!(run(1, &s, &|stands, _| if stands { 0 } else { 1 }), (0, vec![(Again::Stand, 1)], vec![(s.clone(), vec![])]));
        // standing joins nothing more and the board without the style passes joins all: that one is
        // routed from the run's own settings, S giving way in it
        assert_eq!(run(1, &s, &|_, free| if free { 0 } else { 1 }), (0, vec![(Again::Free, 1)], vec![(s.clone(), vec![]), (vec![], style.clone())]));
        // standing joins some and the style passes cost the rest: the board without them keeps S
        // standing
        assert_eq!(
            run(3, &s, &|stands, free| match (stands, free) {
                (true, true) => 0,
                (true, false) => 1,
                (false, true) => 2,
                (false, false) => 3,
            }),
            (0, vec![(Again::Stand, 3), (Again::Free, 1)], vec![(s.clone(), vec![]), (s.clone(), style.clone())])
        );
        // as many open is not fewer: the first board is kept, after every routing was tried
        assert_eq!(run(2, &s, &|_, _| 2), (2, vec![], vec![(s.clone(), vec![]), (vec![], style.clone())]));
        // no net owed its way: the one routing, without the style passes
        assert_eq!(run(1, &[], &|_, free| if free { 0 } else { 1 }), (0, vec![(Again::Free, 1)], vec![(vec![], style.clone())]));
    }

    /// What a further routing starts from (`tries`): the run's own settings, and of a board kept before
    /// it only the nets standing. And each gets what is left of the run's time.
    #[test]
    fn a_further_routing_starts_from_the_runs_settings_and_the_nets_that_stand() {
        let s = vec!["S".to_string()];
        let cfg = Cfg { with: vec!["exits".to_string()], budget_s: 50.0, ..Cfg::default() };
        assert!(cfg.exit_mm < cfg.exit_firm_mm);
        let seen = |b: &usize| (*b, *b > 0);
        // each routing leaves one net fewer open than the board before it, so each board is kept
        let mut asked: Vec<(Vec<String>, f64, usize, f64)> = Vec::new();
        let mut left = 3usize;
        // (the run began 10 s ago)
        let ago = |s: u64| Instant::now().checked_sub(std::time::Duration::from_secs(s)).unwrap();
        let (b, kept) = tries(&cfg, ago(10), 3usize, &s, seen, |c: &Cfg| {
            asked.push((c.stand.clone(), c.exit_mm, c.skip.len(), c.budget_s));
            left -= 1;
            Ok(left)
        })
        .unwrap();
        assert_eq!((b, kept), (0, vec![(Again::Stand, 3), (Again::Ends, 2), (Again::Free, 1)]));
        // with S standing; then every long pad left by its end, S standing; then without the three
        // style passes, S standing, and a pad's side as cheap to cross as the run has it: the board
        // kept with the pads left by their ends hands nothing on
        let what: Vec<(Vec<String>, f64, usize)> = asked.iter().map(|a| (a.0.clone(), a.1, a.2)).collect();
        assert_eq!(what, [(s.clone(), cfg.exit_mm, 0), (s.clone(), cfg.exit_firm_mm, 0), (s.clone(), cfg.exit_mm, 3)]);
        // each in what is left of the run's 50 s
        assert!(asked.iter().all(|a| a.3 > 39.0 && a.3 <= 40.0), "{:?}", asked);
        // a run whose time is spent hands on the least there is, not 0, which would be no limit; and
        // a run with no limit sets none
        let mut limits: Vec<f64> = Vec::new();
        tries(&Cfg { budget_s: 5.0, ..Cfg::default() }, ago(10), 1usize, &[], seen, |c: &Cfg| {
            limits.push(c.budget_s);
            Ok(1usize)
        })
        .unwrap();
        tries(&Cfg::default(), ago(10), 1usize, &[], seen, |c: &Cfg| {
            limits.push(c.budget_s);
            Ok(1usize)
        })
        .unwrap();
        assert_eq!(limits, [0.01, 0.0]);
    }

    #[test]
    fn a_net_owed_its_way_brings_the_other_net_of_each_pair_it_is_in() {
        let mates = |nets: &[u16], pairs: &[(u16, u16)]| {
            let mut v = nets.to_vec();
            with_mates(&mut v, pairs);
            v
        };
        assert_eq!(mates(&[1], &[(1, 2)]), [1, 2]);
        assert_eq!(mates(&[2], &[(1, 2)]), [2, 1]);
        assert_eq!(mates(&[5], &[(1, 2)]), [5]);
        assert_eq!(mates(&[1, 2], &[(1, 2)]), [1, 2]);
        // a net in two pairs brings its mate's mate, whatever the order the pairs are in
        assert_eq!(mates(&[1], &[(2, 3), (1, 2)]), [1, 2, 3]);
        assert_eq!(mates(&[1], &[(1, 2), (2, 3)]), [1, 2, 3]);
        assert_eq!(mates(&[3], &[(1, 2), (2, 3), (4, 5)]), [3, 2, 1]);
    }

    #[test]
    fn the_run_says_what_it_changed_to_join_more_nets() {
        let a = vec!["A".to_string()];
        let plain = Cfg::default();
        let style = "the style rules are left out (a pour not crossed for nothing, a pair side by side)";
        let stood = "A gives way no longer: with it giving way 3 nets stayed open";
        let ends = "every long pad is left by an end, its side dear to cross: with the side cheap 2 nets stayed open";
        // (the marks: nets standing, long pads left by their ends, the style passes left out)
        assert_eq!(said((None, None, None), &[], &plain), "");
        assert_eq!(said((Some(3), None, None), &a, &plain), stood);
        assert_eq!(said((None, None, Some(2)), &[], &plain), format!("{}: with them 2 nets stayed open", style));
        assert_eq!(said((None, Some(2), None), &[], &plain), ends);
        // the nets first, then what was done to the style
        assert_eq!(said((Some(3), None, Some(1)), &a, &plain), format!("{}; {}: with them 1 nets stayed open", stood, style));
        assert_eq!(said((Some(3), Some(2), None), &a, &plain), format!("{}; {}", stood, ends));
        // (a net the run's own settings let stand is not one the run let stand)
        let own = Cfg { stand: vec!["X".to_string()], ..Cfg::default() };
        assert_eq!(said((Some(3), None, None), &["X".to_string(), "A".to_string()], &own), stood);
    }

    #[test]
    fn the_run_names_the_nets_it_let_stand() {
        let names = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(stood_note(&names(&["A"]), &[], 1), "A gives way no longer: with it giving way 1 nets stayed open");
        // (not a net the settings came with)
        assert_eq!(stood_note(&names(&["X", "A", "B"]), &names(&["X"]), 2), "A, B give way no longer: with them giving way 2 nets stayed open");
    }

    #[test]
    fn the_board_kept_says_which_routings_it_came_by() {
        assert_eq!(marks(&[]), (None, None, None));
        assert_eq!(marks(&[(Again::Stand, 1)]), (Some(1), None, None));
        assert_eq!(marks(&[(Again::Ends, 2)]), (None, Some(2), None));
        assert_eq!(marks(&[(Again::Stand, 3), (Again::Free, 1)]), (Some(3), None, Some(1)));
        assert_eq!(marks(&[(Again::Stand, 3), (Again::Ends, 2)]), (Some(3), Some(2), None));
        // (the board with every long pad left by its end is not the board kept where a later one is)
        assert_eq!(marks(&[(Again::Ends, 2), (Again::Free, 1)]), (None, None, Some(1)));
    }
}
