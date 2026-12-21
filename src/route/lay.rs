//! Laying copper: a found path into tracks and vias, in the field and on its job.

use super::ends::{Pt, NO_NODE};
use super::{Access, Router, Track};
use crate::estimate::{judge, Candidate, PathSpec, ViaSpec, POUR_FAR};
use crate::field::{ddist, sdist, Dist, DynObj, Kind, ALL_LAYERS, TICK};
use crate::geom::hypot;
use std::collections::HashMap;
use std::time::Instant;

impl Router {
    /// A pad's width: across its length where it has one, else its least extent.
    pub(crate) fn pad_width(&self, p: usize) -> f64 {
        match &self.sc.pads[p].shape {
            crate::geom::Shape::Poly { pts, r } if pts.len() == 4 => hypot(pts[1].0 - pts[0].0, pts[1].1 - pts[0].1).min(hypot(pts[2].0 - pts[1].0, pts[2].1 - pts[1].1)) + 2.0 * r,
            crate::geom::Shape::Capsule { r, .. } | crate::geom::Shape::Circle { r, .. } => 2.0 * r,
            s => {
                let b = s.bbox();
                (b.2 - b.0).min(b.3 - b.1)
            }
        }
    }

    /// Is the pad big enough to hold a via well inside its copper (`Cfg::vip_mm` both ways)? An exposed
    /// pad, a tab: a pad that joins whatever touches it, where a pin is a place a track ends on.
    pub(crate) fn holds_via(&self, p: usize) -> bool {
        let (x0, y0, x1, y1) = self.sc.pads[p].shape.bbox();
        (x1 - x0).min(y1 - y0) >= self.cfg.vip_mm
    }

    /// A track that runs into one of these pads of its own net (`holds_via`) ends where its round end
    /// lies wholly inside the pad's copper: the pad joins everything that touches it, so the piece on
    /// to its middle, or to a via in it, is copper inside copper. False for a track that lies wholly
    /// inside one: it is not drawn.
    fn enter_only(&self, big: &[usize], t: &mut Track) -> bool {
        let half = t.width / 2.0;
        for &p in big {
            let pad = &self.sc.pads[p];
            if !self.pad_layers(p).contains(&(t.layer as usize)) {
                continue;
            }
            let inside = |q: (f64, f64)| pad.shape.depth(q.0, q.1) >= half - 1e-9;
            for _ in 0..2 {
                t.pts.reverse();
                let m = t.pts.len();
                if m < 2 || !inside(t.pts[m - 1]) {
                    continue;
                }
                // the last point that is not wholly inside, and from it the first place that is
                let Some(k) = (0..m - 1).rev().find(|&k| !inside(t.pts[k])) else { return false };
                let (a, b) = (t.pts[k], t.pts[k + 1]);
                let (mut lo, mut hi) = (0.0f64, 1.0f64);
                for _ in 0..40 {
                    let mid = (lo + hi) / 2.0;
                    if inside((a.0 + (b.0 - a.0) * mid, a.1 + (b.1 - a.1) * mid)) {
                        hi = mid;
                    } else {
                        lo = mid;
                    }
                }
                let len = hypot(b.0 - a.0, b.1 - a.1);
                // (rounded up to a tenth of a micron, which KiCad keeps)
                let u = (((hi * len) * 1e4).ceil() / 1e4 / len.max(1e-12)).min(1.0);
                t.pts.truncate(k + 1);
                t.pts.push((a.0 + (b.0 - a.0) * u, a.1 + (b.1 - a.1) * u));
            }
        }
        t.pts.len() >= 2 && t.pts.windows(2).any(|s| hypot(s[0].0 - s[1].0, s[0].1 - s[1].1) > 1e-7)
    }

    /// Tracks of job j into the field.
    pub(crate) fn stand(&mut self, j: usize, tracks: &[Track]) {
        let net = self.jobs[j].net;
        let more = self.more_clr(net);
        for t in tracks {
            for s in t.pts.windows(2) {
                if hypot(s[0].0 - s[1].0, s[0].1 - s[1].1) < 1e-7 {
                    continue;
                }
                let id = self.f.add_obj(DynObj { kind: Kind::Track, net, job: j as u32, locked: false, layer: t.layer, ax: s[0].0, ay: s[0].1, bx: s[1].0, by: s[1].1, r: t.width / 2.0 + more, alive: true });
                self.jobs[j].objs.push(id);
            }
        }
    }

    /// The width of every laid path of a net that may be narrow, by the conductor it is part of: the
    /// paths of the net joined end on copper (not at a pad of the net, and not past the via where one
    /// drops to its plane) are one conductor, from its pads to where the net's current leaves it. Where
    /// a conductor stands on a pad narrower than the net, the estimate is asked once, for all its
    /// copper as one length: the net's width where that moves the path by a tenth (None), else the
    /// width of its narrowest pad. A conductor on no narrow pad is at the net's width. Keyed by job and
    /// the path's place among the job's paths. Empty where the scene carries no stackup.
    pub(crate) fn decide(&self) -> HashMap<(usize, usize), Option<f64>> {
        let mut out = HashMap::new();
        let Some((st, under)) = self.stack.as_ref() else { return out };
        let mut by_net: HashMap<u16, Vec<(usize, usize)>> = HashMap::new();
        for (j, job) in self.jobs.iter().enumerate() {
            if self.wide(job.net) {
                for i in 0..job.paths.len() {
                    by_net.entry(job.net).or_default().push((j, i));
                }
            }
        }
        for (net, items) in by_net {
            let n = &self.sc.nets[net as usize];
            let on = |p: usize, q: (u8, u16, u16)| self.pad_layers(p).contains(&(q.0 as usize)) && self.sc.pads[p].shape.dist(self.f.wx(q.2 as usize), self.f.wy(q.1 as usize)) <= 0.0;
            let mut at: HashMap<(u8, u16, u16), Vec<usize>> = HashMap::new();
            for (k, &(j, i)) in items.iter().enumerate() {
                for &q in &self.jobs[j].paths[i].0 {
                    at.entry(q).or_default().push(k);
                }
            }
            let mut group: Vec<usize> = (0..items.len()).collect();
            fn root(g: &mut Vec<usize>, mut a: usize) -> usize {
                while g[a] != a {
                    g[a] = g[g[a]];
                    a = g[a];
                }
                a
            }
            // per path: its length off the pads it ends on, those pads, its via, does it drop to the plane
            let mut its: Vec<(f64, [Option<usize>; 2], Option<(usize, usize)>, bool)> = Vec::new();
            for (k, &(j, i)) in items.iter().enumerate() {
                let (path, from, to) = &self.jobs[j].paths[i];
                let m = path.len();
                let lands = m >= 2 && n.plane == Some(path[m - 1].0 as usize) && path[m - 2].0 != path[m - 1].0;
                let stood = |given: Option<usize>, q: (u8, u16, u16)| given.or_else(|| n.pads.iter().copied().find(|&p| on(p, q)));
                let pads = [stood(*from, path[0]), if lands { None } else { stood(*to, path[m - 1]) }];
                for (e, q) in [(0, path[0]), (1, path[m - 1])] {
                    if pads[e].is_none() && !(e == 1 && lands) {
                        for &o in &at[&q] {
                            let (a, b) = (root(&mut group, k), root(&mut group, o));
                            group[a] = b;
                        }
                    }
                }
                let off = |q: (u8, u16, u16)| !pads.iter().flatten().any(|&p| on(p, q));
                let len: f64 = path.windows(2).filter(|s| s[0].0 == s[1].0 && (off(s[0]) || off(s[1]))).map(|s| hypot(s[0].1 as f64 - s[1].1 as f64, s[0].2 as f64 - s[1].2 as f64) * self.f.pitch).sum();
                let via = path.windows(2).find(|s| s[0].0 != s[1].0).map(|s| (s[0].0 as usize, s[1].0 as usize));
                its.push((len, pads, via, lands));
            }
            let mut of: HashMap<usize, Vec<usize>> = HashMap::new();
            for k in 0..items.len() {
                let r = root(&mut group, k);
                of.entry(r).or_default().push(k);
            }
            for ks in of.values() {
                // the narrowest pad the conductor stands on, where that is narrower than the net
                let pad = ks.iter().flat_map(|&k| its[k].1.iter().flatten().copied()).filter(|&p| !self.sc.pads[p].tht && self.pad_width(p) < n.width - 1e-9).min_by(|&a, &b| self.pad_width(a).total_cmp(&self.pad_width(b)));
                let mut width = None;
                if let Some(p) = pad {
                    let w0 = self.pad_width(p);
                    let l0 = self.pad_layers(p)[0];
                    let length: f64 = ks.iter().map(|&k| its[k].0).sum();
                    let (size, drill) = self.sc.via_of(net as usize);
                    let via = ks.iter().find_map(|&k| its[k].2).map(|(_, to)| ViaSpec { drill, pad: size, from: l0, to: if to == l0 { n.plane.unwrap_or(l0 ^ 1).min(st.copper.len() - 1) } else { to } });
                    let lands = ks.iter().any(|&k| its[k].3);
                    // (asked for each layer the conductor has copper on, all its length taken as on that
                    // layer: over a plane a width moves the inductance more than off one)
                    let mut layers: Vec<usize> = ks.iter().flat_map(|&k| self.jobs[items[k].0].paths[items[k].1].0.iter().map(|q| q.0 as usize)).filter(|&l| self.costs.step[l][0] != 0).collect();
                    layers.sort();
                    layers.dedup();
                    let pays = layers.iter().any(|&l| {
                        let spec = PathSpec { pin: None, stub_length: length.max(self.f.pitch), stub_width: w0, stub_layer: l, plane_layer: under[l], via, pour_far: (lands && via.is_some()).then_some(POUR_FAR), amps: 0.0 };
                        judge(st, &spec, &Candidate::Wider(n.width)).pays
                    });
                    if !pays {
                        width = Some(w0);
                    }
                }
                for &k in ks {
                    out.insert(items[k], width);
                }
            }
        }
        out
    }

    /// Lay a found path as copper for job j. `from_pad` / `to_pad`: the pads its ends stand on.
    pub(crate) fn commit(&mut self, j: usize, path: &[(u8, u16, u16)], from_pad: Option<usize>, to_pad: Option<usize>) {
        // a net that asks more clearance than the board keeps others that much further from its copper
        let decided = self.decided.take();
        let more = self.more_clr(self.jobs[j].net);
        let tc = Instant::now();
        let net = self.jobs[j].net;
        let n = &self.sc.nets[net as usize];
        let w_min = self.w_min(net);
        let (t_min, t_nom) = (self.t_min(net), self.t_nom(net));
        let wide = self.wide(net);
        let mut tracks: Vec<Track> = Vec::new();
        let mut vias: Vec<(u16, u16)> = Vec::new();
        let mut moved: Vec<((u8, u16, u16), (f64, f64))> = Vec::new();
        let mut rough = false;
        let mut ends = (0u32, 0u32);

        // the last node that carries track: a plane drop ends one node later, on the plane's layer (which
        // carries other nets' tracks too when the plane is the net's host's: `Cfg::drops`)
        let m = path.len();
        let lands = m >= 2 && n.plane == Some(path[m - 1].0 as usize) && path[m - 2].0 != path[m - 1].0 && self.jobs[j].pad.is_some();
        let end_k = if lands { m - 2 } else { (0..m).rev().find(|&k| self.costs.step[path[k].0 as usize][0] != 0).unwrap_or(m - 1) };
        // The width: the net's own, or the width of the narrowest pad the path stands on at its ends
        // where that is less, unless the estimate says the net's own width moves the whole path (the
        // pin, this track at its length over the copper next to its layer, its via and the spreading
        // into the plane where it drops to one) by a tenth. A path at its pad's width is one width from
        // end to end: it has no neck.
        let mut w_nom = n.width;
        let mut slim = false;
        if let Some(d) = decided {
            // (its whole conductor was judged: `decide`)
            if let Some(w) = d {
                w_nom = w.max(w_min).min(n.width);
                slim = w_nom < n.width - 1e-9;
            }
        } else if let (true, Some((st, under))) = (self.wide(net), self.stack.as_ref()) {
            // (while the nets are finding their ways: this path alone)
            let on = |p: usize, n: (u8, u16, u16)| self.pad_layers(p).contains(&(n.0 as usize)) && self.sc.pads[p].shape.dist(self.f.wx(n.2 as usize), self.f.wy(n.1 as usize)) <= 0.0;
            let thin = |p: usize| !self.sc.pads[p].tht && self.pad_width(p) < n.width - 1e-9;
            let stands = |given: Option<usize>, n: (u8, u16, u16)| self.sc.nets[net as usize].pads.iter().copied().find(|&p| thin(p) && on(p, n)).or(given.filter(|&p| thin(p)));
            let w0 = [stands(from_pad, path[0]), stands(to_pad, path[end_k])].into_iter().flatten().map(|p| self.pad_width(p)).fold(f64::MAX, f64::min);
            if w0 < n.width {
                let w0 = w0.max(w_min);
                let l0 = path[0].0 as usize;
                // (its length: from the edges of the pads its ends stand on)
                let ends: Vec<usize> = [from_pad, to_pad, stands(from_pad, path[0]), stands(to_pad, path[end_k])].into_iter().flatten().collect();
                let off = |n: (u8, u16, u16)| !ends.iter().any(|&p| on(p, n));
                let length: f64 = path[..=end_k].windows(2).filter(|s| s[0].0 == s[1].0 && (off(s[0]) || off(s[1]))).map(|s| hypot(s[0].1 as f64 - s[1].1 as f64, s[0].2 as f64 - s[1].2 as f64) * self.f.pitch).sum();
                let to = path[m - 1].0 as usize;
                let (size, drill) = self.sc.via_of(net as usize);
                let via = (to != l0).then_some(ViaSpec { drill, pad: size, from: l0, to });
                let spec = PathSpec { pin: None, stub_length: length.max(self.f.pitch), stub_width: w0, stub_layer: l0, plane_layer: under[l0], via, pour_far: (lands && via.is_some()).then_some(POUR_FAR), amps: 0.0 };
                if !judge(st, &spec, &Candidate::Wider(n.width)).pays {
                    w_nom = w0;
                    slim = true;
                }
            }
        }
        // where the track is narrow: in a stub (`stub`), and nowhere else
        let mut narrow = self.narrow_nodes(net, path);
        // on a pad narrower than the net's track the track is no wider than the pad: its nodes in that
        // pad's copper are a stub's, whatever room the search found beside the pad
        // (the pad an end stands on: the one it was sent from or to, or the pad of the net the end node
        // lies in, where the path left from copper that lies on a pad: a tie)
        let on = |p: usize, n: (u8, u16, u16)| self.pad_layers(p).contains(&(n.0 as usize)) && self.sc.pads[p].shape.dist(self.f.wx(n.2 as usize), self.f.wy(n.1 as usize)) <= 0.0;
        let thin = |p: usize| !self.sc.pads[p].tht && self.pad_width(p) < w_nom - 1e-9;
        let stands = |given: Option<usize>, n: (u8, u16, u16)| if !wide { None } else { self.sc.nets[net as usize].pads.iter().copied().find(|&p| thin(p) && on(p, n)).or(given.filter(|&p| thin(p))) };
        let (thin_from, thin_to) = (stands(from_pad, path[0]), stands(to_pad, path[end_k]));
        // The neck, by its geometry: where the track at its full width would lie on a pad of its net
        // that is narrower than it, it is no wider than that pad. That is the pad itself and half the
        // track's width round it, however the path came there: from the pad, from a fence's end, from a
        // tie between two pads. The neck runs until the full-width track's copper is clear of the pad:
        // half the track's width past it, whatever the two widths are.
        // (the net's narrow pads near this path)
        let thin_pads: Vec<usize> = if !wide {
            Vec::new()
        } else {
            let reach = w_nom + 2.0 * self.f.pitch;
            let (mut x0, mut y0, mut x1, mut y1) = (f64::MAX, f64::MAX, f64::MIN, f64::MIN);
            for &(_, y, x) in path {
                let (px, py) = (self.f.wx(x as usize), self.f.wy(y as usize));
                (x0, y0, x1, y1) = (x0.min(px), y0.min(py), x1.max(px), y1.max(py));
            }
            self.sc.nets[net as usize].pads.iter().copied().filter(|&p| {
                let b = self.sc.pads[p].shape.bbox();
                b.2 >= x0 - reach && b.0 <= x1 + reach && b.3 >= y0 - reach && b.1 <= y1 + reach && thin(p)
            }).collect()
        };
        let thin_shapes: Vec<(Vec<usize>, crate::geom::Shape, f64)> = thin_pads.iter().map(|&p| (self.pad_layers(p), self.sc.pads[p].shape.clone(), w_nom / 2.0 - 1e-6)).collect();
        let necked = move |l: usize, at: (f64, f64)| thin_shapes.iter().any(|(ls, s, by)| ls.contains(&l) && s.dist(at.0, at.1) < *by);
        if let Some(p) = thin_from {
            for k in (0..m).take_while(|&k| on(p, path[k])) {
                narrow[k] = true;
            }
        }
        if let Some(p) = thin_to {
            for k in (0..=end_k).rev().take_while(|&k| on(p, path[k])) {
                narrow[k] = true;
            }
        }
        // split into runs on one layer
        let mut i = 0;
        while i < path.len() {
            let l = path[i].0;
            let mut k = i;
            while k + 1 < path.len() && path[k + 1].0 == l {
                k += 1;
            }
            let run = &path[i..=k];
            if self.costs.step[l as usize][0] != 0 {
                // per node: is the track at the net's full width here? Everywhere but in a stub (`stub`):
                // what the search took at full width is drawn at full width
                let fits: Vec<bool> = narrow[i..=k].iter().map(|n| !n).collect();
                // a stub's narrow stretch is at least a few nodes long: one of a single node where a branch
                // leaves a track is a piece so short that KiCad's dangling-end test misreads it
                let mut fits = fits;
                if wide {
                    let raw = fits.clone();
                    for (i, &ok) in raw.iter().enumerate() {
                        if !ok {
                            for k in i.saturating_sub(3)..(i + 4).min(raw.len()) {
                                fits[k] = false;
                            }
                        }
                    }
                }
                let mut pts: Vec<Pt> = run.iter().zip(&fits).enumerate().map(|(q, (&(_, y, x), &ok))| ((self.f.wx(x as usize), self.f.wy(y as usize)), ok, q)).collect();
                // the piece from a pad's centre to the first node: along the pad's fence when the node is
                // a fence's end, else straight; at full width only where that is known to be clear
                let stub = |p: usize, node: (u8, u16, u16), at: (f64, f64), fits: bool| -> Vec<((f64, f64), bool)> {
                    let c = (self.sc.pads[p].x, self.sc.pads[p].y);
                    if let Some(Access { via: Some(e0), wide, .. }) = self.access_at(p, node.2, node.1) {
                        return vec![(c, wide), (e0, wide)];
                    }
                    let d = hypot(c.0 - at.0, c.1 - at.1);
                    if d <= 1e-6 {
                        return vec![];
                    }
                    // a node down the middle of a long pad: the track runs from the centre along the pad's
                    // true middle, in the pad's own copper, and turns or goes on where the node is
                    // (at the net's full width where that is no wider than the pad and the node took it;
                    // where the piece would stand too near a fixed thing, the edge or another net's pad,
                    // the track ends at the node, which is in the pad's copper already)
                    if let Some(Access { mid: Some(m), wide: full, .. }) = self.access_at(p, node.2, node.1) {
                        let clear = |half: f64| self.statics.track_clear(c, m, half, self.net_clr(net), 1 << node.0, net);
                        let ok = !wide || (fits && full && clear(w_nom / 2.0));
                        if !clear(w_min / 2.0) {
                            return vec![];
                        }
                        return vec![(c, ok), (m, ok)];
                    }
                    // a pad that stands in the edge's or another fixed thing's keep-clear zone (a switch at
                    // the board edge): the track ends at the node, which is in the pad's copper already
                    if !self.statics.track_clear(c, at, w_min / 2.0, self.net_clr(net), 1 << node.0, net) {
                        return vec![];
                    }
                    let m = (d / TICK).ceil() as Dist;
                    let cell = &self.f.cells[self.f.idx(node.0 as usize, node.1 as usize, node.2 as usize)];
                    // nor does the piece go on to the centre when that takes it too near another net's
                    // track: the node was clear, the centre is off the grid and up to 0.07 mm nearer
                    if ddist(cell, net) < (t_min as f64 - d.min(0.02) / TICK) as Dist + m {
                        return vec![];
                    }
                    let room = sdist(cell, net) >= t_nom.saturating_add(m) && ddist(cell, net) >= t_nom.saturating_add(m);
                    vec![(c, !wide || (fits && room))]
                };
                // each end on its true line where that is clear (`ends`), else as found: the stub, then
                // the nodes
                let grid: Vec<(f64, f64)> = pts.iter().map(|p| p.0).collect();
                let mut gone: Vec<(usize, (f64, f64))> = Vec::new();
                if i == 0 && from_pad.is_none() {
                    // the path starts on copper the net has already (an island of old copper): its first
                    // piece runs to that copper's own line where that is clear. (Where it is not, the
                    // track starts at the node, which stands in that copper: a node is within half a
                    // pitch of a track's middle and a pitch of a via's.)
                    if let Some(at) = self.copper_at(j, run[0]) {
                        match self.true_end(net, l as usize, &pts, &[(at, pts[0].1)]) {
                            Some((drawn, g)) => {
                                pts = drawn;
                                gone.extend(g);
                            }
                            None => rough = true,
                        }
                    }
                }
                if i == 0 {
                    if let Some(p) = from_pad {
                        let st = stub(p, run[0], pts[0].0, pts[0].1);
                        match self.true_end(net, l as usize, &pts, &st) {
                            Some((drawn, g)) => {
                                pts = drawn;
                                gone.extend(g);
                                ends.0 += 1;
                            }
                            None => {
                                rough |= !st.is_empty();
                                ends.1 += (!st.is_empty() && pts.len() > 1) as u32;
                                for (q, v) in st.into_iter().enumerate() {
                                    pts.insert(q, (v.0, v.1, NO_NODE));
                                }
                            }
                        }
                    }
                }
                if k == end_k {
                    // the far end: a pad's centre, or the track of the net that stands at the last node
                    let last = pts[pts.len() - 1];
                    let st = match to_pad {
                        Some(p) => stub(p, run[run.len() - 1], last.0, last.1),
                        None => self.copper_at(j, run[run.len() - 1]).map(|at| vec![(at, last.1)]).unwrap_or_default(),
                    };
                    let back: Vec<Pt> = pts.iter().rev().copied().collect();
                    match self.true_end(net, l as usize, &back, &st) {
                        Some((mut drawn, g)) => {
                            drawn.reverse();
                            pts = drawn;
                            gone.extend(g);
                            ends.0 += to_pad.is_some() as u32;
                        }
                        None => {
                            rough |= !st.is_empty();
                            ends.1 += (to_pad.is_some() && !st.is_empty() && pts.len() > 1) as u32;
                            if to_pad.is_some() {
                                for v in st.into_iter().rev() {
                                    pts.push((v.0, v.1, NO_NODE));
                                }
                            }
                        }
                    }
                }
                // a short piece across to a line off the grid, between two legs whose lines cross: the legs meet there
                self.meet_drawn(net, l as usize, &mut pts, &mut gone, w_nom, w_min);
                // the nodes whose copper is not on them now, for the paths that will end there
                for &(at, _, q) in &pts {
                    if q != NO_NODE && hypot(at.0 - grid[q].0, at.1 - grid[q].1) > 1e-9 {
                        moved.push((run[q], at));
                    }
                }
                for (q, at) in gone {
                    moved.push((run[q], at));
                }
                // (on a pad narrower than the net's track, at most the pad's width: wherever the ends were drawn)
                for q in pts.iter_mut() {
                    if necked(l as usize, q.0) {
                        q.1 = false;
                    }
                }
                // steps of one width into one polyline, straight runs merged
                let mut cur: Option<Track> = None;
                for s in 0..pts.len().saturating_sub(1) {
                    let (a, b) = (pts[s].0, pts[s + 1].0);
                    let width = if pts[s].1 && pts[s + 1].1 { w_nom } else { w_min };
                    let fresh = match &cur {
                        Some(t) => (t.width - width).abs() > 1e-9,
                        None => true,
                    };
                    if fresh {
                        if let Some(t) = cur.take() {
                            tracks.push(t);
                        }
                        cur = Some(Track { layer: l, width, pts: vec![a, b], arcs: Vec::new() });
                    } else if let Some(t) = cur.as_mut() {
                        let m = t.pts.len();
                        let (p, q) = (t.pts[m - 2], t.pts[m - 1]);
                        let cross = (q.0 - p.0) * (b.1 - q.1) - (q.1 - p.1) * (b.0 - q.0);
                        let dot = (q.0 - p.0) * (b.0 - q.0) + (q.1 - p.1) * (b.1 - q.1);
                        if cross.abs() < 1e-9 && dot > 0.0 {
                            t.pts[m - 1] = b;
                        } else {
                            t.pts.push(b);
                        }
                    }
                }
                if let Some(t) = cur.take() {
                    tracks.push(t);
                }
            }
            if k + 1 < path.len() {
                let (ll, y, x) = path[k];
                let here = (x, y);
                // a drop that ends on a pad of its net lays no via there
                let on_pad = k == end_k && to_pad.map_or(false, |p| !self.sc.pads[p].tht && self.pad_layers(p).contains(&(ll as usize)));
                if !on_pad && !self.net_vias[net as usize].contains(&here) && !self.net_tht[net as usize].contains(&here) && !vias.contains(&here) {
                    vias.push(here);
                } else if let Some(&o) = self.via_owner.get(&(net, x, y)) {
                    // the layer change borrows a via another job of the net laid: this job stands or
                    // falls with that one, wherever on the path the via is
                    if o != j && !self.deps[o].contains(&j) {
                        self.deps[o].push(j);
                    }
                }
            }
            i = k + 1;
        }

        // a path at its pad's width is that width wherever it is clear at it: once the nets have found
        // their ways (`redraw`), a piece drawn at the narrowest where the net's own width did not fit
        // is at the pad's width too where that fits, measured exactly
        if slim && self.settled {
            for t in tracks.iter_mut().filter(|t| t.width < w_nom - 1e-9) {
                if t.pts.windows(2).all(|s| self.piece_clear(s[0], s[1], w_nom / 2.0, net, t.layer as usize)) {
                    t.width = w_nom;
                }
            }
        }
        // nothing is drawn inside a pad's own copper past the track's entry
        let big: Vec<usize> = self.sc.nets[net as usize].pads.iter().copied().filter(|&p| self.holds_via(p)).collect();
        if !big.is_empty() {
            tracks.retain_mut(|t| self.enter_only(&big, t));
        }
        self.stand(j, &tracks);
        for &(x, y) in &vias {
            let (px, py) = (self.f.wx(x as usize), self.f.wy(y as usize));
            let small = self.via_is_small(net, x as usize, y as usize);
            let vr = if small { self.via_r_s } else { self.kind(net).r } + more;
            if small {
                self.jobs[j].small.push((x, y));
            }
            let id = self.f.add_obj(DynObj { kind: Kind::Via, net, job: j as u32, locked: false, layer: ALL_LAYERS, ax: px, ay: py, bx: px, by: py, r: vr, alive: true });
            self.jobs[j].objs.push(id);
            self.net_vias[net as usize].push((x, y));
            self.via_owner.insert((net, x, y), j);
            self.jobs[j].vias.push((x, y));
        }
        let tracks_narrow = tracks.iter().any(|t| t.width < w_nom - 1e-9);
        self.jobs[j].tracks.extend(tracks);
        self.jobs[j].moved.extend(moved);
        self.jobs[j].rough |= rough || tracks_narrow;
        self.jobs[j].ends = (self.jobs[j].ends.0 + ends.0, self.jobs[j].ends.1 + ends.1);
        self.jobs[j].paths.push((path.to_vec(), from_pad, to_pad));
        self.jobs[j].nodes += path.len();
        self.stats.lay_s += tc.elapsed().as_secs_f64();
    }
}
