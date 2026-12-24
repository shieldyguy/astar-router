//! The negotiation: everything routed once, then what clashes routed again at a rising price.

use std::collections::HashMap;
use super::Router;
use crate::field::{ddist, TICK};
use crate::passes::{self, Pass, Step};
use std::time::Instant;

pub const PASS: Pass = Pass {
    name: "route",
    about: "every net without a plane becomes a job; every job is routed once, then what clashes is routed again at a rising price until nothing clashes",
    step: Step::Route(route),
};

fn route(r: &mut Router) {
    r.make_pair_jobs();
    r.make_net_jobs();
    r.make_relief_jobs();
    r.stand_warm();
    // (the pads named to be laid again: their own jobs' copper comes up, and the first round lays them)
    for p in r.sc.again.clone() {
        if let Some(&j) = r.drop_of.get(&p) {
            r.lift(j);
        }
    }
    r.run();
    r.unstand();
}

impl Router {
    pub(crate) fn out_of_time(&self) -> bool {
        self.halt || (self.cfg.budget_s > 0.0 && self.t0.elapsed().as_secs_f64() > self.cfg.budget_s)
    }

    pub(crate) fn route_job(&mut self, j: usize) {
        self.stats.routings += 1;
        if let Some(log) = &mut self.routed {
            if !log.contains(&j) {
                log.push(j);
            }
        }
        let kind = self.jobs[j].kind;
        self.clock.enter(passes::index(kind.pass).unwrap_or(passes::FIELD));
        (kind.route)(self, j);
        self.clock.leave();
    }

    /// Is job j open for want of room among the other nets, or of search? (Not only at pads the board
    /// itself leaves no way to: `Job::walled`.) Routing it again, or the board another way, may join
    /// such a job; nothing joins a walled pad.
    pub(crate) fn for_room(&self, j: usize) -> bool {
        let job = &self.jobs[j];
        job.open.iter().any(|p| !job.walled.contains(p)) || job.loose.len() > job.walled_loose
    }

    pub(crate) fn open_for_room(&self) -> bool {
        (0..self.jobs.len()).any(|j| self.for_room(j))
    }

    /// A found path through the path passes (pull tight), each on its own clock, to the path to lay.
    pub(crate) fn shape(&mut self, net: u16, path: Vec<super::Node>) -> Vec<super::Node> {
        let mut path = path;
        for k in 0..self.shapers.len() {
            let (id, f) = self.shapers[k];
            self.clock.enter(id);
            let drawn = f(self, net, &path);
            // (a pass may not turn a stub into a narrowing in the middle of a run: `stub`)
            if self.stubs_ok(net, &drawn) || !self.stubs_ok(net, &path) {
                path = drawn;
            }
            self.clock.leave();
        }
        path
    }

    /// Route everything once, each net taking the best path it can find. Where the whole board is laid
    /// (`whole`), a link of a net goes through another net's copper where that way costs less, its
    /// price in, than the way clear of it (`search::Query::priced`), so a short link is not laid as a
    /// ring because another net's track was laid on its straight way first; in a route begun from
    /// standing copper, only where no way is clear of it. Then, round after round, route again every
    /// net that stands in another's copper, with such clashes dearer each round and dearer still where
    /// nets have clashed before, until none is left. Which of two nets gives way is settled by price:
    /// the one with the cheaper way round.
    ///
    /// The stated near pairs are laid before any net is joined (`near_first`): a net joined first may
    /// be joined across the lane between a pair's two pads, and the pair's only clear way is then a ring.
    ///
    /// The history: every node where a net stands in another's copper costs every search one more
    /// present price for each round a net has stood so there (`wear`), at the day's price and at the
    /// first day's alike, so a place two nets keep clashing over grows dearer than the settled copper
    /// that hems it in, and one of them goes through that copper instead, which is then routed again.
    pub fn run(&mut self) {
        let t = Instant::now();
        let n = self.jobs.len();
        // (the stated bypass pairs before any other copper of any net: `bypass`)
        let pair = |r: &Router, j: usize| r.jobs[j].kind.name == super::bypass::PAIR.name;
        // (then the differential pairs, before any plane drop or via of another net: the pair is the net
        // that cares where it runs, and what comes after stands clear of it)
        let duo = |r: &Router, j: usize| !pair(r, j) && r.duos.iter().any(|d| !d.off && (d.p == r.jobs[j].net || d.n == r.jobs[j].net));
        let order: Vec<usize> = (0..n).filter(|&j| pair(self, j)).chain((0..n).filter(|&j| duo(self, j))).chain((0..n).filter(|&j| !pair(self, j) && !duo(self, j))).collect();
        self.pair_first = self.jobs.iter().any(|j| j.stood || j.rest.is_some());
        self.whole = !self.pair_first;
        // (how many of those come before the nets)
        let head = (0..n).filter(|&j| pair(self, j) || duo(self, j)).count();
        for (i, &j) in order.iter().enumerate() {
            if self.out_of_time() {
                break;
            }
            // (the other stated pairs next, before any net is joined: `near_first`)
            if i == head {
                for &q in &order[head..] {
                    self.near_first(q);
                }
            }
            // (a job whose copper the board came with is laid already: `warm`)
            if self.jobs[j].stood {
                continue;
            }
            self.route_job(j);
        }
        self.pair_first = false;
        self.in_rounds = true;
        // (a leg is routed again where its net is in the order of a round, not after every net)
        let place: Vec<usize> = (0..n).map(|j| if self.jobs[j].kind.name == super::net::LEG.name { self.net_job(self.jobs[j].net).unwrap_or(j) } else { j }).collect();
        let mut round = 0;
        // (how many rounds have had each set of jobs to route again)
        let mut seen: HashMap<Vec<usize>, u32> = HashMap::new();
        loop {
            // (a pair's track a net was laid through gives way: `bypass`)
            self.yield_pairs();
            let mut bad: Vec<usize> = Vec::new();
            for j in 0..n {
                let retry = !self.jobs[j].done || (self.for_room(j) && self.jobs[j].tries < 3);
                if self.clashing(j) || retry {
                    bad.push(j);
                }
                for k in 0..self.jobs[j].clash_cells.len() {
                    let i = self.jobs[j].clash_cells[k];
                    self.wear[i] = self.wear[i].saturating_add(1);
                }
            }
            // once nothing clashes: a net that leans on its pour's fill is routed again where other nets
            // have since cut that fill (looked at only now: the fill is costly to work out)
            if bad.is_empty() && round < self.cfg.rounds && !self.out_of_time() {
                // (a few times a net: two nets that keep cutting each other's fill would go on for ever,
                // and what is still cut when the rounds end is mended after them)
                bad = (0..n).filter(|&j| !self.jobs[j].locked && self.jobs[j].refills < 3 && self.pour_stale(j)).collect();
                for &j in &bad {
                    self.jobs[j].refills += 1;
                }
                // (the clashes are settled, and the price of one has done its work: where links weigh the
                // way through another net against the way clear of it (`whole`), the price goes back to 1,
                // and the round that lays these raises it once, as every round does. At the last round's
                // price no way through is ever the cheaper, and a pad whose way down was taken goes far)
                if !bad.is_empty() && self.whole {
                    self.pressure = 1.0;
                }
            }
            bad.sort_by_key(|&j| (place[j], j));
            if self.cfg.verbose {
                let open = (0..n).filter(|&j| !self.jobs[j].open.is_empty()).count();
                eprintln!("round {}: {} jobs to route again ({} with a pad open), {:.2} s, {} expanded", round, bad.len(), open, t.elapsed().as_secs_f64(), self.search.pops);
                if bad.len() <= 8 {
                    // (few enough to name: which nets keep each other going)
                    let names: Vec<String> = bad.iter().map(|&j| format!("{} {}{}", self.jobs[j].kind.name, self.sc.nets[self.jobs[j].net as usize].name, if self.clashing(j) { "" } else { " (not clashing)" })).collect();
                    eprintln!("  again: {}", names.join(", "));
                    // (and where: each stretch of a job's own paths that stands in another's copper, from
                    // its first node to its last as the path runs, and the jobs it clashes with)
                    for &j in bad.iter().filter(|&&j| self.clashing(j)) {
                        let with: Vec<String> = self.pairs.iter().filter(|p| p.0 == j || p.1 == j).map(|p| if p.0 == j { p.1 } else { p.0 }).map(|q| format!("{} {}", self.jobs[q].kind.name, self.sc.nets[self.jobs[q].net as usize].name)).collect();
                        let (w, h) = (self.f.w, self.f.h);
                        // (a stretch: its layer, its first node, its last, how many nodes)
                        let mut runs: Vec<(usize, (usize, usize), (usize, usize), usize)> = Vec::new();
                        let mut seen: Vec<usize> = Vec::new();
                        for &ci in &self.jobs[j].clash_cells {
                            if seen.contains(&ci) {
                                continue;
                            }
                            seen.push(ci);
                            let (l, x, y) = (ci / (w * h), ci % w, (ci / w) % h);
                            match runs.last_mut() {
                                Some(r) if r.0 == l && r.2 .0.abs_diff(x) <= 1 && r.2 .1.abs_diff(y) <= 1 => {
                                    r.2 = (x, y);
                                    r.3 += 1;
                                }
                                _ => runs.push((l, (x, y), (x, y), 1)),
                            }
                        }
                        let at = |p: (usize, usize)| format!("({:.1}, {:.1})", self.f.wx(p.0), self.f.wy(p.1));
                        let places: Vec<String> = runs.iter().map(|r| if r.3 == 1 { format!("{} {}", self.sc.layers[r.0], at(r.1)) } else { format!("{} {} to {} ({} nodes)", self.sc.layers[r.0], at(r.1), at(r.2), r.3) }).collect();
                        eprintln!("    {} {} clashes with {}{}", self.jobs[j].kind.name, self.sc.nets[self.jobs[j].net as usize].name, with.join(", "), if places.is_empty() { String::new() } else { format!(": its own paths in other copper at {}", places.join("; ")) });
                    }
                }
            }
            // rounds that come back to the same jobs to route again are going round in a circle (nets
            // that each want another's place, whatever a clash costs by now; the same set every round, or
            // two sets turn about): the seventh time a set comes up, what clashes is left to the strict
            // pass and the mending
            let times = seen.entry(bad.clone()).or_insert(0);
            *times += 1;
            if bad.is_empty() || round >= self.cfg.rounds || *times >= 7 || self.out_of_time() {
                break;
            }
            round += 1;
            self.pressure *= self.cfg.pressure;
            let mut k = 0;
            // (the jobs routed in this round: a net of a pair is routed with its mate, and stands)
            let mut routed: Vec<usize> = Vec::new();
            while k < bad.len() {
                if self.out_of_time() {
                    break;
                }
                let j = bad[k];
                k += 1;
                if routed.contains(&j) && self.jobs[j].done {
                    continue;
                }
                let open = !self.jobs[j].done || self.for_room(j);
                if (!open && !self.clashing(j) && !self.pour_stale(j)) || self.jobs[j].locked {
                    continue;
                }
                if open {
                    self.jobs[j].tries += 1;
                } else {
                    self.stats.rips += 1;
                }
                // (a job that stands on the board's own copper gives way by its stretch: `tear`)
                for v in self.give(j) {
                    if v != j && !bad[k..].contains(&v) {
                        bad.push(v);
                    }
                }
                self.route_job(j);
                routed.push(j);
                if let Some(d) = self.duo_of(self.jobs[j].net) {
                    routed.extend([self.duos[d].p, self.duos[d].n].iter().filter_map(|&n| self.net_job(n)));
                }
            }
        }
        self.stats.rounds = round;
        self.in_rounds = false;
        // no clash may stay: of what still clashes, the smaller nets first, each routed again touching
        // nothing; a net that then finds no way is left open and said so
        self.strict = true;
        loop {
            // (a locked job stays where it is: the job that clashes with it is the one to move)
            let mut bad: Vec<usize> = (0..n).filter(|&j| self.clashing(j) && !self.jobs[j].locked).collect();
            if bad.is_empty() {
                break;
            }
            bad.sort_by_key(|&j| self.jobs[j].nodes);
            let mut again = self.give(bad[0]);
            again.sort();
            for v in again {
                self.route_job(v);
            }
        }
        // what was kept as found through copper that has since moved is pulled tight and drawn again,
        // so that it takes no more room than it needs when the open nets are tried once more
        self.redraw(false);
        // what the rounds left open is tried once more, a net at a time (`mend`)
        self.mend();
        // every net has its way now: each is pulled tight and drawn again against the board as it stands
        // (what was narrowed, laid off its true line or stepped aside for copper that has since moved)
        self.redraw(true);
        // a net that leans on its pour stands on the fill as it is now: where other nets' copper has since
        // cut that fill, the net is routed again (touching nothing, so no other net moves); then the
        // reliefs that copper has starved get a track of their own
        for _ in 0..4 {
            let stale: Vec<usize> = (0..n).filter(|&j| !self.jobs[j].locked && self.pour_stale(j)).collect();
            for &j in &stale {
                let mut again = self.lift(j);
                again.sort();
                for v in again {
                    self.route_job(v);
                }
            }
            if self.relieve() == 0 && stale.is_empty() {
                break;
            }
        }
        // what is still open for want of room says what is in its way
        self.blame();
        self.stats.route_s = t.elapsed().as_secs_f64();
        if let Ok(dir) = std::env::var("ASTAR_POUR_DUMP") {
            self.dump_pours(&dir);
        }
        if let Ok(which) = std::env::var("ASTAR_PROBE") {
            self.probe(&which);
        }
    }

    /// Lock a job: its copper stays where it is whatever clashes with it.
    pub fn lock_job(&mut self, j: usize) {
        self.jobs[j].locked = true;
        self.f.set_locked(&self.jobs[j].objs, true);
        if let Some(r) = &self.jobs[j].rest {
            self.f.set_locked(&r.objs, true);
        }
    }

    /// Lift a job's copper, and with it every finished job whose track ends on it. Returns every job
    /// lifted. A locked job is refused: it is not lifted, nor is anything lifted on its account. What
    /// stands of the board's own copper of its net comes up with it (`tear`).
    pub(crate) fn lift(&mut self, j: usize) -> Vec<usize> {
        let tl = Instant::now();
        let mut all: Vec<usize> = Vec::new();
        let mut stack = vec![j];
        while let Some(j) = stack.pop() {
            if all.contains(&j) || self.jobs[j].locked {
                continue;
            }
            all.push(j);
            self.drop_rest(j);
            let net = self.jobs[j].net as usize;
            let objs = std::mem::take(&mut self.jobs[j].objs);
            self.f.remove_objs(&objs);
            let vias = std::mem::take(&mut self.jobs[j].vias);
            self.jobs[j].small.clear();
            self.net_vias[net].retain(|v| !vias.contains(v));
            for &(x, y) in &vias {
                self.via_owner.remove(&(net as u16, x, y));
            }
            self.jobs[j].tracks.clear();
            self.jobs[j].moved.clear();
            self.jobs[j].paths.clear();
            self.jobs[j].rough = false;
            self.jobs[j].ends = (0, 0);
            self.jobs[j].trunk = None;
            self.jobs[j].nodes = 0;
            self.jobs[j].clash_cells.clear();
            self.pairs.retain(|p| p.0 != j && p.1 != j);
            self.jobs[j].open.clear();
            self.jobs[j].loose.clear();
            self.jobs[j].pour_pads.clear();
            self.jobs[j].pour_ends.clear();
            self.jobs[j].pour_leans.clear();
            self.jobs[j].done = false;
            self.jobs[j].stood = false;
            self.near_early.retain(|_, e| e.0 != j);
            for v in std::mem::take(&mut self.deps[j]) {
                // (a job with copper; or a drop that has none because old copper joins its pad to this one's)
                if self.jobs[v].done && (!self.jobs[v].objs.is_empty() || self.jobs[v].pad.map_or(false, |p| self.old.of_pad.contains_key(&p))) {
                    stack.push(v);
                }
            }
        }
        self.stats.lift_s += tl.elapsed().as_secs_f64();
        all
    }

    /// Is job j in a clash: laid through another net's copper, or with another net laid through its own?
    pub(crate) fn clashing(&self, j: usize) -> bool {
        self.pairs.iter().any(|p| p.0 == j || p.1 == j)
    }

    /// Before a path of job j is laid: note the jobs whose copper it runs through, and where.
    pub(crate) fn note_clashes(&mut self, j: usize, path: &[(u8, u16, u16)]) {
        self.note_clashes_as(j, self.jobs[j].net, path);
    }

    /// The same for a path found as another net than the job's own: a pair's centre line, which keeps
    /// more from everything than either of the pair's nets (`duo`).
    pub(crate) fn note_clashes_as(&mut self, j: usize, net: u16, path: &[(u8, u16, u16)]) {
        // (each node at the width its track is laid at: the net's own, or in a stub the narrowest)
        let h = self.held(net);
        let narrow = self.narrow_nodes(net, path);
        let mut hit: Vec<(u32, u16)> = Vec::new();
        // (what stands at one node: every node of the path that is in another net's copper is a clash
        // cell, and wears, not only the first node to meet each net: the whole of a place two nets keep
        // clashing over grows dear, and the settled copper beside it, which has no wear, is then the
        // cheaper to go through, so it is lifted and laid again in its turn)
        let mut here: Vec<(u32, u16)> = Vec::new();
        let merge = |hit: &mut Vec<(u32, u16)>, here: &mut Vec<(u32, u16)>| {
            for h in here.drain(..) {
                if !hit.contains(&h) {
                    hit.push(h);
                }
            }
        };
        for (i, &(l, y, x)) in path.iter().enumerate() {
            let (l, y, x) = (l as usize, y as usize, x as usize);
            let is_via = (i > 0 && path[i - 1].0 as usize != l) || (i + 1 < path.len() && path[i + 1].0 as usize != l);
            if is_via && !self.net_vias[net as usize].contains(&(x as u16, y as u16)) && !self.net_tht[net as usize].contains(&(x as u16, y as u16)) {
                // (another net's via whose hole is too near, though its copper is not)
                if self.f.holes[y * self.f.w + x] != 0 {
                    self.f.holes_near(y, x, net, &mut here);
                    if !here.is_empty() {
                        self.jobs[j].clash_cells.push(self.f.idx(0, y, x));
                    }
                    merge(&mut hit, &mut here);
                }
                let tv = if self.via_is_small(net, x, y) { self.t_via_s } else { self.t_via_of(net) };
                for ll in 0..self.f.nl {
                    let ci = self.f.idx(ll, y, x);
                    if ddist(&self.f.cells[ci], net) < tv {
                        self.f.foreign_near(ll, y, x, net, tv as f64 * TICK + 1e-6, &mut here);
                        self.jobs[j].clash_cells.push(ci);
                        merge(&mut hit, &mut here);
                    }
                }
            }
            // the track at this node: the pieces to its neighbours on the path, measured against the
            // routed copper beside them (as the search measured them: `Router::t_low`)
            let ci = self.f.idx(l, y, x);
            let (t_min, half) = if h.wide && !narrow[i] { (h.t_nom, h.half_nom) } else { (h.t_min, h.half) };
            if self.costs.step[l][0] != 0 && ddist(&self.f.cells[ci], net) < t_min {
                let at = (self.f.wx(x), self.f.wy(y));
                let mut pieces = 0;
                for k in [i.wrapping_sub(1), i + 1] {
                    if let Some(&(l2, y2, x2)) = path.get(k) {
                        if l2 as usize == l {
                            pieces += 1;
                            self.tight().routed_hits(&self.f, at, (self.f.wx(x2 as usize), self.f.wy(y2 as usize)), half, net, l, &mut here);
                        }
                    }
                }
                if pieces == 0 {
                    self.tight().routed_hits(&self.f, at, at, half, net, l, &mut here);
                }
                if !here.is_empty() {
                    self.jobs[j].clash_cells.push(ci);
                }
                merge(&mut hit, &mut here);
            }
        }
        self.hit_jobs.clear();
        for (job, _) in hit {
            let v = job as usize;
            if v != j && !self.hit_jobs.contains(&v) {
                self.hit_jobs.push(v);
            }
            if v != j && !self.pairs.contains(&(j, v)) {
                self.pairs.push((j, v));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::field::{Kind, FAR, NO_JOB};
    use crate::route::{route, Cfg};
    use crate::scene::Scene;

    fn routed() -> crate::route::Router {
        let text = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/scenes/every_field.json")).unwrap();
        route(Scene::from_json(&crate::json::parse(&text).unwrap()).unwrap(), &Cfg::default()).unwrap().router
    }

    #[test]
    fn every_object_says_what_it_is_whose_and_which_job_laid_it() {
        let r = routed();
        for (j, job) in r.jobs.iter().enumerate() {
            for &id in &job.objs {
                let o = &r.f.objs[id as usize];
                assert!(o.alive && !o.locked && o.job == j as u32 && o.net == job.net);
                assert!(o.kind == Kind::Track || o.kind == Kind::Via);
                assert_eq!(o.kind == Kind::Via, o.layer == crate::field::ALL_LAYERS);
            }
        }
        let count = |k: Kind| r.statics.objs.iter().filter(|o| o.kind == k).count();
        assert_eq!(count(Kind::Pad), r.sc.pads.len());
        assert!(count(Kind::Hole) >= r.sc.holes.len());
        assert_eq!(count(Kind::Keepout), r.sc.keepouts.iter().filter(|k| k.forbid.tracks).count());
        assert_eq!(count(Kind::Edge), r.sc.outline.len());
        assert_eq!(count(Kind::Fence), 2 * r.stats.fences);
        assert!(r.statics.objs.iter().all(|o| o.locked && o.job == NO_JOB));
    }

    #[test]
    fn lift_takes_a_job_up_and_refuses_a_locked_one() {
        let mut r = routed();
        let with_copper: Vec<usize> = (0..r.jobs.len()).filter(|&j| !r.jobs[j].objs.is_empty() && r.deps[j].is_empty()).collect();
        let (a, b) = (with_copper[0], with_copper[1]);
        // a job lifted has no copper left, on the job or in the field
        let objs = r.jobs[a].objs.clone();
        assert_eq!(r.lift(a), vec![a]);
        assert!(r.jobs[a].objs.is_empty() && r.jobs[a].tracks.is_empty() && r.jobs[a].vias.is_empty() && !r.jobs[a].done);
        assert!(objs.iter().all(|&id| !r.f.objs[id as usize].alive));
        // a locked job is refused: nothing is lifted and its copper stands
        r.lock_job(b);
        let (objs, tracks) = (r.jobs[b].objs.clone(), r.jobs[b].tracks.len());
        assert!(r.lift(b).is_empty());
        assert!(r.jobs[b].done && r.jobs[b].objs == objs && r.jobs[b].tracks.len() == tracks);
        assert!(objs.iter().all(|&id| r.f.objs[id as usize].alive && r.f.objs[id as usize].locked));
        // and the field refuses its copper too, whoever asks
        assert_eq!(r.f.remove_objs(&objs), objs.len());
        let o = r.f.objs[objs[0] as usize].clone();
        let (x, y) = r.f.node_near(o.ax, o.ay);
        let l = if o.layer == crate::field::ALL_LAYERS { 0 } else { o.layer as usize };
        assert_ne!(r.f.cells[r.f.idx(l, y, x)].dd1, FAR);
    }

    #[test]
    fn lifting_a_job_lifts_what_leans_on_it_but_never_a_locked_job() {
        let mut r = routed();
        let free: Vec<usize> = (0..r.jobs.len()).filter(|&j| !r.jobs[j].objs.is_empty() && r.deps[j].is_empty()).collect();
        let (base, leaner, held) = (free[0], free[1], free[2]);
        // two jobs whose tracks end on the copper of `base`: one free, one locked
        r.deps[base].push(leaner);
        r.deps[base].push(held);
        r.lock_job(held);
        let mut lifted = r.lift(base);
        lifted.sort();
        assert_eq!(lifted, { let mut v = vec![base, leaner]; v.sort(); v });
        assert!(!r.jobs[held].objs.is_empty() && r.jobs[held].done);
    }
}
