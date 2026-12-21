//! A stated bypass pair (`Cfg::bypass`): a capacitor's pad and the chip pin it serves, joined by a short
//! track of their own on their layer.
//!
//! The rule: a pair's track is laid before any other copper of any net, the nearest pairs first. It is
//! a job of its own (`PAIR`), routed before every other job, from the capacitor's pad to any access
//! point of the pin (or of a pad the board's copper already joins to the pin on that layer), touching
//! nothing, on the one layer. A track of a few pad-lengths (`FEW` lengths of the capacitor's pad) is
//! locked: no net is laid through it, and a net that would have stood where it runs goes round. A
//! longer one is copper like any other in the negotiation: a net that finds no way but through it has
//! it lifted, and it is laid again only where it then touches nothing (a long track that stayed
//! whatever it shut in cost nets on the 345-net board, and one that fought for its place cost more). A pair is not laid at first only where the two pads cannot
//! be joined so with nothing of this run on the board but the pairs laid before it. The net's own job
//! (`net::NET`) starts with the track in its tree and takes the pin on from the capacitor.

use super::{Ask, Job, JobKind, Node, Router};
use crate::geom::hypot;

pub const PAIR: JobKind = JobKind { name: "bypass", pass: "route", route: Router::route_pair };

/// How many nodes a pair's search may try: the two pads are a few pad-lengths apart, and a search that
/// stays on one layer and touches nothing has tried every way between them long before this.
const TRY: u64 = 300_000;

/// A few pad-lengths: a pair's track no longer than this many lengths of its capacitor's pad stays
/// whatever comes (`Router::lock_job`).
const FEW: f64 = 5.0;

impl Router {
    /// One job a stated pair that the board's copper does not join yet (`Old::near`), in the order
    /// they were stated. A net with a plane has no tree to take the pin on from the capacitor, and a
    /// tapped pin's capacitor is joined by its tap run: neither gets one.
    pub(crate) fn make_pair_jobs(&mut self) {
        let name = |p: usize| format!("{}.{}", self.sc.pads[p].ref_, self.sc.pads[p].num);
        let mut todo: Vec<(usize, u16)> = Vec::new();
        for (k, (b, mates)) in self.old.near.iter().enumerate() {
            let net = self.sc.pads[*b].net;
            let n = &self.sc.nets[net as usize];
            if net == 0 || !n.wanted() || n.plane.is_some() || self.old.tapped.contains(b) {
                continue;
            }
            if self.cfg.bypass.iter().any(|x| x.0 == name(*b) && mates.iter().any(|&q| x.1 == name(q))) {
                todo.push((k, net));
            }
        }
        // (the nearest first: a pair one pad-length apart is not walled off by one six apart)
        let gap = |k: usize| {
            let (b, mates) = &self.old.near[k];
            mates.iter().map(|&q| self.sc.pads[*b].shape.gap(&self.sc.pads[q].shape)).fold(f64::MAX, f64::min)
        };
        todo.sort_by(|a, b| gap(a.0).partial_cmp(&gap(b.0)).unwrap().then(a.0.cmp(&b.0)));
        for (k, net) in todo {
            let j = self.add_job(Job::new(PAIR, net, None));
            self.bypass_job.insert(k, (j, None));
        }
    }

    /// A pair's track: found touching nothing, laid, and locked where it is short.
    pub(crate) fn route_pair(&mut self, j: usize) {
        self.jobs[j].done = true;
        if self.jobs[j].locked {
            return;
        }
        let Some(k) = self.bypass_job.iter().find(|x| x.1 .0 == j).map(|x| *x.0) else { return };
        self.bypass_job.insert(k, (j, None));
        let (b, mates) = self.old.near[k].clone();
        let net = self.jobs[j].net;
        let l = self.pad_layers(b)[0];
        let found = self.pair_way(net, b, &mates, l);
        let why = match &found {
            None => Some(format!("no way on {} with nothing else on the board", self.sc.layers[l])),
            Some(_) => self.near_fault(net, l, &found),
        };
        if let Some(why) = why {
            self.bypass_ok.retain(|&c| c != b);
            self.bypass_why.insert(b, why);
            return;
        }
        let (path, _) = found.unwrap();
        // (the pad it came to: the mate whose access point the path ends on)
        let last = *path.last().unwrap();
        let Some(&t) = mates.iter().find(|&&q| self.pad_layers(q).contains(&l) && self.acc[q].iter().any(|a| (a.y, a.x) == (last.1, last.2))) else { return };
        let path = self.shape(net, path);
        self.commit(j, &path, Some(b), Some(t));
        let long: f64 = path.windows(2).map(|w| self.f.pitch * hypot(w[1].2 as f64 - w[0].2 as f64, w[1].1 as f64 - w[0].1 as f64)).sum();
        let (x0, y0, x1, y1) = self.sc.pads[b].shape.bbox();
        if long <= FEW * (x1 - x0).max(y1 - y0) {
            self.lock_job(j);
        }
        self.bypass_job.insert(k, (j, Some((t, path))));
        self.bypass_why.remove(&b);
        if !self.bypass_ok.contains(&b) {
            self.bypass_ok.push(b);
        }
    }

    /// The way from pad `b` to any access point of its mates on layer `l`.
    fn pair_way(&mut self, net: u16, b: usize, mates: &[usize], l: usize) -> Option<(Vec<Node>, bool)> {
        let mut sources = Vec::new();
        self.pad_sources(b, &mut sources);
        let (mut x0, mut y0, mut x1, mut y1) = (i32::MAX, i32::MAX, i32::MIN, i32::MIN);
        for &q in mates {
            if !self.pad_layers(q).contains(&l) {
                continue;
            }
            for a in &self.acc[q] {
                self.search.mark_target(&self.f, l, a.y as usize, a.x as usize);
                (x0, y0, x1, y1) = (x0.min(a.x as i32), y0.min(a.y as i32), x1.max(a.x as i32), y1.max(a.y as i32));
            }
        }
        if sources.is_empty() || x0 > x1 {
            self.search.clear_targets();
            return None;
        }
        let ask = Ask {
            net,
            sources,
            tbox: (x0, y0, x1, y1),
            tlayers: 1 << l,
            plane_goal: None,
            own_vias: Vec::new(),
            own_pads: Vec::new(),
            via_mm: 1000.0,
            rip_mm: self.cfg.rip_mm,
            hard: TRY,
            cap: TRY,
            shut: false,
            down: false,
            what: if self.cfg.verbose { format!("bypass {} {}.{}", self.sc.nets[net as usize].name, self.sc.pads[b].ref_, self.sc.pads[b].num) } else { String::new() },
        };
        let found = self.solve(&ask);
        self.search.clear_targets();
        found
    }
}
