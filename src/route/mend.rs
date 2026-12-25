//! Mending: after the rounds, a net that is still open is laid through what stands in its way, the
//! straight way first and then through the least of it, what it went through is routed again round it,
//! and the move is kept only when fewer pads are open after it than before. Else everything it touched
//! goes back exactly as it was.

use super::{Router, Track};
use crate::field::DynObj;
use std::collections::HashMap;

/// A job's copper, to put back.
struct Kept {
    objs: Vec<DynObj>,
    tracks: Vec<Track>,
    moved: Vec<((u8, u16, u16), (f64, f64))>,
    paths: Vec<(Vec<(u8, u16, u16)>, Option<usize>, Option<usize>)>,
    rough: bool,
    ends: (u32, u32),
    vias: Vec<(u16, u16)>,
    small: Vec<(u16, u16)>,
    small_links: Vec<usize>,
    nodes: usize,
    open: Vec<usize>,
    done: bool,
    loose: Vec<(f64, f64)>,
    pour_pads: Vec<u32>,
    pour_ends: Vec<(u32, u32)>,
    pour_leans: Vec<u32>,
    walled: Vec<usize>,
    walled_loose: usize,
    trunk: Option<super::duo::Trunk>,
    stood: bool,
    locked: bool,
    rest: Option<super::tear::Rest>,
}

/// The board's copper as it stands: every job's, and what the router keeps about it.
pub(super) struct Board {
    jobs: Vec<Kept>,
    deps: Vec<Vec<usize>>,
    net_vias: Vec<Vec<(u16, u16)>>,
    via_owner: HashMap<(u16, u16, u16), usize>,
    /// (a net's laying writes the nodes where it lays only its own via: `route_tree`)
    full_at: std::collections::HashSet<(u16, usize, usize)>,
    /// (and what became of each guide, the last time its net was laid: `lay_guide`)
    guided: Vec<super::Guided>,
    pairs: PairsKept,
}

/// What the router keeps about the stated bypass pairs: a pair's job is laid, locked and noted by its
/// net's job (`route_net`), so a try that lays a net can lay a pair.
struct PairsKept {
    job: std::collections::BTreeMap<usize, (usize, Option<(usize, Vec<super::Node>)>)>,
    to: HashMap<usize, Vec<usize>>,
    fig: HashMap<usize, super::PairFig>,
    ok: Vec<usize>,
    why: HashMap<usize, String>,
    room: Vec<(usize, usize)>,
    near_not: Vec<(usize, usize, String)>,
}

impl Board {
    /// Job k as the board kept it: its track (mm), its vias, whether it was done, its open pads.
    pub(super) fn of(&self, k: usize) -> (f64, usize, bool, usize) {
        let j = &self.jobs[k];
        (j.tracks.iter().map(|t| t.length()).sum(), j.vias.len(), j.done, j.open.len())
    }

    /// Did job k stand, whole or in part, on copper the board came with?
    pub(super) fn stands(&self, k: usize) -> bool {
        self.jobs[k].stood || self.jobs[k].rest.is_some()
    }
}

impl Router {
    pub(super) fn keep(&self) -> Board {
        let jobs = self
            .jobs
            .iter()
            .map(|j| Kept {
                objs: j.objs.iter().map(|&id| self.f.objs[id as usize].clone()).collect(),
                tracks: j.tracks.clone(),
                moved: j.moved.clone(),
                paths: j.paths.clone(),
                rough: j.rough,
                ends: j.ends,
                vias: j.vias.clone(),
                small: j.small.clone(),
                small_links: j.small_links.clone(),
                nodes: j.nodes,
                open: j.open.clone(),
                done: j.done,
                loose: j.loose.clone(),
                pour_pads: j.pour_pads.clone(),
                pour_ends: j.pour_ends.clone(),
                pour_leans: j.pour_leans.clone(),
                walled: j.walled.clone(),
                walled_loose: j.walled_loose,
                trunk: j.trunk.clone(),
                stood: j.stood,
                locked: j.locked,
                rest: j.rest.clone(),
            })
            .collect();
        let pairs = PairsKept {
            job: self.bypass_job.clone(),
            to: self.bypass_to.clone(),
            fig: self.bypass_fig.clone(),
            ok: self.bypass_ok.clone(),
            why: self.bypass_why.clone(),
            room: self.room.clone(),
            near_not: self.near_not.clone(),
        };
        Board { jobs, deps: self.deps.clone(), net_vias: self.net_vias.clone(), via_owner: self.via_owner.clone(), full_at: self.full_at.clone(), guided: self.guided.clone(), pairs }
    }

    /// Every job in `touched` back as the board kept it.
    pub(super) fn put_back(&mut self, was: Board, touched: &[usize]) {
        for &k in touched {
            let objs = std::mem::take(&mut self.jobs[k].objs);
            // (a pair's track laid in the try is locked, `route_pair`: it comes up like the rest)
            self.f.set_locked(&objs, false);
            self.f.remove_objs(&objs);
            self.drop_rest(k);
        }
        self.pairs.retain(|p| !touched.contains(&p.0) && !touched.contains(&p.1));
        for &k in touched {
            let s = &was.jobs[k];
            let ids: Vec<u32> = s.objs.iter().map(|o| self.f.add_obj(o.clone())).collect();
            let job = &mut self.jobs[k];
            job.objs = ids;
            job.tracks = s.tracks.clone();
            job.moved = s.moved.clone();
            job.paths = s.paths.clone();
            job.rough = s.rough;
            job.ends = s.ends;
            job.vias = s.vias.clone();
            job.small = s.small.clone();
            job.small_links = s.small_links.clone();
            job.nodes = s.nodes;
            job.open = s.open.clone();
            job.done = s.done;
            job.loose = s.loose.clone();
            job.pour_pads = s.pour_pads.clone();
            job.pour_ends = s.pour_ends.clone();
            job.pour_leans = s.pour_leans.clone();
            job.walled = s.walled.clone();
            job.walled_loose = s.walled_loose;
            job.trunk = s.trunk.clone();
            job.clash_cells.clear();
            // (copper that stood as the board came stands so again, whole or what was left of it)
            job.locked = s.locked;
            job.stood = s.stood;
            if let Some(r) = &s.rest {
                self.jobs[k].rest = Some(r.clone());
                self.stand_rest(k);
            }
        }
        self.deps = was.deps;
        self.net_vias = was.net_vias;
        self.via_owner = was.via_owner;
        self.full_at = was.full_at;
        self.guided = was.guided;
        self.bypass_job = was.pairs.job;
        self.bypass_to = was.pairs.to;
        self.bypass_fig = was.pairs.fig;
        self.bypass_ok = was.pairs.ok;
        self.bypass_why = was.pairs.why;
        self.room = was.pairs.room;
        self.near_not = was.pairs.near_not;
    }

    /// A try is over: every job routed in it and every job lifted in it is touched, whoever routed or
    /// lifted it (`route_job`, `route_duo` and `lift` note them while the try is on: `touch`). A job's
    /// route lays and lifts other jobs' copper too: a net's job lays its pads' bypass pairs, a net of a
    /// pair lays the pair's other net with it and lifts what that one had (`route_net`, `route_duo`),
    /// and a net laid first lifts what its way ran through (`press`). A job that was locked when the
    /// try began is not one of them: nothing lifts it (`lift` refuses a locked job) and its route lays
    /// nothing.
    pub(super) fn note_routed(&mut self, was: &Board, touched: &mut Vec<usize>) {
        for k in self.routed.take().unwrap_or_default() {
            if !was.jobs[k].locked && !touched.contains(&k) {
                touched.push(k);
            }
        }
    }

    pub(super) fn open_pads(&self) -> usize {
        self.jobs.iter().map(|j| j.open.len()).sum()
    }

    /// Lift job j and what leans on it; every job lifted is added to `touched` and returned.
    pub(super) fn lift_noting(&mut self, j: usize, touched: &mut Vec<usize>) -> Vec<usize> {
        let up = self.lift(j);
        for &v in &up {
            if !touched.contains(&v) {
                touched.push(v);
            }
        }
        up
    }

    /// Job j laid whole: through other nets' copper to learn what stands in its way, those lifted, j laid
    /// again in the room they left (and drawn tight, which a path through other copper is not), then
    /// they round it; one of them that then finds no way is laid the same way, `depth` deep, but never
    /// through a job laid on the way here (`fixed`). There are two ways through. The straight one, at
    /// the first day's price: the cheapest way there, and a way through copper pays for every node of
    /// it, so it is a short way through what lies between the pads. And, with `least`, the one a round
    /// would search (`solve`): at the price the rounds ended on, which is higher the more rounds there
    /// were, so that it goes round more and through less; and where that finds nothing, at the first
    /// day's price. False when that cannot be done; the copper is then left as it fell and the caller
    /// puts the board back.
    fn lay_whole(&mut self, j: usize, depth: u32, least: bool, fixed: &mut Vec<usize>, touched: &mut Vec<usize>) -> bool {
        if self.out_of_time() || self.jobs[j].locked {
            return false;
        }
        let mut again = self.lift_noting(j, touched);
        self.strict = false;
        let pressure = self.pressure;
        if !least {
            self.pressure = 1.0;
        }
        self.route_job(j);
        self.strict = true;
        self.pressure = pressure;
        let victims: Vec<usize> = self.pairs.iter().filter_map(|p| if p.0 == j { Some(p.1) } else if p.1 == j { Some(p.0) } else { None }).collect();
        // (whose copper it went through: should this way fail, the next try goes through another's: `mend`)
        for &v in &victims {
            if !self.tried.contains(&self.jobs[v].net) {
                self.tried.push(self.jobs[v].net);
            }
        }
        if self.for_room(j) || victims.iter().any(|&v| self.jobs[v].locked || fixed.contains(&v)) {
            return false;
        }
        for v in victims {
            for w in self.lift_noting(v, touched) {
                if !again.contains(&w) {
                    again.push(w);
                }
            }
        }
        for w in self.lift_noting(j, touched) {
            if !again.contains(&w) {
                again.push(w);
            }
        }
        again.retain(|&w| w != j);
        again.sort();
        self.route_job(j);
        if self.for_room(j) || self.clashing(j) {
            return false;
        }
        fixed.push(j);
        for &w in &again {
            self.route_job(w);
        }
        for w in again {
            if self.for_room(w) && (depth == 0 || !self.lay_whole(w, depth - 1, least, fixed, touched)) {
                return false;
            }
        }
        true
    }

    /// What stands in the way of each job still open for want of room (`Job::blockers`): the job is laid
    /// once more, free to run through other nets' copper, the nets it runs through and where are noted,
    /// and the board is put back as it was. Run last, on the board as it will be handed over; the first
    /// dozen open jobs are asked, as the report names a dozen.
    pub(crate) fn blame(&mut self) {
        let open: Vec<usize> = (0..self.jobs.len()).filter(|&j| self.for_room(j) && !self.jobs[j].locked).take(12).collect();
        for j in open {
            if self.out_of_time() {
                return;
            }
            let was = self.keep();
            let mut touched: Vec<usize> = Vec::new();
            self.lift_noting(j, &mut touched);
            self.strict = false;
            let pressure = std::mem::replace(&mut self.pressure, 1.0);
            self.routed = Some(Vec::new());
            self.route_job(j);
            self.note_routed(&was, &mut touched);
            self.strict = true;
            self.pressure = pressure;
            let net = self.jobs[j].net;
            let reach = self.t_min(net) as f64 * crate::field::TICK + 1e-6;
            let per = self.f.w * self.f.h;
            let mut who: Vec<(u16, (f64, f64))> = Vec::new();
            for &ci in &self.jobs[j].clash_cells {
                let (l, y, x) = (ci / per, (ci % per) / self.f.w, ci % self.f.w);
                let mut hit: Vec<(u32, u16)> = Vec::new();
                self.foreign_near(l, y, x, net, reach, &mut hit);
                for (_, n) in hit {
                    if !who.iter().any(|w| w.0 == n) {
                        who.push((n, (self.f.wx(x), self.f.wy(y))));
                    }
                }
            }
            self.put_back(was, &touched);
            self.jobs[j].blockers = who;
        }
    }

    /// The nets the rounds left open, one at a time, the one with the fewest pads open first. The board
    /// is whole and nothing clashes when this starts, and the same when it ends.
    pub(crate) fn mend(&mut self) {
        let n = self.jobs.len();
        for _ in 0..3 {
            // (a job open only where the board walls a pad in cannot be mended)
            let mut todo: Vec<usize> = (0..n).filter(|&j| self.for_room(j) && !self.jobs[j].locked).collect();
            todo.sort_by_key(|&j| (self.jobs[j].open.len(), j));
            let mut better = false;
            for j in todo {
                if self.out_of_time() {
                    return;
                }
                if !self.for_room(j) {
                    continue;
                }
                // The straight way first: it is the short one, and it leaves the most room to the
                // nets still to be mended. Where what it went through cannot be laid round it, the way
                // through the least copper is next: fewer nets have to find another way. A way through
                // one neighbour's copper that does not work out is not the only one: the last try keeps
                // off the nets that one went through, and goes through another's (a rail that took the
                // room in front of a row of pads, and that no net has clashed with)
                for t in 0..3 {
                    let least = t > 0;
                    let before = self.open_pads();
                    let was = self.keep();
                    let (mut touched, mut fixed): (Vec<usize>, Vec<usize>) = (Vec::new(), Vec::new());
                    self.tried.clear();
                    self.routed = Some(Vec::new());
                    let whole = self.lay_whole(j, 2, least, &mut fixed, &mut touched);
                    self.note_routed(&was, &mut touched);
                    let ok = whole && !touched.iter().any(|&k| self.clashing(k)) && self.open_pads() < before;
                    if self.cfg.verbose {
                        eprintln!("  mend {}: {} jobs touched, {} pads open before, {} after: {}", self.sc.nets[self.jobs[j].net as usize].name, touched.len(), before, self.open_pads(), if ok { "kept" } else { "put back" });
                    }
                    if ok {
                        self.mended.push(self.jobs[j].net);
                        better = true;
                        break;
                    }
                    self.put_back(was, &touched);
                    let more: Vec<u16> = std::mem::take(&mut self.tried).into_iter().filter(|n| !self.shun.contains(n)).collect();
                    if more.is_empty() || self.out_of_time() {
                        break;
                    }
                    // (the straight way's nets are not kept off: the way through the least copper is
                    // searched free, and may have to go through one of them. Where the rounds ended on
                    // a price no higher than the first day's, that search would go round no more than
                    // the straight one: its nets are kept off at once, and each try keeps off what the
                    // tries before it went through)
                    if least || self.pressure <= 1.0 {
                        self.shun.extend(more);
                    }
                }
                self.shun.clear();
            }
            if !better {
                break;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::route::{route, Cfg};
    use crate::scene::Scene;

    #[test]
    fn what_is_put_back_is_the_board_as_it_was() {
        let text = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/scenes/every_field.json")).unwrap();
        let mut r = route(Scene::from_json(&crate::json::parse(&text).unwrap()).unwrap(), &Cfg::default()).unwrap().router;
        let sum = |r: &crate::route::Router| {
            let copper: Vec<(usize, usize, usize, usize)> = r.jobs.iter().map(|j| (j.objs.len(), j.tracks.len(), j.vias.len(), j.open.len())).collect();
            let alive = r.f.objs.iter().filter(|o| o.alive).count();
            let cells: u64 = r.f.cells.iter().map(|c| c.dd1 as u64 + c.dd2 as u64).sum();
            let links: Vec<Vec<usize>> = r.jobs.iter().map(|j| j.small_links.clone()).collect();
            (copper, alive, cells, r.net_vias.clone(), r.deps.clone(), links, r.full_at.clone())
        };
        let before = sum(&r);
        let was = r.keep();
        // a job with copper and one that leans on another, lifted and put back
        let mut touched = Vec::new();
        for j in (0..r.jobs.len()).filter(|&j| !r.jobs[j].objs.is_empty()).take(3).collect::<Vec<_>>() {
            r.lift_noting(j, &mut touched);
        }
        assert!(!touched.is_empty() && sum(&r) != before);
        // (what a net's laying writes beside its copper: the links it laid with the smaller via, and the
        // nodes where it lays only its own)
        let k = touched[0];
        r.jobs[k].small_links.push(0);
        r.full_at.insert((r.jobs[k].net, 1, 1));
        r.put_back(was, &touched);
        assert!(sum(&r) == before, "the copper, the field and what the router keeps about them are as they were");
        // a job lifted while a try is on is one the try touched, whoever lifts it: a job's own routing
        // lifts other jobs, and not through `lift_noting`
        let was = r.keep();
        let mut touched = Vec::new();
        r.routed = Some(Vec::new());
        let j = (0..r.jobs.len()).find(|&j| !r.jobs[j].objs.is_empty()).unwrap();
        let up = r.lift(j);
        r.note_routed(&was, &mut touched);
        assert!(!up.is_empty() && up.iter().all(|k| touched.contains(k)) && sum(&r) != before, "what was lifted is touched");
        r.put_back(was, &touched);
        assert!(sum(&r) == before, "and goes back with the rest");
    }

    /// A guide's record (`Router::guided`) says what became of the guide the last time its net was laid:
    /// laid, or which leg had no way, and where each checkpoint is passed. A try that lifts the net and
    /// lays it again writes that record anew. Put back, the track is the one that stood, and the record
    /// is the one that went with it: the report says of the guide what it said before the try.
    #[test]
    fn a_guide_laid_again_in_a_try_is_put_back_with_what_it_said() {
        use crate::field::{DynObj, Kind, NO_JOB};
        use crate::route::Guide;
        let text = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/scenes/guide_round.json")).unwrap();
        // (S from S1 to S2 through a checkpoint on the back, under W's copper on the front)
        let cfg = Cfg { nets: vec!["S".into()], guides: vec![Guide { net: "S".into(), from: "S1.1".into(), to: "S2.1".into(), through: vec![(10.0, 3.0, Some("B.Cu".into()))] }], ..Cfg::default() };
        let mut r = route(Scene::from_json(&crate::json::parse(&text).unwrap()).unwrap(), &cfg).unwrap().router;
        let said = |r: &crate::route::Router| -> Vec<String> { r.guides_said().into_iter().map(|g| g.2).collect() };
        let j = (0..r.jobs.len()).find(|&j| !r.jobs[j].objs.is_empty()).unwrap();
        let before = (said(&r), r.guided[0].laid, r.jobs[j].tracks.len(), r.jobs[j].vias.len());
        assert!(before.1.is_some() && r.guided[0].failed.is_none() && before.0[0].contains("laid as one track"), "{:?}", before);
        // a try: the net is lifted, and copper of another net stands across the back when it is laid
        // again, further from the checkpoint than a checkpoint is moved. The leg to it has no way
        let was = r.keep();
        let mut touched = Vec::new();
        r.lift_noting(j, &mut touched);
        let other = r.sc.nets.iter().position(|n| n.name == "W").unwrap() as u16;
        let wall = r.f.add_obj(DynObj { kind: Kind::Track, net: other, job: NO_JOB, locked: false, layer: 1, ax: 10.0, ay: 0.5, bx: 10.0, by: 11.5, r: 3.0, alive: true });
        r.route_job(j);
        assert!(r.jobs[j].objs.is_empty() && r.guided[0].laid.is_none() && said(&r)[0].contains("not laid: leg 1 of 2"), "{:?}", said(&r));
        // the try is refused: what stood in the way goes with it, and the board is put back
        r.f.remove_objs(&[wall]);
        r.put_back(was, &touched);
        assert_eq!((said(&r), r.guided[0].laid, r.jobs[j].tracks.len(), r.jobs[j].vias.len()), before, "the track stands as it stood, and the guide says what it said");
        assert!(r.guided[0].failed.is_none());
    }

    /// A try that lays a net lays that net's stated bypass pair too, in the pair's own job, and locks it
    /// (`route_net`). Put back, the pair's track is gone with the rest and its job is as it was.
    #[test]
    fn a_pair_laid_in_a_try_is_put_back_with_it() {
        let pad = |r: &str, x: f64, y: f64| {
            let h = 0.3;
            format!(
                r#"{{"ref": "{r}", "num": "1", "net": "VCC", "at": [{x}, {y}], "fp": [{x}, {y}], "size": [0.6, 0.6], "tht": false, "shape": {{"poly": [[{}, {}], [{}, {}], [{}, {}], [{}, {}]], "r": 0}}}}"#,
                x - h, y - h, x + h, y - h, x + h, y + h, x - h, y + h
            )
        };
        // a capacitor C1 and the pin U1 it is stated on, 2 mm apart, and a third pad of the net
        let text = format!(
            r#"{{"version": 2, "units": "mm", "stack": {{"copper": ["F.Cu", "B.Cu"]}},
 "outline": [{{"line": [0, 0, 12, 0]}}, {{"line": [12, 0, 12, 8]}}, {{"line": [12, 8, 0, 8]}}, {{"line": [0, 8, 0, 0]}}],
 "rules": {{"track": 0.2, "clearance": 0.2, "via": 0.6, "drill": 0.3, "edge": 0.3, "hole_clearance": 0.25}},
 "nets": [{{"name": "VCC"}}],
 "pads": [{}, {}, {}],
 "keepouts": [],
 "copper": {{"tracks": [], "vias": [], "zones": []}}}}"#,
            pad("C1", 4.0, 3.0),
            pad("U1", 6.0, 3.0),
            pad("R1", 9.0, 6.0)
        );
        let p = vec![("C1.1".to_string(), "U1.1".to_string())];
        let cfg = Cfg { near: p.clone(), bypass: p, ..Cfg::default() };
        let mut r = route(Scene::from_json(&crate::json::parse(&text).unwrap()).unwrap(), &cfg).unwrap().router;
        let pj = (0..r.jobs.len()).find(|&j| r.jobs[j].kind.name == crate::route::bypass::PAIR.name).expect("the pair has a job");
        let j = (0..r.jobs.len()).find(|&j| j != pj && r.jobs[j].net == r.jobs[pj].net).expect("and its net another");
        assert!(r.jobs[pj].locked && !r.jobs[pj].objs.is_empty(), "the route laid the pair's track and locked it");
        // the board as `mend` can find it: the pair's track given up (as `yield_pairs` gives one up), its net lifted
        let k = *r.bypass_job.iter().find(|x| x.1 .0 == pj).unwrap().0;
        r.jobs[pj].locked = false;
        let objs = r.jobs[pj].objs.clone();
        r.f.set_locked(&objs, false);
        r.lift(pj);
        r.lift(j);
        r.jobs[pj].done = false;
        r.bypass_job.insert(k, (pj, None));
        let sum = |r: &crate::route::Router| {
            let copper: Vec<(usize, usize, usize, usize, bool)> = r.jobs.iter().map(|j| (j.objs.len(), j.tracks.len(), j.vias.len(), j.open.len(), j.locked)).collect();
            let alive = r.f.objs.iter().filter(|o| o.alive).count();
            let locked = r.f.objs.iter().filter(|o| o.alive && o.locked).count();
            let cells: u64 = r.f.cells.iter().map(|c| c.dd1 as u64 + c.dd2 as u64).sum();
            let laid: Vec<bool> = r.bypass_job.values().map(|x| x.1.is_some()).collect();
            let mut figs: Vec<(usize, u64, u64, String, Option<u64>, Option<u64>, Option<usize>, bool)> =
                r.bypass_fig.iter().map(|(b, f)| (*b, f.gap.to_bits(), f.reach.to_bits(), f.other.clone(), f.mm.map(f64::to_bits), f.nh.map(f64::to_bits), f.to, f.pour)).collect();
            figs.sort();
            let pairs = (laid, r.bypass_ok.clone(), r.room.clone(), r.bypass_to.clone(), r.bypass_why.clone(), r.near_not.clone(), figs);
            (copper, alive, locked, cells, pairs, r.net_vias.clone(), r.deps.clone(), r.via_owner.clone())
        };
        let before = sum(&r);
        assert!(r.jobs[pj].objs.is_empty() && r.jobs[j].objs.is_empty());
        // a try, as `lay_whole` makes one
        let was = r.keep();
        let mut touched = Vec::new();
        r.routed = Some(Vec::new());
        r.lift_noting(j, &mut touched);
        r.strict = false;
        r.route_job(j);
        r.strict = true;
        r.note_routed(&was, &mut touched);
        assert!(r.jobs[pj].locked && !r.jobs[pj].objs.is_empty(), "the net's job laid the pair's track, in the pair's own job");
        assert!(touched.contains(&pj), "and the pair's job is one the try touched");
        // (what `keep` holds beside the jobs' copper, each written here by hand: this try writes most of
        // it as it was, so a line gone from `put_back` would go unseen. One capacitor on the pin: what
        // the pair is joined to is its pin in the try as before it; where a second capacitor's track
        // stands by then the pair goes on from that one, `chain`, and `route_pair` writes it)
        r.bypass_to.insert(k, Vec::new());
        r.bypass_fig.clear();
        r.bypass_ok.push(usize::MAX);
        r.bypass_why.insert(usize::MAX, String::new());
        r.room.push((usize::MAX, usize::MAX));
        r.near_not.push((usize::MAX, usize::MAX, String::new()));
        r.via_owner.insert((u16::MAX, 0, 0), usize::MAX);
        r.put_back(was, &touched);
        assert!(!r.jobs[pj].locked && r.jobs[pj].objs.is_empty(), "put back, the pair's track is gone and its job is not locked");
        assert!(sum(&r) == before, "the copper, the locks, the field and what the router keeps about the pairs are as they were");
        // once through `blame`, which makes the same try for a net open for want of room and always
        // puts it back
        let open = (0..r.sc.pads.len()).find(|&p| r.sc.pads[p].ref_ == "R1").unwrap();
        r.jobs[j].open = vec![open];
        let before = sum(&r);
        assert!(r.for_room(j));
        r.blame();
        assert!(!r.jobs[pj].locked && r.jobs[pj].objs.is_empty(), "blame's try laid the pair's track and took it up again");
        assert!(sum(&r) == before, "and the board is as blame found it");
    }

    /// A pair's routing lays both nets' jobs (`route_duo`). The one that is not being routed, with
    /// nothing to lift, is laid without `route_job` or `lift`: it is touched all the same, and goes back.
    #[test]
    fn a_pairs_other_net_laid_in_a_try_is_put_back_with_it() {
        let text = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/scenes/pair.json")).unwrap();
        let mut r = route(Scene::from_json(&crate::json::parse(&text).unwrap()).unwrap(), &Cfg::default()).unwrap().router;
        let (pj, nj) = (r.net_job(r.duos[0].p).unwrap(), r.net_job(r.duos[0].n).unwrap());
        assert!(r.jobs[pj].trunk.is_some() && r.jobs[nj].trunk.is_some(), "the route laid the pair side by side");
        // the board as `mend` can find it: the pair up, both nets open
        r.lift(pj);
        assert!(r.jobs[pj].objs.is_empty() && r.jobs[nj].objs.is_empty() && !r.jobs[nj].done, "the mate comes up with the lead");
        let sum = |r: &crate::route::Router| {
            let copper: Vec<(usize, usize, usize, bool)> = r.jobs.iter().map(|j| (j.objs.len(), j.tracks.len(), j.vias.len(), j.done)).collect();
            (copper, r.f.objs.iter().filter(|o| o.alive).count(), r.net_vias.clone(), r.deps.clone())
        };
        let before = sum(&r);
        // a try by each of the two nets: the other is laid with it
        for (j, other) in [(pj, nj), (nj, pj)] {
            let was = r.keep();
            let mut touched = Vec::new();
            r.routed = Some(Vec::new());
            r.lift_noting(j, &mut touched);
            r.route_job(j);
            r.note_routed(&was, &mut touched);
            assert!(!r.jobs[other].objs.is_empty() && sum(&r) != before, "the net's routing laid the pair's other net");
            assert!(touched.contains(&other), "which is touched, though nothing lifted it and it was not the job routed");
            r.put_back(was, &touched);
            assert!(sum(&r) == before, "and the board is as the try found it");
        }
    }

    /// The two ways through, and their order. The straight way goes through whatever lies between the
    /// pads, at the first day's price. The other goes through the least of other nets' copper, at the
    /// price the rounds ended on: a track it can go round is gone round, though at the first day's
    /// price going through it is the shorter way. The mending tries the straight way first and keeps
    /// it where the nets it went through can be laid round it; where one of them cannot, the way
    /// through the least copper is next.
    #[test]
    fn the_straight_way_first_then_the_way_through_the_least_copper() {
        let pad = |r: &str, net: &str, x: f64, y: f64| {
            let h = 0.3;
            format!(
                r#"{{"ref": "{r}", "num": "1", "net": "{net}", "at": [{x}, {y}], "fp": [{x}, {y}], "size": [0.6, 0.6], "tht": false, "shape": {{"poly": [[{}, {}], [{}, {}], [{}, {}], [{}, {}]], "r": 0}}}}"#,
                x - h, y - h, x + h, y - h, x + h, y + h, x - h, y + h
            )
        };
        // One layer and no via. B's pads stand at the board's two edges, and laid straight its track
        // parts A's pads: there is no way round it. C's track stands beside it and ends 14 mm either
        // side of A's line: the way round its end is some 24 mm the longer, and the way through it
        // costs 11 to 15 mm at the first day's price. Laid straight, A parts the pads of both, and
        // each has a way round A's ends, past its pads. `shut` puts A's pads at the board's edges:
        // no track passes the east one and a single track the west one, so of B and C one has no way
        // round A.
        let board = |shut: bool| {
            let text = format!(
                r#"{{"version": 2, "units": "mm", "stack": {{"copper": ["F.Cu", "B.Cu"]}},
 "outline": [{{"line": [0, 0, 16, 0]}}, {{"line": [16, 0, 16, 34]}}, {{"line": [16, 34, 0, 34]}}, {{"line": [0, 34, 0, 0]}}],
 "rules": {{"track": 0.2, "clearance": 0.15, "via": 0.6, "drill": 0.3, "edge": 0.3, "hole_clearance": 0.25}},
 "nets": [{{"name": "A"}}, {{"name": "B"}}, {{"name": "C"}}],
 "pads": [{}, {}, {}, {}, {}, {}],
 "keepouts": [{{"layers": ["B.Cu"], "poly": [[0, 0], [16, 0], [16, 34], [0, 34]], "forbid": ["tracks"]}},
              {{"layers": ["F.Cu", "B.Cu"], "poly": [[0, 0], [16, 0], [16, 34], [0, 34]], "forbid": ["vias"]}}],
 "copper": {{"tracks": [], "vias": [], "zones": []}}}}"#,
                pad("A1", "A", if shut { 1.2 } else { 2.0 }, 17.0),
                pad("A2", "A", if shut { 15.2 } else { 14.0 }, 17.0),
                pad("B1", "B", 6.0, 0.7),
                pad("B2", "B", 6.0, 33.3),
                pad("C1", "C", 10.0, 3.0),
                pad("C2", "C", 10.0, 31.0)
            );
            let mut r = route(Scene::from_json(&crate::json::parse(&text).unwrap()).unwrap(), &Cfg::default()).unwrap().router;
            let job = |r: &crate::route::Router, name: &str| (0..r.jobs.len()).find(|&j| r.sc.nets[r.jobs[j].net as usize].name == name).unwrap();
            let (ja, jb, jc) = (job(&r, "A"), job(&r, "B"), job(&r, "C"));
            // the board as the mending finds it: B and C laid straight, A open between its pads; and the
            // price a board's rounds end on, some rounds in
            for j in [ja, jb, jc] {
                r.lift(j);
            }
            r.strict = true;
            for j in [jb, jc, ja] {
                r.route_job(j);
            }
            assert!(r.for_room(ja) && r.jobs[jb].open.is_empty() && r.jobs[jc].open.is_empty(), "A is open, the others laid");
            r.pressure = 8.0;
            (r, ja, jb, jc)
        };
        let mm = |r: &crate::route::Router, j: usize| r.jobs[j].tracks.iter().map(|t| t.length()).sum::<f64>();
        let whole = |r: &crate::route::Router| r.jobs.iter().all(|j| j.open.is_empty());
        let (mut r, ja, jb, jc) = board(false);
        let (nb, nc) = (r.jobs[jb].net, r.jobs[jc].net);
        // one try by each way, as `mend` makes it
        for least in [false, true] {
            let was = r.keep();
            let (mut fixed, mut touched) = (Vec::new(), Vec::new());
            r.tried.clear();
            r.routed = Some(Vec::new());
            let laid = r.lay_whole(ja, 0, least, &mut fixed, &mut touched);
            r.note_routed(&was, &mut touched);
            assert!(laid && fixed == vec![ja], "A is laid whole by either way");
            if least {
                assert!(r.tried == vec![nb], "by the least copper A goes through B, which it cannot go round, and round C: {:?}", r.tried);
            } else {
                assert!(r.tried.len() == 2 && r.tried.contains(&nb) && r.tried.contains(&nc), "straight, A goes through both: {:?}", r.tried);
            }
            r.put_back(was, &touched);
        }
        // the mending tries the straight way first, and keeps it: B and C go round A's two ends
        r.mend();
        assert!(whole(&r), "all three joined");
        assert!(mm(&r, ja) < 13.0, "A lies straight between its pads, 12 mm: {:.1}", mm(&r, ja));
        // Where one of the two has no way round A, the straight way ends there: the net's own way is
        // back through A, which is fixed, and it is not laid over it.
        let (mut r, ja, _, _) = board(true);
        let was = r.keep();
        let (mut fixed, mut touched) = (Vec::new(), Vec::new());
        r.tried.clear();
        r.routed = Some(Vec::new());
        let laid = r.lay_whole(ja, 2, false, &mut fixed, &mut touched);
        r.note_routed(&was, &mut touched);
        assert!(!laid && fixed == vec![ja], "the straight way ends at the net with no way round A: {:?}", fixed);
        r.put_back(was, &touched);
        // The mending puts it back, and the next way is the one through the least copper: through B,
        // which then has the west to itself, and round C's end
        r.mend();
        assert!(whole(&r), "all three joined");
        assert!(mm(&r, ja) > 35.0, "A goes round C's end: {:.1}", mm(&r, ja));
    }

    /// The last try keeps off the nets the one before went through. X and Y stand side by side across
    /// the board, each from one edge, and A has to go through one of them. Through X is the shorter
    /// way at either price, and X then has no way round A: A's first pad is at the board's edge and a
    /// wall stands between X and its second. Y has a way round that pad. So the straight way and the
    /// way through the least copper are both put back, and the last, keeping off X, goes through Y.
    #[test]
    fn the_last_try_keeps_off_the_nets_the_one_before_went_through() {
        let pad = |r: &str, net: &str, x: f64, y: f64| {
            let h = 0.3;
            format!(
                r#"{{"ref": "{r}", "num": "1", "net": "{net}", "at": [{x}, {y}], "fp": [{x}, {y}], "size": [0.6, 0.6], "tht": false, "shape": {{"poly": [[{}, {}], [{}, {}], [{}, {}], [{}, {}]], "r": 0}}}}"#,
                x - h, y - h, x + h, y - h, x + h, y + h, x - h, y + h
            )
        };
        // One layer and no via. X runs up from the south edge to y 24 and Y, 0.6 mm east of it, down
        // from the north edge to y 20: no track passes between the two or round either. A's line
        // crosses X alone; the way through Y is round X's end, some 15 mm the longer. A keep-out of
        // tracks from the south edge to just under A's line stands east of X.
        let text = format!(
            r#"{{"version": 2, "units": "mm", "stack": {{"copper": ["F.Cu", "B.Cu"]}},
 "outline": [{{"line": [0, 0, 16, 0]}}, {{"line": [16, 0, 16, 34]}}, {{"line": [16, 34, 0, 34]}}, {{"line": [0, 34, 0, 0]}}],
 "rules": {{"track": 0.2, "clearance": 0.15, "via": 0.6, "drill": 0.3, "edge": 0.3, "hole_clearance": 0.25}},
 "nets": [{{"name": "A"}}, {{"name": "X"}}, {{"name": "Y"}}],
 "pads": [{}, {}, {}, {}, {}, {}],
 "keepouts": [{{"layers": ["B.Cu"], "poly": [[0, 0], [16, 0], [16, 34], [0, 34]], "forbid": ["tracks"]}},
              {{"layers": ["F.Cu", "B.Cu"], "poly": [[0, 0], [16, 0], [16, 34], [0, 34]], "forbid": ["vias"]}},
              {{"layers": ["F.Cu"], "poly": [[10, 0], [10.4, 0], [10.4, 16.8], [10, 16.8]], "forbid": ["tracks"]}}],
 "copper": {{"tracks": [], "vias": [], "zones": []}}}}"#,
            pad("A1", "A", 0.7, 17.0),
            pad("A2", "A", 13.0, 17.0),
            pad("X1", "X", 8.0, 0.7),
            pad("X2", "X", 8.0, 24.0),
            pad("Y1", "Y", 8.6, 20.0),
            pad("Y2", "Y", 8.6, 33.3)
        );
        let mut r = route(Scene::from_json(&crate::json::parse(&text).unwrap()).unwrap(), &Cfg::default()).unwrap().router;
        let job = |r: &crate::route::Router, name: &str| (0..r.jobs.len()).find(|&j| r.sc.nets[r.jobs[j].net as usize].name == name).unwrap();
        let (ja, jx, jy) = (job(&r, "A"), job(&r, "X"), job(&r, "Y"));
        let (nx, ny) = (r.jobs[jx].net, r.jobs[jy].net);
        // the board as the mending finds it: X and Y laid straight, A open between its pads; and the
        // price a board's rounds end on, some rounds in
        for j in [ja, jx, jy] {
            r.lift(j);
        }
        r.strict = true;
        for j in [jx, jy, ja] {
            r.route_job(j);
        }
        assert!(r.for_room(ja) && r.jobs[jx].open.is_empty() && r.jobs[jy].open.is_empty(), "A is open, the others laid");
        r.pressure = 8.0;
        // a try by each way, as `mend` makes it: both go through X, which cannot be laid round A
        for least in [false, true] {
            let was = r.keep();
            let (mut fixed, mut touched) = (Vec::new(), Vec::new());
            r.tried.clear();
            r.routed = Some(Vec::new());
            let laid = r.lay_whole(ja, 2, least, &mut fixed, &mut touched);
            r.note_routed(&was, &mut touched);
            assert!(!laid && r.tried.contains(&nx) && !r.tried.contains(&ny), "A goes through X, not Y, and the try ends: {:?}", r.tried);
            r.put_back(was, &touched);
        }
        // the mending: the last try keeps off X, and A goes through Y, which goes round A's second pad
        r.mend();
        assert!(r.jobs.iter().all(|j| j.open.is_empty()), "all three joined");
        let mm: f64 = r.jobs[ja].tracks.iter().map(|t| t.length()).sum();
        assert!(mm > 20.0, "A goes round X's end and through Y: {:.1}", mm);
        assert!(r.shun.is_empty(), "and nothing is kept off once the net's tries are over");
    }

    /// Where the rounds ended on the first day's price the way through the least copper would be the
    /// straight way again, so the first try's nets are kept off at once and each try keeps off what
    /// the tries before it went through: three different ways, where there would be two.
    ///
    /// A wall parts the board, with four gaps of one track each. X, Y and Z go through a gap each; the
    /// fourth, at the south end, is free, and only Z can come to it without crossing a track. A's pads
    /// stand at the board's two edges, level with Y's gap: that is its straight way, X's gap is 8 mm
    /// north and Z's 20 mm south. Y's and X's pads stand at the two mouths of their gaps. With A in
    /// its gap Y's cheapest way is through A, which stays. With A in X's gap, and A and Y kept off, X
    /// is shut in between A's track, the wall and the board's edge. Z goes round by the free gap. So
    /// the third try joins A, and it has to be the third different one: tried twice, the straight way
    /// leaves only X's.
    #[test]
    fn at_the_first_days_price_each_try_keeps_off_what_the_tries_before_went_through() {
        let pad = |r: &str, net: &str, x: f64, y: f64| {
            let h = 0.3;
            format!(
                r#"{{"ref": "{r}", "num": "1", "net": "{net}", "at": [{x}, {y}], "fp": [{x}, {y}], "size": [0.6, 0.6], "tht": false, "shape": {{"poly": [[{}, {}], [{}, {}], [{}, {}], [{}, {}]], "r": 0}}}}"#,
                x - h, y - h, x + h, y - h, x + h, y + h, x - h, y + h
            )
        };
        // One layer and no via. The wall is 0.4 mm thick at x 5 and its gaps 0.4 mm high, at y 9 (X),
        // 17 (Y), 37 (Z) and 55 (free). Z's first pad stands at the west edge, so its track shuts the
        // south off from A; no gap lies north of X's.
        let wall: Vec<String> = [(0.0, 8.8), (9.2, 16.8), (17.2, 36.8), (37.2, 54.8), (55.2, 58.0)]
            .iter()
            .map(|&(y0, y1)| format!(r#"{{"layers": ["F.Cu"], "poly": [[4.8, {y0}], [5.2, {y0}], [5.2, {y1}], [4.8, {y1}]], "forbid": ["tracks"]}}"#))
            .collect();
        let text = format!(
            r#"{{"version": 2, "units": "mm", "stack": {{"copper": ["F.Cu", "B.Cu"]}},
 "outline": [{{"line": [0, 0, 10, 0]}}, {{"line": [10, 0, 10, 58]}}, {{"line": [10, 58, 0, 58]}}, {{"line": [0, 58, 0, 0]}}],
 "rules": {{"track": 0.2, "clearance": 0.15, "via": 0.6, "drill": 0.3, "edge": 0.3, "hole_clearance": 0.25}},
 "nets": [{{"name": "A"}}, {{"name": "X"}}, {{"name": "Y"}}, {{"name": "Z"}}],
 "pads": [{}, {}, {}, {}, {}, {}, {}, {}],
 "keepouts": [{{"layers": ["B.Cu"], "poly": [[0, 0], [10, 0], [10, 58], [0, 58]], "forbid": ["tracks"]}},
              {{"layers": ["F.Cu", "B.Cu"], "poly": [[0, 0], [10, 0], [10, 58], [0, 58]], "forbid": ["vias"]}},
              {}],
 "copper": {{"tracks": [], "vias": [], "zones": []}}}}"#,
            pad("A1", "A", 0.7, 17.0),
            pad("A2", "A", 9.3, 17.0),
            pad("X1", "X", 4.0, 9.0),
            pad("X2", "X", 6.0, 9.0),
            pad("Y1", "Y", 4.0, 17.0),
            pad("Y2", "Y", 6.0, 17.0),
            pad("Z1", "Z", 0.7, 38.0),
            pad("Z2", "Z", 6.5, 38.0),
            wall.join(", ")
        );
        let mut r = route(Scene::from_json(&crate::json::parse(&text).unwrap()).unwrap(), &Cfg::default()).unwrap().router;
        let job = |r: &crate::route::Router, name: &str| (0..r.jobs.len()).find(|&j| r.sc.nets[r.jobs[j].net as usize].name == name).unwrap();
        let (ja, jx, jy, jz) = (job(&r, "A"), job(&r, "X"), job(&r, "Y"), job(&r, "Z"));
        // the board as the mending finds it where no round came after the first pass: X, Y and Z each
        // through its gap, A open between its pads, the price the first day's, and no clash counted
        // (a cell through copper costs the same everywhere)
        for j in [ja, jx, jy, jz] {
            r.lift(j);
        }
        r.strict = true;
        for j in [jx, jy, jz, ja] {
            r.route_job(j);
        }
        r.wear.iter_mut().for_each(|w| *w = 0);
        r.pressure = 1.0;
        // the gap a job's track goes through the wall by: the one at y
        let by = |r: &crate::route::Router, j: usize, y: f64| {
            r.jobs[j].paths.iter().flat_map(|p| p.0.iter()).any(|n| (r.f.wx(n.2 as usize) - 5.0).abs() < 0.25 && (r.f.wy(n.1 as usize) - y).abs() < 0.5)
        };
        assert!(r.for_room(ja) && [jx, jy, jz].iter().all(|&j| r.jobs[j].open.is_empty()), "A is open, the others laid");
        assert!(by(&r, jx, 9.0) && by(&r, jy, 17.0) && by(&r, jz, 37.0), "X, Y and Z each through its gap");
        r.mended.clear();
        r.mend();
        assert!(r.jobs.iter().all(|j| j.open.is_empty()), "all four joined");
        assert_eq!(r.mended, vec![r.jobs[ja].net], "by a try for A");
        assert!(by(&r, ja, 37.0) && by(&r, jz, 55.0), "A goes through the gap that was Z's, and Z through the free one");
        assert!(by(&r, jx, 9.0) && by(&r, jy, 17.0), "X and Y lie where they lay");
    }

    /// A bus whose nets change order between a row of pads at the left and a row at the right, routed
    /// whole (the rounds, then the mending). The pads are 1 mm apart and `right` is the net of each
    /// pad at the right, top down. Between the rows stands a wall, `walls` its stretches (layer, from
    /// y, to y): what they leave are gaps for a track or a few.
    fn knot(w: f64, right: &[usize], walls: &[(&str, f64, f64)]) -> crate::route::Router {
        let n = right.len();
        let h = n as f64 + 1.0;
        let pad = |r: &str, i: usize, net: usize, x: f64| {
            let y = i as f64 + 1.0;
            format!(
                r#"{{"ref": "{r}", "num": "{}", "net": "N{net}", "at": [{x:.1}, {y:.1}], "fp": [{x:.1}, {y:.1}], "size": [0.6, 0.5], "tht": false, "shape": {{"poly": [[{:.2}, {:.2}], [{:.2}, {:.2}], [{:.2}, {:.2}], [{:.2}, {:.2}]], "r": 0}}}}"#,
                i + 1,
                x - 0.3,
                y - 0.25,
                x + 0.3,
                y - 0.25,
                x + 0.3,
                y + 0.25,
                x - 0.3,
                y + 0.25
            )
        };
        let pads: Vec<String> = (0..n).map(|i| pad("L", i, i, 1.2)).chain((0..n).map(|i| pad("R", i, right[i], w - 1.2))).collect();
        let nets: Vec<String> = (0..n).map(|i| format!(r#"{{"name": "N{i}"}}"#)).collect();
        let (x0, x1) = (w / 2.0 - 0.6, w / 2.0 + 0.6);
        let keep: Vec<String> = walls
            .iter()
            .map(|&(l, y0, y1)| format!(r#"{{"layers": ["{l}"], "poly": [[{x0:.1}, {y0:.1}], [{x1:.1}, {y0:.1}], [{x1:.1}, {y1:.1}], [{x0:.1}, {y1:.1}]], "forbid": ["tracks", "vias"]}}"#))
            .collect();
        let text = format!(
            r#"{{"version": 2, "units": "mm", "stack": {{"copper": ["F.Cu", "B.Cu"], "planes": []}},
 "outline": [{{"line": [0, 0, {w}, 0]}}, {{"line": [{w}, 0, {w}, {h}]}}, {{"line": [{w}, {h}, 0, {h}]}}, {{"line": [0, {h}, 0, 0]}}],
 "rules": {{"track": 0.2, "clearance": 0.15, "via": 0.6, "drill": 0.3, "edge": 0.3, "hole_clearance": 0.25, "hole_to_hole": 0.25}},
 "nets": [{}],
 "pads": [{}],
 "keepouts": [{}]}}"#,
            nets.join(", "),
            pads.join(", "),
            keep.join(", ")
        );
        route(Scene::from_json(&crate::json::parse(&text).unwrap()).unwrap(), &Cfg::default()).unwrap().router
    }

    /// A net laid whole one deeper goes the try's own way.
    ///
    /// The straight try: seven nets, and a wall with one gap on each layer. The rounds leave three
    /// nets open. N5's straight way goes through N1 and N3. N3 goes round it; N1 has no way round and
    /// is laid whole in its turn: straight, through N6, which goes round, and the try is kept. At the
    /// price the rounds ended on N1 would go through N3 and N6; N6 would have no way round, would go
    /// through N3 in its turn, and N3 would have none: N5 would stay open.
    ///
    /// The tries after it: five nets, and a wall with three gaps. The rounds leave N2 open. Both its
    /// ways go through N1, which has no way round and whose own way is back through N2: that ends
    /// the try. Straight, N1's way goes through N3 as well; by the least copper, through N2 alone.
    /// The last try keeps off what the second went through, so N1, and N2 goes through N3, which
    /// goes round. Were N1 laid straight in the second try too, N3 would be kept off with it, and N2
    /// would stay open.
    #[test]
    fn a_net_laid_whole_one_deeper_goes_the_trys_own_way() {
        let joined = |r: &crate::route::Router, name: &str| r.jobs.iter().filter(|j| r.sc.nets[j.net as usize].name == name).all(|j| j.open.is_empty());
        // (the nets a try of the mending joined: none where the rounds left it nothing to mend)
        let mended = |r: &crate::route::Router| r.mended.iter().map(|&n| r.sc.nets[n as usize].name.clone()).collect::<Vec<String>>();
        let r = knot(14.0, &[0, 5, 4, 3, 6, 2, 1], &[("F.Cu", 0.0, 6.2), ("F.Cu", 6.8, 8.0), ("B.Cu", 0.0, 0.6), ("B.Cu", 2.4, 8.0)]);
        assert!(["N5", "N3", "N1", "N6"].iter().all(|n| joined(&r, n)), "N5 is joined, and so are the three laid again for it");
        assert!(mended(&r).contains(&"N5".to_string()), "the rounds left N5 open, and a try of the mending joined it: {:?}", mended(&r));
        let r = knot(10.0, &[1, 4, 0, 2, 3], &[("F.Cu", 0.0, 0.3), ("F.Cu", 1.7, 6.0), ("B.Cu", 0.0, 2.7), ("B.Cu", 3.3, 5.2), ("B.Cu", 5.8, 6.0)]);
        assert!(r.jobs.iter().all(|j| j.open.is_empty()), "all five are joined");
        assert_eq!(mended(&r), ["N2"], "the rounds left N2 open, and a try of the mending joined it");
    }
}
