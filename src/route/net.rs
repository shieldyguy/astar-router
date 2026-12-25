//! A whole net: its pads joined one at a time into a tree.

use super::{Ask, End, Job, JobKind, Node, Router};
use crate::geom::hypot;
use crate::scene::Scene;

/// A pad's name, REF.NUM.
fn pname(sc: &Scene, p: usize) -> String {
    format!("{}.{}", sc.pads[p].ref_, sc.pads[p].num)
}
use std::collections::HashMap;

/// What comes into a net's tree.
enum Come {
    Pad(usize),
    /// a group of the pour's pieces
    Fill(u32),
    /// an island of old copper (`old`)
    Isle(usize),
}

/// An end of a track laid before the tree grows (a near pair's, a guide's): a pad of the net, by its
/// place among the net's pads, or an island of old copper.
#[derive(Clone, Copy, PartialEq)]
enum Link {
    Pad(usize),
    Isle(usize),
}

impl Link {
    fn come(self) -> Come {
        match self {
            Link::Pad(i) => Come::Pad(i),
            Link::Isle(k) => Come::Isle(k),
        }
    }
}

/// A net's tree as it grows.
struct Grown {
    joined: Vec<bool>,
    /// per pad: how far the nearest joined pad is
    mind: Vec<f64>,
    /// every node the net's copper stands on (a later pad may join it anywhere)
    tree: Vec<(u8, u16, u16)>,
    /// the nodes of it that are a pad's or a via's: all that a net with fill to go down into may end
    /// on besides the fill (never a track of its own)
    stand: Vec<(u8, u16, u16)>,
    /// the pour's groups the tree has, and their nodes with fill on all four sides
    taken: Vec<u32>,
    fill_t: Vec<u32>,
    /// the islands of old copper the tree has
    isles: Vec<usize>,
    /// the fill the tree leans on: (a cell, the group it was in)
    ends: Vec<(u32, u32)>,
}

pub const NET: JobKind = JobKind { name: "net", pass: "route", route: Router::route_net };

/// One pad of a net with no plane, by itself: the job of a pad whose own copper the board came with
/// (`route::warm`). In a net with a pour that is the pad's way down into the pour; in one with none, the
/// pad's leg, the copper the rest of the net does without. Routed, it is the net's tree with every other
/// pad taken as joined, and in a net with no pour with the copper of the net's other jobs to end on.
pub const POUR_DROP: JobKind = JobKind { name: "pour drop", pass: "route", route: Router::route_tree };

/// The same in a net with no pour: the pad's leg.
pub const LEG: JobKind = JobKind { name: "leg", pass: "route", route: Router::route_tree };

impl Router {
    /// One job a net that has no plane: wide nets first (they need the room), then the short before
    /// the long; and after all of those the nets that give way (`slow`), in the same order among
    /// themselves. The order of the jobs is the order of the first pass and of every round, so a
    /// net that gives way is laid, and laid again, round what the others have just laid. (The two
    /// nets of a pair that is laid as a pair stand before all of these, with the pairs, named or not.)
    pub(crate) fn make_net_jobs(&mut self) {
        // what never changes about the pours of the nets that have one (`fill`)
        for ni in 1..self.sc.nets.len() {
            if self.sc.nets[ni].pads.len() >= 2 && self.sc.nets[ni].plane.is_none() {
                if let Some(b) = self.pour_base(ni as u16) {
                    self.pours.insert(ni as u16, b);
                }
            }
        }
        let mut nets = Vec::new();
        for (ni, n) in self.sc.nets.iter().enumerate() {
            if ni == 0 || !n.wanted() || n.plane.is_some() {
                continue;
            }
            let (mut x0, mut y0, mut x1, mut y1) = (f64::MAX, f64::MAX, f64::MIN, f64::MIN);
            for &p in &n.pads {
                let pad = &self.sc.pads[p];
                x0 = x0.min(pad.x);
                y0 = y0.min(pad.y);
                x1 = x1.max(pad.x);
                y1 = y1.max(pad.y);
            }
            nets.push((ni, n.width, (x1 - x0) + (y1 - y0)));
        }
        let gives = |ni: usize| self.slow.get(ni).copied().unwrap_or(false);
        nets.sort_by(|a, b| gives(a.0).cmp(&gives(b.0)).then(b.1.partial_cmp(&a.1).unwrap()).then(a.2.partial_cmp(&b.2).unwrap()));
        // a pair with no room for its two tracks out of its pads is no pair, whatever is routed: said
        // here, so that its two nets stand in the order as the nets they are
        for di in 0..self.duos.len() {
            self.no_ports(di);
        }
        // (the pairs before everything else: side by side they need the most room, and the straight way)
        let (first, rest): (Vec<_>, Vec<_>) = nets.into_iter().partition(|&(ni, _, _)| self.duo_of(ni as u16).is_some());
        for (ni, _, _) in first.into_iter().chain(rest) {
            self.add_job(Job::new(NET, ni as u16, None));
        }
        // (a pad whose own way down into its net's pour, or whose own leg of a net with none, stands on
        // the board has a job of its own: `warm`)
        let own: Vec<(u16, usize)> = self.sc.warm.iter().filter(|w| self.sc.nets[w.0 as usize].plane.is_none()).filter_map(|w| w.1.map(|p| (w.0, p))).collect();
        for (net, p) in own {
            if self.net_job(net).is_some() && !self.drop_of.contains_key(&p) {
                self.add_job(Job::new(if self.pours.contains_key(&net) { POUR_DROP } else { LEG }, net, Some(p)));
            }
        }
    }

    /// Is this a surface pad inside a ring of its part's other pads (the exposed pad of a QFN)? Such a pad
    /// cannot be left on its own layer.
    pub(crate) fn ringed(&self, p: usize) -> bool {
        let pad = &self.sc.pads[p];
        if pad.tht {
            return false;
        }
        let (x0, y0, x1, y1) = pad.shape.bbox();
        if (x1 - x0).min(y1 - y0) < self.cfg.vip_mm {
            return false;
        }
        let (mut l, mut r, mut u, mut d) = (false, false, false, false);
        for (qi, q) in self.sc.pads.iter().enumerate() {
            if qi == p || q.ref_ != pad.ref_ || q.back != pad.back {
                continue;
            }
            let (in_x, in_y) = (q.x > x0 && q.x < x1, q.y > y0 && q.y < y1);
            l |= q.x < x0 && in_y;
            r |= q.x > x1 && in_y;
            u |= q.y < y0 && in_x;
            d |= q.y > y1 && in_x;
        }
        l && r && u && d
    }

    /// A whole net: its pads joined one at a time into a tree, the nearest pad next. Each search runs
    /// from the new pad to the tree: a pad that other copper has shut in then shows it at once (its
    /// search runs dry in a few nodes) instead of after the whole board has been searched from the far side.
    /// A net with a pour: the pads its fill joins come into the tree together, and a track may end
    /// anywhere in fill the tree has (`fill`).
    pub(crate) fn route_net(&mut self, j: usize) {
        let net = self.jobs[j].net;
        // a net of a pair is routed with its mate, by the first of the two (`duo`): a job that is done
        // was routed so since it was last lifted
        if let Some(di) = self.duo_of(net) {
            if self.jobs[j].done {
                return;
            }
            let (lead, mate) = (self.net_job(self.duos[di].p), self.net_job(self.duos[di].n));
            if let (Some(lead), Some(mate)) = (lead, mate) {
                if j == mate && self.jobs[lead].done {
                    // (the lead stands without its mate, routed as a net of its own: both again)
                    self.lift(lead);
                }
                self.route_duo(di, lead, mate);
                return;
            }
        }
        self.route_tree(j);
    }

    /// A near pair's way (`Scene::near`): from pad `b` to the copper its mates stand in, on their own
    /// layer: the nearest mate's pad, or a track that stands on those pads on the layer (`on`, the
    /// nodes of it: `Old::near_on`). The pad it goes to, the layer, and what the search found (the
    /// path, whether it runs through other copper).
    fn near_way(&mut self, net: u16, b: usize, mates: &[usize], on: &[Node]) -> Option<(usize, usize, Option<(Vec<Node>, bool)>)> {
        let room = |q: usize| self.sc.pads[b].shape.gap(&self.sc.pads[q].shape);
        let &t = mates.iter().filter(|&&q| self.sc.pads[q].back == self.sc.pads[b].back || self.sc.pads[q].tht).min_by(|&&p, &&q| room(p).partial_cmp(&room(q)).unwrap())?;
        let l = self.pad_layers(b)[0];
        let mut sources = Vec::new();
        self.pad_sources(b, &mut sources);
        let (ux, uy) = self.f.node_near(self.sc.pads[b].x, self.sc.pads[b].y);
        let (mut aim, mut best) = (None, i64::MAX);
        for (x, y) in self.acc[t].iter().map(|a| (a.x, a.y)).chain(on.iter().filter(|n| n.0 as usize == l).map(|n| (n.2, n.1))) {
            self.search.mark_target(&self.f, l, y as usize, x as usize);
            let (dx, dy) = (x as i64 - ux as i64, y as i64 - uy as i64);
            if dx * dx + dy * dy < best {
                best = dx * dx + dy * dy;
                aim = Some((x, y));
            }
        }
        let Some(aim) = aim.filter(|_| !sources.is_empty()) else {
            self.search.clear_targets();
            return None;
        };
        let ask = Ask {
            net,
            sources,
            tbox: (aim.0 as i32, aim.1 as i32, aim.0 as i32, aim.1 as i32),
            tlayers: 1 << l,
            plane_goal: None,
            own_vias: Vec::new(),
            own_pads: Vec::new(),
            via_mm: 1000.0,
            rip_mm: self.cfg.rip_mm,
            hard: 20_000,
            cap: 20_000,
            priced: self.whole,
            shut: false,
            down: false,
            full: false,
            what: if self.cfg.verbose { format!("near {} {}.{}", self.sc.nets[net as usize].name, self.sc.pads[b].ref_, self.sc.pads[b].num) } else { String::new() },
        };
        let found = self.solve(&ask);
        self.search.clear_targets();
        Some((t, l, found))
    }

    /// Why a near pair's way (`near_way`) is not one to lay, or None where it is: no way on the layer,
    /// or the nets whose copper holds it.
    pub(crate) fn near_fault(&self, net: u16, l: usize, found: &Option<(Vec<Node>, bool)>) -> Option<String> {
        let on = &self.sc.layers[l];
        match found {
            None => Some(format!("no way on {} within what the search may try", on)),
            Some((path, _)) if path.iter().any(|n| n.0 as usize != l) => Some(format!("no way that stays on {}", on)),
            Some((_, false)) => None,
            Some((path, true)) => {
                let reach = self.t_min(net) as f64 * crate::field::TICK + 1e-6;
                let mut who: Vec<u16> = Vec::new();
                for &(pl, y, x) in path {
                    let mut hit: Vec<(u32, u16)> = Vec::new();
                    self.foreign_near(pl as usize, y as usize, x as usize, net, reach, &mut hit);
                    for (_, n) in hit {
                        if !who.contains(&n) {
                            who.push(n);
                        }
                    }
                }
                let names: Vec<&str> = who.iter().take(4).map(|&n| self.sc.nets[n as usize].name.as_str()).collect();
                Some(if names.is_empty() { format!("the way on {} is held by copper that stays", on) } else { format!("the way on {} is held by {}", on, names.join(", ")) })
            }
        }
    }

    /// The near pairs of a net's own job (`Scene::near`): a pad that is to stand by another is joined to that
    /// one's copper on their own layer, at the pad of it whose copper is nearest its own, edge to
    /// edge. Only by a way that is free and stays on the layer, and, where the whole board is laid
    /// (`Router::whole`), only where no way through another net's copper costs less with its price in
    /// (`search::Query::priced`: a ring round a track that stands between the two pads is not the
    /// pair's track); else it is a pad of the net like any, joined by a link in the net's turn, and
    /// the rounds settle which of the two nets moves over.
    /// And only where no copper joins the two yet: copper that stands (`Router::joined`), or on their
    /// layer the pairs' tracks laid before it in this loop. A net's copper is a tree: a way ends in the
    /// first pad it runs through that is joined to a mate on the layer already, by the board's own
    /// copper (the pad is a mate itself: `Old::near`) or by those tracks.
    ///
    /// What the tracks are in the net's tree: the pad access nodes they draw the stubs of, the links
    /// they make between the net's pads, and for a bypass pair the pin and the capacitor it goes on from.
    ///
    /// `early`: called before any net is joined (`near_first`). The tracks are laid on the job and
    /// kept (`near_early`); the job's own turn takes them as laid.
    fn lay_near(&mut self, j: usize, pads: &[usize], early: bool) -> (Vec<(usize, u16, u16)>, Vec<(Link, Link, Vec<Node>)>, Vec<(usize, usize)>) {
        let net = self.jobs[j].net;
        if self.jobs[j].pad.is_some() {
            return (Vec::new(), Vec::new(), Vec::new());
        }
        let mut links: Vec<(Link, Link, Vec<Node>)> = Vec::new();
        // pad access nodes whose stub to the pad's centre these tracks draw
        let mut stubbed: Vec<(usize, u16, u16)> = Vec::new();
        // (a pad of the net: where it is among the net's pads)
        let at_pad = |p: usize| pads.iter().position(|&q| q == p).map(Link::Pad);
        // (a pad, the capacitor it goes on to the rest of the net from: a bypass pair whose track is laid)
        let mut by: Vec<(usize, usize)> = Vec::new();
        // (what the pairs' tracks laid in this loop join on a layer: the layer, the two pads)
        let mut flat: Vec<(usize, usize, usize)> = Vec::new();
        // (do those tracks join pad `a` to one of `to` on layer `l`?)
        let on_layer = |flat: &[(usize, usize, usize)], l: usize, a: usize, to: &[usize]| {
            let mut with = to.to_vec();
            loop {
                let Some(q) = flat.iter().filter(|x| x.0 == l).flat_map(|x| [(x.1, x.2), (x.2, x.1)]).find(|x| with.contains(&x.0) && !with.contains(&x.1)).map(|x| x.1) else { break };
                with.push(q);
            }
            with.contains(&a)
        };
        for (k, (b, mates)) in self.old.near.clone().into_iter().enumerate() {
            let Some(ib) = pads.iter().position(|&p| p == b) else { continue };
            if self.sc.pads[b].net != net || self.old.tapped.contains(&b) {
                continue;
            }
            // (what the last laying of this net said of the pair, this one says anew or not at all: a
            // way looked for and not one to lay, `Router::near_not`, and room noted, `Router::room`,
            // which a bypass pair's own job keeps for it. A pair this laying passes by without looking,
            // joined by now or not looked for, is left with neither. Of this pair: a pad may stand in
            // two, and what was said of the other stays)
            self.near_not.retain(|x| x.0 != b || !mates.contains(&x.1));
            if !self.bypass_job.contains_key(&k) {
                self.room.retain(|x| *x != (b, mates[0]));
            }
            // (two pads the net's half of a pair's run joins already, `Job::trunk`: no second track between them)
            if self.jobs[j].trunk.as_ref().map_or(false, |t| t.pads.contains(&b) && mates.iter().any(|q| t.pads.contains(q))) {
                continue;
            }
            // a stated bypass pair has a job of its own, routed before everything (`bypass`): its track
            // is in the tree from the start, and the pin goes on from the capacitor; where it has none,
            // there is no way on the layer to look for again
            if let Some(pj) = self.bypass_job.get(&k).map(|x| x.0) {
                // (lifted in a round, with this net: laid again first, and the net lifted with it next time)
                if !early && (!self.jobs[pj].done || self.bypass_job[&k].1.is_none()) {
                    self.route_job(pj);
                }
                let Some((t, path)) = self.bypass_job[&k].1.clone() else { continue };
                // (what it was joined to: the pin, or the nearer capacitor of the same pin)
                let mates = self.bypass_to.get(&k).cloned().unwrap_or(mates);
                // (should the track give way to another net, `bypass::yield_pairs`, this net is laid again)
                if !self.deps[pj].contains(&j) {
                    self.deps[pj].push(j);
                }
                if !pads.contains(&t) {
                    continue;
                }
                let (first, last) = (path[0], *path.last().unwrap());
                stubbed.push((b, first.2, first.1));
                stubbed.push((t, last.2, last.1));
                // (the tracks it was laid as: one that runs through a pad of the net ends in it)
                for (from, to, nodes) in self.near_pieces(net, &path, b, t) {
                    flat.push((self.pad_layers(b)[0], from, to));
                    if let (Some(a), Some(c)) = (at_pad(from), at_pad(to)) {
                        links.push((a, c, nodes));
                    }
                }
                by.extend(mates.iter().filter_map(|q| pads.iter().position(|p| p == q)).map(|i| (i, ib)));
                continue;
            }
            let stated = self.cfg.bypass.iter().any(|x| x.0 == pname(&self.sc, b) && mates.iter().any(|&q| x.1 == pname(&self.sc, q)));
            // (a track laid before any net was joined, `near_first`, is in the tree as it stands)
            let laid = self.near_early.remove(&k).filter(|e| e.0 == j);
            let (t, l, pieces, at_pad_t, fresh) = match laid {
                Some((_, t, l, pieces, at_pad_t)) => (t, l, pieces, at_pad_t, false),
                None => {
                    // (a pad the tracks laid before it join to its mate on the layer already: no second way)
                    if on_layer(&flat, self.pad_layers(b)[0], b, &mates) {
                        continue;
                    }
                    // (nor where copper that stands joins the two: there a way is looked for only for a caller
                    // that says where copper changed, and one found is noted, not laid; by the net's own job)
                    let stands = self.joined(b, &mates);
                    if stands && early {
                        continue;
                    }
                    if stands && stated {
                        self.bypass_ok.retain(|&c| c != b);
                        self.bypass_why.insert(b, super::bypass::JOINED.to_string());
                    }
                    if stands && self.cfg.pairs_at.is_none() {
                        continue;
                    }
                    // (no way is looked for for a pair the board came without where no copper changed)
                    if self.pair_skips(b, &mates) {
                        continue;
                    }
                    let on = self.old.near_on.get(k).cloned().unwrap_or_default();
                    let Some((t, l, found)) = self.near_way(net, b, &mates, &on) else { continue };
                    // (a way looked for and not one to lay is said, the once: `Router::near_not`)
                    if stands {
                        match self.near_fault(net, l, &found) {
                            None => self.room.push((b, mates[0])),
                            Some(why) if !stated => self.near_not.push((b, t, why)),
                            Some(_) => {}
                        }
                        continue;
                    }
                    if !pads.contains(&t) {
                        continue;
                    }
                    if !stated {
                        if let Some(why) = self.near_fault(net, l, &found) {
                            self.near_not.push((b, t, why));
                        }
                    }
                    if stated {
                        match self.near_fault(net, l, &found) {
                            Some(why) => {
                                self.bypass_ok.retain(|&c| c != b);
                                self.bypass_why.insert(b, why);
                            }
                            None => {
                                self.bypass_why.remove(&b);
                                if !self.bypass_ok.contains(&b) {
                                    self.bypass_ok.push(b);
                                }
                            }
                        }
                    }
                    let Some((path, false)) = found else { continue };
                    if path.iter().any(|n| n.0 as usize != l) {
                        continue;
                    }
                    let path = self.shape(net, path);
                    let last = *path.last().unwrap();
                    // (a way that ends on a track that stands on the mate, not on the mate's pad: it ends where
                    // that copper is, and joins the two all the same)
                    let at_pad_t = self.access_at(t, last.2, last.1).is_some();
                    // (laid as the tracks it is: where it runs through a pad of the net it ends in it, and each
                    // joins its two pads on the layer. The way ends in the first such pad that is joined to a
                    // mate on the layer already: one that is a mate itself (the board's own copper joins it
                    // to the stated one, `Old::near`) or one the pairs' tracks laid before it join to a mate.
                    // It has come to the mates' copper there, and what is past the pad would be a second
                    // way. A way cut so does not end on the pad it aimed at: no stub is drawn there)
                    let mut pieces = self.near_pieces(net, &path, b, t);
                    let whole = pieces.len();
                    if let Some(n) = pieces.iter().position(|p| on_layer(&flat, l, p.1, &mates)) {
                        pieces.truncate(n + 1);
                    }
                    let at_pad_t = at_pad_t && pieces.len() == whole;
                    (t, l, pieces, at_pad_t, true)
                }
            };
            let (first, last) = (pieces[0].2[0], *pieces[pieces.len() - 1].2.last().unwrap());
            stubbed.push((b, first.2, first.1));
            if at_pad_t {
                stubbed.push((t, last.2, last.1));
            }
            let m = pieces.len();
            for (q, (from, to, nodes)) in pieces.iter().enumerate() {
                if fresh {
                    self.commit(j, nodes, (q == 0).then_some(*from), (q + 1 == m && at_pad_t).then_some(*to));
                }
                flat.push((l, *from, *to));
                if let (Some(a), Some(c)) = (at_pad(*from), at_pad(*to)) {
                    links.push((a, c, nodes.clone()));
                }
            }
            if early {
                self.near_early.insert(k, (j, t, l, pieces, at_pad_t));
            }
            // a bypass pair (`Cfg::bypass`): the pin, and what stands in its copper, goes on from the capacitor
            if stated {
                by.extend(mates.iter().filter_map(|q| pads.iter().position(|p| p == q)).map(|i| (i, ib)));
            }
        }
        (stubbed, links, by)
    }

    /// The stated pairs a net's job has still to lay, laid before any net is joined: in a route from
    /// nothing all of them, in a route begun from standing copper those a change left to lay. A net
    /// joined before another's pair is laid may be joined across the lane between that pair's two pads;
    /// the pair then has no way on its layer but a ring, or none.
    pub(crate) fn near_first(&mut self, j: usize) {
        if self.jobs[j].kind.name != NET.name || self.jobs[j].pad.is_some() || self.jobs[j].stood || self.duo_of(self.jobs[j].net).is_some() {
            return;
        }
        let pads: Vec<usize> = self.sc.nets[self.jobs[j].net as usize].pads.clone();
        self.lay_near(j, &pads, true);
    }

    /// A net's pads joined into a tree (`route_net`). A net with its half of a pair's run on the board
    /// already (`Job::trunk`) starts its tree at the two pads that track joins.
    pub(crate) fn route_tree(&mut self, j: usize) {
        let net = self.jobs[j].net;
        // (a pad's own job: that pad alone is routed, with what old copper joins to it)
        let only = self.jobs[j].pad;
        if only.is_none() {
            self.full_at.retain(|k| k.0 != net);
        }
        self.jobs[j].small_links.clear();
        let pads: Vec<usize> = self.sc.nets[net as usize].pads.clone();
        let n = pads.len();
        // the pads this job does not route: in a pad's own job every pad but that one and those old
        // copper joins to it; in the net's job the pads that have a job of their own
        let with_only: Vec<usize> = only.map_or(Vec::new(), |p| self.old.of_pad.get(&p).map_or(vec![p], |&k| self.old.isles[k].pads.clone()));
        // A net with no pour whose pads have jobs of their own (legs: `warm`). Each job's copper ends on
        // another's, so what a job takes as joined is what stands: a pad's leg that stands is its pad's
        // job, and a pad whose leg was lifted is the net's own job's again when that job is routed
        // (the leg's job is then done, with no copper). A leg is routed against a net job that stands;
        // where that is not done, or nothing of the net stands to end on, the net's job is routed, whole.
        // And a leg is one connection only while that connection has a free way: in the rounds a leg
        // that finds none gives way as its net does, the net's job lifted and the net laid whole (below).
        let legged = !self.pours.contains_key(&net) && self.sc.nets[net as usize].plane.is_none() && pads.iter().any(|p| self.drop_of.contains_key(p));
        let stands = |r: &Router, q: usize| r.jobs[q].done && !r.jobs[q].objs.is_empty();
        if legged {
            let nj = self.net_job(net);
            match (only, nj) {
                (Some(_), Some(nj)) => {
                    let any = self.jobs[nj].done && (stands(self, nj) || pads.iter().any(|p| self.drop_of.get(p).map_or(true, |&q| q != j && stands(self, q))));
                    if !any {
                        self.route_job(nj);
                        if self.jobs[j].done {
                            return;
                        }
                    }
                }
                (None, _) => {
                    for &p in &pads {
                        if let Some(&q) = self.drop_of.get(&p) {
                            if !stands(self, q) {
                                self.jobs[q].done = true;
                            }
                        }
                    }
                }
                _ => {}
            }
        }
        // (the pads of legs that are lifted and not yet laid again: nothing ends on them, and they are not this job's)
        let lifted: Vec<usize> = (0..n).filter(|&i| legged && only.is_some() && self.drop_of.get(&pads[i]).map_or(false, |&q| q != j && !self.jobs[q].done)).collect();
        let others: Vec<usize> = (0..n).filter(|&i| match only {
            Some(_) => !with_only.contains(&pads[i]) && !lifted.contains(&i),
            None if legged => self.drop_of.get(&pads[i]).map_or(false, |&q| q != j && stands(self, q)),
            None => self.drop_of.get(&pads[i]).map_or(false, |&q| q != j),
        }).collect();
        // node -> pad, for telling which pad a path ended on
        // (two pads that face each other may have the one node between them: both are kept)
        let mut at: HashMap<(u8, u16, u16), Vec<usize>> = HashMap::new();
        for (i, &p) in pads.iter().enumerate() {
            for &l in &self.pad_layers(p) {
                for a in &self.acc[p] {
                    at.entry((l as u8, a.y, a.x)).or_default().push(i);
                }
            }
        }
        // an exposed pad of a net with no plane to drop to takes a via in itself, and the net leaves it
        // from that via on the other layers; one that old copper takes to the other layers already (its
        // thermal vias, laid before the route) takes none, as a plane's pad does (`old_reaches_plane`)
        let mut pad_via: Vec<Option<(u16, u16)>> = vec![None; n];
        for i in 0..n {
            let p = pads[i];
            if !self.ringed(p) || others.contains(&i) {
                continue;
            }
            let l = self.pad_layers(p)[0];
            let Some(&ol) = self.routable.iter().find(|&&ll| ll != l) else { continue };
            if self.old.of_pad.get(&p).map_or(false, |&k| self.old.isles[k].layers & (1 << ol) != 0) {
                continue;
            }
            if let Some((x, y)) = self.via_site_in_pad(net, p) {
                self.commit(j, &[(l as u8, y as u16, x as u16), (ol as u8, y as u16, x as u16)], Some(p), None);
                pad_via[i] = Some((x as u16, y as u16));
            }
        }
        let (mut cx, mut cy) = (0.0, 0.0);
        for &p in &pads {
            cx += self.sc.pads[p].x / n as f64;
            cy += self.sc.pads[p].y / n as f64;
        }
        let dist = |a: usize, b: usize, sc: &Scene| hypot(sc.pads[pads[a]].x - sc.pads[pads[b]].x, sc.pads[pads[a]].y - sc.pads[pads[b]].y);
        let pour = self.pour(net);
        // A net with a pour has fill to go down into, and is routed conductor by conductor, as the drops
        // of a plane are: each conductor (a pad, or the pads that copper joins already) ends in the fill,
        // by a via of its own at a plane drop's price where the fill is on another layer, or on a pad or
        // a via the net has already, at the price of sharing (`Cfg::share_mm`). Never on a track of its
        // own net: a track is not a place to join, and the pads of a rail are not wired to each other
        // along one
        let priced = pour.is_some();
        // (where the vias the board came with stand, for this net)
        let old_vias: std::collections::HashSet<(u16, u16)> = if priced {
            self.sc.copper.vias.iter().filter(|v| v.net == net).map(|v| self.f.node_near(v.x, v.y)).map(|(x, y)| (x as u16, y as u16)).collect()
        } else {
            std::collections::HashSet::new()
        };
        // With a pour the tree starts in the pour: in its largest piece (with the pieces and the pads
        // that piece is joined to). A pour is copper to go down into, as a plane is: every pad then
        // reaches it the shortest way it can, and none is first wired to another pad through it.
        let mut most: HashMap<u32, usize> = HashMap::new();
        let mut size: HashMap<u32, usize> = HashMap::new();
        if let Some(pm) = &pour {
            for &g in &pm.pad_group {
                *most.entry(g).or_insert(0) += 1;
            }
            for c in 1..pm.cells.len() {
                *size.entry(pm.comp_group[c]).or_insert(0) += pm.cells[c].len();
            }
        }
        let big = size.iter().max_by_key(|&(&g, &c)| (c, std::cmp::Reverse(g))).map(|(&g, _)| g).or_else(|| most.iter().max_by_key(|&(&g, &c)| (c, std::cmp::Reverse(g))).map(|(&g, _)| g));
        let nearest = |in_big: bool| {
            (0..n).filter(|&i| !self.acc[pads[i]].is_empty() && (!in_big || pour.as_ref().map_or(true, |pm| Some(pm.pad_group[i]) == big))).min_by(|&a, &b| {
                let da = hypot(self.sc.pads[pads[a]].x - cx, self.sc.pads[pads[a]].y - cy);
                let db = hypot(self.sc.pads[pads[b]].x - cx, self.sc.pads[pads[b]].y - cy);
                da.partial_cmp(&db).unwrap()
            })
        };
        // (the seed: a pad of the piece the tree starts in; where that piece joins no pad yet, the tree
        // starts as the fill alone, and the pad nearest the middle only sets the order of the others)
        let in_fill = nearest(true);
        let seed = in_fill.or_else(|| nearest(false));
        let Some(seed) = seed else {
            self.jobs[j].open = pads.clone();
            self.jobs[j].done = true;
            return;
        };
        let mut failed = vec![false; n];
        // the tree as it grows
        let mut g = Grown { joined: vec![false; n], mind: (0..n).map(|i| if self.jobs[j].trunk.is_some() { f64::MAX } else { dist(i, seed, &self.sc) }).collect(), tree: Vec::new(), stand: Vec::new(), taken: Vec::new(), fill_t: Vec::new(), isles: Vec::new(), ends: Vec::new() };
        // pad access nodes whose stub to the pad's centre is drawn already
        let mut stubbed: Vec<(usize, u16, u16)> = Vec::new();
        let (fw, per) = (self.f.w, self.f.w * self.f.h);
        // The near pairs first (`lay_near`): their tracks are in the tree from the start
        let (near_stubs, mut links, mut by) = self.lay_near(j, &pads, false);
        stubbed.extend(near_stubs);
        // The guides next (`guide`): the net taken from one pad to another through its checkpoints, as one
        // track, before anything else of it is routed. A guide that has no way is not laid another way:
        // the net is left as it stands, and the report says which leg and what is in the way.
        let mine: Vec<usize> = (0..self.guided.len()).filter(|&gi| self.guided[gi].net == net && only.is_none()).collect();
        for gi in mine {
            let (a, b) = (self.guided[gi].from.clone(), self.guided[gi].to.clone());
            // (an end is a pad of the net, or a place on an island of its old copper)
            let link = |e: &End| match e {
                End::Pad(p) => pads.iter().position(|q| q == p).map(Link::Pad),
                End::At { isle, .. } => isle.map(Link::Isle),
            };
            let (la, lb) = (link(&a), link(&b));
            match if la.is_some() && lb.is_some() { self.lay_guide(j, gi) } else { None } {
                Some(path) => {
                    let (first, last) = (path[0], *path.last().unwrap());
                    if let End::Pad(a) = a {
                        stubbed.push((a, first.2, first.1));
                    }
                    if let End::Pad(b) = b {
                        stubbed.push((b, last.2, last.1));
                    }
                    links.push((la.unwrap(), lb.unwrap(), path));
                }
                None => {
                    if self.guided[gi].failed.is_none() {
                        self.guided[gi].failed = Some("the net has no copper where an end of it was given; nothing of the guide is laid".into());
                    }
                    let a = if let End::Pad(a) = a { Some(a) } else { None };
                    self.jobs[j].open = pads.iter().copied().filter(|&p| Some(p) != a).collect();
                    self.jobs[j].walled = self.jobs[j].open.clone();
                    self.jobs[j].done = true;
                    return;
                }
            }
        }
        // the net's islands of old copper (`old`), and for each the pieces of the pour its copper lies in:
        // (a cell of the piece, the piece's group)
        let isle_of: Vec<Option<usize>> = pads.iter().map(|p| self.old.of_pad.get(p).copied()).collect();
        // a bypass pair the board came joined, in one island of its copper: what stands in that island goes
        // on from the capacitor too
        for (c, p) in &self.cfg.bypass {
            let at = |n: &String| pads.iter().position(|&q| pname(&self.sc, q) == *n);
            if let (Some(ic), Some(ip)) = (at(c), at(p)) {
                if isle_of[ic].is_some() && isle_of[ic] == isle_of[ip] && !by.iter().any(|x| x.1 == ic || x.0 == ic) {
                    let more: Vec<(usize, usize)> = (0..n).filter(|&i| i != ic && isle_of[i] == isle_of[ic] && !by.iter().any(|x| x.0 == i)).map(|i| (i, ic)).collect();
                    by.extend(more);
                }
            }
        }
        let mut isle_fill: std::collections::BTreeMap<usize, Vec<(u32, u32)>> = std::collections::BTreeMap::new();
        if let Some(pm) = &pour {
            for (k, isle) in self.old.isles.iter().enumerate().filter(|(_, i)| i.net == net) {
                let mut seen: Vec<u32> = Vec::new();
                for &(l, y, x) in isle.nodes.iter().chain(isle.through.iter()) {
                    let cell = self.f.idx(l as usize, y as usize, x as usize);
                    let c = pm.comp[cell];
                    if c != 0 && !seen.contains(&c) {
                        seen.push(c);
                        isle_fill.entry(k).or_default().push((cell as u32, pm.comp_group[c as usize]));
                    }
                }
            }
        }
        // What comes into the tree comes with all it is joined to already: a pad with the fill of its pour
        // and with its island of old copper, fill with the pads and the islands it reaches, an island with
        // its pads and the fill it lies in.
        let take = |first: Come, r: &Router, g: &mut Grown| {
            let mut todo = vec![first];
            while let Some(what) = todo.pop() {
                match what {
                    Come::Pad(i) => {
                        if g.joined[i] {
                            continue;
                        }
                        g.joined[i] = true;
                        // (nothing of the net ends on a tapped pin whose run stands: `Scene::taps`)
                        for a in r.acc[pads[i]].iter().filter(|_| !r.old.tapped.contains(&pads[i])) {
                            for &l in &r.pad_layers(pads[i]) {
                                g.tree.push((l as u8, a.y, a.x));
                                g.stand.push((l as u8, a.y, a.x));
                            }
                        }
                        if let Some((x, y)) = pad_via[i] {
                            for &l in &r.routable {
                                g.tree.push((l as u8, y, x));
                                g.stand.push((l as u8, y, x));
                            }
                        }
                        for k in 0..n {
                            let d = dist(k, i, &r.sc);
                            if d < g.mind[k] {
                                g.mind[k] = d;
                            }
                        }
                        if let Some(pm) = &pour {
                            todo.push(Come::Fill(pm.pad_group[i]));
                        }
                        if let Some(k) = isle_of[i] {
                            todo.push(Come::Isle(k));
                        }
                        // (a near pair's track that ends on the pad: the pad at its other end, and a
                        // track may end on it. One that ran through a pad of the net ends in it,
                        // `near_pieces`; a pad a track only lies on is a pad like any, with a leg of its own)
                        for (a, b, path) in links.iter().filter(|x| x.0 == Link::Pad(i) || x.1 == Link::Pad(i)) {
                            g.tree.extend(path.iter().copied());
                            todo.push((if *a == Link::Pad(i) { *b } else { *a }).come());
                        }
                    }
                    Come::Fill(grp) => {
                        let Some(pm) = &pour else { continue };
                        if g.taken.contains(&grp) {
                            continue;
                        }
                        g.taken.push(grp);
                        todo.extend((0..n).filter(|&i| !g.joined[i] && pm.pad_group[i] == grp).map(Come::Pad));
                        // (its nodes with fill on all four sides: a track may end on any of them)
                        for c in (1..pm.cells.len()).filter(|&c| pm.comp_group[c] == grp) {
                            for &k in &pm.cells[c] {
                                let k = k as usize;
                                let (x, y) = ((k % per) % fw, (k % per) / fw);
                                if x > 0 && y > 0 && x + 1 < fw && y + 1 < r.f.h && [k - 1, k + 1, k - fw, k + fw].iter().all(|&q| pm.comp[q] == c as u32) {
                                    g.fill_t.push(k as u32);
                                }
                            }
                        }
                        for (&k, cells) in &isle_fill {
                            if cells.iter().any(|c| c.1 == grp) {
                                todo.push(Come::Isle(k));
                            }
                        }
                    }
                    Come::Isle(k) => {
                        if g.isles.contains(&k) {
                            continue;
                        }
                        g.isles.push(k);
                        g.tree.extend(r.old.isles[k].nodes.iter().copied());
                        g.stand.extend(r.old.isles[k].nodes.iter().copied().filter(|n| old_vias.contains(&(n.2, n.1))));
                        // (a guide's track that ends on it: the track, and what is at its other end)
                        for (a, b, path) in links.iter().filter(|x| x.0 == Link::Isle(k) || x.1 == Link::Isle(k)) {
                            g.tree.extend(path.iter().copied());
                            todo.push((if *a == Link::Isle(k) { *b } else { *a }).come());
                        }
                        todo.extend(r.old.isles[k].pads.iter().filter_map(|p| pads.iter().position(|q| q == p)).map(Come::Pad));
                        // old copper that lies in the pour is one with it, and leans on that fill
                        for &(cell, grp) in isle_fill.get(&k).map_or(&[][..], |v| &v[..]) {
                            g.ends.push((cell, grp));
                            todo.push(Come::Fill(grp));
                        }
                    }
                }
            }
        };
        let trunk_pads: Vec<usize> = self.jobs[j].trunk.as_ref().map_or(Vec::new(), |t| t.pads.iter().filter_map(|q| pads.iter().position(|x| x == q)).collect());
        match (&pour, big, in_fill) {
            // (a pair's track runs from pad to pad: the tree is those two pads, and every other pad goes to the nearer)
            _ if !trunk_pads.is_empty() => {
                for &i in &trunk_pads {
                    take(Come::Pad(i), self, &mut g);
                }
                // (and the track itself: another pad of the net is joined to it wherever that is nearest)
                g.tree.extend(self.jobs[j].trunk.as_ref().map_or(Vec::new(), |t| t.on.iter().map(|o| o.0).collect()));
            }
            // (a pad's own job: the tree is the rest of the net, taken below)
            _ if only.is_some() => {}
            // (a net whose legs stand: the tree is what stands)
            _ if legged && !others.is_empty() => {}
            (Some(_), Some(grp), None) if size.contains_key(&grp) => take(Come::Fill(grp), self, &mut g),
            _ => take(Come::Pad(seed), self, &mut g),
        }
        // (the pads that are not this job's are joined as far as it goes: each with its fill and its copper)
        // (in the net's job a pad whose own job stands in the pour is joined by the piece of fill that job
        // ends in: with the tree once the tree has that piece, which is linked like any piece it lacks)
        // (a way down that stands in fill on two layers makes the two pieces one)
        let mut leans: Vec<Vec<(u32, u32)>> = vec![Vec::new(); n];
        if let (None, Some(pm)) = (only, &pour) {
            for &i in &others {
                let q = self.drop_of[&pads[i]];
                if self.jobs[q].done {
                    leans[i] = self.jobs[q].pour_ends.iter().filter_map(|e| {
                        let c = pm.comp[e.0 as usize] as usize;
                        (c != 0).then(|| (e.0, pm.comp_group[c]))
                    }).collect();
                }
            }
        }
        for &i in others.iter().filter(|&&i| leans[i].is_empty()) {
            take(Come::Pad(i), self, &mut g);
        }
        let mut leant: Vec<u32> = Vec::new();
        let lean_in = |i: usize, r: &Router, g: &mut Grown, leant: &mut Vec<u32>| {
            take(Come::Pad(i), r, g);
            for &(cell, grp) in &leans[i] {
                leant.push(cell);
                g.ends.push((cell, grp));
                take(Come::Fill(grp), r, g);
            }
        };
        loop {
            let Some(i) = others.iter().copied().find(|&i| !g.joined[i] && leans[i].iter().any(|x| g.taken.contains(&x.1))) else { break };
            lean_in(i, self, &mut g, &mut leant);
        }
        // (the copper of the net's other jobs, in a net with legs: a track may end anywhere on it, and a
        // pad it lies on is joined by it)
        let mut kin_owner: HashMap<Node, usize> = HashMap::new();
        if legged {
            for i in lifted.iter().copied() {
                g.joined[i] = true;
            }
            let kin = self.kin(j);
            for &(node, q) in &kin.nodes {
                g.tree.push(node);
                kin_owner.insert(node, q);
            }
            for p in kin.pads {
                if let Some(i) = pads.iter().position(|&q| q == p) {
                    take(Come::Pad(i), self, &mut g);
                }
            }
            self.kin_at = kin.feet;
        }
        let ends_before = g.ends.len();
        // the pads the board itself leaves no way to (`Job::walled`): one with no node to stand on, and
        // those a routing before this saw walled in. What stays does not change, so they are not tried
        // again; but a pour's fill does, and a net with one is asked afresh each time.
        let mut walled: Vec<usize> = if pour.is_some() && !self.strict { Vec::new() } else { self.jobs[j].walled.clone() };
        let mut walled_loose = 0;
        for i in 0..n {
            if self.acc[pads[i]].is_empty() && !walled.contains(&pads[i]) {
                walled.push(pads[i]);
            }
            if walled.contains(&pads[i]) && (pour.is_none() || self.acc[pads[i]].is_empty()) {
                failed[i] = true;
            }
        }
        // (the pieces of the net's fill that found no way to the tree: `route_tree`'s loop)
        let mut no_link: Vec<u32> = Vec::new();
        // old copper of the net that no pad stands on is part of the net all the same (KiCad counts a
        // track that hangs loose as not joined): each such island is joined like a pad, once the pads are
        let lone: Vec<usize> = (0..self.old.isles.len()).filter(|&k| only.is_none() && self.old.isles[k].net == net && self.old.isles[k].pads.is_empty()).collect();
        let mut loose: Vec<usize> = Vec::new();
        loop {
            let next = (0..n).filter(|&i| !g.joined[i] && !failed[i]).min_by(|&a, &b| g.mind[a].partial_cmp(&g.mind[b]).unwrap());
            let next = next.map(|u| by.iter().find(|x| x.0 == u && !g.joined[x.1] && !failed[x.1]).map_or(u, |x| x.1));
            let isle = if next.is_none() { lone.iter().copied().find(|k| !g.isles.contains(k) && !loose.contains(k)) } else { None };
            if next.is_none() && isle.is_none() {
                break;
            }
            if let Some(u) = next.filter(|&u| leans[u].iter().any(|x| g.taken.contains(&x.1))) {
                lean_in(u, self, &mut g, &mut leant);
                continue;
            }
            // The pieces of the net's fill that the tree does not have. A rail poured as regions has a
            // piece under each part, and the pads over a piece go down into that piece. So when the pad
            // that is next stands over a piece the tree lacks, that piece is joined to the tree first, as
            // a conductor of its own: from anywhere in it (up by a via where its layer takes no track) to
            // the tree's fill, or to a pad or a via of the tree. The tree has by then grown as near as its
            // pads bring it. A piece that finds no way stays out, and its pads are wired as pads without
            // fill are.
            let lacks = match (priced, next, &pour) {
                (true, Some(u), Some(pm)) => {
                    let (x, y) = self.f.node_near(self.sc.pads[pads[u]].x, self.sc.pads[pads[u]].y);
                    leans[u].first().map(|x| x.1).or_else(|| (0..self.f.nl).map(|l| pm.comp[self.f.idx(l, y, x)] as usize).find(|&c| c != 0).map(|c| pm.comp_group[c])).filter(|grp| !g.taken.contains(grp) && !no_link.contains(grp)).map(|grp| (u, grp))
                }
                _ => None,
            };
            if let (Some((u, grp)), Some(pm)) = (lacks, &pour) {
                let mut sources: Vec<(u8, u16, u16, u32)> = Vec::new();
                for c in (1..pm.cells.len()).filter(|&c| pm.comp_group[c] == grp) {
                    for &k in &pm.cells[c] {
                        let k = k as usize;
                        let (x, y) = ((k % per) % fw, (k % per) / fw);
                        if x > 0 && y > 0 && x + 1 < fw && y + 1 < self.f.h && [k - 1, k + 1, k - fw, k + fw].iter().all(|&q| pm.comp[q] == c as u32) {
                            sources.push(((k / per) as u8, y as u16, x as u16, 0));
                        }
                    }
                }
                if sources.is_empty() || (g.stand.is_empty() && g.fill_t.is_empty()) {
                    no_link.push(grp);
                    continue;
                }
                let (ux, uy) = self.f.node_near(self.sc.pads[pads[u]].x, self.sc.pads[pads[u]].y);
                let mut aim = g.stand.first().copied().unwrap_or((0, 0, 0));
                let mut best = i64::MAX;
                for &k in &g.fill_t {
                    let k = k as usize;
                    self.search.mark_target_at(k);
                    let (x, y) = ((k % per) % fw, (k % per) / fw);
                    let (dx, dy) = (x as i64 - ux as i64, y as i64 - uy as i64);
                    if dx * dx + dy * dy < best {
                        best = dx * dx + dy * dy;
                        aim = ((k / per) as u8, y as u16, x as u16);
                    }
                }
                for &(l, y, x) in &g.stand {
                    self.search.mark_dear(&self.f, l as usize, y as usize, x as usize);
                    let (dx, dy) = (x as i64 - ux as i64, y as i64 - uy as i64);
                    if dx * dx + dy * dy < best {
                        best = dx * dx + dy * dy;
                        aim = (l, y, x);
                    }
                }
                let ask = Ask {
                    net,
                    sources,
                    tbox: (aim.2 as i32, aim.1 as i32, aim.2 as i32, aim.1 as i32),
                    tlayers: 1 << aim.0,
                    plane_goal: None,
                    own_vias: self.net_vias[net as usize].clone(),
                    own_pads: Vec::new(),
                    via_mm: self.cfg.via_mm,
                    rip_mm: if self.laid_first(net) { 0.0 } else { self.cfg.rip_mm },
                    hard: 30_000 + (self.f.w * self.f.h) as u64 / 40,
                    cap: 400_000 + (self.f.w * self.f.h) as u64 / 4,
                    priced: self.whole,
                    shut: self.laid_first(net),
                    down: true,
                    full: true,
                    what: if self.cfg.verbose { format!("net {} fill under {}.{}", self.sc.nets[net as usize].name, self.sc.pads[pads[u]].ref_, self.sc.pads[pads[u]].num) } else { String::new() },
                };
                // (where the rail's own via finds no way, the link is laid as any track of the net is, with
                // the board's smaller via where only that fits, and the plan says so: a piece left out
                // may leave its pads no way at all)
                let mut found = self.solve(&ask);
                let small_link = found.is_none() && {
                    found = self.solve(&Ask { full: false, ..ask });
                    found.is_some()
                };
                self.search.clear_targets();
                if small_link {
                    self.jobs[j].small_links.push(pads[u]);
                }
                let Some((path, may_clash)) = found else {
                    no_link.push(grp);
                    continue;
                };
                // (the link is the rail: where it changes layer it lays the rail's own via. The sites are
                // marked before the clashes are noted, for a clash at a via is that of the via laid there:
                // `via_is_small`)
                let rail = |path: &[Node]| -> Vec<(u16, usize, usize)> {
                    (1..path.len()).filter(|&k| path[k].0 != path[k - 1].0).map(|k| (net, path[k].2 as usize, path[k].1 as usize)).collect()
                };
                let marked: Vec<(u16, usize, usize)> = if small_link { Vec::new() } else { rail(&path).into_iter().filter(|s| self.full_at.insert(*s)).collect() };
                let (before, pairs_before) = (self.jobs[j].clash_cells.len(), self.pairs.len());
                if may_clash {
                    self.note_clashes(j, &path);
                }
                // (a net laid first, `Router::laid_first`: what stands where it runs is lifted, and routed again
                // round it in the rounds)
                let clashed = self.jobs[j].clash_cells.len() > before && !self.press(j, net, None, pairs_before, before);
                let path = if clashed { path } else { self.shape(net, path) };
                let (first, last) = (path[0], *path.last().unwrap());
                let mut to = at.get(&last).and_then(|v| v.iter().copied().find(|&i| g.joined[i])).map(|i| pads[i]);
                if let Some(p) = to {
                    if stubbed.contains(&(p, last.2, last.1)) {
                        to = None;
                    } else {
                        stubbed.push((p, last.2, last.1));
                    }
                }
                // (the path as it is laid: the marks are those of its own changes of layer)
                if !small_link {
                    for s in &marked {
                        self.full_at.remove(s);
                    }
                    self.full_at.extend(rail(&path));
                }
                self.commit(j, &path, None, to);
                self.jobs[j].rough |= clashed;
                // (it leans on the fill at each end that is in fill)
                for node in [first, last] {
                    let k = self.f.idx(node.0 as usize, node.1 as usize, node.2 as usize);
                    let c = pm.comp[k] as usize;
                    if c != 0 {
                        g.ends.push((k as u32, pm.comp_group[c]));
                    }
                }
                for (k, &(l, y, x)) in path.iter().enumerate() {
                    let change = (k > 0 && path[k - 1].0 != l) || (k + 1 < path.len() && path[k + 1].0 != l);
                    if change {
                        for &ll in &self.routable {
                            g.tree.push((ll as u8, y, x));
                            g.stand.push((ll as u8, y, x));
                        }
                    } else {
                        g.tree.push((l, y, x));
                    }
                }
                take(Come::Fill(grp), self, &mut g);
                continue;
            }
            let mut sources: Vec<(u8, u16, u16, u32)> = Vec::new();
            let mut mates: Vec<usize> = Vec::new();
            if let Some(u) = next {
                if !self.old.tapped.contains(&pads[u]) {
                    self.pad_sources(pads[u], &mut sources);
                }
                if let Some((x, y)) = pad_via[u] {
                    for &l in &self.routable {
                        sources.push((l as u8, y, x, 0));
                    }
                }
                // a pad that stands in an island of old copper: the track may leave from anywhere on
                // the island, or from another pad of it
                // (a bypass capacitor is left from its own pad: the via stands by it)
                if let Some(k) = isle_of[u].filter(|_| !by.iter().any(|x| x.1 == u)) {
                    sources.extend(self.old.isles[k].nodes.iter().map(|&(l, y, x)| (l, y, x, 0)));
                    mates = self.old.isles[k].pads.iter().filter_map(|p| pads.iter().position(|q| q == p)).filter(|&i| i != u).collect();
                    for &i in mates.iter().filter(|&&i| !self.old.tapped.contains(&pads[i])) {
                        self.pad_sources(pads[i], &mut sources);
                    }
                }
            }
            if let Some(k) = isle {
                sources.extend(self.old.isles[k].nodes.iter().map(|&(l, y, x)| (l, y, x, 0)));
                // (no node of it where a track may stand, or nothing yet to join it to)
                if sources.is_empty() || (g.tree.is_empty() && g.fill_t.is_empty()) {
                    loose.push(k);
                    continue;
                }
            }
            // the goal is any node of the tree; the heuristic aims at the tree node nearest the pad
            let (ux, uy) = match next {
                Some(u) => self.f.node_near(self.sc.pads[pads[u]].x, self.sc.pads[pads[u]].y),
                None => (sources[0].2 as usize, sources[0].1 as usize),
            };
            let mut aim = g.tree.first().copied().unwrap_or((0, 0, 0));
            let mut best = i64::MAX;
            for &k in &g.fill_t {
                let k = k as usize;
                self.search.mark_target_at(k);
                let (x, y) = ((k % per) % fw, (k % per) / fw);
                let (dx, dy) = (x as i64 - ux as i64, y as i64 - uy as i64);
                let d = dx * dx + dy * dy;
                if d < best {
                    best = d;
                    aim = ((k / per) as u8, y as u16, x as u16);
                }
            }
            for &(l, y, x) in if priced { &g.stand } else { &g.tree } {
                if priced {
                    self.search.mark_dear(&self.f, l as usize, y as usize, x as usize);
                } else {
                    self.search.mark_target(&self.f, l as usize, y as usize, x as usize);
                }
                let (dx, dy) = (x as i64 - ux as i64, y as i64 - uy as i64);
                let d = dx * dx + dy * dy;
                if d < best {
                    best = d;
                    aim = (l, y, x);
                }
            }
            // (a pad with a front and a back is stood on at its centre and at each end of its middle
            // line, `passes::exits`: the aim is whichever of them is nearest, one point, so a greedy search
            // has no flat stretch of estimate to put its last bend off along)
            let mut tbox = (aim.2 as i32, aim.1 as i32, aim.2 as i32, aim.1 as i32);
            // (a pad with fences is met from outside its part at its outer end, and where that end is the
            // nearest the aim is that one point. Where the end toward the part is the nearer in a
            // straight line, the start is inside the part or has the part between it and the pin, and
            // which end is met the way there settles: the aim is then the stretch between the pad's ends)
            if let Some(&i) = at.get(&aim).and_then(|v| v.iter().find(|&&i| g.joined[i])) {
                let p = pads[i];
                if self.acc[p].iter().any(|a| a.via.is_some()) && !self.access_at(p, aim.2, aim.1).map_or(false, |a| self.faces_out(p, &a)) {
                    for a in &self.acc[p] {
                        tbox = (tbox.0.min(a.x as i32), tbox.1.min(a.y as i32), tbox.2.max(a.x as i32), tbox.3.max(a.y as i32));
                    }
                }
            }
            let ask = Ask {
                net,
                sources,
                tbox,
                tlayers: 1 << aim.0,
                plane_goal: None,
                own_vias: self.net_vias[net as usize].clone(),
                own_pads: Vec::new(),
                via_mm: self.cfg.via_mm,
                rip_mm: if self.laid_first(net) { 0.0 } else { self.cfg.rip_mm },
                hard: 30_000 + (self.f.w * self.f.h) as u64 / 40,
                cap: 400_000 + (self.f.w * self.f.h) as u64 / 4,
                priced: self.whole,
                shut: self.laid_first(net),
                down: priced,
                full: false,
                what: match next {
                    _ if !self.cfg.verbose => String::new(),
                    Some(u) => format!("net {} {}.{}", self.sc.nets[net as usize].name, self.sc.pads[pads[u]].ref_, self.sc.pads[pads[u]].num),
                    None => format!("net {} old copper", self.sc.nets[net as usize].name),
                },
            };
            let found = self.solve(&ask);
            self.search.clear_targets();
            // (a leg with no free way, in the rounds: the net whole)
            let whole = legged && only.is_some() && self.in_rounds;
            if whole && found.is_none() {
                self.as_net(j);
                return;
            }
            let Some((path, may_clash)) = found else {
                match (next, isle) {
                    (Some(u), _) => {
                        failed[u] = true;
                        if self.no_way && !walled.contains(&pads[u]) {
                            walled.push(pads[u]);
                        }
                    }
                    (_, Some(k)) => {
                        loose.push(k);
                        walled_loose += self.no_way as usize;
                    }
                    _ => {}
                }
                continue;
            };
            let (before, pairs_before) = (self.jobs[j].clash_cells.len(), self.pairs.len());
            if may_clash {
                self.note_clashes(j, &path);
            }
            // (a net laid first, `Router::laid_first`: what stands where it runs is lifted, and routed again
            // round it in the rounds)
            let clashed = self.jobs[j].clash_cells.len() > before && !self.press(j, net, None, pairs_before, before);
            if whole && clashed {
                self.jobs[j].clash_cells.truncate(before);
                self.pairs.truncate(pairs_before);
                self.as_net(j);
                return;
            }
            let mut path = if clashed { path } else { self.shape(net, path) };
            // (drawn tight it may run on along the standing copper it starts or ends on: `between`)
            if !clashed {
                self.between(net, &mut path, &[]);
            }
            // the far end: on a joined pad's access node the track runs on to that pad's centre (once)
            let last = *path.last().unwrap();
            let mut to = at.get(&last).and_then(|v| v.iter().copied().find(|&i| Some(i) != next && g.joined[i])).map(|i| pads[i]);
            if let Some(p) = to {
                if stubbed.contains(&(p, last.2, last.1)) {
                    to = None;
                } else {
                    stubbed.push((p, last.2, last.1));
                }
            }
            // the near end: the pad, or the pad of its island the path left from; a path that starts on
            // the pad's own via has its piece from the pad's centre already, and one that starts on old
            // copper starts there (`Router::copper_at`)
            let first = path[0];
            let starts_at = |i: usize| self.pad_layers(pads[i]).contains(&(first.0 as usize)) && self.access_at(pads[i], first.2, first.1).is_some();
            let from = match next {
                Some(u) if pad_via[u].map_or(false, |(x, y)| first.2 == x && first.1 == y) => None,
                Some(u) if starts_at(u) => Some(pads[u]),
                _ => mates.iter().copied().find(|&i| starts_at(i)).map(|i| pads[i]),
            };
            if let Some(p) = from {
                stubbed.push((p, first.2, first.1));
            }
            self.commit(j, &path, from, to);
            // (in a net with legs: this job stands or falls with the job whose copper or pad its track ends on)
            if legged {
                let on_pad = || at.get(&last).and_then(|v| v.iter().copied().find(|&i| Some(i) != next && g.joined[i])).map(|i| self.drop_of.get(&pads[i]).copied().filter(|&q| stands(self, q)).or(self.net_job(net)));
                if let Some(q) = kin_owner.get(&last).copied().or_else(|| on_pad().flatten()) {
                    if q != j && !self.deps[q].contains(&j) {
                        self.deps[q].push(j);
                    }
                }
            }
            // (a path laid through other copper is kept as found, wiggles and all: once that copper has
            // gone it is pulled tight and drawn again, `redraw`)
            self.jobs[j].rough |= clashed;
            // a track that ends in the pour's fill leans on that fill
            if let Some(pm) = &pour {
                let k = self.f.idx(last.0 as usize, last.1 as usize, last.2 as usize);
                let c = pm.comp[k] as usize;
                if c != 0 && g.taken.contains(&pm.comp_group[c]) {
                    g.ends.push((k as u32, pm.comp_group[c]));
                }
            }
            for (k, &(l, y, x)) in path.iter().enumerate() {
                let change = (k > 0 && path[k - 1].0 != l) || (k + 1 < path.len() && path[k + 1].0 != l);
                if change {
                    for &ll in &self.routable {
                        g.tree.push((ll as u8, y, x));
                        g.stand.push((ll as u8, y, x));
                    }
                } else {
                    g.tree.push((l, y, x));
                }
            }
            match (next, isle) {
                (Some(u), _) => take(Come::Pad(u), self, &mut g),
                (_, Some(k)) => take(Come::Isle(k), self, &mut g),
                _ => {}
            }
        }
        self.jobs[j].loose = loose.iter().filter_map(|&k| self.old.isles[k].nodes.first().map(|&(_, y, x)| (self.f.wx(x as usize), self.f.wy(y as usize)))).collect();
        if let Some(pm) = &pour {
            // (a pad's own job leans on the fill only where its own track ends in it)
            if only.is_none() {
                self.jobs[j].pour_pads = pm.pad_group.clone();
                self.jobs[j].pour_ends = g.ends;
                self.jobs[j].pour_leans = leant;
            } else {
                self.jobs[j].pour_ends = g.ends.split_off(ends_before);
            }
        }
        self.jobs[j].open = (0..n).filter(|&i| !g.joined[i]).map(|i| pads[i]).collect();
        // (a pad that came in with the fill or with old copper after all is not walled)
        walled.retain(|p| self.jobs[j].open.contains(p));
        if !self.strict {
            self.jobs[j].walled_loose = walled_loose;
        }
        self.jobs[j].walled = walled;
        self.jobs[j].done = true;
        self.kin_at.clear();
    }

    /// Leg j gives way as its net: what it has laid is lifted, the net's own job is lifted with every
    /// leg that ends on it, and the net is laid whole by that job, this pad with it.
    fn as_net(&mut self, j: usize) {
        self.kin_at.clear();
        self.lift(j);
        if let Some(nj) = self.net_job(self.jobs[j].net) {
            self.lift(nj);
            self.route_job(nj);
        }
    }

    /// The copper of the other jobs of job j's net that stand, as a track of j may end on it: its nodes
    /// (each with the job whose it is), where the copper lies when that is off its node, and the pads
    /// of the net it lies on. A job the route laid gives the nodes of its paths; one that stands as the
    /// board came (`warm`) the nodes along its tracks' middle lines, as old copper does (`old`).
    pub(crate) fn kin(&self, j: usize) -> Kin {
        let net = self.jobs[j].net;
        let mut kin = Kin { nodes: Vec::new(), feet: HashMap::new(), pads: Vec::new() };
        let (pitch, t) = (self.f.pitch, self.t_min(net));
        let mut seen: std::collections::HashSet<Node> = std::collections::HashSet::new();
        for q in (0..self.jobs.len()).filter(|&q| q != j && self.jobs[q].net == net && self.jobs[q].done && !self.jobs[q].objs.is_empty()) {
            let job = &self.jobs[q];
            for &p in &self.sc.nets[net as usize].pads {
                let (pad, ls) = (&self.sc.pads[p], self.pad_layers(p));
                if !kin.pads.contains(&p) && job.tracks.iter().any(|t| ls.contains(&(t.layer as usize)) && t.pts.windows(2).any(|s| pad.shape.dist_seg(s[0], s[1]) <= t.width / 2.0 - 1e-6)) {
                    kin.pads.push(p);
                }
            }
            if !job.paths.is_empty() {
                for (path, _, _) in &job.paths {
                    for &node in path {
                        if self.routable.contains(&(node.0 as usize)) && seen.insert(node) {
                            kin.nodes.push((node, q));
                            if let Some(m) = job.moved.iter().rev().find(|m| m.0 == node) {
                                kin.feet.insert(node, m.1);
                            }
                        }
                    }
                }
                continue;
            }
            for tr in &job.tracks {
                if !self.routable.contains(&(tr.layer as usize)) {
                    continue;
                }
                for s in tr.pts.windows(2) {
                    let (a, b) = (s[0], s[1]);
                    let len = hypot(b.0 - a.0, b.1 - a.1);
                    let steps = (len / (pitch / 4.0)).ceil() as usize;
                    for k in 0..=steps {
                        let u = if steps == 0 { 0.0 } else { k as f64 / steps as f64 };
                        let (x, y) = self.f.node_near(a.0 + (b.0 - a.0) * u, a.1 + (b.1 - a.1) * u);
                        let node = (tr.layer, y as u16, x as u16);
                        if seen.contains(&node) {
                            continue;
                        }
                        let (wx, wy) = (self.f.wx(x), self.f.wy(y));
                        let foot = if len < 1e-9 {
                            a
                        } else {
                            let v = (((wx - a.0) * (b.0 - a.0) + (wy - a.1) * (b.1 - a.1)) / (len * len)).clamp(0.0, 1.0);
                            (a.0 + (b.0 - a.0) * v, a.1 + (b.1 - a.1) * v)
                        };
                        if hypot(wx - foot.0, wy - foot.1) > pitch / 2.0 || self.sroom(self.f.idx(tr.layer as usize, y, x), net) < t {
                            continue;
                        }
                        seen.insert(node);
                        kin.nodes.push((node, q));
                        kin.feet.insert(node, foot);
                    }
                }
            }
            for &(x, y) in &job.vias {
                for &l in &self.routable {
                    let node = (l as u8, y, x);
                    if seen.insert(node) {
                        kin.nodes.push((node, q));
                    }
                }
            }
        }
        kin
    }
}

/// The copper of a net's other jobs, for a job of it to end on (`Router::kin`).
pub(crate) struct Kin {
    pub nodes: Vec<(Node, usize)>,
    pub feet: HashMap<Node, (f64, f64)>,
    pub pads: Vec<usize>,
}

#[cfg(test)]
mod tests {
    use crate::route::{route, Cfg};
    use crate::scene::Scene;

    fn pad(r: &str, x: f64, y: f64) -> String {
        let h = 0.3;
        format!(
            r#"{{"ref": "{r}", "num": "1", "net": "N", "at": [{x}, {y}], "fp": [{x}, {y}], "size": [0.6, 0.6], "tht": false, "shape": {{"poly": [[{}, {}], [{}, {}], [{}, {}], [{}, {}]], "r": 0}}}}"#,
            x - h, y - h, x + h, y - h, x + h, y + h, x - h, y + h
        )
    }

    /// What a laying of a net said of a near pair does not outlive a laying that passes the pair by.
    /// U, D and T in a column, C beside it; U stands by T, C by T, D by C. U's track to T runs through
    /// D's pad and C's goes to T, so D is joined to C on the layer when its turn comes, and no way is
    /// looked for for it. A reason and a note for it from a laying before (planted here: a board on
    /// which one laying finds a reason and the next passes the pair by is not built) are gone once the
    /// net is laid again.
    #[test]
    fn a_pair_passed_by_keeps_nothing_said_of_it_by_the_laying_before() {
        let pads = [pad("U", 5.0, 2.0), pad("D", 5.0, 4.0), pad("T", 5.0, 7.0), pad("C", 6.3, 5.6)];
        let text = format!(
            r#"{{"version": 2, "units": "mm", "stack": {{"copper": ["F.Cu", "B.Cu"]}},
 "outline": [{{"line": [0, 0, 12, 0]}}, {{"line": [12, 0, 12, 10]}}, {{"line": [12, 10, 0, 10]}}, {{"line": [0, 10, 0, 0]}}],
 "rules": {{"track": 0.2, "clearance": 0.2, "via": 0.6, "drill": 0.3, "edge": 0.3, "hole_clearance": 0.25}},
 "nets": [{{"name": "N"}}],
 "pads": [{}],
 "keepouts": [{{"layers": ["B.Cu"], "poly": [[0, 0], [12, 0], [12, 10], [0, 10]], "forbid": ["tracks", "vias"]}}],
 "copper": {{"tracks": [], "vias": [], "zones": []}}}}"#,
            pads.join(", ")
        );
        let near: Vec<(String, String)> = [("U.1", "T.1"), ("C.1", "T.1"), ("D.1", "C.1")].iter().map(|(a, b)| (a.to_string(), b.to_string())).collect();
        let mut r = route(Scene::from_json(&crate::json::parse(&text).unwrap()).unwrap(), &Cfg { near, radius_mm: 0.0, ..Cfg::default() }).unwrap().router;
        let at = |name: &str| r.sc.pads.iter().position(|p| p.ref_ == name).unwrap();
        let (d, c) = (at("D"), at("C"));
        assert!(r.near_not.is_empty() && r.room.is_empty());
        r.near_not.push((d, c, "the way on F.Cu is held by X".to_string()));
        r.room.push((d, c));
        let j = r.jobs.iter().position(|j| j.kind.name == super::NET.name).unwrap();
        assert_eq!(r.lift(j), vec![j]);
        r.route_job(j);
        assert!(r.jobs[j].done && r.jobs[j].open.is_empty());
        assert!(r.near_not.is_empty(), "{:?}", r.near_not);
        assert!(r.room.is_empty(), "{:?}", r.room);
    }

    /// One net N on 12 by 10 mm, the bottom kept out (the board of the test above).
    fn one_net(pads: &[String]) -> Scene {
        let text = format!(
            r#"{{"version": 2, "units": "mm", "stack": {{"copper": ["F.Cu", "B.Cu"]}},
 "outline": [{{"line": [0, 0, 12, 0]}}, {{"line": [12, 0, 12, 10]}}, {{"line": [12, 10, 0, 10]}}, {{"line": [0, 10, 0, 0]}}],
 "rules": {{"track": 0.2, "clearance": 0.2, "via": 0.6, "drill": 0.3, "edge": 0.3, "hole_clearance": 0.25}},
 "nets": [{{"name": "N"}}],
 "pads": [{}],
 "keepouts": [{{"layers": ["B.Cu"], "poly": [[0, 0], [12, 0], [12, 10], [0, 10]], "forbid": ["tracks", "vias"]}}],
 "copper": {{"tracks": [], "vias": [], "zones": []}}}}"#,
            pads.join(", ")
        );
        Scene::from_json(&crate::json::parse(&text).unwrap()).unwrap()
    }

    /// The board routed whole with these pairs, then the net's job lifted and its pairs laid as they are
    /// before any net is joined (`near_first`): the router and the job.
    fn pairs_first(sc: Scene, near: &[(&str, &str)]) -> (crate::route::Router, usize) {
        let near: Vec<(String, String)> = near.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect();
        let mut r = route(sc, &Cfg { near, radius_mm: 0.0, ..Cfg::default() }).unwrap().router;
        let j = r.jobs.iter().position(|j| j.kind.name == super::NET.name).unwrap();
        assert!(r.jobs[j].done && r.jobs[j].open.is_empty());
        r.lift(j);
        r.near_first(j);
        (r, j)
    }

    /// What a pad's pair was laid as before any net was joined (`Router::near_early`): the pads each of
    /// its tracks leaves and comes to, and whether the last ends on the pad of the mate the way aimed at.
    fn laid_as(r: &crate::route::Router, b: &str) -> (Vec<(String, String)>, bool) {
        let name = |p: usize| r.sc.pads[p].ref_.clone();
        let k = r.old.near.iter().position(|x| name(x.0) == b).unwrap();
        let e = r.near_early.get(&k).unwrap_or_else(|| panic!("{b}'s pair is laid no track"));
        (e.3.iter().map(|p| (name(p.0), name(p.1))).collect(), e.4)
    }

    fn pair(a: &str, b: &str) -> (String, String) {
        (a.to_string(), b.to_string())
    }

    /// A way cut at a pad that is joined to its mate is the pair's own track, and it ends on no pad of
    /// the mate. D, Q and T in a column; Q stands by T and D stands by T (tests/tree.rs has the copper).
    /// Laid before any net is joined, Q's pair is one track to T's pad. D's is one track too, from D
    /// into Q's pad, and it is not said to end on T's pad: said so, T's stub would be drawn from a node
    /// in Q's pad. The net's own turn takes both as they are and has nothing left to join; and lifted
    /// and laid again in its own turn, where nothing is stored, it lays the same copper.
    #[test]
    fn a_way_cut_at_a_joined_pad_is_the_pairs_own_track_and_ends_on_no_pad_of_the_mate() {
        let (mut r, j) = pairs_first(one_net(&[pad("D", 5.0, 2.0), pad("Q", 5.0, 4.5), pad("T", 5.0, 7.0)]), &[("Q.1", "T.1"), ("D.1", "T.1")]);
        assert_eq!(laid_as(&r, "Q"), (vec![pair("Q", "T")], true));
        assert_eq!(laid_as(&r, "D"), (vec![pair("D", "Q")], false));
        // (its last node is in Q's pad)
        let at = |name: &str| r.sc.pads.iter().position(|p| p.ref_ == name).unwrap();
        let k = r.old.near.iter().position(|x| x.0 == at("D")).unwrap();
        let last = *r.near_early[&k].3[0].2.last().unwrap();
        assert!(r.sc.pads[at("Q")].shape.dist(r.f.wx(last.2 as usize), r.f.wy(last.1 as usize)) <= 0.0);
        r.route_job(j);
        assert!(r.jobs[j].done && r.jobs[j].open.is_empty());
        // (nothing is said against either pair, and the copper is the column once)
        assert!(r.near_not.is_empty(), "{:?}", r.near_not);
        assert!(mm(&r, "N") < 5.2, "{}", mm(&r, "N"));
        // (lifted, as a round lifts it, and laid again: nothing is stored now, the ways are found afresh in the
        // job's own turn, and the copper is the same)
        r.lift(j);
        assert!(r.near_early.is_empty());
        r.route_job(j);
        assert!(r.jobs[j].done && r.jobs[j].open.is_empty());
        assert!(r.near_not.is_empty(), "{:?}", r.near_not);
        assert!(mm(&r, "N") < 5.2, "{}", mm(&r, "N"));
    }

    /// The same where the pad is joined to the mate through another. D, P, Q and T in a column, and P,
    /// Q and D each stand by T. P's way to T runs through Q's pad and is the two tracks that end in it,
    /// whole: Q's pad is joined to nothing before it. Q is laid none. D's own is one track into P's pad.
    #[test]
    fn a_way_cut_at_a_pad_joined_to_its_mate_through_another_is_one_track_into_that_pad() {
        let (r, _) = pairs_first(one_net(&[pad("D", 5.0, 1.5), pad("P", 5.0, 3.5), pad("Q", 5.0, 5.5), pad("T", 5.0, 8.0)]), &[("P.1", "T.1"), ("Q.1", "T.1"), ("D.1", "T.1")]);
        assert_eq!(laid_as(&r, "P"), (vec![pair("P", "Q"), pair("Q", "T")], true));
        assert_eq!(laid_as(&r, "D"), (vec![pair("D", "P")], false));
        assert_eq!(r.near_early.len(), 2);
    }

    /// The way is cut after the piece that comes to the joined pad, whatever came before it. D, X, Q
    /// and T in a column; Q stands by T and D stands by T, and X is a pad of the net like any. D's way
    /// runs through X's pad, which nothing joins to T yet, and on into Q's: the two tracks that end in
    /// X's pad and in Q's, and nothing past Q's.
    #[test]
    fn a_way_keeps_its_pieces_up_to_the_joined_pad() {
        let (r, _) = pairs_first(one_net(&[pad("D", 5.0, 1.5), pad("X", 5.0, 3.5), pad("Q", 5.0, 5.5), pad("T", 5.0, 8.0)]), &[("Q.1", "T.1"), ("D.1", "T.1")]);
        assert_eq!(laid_as(&r, "Q"), (vec![pair("Q", "T")], true));
        assert_eq!(laid_as(&r, "D"), (vec![pair("D", "X"), pair("X", "Q")], false));
    }

    /// A way that comes to a second mate ends in it. T's own copper on the layer joins M to it, so M is
    /// a mate of D's pair as T is (`Old::near`). T is the nearer of the two to D, and a bar no track
    /// may cross stands between them, with one gap that M's pad fills. D's way to T runs through M's
    /// pad and ends there: from M on the board's own copper is the way to T, and a track of the pair's
    /// beside it would be a second.
    #[test]
    fn a_way_that_comes_to_a_pad_the_boards_own_copper_joins_to_its_mate_ends_in_that_pad() {
        let mut sc = one_net(&[pad("D", 2.0, 5.0), pad("T", 4.0, 5.0), pad("M", 3.0, 8.3)]);
        for (y0, y1) in [(0.0, 8.1), (8.5, 10.0)] {
            let forbid = crate::scene::Forbid { tracks: true, vias: true, zones: false, pads: false, footprints: false };
            sc.keepouts.push(crate::scene::Keepout { layers: vec![0], poly: vec![(2.8, y0), (3.2, y0), (3.2, y1), (2.8, y1)], forbid, name: String::new(), net: 0, class: None, lets: Vec::new() });
        }
        // (M to T round by the right, away from the straight way from M up to T)
        for (a, b) in [((3.2, 8.5), (5.5, 8.5)), ((5.5, 8.5), (5.5, 5.0)), ((5.5, 5.0), (4.0, 5.0))] {
            sc.copper.tracks.push(crate::scene::OldTrack { net: 1, layer: 0, width: 0.2, path: vec![crate::scene::PathPiece::Line([a.0, a.1, b.0, b.1])], locked: false, drawn: false });
        }
        let (mut r, j) = pairs_first(sc, &[("D.1", "T.1")]);
        let at = |name: &str| r.sc.pads.iter().position(|p| p.ref_ == name).unwrap();
        assert_eq!(r.old.near, vec![(at("D"), vec![at("T"), at("M")])]);
        assert_eq!(laid_as(&r, "D"), (vec![pair("D", "M")], false));
        r.route_job(j);
        assert!(r.jobs[j].done && r.jobs[j].open.is_empty());
        // (the pair's one track and nothing past M: about 4 mm, where D to M and M to T are 8)
        assert!(mm(&r, "N") < 5.0, "{}", mm(&r, "N"));
    }


    /// One layer, 24 by 10 mm. W, 0.4 wide, from (2, 5) to (22, 5); S, two pads above and below W's
    /// straight way at x = 12, 2 mm apart. W is the wider and is laid first, between S's pads; with
    /// `stands` its straight track stands on the board before the route, as a move's board has it.
    fn lane(stands: bool) -> Scene {
        let pad = |r: &str, net: &str, x: f64, y: f64| {
            let h = 0.3;
            format!(
                r#"{{"ref": "{r}", "num": "1", "net": "{net}", "at": [{x}, {y}], "fp": [{x}, {y}], "size": [0.6, 0.6], "tht": false, "shape": {{"poly": [[{}, {}], [{}, {}], [{}, {}], [{}, {}]], "r": 0}}}}"#,
                x - h, y - h, x + h, y - h, x + h, y + h, x - h, y + h
            )
        };
        let pads = [pad("W1", "W", 2.0, 5.0), pad("W2", "W", 22.0, 5.0), pad("S1", "S", 12.0, 4.0), pad("S2", "S", 12.0, 6.0)];
        let text = format!(
            r#"{{"version": 2, "units": "mm", "stack": {{"copper": ["F.Cu", "B.Cu"]}},
 "outline": [{{"line": [0, 0, 24, 0]}}, {{"line": [24, 0, 24, 10]}}, {{"line": [24, 10, 0, 10]}}, {{"line": [0, 10, 0, 0]}}],
 "rules": {{"track": 0.2, "clearance": 0.2, "via": 0.6, "drill": 0.3, "edge": 0.3, "hole_clearance": 0.25}},
 "nets": [{{"name": "W", "width": 0.4}}, {{"name": "S"}}],
 "pads": [{}],
 "keepouts": [{{"layers": ["B.Cu"], "poly": [[0, 0], [24, 0], [24, 10], [0, 10]], "forbid": ["tracks", "vias"]}}],
 "copper": {{"tracks": [], "vias": [], "zones": []}}}}"#,
            pads.join(", ")
        );
        let mut sc = Scene::from_json(&crate::json::parse(&text).unwrap()).unwrap();
        if stands {
            let w = sc.nets.iter().position(|n| n.name == "W").unwrap() as u16;
            let track = crate::scene::OldTrack { net: w, layer: 0, width: 0.4, path: vec![crate::scene::PathPiece::Line([2.0, 5.0, 22.0, 5.0])], locked: false, drawn: false };
            sc.warm.push((w, None, vec![track], vec![]));
        }
        sc
    }

    /// The route's own choices for `lane`: S's two pads a stated near pair or not, and what a way
    /// through another net's copper costs.
    fn cfg(near: bool, rip_mm: f64) -> Cfg {
        let near = if near { vec![("S1.1".to_string(), "S2.1".to_string())] } else { Vec::new() };
        Cfg { near, rip_mm, radius_mm: 0.0, ..Cfg::default() }
    }

    fn across(near: bool, rip_mm: f64, stands: bool) -> crate::route::Router {
        route(lane(stands), &cfg(near, rip_mm)).unwrap().router
    }

    fn job_of(r: &crate::route::Router, name: &str) -> usize {
        (0..r.jobs.len()).find(|&j| r.sc.nets[r.jobs[j].net as usize].name == name).unwrap()
    }

    fn mm(r: &crate::route::Router, name: &str) -> f64 {
        r.jobs.iter().filter(|j| r.sc.nets[j.net as usize].name == name).flat_map(|j| j.tracks.iter()).map(|t| t.length()).sum()
    }

    /// One layer, 24 by 12 mm. A bar no track may cross stands at x = 12 from the top edge down to
    /// y = 10.3, so the one way from S1 on its left to S2 on its right is under its foot. W's copper,
    /// one track 5 mm wide, stands on the left between S1 and the bar: S's way bends round its end.
    fn room() -> Scene {
        let pad = |r: &str, net: &str, x: f64, y: f64| {
            let h = 0.3;
            format!(
                r#"{{"ref": "{r}", "num": "1", "net": "{net}", "at": [{x}, {y}], "fp": [{x}, {y}], "size": [0.6, 0.6], "tht": false, "shape": {{"poly": [[{}, {}], [{}, {}], [{}, {}], [{}, {}]], "r": 0}}}}"#,
                x - h, y - h, x + h, y - h, x + h, y + h, x - h, y + h
            )
        };
        let pads = [pad("W1", "W", 8.25, 3.1), pad("W2", "W", 8.25, 6.9), pad("S1", "S", 4.5, 7.5), pad("S2", "S", 20.0, 4.0)];
        let text = format!(
            r#"{{"version": 2, "units": "mm", "stack": {{"copper": ["F.Cu", "B.Cu"]}},
 "outline": [{{"line": [0, 0, 24, 0]}}, {{"line": [24, 0, 24, 12]}}, {{"line": [24, 12, 0, 12]}}, {{"line": [0, 12, 0, 0]}}],
 "rules": {{"track": 0.2, "clearance": 0.2, "via": 0.6, "drill": 0.3, "edge": 0.3, "hole_clearance": 0.25}},
 "nets": [{{"name": "W", "width": 0.4}}, {{"name": "S"}}],
 "pads": [{}],
 "keepouts": [{{"layers": ["B.Cu"], "poly": [[0, 0], [24, 0], [24, 12], [0, 12]], "forbid": ["tracks", "vias"]}},
              {{"layers": ["F.Cu"], "poly": [[11.8, 0], [12.2, 0], [12.2, 10.3], [11.8, 10.3]], "forbid": ["tracks", "vias"]}}],
 "copper": {{"tracks": [], "vias": [], "zones": []}}}}"#,
            pads.join(", ")
        );
        let mut sc = Scene::from_json(&crate::json::parse(&text).unwrap()).unwrap();
        let w = sc.nets.iter().position(|n| n.name == "W").unwrap() as u16;
        let track = crate::scene::OldTrack { net: w, layer: 0, width: 5.0, path: vec![crate::scene::PathPiece::Line([8.25, 3.1, 8.25, 6.9])], locked: false, drawn: false };
        sc.warm.push((w, None, vec![track], vec![]));
        sc
    }

    /// The ask for S's link in `room`, from S1 to S2, as a net's link is asked.
    fn link(r: &mut crate::route::Router, priced: bool, hard: u64, rip_mm: f64) -> super::Ask {
        let pad = |r: &crate::route::Router, name: &str| r.sc.pads.iter().position(|p| p.ref_ == name).unwrap();
        let (from, to) = (pad(r, "S1"), pad(r, "S2"));
        let mut sources = Vec::new();
        r.pad_sources(from, &mut sources);
        let a = r.acc[to][0].clone();
        for l in r.pad_layers(to) {
            r.search.mark_target(&r.f, l, a.y as usize, a.x as usize);
        }
        super::Ask { net: r.sc.pads[from].net, sources, tbox: (a.x as i32, a.y as i32, a.x as i32, a.y as i32), tlayers: 1, plane_goal: None, own_vias: vec![], own_pads: vec![], via_mm: r.cfg.via_mm, rip_mm, hard, cap: 1_000_000, priced, shut: false, down: false, full: false, what: String::new() }
    }

    /// A short link keeps its straight way though another net's track was laid on it first. The way
    /// clear of W is a ring round W's end, 24 mm for 2; the way through W's track costs less with its
    /// price in, so S is laid straight, W is laid again in the round, and W's cheaper way is a jog round
    /// S's pad: the net for which the other way costs less is the one that moves over.
    #[test]
    fn a_short_link_keeps_its_straight_way_and_the_net_laid_on_it_moves_over() {
        let r = across(false, Cfg::default().rip_mm, false);
        assert!(r.open_nets().is_empty());
        let (s, w) = (mm(&r, "S"), mm(&r, "W"));
        assert!(s < 2.5, "S is {} mm", s);
        assert!(w > 20.0 && w < 23.0, "W is {} mm", w);
    }

    /// The price decides, not which net is asked first: where going through costs more than the ring,
    /// the way clear of other copper is the way, as it was found, and W stays where it was laid. At 100
    /// mm of track for each 0.5 mm of W's no step into W's copper can lead to a cheaper way, and the
    /// search does not look past its first end. At 12 one can (the first node of W's costs little), the
    /// search looks, and the whole way through costs a little more than the ring (the two are even
    /// between 10.5 and 11): a way that costs more is not taken for having been looked at.
    #[test]
    fn a_link_goes_round_where_the_way_through_costs_more() {
        for rip_mm in [100.0, 12.0] {
            let r = across(false, rip_mm, false);
            assert!(r.open_nets().is_empty());
            let (s, w) = (mm(&r, "S"), mm(&r, "W"));
            assert!(s > 20.0, "at {} S is {} mm", rip_mm, s);
            assert!(w < 20.5, "at {} W is {} mm", rip_mm, w);
        }
    }

    /// `lane` routed with one net named as a net that gives way (`Cfg::slow`), and what a way through
    /// another net's copper costs.
    fn gives(slow: &str, rip_mm: f64) -> crate::route::Router {
        route(lane(false), &Cfg { slow: vec![slow.to_string()], ..cfg(false, rip_mm) }).unwrap().router
    }

    /// The copper of every net as the plan states it.
    fn copper(r: &crate::route::Router) -> String {
        format!("{:?}", crate::json::parse(&crate::report::plan::plan_json(r, "", 0.0, 0.0)).unwrap().get("nets"))
    }

    /// A net that gives way goes round where another would go through. At the route's own price S's
    /// straight way through W's track costs less than the ring, and S is laid straight
    /// (`a_short_link_keeps_its_straight_way_and_the_net_laid_on_it_moves_over`). Named as a net that
    /// gives way, S pays four times the price for W's copper: the ring costs less, S takes it, and W
    /// stays as it was laid.
    #[test]
    fn a_net_that_gives_way_takes_the_ring_where_another_keeps_its_straight_way() {
        let r = gives("S", Cfg::default().rip_mm);
        assert!(r.open_nets().is_empty());
        let (s, w) = (mm(&r, "S"), mm(&r, "W"));
        assert!(s > 20.0, "S is {} mm", s);
        assert!(w < 20.5, "W is {} mm", w);
    }

    /// A net named to give way that the settings say gives way no longer (`Cfg::stand`) is a net like
    /// the others: the board is the one routed with no net named, and the run says nothing of nets
    /// that give way. By its whole name: a star there names no net.
    #[test]
    fn a_net_that_gives_way_no_longer_is_routed_as_one_not_named() {
        let w = "W".to_string();
        let stands = route(lane(false), &Cfg { slow: vec![w.clone()], stand: vec![w.clone()], ..cfg(false, 12.0) }).unwrap().router;
        let plain = route(lane(false), &cfg(false, 12.0)).unwrap().router;
        assert_eq!(copper(&stands), copper(&plain));
        assert!(stands.slow.iter().all(|s| !s) && stands.notes.iter().all(|n| n.kind != "gives way"));
        let named = gives("W", 12.0);
        assert_ne!(copper(&named), copper(&plain));
        let star = route(lane(false), &Cfg { slow: vec![w], stand: vec!["*".to_string()], ..cfg(false, 12.0) }).unwrap().router;
        assert_eq!(copper(&star), copper(&named));
    }

    /// The nets the next routing of a board lets stand (`drive::owed`): of the nets left open for want
    /// of room, the ones that give way, and with a pair's net its mate; and what the board says to the
    /// loop over the further routings (`drive::seen`). The open pads are planted here: no board this
    /// small leaves a net that gives way open, since the last laying of the rounds takes what stands
    /// in its way.
    #[test]
    fn a_net_that_gives_way_and_is_left_open_is_owed_its_way() {
        use crate::route::drive::{owed, seen};
        let pad = |r: &crate::route::Router, name: &str| r.sc.pads.iter().position(|p| p.ref_ == name).unwrap();
        let mut r = gives("W", 12.0);
        assert_eq!(seen(&r), (0, false));
        assert!(owed(&r).is_empty());
        let (js, jw) = (job_of(&r, "S"), job_of(&r, "W"));
        // S, which does not give way, with a pad open: another routing could join it, and no net is
        // owed its way
        let p = pad(&r, "S2");
        r.jobs[js].open.push(p);
        assert_eq!(seen(&r), (1, true));
        assert!(owed(&r).is_empty());
        // (nor could a board whose routing was ended gain by another: `Router::halt`)
        r.halt = true;
        assert_eq!(seen(&r), (1, false));
        r.halt = false;
        // (a pad the board itself walls in is open whatever the routing)
        r.jobs[js].walled.push(p);
        assert_eq!(seen(&r), (1, false));
        r.jobs[js].walled.clear();
        // W with a pad open is owed its way, and not where the board itself walls the pad in
        let p = pad(&r, "W2");
        r.jobs[jw].open.push(p);
        assert_eq!(seen(&r), (2, true));
        assert_eq!(owed(&r), ["W"]);
        r.jobs[jw].walled.push(p);
        assert!(owed(&r).is_empty());
        // where every net gives way none stands behind another: no net is owed its way
        let mut r = route(lane(false), &Cfg { slow: vec!["*".to_string()], ..cfg(false, 12.0) }).unwrap().router;
        let jw = job_of(&r, "W");
        let p = pad(&r, "W2");
        r.jobs[jw].open.push(p);
        assert_eq!(seen(&r), (1, true));
        assert!(owed(&r).is_empty());
        // a pair gives way as one. Laid as two nets, one of them open brings its mate. (The scene of a
        // pair, and with it a third net, X, that does not give way.)
        let text = std::fs::read_to_string(format!("{}/tests/scenes/pair.json", env!("CARGO_MANIFEST_DIR"))).unwrap();
        let x = |n: u32, at: f64| {
            format!(
                r#"{{"ref": "X{n}", "num": "1", "net": "X", "at": [{at}, 10.5], "fp": [{at}, 10.5], "size": [0.6, 0.6], "tht": false, "shape": {{"poly": [[{}, 10.2], [{}, 10.2], [{}, 10.8], [{}, 10.8]], "r": 0}}}}"#,
                at - 0.3,
                at + 0.3,
                at + 0.3,
                at - 0.3
            )
        };
        let text = text.replacen("\"nets\": [", "\"nets\": [{\"name\": \"X\"}, ", 1).replacen("\"pads\": [", &format!("\"pads\": [{}, {}, ", x(1, 10.0), x(2, 14.0)), 1);
        assert!(text.contains("{\"name\": \"X\"}") && text.contains("\"ref\": \"X2\""));
        let scene = || Scene::from_json(&crate::json::parse(&text).unwrap()).unwrap();
        let both = vec!["DP".to_string(), "DM".to_string()];
        let mut r = route(scene(), &Cfg { slow: both.clone(), skip: vec!["pairs".into()], ..Cfg::default() }).unwrap().router;
        assert!(owed(&r).is_empty());
        let j = job_of(&r, "DM");
        let p = r.sc.nets[r.jobs[j].net as usize].pads[0];
        r.jobs[j].open.push(p);
        assert_eq!(owed(&r), ["DM", "DP"]);
        // and laid as a pair the same: the pair is routed by the jobs of its two nets
        let mut r = route(scene(), &Cfg { slow: both, ..Cfg::default() }).unwrap().router;
        assert_eq!(r.duos.len(), 1);
        let j = job_of(&r, "DP");
        let p = r.sc.nets[r.jobs[j].net as usize].pads[0];
        r.jobs[j].open.push(p);
        assert_eq!(owed(&r), ["DP", "DM"]);
    }

    /// A net that gives way is laid after the others, and round them. At 12 mm of track for each
    /// 0.5 mm S takes the ring round W where neither is named
    /// (`a_link_goes_round_where_the_way_through_costs_more`): W is the wider and is laid first. With W
    /// named its job stands after S's: S is laid first, straight, and W after it, round S's pad.
    #[test]
    fn a_net_that_gives_way_is_laid_after_the_others_and_round_them() {
        let r = gives("W", 12.0);
        assert!(r.open_nets().is_empty());
        assert!(job_of(&r, "W") > job_of(&r, "S"));
        let said: Vec<&str> = r.notes.iter().filter(|n| n.kind == "gives way").map(|n| n.detail.as_str()).collect();
        assert_eq!(said, ["named to give way, of the nets asked for: W; 1 in all. --yield is 4"]);
        let (s, w) = (mm(&r, "S"), mm(&r, "W"));
        assert!(s < 2.5, "S is {} mm", s);
        assert!(w > 20.0 && w < 23.0, "W is {} mm", w);
        // (with neither named the wider is first, and the run says nothing of nets that give way)
        let r = across(false, 12.0, false);
        assert!(job_of(&r, "W") < job_of(&r, "S"));
        assert!(r.notes.iter().all(|n| n.kind != "gives way"));
    }

    /// A way through the copper of a net that gives way costs a net that does not a quarter of the
    /// price. The two jobs lifted and laid again by hand, W first, as the first laying lays a job: W's
    /// track stands on S's straight way when S's turn comes. At 12 mm the ring costs less than the way
    /// through a net that does not give way, and with no net named S takes it; through W, named, the
    /// way costs a quarter, and S is laid straight, in W's copper, for the rounds to settle.
    #[test]
    fn a_way_through_a_net_that_gives_way_costs_the_other_a_quarter() {
        for named in [true, false] {
            let mut r = if named { gives("W", 12.0) } else { across(false, 12.0, false) };
            assert!(r.whole);
            r.strict = false;
            r.pressure = 1.0;
            // (what the route above wore at a place where two nets clashed makes that place dearer
            // than the day's price: put back to none, so that the price asked here is the one tested)
            r.wear.iter_mut().for_each(|w| *w = 0);
            let (js, jw) = (job_of(&r, "S"), job_of(&r, "W"));
            r.lift(js);
            r.lift(jw);
            r.route_job(jw);
            let w = mm(&r, "W");
            assert!(w > 19.0 && w < 20.5, "W is {} mm", w);
            r.route_job(js);
            assert!(r.jobs[js].done && r.jobs[js].open.is_empty());
            let s = mm(&r, "S");
            if named {
                assert!(s < 2.5 && r.clashing(js), "W named: S is {} mm", s);
            } else {
                assert!(s > 20.0 && !r.clashing(js), "no net named: S is {} mm", s);
            }
        }
    }

    /// Two layers, 20 by 10 mm, closed to vias but in two places 0.7 mm square: A about (10, 5) and B
    /// about (13, 5). S runs from S1 on the front at (10, 2) to S2 on the back at (10, 8): 6 mm by A,
    /// 2.5 mm more by B. W's straight track on the front, from (4, 5.5) to (11.5, 5.5), passes 0.1 mm
    /// from the copper of a via at A and stands clear of one at B.
    fn two_sites() -> Scene {
        let pad = |r: &str, net: &str, side: &str, x: f64, y: f64| {
            let h = 0.3;
            format!(
                r#"{{"ref": "{r}", "num": "1", "net": "{net}", "side": "{side}", "at": [{x}, {y}], "fp": [{x}, {y}], "size": [0.6, 0.6], "tht": false, "shape": {{"poly": [[{}, {}], [{}, {}], [{}, {}], [{}, {}]], "r": 0}}}}"#,
                x - h, y - h, x + h, y - h, x + h, y + h, x - h, y + h
            )
        };
        let pads = [pad("W1", "W", "F", 4.0, 5.5), pad("W2", "W", "F", 11.5, 5.5), pad("S1", "S", "F", 10.0, 2.0), pad("S2", "S", "B", 10.0, 8.0)];
        let shut = |x0: f64, y0: f64, x1: f64, y1: f64| format!(r#"{{"layers": ["F.Cu", "B.Cu"], "poly": [[{x0}, {y0}], [{x1}, {y0}], [{x1}, {y1}], [{x0}, {y1}]], "forbid": ["vias"]}}"#);
        let shuts = [shut(0.0, 0.0, 9.65, 10.0), shut(9.65, 0.0, 10.35, 4.65), shut(9.65, 5.35, 10.35, 10.0), shut(10.35, 0.0, 12.65, 10.0), shut(12.65, 0.0, 13.35, 4.65), shut(12.65, 5.35, 13.35, 10.0), shut(13.35, 0.0, 20.0, 10.0)];
        let text = format!(
            r#"{{"version": 2, "units": "mm", "stack": {{"copper": ["F.Cu", "B.Cu"]}},
 "outline": [{{"line": [0, 0, 20, 0]}}, {{"line": [20, 0, 20, 10]}}, {{"line": [20, 10, 0, 10]}}, {{"line": [0, 10, 0, 0]}}],
 "rules": {{"track": 0.2, "clearance": 0.2, "via": 0.6, "drill": 0.3, "edge": 0.3, "hole_clearance": 0.25}},
 "nets": [{{"name": "W"}}, {{"name": "S"}}],
 "pads": [{}],
 "keepouts": [{}],
 "copper": {{"tracks": [], "vias": [], "zones": []}}}}"#,
            pads.join(", "),
            shuts.join(", ")
        );
        Scene::from_json(&crate::json::parse(&text).unwrap()).unwrap()
    }

    /// A via in the copper of a net that gives way costs a net that does not a quarter of the price,
    /// as a track through it does. The two jobs lifted and laid again by hand, W first, straight: a
    /// via of S at A stands in its copper. With no net named S goes by B, 2.5 mm more and clear of W;
    /// with W named S's via stands at A, in W's copper, for the rounds to settle.
    #[test]
    fn a_via_in_the_copper_of_a_net_that_gives_way_costs_the_other_a_quarter() {
        for named in [true, false] {
            let cfg = Cfg { slow: if named { vec!["W".to_string()] } else { Vec::new() }, radius_mm: 0.0, ..Cfg::default() };
            let mut r = route(two_sites(), &cfg).unwrap().router;
            assert!(r.open_nets().is_empty());
            r.strict = false;
            r.pressure = 1.0;
            // (what the route above wore at a place where two nets clashed makes that place dearer
            // than the day's price: put back to none, so that the price asked here is the one tested)
            r.wear.iter_mut().for_each(|w| *w = 0);
            let (js, jw) = (job_of(&r, "S"), job_of(&r, "W"));
            r.lift(js);
            r.lift(jw);
            r.route_job(jw);
            assert!((mm(&r, "W") - 7.5).abs() < 0.4, "W is {} mm", mm(&r, "W"));
            r.route_job(js);
            assert!(r.jobs[js].done && r.jobs[js].open.is_empty());
            let at: Vec<(f64, f64)> = r.jobs[js].vias.iter().map(|&(x, y)| (r.f.wx(x as usize), r.f.wy(y as usize))).collect();
            assert_eq!(at.len(), 1, "W named {}: S's vias {:?}", named, at);
            let by_a = (at[0].0 - 10.0).abs() < 0.06;
            assert_eq!((by_a, r.clashing(js)), (named, named), "W named {}: S's via stands at {:?}", named, at);
        }
    }

    /// Where every net gives way none does: the price between two nets that give way is the price
    /// between two that do not, and their order among themselves is the same. And where no net is
    /// named the factor is nothing.
    #[test]
    fn where_every_net_gives_way_the_route_is_as_with_none_named() {
        for rip_mm in [Cfg::default().rip_mm, 12.0] {
            let plain = copper(&across(false, rip_mm, false));
            let all = route(lane(false), &Cfg { slow: vec!["*".to_string()], ..cfg(false, rip_mm) }).unwrap().router;
            assert_eq!(plain, copper(&all), "every net named, at {}", rip_mm);
            let none = route(lane(false), &Cfg { yield_mul: 16.0, ..cfg(false, rip_mm) }).unwrap().router;
            assert_eq!(plain, copper(&none), "no net named and a factor of 16, at {}", rip_mm);
        }
    }

    /// A name no net of the board has is refused, as `--nets` refuses one.
    #[test]
    fn a_name_no_net_has_is_refused_for_a_net_that_gives_way() {
        let said = route(lane(false), &Cfg { slow: vec!["NOPE".to_string()], ..cfg(false, 8.0) }).err().map(|e| e.to_string()).unwrap_or_default();
        assert_eq!(said, "--slow NOPE: the board has no net of that name");
    }

    /// A factor under 1 would make the nets named the ones given way to, and one past 100 is no price:
    /// refused, with the number said. At 1 the route is taken.
    #[test]
    fn a_factor_outside_one_to_a_hundred_is_refused() {
        for v in [0.5, 0.0, -4.0, 100.5, f64::NAN] {
            let said = route(lane(false), &Cfg { slow: vec!["W".to_string()], yield_mul: v, ..cfg(false, 8.0) }).err().map(|e| e.to_string()).unwrap_or_default();
            assert_eq!(said, format!("--yield is {}: it must be 1 to 100", v));
        }
        for v in [1.0, 100.0] {
            assert!(route(lane(false), &Cfg { slow: vec!["W".to_string()], yield_mul: v, ..cfg(false, 8.0) }).is_ok());
        }
    }

    /// The two prices (`solve::yield_prices`): between two nets of one kind the price; for the net that
    /// gives way the factor times it, for the other the price over the factor; at 1 the three are one.
    /// No price is over 4.0e6: the dearer stops there first, then the price, then the cheaper. And
    /// nothing times anything is nothing (a net laid first in a move pays nothing: `laid_first`).
    #[test]
    fn the_price_is_the_factor_more_for_the_net_that_gives_way_and_as_much_less_for_the_other() {
        use crate::route::solve::yield_prices;
        assert_eq!(yield_prices(1600.0, 4.0, true), (1600, 6400));
        assert_eq!(yield_prices(1600.0, 4.0, false), (1600, 400));
        assert_eq!(yield_prices(1600.0, 100.0, true), (1600, 160_000));
        assert_eq!(yield_prices(1600.0, 100.0, false), (1600, 16));
        assert_eq!(yield_prices(1600.0, 1.0, true), (1600, 1600));
        assert_eq!(yield_prices(1600.0, 1.0, false), (1600, 1600));
        assert_eq!(yield_prices(1.5e6, 4.0, true), (1_500_000, 4_000_000));
        assert_eq!(yield_prices(1.5e6, 4.0, false), (1_500_000, 375_000));
        assert_eq!(yield_prices(5.0e6, 4.0, true), (4_000_000, 4_000_000));
        assert_eq!(yield_prices(5.0e6, 4.0, false), (4_000_000, 1_250_000));
        assert_eq!(yield_prices(2.0e7, 4.0, false), (4_000_000, 4_000_000));
        assert_eq!(yield_prices(0.0, 100.0, true), (0, 0));
        assert_eq!(yield_prices(0.0, 100.0, false), (0, 0));
    }

    /// A via in the copper of a net that does not give way costs one that does four times the price,
    /// as a track through it does. `two_sites` at 3 mm of track for each 0.5 mm, the two jobs lifted
    /// and laid again by hand, W first, straight. With no net named S's via stands at A, in W's
    /// copper: that costs less than the 2.5 mm more by B. With S named it costs four times as much,
    /// and S goes by B, clear of W.
    #[test]
    fn a_via_in_the_copper_of_a_net_that_does_not_give_way_costs_one_that_does_four_times() {
        for named in [true, false] {
            let cfg = Cfg { slow: if named { vec!["S".to_string()] } else { Vec::new() }, rip_mm: 3.0, radius_mm: 0.0, ..Cfg::default() };
            let mut r = route(two_sites(), &cfg).unwrap().router;
            assert!(r.open_nets().is_empty());
            r.strict = false;
            r.pressure = 1.0;
            // (what the route above wore at a place where two nets clashed makes that place dearer
            // than the day's price: put back to none, so that the price asked here is the one tested)
            r.wear.iter_mut().for_each(|w| *w = 0);
            let (js, jw) = (job_of(&r, "S"), job_of(&r, "W"));
            r.lift(js);
            r.lift(jw);
            r.route_job(jw);
            assert!((mm(&r, "W") - 7.5).abs() < 0.4, "W is {} mm", mm(&r, "W"));
            r.route_job(js);
            assert!(r.jobs[js].done && r.jobs[js].open.is_empty());
            let at: Vec<(f64, f64)> = r.jobs[js].vias.iter().map(|&(x, y)| (r.f.wx(x as usize), r.f.wy(y as usize))).collect();
            assert_eq!(at.len(), 1, "S named {}: S's vias {:?}", named, at);
            let by_a = (at[0].0 - 10.0).abs() < 0.06;
            assert_eq!((by_a, r.clashing(js)), (!named, !named), "S named {}: S's via stands at {:?}", named, at);
        }
    }

    /// A pair's centre line (`duo`) is no net of the board's. No name is read against it, it gives way
    /// where the pair's two nets do, and the run's note names the board's nets alone. The scene is
    /// tests/scenes/pair.json: the nets DP and DM, the pair USB.
    #[test]
    fn a_pairs_centre_line_gives_way_where_its_two_nets_do() {
        let text = std::fs::read_to_string(format!("{}/tests/scenes/pair.json", env!("CARGO_MANIFEST_DIR"))).unwrap();
        let scene = || Scene::from_json(&crate::json::parse(&text).unwrap()).unwrap();
        for names in [vec!["DP", "DM"], vec!["*"], vec!["D*"]] {
            let r = route(scene(), &Cfg { slow: names.iter().map(|s| s.to_string()).collect(), ..Cfg::default() }).unwrap().router;
            assert_eq!(r.duos.len(), 1);
            let d = &r.duos[0];
            assert!(r.slow[d.p as usize] && r.slow[d.n as usize] && r.slow[d.centre as usize], "{:?}: {:?}", names, r.slow);
            assert!(!r.slow[0]);
            let said: Vec<&str> = r.notes.iter().filter(|n| n.kind == "gives way").map(|n| n.detail.as_str()).collect();
            assert_eq!(said, ["named to give way, of the nets asked for: DP, DM; 2 in all. --yield is 4"], "{:?}", names);
        }
        // none named: no net gives way, the centre line among them
        let r = route(scene(), &Cfg::default()).unwrap().router;
        assert!(r.slow.is_empty());
        // the centre line's own name is no name of the board's
        let said = route(scene(), &Cfg { slow: vec!["USB (centre line)".to_string()], ..Cfg::default() }).err().map(|e| e.to_string()).unwrap_or_default();
        assert_eq!(said, "--slow USB (centre line): the board has no net of that name");
    }

    /// The two nets of a pair are named together or not at all: one of them alone is refused, and
    /// the refusal names its mate. It is the board's pair that is asked, not the run's: the same
    /// where the run lays no pair as a pair (`--skip pairs`).
    #[test]
    fn one_net_of_a_pair_named_alone_is_refused() {
        let text = std::fs::read_to_string(format!("{}/tests/scenes/pair.json", env!("CARGO_MANIFEST_DIR"))).unwrap();
        for (one, other) in [("DP", "DM"), ("DM", "DP")] {
            for skip in [false, true] {
                let sc = Scene::from_json(&crate::json::parse(&text).unwrap()).unwrap();
                let cfg = Cfg { slow: vec![one.to_string()], skip: if skip { vec!["pairs".into()] } else { Vec::new() }, ..Cfg::default() };
                let said = route(sc, &cfg).err().map(|e| e.to_string()).unwrap_or_default();
                assert_eq!(said, format!("--slow names {}, one net of the pair USB, and not {}: name the two, or neither", one, other), "pairs skipped: {}", skip);
            }
        }
        // (and the two named are taken where no pair is laid as a pair: no centre line to give way)
        let sc = Scene::from_json(&crate::json::parse(&text).unwrap()).unwrap();
        let r = route(sc, &Cfg { slow: vec!["DP".to_string(), "DM".to_string()], skip: vec!["pairs".into()], ..Cfg::default() }).unwrap().router;
        assert!(r.duos.is_empty() && r.slow.iter().filter(|&&s| s).count() == 2, "{:?}", r.slow);
        // (nor does one of the two give way no longer where its mate still does, `Cfg::stand`)
        let sc = Scene::from_json(&crate::json::parse(&text).unwrap()).unwrap();
        let said = route(sc, &Cfg { slow: vec!["DP".to_string(), "DM".to_string()], stand: vec!["DP".to_string()], ..Cfg::default() }).err().map(|e| e.to_string()).unwrap_or_default();
        assert_eq!(said, "DP gives way no longer and DM, the other net of the pair USB, still gives way: the two together, or neither");
    }

    /// Ten nets, each two pads 4 mm apart in a row of its own, one layer.
    fn rows() -> Scene {
        let pad = |r: String, net: String, x: f64, y: f64| {
            let h = 0.3;
            format!(
                r#"{{"ref": "{r}", "num": "1", "net": "{net}", "at": [{x}, {y}], "fp": [{x}, {y}], "size": [0.6, 0.6], "tht": false, "shape": {{"poly": [[{}, {}], [{}, {}], [{}, {}], [{}, {}]], "r": 0}}}}"#,
                x - h, y - h, x + h, y - h, x + h, y + h, x - h, y + h
            )
        };
        let pads: Vec<String> = (0..10).flat_map(|i| [pad(format!("A{}", i), format!("N{}", i), 2.0, 2.0 + 2.0 * i as f64), pad(format!("B{}", i), format!("N{}", i), 6.0, 2.0 + 2.0 * i as f64)]).collect();
        let nets: Vec<String> = (0..10).map(|i| format!(r#"{{"name": "N{}"}}"#, i)).collect();
        let text = format!(
            r#"{{"version": 2, "units": "mm", "stack": {{"copper": ["F.Cu", "B.Cu"]}},
 "outline": [{{"line": [0, 0, 8, 0]}}, {{"line": [8, 0, 8, 22]}}, {{"line": [8, 22, 0, 22]}}, {{"line": [0, 22, 0, 0]}}],
 "rules": {{"track": 0.2, "clearance": 0.2, "via": 0.6, "drill": 0.3, "edge": 0.3, "hole_clearance": 0.25}},
 "nets": [{}],
 "pads": [{}],
 "keepouts": [{{"layers": ["B.Cu"], "poly": [[0, 0], [8, 0], [8, 22], [0, 22]], "forbid": ["tracks", "vias"]}}],
 "copper": {{"tracks": [], "vias": [], "zones": []}}}}"#,
            nets.join(", "),
            pads.join(", ")
        );
        Scene::from_json(&crate::json::parse(&text).unwrap()).unwrap()
    }

    /// The run's note names the first eight of the nets named and says how many there are in all; and
    /// of the nets named it names those the run lays: with all but two left out by `--except`, those two.
    #[test]
    fn the_run_names_the_first_eight_of_the_nets_that_give_way_and_only_those_it_lays() {
        let said = |cfg: &Cfg| {
            let r = route(rows(), cfg).unwrap().router;
            assert!(r.open_nets().is_empty());
            r.notes.iter().filter(|n| n.kind == "gives way").map(|n| n.detail.clone()).collect::<Vec<_>>()
        };
        let all = said(&Cfg { slow: vec!["*".to_string()], ..Cfg::default() });
        assert_eq!(all, ["named to give way, of the nets asked for: N0, N1, N2, N3, N4, N5, N6, N7, and 2 more; 10 in all. --yield is 4"]);
        let eight = said(&Cfg { slow: (0..8).map(|i| format!("N{}", i)).collect(), ..Cfg::default() });
        assert_eq!(eight, ["named to give way, of the nets asked for: N0, N1, N2, N3, N4, N5, N6, N7; 8 in all. --yield is 4"]);
        let two = said(&Cfg { slow: vec!["*".to_string()], nets: vec!["N3".to_string(), "N7".to_string()], yield_mul: 2.5, ..Cfg::default() });
        assert_eq!(two, ["named to give way, of the nets asked for: N3, N7; 2 in all. --yield is 2.5"]);
        let none = said(&Cfg { slow: vec!["N1".to_string()], nets: vec!["N3".to_string()], ..Cfg::default() });
        assert!(none.is_empty(), "{:?}", none);
    }

    /// A stated near pair is laid before any net is joined: W, laid first of the nets, would stand in
    /// the lane between the pair's two pads. The pair's track is a short one, nothing is said of the
    /// pair, and W is joined round it.
    #[test]
    fn a_near_pair_is_laid_before_a_net_is_joined_across_its_lane() {
        let r = across(true, Cfg::default().rip_mm, false);
        assert!(r.open_nets().is_empty());
        assert!(r.near_not.is_empty(), "{:?}", r.near_not);
        let (s, w) = (mm(&r, "S"), mm(&r, "W"));
        assert!(s < 2.5, "S is {} mm", s);
        assert!(w > 20.0 && w < 23.0, "W is {} mm", w);
    }

    /// A near pair's way is not a ring where the way through another net's track costs less. The two
    /// jobs lifted and laid again by hand, W first, as the first laying lays a job (the route ends
    /// strict; the first laying is not): W's track stands in the pair's lane when S's turn comes. The
    /// pair is laid no track (the reason names W), S2 is a pad of the net like any, and the link that
    /// joins it goes straight, through W's track, for the rounds to settle.
    #[test]
    fn a_near_pair_is_not_laid_as_a_ring_round_a_track_in_its_lane() {
        let mut r = across(true, Cfg::default().rip_mm, false);
        assert!(r.whole);
        r.strict = false;
        let (js, jw) = (job_of(&r, "S"), job_of(&r, "W"));
        r.lift(js);
        r.lift(jw);
        r.route_job(jw);
        let w = mm(&r, "W");
        assert!(w > 19.0 && w < 20.5, "W is {} mm", w);
        r.route_job(js);
        assert!(r.jobs[js].done && r.jobs[js].open.is_empty());
        assert_eq!(r.near_not.len(), 1, "{:?}", r.near_not);
        assert!(r.near_not[0].2.ends_with("held by W"), "{:?}", r.near_not);
        let s = mm(&r, "S");
        assert!(s < 2.5, "S is {} mm", s);
    }

    /// A route begun from standing copper changes no more than it must: W's track is the board's own,
    /// and S's link takes the way clear of it, the ring, as it would have before links were priced.
    /// What stands is gone through only where there is no way clear of it.
    #[test]
    fn a_link_in_a_route_begun_from_standing_copper_goes_round_what_stands() {
        let r = across(false, Cfg::default().rip_mm, true);
        assert!(r.open_nets().is_empty());
        assert!(!r.whole && r.jobs[job_of(&r, "W")].stood);
        let s = mm(&r, "S");
        assert!(s > 20.0, "S is {} mm", s);
    }

    /// The look for a way through other copper has the first phase's budget and no more, and where it
    /// ends without a cheaper way the first end is the way, node for node. In `room` S's way clear of
    /// W bends round the end of W's copper. At 0.3 mm of track for each 0.5 mm of W's, nearly every
    /// node of W's wide copper could stand on a cheaper way, and the search looks at them all: it ends
    /// many times the nodes the clear way took later, on a way that costs a little less. (That way is
    /// clear of W too: the first phase's search is weighted and its end is not always the cheapest, so
    /// a look can end on a cheaper way that crosses nothing.) Asked with a budget the clear way just
    /// fits, the search stops that budget further on and gives the clear way.
    #[test]
    fn the_look_for_a_way_through_has_the_first_phases_budget_and_no_more() {
        let mut r = route(room(), &cfg(false, Cfg::default().rip_mm)).unwrap().router;
        assert!(r.open_nets().is_empty());
        r.strict = false;
        let j = job_of(&r, "S");
        r.lift(j);
        let ask = |r: &mut crate::route::Router, priced: bool, hard: u64| {
            let q = link(r, priced, hard, 0.3);
            let p0 = r.search.pops;
            let got = r.solve(&q);
            r.search.clear_targets();
            (got, r.search.pops - p0)
        };
        // not priced: the way clear of W, and the nodes it took
        let (clear, n) = ask(&mut r, false, 1_000_000);
        assert!(matches!(&clear, Some((_, false))));
        // priced, with nodes to spare: a cheaper way, found long after
        let (cheaper, long) = ask(&mut r, true, 1_000_000);
        assert!(matches!(&cheaper, Some((_, true))));
        assert!(long > 4 * n, "the cheaper way took {} nodes, the clear way {}", long, n);
        // priced, with the budget the clear way just fits: the look ends that budget on, with the clear way
        let (held, took) = ask(&mut r, true, n + 1);
        assert_eq!(held, clear);
        assert!(took > n && took <= 2 * n + 1, "{} nodes for a budget of {} after {}", took, n + 1, n);
    }

    /// A net's pour in two pieces is joined piece to piece by a link that lays the net's own via, though
    /// the board has a smaller one. Where that via stands within its clearance of another net's track
    /// and the smaller via would stand clear, it is a clash as any other, noted for the rounds to
    /// settle; and the route as a whole ends with nothing nearer than the rule.
    #[test]
    fn a_rails_own_via_within_its_clearance_of_a_track_is_a_clash() {
        let pad = |r: &str, net: &str, x: f64, y: f64, hx: f64, hy: f64| {
            format!(
                r#"{{"ref": "{r}", "num": "1", "net": "{net}", "side": "F", "at": [{x}, {y}], "tht": false, "shape": {{"poly": [[{}, {}], [{}, {}], [{}, {}], [{}, {}]], "r": 0}}}}"#,
                x - hx, y - hy, x + hx, y - hy, x + hx, y + hy, x - hx, y + hy
            )
        };
        // The pour is in two pieces on a closed layer, a pad of its net over each. Tracks run on the front
        // alone, and there only in a band 2 mm high, with vias; two tracks run the board's width in it,
        // 0.7 mm either side of the pads' line, their edges 0.6 mm from it. Between them the net's own
        // via (1.0 mm) asks 0.7 mm to a track's edge, the board's (0.45 mm) 0.425.
        let text = format!(
            r#"{{"version": 2, "units": "mm", "stack": {{"copper": ["F.Cu", "In1.Cu", "In2.Cu", "B.Cu"]}},
                "outline": [{{"line": [0, 0, 10, 0]}}, {{"line": [10, 0, 10, 6]}}, {{"line": [10, 6, 0, 6]}}, {{"line": [0, 6, 0, 0]}}],
                "rules": {{"track": 0.2, "clearance": 0.2, "via": 0.45, "drill": 0.2, "edge": 0.3, "hole_clearance": 0.25}},
                "nets": [{{"name": "VCC", "via": 1.0, "drill": 0.5}}, {{"name": "S1"}}, {{"name": "S2"}}],
                "pads": [{}, {}, {}, {}, {}, {}],
                "keepouts": [{{"layers": ["F.Cu", "In1.Cu", "In2.Cu", "B.Cu"], "poly": [[0, 0], [10, 0], [10, 2], [0, 2]], "forbid": ["tracks", "vias"]}},
                             {{"layers": ["F.Cu", "In1.Cu", "In2.Cu", "B.Cu"], "poly": [[0, 4], [10, 4], [10, 6], [0, 6]], "forbid": ["tracks", "vias"]}}],
                "copper": {{"zones": [{{"net": "VCC", "layer": "In2.Cu", "outline": [[0, 0], [4, 0], [4, 6], [0, 6]], "pads": "solid", "min_width": 0.25}},
                                      {{"net": "VCC", "layer": "In2.Cu", "outline": [[4.5, 0], [10, 0], [10, 6], [4.5, 6]], "pads": "solid", "min_width": 0.25}}]}}}}"#,
            pad("C1", "VCC", 3.0, 3.0, 0.3, 0.1),
            pad("C2", "VCC", 7.0, 3.0, 0.3, 0.1),
            pad("R1", "S1", 0.6, 3.7, 0.2, 0.2),
            pad("R2", "S1", 9.4, 3.7, 0.2, 0.2),
            pad("R3", "S2", 0.6, 2.3, 0.2, 0.2),
            pad("R4", "S2", 9.4, 2.3, 0.2, 0.2)
        );
        let json = crate::json::parse(&text).unwrap();
        let cfg = Cfg { closed: vec!["In1.Cu".to_string(), "In2.Cu".to_string(), "B.Cu".to_string()], ..Cfg::default() };
        let mut r = route(Scene::from_json(&json).unwrap(), &cfg).unwrap().router;
        assert!(r.open_nets().is_empty(), "all three are joined: {:?}", r.open_nets());
        // the route as a whole: nothing by its own check
        let plan = crate::check::plan::Plan::from_json(&crate::json::parse(&crate::report::plan::plan_json(&r, "", 0.0, 0.0)).unwrap()).unwrap();
        let found: Vec<String> = crate::check::check(&r.sc, &plan, &crate::check::scene_planes(&json, &r.sc)).findings.iter().map(|f| f.to_string()).collect();
        assert!(found.is_empty(), "{:?}", found);
        // the two tracks laid first and straight, then the pour's net between them
        let job = |r: &crate::route::Router, name: &str| (0..r.jobs.len()).find(|&j| r.sc.nets[r.jobs[j].net as usize].name == name).unwrap();
        let (jv, j1, j2) = (job(&r, "VCC"), job(&r, "S1"), job(&r, "S2"));
        for j in [jv, j1, j2] {
            r.lift(j);
        }
        r.strict = false;
        r.pressure = 1.0;
        for j in [j1, j2, jv] {
            r.route_job(j);
        }
        // the piece's link has laid the net's own via between the tracks, within its clearance of them
        // where the board's smaller one would stand clear (the scene's own premise)
        let edge = |x: f64, y: f64| -> f64 {
            [j1, j2]
                .iter()
                .flat_map(|&k| r.jobs[k].tracks.iter())
                .flat_map(|t| t.pts.windows(2).map(move |w| crate::geom::seg_dist2(x, y, w[0].0, w[0].1, w[1].0, w[1].1).sqrt() - t.width / 2.0))
                .fold(f64::MAX, f64::min)
        };
        let own: Vec<f64> = r.jobs[jv].vias.iter().filter(|v| !r.jobs[jv].small.contains(v)).map(|&(x, y)| edge(r.f.wx(x as usize), r.f.wy(y as usize))).collect();
        assert!(own.iter().any(|&d| d < 0.5 + 0.2 - 1e-6 && d > 0.225 + 0.2 + 1e-6), "the net's own vias are {:?} mm from the tracks", own);
        assert!(r.clashing(jv), "a via within its clearance of a track is a clash");
    }
}
