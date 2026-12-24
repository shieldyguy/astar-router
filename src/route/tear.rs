//! Tearing: standing copper gives way where it is clashed with, and no further.
//!
//! The board's own copper of a net stands as its net job's (`warm`), and a job routed through it lifts
//! it whole. Where the scene asks (`Scene::tear`), a net that is one tree of tracks (no pour, no plane,
//! no pair, no pad with a job of its own, no tap, near pair or guide) gives way by its stretch instead:
//! every stretch of its standing copper that lies nearer the copper laid through it than the two nets'
//! clearance comes up, a straight piece cut there, an arc or a via whole, and with it what the cut
//! leaves joined to no pad. What still stands is the net's old copper (`old`): islands its job joins
//! again, as it joins the copper of a board that came part routed. A net that this leaves a pad of
//! open for want of room is lifted whole the next time, as any job is.
//!
//! What stands is kept as the board had it, to the last digit; only a cut end is new. When the rounds
//! are over it goes back into the scene as the board's own (`Router::unstand`), and `Router::torn`
//! says what stands of each such net, for a caller whose board still has all of it.

use super::old::{Old, Src};
use super::Router;
use crate::field::{DynObj, Kind, ALL_LAYERS};
use crate::geom::{arc_points, hypot, seg_dist2, seg_seg_dist2};
use crate::scene::{OldTrack, OldVia, PathPiece};

/// What stands of a net's own copper (`Job::rest`).
#[derive(Clone)]
pub struct Rest {
    /// its tracks, a piece each
    pub tracks: Vec<OldTrack>,
    pub vias: Vec<OldVia>,
    /// per track, per via: it hung on no pad as the board came. It stands, in no island: nothing is
    /// joined to it, and it is not taken for hanging loose
    pub loose: (Vec<bool>, Vec<bool>),
    /// its objects in the field
    pub objs: Vec<u32>,
    /// some of the net's copper has come up
    pub cut: bool,
}

impl Router {
    /// Is job j's net one whose standing copper gives way by its stretch?
    pub(crate) fn tearable(&self, j: usize) -> bool {
        let job = &self.jobs[j];
        let net = job.net;
        let n = &self.sc.nets[net as usize];
        self.sc.tear
            && job.pad.is_none()
            && job.kind.name == super::net::NET.name
            && job.trunk.is_none()
            && n.plane.is_none()
            && !self.pours.contains_key(&net)
            && self.duo_of(net).is_none()
            && !n.pads.iter().any(|p| self.drop_of.contains_key(p))
            && !self.sc.taps.iter().chain(self.sc.near.iter()).any(|t| self.sc.pads[t.0].net == net)
            && !self.guided.iter().any(|g| g.net == net)
    }

    /// Does this copper of the net join all its pads?
    pub(crate) fn joins_all(&self, net: u16, tracks: &[OldTrack], vias: &[OldVia]) -> bool {
        let pads = &self.sc.nets[net as usize].pads;
        let (old, _) = self.isles_of(net, tracks, vias);
        old.isles.iter().any(|i| pads.iter().all(|p| i.pads.contains(p)))
    }

    /// The board's own copper of job j's net (`Scene::warm`) as what stands of it, a piece a track, with
    /// what hangs on no pad marked. It is not in the field yet (`stand_rest`).
    pub(crate) fn to_rest(&mut self, j: usize) {
        let net = self.jobs[j].net;
        let (mut tracks, mut vias): (Vec<OldTrack>, Vec<OldVia>) = (Vec::new(), Vec::new());
        for w in self.sc.warm.iter().filter(|w| w.0 == net && w.1.is_none()) {
            tracks.extend(w.2.iter().flat_map(|t| t.path.iter().map(move |p| OldTrack { path: vec![*p], ..t.clone() })));
            vias.extend(w.3.iter().cloned());
        }
        let (old, of) = self.isles_of(net, &tracks, &vias);
        let mut loose = (vec![false; tracks.len()], vec![false; vias.len()]);
        for (src, k) in of {
            if old.isles[k].pads.is_empty() {
                match src {
                    Src::Track(t, _) => loose.0[t] = true,
                    Src::Via(v) => loose.1[v] = true,
                }
            }
        }
        self.jobs[j].rest = Some(Rest { tracks, vias, loose, objs: Vec::new(), cut: false });
    }

    /// What stands of job j's net into the field as the job's, its vias the net's, and its islands the
    /// net's old copper from here on (`old`): what the job joins.
    pub(crate) fn stand_rest(&mut self, j: usize) {
        let Some(mut rest) = self.jobs[j].rest.take() else { return };
        let net = self.jobs[j].net;
        let (more, locked) = (self.more_clr(net), self.jobs[j].locked);
        rest.objs.clear();
        for t in &rest.tracks {
            for p in &t.path {
                let pts = match p {
                    PathPiece::Line(v) => vec![(v[0], v[1]), (v[2], v[3])],
                    PathPiece::Arc(v) => arc_points((v[0], v[1]), (v[2], v[3]), (v[4], v[5]), 0.005),
                };
                for s in pts.windows(2).filter(|s| hypot(s[0].0 - s[1].0, s[0].1 - s[1].1) >= 1e-7) {
                    rest.objs.push(self.f.add_obj(DynObj { kind: Kind::Track, net, job: j as u32, locked, layer: t.layer as u8, ax: s[0].0, ay: s[0].1, bx: s[1].0, by: s[1].1, r: t.width / 2.0 + more, alive: true }));
                }
            }
        }
        for v in &rest.vias {
            let (x, y) = self.f.node_near(v.x, v.y);
            let r = self.via_r(v.size, v.drill) + more;
            rest.objs.push(self.f.add_obj(DynObj { kind: Kind::Via, net, job: j as u32, locked, layer: ALL_LAYERS, ax: v.x, ay: v.y, bx: v.x, by: v.y, r, alive: true }));
            self.net_vias[net as usize].push((x as u16, y as u16));
            self.via_owner.insert((net, x as u16, y as u16), j);
        }
        let tracks: Vec<OldTrack> = rest.tracks.iter().zip(&rest.loose.0).filter(|x| !x.1).map(|x| x.0.clone()).collect();
        let vias: Vec<OldVia> = rest.vias.iter().zip(&rest.loose.1).filter(|x| !x.1).map(|x| x.0.clone()).collect();
        let (old, _) = self.isles_of(net, &tracks, &vias);
        self.set_isles(net, old);
        self.jobs[j].rest = Some(rest);
    }

    /// What stands of a net out of the field, and its vias the net's no longer.
    fn unstand_rest(&mut self, net: u16, rest: &mut Rest) {
        self.f.remove_objs(&rest.objs);
        rest.objs.clear();
        let at: Vec<(u16, u16)> = rest.vias.iter().map(|v| self.f.node_near(v.x, v.y)).map(|(x, y)| (x as u16, y as u16)).collect();
        self.net_vias[net as usize].retain(|v| !at.contains(v));
        for (x, y) in at {
            self.via_owner.remove(&(net, x, y));
        }
    }

    /// What stands of job j's net comes up, all of it: the job lays its net from nothing.
    pub(crate) fn drop_rest(&mut self, j: usize) {
        let Some(mut rest) = self.jobs[j].rest.take() else { return };
        let net = self.jobs[j].net;
        self.unstand_rest(net, &mut rest);
        self.set_isles(net, Old::default());
    }

    /// Job j gives way to what clashes with it. A job that stands on the board's own copper, whole or
    /// in part, and is clashed with (one that is open is lifted for that, and laid again whole) gives
    /// way by its stretch: what the route laid of it comes up, and of what stands, the copper too near
    /// what the route laid of the jobs it clashes with (`tear`). Any other job is lifted (`lift`).
    /// Returns every job lifted.
    pub(crate) fn give(&mut self, j: usize) -> Vec<usize> {
        let job = &self.jobs[j];
        let stands = job.rest.is_some() || (job.stood && self.tearable(j));
        if !stands || job.locked || !job.done || self.for_room(j) || !self.deps[j].is_empty() {
            return self.lift(j);
        }
        // (the copper the route laid, never what stands as the board came: two nets as the board had
        // them are the board's own business)
        let mut with: Vec<usize> = self.pairs.iter().filter_map(|p| if p.0 == j { Some(p.1) } else if p.1 == j { Some(p.0) } else { None }).filter(|&o| o != j && !self.jobs[o].stood).collect();
        with.sort();
        with.dedup();
        let foes: Vec<DynObj> = with.iter().flat_map(|&o| self.jobs[o].objs.iter().map(|&id| self.f.objs[id as usize].clone())).filter(|o| o.alive).collect();
        let rest = self.jobs[j].rest.take();
        let up = self.lift(j);
        match rest {
            Some(r) => self.jobs[j].rest = Some(r),
            None => self.to_rest(j),
        }
        self.tear(j, &foes);
        up
    }

    /// What stands of job j's net gives way to the copper `foes`. A straight piece is cut where its
    /// middle line comes nearer a foe's than their two half widths and the clearance the two nets keep,
    /// and what is left of it shorter than it is wide goes too; an arc or a via that near goes whole;
    /// and what that leaves joined to no pad goes with it. The rest stands again, and its islands are
    /// the net's (`stand_rest`).
    fn tear(&mut self, j: usize, foes: &[DynObj]) {
        let Some(mut rest) = self.jobs[j].rest.take() else { return };
        let net = self.jobs[j].net;
        self.unstand_rest(net, &mut rest);
        let clr = self.net_clr(net);
        // (per foe: how near its middle line the edge of this net's copper may come)
        let need: Vec<f64> = foes.iter().map(|f| (f.r - self.more_clr(f.net)) + clr.max(self.net_clr(f.net)).max(self.asked(net, f.net))).collect();
        // (a cut end to the nanometre, as a board holds it)
        let nm = |x: f64| (x * 1e6).round() / 1e6;
        let far = |f: &DynObj, p: (f64, f64)| seg_dist2(p.0, p.1, f.ax, f.ay, f.bx, f.by).sqrt();
        let (mut tracks, mut tloose): (Vec<OldTrack>, Vec<bool>) = (Vec::new(), Vec::new());
        let mut cut = false;
        for (t, &lo) in rest.tracks.iter().zip(&rest.loose.0) {
            let half = t.width / 2.0;
            let on: Vec<usize> = (0..foes.len()).filter(|&k| foes[k].layer == ALL_LAYERS || foes[k].layer as usize == t.layer).collect();
            let (a, b) = match t.path[0] {
                PathPiece::Arc(v) => {
                    let pts = arc_points((v[0], v[1]), (v[2], v[3]), (v[4], v[5]), 0.005);
                    if pts.windows(2).any(|s| on.iter().any(|&k| seg_seg_dist2(s[0], s[1], (foes[k].ax, foes[k].ay), (foes[k].bx, foes[k].by)).sqrt() < half + need[k])) {
                        cut = true;
                    } else {
                        tracks.push(t.clone());
                        tloose.push(lo);
                    }
                    continue;
                }
                PathPiece::Line(v) => ((v[0], v[1]), (v[2], v[3])),
            };
            let len = hypot(b.0 - a.0, b.1 - a.1);
            let at = |u: f64| (a.0 + (b.0 - a.0) * u, a.1 + (b.1 - a.1) * u);
            // the stretches of it too near a foe, as parts of its length
            let mut gone: Vec<(f64, f64)> = Vec::new();
            for &k in &on {
                let (f, lim) = (&foes[k], half + need[k]);
                if seg_seg_dist2(a, b, (f.ax, f.ay), (f.bx, f.by)).sqrt() >= lim {
                    continue;
                }
                if len < 1e-9 {
                    gone.push((0.0, 1.0));
                    continue;
                }
                // (how far a foe is, along a straight line, has one valley: its floor, then where each
                // side of it comes up to the limit)
                let g = |u: f64| far(f, at(u));
                let (mut u0, mut u1) = (0.0f64, 1.0f64);
                for _ in 0..60 {
                    let (m0, m1) = (u0 + (u1 - u0) / 3.0, u1 - (u1 - u0) / 3.0);
                    if g(m0) <= g(m1) {
                        u1 = m1;
                    } else {
                        u0 = m0;
                    }
                }
                let floor = (u0 + u1) / 2.0;
                if g(floor) >= lim {
                    continue;
                }
                // (each edge is where the copper is clear: what is left ends no nearer than the limit)
                let edge = |end: f64| {
                    if g(end) < lim {
                        return end;
                    }
                    let (mut inn, mut out) = (floor, end);
                    for _ in 0..50 {
                        let m = (inn + out) / 2.0;
                        if g(m) < lim {
                            inn = m;
                        } else {
                            out = m;
                        }
                    }
                    out
                };
                gone.push((edge(0.0), edge(1.0)));
            }
            if gone.is_empty() {
                tracks.push(t.clone());
                tloose.push(lo);
                continue;
            }
            cut = true;
            gone.sort_by(|p, q| p.0.partial_cmp(&q.0).unwrap());
            // (what would be left between two cuts, or at an end, shorter than the track is wide, goes too)
            let short = t.width / len.max(1e-9);
            let mut spans: Vec<(f64, f64)> = Vec::new();
            for (u0, u1) in gone {
                match spans.last_mut() {
                    Some(l) if u0 - l.1 < short => l.1 = l.1.max(u1),
                    _ => spans.push((if u0 < short { 0.0 } else { u0 }, u1)),
                }
            }
            if let Some(l) = spans.last_mut() {
                if 1.0 - l.1 < short {
                    l.1 = 1.0;
                }
            }
            let mut kept: Vec<(f64, f64)> = Vec::new();
            let mut u = 0.0;
            for (u0, u1) in spans {
                if u0 > u {
                    kept.push((u, u0));
                }
                u = u1;
            }
            if u < 1.0 {
                kept.push((u, 1.0));
            }
            for (u0, u1) in kept {
                let end = |u: f64| if u <= 0.0 { a } else if u >= 1.0 { b } else { (nm(at(u).0), nm(at(u).1)) };
                let (p, q) = (end(u0), end(u1));
                tracks.push(OldTrack { path: vec![PathPiece::Line([p.0, p.1, q.0, q.1])], ..t.clone() });
                tloose.push(lo);
            }
        }
        let (mut vias, mut vloose): (Vec<OldVia>, Vec<bool>) = (Vec::new(), Vec::new());
        for (v, &lo) in rest.vias.iter().zip(&rest.loose.1) {
            let r = self.via_r(v.size, v.drill);
            if foes.iter().zip(&need).any(|(f, n)| far(f, (v.x, v.y)) < r + n) {
                cut = true;
            } else {
                vias.push(v.clone());
                vloose.push(lo);
            }
        }
        if cut {
            // what the cut leaves joined to no pad comes up with it: left standing, the net's new
            // copper would have to come back to it, and would run along it
            let it: Vec<usize> = (0..tracks.len()).filter(|&i| !tloose[i]).collect();
            let iv: Vec<usize> = (0..vias.len()).filter(|&i| !vloose[i]).collect();
            let (ts, vs): (Vec<OldTrack>, Vec<OldVia>) = (it.iter().map(|&i| tracks[i].clone()).collect(), iv.iter().map(|&i| vias[i].clone()).collect());
            let (old, of) = self.isles_of(net, &ts, &vs);
            let (mut gt, mut gv) = (vec![false; tracks.len()], vec![false; vias.len()]);
            for (src, k) in of {
                if old.isles[k].pads.is_empty() {
                    match src {
                        Src::Track(t, _) => gt[it[t]] = true,
                        Src::Via(v) => gv[iv[v]] = true,
                    }
                }
            }
            let mut i = 0;
            tracks.retain(|_| { i += 1; !gt[i - 1] });
            let mut i = 0;
            tloose.retain(|_| { i += 1; !gt[i - 1] });
            let mut i = 0;
            vias.retain(|_| { i += 1; !gv[i - 1] });
            let mut i = 0;
            vloose.retain(|_| { i += 1; !gv[i - 1] });
        }
        rest.tracks = tracks;
        rest.vias = vias;
        rest.loose = (tloose, vloose);
        rest.cut |= cut;
        self.jobs[j].rest = Some(rest);
        self.stand_rest(j);
    }

    /// The nets whose standing copper gave way in part or did not join its pads as it was given, each
    /// with what stands of it: its job's own copper is what the route laid to join that. For a caller
    /// whose board still has all of the net's copper.
    pub(crate) fn torn(&self) -> Vec<(u16, &Rest)> {
        self.jobs.iter().filter_map(|j| j.rest.as_ref().map(|r| (j.net, r))).collect()
    }
}

#[cfg(test)]
mod tests {
    use crate::scene::{OldTrack, PathPiece};
    use crate::{route, Cfg, Routed, Scene};

    fn pad(r: &str, net: &str, x: f64, y: f64) -> String {
        let h = 0.3;
        format!(
            r#"{{"ref": "{r}", "num": "1", "net": "{net}", "at": [{x}, {y}], "fp": [{x}, {y}], "size": [0.6, 0.6], "tht": false, "shape": {{"poly": [[{}, {}], [{}, {}], [{}, {}], [{}, {}]], "r": 0}}}}"#,
            x - h, y - h, x + h, y - h, x + h, y + h, x - h, y + h
        )
    }

    /// 20 x 12 mm, nets A and B, the bottom kept out: one layer to route on.
    fn scene(pads: &[String]) -> Scene {
        scene_of(pads, r#"{"name": "A"}, {"name": "B"}"#, "")
    }

    /// `scene`, its nets as stated and `more` added to it.
    fn scene_of(pads: &[String], nets: &str, more: &str) -> Scene {
        let text = format!(
            r#"{{"version": 2, "units": "mm", "stack": {{"copper": ["F.Cu", "B.Cu"]}},
 "outline": [{{"line": [0, 0, 20, 0]}}, {{"line": [20, 0, 20, 12]}}, {{"line": [20, 12, 0, 12]}}, {{"line": [0, 12, 0, 0]}}],
 "rules": {{"track": 0.2, "clearance": 0.2, "via": 0.6, "drill": 0.3, "edge": 0.3, "hole_clearance": 0.25}},
 "nets": [{}],
 "pads": [{}],
 "keepouts": [{{"layers": ["B.Cu"], "poly": [[0, 0], [20, 0], [20, 12], [0, 12]], "forbid": ["tracks", "vias"]}}],
 "copper": {{"tracks": [], "vias": [], "zones": []}}{}}}"#,
            nets,
            pads.join(", "),
            more
        );
        Scene::from_json(&crate::json::parse(&text).unwrap()).unwrap()
    }

    fn track(net: u16, a: (f64, f64), b: (f64, f64)) -> OldTrack {
        OldTrack { net, layer: 0, width: 0.2, path: vec![PathPiece::Line([a.0, a.1, b.0, b.1])], locked: false, drawn: false }
    }

    /// A net's new copper: every piece as (x0, y0, x1, y1).
    fn laid(r: &Routed, net: &str) -> Vec<[f64; 4]> {
        let p = crate::json::parse(&r.plan()).unwrap();
        let mut pieces = Vec::new();
        let Some(n) = p.get("nets").arr().iter().find(|n| n.get("name").s() == Some(net)) else { return pieces };
        for t in n.get("tracks").arr() {
            for s in t.get("path").arr() {
                let v = if s.get("line").arr().is_empty() { s.get("arc").nums() } else { s.get("line").nums() };
                pieces.push([v[0], v[1], v[v.len() - 2], v[v.len() - 1]]);
            }
        }
        pieces
    }

    fn mm(pieces: &[[f64; 4]]) -> f64 {
        pieces.iter().map(|s| (s[2] - s[0]).hypot(s[3] - s[1])).sum()
    }

    /// A's track stands from one edge of the board to the other, its pads against the edges, and B's
    /// two pads are on either side of it: B has no way but through it.
    fn crossed(tear: bool) -> Routed {
        crossed_in(tear, scene(&[pad("A1", "A", 0.7, 6.0), pad("A2", "A", 19.3, 6.0), pad("B1", "B", 10.0, 3.0), pad("B2", "B", 10.0, 9.0)]))
    }

    /// `crossed`, on a scene that states those four pads.
    fn crossed_in(tear: bool, mut sc: Scene) -> Routed {
        assert_eq!((sc.nets[1].name.as_str(), sc.nets[2].name.as_str()), ("A", "B"));
        sc.warm.push((1, None, vec![track(1, (0.7, 6.0), (19.3, 6.0))], vec![]));
        sc.tear = tear;
        let r = route(sc, &Cfg::default()).unwrap();
        assert!(r.open_nets().is_empty(), "{:?}", r.lines(false));
        r
    }

    /// What stands of A's track after the cut: each piece from its left end to its right, along y = 6.
    fn stands(r: &Routed) -> Vec<(f64, f64)> {
        let torn = r.router.torn();
        assert_eq!(torn.len(), 1);
        let (net, rest) = (torn[0].0, torn[0].1);
        assert!(net == 1 && rest.cut);
        rest.tracks
            .iter()
            .map(|t| match t.path[0] {
                PathPiece::Line(v) => {
                    assert!(v[1] == 6.0 && v[3] == 6.0, "{:?}", v);
                    (v[0].min(v[2]), v[0].max(v[2]))
                }
                PathPiece::Arc(v) => panic!("{:?}", v),
            })
            .collect()
    }

    #[test]
    fn a_net_laid_through_standing_copper_lifts_only_the_stretch_it_crosses() {
        let r = crossed(true);
        // what stands is the board's own, to the digit, but for the two ends at the cut: all of the
        // track that is further from B's than their clearance
        let ends = stands(&r);
        assert!(ends.iter().any(|e| e.0 == 0.7 && e.1 > 9.0 && e.1 < 9.8), "{:?}", ends);
        assert!(ends.iter().any(|e| e.1 == 19.3 && e.0 < 11.0 && e.0 > 10.2), "{:?}", ends);
        assert!(ends.iter().map(|e| e.1 - e.0).sum::<f64>() > 17.5, "{:?}", ends);
        // and what is laid of A is the way round B's pad from one cut end to the other, no more
        let a = laid(&r, "A");
        assert!(!a.is_empty() && a.iter().all(|s| s[0] > 8.0 && s[2] > 8.0 && s[0] < 12.0 && s[2] < 12.0), "{:?}", a);
        assert!(mm(&a) < 12.0, "{} mm: {:?}", mm(&a), a);
        assert!((mm(&laid(&r, "B")) - 6.0).abs() < 0.2, "{:?}", laid(&r, "B"));
    }

    /// The cut is as wide as the two nets keep from each other. B's track crosses A's square. At the
    /// board's 0.2 mm what stands of A's track ends 0.4 mm from B's middle line on either side (the
    /// clearance and the two half widths). With A in one class, B in another and a rule of 0.5 mm
    /// between the two classes it ends 0.7 mm from it.
    #[test]
    fn standing_copper_is_cut_as_far_from_a_net_as_a_rule_between_their_classes_asks() {
        let pads = [pad("A1", "A", 0.7, 6.0), pad("A2", "A", 19.3, 6.0), pad("B1", "B", 10.0, 3.0), pad("B2", "B", 10.0, 9.0)];
        let (nets, classes) = (r#"{"name": "A", "class": "QUIET"}, {"name": "B", "class": "LOUD"}"#, r#", "classes": [{"name": "QUIET"}, {"name": "LOUD"}]"#);
        for (rule, off) in [("", 0.4), (r#", "class_pairs": [{"a": "QUIET", "b": "LOUD", "clearance": 0.5}]"#, 0.7)] {
            let r = crossed_in(true, scene_of(&pads, nets, &format!("{}{}", classes, rule)));
            let b = laid(&r, "B");
            let at: Vec<f64> = b.iter().filter(|s| s[0] == s[2] && (s[1] - 6.0) * (s[3] - 6.0) < 0.0).map(|s| s[0]).collect();
            assert!(at.len() == 1 && b.iter().all(|s| (s[0] - at[0]).abs() < 1.0), "B crosses once, square: {:?}", b);
            let ends = stands(&r);
            assert!(ends.iter().any(|e| e.0 == 0.7 && (e.1 - (at[0] - off)).abs() < 1e-6), "{} off {}: {:?}", off, at[0], ends);
            assert!(ends.iter().any(|e| e.1 == 19.3 && (e.0 - (at[0] + off)).abs() < 1e-6), "{} off {}: {:?}", off, at[0], ends);
        }
    }

    #[test]
    fn without_the_tear_a_net_laid_through_standing_copper_lifts_that_net_whole() {
        let r = crossed(false);
        assert!(r.router.torn().is_empty());
        let a = laid(&r, "A");
        assert!(a.iter().any(|s| s[0].min(s[2]) < 1.5) && a.iter().any(|s| s[0].max(s[2]) > 18.5) && mm(&a) > 18.6, "{:?}", a);
    }

    #[test]
    fn standing_copper_that_does_not_join_its_pads_is_joined_by_the_nets_job() {
        // A's copper as a cut left it: a track out of each pad, 4 mm of nothing between their ends
        let mut sc = scene(&[pad("A1", "A", 2.0, 6.0), pad("A2", "A", 18.0, 6.0)]);
        sc.warm.push((1, None, vec![track(1, (2.0, 6.0), (8.0, 6.0)), track(1, (12.0, 6.0), (18.0, 6.0))], vec![]));
        sc.tear = true;
        let r = route(sc, &Cfg::default()).unwrap();
        assert!(r.open_nets().is_empty(), "{:?}", r.lines(false));
        // the two standing ends are the ends of what is laid
        let a = laid(&r, "A");
        assert!((mm(&a) - 4.0).abs() < 0.05, "{} mm: {:?}", mm(&a), a);
        assert!(a.iter().all(|s| s[1] == 6.0 && s[3] == 6.0 && s[0] > 7.99 && s[2] > 7.99 && s[0] < 12.01 && s[2] < 12.01), "{:?}", a);
        let torn = r.router.torn();
        assert!(torn.len() == 1 && !torn[0].1.cut && torn[0].1.tracks.len() == 2);
    }
}
