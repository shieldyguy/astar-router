//! Redrawing: once the rounds are over, copper that was drawn to fit a board that has since changed is
//! drawn again from its paths.
//!
//! How a path is drawn (`Router::commit`) depends on what stands beside it at the time: a stub is
//! narrow where the net's full width does not fit, and an end is laid as the search found it where its
//! true line is not clear (`ends`). During the rounds that is often another net's copper the path
//! crossed, which is then lifted and routed another way. So every job that was drawn with such a
//! concession is drawn once more, from the same paths, against the board as it stands at the end.
//!
//! A path that kept clear of a neighbour is shaped by where that neighbour stood, too: it steps aside
//! for copper that is routed another way a moment later, and nothing marks it. So the last time, once
//! every net has its way, every job is pulled tight and drawn again, not only the marked ones.
//!
//! The new drawing is kept only when it is clear. A path's nodes were clear when the search found them,
//! not for ever: a via laid since may stand at its clearance from an end that was drawn on its true line,
//! a little off the nodes, and nearer than that to the nodes themselves. Drawn again, such an end may go
//! back on its nodes. Then the job keeps the drawing it had.

use super::Router;
use crate::field::Kind;

impl Router {
    /// Draw again every job that has a stub or an end laid as found, and the `last` time
    /// every job. Its vias stay where they are; its tracks are lifted and laid from its paths, in the
    /// order they were found.
    ///
    /// The last time, every job is first drawn in its final shape with its stubs at their narrowest,
    /// and then each stub is made as wide as there is room for where it lies (`Router::widen`). A stub
    /// widened while its neighbours still stood as they were found takes room a neighbour's final shape
    /// needs, and that neighbour is then put back as it was, narrowest stubs and all.
    pub(crate) fn redraw(&mut self, last: bool) {
        self.redraw_jobs(last);
        if !last || self.settled {
            return;
        }
        // (from here on a stub is drawn as wide as there is room for: `commit`)
        self.settled = true;
        for j in 0..self.jobs.len() {
            let net = self.jobs[j].net;
            // (a pair's own run is no stub: it keeps the pair's width, and its gap with it)
            let run = self.jobs[j].trunk.as_ref().map(|t| (t.track.layer, t.track.pts.clone()));
            let own = |t: &super::Track| run.as_ref().map_or(false, |r| r.0 == t.layer && r.1 == t.pts);
            if self.jobs[j].stood || !self.wide(net) || !self.jobs[j].tracks.iter().any(|t| !own(t) && t.width < self.sc.nets[net as usize].width - 1e-9) {
                continue;
            }
            let mut tracks = std::mem::take(&mut self.jobs[j].tracks);
            let (objs, vias): (Vec<u32>, Vec<u32>) = std::mem::take(&mut self.jobs[j].objs).into_iter().partition(|&id| self.f.objs[id as usize].kind == Kind::Track);
            self.f.set_locked(&objs, false);
            self.f.remove_objs(&objs);
            self.jobs[j].objs = vias;
            for t in tracks.iter_mut().filter(|t| !own(t)) {
                self.widen(net, t);
            }
            self.stand(j, &tracks);
            self.jobs[j].tracks = tracks;
            if self.jobs[j].locked {
                let objs = self.jobs[j].objs.clone();
                self.f.set_locked(&objs, true);
            }
        }
    }

    fn redraw_jobs(&mut self, last: bool) {
        for j in 0..self.jobs.len() {
            if !(self.jobs[j].rough || last) || self.jobs[j].paths.is_empty() {
                continue;
            }
            let paths = std::mem::take(&mut self.jobs[j].paths);
            let was = (self.jobs[j].tracks.clone(), self.jobs[j].moved.clone(), self.jobs[j].nodes, self.jobs[j].ends);
            let (tracks, vias): (Vec<u32>, Vec<u32>) = std::mem::take(&mut self.jobs[j].objs).into_iter().partition(|&id| self.f.objs[id as usize].kind == Kind::Track);
            self.f.set_locked(&tracks, false);
            self.f.remove_objs(&tracks);
            let job = &mut self.jobs[j];
            job.objs = vias;
            job.tracks.clear();
            job.moved.clear();
            job.nodes = 0;
            job.rough = false;
            job.ends = (0, 0);
            // (a pair's run is no path: it stands as it was laid)
            self.stand_trunk(j);
            // the nodes where one path of the job ends on another: they stay where they are
            // (and those where a path of another job of the net ends on this one, in a net with legs)
            let mut joints: Vec<super::Node> = paths.iter().flat_map(|p| [p.0[0], p.0[p.0.len() - 1]]).collect();
            if self.jobs[j].pad.is_some() || !self.deps[j].is_empty() {
                let net = self.jobs[j].net;
                if !self.pours.contains_key(&net) && self.sc.nets[net as usize].plane.is_none() && self.sc.nets[net as usize].pads.iter().any(|p| self.drop_of.contains_key(p)) {
                    for &v in &self.deps[j] {
                        joints.extend(self.jobs[v].paths.iter().flat_map(|p| [p.0[0], p.0[p.0.len() - 1]]));
                    }
                    self.kin_at = self.kin(j).feet;
                }
            }
            for (path, from, to) in &paths {
                // pulled tight against the board as it stands (a path kept as it was found through
                // another net's copper has its wiggles taken out once that copper has gone), stretch by
                // stretch between the joints
                let mut drawn: Vec<super::Node> = Vec::with_capacity(path.len());
                let mut a = 0;
                for b in 1..path.len() {
                    if b + 1 == path.len() || joints.contains(&path[b]) {
                        let piece = self.shape(self.jobs[j].net, path[a..=b].to_vec());
                        drawn.extend_from_slice(&piece[if a == 0 { 0 } else { 1 }..]);
                        a = b;
                    }
                }
                if drawn.is_empty() {
                    drawn = path.clone();
                }
                // (and no further along the standing copper it starts or ends on than a join goes)
                let (a, b) = self.between(self.jobs[j].net, &mut drawn, &joints);
                self.commit(j, &drawn, if a { None } else { *from }, if b { None } else { *to });
            }
            // (the rule itself, less the half micron KiCad's own check allows: what the field let stand)
            let net = self.jobs[j].net;
            let clear = self.jobs[j].tracks.iter().all(|t| t.pts.windows(2).all(|s| self.piece_off(s[0], s[1], t.width / 2.0, net, t.layer as usize)));
            if !clear {
                let (tracks, vias): (Vec<u32>, Vec<u32>) = std::mem::take(&mut self.jobs[j].objs).into_iter().partition(|&id| self.f.objs[id as usize].kind == Kind::Track);
                self.f.remove_objs(&tracks);
                self.jobs[j].objs = vias;
                self.stand(j, &was.0);
                let job = &mut self.jobs[j];
                (job.tracks, job.moved, job.nodes, job.ends) = was;
                job.paths = paths;
            }
            if self.jobs[j].locked {
                let objs = self.jobs[j].objs.clone();
                self.f.set_locked(&objs, true);
            }
            self.kin_at.clear();
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::field::{DynObj, Kind, NO_JOB};
    use crate::route::{route, Cfg};
    use crate::scene::Scene;

    #[test]
    fn copper_beside_what_came_since_keeps_its_width_and_is_drawn_whole_again_when_it_has_gone() {
        let text = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/scenes/true_ends.json")).unwrap();
        let mut sc = Scene::from_json(&crate::json::parse(&text).unwrap()).unwrap();
        // (the fab's narrowest track is half the nets' own: there is something to narrow to, and the run
        // does not)
        sc.rules.floors.track = Some(0.1);
        // (with its pads left by their ends, `passes::exits`: C's long run is the one the piece below is put beside)
        let mut r = route(sc, &Cfg { radius_mm: 0.0, with: vec!["exits".to_string()], ..Cfg::default() }).unwrap().router;
        let j = (0..r.jobs.len()).find(|&j| r.sc.nets[r.jobs[j].net as usize].name == "C").unwrap();
        let drawn = |r: &crate::route::Router| -> Vec<(f64, Vec<(f64, f64)>)> { r.jobs[j].tracks.iter().map(|t| (t.width, t.pts.clone())).collect() };
        let before = drawn(&r);
        assert!(!r.jobs[j].rough && before.iter().all(|t| t.0 == 0.2), "{:?}", before);
        // a piece of another net's copper beside the long run of C, near enough that only a narrower track would pass it
        let (_, pts) = before.iter().max_by(|a, b| a.1.len().cmp(&b.1.len())).unwrap();
        let (a, b) = pts.windows(2).max_by(|p, q| (p[0].0 - p[1].0).hypot(p[0].1 - p[1].1).partial_cmp(&(q[0].0 - q[1].0).hypot(q[0].1 - q[1].1)).unwrap()).map(|w| (w[0], w[1])).unwrap();
        let len = (b.0 - a.0).hypot(b.1 - a.1);
        let (mid, across) = (((a.0 + b.0) / 2.0, (a.1 + b.1) / 2.0), (-(b.1 - a.1) / len, (b.0 - a.0) / len));
        let d = 0.05 + 0.05 + r.sc.rules.clearance + 0.04;
        let other = r.sc.nets.iter().position(|n| n.name == "A").unwrap() as u16;
        let at = (mid.0 + across.0 * d, mid.1 + across.1 * d);
        let block = r.f.add_obj(DynObj { kind: Kind::Track, net: other, job: NO_JOB, locked: false, layer: 0, ax: at.0, ay: at.1, bx: at.0, by: at.1, r: 0.05, alive: true });
        r.jobs[j].rough = true;
        r.redraw(true);
        // it is not drawn narrower to pass: it keeps its width, and stays as found until there is room
        assert!(r.jobs[j].rough && drawn(&r).iter().all(|t| t.0 == 0.2), "{:?}", drawn(&r));
        // the piece is taken away: drawn again, C is as it was before
        r.f.remove_objs(&[block]);
        r.redraw(true);
        assert!(!r.jobs[j].rough);
        assert_eq!(drawn(&r), before);
    }
    /// A near track that runs through a pad of its net is the tracks that end in that pad
    /// (`Router::near_pieces`). Drawn again once what bent it that way has gone, each is pulled tight
    /// between its own ends, and the pad is still on them. (As one track it was pulled straight from
    /// end to end, off a pad it had only lain on, while the plan called the net joined.)
    #[test]
    fn a_near_track_through_a_pad_of_its_net_keeps_the_pad_when_it_is_drawn_again() {
        let pad = |r: &str, net: &str, x: f64, y: f64| {
            let h = 0.3;
            format!(
                r#"{{"ref": "{r}", "num": "1", "net": "{net}", "at": [{x}, {y}], "fp": [{x}, {y}], "size": [0.6, 0.6], "tht": false, "shape": {{"poly": [[{}, {}], [{}, {}], [{}, {}], [{}, {}]], "r": 0}}}}"#,
                x - h, y - h, x + h, y - h, x + h, y + h, x - h, y + h
            )
        };
        // One layer. M's track runs down x = 5 across the straight way from A to T (y = 5), so A's track
        // to T goes over the top of M's upper pad, and there through Q, a pad of N that stands above it.
        // (The route lays the pair's track before it joins any net, straight, and M goes round it. So
        // both are lifted and M is laid first, as a round lays nets again: over the pad is then the
        // cheaper way for A's track than through M's.)
        let pads = [pad("M1", "M", 5.0, 3.55), pad("M2", "M", 5.0, 7.5), pad("A", "N", 2.0, 5.0), pad("T", "N", 10.0, 5.0), pad("Q", "N", 5.0, 2.65)];
        let text = format!(
            r#"{{"version": 2, "units": "mm", "stack": {{"copper": ["F.Cu", "B.Cu"]}},
 "outline": [{{"line": [0, 0, 12, 0]}}, {{"line": [12, 0, 12, 10]}}, {{"line": [12, 10, 0, 10]}}, {{"line": [0, 10, 0, 0]}}],
 "rules": {{"track": 0.2, "clearance": 0.2, "via": 0.6, "drill": 0.3, "edge": 0.3, "hole_clearance": 0.25}},
 "nets": [{{"name": "M"}}, {{"name": "N"}}],
 "pads": [{}],
 "keepouts": [{{"layers": ["B.Cu"], "poly": [[0, 0], [12, 0], [12, 10], [0, 10]], "forbid": ["tracks", "vias"]}}],
 "copper": {{"tracks": [], "vias": [], "zones": []}}}}"#,
            pads.join(", ")
        );
        let json = crate::json::parse(&text).unwrap();
        let sc = Scene::from_json(&json).unwrap();
        let cfg = Cfg { near: vec![("A.1".to_string(), "T.1".to_string())], radius_mm: 0.0, ..Cfg::default() };
        let mut r = route(sc, &cfg).unwrap().router;
        assert!(r.open_nets().is_empty());
        let job = |r: &crate::route::Router, name: &str| (0..r.jobs.len()).find(|&j| r.sc.nets[r.jobs[j].net as usize].name == name).unwrap();
        let (jm, jn) = (job(&r, "M"), job(&r, "N"));
        r.lift(jm);
        r.lift(jn);
        r.route_job(jm);
        r.route_job(jn);
        assert!(r.jobs[jm].done && r.jobs[jn].done && r.open_nets().is_empty());
        let q = r.sc.pads.iter().position(|p| p.ref_ == "Q").unwrap();
        // (the track went through Q, and is laid as two that end in it: no third piece of copper to Q)
        let in_q = |r: &crate::route::Router, n: crate::route::Node| r.sc.pads[q].shape.dist(r.f.wx(n.2 as usize), r.f.wy(n.1 as usize)) <= 0.0;
        let ends: Vec<crate::route::Node> = r.jobs[jn].paths.iter().flat_map(|p| [p.0[0], p.0[p.0.len() - 1]]).collect();
        assert_eq!(r.jobs[jn].paths.len(), 2, "{:?}", r.jobs[jn].paths);
        assert_eq!(ends.iter().filter(|&&n| in_q(&r, n)).count(), 2, "{:?}", ends);
        // M's copper is taken away, and everything is drawn again: the straight way from A to T is free
        let objs = std::mem::take(&mut r.jobs[jm].objs);
        r.f.set_locked(&objs, false);
        r.f.remove_objs(&objs);
        r.jobs[jm].tracks.clear();
        r.jobs[jm].paths.clear();
        r.redraw(true);
        let plan = crate::check::plan::Plan::from_json(&crate::json::parse(&crate::report::plan::plan_json(&r, "", 0.0, 0.0)).unwrap()).unwrap();
        let report = crate::check::check(&r.sc, &plan, &crate::check::scene_planes(&json, &r.sc));
        let of_n: Vec<String> = report.findings.iter().filter(|f| f.net == "N").map(|f| f.to_string()).collect();
        assert!(of_n.is_empty(), "{:?}", of_n);
    }

    /// An end drawn on its pad's own line stands a little off the nodes its path was found on. Copper
    /// laid since may be at its clearance from that line and nearer than that to the nodes. Drawn again,
    /// the end would go back on its nodes (its own line is no longer clear by the margin a new drawing
    /// asks) and into that clearance: the job keeps the drawing it had.
    #[test]
    fn a_drawing_that_would_not_be_clear_is_not_taken() {
        let text = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/scenes/true_ends.json")).unwrap();
        let sc = Scene::from_json(&crate::json::parse(&text).unwrap()).unwrap();
        let mut r = route(sc, &Cfg { radius_mm: 0.0, ..Cfg::default() }).unwrap().router;
        // a straight piece that runs beside its path's nodes, not on them: (job, its ends, how far the
        // nodes are off it and to which side)
        let mut found = None;
        for (j, job) in r.jobs.iter().enumerate() {
            let nodes: Vec<(u8, f64, f64)> = job.paths.iter().flat_map(|p| p.0.iter().map(|&(l, y, x)| (l, r.f.wx(x as usize), r.f.wy(y as usize)))).collect();
            for t in &job.tracks {
                for w in t.pts.windows(2) {
                    let (a, b) = (w[0], w[1]);
                    let len = (b.0 - a.0).hypot(b.1 - a.1);
                    let mid = ((a.0 + b.0) / 2.0, (a.1 + b.1) / 2.0);
                    let Some(n) = nodes.iter().filter(|n| n.0 == t.layer).min_by(|p, q| (p.1 - mid.0).hypot(p.2 - mid.1).partial_cmp(&(q.1 - mid.0).hypot(q.2 - mid.1)).unwrap()) else { continue };
                    let off = ((b.0 - a.0) * (n.2 - a.1) - (b.1 - a.1) * (n.1 - a.0)) / len;
                    if len > 1.0 && off.abs() > 0.01 && off.abs() < 0.06 && found.is_none() {
                        found = Some((j, t.layer, t.width, a, b, off));
                    }
                }
            }
        }
        let (j, layer, width, a, b, off) = found.expect("the fixture has an end drawn off its nodes");
        let before: Vec<Vec<(f64, f64)>> = r.jobs[j].tracks.iter().map(|t| t.pts.clone()).collect();
        // another net's track along the piece, on the nodes' side: its clearance and 2 microns from it
        let len = (b.0 - a.0).hypot(b.1 - a.1);
        let across = (-(b.1 - a.1) / len * off.signum(), (b.0 - a.0) / len * off.signum());
        let d = width / 2.0 + 0.05 + r.sc.rules.clearance + 0.002;
        let other = (1..r.sc.nets.len()).find(|&n| n as u16 != r.jobs[j].net).unwrap() as u16;
        r.f.add_obj(DynObj { kind: Kind::Track, net: other, job: NO_JOB, locked: false, layer, ax: a.0 + across.0 * d, ay: a.1 + across.1 * d, bx: b.0 + across.0 * d, by: b.1 + across.1 * d, r: 0.05, alive: true });
        r.jobs[j].rough = true;
        r.redraw(true);
        assert_eq!(r.jobs[j].tracks.iter().map(|t| t.pts.clone()).collect::<Vec<_>>(), before);
    }
}
