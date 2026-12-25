//! A warm start: the route begun from a board that is routed already.
//!
//! The copper of `Scene::warm` is not fixed copper. Each net's is stood in the field as its net job's
//! own before the first round, and the job is done: it is not routed. The rounds then go as they always
//! do. A job that is routed (a net with none of its copper stood: the caller's choice of what a change
//! to the board unsettles) may be laid through stood copper where that is much the shorter way, and the
//! job stood there is then lifted whole and routed again like any job that clashes. A job nothing
//! presses is never lifted, and when the rounds end its copper goes back into the scene as the board's
//! own, to the last digit: nothing is drawn again, pulled tight or rounded.

use super::job::Track;
use super::{Router, StaticObj};
use crate::field::{DynObj, Kind, ALL_LAYERS};
use crate::geom::{arc_points, Shape};
use crate::scene::PathPiece;

/// The copper layers a via the board came with passes, as a mask: all `nl` of them where it is through.
/// (An area is a place on its layers: a via is in it where it passes one of them, as KiCad reads it
/// and as astar's check does.)
fn passes(v: &crate::scene::OldVia, nl: usize) -> u32 {
    v.span.map_or((1u32 << nl) - 1, |(a, z)| (a.min(z)..=a.max(z)).fold(0u32, |m, l| m | (1 << l)))
}

impl Router {
    /// What other nets keep their clearance from round a via: its copper, or more where the board asks
    /// more room round a hole than the ring and the clearance give (as the router's own vias: `Router::new`).
    pub(crate) fn via_r(&self, size: f64, drill: f64) -> f64 {
        (size / 2.0).max(drill / 2.0 + self.sc.rules.hole_clearance - self.sc.rules.clearance)
    }

    /// Stand the scene's warm copper for the net jobs. A net with no job of its own keeps it as fixed
    /// copper would have been: it goes back into the scene at once.
    pub(crate) fn stand_warm(&mut self) {
        let warm = self.sc.warm.clone();
        // (the pads' own ways down into a pour: job, net, where its vias stand)
        let mut lean: Vec<(usize, u16, Vec<(usize, usize)>)> = Vec::new();
        for (net, pad, tracks, vias) in &warm {
            let Some(j) = self.warm_job(*net, *pad) else { continue };
            // (copper that lies in an area that keeps its net out is not stood: a part has come to stand
            // over it, or the rule is newer than the copper. Its job is routed, as one with no copper is)
            if self.lies_shut(*net, tracks, vias) {
                continue;
            }
            // (a net that gives way by its stretch, `tear`, whose copper as given does not join its pads:
            // what stands of it is old copper, and its job joins it in the first round)
            if pad.is_none() && self.tearable(j) && !self.joins_all(*net, tracks, vias) {
                self.to_rest(j);
                self.stand_rest(j);
                continue;
            }
            let more = self.more_clr(*net);
            let drawn: Vec<Track> = tracks
                .iter()
                .flat_map(|t| {
                    t.path.iter().map(move |p| {
                        let pts = match p {
                            PathPiece::Line(v) => vec![(v[0], v[1]), (v[2], v[3])],
                            PathPiece::Arc(v) => arc_points((v[0], v[1]), (v[2], v[3]), (v[4], v[5]), 0.005),
                        };
                        Track { layer: t.layer as u8, width: t.width, arcs: vec![None; pts.len()], pts }
                    })
                })
                .collect();
            self.stand(j, &drawn);
            for v in vias {
                let (x, y) = self.f.node_near(v.x, v.y);
                let id = self.f.add_obj(DynObj { kind: Kind::Via, net: *net, job: j as u32, locked: false, layer: ALL_LAYERS, ax: v.x, ay: v.y, bx: v.x, by: v.y, r: self.via_r(v.size, v.drill) + more, alive: true });
                self.jobs[j].objs.push(id);
                self.net_vias[*net as usize].push((x as u16, y as u16));
                self.via_owner.insert((*net, x as u16, y as u16), j);
                self.jobs[j].vias.push((x as u16, y as u16));
            }
            if pad.is_some() && self.sc.nets[*net as usize].plane.is_none() {
                lean.push((j, *net, vias.iter().map(|v| self.f.node_near(v.x, v.y)).collect()));
            }
            self.jobs[j].tracks = drawn;
            self.jobs[j].done = true;
            self.jobs[j].stood = true;
        }
        // with everything stood: a pad's way down into a pour leans on the fill its vias stand in, as one
        // the route laid does (`fill`)
        let mut fills: std::collections::HashMap<u16, Option<super::fill::Pour>> = std::collections::HashMap::new();
        for (j, net, at) in lean {
            if !fills.contains_key(&net) {
                let pm = self.pour(net);
                fills.insert(net, pm);
            }
            // (a leg of a net with no pour ends on the rest of the net: lifted with the net's own job)
            let Some(pm) = &fills[&net] else {
                if let Some(nj) = self.net_job(net) {
                    self.deps[nj].push(j);
                }
                continue;
            };
            for (x, y) in at {
                for l in 0..self.f.nl {
                    let cell = self.f.idx(l, y, x);
                    let c = pm.comp[cell] as usize;
                    if c != 0 {
                        self.jobs[j].pour_ends.push((cell as u32, pm.comp_group[c]));
                    }
                }
            }
        }
    }

    /// Does any of this copper of a net lie in an area that keeps the net out (`PairTab::shut`)?
    fn lies_shut(&self, net: u16, tracks: &[crate::scene::OldTrack], vias: &[crate::scene::OldVia]) -> bool {
        if self.pair_tab.as_ref().map_or(true, |t| !t.of_areas.contains(&true)) {
            return false;
        }
        let nl = self.f.nl;
        tracks.iter().any(|t| {
            t.path.iter().any(|p| {
                let pts = match p {
                    PathPiece::Line(v) => vec![(v[0], v[1]), (v[2], v[3])],
                    PathPiece::Arc(v) => arc_points((v[0], v[1]), (v[2], v[3]), (v[4], v[5]), 0.005),
                };
                pts.windows(2).any(|w| self.statics.in_shut_area(w[0], w[1], t.width / 2.0, 1 << t.layer, net))
            })
        }) || vias.iter().any(|v| self.statics.in_shut_area((v.x, v.y), (v.x, v.y), v.size / 2.0, passes(v, nl), net))
    }

    /// Copper the board came with of a net that lies in an area that keeps the net out. The run lays
    /// none there and stands none of a move's there (`stand_warm`); what nobody may move, and what was
    /// not asked to be routed, stays where it is, and KiCad's DRC will count it (tracks and vias: a
    /// footprint's drawing in copper is neither, and is not looked at). The first such piece's
    /// net and place, and the whole in words: how many pieces (a straight track, an arc, a via: each
    /// once), of which nets, in which areas, and the first piece's layer and, of several areas, its own.
    pub(crate) fn stands_shut(&self) -> Option<(u16, (f64, f64), String)> {
        let t = self.pair_tab.as_ref().filter(|t| t.of_areas.contains(&true))?;
        let (mut pieces, mut nets, mut areas): (usize, Vec<u16>, Vec<usize>) = (0, Vec::new(), Vec::new());
        let mut first: Option<(u16, (f64, f64), usize, usize)> = None;
        let mut lies = |net: u16, at: (f64, f64), layer: usize, found: Vec<usize>| {
            if found.is_empty() {
                return;
            }
            first.get_or_insert((net, at, layer, found[0]));
            pieces += 1;
            if !nets.contains(&net) {
                nets.push(net);
            }
            for a in found {
                if !areas.contains(&a) {
                    areas.push(a);
                }
            }
        };
        for tr in self.sc.copper.tracks.iter().filter(|t| !t.drawn) {
            for p in &tr.path {
                let pts = match p {
                    PathPiece::Line(v) => vec![(v[0], v[1]), (v[2], v[3])],
                    PathPiece::Arc(v) => arc_points((v[0], v[1]), (v[2], v[3]), (v[4], v[5]), 0.005),
                };
                let mut found: Vec<usize> = Vec::new();
                let mut at = pts[0];
                for w in pts.windows(2) {
                    for a in self.statics.shut_areas(w[0], w[1], tr.width / 2.0, 1 << tr.layer, tr.net) {
                        if found.is_empty() {
                            // (a place to look at: where the piece's middle line comes into the area, or is
                            // nearest to it)
                            let area = Shape::Poly { pts: self.sc.keepouts[t.keepout_of(a)].poly.clone(), r: 0.0 };
                            let on = |k: usize| (w[0].0 + (w[1].0 - w[0].0) * k as f64 / 32.0, w[0].1 + (w[1].1 - w[0].1) * k as f64 / 32.0);
                            at = (0..=32).map(on).min_by(|p, q| area.dist(p.0, p.1).total_cmp(&area.dist(q.0, q.1))).unwrap();
                        }
                        if !found.contains(&a) {
                            found.push(a);
                        }
                    }
                }
                lies(tr.net, at, tr.layer, found);
            }
        }
        for v in &self.sc.copper.vias {
            lies(v.net, (v.x, v.y), usize::MAX, self.statics.shut_areas((v.x, v.y), (v.x, v.y), v.size / 2.0, passes(v, self.f.nl), v.net));
        }
        let (net, at, layer, in_area) = first?;
        let some = |names: Vec<String>, most: usize| if names.len() <= most { names.join(", ") } else { format!("{}, and {} more", names[..most].join(", "), names.len() - most) };
        let mut net_names: Vec<String> = nets.iter().map(|&n| self.sc.nets[n as usize].name.clone()).collect();
        net_names.sort();
        // (an area goes by its name: a part that draws its courtyard as two outlines gives two keep-outs
        // of one name, and they are one area in the line as they are one part's in the rule)
        let mut area_names: Vec<String> = areas.iter().map(|&a| format!("\"{}\"", self.sc.keepouts[t.keepout_of(a)].name)).collect();
        area_names.sort();
        area_names.dedup();
        let one = area_names.len() == 1;
        let on = if layer == usize::MAX { "a via".to_string() } else { format!("on {}", self.sc.layers[layer]) };
        // (of several areas, the one the first piece lies in: the place, the layer and the area together
        // are one thing to look at)
        let its = if one { String::new() } else { format!(", in \"{}\"", self.sc.keepouts[t.keepout_of(in_area)].name) };
        let them = if pieces == 1 { "it" } else { "them" };
        let text = format!(
            "{} of copper the board came with {} in {} that {} {} out: of {}, in {}; the first, of {}, at ({:.2}, {:.2}), {}{}. {}, and KiCad's DRC will count {}: astar move --again NET lays a net again outside {}, or says why it does not",
            if pieces == 1 { "1 piece".to_string() } else { format!("{} pieces", pieces) },
            if pieces == 1 { "lies" } else { "lie" },
            if one { "an area".to_string() } else { format!("{} areas", area_names.len()) },
            if one { "keeps" } else { "keep" },
            them,
            some(net_names, 8),
            some(area_names, 6),
            self.sc.nets[net as usize].name,
            at.0,
            at.1,
            on,
            its,
            if pieces == 1 { "It stays as it came" } else { "They stay as they came" },
            them,
            if one { "the area" } else { "the areas" }
        );
        Some((net, at, text))
    }

    /// When the rounds are over: the warm copper of every job still stood goes back into the scene as
    /// the board's own, and the job holds no track or via of it (its objects stay in the field). The
    /// warm copper of a job that was lifted is gone: its job's copper is what the route laid. Of a job
    /// that gave way in part (`tear`), what still stands goes back.
    pub(crate) fn unstand(&mut self) {
        // (the nets whose standing copper gave way in part, `tear`, as their copper has gone back)
        let mut back: Vec<u16> = Vec::new();
        for (net, pad, tracks, vias) in std::mem::take(&mut self.sc.warm) {
            let j = self.warm_job(net, pad);
            // a net that gave way in part: what stands of it goes back, and its job's copper is what
            // the route laid to join that
            let rest = j.and_then(|j| self.jobs[j].rest.as_ref()).map(|r| (r.tracks.clone(), r.vias.clone()));
            let (tracks, vias, whole) = match rest {
                Some(_) if back.contains(&net) => continue,
                Some((t, v)) => {
                    back.push(net);
                    (t, v, false)
                }
                None => (tracks, vias, true),
            };
            match j {
                Some(j) if whole && !self.jobs[j].stood => {}
                j => {
                    // (a tie between two of its pins, laid before the route as on a bare board, is in
                    // the copper the board came with already)
                    let ties: Vec<[f64; 4]> = self.ties.iter().filter(|t| t.0 == net && pad.is_none()).map(|t| [t.1.pts[0].0, t.1.pts[0].1, t.1.pts[1].0, t.1.pts[1].1]).collect();
                    self.ties.retain(|t| t.0 != net || pad.is_some());
                    self.sc.copper.tracks.retain(|t| t.net != net || t.drawn || !matches!(t.path.as_slice(), [PathPiece::Line(l)] if ties.contains(l)));
                    // (and it is fixed copper from here on, for what measures against fixed copper: the
                    // arcs, which know the routed copper by the jobs' tracks)
                    let more = self.more_clr(net);
                    let all = (1u32 << self.sc.layers.len()) - 1;
                    for t in &tracks {
                        for p in &t.path {
                            let pts = match p {
                                PathPiece::Line(v) => vec![(v[0], v[1]), (v[2], v[3])],
                                PathPiece::Arc(v) => arc_points((v[0], v[1]), (v[2], v[3]), (v[4], v[5]), 0.005),
                            };
                            for w in pts.windows(2) {
                                self.statics.add(StaticObj::fixed(Kind::Existing, Shape::Capsule { ax: w[0].0, ay: w[0].1, bx: w[1].0, by: w[1].1, r: t.width / 2.0 }, 1 << t.layer, net, more));
                            }
                        }
                    }
                    for v in &vias {
                        self.statics.add(StaticObj::fixed(Kind::Existing, Shape::Capsule { ax: v.x, ay: v.y, bx: v.x, by: v.y, r: self.via_r(v.size, v.drill) }, all, net, more));
                    }
                    self.sc.copper.tracks.extend(tracks);
                    self.sc.copper.vias.extend(vias);
                    if let Some(j) = j.filter(|_| whole) {
                        self.jobs[j].tracks.clear();
                        self.jobs[j].vias.clear();
                        self.jobs[j].nodes = 0;
                    }
                }
            }
        }
    }

    /// The nets whose warm copper was lifted and laid again by the route, whole or in part (`unstand`
    /// has run; `torn` says which in part, and what stands of each).
    pub fn relaid(&self, warm: &[(u16, Option<usize>)]) -> Vec<(u16, Option<usize>)> {
        warm.iter().copied().filter(|&(n, p)| self.warm_job(n, p).map_or(false, |j| !self.jobs[j].stood)).collect()
    }

    /// Is this net laid first, in the first round of a route begun from standing copper: a pair's centre
    /// line (a pair is laid before everything in a route from nothing too), or a net the start is for
    /// (`Scene::seeded`)? Its searches go through standing copper at no price.
    pub(crate) fn laid_first(&self, net: u16) -> bool {
        self.pair_first && (self.sc.seeded.contains(&net) || self.duos.iter().any(|d| d.centre == net))
    }

    /// What job j was just laid through, when it is laid first: every job the path was noted to run
    /// through is lifted, to be routed again in the rounds round what j lays, and j has no clash of it. False,
    /// and nothing lifted, where one of them is locked or j is not laid first.
    pub(crate) fn press(&mut self, j: usize, net: u16, mate: Option<usize>, pairs_before: usize, cells_before: usize) -> bool {
        if !self.laid_first(net) {
            return false;
        }
        let under: Vec<usize> = self.hit_jobs.iter().copied().filter(|&v| v != j && Some(v) != mate).collect();
        if under.iter().any(|&v| self.jobs[v].locked) {
            return false;
        }
        for v in under {
            self.lift(v);
        }
        self.jobs[j].clash_cells.truncate(cells_before);
        self.pairs.truncate(pairs_before);
        true
    }

    /// The job warm copper is stood for: a net's own, or a pad's drop to its net's plane.
    fn warm_job(&self, net: u16, pad: Option<usize>) -> Option<usize> {
        match pad {
            Some(p) => self.drop_of.get(&p).copied(),
            None => self.net_job(net),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::passes;
    use crate::route::pairs::tests::{area, scene_on, NETS, THREE};
    use crate::route::{Cfg, Router};
    use crate::scene::{Keepout, OldVia};

    /// A via the board came with passes every layer where it is through the board, and from one of its
    /// two layers to the other, both with it, where it is not, whichever is given first. Warm copper
    /// lies in an area by that: a via of a net the area keeps out, where it passes a layer of the area.
    #[test]
    fn a_via_lies_in_an_area_where_it_passes_one_of_its_layers() {
        let via = |span| OldVia { net: 2, x: 10.0, y: 10.0, size: 0.6, drill: 0.3, span, locked: false };
        assert_eq!((passes(&via(None), 4), passes(&via(None), 2)), (0b1111, 0b11));
        assert_eq!((passes(&via(Some((0, 1))), 4), passes(&via(Some((1, 3))), 4), passes(&via(Some((3, 1))), 4), passes(&via(Some((2, 2))), 4)), (0b0011, 0b1110, 0b1110, 0b0100));
        // L (net 2) is of LOUD, D (net 3) of no class the area names; the area: x and y from 8 to 12 on
        // the back of four layers, closed to LOUD
        let mut sc = scene_on(&["F.Cu", "In1.Cu", "In2.Cu", "B.Cu"], "", THREE, "", NETS);
        let back = Keepout { layers: vec![3], ..area(&sc, Some("LOUD"), "", &[]) };
        sc.keepouts.push(back);
        let r = Router::new(sc, Cfg::default()).expect("a router");
        let (l, d) = (2u16, 3u16);
        assert!(r.lies_shut(l, &[], &[via(None)]), "a via through the board");
        assert!(r.lies_shut(l, &[], &[via(Some((2, 3)))]) && r.lies_shut(l, &[], &[via(Some((3, 1)))]), "one that reaches the back");
        assert!(!r.lies_shut(l, &[], &[via(Some((0, 1)))]) && !r.lies_shut(l, &[], &[via(Some((2, 0)))]), "one that does not");
        assert!(!r.lies_shut(d, &[], &[via(None)]), "a net the area does not keep out");
    }
}
