//! Laying copper: a found path into tracks and vias, in the field and on its job.

use super::ends::{Pt, NO_NODE};
use super::{Access, Router, Track};
use crate::field::{ddist, sdist, Dist, DynObj, Kind, ALL_LAYERS, TICK};
use crate::geom::hypot;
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

    /// The widest a stub's narrow track may be drawn, from the width it has up to `most`: the most at which
    /// every piece of it keeps its clearance from fixed and routed copper, to a hundredth of a
    /// millimetre.
    fn widest(&self, net: u16, t: &Track, most: f64) -> f64 {
        let clear = |w: f64| t.pts.windows(2).all(|s| self.piece_clear(s[0], s[1], w / 2.0, net, t.layer as usize));
        if clear(most) {
            return most;
        }
        let (mut lo, mut hi) = (t.width, most);
        for _ in 0..8 {
            let mid = (lo + hi) / 2.0;
            if clear(mid) {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        ((lo * 100.0 + 1e-9).floor() / 100.0).max(t.width)
    }

    /// A stub's narrow track as wide as there is room for, up to the net's own width, and no wider than
    /// a pad of the net narrower than that which it stands on or within half that width of (the neck).
    pub(crate) fn widen(&self, net: u16, t: &mut Track) {
        let w_nom = self.sc.nets[net as usize].width;
        if t.width >= w_nom - 1e-9 {
            return;
        }
        let mut most = w_nom;
        for &p in &self.sc.nets[net as usize].pads {
            let pad = &self.sc.pads[p];
            if !pad.tht && self.pad_width(p) < most && self.pad_layers(p).contains(&(t.layer as usize)) && t.pts.iter().any(|q| pad.shape.dist(q.0, q.1) < super::neck(w_nom) - 1e-6) {
                most = self.pad_width(p);
            }
        }
        if most > t.width {
            t.width = self.widest(net, t, most);
        }
    }

    /// Lay a found path as copper for job j. `from_pad` / `to_pad`: the pads its ends stand on.
    pub(crate) fn commit(&mut self, j: usize, path: &[(u8, u16, u16)], from_pad: Option<usize>, to_pad: Option<usize>) {
        // a net that asks more clearance than the board keeps others that much further from its copper
        let more = self.more_clr(self.jobs[j].net);
        let tc = Instant::now();
        let net = self.jobs[j].net;
        let n = &self.sc.nets[net as usize];
        let w_min = self.w_min(net);
        let w_nom = n.width;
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
        let thin_shapes: Vec<(Vec<usize>, crate::geom::Shape, f64)> = thin_pads.iter().map(|&p| (self.pad_layers(p), self.sc.pads[p].shape.clone(), super::neck(w_nom) - 1e-6)).collect();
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
                    // (and no further than a stub goes, `stub`: a node narrow only by this, from which the
                    // piece would end past the stub's reach of every pad of the net on the layer, keeps
                    // the full width the search took it at)
                    let reach = self.cfg.stub_mm + 1e-9;
                    let near = |q: usize| {
                        let (x, y) = (self.f.wx(run[q].2 as usize), self.f.wy(run[q].1 as usize));
                        n.pads.iter().any(|&p| {
                            let s = &self.sc.pads[p].shape;
                            let b = s.bbox();
                            x >= b.0 - reach && x <= b.2 + reach && y >= b.1 - reach && y <= b.3 + reach && s.dist(x, y) <= reach && self.pad_layers(p).contains(&(l as usize))
                        })
                    };
                    loop {
                        // (where the piece ends, were this its last narrow node on a side: on the full-width
                        // node next to it, or on the node itself at an end of the run)
                        let far: Vec<usize> = (0..fits.len()).filter(|&q| {
                            raw[q] && !fits[q] && {
                                let before = if q == 0 { Some(q) } else { Some(q - 1).filter(|&e| fits[e]) };
                                let after = if q + 1 == fits.len() { Some(q) } else { Some(q + 1).filter(|&e| fits[e]) };
                                before.into_iter().chain(after).any(|e| !near(e))
                            }
                        }).collect();
                        if far.is_empty() {
                            break;
                        }
                        for q in far {
                            fits[q] = true;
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
                // (a full-width piece between two narrow ones that is shorter than it is wide is narrow too: a
                // path that runs back beside its own narrow pads is one narrow run, not narrow and wide
                // by turns)
                let mut q = 0;
                while q < pts.len() {
                    if !pts[q].1 {
                        q += 1;
                        continue;
                    }
                    let mut e = q;
                    while e + 1 < pts.len() && pts[e + 1].1 {
                        e += 1;
                    }
                    let len: f64 = (q.saturating_sub(1)..(e + 1).min(pts.len() - 1)).map(|s| hypot(pts[s].0 .0 - pts[s + 1].0 .0, pts[s].0 .1 - pts[s + 1].0 .1)).sum();
                    if wide && q > 0 && e + 1 < pts.len() && len < 2.0 * super::neck(w_nom) {
                        for p in pts[q..=e].iter_mut() {
                            p.1 = false;
                        }
                    }
                    q = e + 1;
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

        // a stub is as wide as there is room for: once the nets have found their ways (`redraw`), each
        // narrow piece is widened to the most that is clear of what stands beside it, measured
        // exactly, up to the net's own width. (While they are finding them a stub is drawn at its
        // narrowest: what it does not take, another net may need.)
        if wide && self.settled {
            for t in tracks.iter_mut() {
                self.widen(net, t);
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
