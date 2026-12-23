//! Plane drops: a surface pad of a plane net down into its plane.

use crate::field::{ddist, sdist};
use crate::geom::{hypot, Shape};
use super::{Pass, Step};
use crate::route::{Ask, Job, JobKind, Node, Router};
use crate::search::{DX, DY};
use std::collections::HashMap;
use std::rc::Rc;

pub const PASS: Pass = Pass {
    name: "drops",
    about: "every surface pad of a net with a plane goes down into it by a short track and a via; a pad may share a via its net has",
    step: Step::Plan(plan),
};

pub const DROP: JobKind = JobKind { name: "drop", pass: "drops", route: Router::route_drop };

/// One job a surface pad of a plane net. The net's through-hole pads are in the plane already, and so
/// is a surface pad on the plane's own layer, and one that old copper joins to a via or a through-hole
/// pad that reaches the plane (`route::old`).
fn plan(r: &mut Router) {
    for ni in 1..r.sc.nets.len() {
        if !r.sc.nets[ni].wanted() || r.sc.nets[ni].plane.is_none() {
            continue;
        }
        // a via the board came with that goes through the plane's layer is in the plane, as a
        // through-hole pad is: a drop may end on it, and lays no via of its own there
        let (pl, nl) = (r.sc.nets[ni].plane.unwrap(), r.sc.layers.len());
        for k in 0..r.sc.copper.vias.len() {
            let v = &r.sc.copper.vias[k];
            if v.net as usize != ni || !v.span.map_or(true, |(a, z)| (a.min(z)..=a.max(z)).contains(&pl)) || pl >= nl {
                continue;
            }
            let (x, y) = r.f.node_near(v.x, v.y);
            if hypot(r.f.wx(x) - v.x, r.f.wy(y) - v.y) <= r.f.pitch && !r.net_tht[ni].contains(&(x as u16, y as u16)) {
                r.net_tht[ni].push((x as u16, y as u16));
            }
        }
        for k in 0..r.sc.nets[ni].pads.len() {
            let p = r.sc.nets[ni].pads[k];
            if r.sc.pads[p].tht {
                if let Some(a) = r.acc[p].first() {
                    let at = (a.x, a.y);
                    r.net_tht[ni].push(at);
                }
            } else if !r.pad_in_plane(p) && !r.old_reaches_plane(p) && !r.old.tapped.contains(&p) {
                // (a tapped pin whose run stands is joined by that run and nothing else: `Scene::taps`)
                r.add_job(Job::new(DROP, ni as u16, Some(p)));
            }
        }
    }
}

impl Router {
    /// Is this pad of a plane net in its plane as it stands: a through-hole pad, or a surface pad on the
    /// plane's layer, that does not lie in an area where the plane's layer may not be poured?
    pub fn pad_in_plane(&self, p: usize) -> bool {
        let pad = &self.sc.pads[p];
        let surface = if pad.back { self.sc.layers.len() - 1 } else { 0 };
        let Some(pl) = self.sc.nets[pad.net as usize].plane else { return false };
        (pad.tht || pl == surface) && !self.sc.keepouts.iter().any(|k| k.forbid.zones && k.layers.contains(&pl) && k.poly.len() >= 3 && Shape::Poly { pts: k.poly.clone(), r: 0.0 }.dist(pad.x, pad.y) == 0.0)
    }

    /// Does copper the board came with join this pad of a plane net to its plane already: a track to a
    /// via, or to a through-hole pad, that goes through the plane's layer?
    pub(crate) fn old_reaches_plane(&self, p: usize) -> bool {
        let Some(pl) = self.sc.nets[self.sc.pads[p].net as usize].plane else { return false };
        self.old.of_pad.get(&p).map_or(false, |&k| self.old.isles[k].layers & (1 << pl) != 0)
    }

    /// The copper of a plane net that is down already by what the board came with: the surface pads of
    /// its islands of old copper that reach the plane's layer (an exposed pad on its vias, the pins tied
    /// into it, a pad on a via laid first), by the nodes a track of the net may end on in each. A pad
    /// that holds a via (an exposed pad, a tab) joins whatever touches it and is entered anywhere on its
    /// rim: at the nodes where a track coming in first has its round end wholly inside the pad's copper,
    /// which is where the track is drawn to (`enter_only`). A pin where a track starts from it. Such a
    /// conductor is the plane for the rest of its net: what reaches it is down.
    pub(crate) fn down_nodes(&mut self, net: u16) -> Rc<HashMap<Node, usize>> {
        if let Some(d) = self.down.get(&net) {
            return d.clone();
        }
        let mut out: HashMap<Node, usize> = HashMap::new();
        if let Some(pl) = self.sc.nets[net as usize].plane {
            let t = self.t_min(net);
            let half = self.sc.nets[net as usize].width / 2.0;
            for isle in self.old.isles.iter().filter(|i| i.net == net && i.layers & (1 << pl) != 0) {
                for &q in isle.pads.iter().filter(|&&q| !self.sc.pads[q].tht && !self.old.tapped.contains(&q)) {
                    let pad = &self.sc.pads[q];
                    let l = if pad.back { self.f.nl - 1 } else { 0 };
                    if self.holds_via(q) {
                        let (bx0, by0, bx1, by1) = pad.shape.bbox();
                        let ((x0, y0), (x1, y1)) = (self.f.node_near(bx0, by0), self.f.node_near(bx1, by1));
                        let (ys, xs) = (y0.max(1)..=y1.min(self.f.h - 2), x0.max(1)..=x1.min(self.f.w - 2));
                        // (a pad narrower than the track is wide takes it as deep as it goes)
                        let deep = ys.clone().flat_map(|y| xs.clone().map(move |x| (x, y))).map(|(x, y)| pad.shape.depth(self.f.wx(x), self.f.wy(y))).fold(0.0, f64::max);
                        let half = half.min(deep);
                        for y in ys {
                            for x in xs.clone() {
                                let inside = |x: usize, y: usize| pad.shape.depth(self.f.wx(x), self.f.wy(y)) >= half - 1e-9;
                                if !inside(x, y) || sdist(&self.f.cells[self.f.idx(l, y, x)], net) < t {
                                    continue;
                                }
                                // (the first such node on a way in: one a step from a node that is not)
                                if (0..8).all(|d| inside((x as i32 + DX[d]) as usize, (y as i32 + DY[d]) as usize)) {
                                    continue;
                                }
                                out.entry((l as u8, y as u16, x as u16)).or_insert(q);
                            }
                        }
                    } else {
                        for a in &self.acc[q] {
                            out.entry((l as u8, a.y, a.x)).or_insert(q);
                        }
                    }
                }
            }
        }
        let out = Rc::new(out);
        self.down.insert(net, out.clone());
        out
    }

    /// One conductor of a plane net down into its plane: a short track and a via, or a track to a via,
    /// a through-hole pad or a surface pad of its net that is in the plane already. The conductor is
    /// the pad, or the pad with every pad copper joins it to already (a tie, a track the board came
    /// with: its island of old copper): it goes down once, from the best place on it.
    pub(crate) fn route_drop(&mut self, j: usize) {
        let net = self.jobs[j].net;
        let p = self.jobs[j].pad.unwrap();
        let pl = self.sc.nets[net as usize].plane.unwrap();
        // a pad that old copper joins to another pad of the net whose own drop stands is in the plane
        // through that pad, and stands or falls with its drop
        let isle = self.old.of_pad.get(&p).copied();
        for &q in isle.map_or(&[][..], |k| &self.old.isles[k].pads[..]) {
            let Some(&jq) = self.drop_of.get(&q) else { continue };
            if q != p && self.jobs[jq].done && self.jobs[jq].open.is_empty() && !self.jobs[jq].objs.is_empty() {
                if !self.deps[jq].contains(&j) {
                    self.deps[jq].push(j);
                }
                self.jobs[j].done = true;
                return;
            }
        }
        // an exposed pad (inside its part's ring of pins) goes down by a via in itself: no thin track from
        // it to a via among the pins
        if self.ringed(p) && self.drop_in_pad(j) {
            self.jobs[j].done = true;
            return;
        }
        let mut sources = Vec::new();
        self.pad_sources(p, &mut sources);
        // (else it goes down itself, from the pad, from anywhere on that old copper, or from another pad
        // of it: the conductor is left where that is best, not where its first pad is. Which of its pads
        // can be left the field says: a pad with no node where a track may stand gives no start
        // (`pad_sources`), and a search from one shut in on its layer ends in its own copper)
        let mut mates: Vec<usize> = Vec::new();
        if let Some(k) = isle {
            sources.extend(self.old.isles[k].nodes.iter().map(|&(l, y, x)| (l, y, x, 0)));
            mates = self.old.isles[k].pads.iter().copied().filter(|&q| q != p && !self.sc.pads[q].tht && !self.old.tapped.contains(&q)).collect();
            for &q in &mates {
                self.pad_sources(q, &mut sources);
            }
        }
        if sources.is_empty() {
            self.jobs[j].open = vec![p];
            self.jobs[j].walled = vec![p];
            self.jobs[j].done = true;
            return;
        }
        let mut own: Vec<(u16, u16)> = self.net_vias[net as usize].clone();
        own.extend(self.net_tht[net as usize].iter().copied());
        // surface pads of the net whose own drop stands: reaching one is reaching the plane
        let mut own_pads: Vec<(u8, u16, u16)> = Vec::new();
        let mut own_pad_ids: Vec<usize> = Vec::new();
        for &q in &self.sc.nets[net as usize].pads {
            if q == p || self.sc.pads[q].tht || self.old.tapped.contains(&q) {
                continue;
            }
            let Some(&jq) = self.drop_of.get(&q) else { continue };
            if !self.jobs[jq].done || !self.jobs[jq].open.is_empty() {
                continue;
            }
            for a in &self.acc[q] {
                for &l in &self.pad_layers(q) {
                    own_pads.push((l as u8, a.x, a.y));
                    own_pad_ids.push(q);
                }
            }
        }
        let ask = Ask {
            net,
            sources,
            tbox: (0, 0, 0, 0),
            tlayers: 0,
            plane_goal: Some(pl as u8),
            own_vias: own,
            own_pads,
            via_mm: self.cfg.plane_via_mm,
            rip_mm: self.cfg.rip_drop_mm,
            hard: 20_000,
            cap: 200_000,
            priced: false,
            shut: false,
            down: false, full: false,
            what: if self.cfg.verbose { format!("drop {} {}.{}", self.sc.nets[net as usize].name, self.sc.pads[p].ref_, self.sc.pads[p].num) } else { String::new() },
        };
        // copper of the net that is down already by what the board came with is the plane too: a drop
        // that reaches it is down, at the price of sharing (`down_nodes`)
        let down = self.down_nodes(net);
        for &(l, y, x) in down.keys() {
            self.search.mark_target(&self.f, l as usize, y as usize, x as usize);
        }
        let found = self.solve(&ask);
        self.search.clear_targets();
        let Some((path, may_clash)) = found else {
            // a big pad that cannot be left (an exposed pad inside its ring of pins) takes its via itself
            // (a drop the board itself leaves no way is not open for want of room: `Job::walled`)
            let no_way = self.no_way;
            if !self.drop_in_pad(j) {
                self.jobs[j].open = vec![p];
                if !self.strict {
                    self.jobs[j].walled = if no_way { vec![p] } else { Vec::new() };
                }
            }
            self.jobs[j].done = true;
            return;
        };
        if may_clash {
            self.note_clashes(j, &path);
        }
        // (a path laid through other copper is kept as found: pulling it tight would need that copper gone)
        let as_found = may_clash && !self.jobs[j].clash_cells.is_empty();
        let path = if as_found { path } else { self.shape(net, path) };
        // the last node is on the plane layer; the one before is where the track ends: on a through-hole
        // pad or a surface pad of the net (the track ends at that pad), on a via the net has, or on a new via
        let end = path[path.len() - 2];
        let mut to_pad = self.sc.nets[net as usize].pads.iter().copied().find(|&q| self.sc.pads[q].tht && self.acc[q].first().map(|a| (a.x, a.y)) == Some((end.2, end.1)));
        let mut leans_on: Option<usize> = None;
        if to_pad.is_none() {
            if let Some(k) = ask.own_pads.iter().position(|&(l, x, y)| l == end.0 && x == end.2 && y == end.1) {
                to_pad = Some(own_pad_ids[k]);
                leans_on = self.drop_of.get(&own_pad_ids[k]).copied();
            } else if let Some(&q) = down.get(&end) {
                // (on a pad that the board's own copper takes down: nothing of this run to lean on)
                to_pad = Some(q);
            } else {
                leans_on = self.via_owner.get(&(net, end.2, end.1)).copied();
            }
        }
        // (a path that left from old copper starts there, not at the pad; one that left from another pad
        // of the conductor starts at that pad)
        let starts_at = |q: usize| self.pad_layers(q).contains(&(path[0].0 as usize)) && self.access_at(q, path[0].2, path[0].1).is_some();
        let from = if starts_at(p) { Some(p) } else { mates.iter().copied().find(|&q| starts_at(q)) };
        self.commit(j, &path, from, to_pad);
        self.jobs[j].rough |= as_found;
        // a drop that ends on another drop's copper stands or falls with it
        if let Some(o) = leans_on {
            if o != j && !self.deps[o].contains(&j) {
                self.deps[o].push(j);
            }
        }
        self.jobs[j].done = true;
    }

    /// Where a via can stand inside a pad: only in a pad big enough to hold one well inside its copper,
    /// and only where that via is clear of every other net on every layer.
    pub(crate) fn via_site_in_pad(&self, net: u16, p: usize) -> Option<(usize, usize)> {
        let pad = &self.sc.pads[p];
        let (bx0, by0, bx1, by1) = pad.shape.bbox();
        if (bx1 - bx0).min(by1 - by0) < self.cfg.vip_mm {
            return None;
        }
        let kind = self.kind(net);
        let need = kind.size / 2.0 + 0.05;
        let (x0, y0) = self.f.node_near(bx0, by0);
        let (x1, y1) = self.f.node_near(bx1, by1);
        let mut cand: Vec<(f64, usize, usize)> = Vec::new();
        for y in y0..=y1 {
            for x in x0..=x1 {
                let (px, py) = (self.f.wx(x), self.f.wy(y));
                if pad.shape.depth(px, py) < need {
                    continue;
                }
                // (a pad that holds its footprint's own thermal vias: none of ours on top of them)
                let i = y * self.f.w + x;
                if kind.hole_near.get(i >> 6).map_or(false, |w| w & (1 << (i & 63)) != 0) {
                    continue;
                }
                let vl = self.costs.via_net[y * self.f.w + x];
                if vl != 0 && vl != net {
                    continue;
                }
                // (where its plane is: the plane's own sites leave out every pad, this one too)
                if !self.plane_holds(net, px, py) {
                    continue;
                }
                if !(0..self.f.nl).all(|ll| {
                    let c = &self.f.cells[self.f.idx(ll, y, x)];
                    sdist(c, net) >= kind.t && ddist(c, net) >= kind.t
                }) {
                    continue;
                }
                if self.net_vias[net as usize].iter().any(|&(vx, vy)| {
                    let (dx, dy) = (vx as i64 - x as i64, vy as i64 - y as i64);
                    dx * dx + dy * dy < kind.gap2
                }) {
                    continue;
                }
                cand.push((hypot(px - pad.x, py - pad.y), x, y));
            }
        }
        cand.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap());
        cand.first().map(|&(_, x, y)| (x, y))
    }

    /// A via inside the pad of a plane drop (an exposed pad inside its ring of pins). True when it was laid.
    pub(crate) fn drop_in_pad(&mut self, j: usize) -> bool {
        let net = self.jobs[j].net;
        let p = self.jobs[j].pad.unwrap();
        let pl = self.sc.nets[net as usize].plane.unwrap();
        let Some((x, y)) = self.via_site_in_pad(net, p) else { return false };
        let l = if self.sc.pads[p].back { self.f.nl - 1 } else { 0 };
        let path = [(l as u8, y as u16, x as u16), (pl as u8, y as u16, x as u16)];
        self.commit(j, &path, Some(p), None);
        true
    }
}
