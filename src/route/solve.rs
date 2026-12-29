//! One connection asked of the search.

use super::Router;
use crate::search::{Outcome, Query, DX, DY};
use std::time::Instant;

/// One connection to find: what the search needs, owned, so it can be asked more than once.
pub(crate) struct Ask {
    pub(crate) net: u16,
    pub(crate) sources: Vec<(u8, u16, u16, u32)>,
    pub(crate) tbox: (i32, i32, i32, i32),
    pub(crate) tlayers: u32,
    pub(crate) plane_goal: Option<u8>,
    pub(crate) own_vias: Vec<(u16, u16)>,
    pub(crate) own_pads: Vec<(u8, u16, u16)>,
    pub(crate) via_mm: f64,
    pub(crate) rip_mm: f64,
    /// node expansions before the search may go through other nets' copper, and in all
    pub(crate) hard: u64,
    pub(crate) cap: u64,
    /// a way through other nets' copper is taken where it costs less, its price in, than the way clear
    /// of them (`search::Query::priced`): a link of a net and a near pair's way, in a route that lays
    /// the whole board (`Router::whole`). The rounds settle a link with the nets it meets; a near way
    /// found through other copper is not laid (`lay_near`)
    pub(crate) priced: bool,
    /// the target cannot get out without lifting: let the search lift from its first step
    pub(crate) shut: bool,
    /// the net has copper to go down into that its pads reach only by a via (a pour on a layer with no
    /// tracks): a via that lands in it costs what a plane drop's does, and ending on a node marked dear
    /// (`Search::mark_dear`), other copper the net has, costs what sharing does
    pub(crate) down: bool,
    /// only the net's own via is laid, never the board's smaller one (a link between two pieces of a
    /// rail's pour is the rail)
    pub(crate) full: bool,
    pub(crate) what: String,
}

/// What a node in another net's copper costs a search (`Query::rip_cell`, `Query::rip_other`): `rip`
/// between two nets of one kind; between two of which one gives way (`Router::slow`), `factor` times
/// `rip` for the one that gives way and `rip` over `factor` for the other. Neither is over 4.0e6 (a
/// way's cost is kept in 32 bits; what a node has worn, `Router::wear`, multiplies the price after
/// this): in the rounds, where `rip` grows, the dearer of the two stops there first, and from there
/// on the two draw together.
pub(crate) fn yield_prices(rip: f64, factor: f64, gives: bool) -> (u32, u32) {
    (rip.min(4.0e6) as u32, (if gives { rip * factor } else { rip / factor }).min(4.0e6) as u32)
}

impl Router {
    /// Find one connection: without touching other nets' copper if that can be found soon, else through
    /// it at a price (the clash is settled in the rounds that follow). A net that finds no way at the
    /// price of the day is laid at the first day's price: a net left out moves nobody, a net laid through
    /// another makes the two of them settle it. At either price a node costs more for every round nets
    /// have clashed on it (`Router::wear`), so a net that insists goes through the copper beside a place
    /// that is fought over, not through the place again.
    ///
    /// When the search that insists finds no way either, the board is asked whether it leaves one at all
    /// (`walled_in`): `Router::no_way` then says that the pad is shut in by what stays, and not by the
    /// other nets or by the search's own limit.
    ///
    /// A net that had stub pockets kept back (`stub::leaves_whole`) and finds no way though it insisted
    /// gets them back and looks again: first those at the pads it starts from, then the rest. Only what
    /// stays stops a search that insists, and a pocket is what a net may do beside what stays.
    pub(crate) fn solve(&mut self, ask: &Ask) -> Option<(Vec<(u8, u16, u16)>, bool)> {
        let mut got = self.solve_kept(ask);
        for at in [Some(&ask.sources[..]), None] {
            // (a search that stopped at its limit, or kept off a net's copper, says nothing of the
            // board; and where the flood, which reads the pockets kept back too, finds no way, they
            // are none)
            if got.is_some() || !self.ran_dry || !self.shun.is_empty() || self.stubs_back.get(ask.net as usize).map_or(true, |b| b.is_empty()) || self.walled_in(ask) {
                break;
            }
            if self.give_back(ask.net, at) {
                got = self.solve_kept(ask);
            }
        }
        // (the sites marked were this connection's: the fill is another with every piece of copper laid)
        for vi in self.cut_sites.drain(..) {
            self.cut[vi as usize >> 6] &= !(1 << (vi & 63));
        }
        got
    }

    fn solve_kept(&mut self, ask: &Ask) -> Option<(Vec<(u8, u16, u16)>, bool)> {
        self.search.front_shut = false;
        let got = self.solve_once(ask);
        // A way that runs through copper that stays (a bypass pair's track, `bypass`) is taken only
        // where there is none that does not: it is looked for again with that copper shut, and only it
        // (the rest of its net's copper moves like any)
        if let Some((path, true)) = &got {
            let kept = self.kept_in(ask.net, path);
            if !kept.is_empty() {
                if self.shut.is_empty() {
                    self.shut = vec![crate::field::FAR; self.f.cells.len()];
                }
                for &j in &kept {
                    for &o in &self.jobs[j].objs {
                        // (as the net reads it: nearer by what a rule between the two classes asks more)
                        let beyond = self.beyond(ask.net, self.f.objs[o as usize].net);
                        let (shut, cells) = (&mut self.shut, &mut self.shut_cells);
                        self.f.obj_cells(o, beyond, |ci, d| {
                            if shut[ci] == crate::field::FAR {
                                cells.push(ci as u32);
                            }
                            shut[ci] = shut[ci].min(d);
                        });
                    }
                }
                self.shut_on = true;
                let round = self.solve_once(ask);
                self.shut_on = false;
                for ci in self.shut_cells.drain(..) {
                    self.shut[ci as usize] = crate::field::FAR;
                }
                if round.is_some() {
                    return round;
                }
                self.no_way = false;
            }
        }
        // (a search that ran dry, or a board known to leave no way. The first alone is said of a search
        // that kept off nets' copper, and it waits on a front all the same: `solve_as_marked`)
        if got.is_some() || !(self.ran_dry || self.no_way) || !self.search.front_shut {
            return got;
        }
        // There is no way while the net keeps out of the fronts of the pins it does not start or end
        // on (`search::Front`), and a front has refused it a step: a pin shut in by parts in front of
        // it has only the way past its neighbours' ends, and takes it in a stub no wider than those pins
        self.front_neck = true;
        let got = self.solve_once(ask);
        self.front_neck = false;
        got
    }

    /// The jobs whose locked copper of this run a path of `net` runs through.
    fn kept_in(&self, net: u16, path: &[(u8, u16, u16)]) -> Vec<usize> {
        let reach = self.t_min(net) as f64 * crate::field::TICK + 1e-6;
        let mut who: Vec<usize> = Vec::new();
        let mut hit: Vec<(u32, u16)> = Vec::new();
        for &(l, y, x) in path {
            hit.clear();
            self.foreign_near(l as usize, y as usize, x as usize, net, reach, &mut hit);
            for &(job, _) in &hit {
                if self.jobs.get(job as usize).map_or(false, |j| j.locked) && !who.contains(&(job as usize)) {
                    who.push(job as usize);
                }
            }
        }
        who
    }

    fn solve_once(&mut self, ask: &Ask) -> Option<(Vec<(u8, u16, u16)>, bool)> {
        loop {
            let got = self.solve_as_marked(ask);
            // A via that would part what another net's pour joins has gone through that net's copper
            // (`mark_cuts`): the way is looked for again with the sites where a via would do so marked,
            // each of them other nets' copper to the search
            let Some((path, _)) = &got else { return got };
            let t = Instant::now();
            let again = self.mark_cuts(ask, path);
            self.stats.cut_s += t.elapsed().as_secs_f64();
            if !again {
                return got;
            }
            self.stats.cuts += 1;
        }
    }

    fn solve_as_marked(&mut self, ask: &Ask) -> Option<(Vec<(u8, u16, u16)>, bool)> {
        self.no_way = false;
        self.ran_dry = false;
        let mut last = Outcome::Exhausted;
        for insist in [false, true] {
            if insist && self.strict {
                // (no way that touches nothing: the other nets' doing, as far as this search knows)
                return None;
            }
            last = self.search_for(ask, insist, true);
            // (the search keeps one way to a node, and a way found later can leave a narrow stretch
            // that began in the open without its end on the net's copper: then the way is found again
            // with no stub at all)
            if matches!(&last, Outcome::Found(path, _, _) if !self.stubs_ok(ask.net, path)) {
                last = self.search_for(ask, insist, false);
            }
            if let Outcome::Found(path, _, may_clash) = last {
                return Some((path, may_clash));
            }
        }
        // free to go through other nets' copper, only what stays can stop a search: one that tried every
        // node has seen that, one that stopped at its limit has not. Nor has one that kept off nets'
        // copper (`shun`, in a later try of the mending): that copper does not stay, and the board is
        // asked. That the search ran dry is kept apart from what it says of the board: the search past
        // the neighbours' ends waits on the first (`solve_kept`), whatever was kept off
        self.ran_dry = matches!(last, Outcome::Exhausted);
        self.no_way = (self.ran_dry && self.shun.is_empty()) || self.walled_in(ask);
        None
    }

    fn search_for(&mut self, ask: &Ask, insist: bool, stubs: bool) -> Outcome {
        let net = ask.net;
        let kind = self.kind_of[net as usize] as usize;
        let price = if insist { 1.0 } else { self.pressure };
        let tight = super::exact::Tight { statics: &self.statics, clr: &self.clr_tab, more: &self.more_tab, pairs: self.pair_tab.as_deref() };
        let foes = self.pair_tab.as_ref().map_or(&[][..], |t| t.foes(net));
        // what standing in another net's copper costs this net, per node; and who gives way (`slow`): a
        // net that does pays the factor more in the copper of one that does not, and one that does not
        // pays the factor less in the copper of one that does
        let rip = ask.rip_mm * price * 1000.0 * self.cfg.pitch / 0.5;
        let gives = self.slow.get(net as usize).copied().unwrap_or(false);
        let (rip_cell, rip_other) = yield_prices(rip, self.cfg.yield_mul, gives);
        let q = Query {
            net,
            keep: self.keeps.get(&net),
            t_min: self.t_min(net),
            t_low: self.t_low(net),
            half: self.w_min(net) / 2.0,
            tight: &tight,
            shun: &self.shun,
            shut: if self.shut_on { &self.shut } else { &[] },
            t_nom: self.t_nom(net),
            held: self.wide(net),
            t_low_nom: self.t_low_nom(net),
            half_nom: self.sc.nets[net as usize].width / 2.0,
            stub: if stubs { self.stubs.get(net as usize).map_or(&[][..], |z| &z[..]) } else { &[] },
            t_via: self.t_via_of(net),
            t_via_fixed: if self.t_via_of(net) > self.kinds[kind].t || !foes.is_empty() { self.t_via_of(net) } else { 0 },
            foes,
            t_via_s: if self.kinds[kind].small && !ask.full { self.t_via_s } else { 0 },
            small_cost: (ask.via_mm * 500.0) as u32,
            sources: &ask.sources,
            tbox: ask.tbox,
            tlayers: ask.tlayers,
            plane_goal: ask.plane_goal,
            soft: (ask.shut || insist) && !self.strict,
            then_soft: !self.strict,
            priced: ask.priced,
            hard_pops: ask.hard,
            rip_cell,
            slow: &self.slow,
            gives,
            rip_other,
            via_cost: (ask.via_mm * 1000.0) as u32,
            share_cost: (self.cfg.share_mm * 1000.0) as u32,
            fill_cost: if ask.down { ((self.cfg.plane_via_mm * 1000.0) as u32).max(1) } else { 0 },
            dear_cost: if ask.down { ((self.cfg.share_mm * 1000.0) as u32).max(1) } else { 0 },
            toll_mul: ((self.sc.nets[net as usize].width / self.sc.rules.track).round() as u32).clamp(1, 8),
            weight256: (self.cfg.weight * 256.0).round() as u64,
            // (a search that pays nothing to go through other copper is as sure of its way as one that touches none)
            weight256_soft: ((if ask.rip_mm == 0.0 { self.cfg.weight } else { self.cfg.weight_soft }) * 256.0).round() as u64,
            own_vias: &ask.own_vias,
            own_pads: &ask.own_pads,
            via_gap2: self.kinds[kind].gap2,
            via_steps: self.via_steps,
            max_pops: ask.cap,
            reach: self.reach,
            front_neck: self.front_neck,
            front_bar: self.sc.nets[net as usize].width > self.sc.rules.track + 1e-9,
            cut: if self.cut_sites.is_empty() { &[] } else { &self.cut },
        };
        let p0 = self.search.pops;
        let ts = Instant::now();
        // (as `sites_of`, field by field: the search is borrowed too)
        let (sites, small) = match self.plane_sites.get(&net) {
            Some(s) if ask.plane_goal.is_some() => (&s[..], self.plane_sites_s.get(&net).map_or(&[][..], |v| &v[..])),
            _ => (&self.kinds[kind].ok[..], &self.via_ok_s[..]),
        };
        let out = self.search.run(&self.f, &self.costs, &self.wear, sites, small, &q);
        self.stats.search_s += ts.elapsed().as_secs_f64();
        if self.cfg.verbose {
            eprintln!(
                "  {}{}: {} sources, {} expanded, {}",
                ask.what,
                if insist { " (insisting)" } else { "" },
                ask.sources.len(),
                self.search.pops - p0,
                match &out {
                    // (found in the second phase; and whether the first ran dry, or only ran long)
                    Outcome::Found(p, c, lifting) => format!("{} nodes, cost {}{}", p.len(), c, if !*lifting { String::new() } else if self.search.dry { " (may clash: no way found clear of other nets' copper as it lies)".into() } else if self.search.beat != 0 { format!(" (may clash: the way clear of other nets' copper costs {})", self.search.beat) } else { " (may clash)".into() }),
                    Outcome::Exhausted => "no way".into(),
                    Outcome::Capped => "stopped at the limit".into(),
                }
            );
        }
        out
    }

    /// Where a via of this connection may stand as far as what stays goes: the full one, the small one.
    /// (A drop to a plane a zone draws lands only where that zone is.)
    fn sites_of(&self, ask: &Ask) -> (&[u64], &[u64]) {
        if ask.plane_goal.is_some() {
            if let Some(s) = self.plane_sites.get(&ask.net) {
                return (s, self.plane_sites_s.get(&ask.net).map_or(&[][..], |v| &v[..]));
            }
        }
        (&self.kind(ask.net).ok, &self.via_ok_s[..])
    }

    /// Does the board itself leave this connection no way, whatever the other nets do? A flood from its
    /// sources over every node a track of the net may stand on as far as what stays goes (pads, edges,
    /// keep-outs, fences, copper the board came with), through every via site. The flood is freer than
    /// any search (no turns to mind, no site kept for another net, no vias of its own to keep off), so
    /// where it reaches no target, no search will; and it is quick, where a search that finds no way
    /// has the whole board to try at a search's pace.
    pub(crate) fn walled_in(&self, ask: &Ask) -> bool {
        let f = &self.f;
        let mut seen = vec![0u64; f.w * f.h * f.nl / 64 + 1];
        let from: Vec<usize> = ask.sources.iter().filter(|s| (s.0 as usize) < f.nl).map(|&(l, y, x, _)| f.idx(l as usize, y as usize, x as usize)).collect();
        !self.reach_of(ask, &from, true, &mut seen)
    }

    /// The flood of `walled_in` from these nodes, each node it comes to marked in `seen`. With `goal`
    /// it ends, true, where it comes to a target, or for a connection down to a plane to a via site;
    /// without, it runs out and is false.
    fn reach_of(&self, ask: &Ask, from: &[usize], goal: bool, seen: &mut [u64]) -> bool {
        let f = &self.f;
        let (w, h, nl, per) = (f.w, f.h, f.nl, f.w * f.h);
        let net = ask.net;
        // (every node a search may stand on: down to where the grid is sure there is no room, for the
        // net's own width, and for its narrowest where a stub may be)
        let (wide, t_low, t_low_nom) = (self.wide(net), self.t_low(net), self.t_low_nom(net));
        let (sites, small) = self.sites_of(ask);
        let small_too = !ask.full && self.small_via(net);
        let site = |k: usize| sites[k >> 6] & (1 << (k & 63)) != 0 || (small_too && small.get(k >> 6).map_or(false, |m| m & (1 << (k & 63)) != 0));
        let plane = ask.plane_goal.map(|p| p as usize);
        let keep = self.keeps.get(&net);
        let off = |n: usize| keep.map_or(false, |k| k.off(n / per, f.wx((n % per) % w), f.wy((n % per) / w)));
        let mut todo: Vec<usize> = Vec::new();
        for &i in from {
            if seen[i >> 6] & (1 << (i & 63)) == 0 {
                seen[i >> 6] |= 1 << (i & 63);
                todo.push(i);
            }
        }
        while let Some(i) = todo.pop() {
            let (l, k) = (i / per, i % per);
            let (x, y) = (k % w, k / w);
            // (the grid's outermost nodes are closed to every search)
            if x < 1 || y < 1 || x + 1 >= w || y + 1 >= h {
                continue;
            }
            if goal && plane.is_none() && self.search.is_target(i) {
                return true;
            }
            if self.costs.step[l][0] != 0 {
                for nd in 0..8 {
                    let n = l * per + ((y as i32 + DY[nd]) as usize) * w + (x as i32 + DX[nd]) as usize;
                    if seen[n >> 6] & (1 << (n & 63)) == 0 && self.may_stand(net, wide, t_low, t_low_nom, n) && !off(n) {
                        seen[n >> 6] |= 1 << (n & 63);
                        todo.push(n);
                    }
                }
            }
            let own = ask.own_vias.iter().any(|&(vx, vy)| vx as usize == x && vy as usize == y) || ask.own_pads.iter().any(|&(pl, vx, vy)| pl as usize == l && vx as usize == x && vy as usize == y);
            if own || site(k) {
                if goal && plane.is_some() {
                    return true;
                }
                for l2 in (0..nl).filter(|&l2| l2 != l && self.costs.step[l2][0] != 0) {
                    let n = l2 * per + k;
                    if seen[n >> 6] & (1 << (n & 63)) == 0 && !off(n) {
                        seen[n >> 6] |= 1 << (n & 63);
                        todo.push(n);
                    }
                }
            }
        }
        false
    }

    /// Whose copper is on the rim of what a connection can reach, where the board itself leaves it no
    /// way (`walled_in`): the nets with track or a via the board came with on the rim of the lesser
    /// of its two grounds, the nodes a track of the net may stand on that the flood reaches from its
    /// sources and those it reaches from `targets`. Each with the rim nodes that are its copper's.
    ///
    /// A rim node is a neighbour of the ground on which no track of the net may stand for what stays
    /// there. It is a net's own where the nearest thing that stays is that net's (`Cell::sn1`), or
    /// where that thing leaves the track room and a rule between classes holds it off that net's
    /// copper (`Field::pair_by`), and
    /// its track or via where a track or a via of the net that the board came with is as near the
    /// node as any pad of the net. A rim of pads, edges, keep-outs and pours alone gives no net.
    /// That is all that is known of a net given: copper of it standing inside the ground, or on the
    /// side of it away from the other ground, is on the rim as well as copper that parts the two.
    pub(crate) fn shut_by(&self, ask: &Ask, targets: &[usize]) -> Vec<(u16, Vec<usize>)> {
        let f = &self.f;
        let (w, h, per) = (f.w, f.h, f.w * f.h);
        let net = ask.net;
        let (wide, t_low, t_low_nom) = (self.wide(net), self.t_low(net), self.t_low_nom(net));
        let ground = |from: &[usize]| {
            let mut seen = vec![0u64; per * f.nl / 64 + 1];
            self.reach_of(ask, from, false, &mut seen);
            let count: u32 = seen.iter().map(|m| m.count_ones()).sum();
            (count, seen)
        };
        let from: Vec<usize> = ask.sources.iter().filter(|s| (s.0 as usize) < f.nl).map(|&(l, y, x, _)| f.idx(l as usize, y as usize, x as usize)).collect();
        let (a, b) = (ground(&from), ground(targets));
        let seen = if a.0 <= b.0 { a.1 } else { b.1 };
        let has = |n: usize| seen[n >> 6] & (1 << (n & 63)) != 0;
        // (the rim, each node once, by the net of what stays nearest it)
        let mut rim: std::collections::BTreeMap<u16, Vec<usize>> = std::collections::BTreeMap::new();
        let mut on_rim = vec![0u64; seen.len()];
        for i in (0..per * f.nl).filter(|&i| has(i)) {
            let (l, k) = (i / per, i % per);
            let (x, y) = (k % w, k / w);
            if x < 1 || y < 1 || x + 1 >= w || y + 1 >= h {
                continue;
            }
            for nd in 0..8 {
                let n = l * per + ((y as i32 + DY[nd]) as usize) * w + (x as i32 + DX[nd]) as usize;
                if !has(n) && on_rim[n >> 6] & (1 << (n & 63)) == 0 && !self.may_stand(net, wide, t_low, t_low_nom, n) {
                    on_rim[n >> 6] |= 1 << (n & 63);
                    // (or, where that leaves the net room and a rule between classes does not, the net
                    // whose copper the rule holds it off)
                    let t = if wide && !self.in_stub(net, n) { t_low_nom.max(t_low) } else { t_low };
                    let k = if crate::field::sdist(&f.cells[n], net) < t { f.cells[n].sn1 } else { f.pair_by(n, self.foes(net), t).unwrap_or(0) };
                    if k != 0 && k != net {
                        rim.entry(k).or_default().push(n);
                    }
                }
            }
        }
        let pt = |a: (f64, f64), p0: (f64, f64), p1: (f64, f64)| crate::geom::seg_seg_dist2(a, a, p0, p1).sqrt();
        let mut by: Vec<(u16, Vec<usize>)> = Vec::new();
        for (k, nodes) in rim {
            let tracks: Vec<&crate::scene::OldTrack> = self.sc.copper.tracks.iter().filter(|t| t.net == k && !t.drawn).collect();
            let vias: Vec<&crate::scene::OldVia> = self.sc.copper.vias.iter().filter(|v| v.net == k).collect();
            if tracks.is_empty() && vias.is_empty() {
                continue;
            }
            let own: Vec<usize> = nodes.iter().copied().filter(|&n| {
                let (l, at) = (n / per, (f.wx((n % per) % w), f.wy((n % per) / w)));
                let of_track = tracks.iter().filter(|t| t.layer == l).flat_map(|&t| t.path.iter().map(move |q| (t.width, q))).map(|(width, q)| match q {
                    crate::scene::PathPiece::Line(v) => pt(at, (v[0], v[1]), (v[2], v[3])),
                    // (an arc by its two chords: near enough to say which of two things is the nearer)
                    crate::scene::PathPiece::Arc(v) => pt(at, (v[0], v[1]), (v[2], v[3])).min(pt(at, (v[2], v[3]), (v[4], v[5]))),
                } - width / 2.0);
                let of_via = vias.iter().filter(|v| v.span.map_or(true, |s| s.0 <= l && l <= s.1)).map(|v| crate::geom::hypot(at.0 - v.x, at.1 - v.y) - v.size / 2.0);
                let copper = of_track.chain(of_via).fold(f64::MAX, f64::min);
                let pad = self.sc.nets[k as usize].pads.iter().filter(|&&p| self.pad_layers(p).contains(&l)).map(|&p| self.sc.pads[p].shape.dist(at.0, at.1)).fold(f64::MAX, f64::min);
                copper < f64::MAX && copper <= pad
            }).collect();
            if !own.is_empty() {
                by.push((k, own));
            }
        }
        by
    }
}

#[cfg(test)]
mod tests {
    use super::Ask;
    use crate::field::{DynObj, Kind, NO_JOB};
    use crate::route::{Cfg, Router};
    use crate::scene::Scene;

    /// The ask for a track from pad `from` to pad `to` (the search's targets are marked: `to`'s nodes).
    fn ask(r: &mut Router, from: usize, to: usize) -> Ask {
        let mut sources = Vec::new();
        r.pad_sources(from, &mut sources);
        for a in r.acc[to].clone() {
            for l in r.pad_layers(to) {
                r.search.mark_target(&r.f, l, a.y as usize, a.x as usize);
            }
        }
        Ask { net: r.sc.pads[from].net, sources, tbox: (0, 0, 0, 0), tlayers: 1, plane_goal: None, own_vias: vec![], own_pads: vec![], via_mm: 1.0, rip_mm: 1.0, hard: 100, cap: 100, priced: false, shut: false, down: false, full: false, what: String::new() }
    }

    #[test]
    fn the_board_says_whether_it_leaves_a_pad_a_way() {
        let text = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/scenes/walled.json")).unwrap();
        let mut r = Router::new(Scene::from_json(&crate::json::parse(&text).unwrap()).unwrap(), Cfg::default()).unwrap();
        r.find_via_sites();
        let pad = |r: &Router, name: &str| r.sc.pads.iter().position(|p| p.ref_ == name).unwrap();
        let (a1, a2, b1, b2) = (pad(&r, "A1"), pad(&r, "A2"), pad(&r, "B1"), pad(&r, "B2"));
        // B2 stands in a ring of keep-out: no way out of it, and none into it
        for (from, to, walled) in [(b2, b1, true), (b1, b2, true), (a2, a1, false), (a1, a2, false)] {
            let q = ask(&mut r, from, to);
            assert_eq!(r.walled_in(&q), walled, "{} to {}", r.sc.pads[from].ref_, r.sc.pads[to].ref_);
            // a search stopped at its limit (100 nodes: both are) has not seen that; the board is asked
            assert!(r.solve(&q).is_none());
            assert_eq!(r.no_way, walled);
            assert!(!r.ran_dry, "and it did not run dry");
            r.search.clear_targets();
        }
    }

    /// A board of two layers, 20 by 10 mm, the back shut to tracks and vias unless `back` leaves it
    /// open, with a rule of 1 mm between the classes QUIET and LOUD: L is LOUD, Q is QUIET. Pads
    /// 0.6 mm square, on the front, or on the back where they are named so. Nothing is routed.
    fn scene(pads: &[(&str, &str, f64, f64, bool)], back: bool, keepouts: &str) -> Scene {
        let pads_j: Vec<String> = pads
            .iter()
            .map(|&(r, net, x, y, b)| {
                format!(
                    r#"{{"ref": "{r}", "num": "1", "net": "{net}", "at": [{x}, {y}], "tht": false, "side": "{}", "shape": {{"poly": [[{}, {}], [{}, {}], [{}, {}], [{}, {}]], "r": 0}}}}"#,
                    if b { "B" } else { "F" },
                    x - 0.3,
                    y - 0.3,
                    x + 0.3,
                    y - 0.3,
                    x + 0.3,
                    y + 0.3,
                    x - 0.3,
                    y + 0.3
                )
            })
            .collect();
        let shut = r#"{"layers": ["B.Cu"], "poly": [[0, 0], [20, 0], [20, 10], [0, 10]], "forbid": ["tracks", "vias"]}"#;
        let keep: Vec<&str> = (if back { None } else { Some(shut) }).into_iter().chain((!keepouts.is_empty()).then_some(keepouts)).collect();
        let text = format!(
            r#"{{"version": 2, "units": "mm", "stack": {{"copper": ["F.Cu", "B.Cu"]}},
                "outline": [{{"line": [0, 0, 20, 0]}}, {{"line": [20, 0, 20, 10]}}, {{"line": [20, 10, 0, 10]}}, {{"line": [0, 10, 0, 0]}}],
                "rules": {{"track": 0.2, "clearance": 0.2, "via": 0.6, "drill": 0.3, "edge": 0.3, "hole_clearance": 0.25}},
                "classes": [{{"name": "QUIET"}}, {{"name": "LOUD"}}], "class_pairs": [{{"a": "QUIET", "b": "LOUD", "clearance": 1.0}}],
                "nets": [{{"name": "L", "class": "LOUD"}}, {{"name": "Q", "class": "QUIET"}}],
                "pads": [{}], "keepouts": [{}]}}"#,
            pads_j.join(", "),
            keep.join(", ")
        );
        Scene::from_json(&crate::json::parse(&text).unwrap()).unwrap()
    }

    fn ruled(pads: &[(&str, &str, f64, f64, bool)], back: bool, keepouts: &str) -> Router {
        let mut r = Router::new(scene(pads, back, keepouts), Cfg::default()).unwrap();
        r.find_via_sites();
        r
    }

    /// The ask for L's link from pad `from` to pad `to`, as a net's link is asked, with a search that
    /// runs to its end.
    fn link(r: &mut Router, from: &str, to: &str) -> Ask {
        let pad = |r: &Router, name: &str| r.sc.pads.iter().position(|p| p.ref_ == name).unwrap();
        let (from, to) = (pad(r, from), pad(r, to));
        let mut sources = Vec::new();
        r.pad_sources(from, &mut sources);
        let a = r.acc[to][0].clone();
        let mut tlayers = 0;
        for l in r.pad_layers(to) {
            r.search.mark_target(&r.f, l, a.y as usize, a.x as usize);
            tlayers |= 1 << l;
        }
        Ask { net: r.sc.pads[from].net, sources, tbox: (a.x as i32, a.y as i32, a.x as i32, a.y as i32), tlayers, plane_goal: None, own_vias: vec![], own_pads: vec![], via_mm: r.cfg.via_mm, rip_mm: r.cfg.rip_mm, hard: 200_000, cap: 2_000_000, priced: false, shut: false, down: false, full: false, what: String::new() }
    }

    fn net_of(r: &Router, name: &str) -> u16 {
        r.sc.nets.iter().position(|n| n.name == name).unwrap() as u16
    }

    /// A track of Q's laid by hand on the front, 0.2 mm wide, in no job.
    fn q_track(r: &mut Router, a: (f64, f64), b: (f64, f64)) -> u32 {
        let q = net_of(r, "Q");
        r.f.add_obj(DynObj { kind: Kind::Track, net: q, job: NO_JOB, locked: false, layer: 0, ax: a.0, ay: a.1, bx: b.0, by: b.1, r: 0.1, alive: true })
    }

    /// In a mend's later try the search keeps off the copper of the nets the try before went through
    /// (`Router::shun`), and as far off as a rule between the two classes asks where that is further
    /// than the field holds that copper: a step. A track of Q's comes down to (10, 4) and a wall
    /// stands from y 5.25 up: L's ways between them are all within the rule's 1 mm of the track's end,
    /// and those from y 4.8 on are further from it than the field holds it (0.73 mm from its middle).
    #[test]
    fn a_step_keeps_off_a_shunned_nets_copper_as_far_as_the_rule_asks() {
        let wall = r#"{"layers": ["F.Cu"], "poly": [[9.5, 5.25], [10.5, 5.25], [10.5, 10], [9.5, 10]], "forbid": ["tracks"]}"#;
        let mut r = ruled(&[("L1", "L", 2.0, 5.0, false), ("L2", "L", 18.0, 5.0, false), ("Q1", "Q", 10.0, 0.9, false)], false, wall);
        q_track(&mut r, (10.0, 0.9), (10.0, 4.0));
        let a = link(&mut r, "L1", "L2");
        let (path, clash) = r.solve(&a).expect("a way between the track's end and the wall");
        assert!(clash, "inside the rule: the two nets' to settle");
        let x10 = r.f.node_near(10.0, 5.0).0;
        let ys: Vec<f64> = path.iter().filter(|n| n.2 as usize == x10).map(|n| r.f.wy(n.1 as usize)).collect();
        assert!(!ys.is_empty() && ys.iter().all(|&y| y > 4.75 && y < 5.15), "{:?}", ys);
        r.shun.push(net_of(&r, "Q"));
        assert!(r.solve(&a).is_none(), "with Q's copper kept off there is none");
        assert!(!r.no_way, "which says nothing of the board: it leaves a way, and Q's copper does not stay");
        r.search.clear_targets();
    }

    /// The same of a via: one place where a via may stand, 1.3 mm from the middle of a track of Q's on
    /// the front (the via's copper 0.9 mm from the track's: inside the rule, and further than the field
    /// holds the track). The tracks to the place are clear of it.
    #[test]
    fn a_via_keeps_off_a_shunned_nets_copper_as_far_as_the_rule_asks() {
        let one = r#"{"layers": ["F.Cu", "B.Cu"], "poly": [[0, 0], [9.65, 0], [9.65, 10], [0, 10]], "forbid": ["vias"]},
            {"layers": ["F.Cu", "B.Cu"], "poly": [[10.35, 0], [20, 0], [20, 10], [10.35, 10]], "forbid": ["vias"]},
            {"layers": ["F.Cu", "B.Cu"], "poly": [[9.65, 0], [10.35, 0], [10.35, 4.65], [9.65, 4.65]], "forbid": ["vias"]},
            {"layers": ["F.Cu", "B.Cu"], "poly": [[9.65, 5.35], [10.35, 5.35], [10.35, 10], [9.65, 10]], "forbid": ["vias"]}"#;
        let mut r = ruled(&[("L1", "L", 10.0, 2.0, false), ("L2", "L", 10.0, 8.0, true), ("Q1", "Q", 2.0, 9.0, false)], true, one);
        q_track(&mut r, (7.0, 6.3), (13.0, 6.3));
        let a = link(&mut r, "L1", "L2");
        let (path, clash) = r.solve(&a).expect("a way by the one via");
        assert!(clash && path.iter().any(|n| n.0 == 1), "a via inside the rule: the two nets' to settle");
        r.shun.push(net_of(&r, "Q"));
        assert!(r.solve(&a).is_none(), "with Q's copper kept off there is none");
        assert!(!r.no_way, "which says nothing of the board: it leaves a way, and Q's copper does not stay");
        r.search.clear_targets();
    }

    /// A pin shut in by a part in front of it has only the way past its neighbours' ends, in a stub no
    /// wider than they are (`solve_kept`), and that way is searched wherever the search ran dry and a
    /// front refused it a step: in a try of the mending that keeps off nets' copper too, where a dry
    /// search says nothing of the board. A search stopped at its limit has not run dry, and is not
    /// made again.
    ///
    /// W is twice as wide as the board's track. Its pin is the middle one of a row of three, 0.2 mm
    /// wide and 0.6 mm apart. A pad stands across the front of the row, 0.75 mm from the pins' ends,
    /// and one behind it: between the ends and the pad in front the board's track passes and W at its
    /// own width does not, and that way lies in the fronts of the pins beside W's.
    #[test]
    fn the_way_past_the_neighbours_ends_is_searched_with_nets_kept_off_too() {
        let rect = |r: &str, net: &str, at: (f64, f64), fp: (f64, f64), w: f64, h: f64| {
            let (x0, y0, x1, y1) = (at.0 - w / 2.0, at.1 - h / 2.0, at.0 + w / 2.0, at.1 + h / 2.0);
            format!(
                r#"{{"ref": "{r}", "num": "1", "net": "{net}", "at": [{}, {}], "fp": [{}, {}], "size": [{w}, {h}], "tht": false, "shape": {{"poly": [[{x0}, {y0}], [{x1}, {y0}], [{x1}, {y1}], [{x0}, {y1}]], "r": 0}}}}"#,
                at.0, at.1, fp.0, fp.1
            )
        };
        let part = (6.0, 7.0);
        let text = format!(
            r#"{{"version": 2, "units": "mm", "stack": {{"copper": ["F.Cu", "B.Cu"]}},
 "outline": [{{"line": [0, 0, 12, 0]}}, {{"line": [12, 0, 12, 10]}}, {{"line": [12, 10, 0, 10]}}, {{"line": [0, 10, 0, 0]}}],
 "rules": {{"track": 0.2, "clearance": 0.2, "via": 0.6, "drill": 0.3, "edge": 0.3, "hole_clearance": 0.25}},
 "nets": [{{"name": "W", "width": 0.4}}, {{"name": "A"}}, {{"name": "B"}}, {{"name": "K"}}, {{"name": "G"}}],
 "pads": [{}, {}, {}, {}, {}, {}],
 "keepouts": [{{"layers": ["B.Cu"], "poly": [[0, 0], [12, 0], [12, 10], [0, 10]], "forbid": ["tracks"]}},
              {{"layers": ["F.Cu", "B.Cu"], "poly": [[0, 0], [12, 0], [12, 10], [0, 10]], "forbid": ["vias"]}}],
 "copper": {{"tracks": [], "vias": [], "zones": []}}}}"#,
            rect("A1", "A", (5.4, 5.0), part, 0.2, 0.8),
            rect("W1", "W", (6.0, 5.0), part, 0.2, 0.8),
            rect("B1", "B", (6.6, 5.0), part, 0.2, 0.8),
            rect("W2", "W", (2.0, 5.0), (2.0, 5.0), 0.6, 0.6),
            rect("K1", "K", (6.0, 3.35), (6.0, 3.35), 2.8, 1.0),
            rect("G1", "G", (6.0, 6.6), part, 2.0, 1.6)
        );
        // (routed whole first: the pin's way out, the fronts and the stubs' pockets are the route's own)
        let mut r = crate::route::route(Scene::from_json(&crate::json::parse(&text).unwrap()).unwrap(), &Cfg::default()).unwrap().router;
        let w = net_of(&r, "W");
        assert!(r.jobs.iter().all(|j| j.open.is_empty()), "W is joined");
        for j in (0..r.jobs.len()).filter(|&j| r.jobs[j].net == w).collect::<Vec<_>>() {
            r.lift(j);
        }
        r.strict = false;
        let a = link(&mut r, "W1", "W2");
        // in front of the end of the pin beside W's, on that pin's line
        let past = |r: &Router, path: &[(u8, u16, u16)]| path.iter().any(|n| n.0 == 0 && (r.f.wx(n.2 as usize) - 5.4).abs() < 0.051 && r.f.wy(n.1 as usize) < 4.6);
        r.search.front_shut = false;
        assert!(r.solve_once(&a).is_none() && r.ran_dry && r.no_way && r.search.front_shut, "while W keeps out of its neighbours' fronts the search runs dry, and a front has refused it");
        let (path, _) = r.solve(&a).expect("the way past the neighbour's end");
        assert!(past(&r, &path), "{:?}", path);
        // a net kept off, as in a later try of the mending (A has no copper to keep off: the way is the same)
        r.shun.push(net_of(&r, "A"));
        r.search.front_shut = false;
        assert!(r.solve_once(&a).is_none() && r.ran_dry && !r.no_way && r.search.front_shut, "with a net kept off the search runs dry the same, which says nothing of the board");
        let (kept, _) = r.solve(&a).expect("the way past the neighbour's end, with a net kept off too");
        assert_eq!(kept, path);
        // A search stopped at its limit has not run dry: it has not seen that there is no way, and it is
        // not made again past the ends. (The limit is the longest that still stops the search: one node
        // short of running dry, with the front's refusal behind it)
        r.shun.clear();
        r.search.clear_targets();
        let a = link(&mut r, "W1", "W2");
        let p0 = r.search.pops;
        assert!(r.solve_once(&a).is_none() && r.ran_dry);
        let dry = r.search.pops - p0;
        r.search.clear_targets();
        let mut short = link(&mut r, "W1", "W2");
        let limit = (1..dry).rev().find(|&n| {
            (short.hard, short.cap) = (n, n);
            r.solve_once(&short).is_none() && !r.ran_dry
        });
        let limit = limit.expect("a limit that stops the search");
        (short.hard, short.cap) = (limit, limit);
        r.search.front_shut = false;
        let s0 = r.search.searches;
        assert!(r.solve_once(&short).is_none() && !r.ran_dry && !r.no_way && r.search.front_shut, "stopped at its limit the search has not run dry, the board is not said to leave no way, and a front has refused it a step");
        let once = r.search.searches - s0;
        let s1 = r.search.searches;
        assert!(r.solve(&short).is_none());
        assert_eq!(r.search.searches - s1, once, "and it is not made again past the neighbours' ends");
        r.search.clear_targets();
    }

    /// A way through copper that stays is taken only where there is none that does not: it is looked
    /// for again with that copper shut, and shut as far off as a rule between the two classes asks.
    /// A track of Q's that stays comes down to (10, 5), across L's straight way. A search that gives
    /// up the way clear of other copper at once and goes through copper for next to nothing takes the
    /// straight way; asked again with the track shut, it goes round the track's end no nearer than the
    /// rule, not at the board's clearance.
    #[test]
    fn copper_that_stays_is_shut_as_far_off_as_the_rule_asks() {
        let mut r = ruled(&[("L1", "L", 2.0, 5.0, false), ("L2", "L", 18.0, 5.0, false), ("Q1", "Q", 2.0, 9.0, false), ("Q2", "Q", 4.0, 9.0, false)], false, "");
        r.make_net_jobs();
        let q = net_of(&r, "Q");
        let jq = r.jobs.iter().position(|j| j.net == q).unwrap();
        let id = r.f.add_obj(DynObj { kind: Kind::Track, net: q, job: jq as u32, locked: false, layer: 0, ax: 10.0, ay: 0.2, bx: 10.0, by: 5.0, r: 0.1, alive: true });
        r.jobs[jq].objs.push(id);
        r.lock_job(jq);
        let mut a = link(&mut r, "L1", "L2");
        a.hard = 50;
        a.rip_mm = 0.01;
        let (path, _) = r.solve(&a).expect("a way");
        let x10 = r.f.node_near(10.0, 5.0).0;
        let ys: Vec<f64> = path.iter().filter(|n| n.2 as usize == x10).map(|n| r.f.wy(n.1 as usize)).collect();
        assert!(!ys.is_empty() && ys.iter().all(|&y| y > 6.15), "L passes the track's end at y {:?}", ys);
        r.search.clear_targets();
    }

    /// What shuts a pad in is named by its rim (`shut_by`): where copper the board came with leaves a
    /// track room by the board's clearance and a rule between classes holds the net off it, the rim
    /// is that copper's net's. Two tracks of Q's that the board came with stand in a line across the
    /// board with 1.6 mm between their ends: room for L at the board's 0.2 mm, none at the rule's 1 mm.
    #[test]
    fn the_rim_names_the_net_a_rule_holds_a_pad_off() {
        use crate::scene::{OldTrack, PathPiece};
        let old = |y0: f64, y1: f64| OldTrack { net: 2, layer: 0, width: 0.2, path: vec![PathPiece::Line([10.0, y0, 10.0, y1])], locked: false, drawn: false };
        let build = |pair: bool| {
            let mut sc = scene(&[("L1", "L", 2.0, 4.8, false), ("L2", "L", 18.0, 4.8, false), ("Q1", "Q", 2.0, 9.0, false)], false, "");
            if !pair {
                sc.class_pairs.clear();
            }
            sc.copper.tracks = vec![old(0.4, 4.0), old(5.6, 9.6)];
            let mut r = Router::new(sc, Cfg::default()).unwrap();
            r.find_via_sites();
            r
        };
        let mut r = build(true);
        assert_eq!(net_of(&r, "Q"), 2);
        let a = link(&mut r, "L1", "L2");
        let to = r.sc.pads.iter().position(|p| p.ref_ == "L2").unwrap();
        let targets: Vec<usize> = r.acc[to].iter().map(|n| r.f.idx(0, n.y as usize, n.x as usize)).collect();
        assert!(r.walled_in(&a), "the rule leaves L no way between the two ends");
        let by = r.shut_by(&a, &targets);
        assert_eq!(by.len(), 1);
        assert_eq!(by[0].0, 2, "Q's copper");
        // the rim between the two ends, at y 4.8: 0.8 mm from each, where the board's clearance leaves room
        let per = r.f.w * r.f.h;
        let y48 = r.f.node_near(10.0, 4.8).1;
        assert!(by[0].1.iter().any(|&n| (n % per) / r.f.w == y48), "the rim is Q's between the ends too");
        r.search.clear_targets();
        // with no rule the board leaves the way
        let mut r = build(false);
        let a = link(&mut r, "L1", "L2");
        assert!(!r.walled_in(&a));
        r.search.clear_targets();
    }

    /// A net that finds no way without a pocket kept back gets it back (`solve`, `stub::give_back`).
    /// The pin of `stub_across` is shut in but for a way out where PWR's 0.5 mm does not fit, and has
    /// its pocket; PWR's other pad stands open, and its pocket is kept back. The pin's kept back too,
    /// by hand, as the pocket of a pad read open is: the search that insists runs dry, the flood,
    /// which reads the pockets kept back, finds the board leaves a way, and the search made again has
    /// the pin's pocket and leaves the pin by a stub. The open pad's stays back: nothing started there.
    #[test]
    fn a_pocket_kept_back_is_given_to_a_net_that_finds_no_way() {
        let sc = Scene::parse(include_str!("../../tests/scenes/stub_across.json")).unwrap();
        let mut r = Router::new(sc, Cfg::default()).unwrap();
        r.find_via_sites();
        let w = net_of(&r, "PWR") as usize;
        let (x, y) = r.f.node_near(3.0, 3.0);
        assert!(r.in_stub(w as u16, r.f.idx(0, y, x)) && r.stubs_back[w].len() == 1, "the pin has its pocket, the open pad's is kept back");
        let zone = std::mem::take(&mut r.stubs[w]);
        r.stubs_back_any[w].extend_from_slice(&zone);
        r.stubs_back_any[w].sort_unstable();
        r.stubs_back_any[w].dedup();
        r.stubs_back[w].push(zone.clone());
        let a = link(&mut r, "U", "B");
        assert!(r.solve_once(&a).is_none() && r.ran_dry, "at its width alone PWR does not leave the pin");
        assert!(!r.walled_in(&a), "and the board leaves a way all the same");
        let (path, _) = r.solve(&a).expect("the way out by the stub");
        assert!(r.stubs[w] == zone && r.stubs_back[w].len() == 1, "the pin's pocket is PWR's again, and only the pin's");
        assert!(r.narrow_nodes(w as u16, &path).iter().any(|&n| n), "and the way leaves the pin narrow");
        r.search.clear_targets();
    }
}
