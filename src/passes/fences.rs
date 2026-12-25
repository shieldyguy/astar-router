//! Fences and fan lanes: the way out of a fine-pitch pad.

use crate::field::{Kind, TICK};
use crate::geom::{hypot, Shape};
use super::{Pass, Step};
use crate::route::{Access, Router, StaticObj};
use crate::search::{Price, DX, DY};
use std::collections::{HashMap, HashSet};

pub const PASS: Pass = Pass {
    name: "fences",
    about: "a pad too narrow for the grid gets an exact stub along its centre line; the lane in front of it costs other nets a toll, and no foreign via may stand in its mouth; a side of it that is free is found for the last lay",
    step: Step::Plan(Router::build_fences),
};

impl Router {
    /// Fences: a narrow pad (a fine-pitch pin) cannot be left on the grid, because a track a few hundredths
    /// off its centre line is too near the next pin. So each one gets a short track laid exactly on its
    /// centre line, out of the pad's end and onto a grid node: one away from the part, as long as there is
    /// room for, and a short one towards it. They are part of the fixed copper of their net from the
    /// start, so every other net keeps its distance and no via lands in a pin's way out; the pad's track
    /// starts at a fence's far end, and only the fence it uses is drawn. A side of such a pad that is free
    /// (the outer side of the pin at a row's end) is found here for the last lay, the one search that
    /// has it open (below, the sides).
    pub(crate) fn build_fences(&mut self) {
        let pitch = self.cfg.pitch;
        let np = self.sc.pads.len();
        // (pad, where it leaves the pad, its end node, its heading, half its width)
        let mut made: Vec<(usize, (f64, f64), (usize, usize), u8, f64)> = Vec::new();
        // outward fences: (net, layer, end point, direction)
        let mut lanes: Vec<(u16, usize, (f64, f64), (f64, f64), f64)> = Vec::new();
        // (the pad each lane is of)
        let mut lane_pad: Vec<usize> = Vec::new();
        // the pads that got a fence: the way out of their part along their length, and half their width;
        // and those with a fence that way
        let mut axes: HashMap<usize, (f64, f64, f64)> = HashMap::new();
        let mut has_out: HashSet<usize> = HashSet::new();
        for outward in [true, false] {
            for pi in 0..np {
                let pad = &self.sc.pads[pi];
                if pad.net == 0 || pad.tht || self.sc.nets[pad.net as usize].pads.len() < 2 {
                    continue;
                }
                // the pad's long axis and half sizes
                let (ux, uy, half_len, half_short) = match &pad.shape {
                    Shape::Poly { pts, r } if pts.len() == 4 => {
                        let e0 = (pts[1].0 - pts[0].0, pts[1].1 - pts[0].1);
                        let e1 = (pts[2].0 - pts[1].0, pts[2].1 - pts[1].1);
                        let (l0, l1) = (hypot(e0.0, e0.1), hypot(e1.0, e1.1));
                        if l0 < 1e-9 || l1 < 1e-9 {
                            continue;
                        }
                        if l0 >= l1 {
                            (e0.0 / l0, e0.1 / l0, l0 / 2.0 + r, l1 / 2.0 + r)
                        } else {
                            (e1.0 / l1, e1.1 / l1, l1 / 2.0 + r, l0 / 2.0 + r)
                        }
                    }
                    Shape::Capsule { ax, ay, bx, by, r } => {
                        let l = hypot(bx - ax, by - ay);
                        if l < 1e-6 {
                            continue;
                        }
                        ((bx - ax) / l, (by - ay) / l, l / 2.0 + r, *r)
                    }
                    _ => continue,
                };
                let net = pad.net;
                let clr = self.net_clr(net);
                // the net's own width where that stands clear, else the narrowest it may be drawn
                let (w_nom, w_min) = (self.sc.nets[net as usize].width, self.w_min(net));
                let widths: &[f64] = if w_nom > w_min + 1e-9 { &[w_nom, w_min] } else { &[w_min] };
                // narrow: a track on the nearest grid line could stand too near what hugs this pad
                let t_mm = self.t_min(net) as f64 * TICK;
                if half_short >= t_mm + pitch * 0.71 - clr || half_len < 1.3 * half_short {
                    continue;
                }
                let lmask = if pad.back { 1u32 << (self.f.nl - 1) } else { 1 };
                let c = (pad.x, pad.y);
                let away = ux * (pad.x - pad.fx) + uy * (pad.y - pad.fy);
                let sgn = if (away >= 0.0) == outward { 1.0 } else { -1.0 };
                let lens: &[f64] = if outward { &[1.0, 0.6, 0.25] } else { &[0.25] };
                // A pad whose copper is in its net's plane already (tied to a pad that is down,
                // `passes::ties`) has no way out to keep: no fence is laid away from its part, so the pins
                // beside it keep clear of the pad and not of a track that will never be drawn. A track of
                // its net that ends on it stands on its outer end (below).
                let down = self.sc.nets[net as usize].plane.map_or(false, |pl| self.old.of_pad.get(&pi).map_or(false, |&k| self.old.isles[k].layers & (1 << pl) != 0));
                if outward && down {
                    continue;
                }
                for (&w, &k) in widths.iter().flat_map(|w| lens.iter().map(move |k| (w, k))) {
                    let half = w / 2.0;
                    let ext = (self.cfg.fence_mm * k).max(1.5 * pitch);
                    // the fence keeps to the centre line until it is clear of the pad's end, then steps
                    // over to the grid: a step begun at the pad's very edge leaves a sliver beside it
                    let straight = half_len + (ext - 0.1).clamp(0.0, 0.1);
                    let e0 = (c.0 + sgn * ux * straight, c.1 + sgn * uy * straight);
                    let q = (c.0 + sgn * ux * (half_len + ext), c.1 + sgn * uy * (half_len + ext));
                    let (gx, gy) = self.f.node_near(q.0, q.1);
                    let g = (self.f.wx(gx), self.f.wy(gy));
                    if !self.statics.track_clear(c, e0, half, clr, lmask, net) || !self.statics.track_clear(e0, g, half, clr, lmask, net) {
                        continue;
                    }
                    for (a, b) in [(c, e0), (e0, g)] {
                        self.statics.add(StaticObj::fixed(Kind::Fence, Shape::Capsule { ax: a.0, ay: a.1, bx: b.0, by: b.1, r: half }, lmask, net, 0.0));
                    }
                    // the fence's heading, as the nearest of the eight compass steps
                    let head = (0..8).max_by(|&a, &b| {
                        let da = (DX[a] as f64 * sgn * ux + DY[a] as f64 * sgn * uy) / hypot(DX[a] as f64, DY[a] as f64);
                        let db = (DX[b] as f64 * sgn * ux + DY[b] as f64 * sgn * uy) / hypot(DX[b] as f64, DY[b] as f64);
                        da.partial_cmp(&db).unwrap()
                    });
                    made.push((pi, e0, (gx, gy), head.unwrap_or(0) as u8, half));
                    let o = if outward { sgn } else { -sgn };
                    axes.insert(pi, (o * ux, o * uy, half_short));
                    if outward {
                        has_out.insert(pi);
                    }
                    // A lane is the way out of a conductor that still has to get out. A pad whose copper is
                    // in its net's plane already (tied to a pad that is down, `passes::ties`) has none to
                    // keep: its fence is where a track of its net may stand on it, and it holds no lane and
                    // no mouth against the pins beside it. (A net with a pour: below, when every fence stands)
                    if outward && !down {
                        lanes.push((net, if pad.back { self.f.nl - 1 } else { 0 }, g, (sgn * ux, sgn * uy), half));
                        lane_pad.push(pi);
                    }
                    break;
                }
            }
        }
        // The same for a net with a pour: its fill is the copper it goes down into, and a pad whose island
        // of old copper lies in that fill is down already
        let mut fills: HashMap<u16, Option<crate::route::fill::Pour>> = HashMap::new();
        let mut keep = vec![true; lanes.len()];
        for (i, &(net, ..)) in lanes.iter().enumerate() {
            if self.sc.nets[net as usize].plane.is_some() {
                continue;
            }
            let Some(&k) = self.old.of_pad.get(&lane_pad[i]) else { continue };
            if let Some(pm) = fills.entry(net).or_insert_with(|| self.pour_now(net)) {
                keep[i] = !self.old.isles[k].nodes.iter().chain(self.old.isles[k].through.iter()).any(|&(l, y, x)| pm.comp[self.f.idx(l as usize, y as usize, x as usize)] != 0);
            }
        }
        let mut kept = keep.iter();
        lanes.retain(|_| *kept.next().unwrap());
        let mut fenced = vec![false; np];
        for &(pi, e0, (gx, gy), _, half) in &made {
            let pad = &self.sc.pads[pi];
            let lmask = if pad.back { 1u32 << (self.f.nl - 1) } else { 1 };
            let g = (self.f.wx(gx), self.f.wy(gy));
            for (a, b) in [((pad.x, pad.y), e0), (e0, g)] {
                self.f.stamp_static(&Shape::Capsule { ax: a.0, ay: a.1, bx: b.0, by: b.1, r: half }, lmask, pad.net, 0.0, Kind::Fence);
            }
            if !fenced[pi] {
                fenced[pi] = true;
                self.acc[pi].clear();
            }
            let wide = half > self.w_min(self.sc.pads[pi].net) / 2.0 + 1e-9;
            self.acc[pi].push(Access { x: gx as u16, y: gy as u16, via: Some(e0), wide, mid: None });
        }
        // A pad whose fence away from its part did not fit has only the end toward its part to be met at,
        // and a track from outside the part would have to go round the pad, or through it, to come in
        // from behind. Its outer end is stood on instead, as a long pad's end is (`passes::exits`): at the
        // last node of its middle line where a track of its net may stand, half a node inside the copper,
        // and from there the track runs down the middle to the centre in the pad's own copper
        // (`Access::mid`). (the pad, how far out along its length that node stands)
        let mut outer: Vec<(usize, f64)> = Vec::new();
        for pi in (0..np).filter(|pi| fenced[*pi] && !has_out.contains(pi)) {
            let (ox, oy, half_short) = axes[&pi];
            let pad = &self.sc.pads[pi];
            let (net, l) = (pad.net, if pad.back { self.f.nl - 1 } else { 0 });
            if self.w_min(net) > 2.0 * half_short + 1e-9 {
                continue;
            }
            let band = if half_short >= 0.6 { half_short * 0.5 } else { pitch * 0.5 + 1e-6 };
            let b = pad.shape.bbox();
            let ((x0, y0), (x1, y1)) = (self.f.node_near(b.0, b.1), self.f.node_near(b.2, b.3));
            let mut on: Vec<(f64, usize, usize)> = Vec::new();
            for y in y0..=y1 {
                for x in x0..=x1 {
                    let c = &self.f.cells[self.f.idx(l, y, x)];
                    let (px, py) = (self.f.wx(x), self.f.wy(y));
                    if c.sn1 != net || c.sd1 != 0 || pad.shape.dist(px, py) > 0.011 {
                        continue;
                    }
                    let (t, off) = ((px - pad.x) * ox + (py - pad.y) * oy, (-(px - pad.x) * oy + (py - pad.y) * ox).abs());
                    if t > 1e-6 && off <= band && pad.shape.depth(px, py) >= pitch * 0.5 && self.sroom(self.f.idx(l, y, x), net) >= self.t_min(net) {
                        on.push((t, x, y));
                    }
                }
            }
            let far = on.iter().fold(0.0f64, |m, n| m.max(n.0));
            let full = self.sc.nets[net as usize].width <= 2.0 * half_short + 1e-9;
            for &(t, x, y) in on.iter().filter(|n| n.0 >= far - 1e-6) {
                self.acc[pi].push(Access { x: x as u16, y: y as u16, via: None, wide: full, mid: Some((pad.x + t * ox, pad.y + t * oy)) });
            }
            if !on.is_empty() {
                outer.push((pi, far));
            }
        }
        // The sides. A pad with fences is left along its length because the next pin stands too near for
        // a track off its centre line. The pin at a row's end has no next pin on its outer side, and what
        // lies straight off that side is nearer across it than out by an end and back round the corner.
        // So a side that is free has a node too: the last node the pad's copper has on that side, level
        // with the centre, where the net's narrowest track stands clear of the fixed copper from the
        // pad's centre to the second node outside (a track across the side stands straight on both: the
        // search, `Costs::sides`). Between two pins of a fine row none does, at the row's end one does,
        // and nothing asks which pads stand beside. From the node the track goes on to the centre as
        // from any node of a pad (`route::lay`), so only where the net's narrowest track is no wider than
        // the pad; and a side is crossed square on, so only where the pad's length lies along one of the
        // eight headings. The node is found here and kept apart (`Router::side_acc`), and nothing else
        // is told of it: a way out by a pin's side runs where its neighbour's way out may have to, so no
        // search of the rounds or the mending is given it, and the last lay, which keeps a way on no
        // board but a whole one, has it open while it searches (`route::last`).
        for pi in (0..np).filter(|pi| fenced[*pi]) {
            let (ox, oy, half_short) = axes[&pi];
            let pad = &self.sc.pads[pi];
            let (net, l) = (pad.net, if pad.back { self.f.nl - 1 } else { 0 });
            let w_low = self.w_min(net);
            if w_low > 2.0 * half_short + 1e-9 {
                continue;
            }
            let Some(h) = (0..8).find(|&h| (DX[h] as f64 * ox + DY[h] as f64 * oy) / hypot(DX[h] as f64, DY[h] as f64) > 0.985) else { continue };
            let inside = |x: i64, y: i64| {
                x >= 0 && y >= 0 && (x as usize) < self.f.w && (y as usize) < self.f.h && {
                    let c = &self.f.cells[self.f.idx(l, y as usize, x as usize)];
                    c.sn1 == net && c.sd1 == 0 && pad.shape.dist(self.f.wx(x as usize), self.f.wy(y as usize)) <= 0.011
                }
            };
            let mut found: Vec<(usize, usize, u8)> = Vec::new();
            for a in [(h + 2) & 7, (h + 6) & 7] {
                let (x, y) = self.f.node_near(pad.x, pad.y);
                let (mut x, mut y) = (x as i64, y as i64);
                if !inside(x, y) {
                    continue;
                }
                while inside(x + DX[a] as i64, y + DY[a] as i64) {
                    x += DX[a] as i64;
                    y += DY[a] as i64;
                }
                let (qx, qy) = (x + 2 * DX[a] as i64, y + 2 * DY[a] as i64);
                if qx < 0 || qy < 0 || qx as usize >= self.f.w || qy as usize >= self.f.h {
                    continue;
                }
                let out = (self.f.wx(qx as usize), self.f.wy(qy as usize));
                if self.statics.track_clear((pad.x, pad.y), out, w_low / 2.0, self.net_clr(net), 1u32 << l, net) {
                    found.push((x as usize, y as usize, a as u8));
                }
            }
            for (x, y, a) in found {
                if self.acc[pi].iter().any(|n| n.x as usize == x && n.y as usize == y) {
                    continue;
                }
                self.side_acc.push((pi, Access { x: x as u16, y: y as u16, via: None, wide: false, mid: None }, self.f.idx(l, y, x) as u32, a));
            }
        }
        // a fence's end node was checked exactly, so the grid's coarser reading must not close it
        for &(pi, _, (gx, gy), head, half) in &made {
            let pad = &self.sc.pads[pi];
            let l = if pad.back { self.f.nl - 1 } else { 0 };
            let t = if half > self.w_min(pad.net) / 2.0 + 1e-9 { self.t_nom(pad.net) } else { self.t_min(pad.net) };
            let i = self.f.idx(l, gy, gx);
            let c = &mut self.f.cells[i];
            if c.sn1 == pad.net && c.sd2 < t {
                c.sd2 = t;
            }
            if c.sn1 == pad.net {
                c.fdir = head;
            }
        }
        // The copper of a pad that has fences is where a track of its net starts or ends, and nothing runs
        // through it: a track meets the pad at a fence's end, on the pad's axis, and never crosses the pad
        // to come in by its far end (the search: `Costs::fenced`). That copper is the pad's own and each
        // fence's as far as its end node: the round end beyond the node is the way onto it. At an outer
        // end stood on above, the pad's own as far as that node: what lies level with it and beyond is
        // the way onto it
        self.costs.fenced = vec![0; self.f.cells.len() / 64 + 1];
        for &(pi, e0, (gx, gy), _, half) in &made {
            let pad = &self.sc.pads[pi];
            let l = if pad.back { self.f.nl - 1 } else { 0 };
            let (c, g) = ((pad.x, pad.y), (self.f.wx(gx), self.f.wy(gy)));
            // (how far along the pad's centre line, from its centre, the fence's end node stands)
            let d = hypot(e0.0 - c.0, e0.1 - c.1);
            let u = ((e0.0 - c.0) / d, (e0.1 - c.1) / d);
            let end = (g.0 - c.0) * u.0 + (g.1 - c.1) * u.1;
            let run = [Shape::Capsule { ax: c.0, ay: c.1, bx: e0.0, by: e0.1, r: half }, Shape::Capsule { ax: e0.0, ay: e0.1, bx: g.0, by: g.1, r: half }];
            let mut b = pad.shape.bbox();
            for s in &run {
                let sb = s.bbox();
                b = (b.0.min(sb.0), b.1.min(sb.1), b.2.max(sb.2), b.3.max(sb.3));
            }
            let ((x0, y0), (x1, y1)) = (self.f.node_near(b.0, b.1), self.f.node_near(b.2, b.3));
            for y in y0..=y1 {
                for x in x0..=x1 {
                    let (px, py) = (self.f.wx(x), self.f.wy(y));
                    let i = self.f.idx(l, y, x);
                    let cell = &self.f.cells[i];
                    if cell.sn1 != pad.net || cell.sd1 != 0 {
                        continue;
                    }
                    let along = (px - c.0) * u.0 + (py - c.1) * u.1;
                    if pad.shape.dist(px, py) <= 0.0 || (along < end - pitch * 0.5 && run.iter().any(|s| s.dist(px, py) <= 0.0)) {
                        self.costs.fenced[i >> 6] |= 1 << (i & 63);
                    }
                }
            }
        }
        for &(pi, _, (gx, gy), _, _) in &made {
            let i = self.f.idx(if self.sc.pads[pi].back { self.f.nl - 1 } else { 0 }, gy, gx);
            self.costs.fenced[i >> 6] &= !(1 << (i & 63));
        }
        for &(pi, far) in &outer {
            let (ox, oy, _) = axes[&pi];
            let pad = &self.sc.pads[pi];
            let l = if pad.back { self.f.nl - 1 } else { 0 };
            let b = pad.shape.bbox();
            let ((x0, y0), (x1, y1)) = (self.f.node_near(b.0, b.1), self.f.node_near(b.2, b.3));
            for y in y0..=y1 {
                for x in x0..=x1 {
                    if (self.f.wx(x) - pad.x) * ox + (self.f.wy(y) - pad.y) * oy >= far - 1e-6 {
                        let i = self.f.idx(l, y, x);
                        self.costs.fenced[i >> 6] &= !(1 << (i & 63));
                    }
                }
            }
        }
        self.stats.fences = made.len();
        self.build_fronts();
        // fan lanes: the way out in front of each outward fence. Another net pays to run through it (the
        // cost term "lane"), and no via of another net may stand in its mouth, where it would shut the
        // pin in; where two mouths overlap, a via of either net costs more (the cost term "mouth").
        let p = self.f.pitch;
        let lane = self.costs.term("lane");
        let mouth_term = self.costs.term("mouth");
        self.costs.terms[mouth_term.0 as usize].via_shared = (self.cfg.mouth_mm * 1000.0) as u32;
        let toll = Price::per_width((self.cfg.lane_toll * 1000.0 * p) as u32);
        // a node in two lanes is the first one's
        let mut in_lane: HashSet<usize> = HashSet::new();
        for &(net, l, g, u, half) in &lanes {
            let reach = self.cfg.lane_mm;
            let end = (g.0 + u.0 * reach, g.1 + u.1 * reach);
            let (x0, y0) = self.f.node_near(g.0.min(end.0) - 1.0, g.1.min(end.1) - 1.0);
            let (x1, y1) = self.f.node_near(g.0.max(end.0) + 1.0, g.1.max(end.1) + 1.0);
            let mouth = self.kind(net).size / 2.0 + self.net_clr(net) + half + 0.01;
            let mouth_end = (g.0 + u.0 * 0.5, g.1 + u.1 * 0.5);
            for y in y0..=y1 {
                for x in x0..=x1 {
                    let (px, py) = (self.f.wx(x), self.f.wy(y));
                    if crate::geom::seg_dist2(px, py, g.0, g.1, end.0, end.1).sqrt() <= p * 1.05 {
                        let i = self.f.idx(l, y, x);
                        if in_lane.insert(i) {
                            self.costs.charge(&mut self.f, lane, i, net, toll);
                        }
                    }
                    if crate::geom::seg_dist2(px, py, g.0, g.1, mouth_end.0, mouth_end.1).sqrt() < mouth {
                        self.costs.reserve_via(mouth_term, y * self.f.w + x, net);
                    }
                }
            }
        }
        if self.cfg.verbose {
            // a pad none of whose access nodes has a free neighbour cannot be left at all
            for pi in 0..np {
                let pad = &self.sc.pads[pi];
                if self.acc[pi].is_empty() || pad.tht {
                    continue;
                }
                let l = if pad.back { self.f.nl - 1 } else { 0 };
                let t = self.t_min(pad.net);
                let mut free = 0;
                for a in &self.acc[pi] {
                    for d in 0..8 {
                        let (nx, ny) = (a.x as i32 + crate::search::DX[d], a.y as i32 + crate::search::DY[d]);
                        if nx < 0 || ny < 0 || nx >= self.f.w as i32 || ny >= self.f.h as i32 {
                            continue;
                        }
                        if self.sroom(self.f.idx(l, ny as usize, nx as usize), pad.net) >= t {
                            free += 1;
                        }
                    }
                }
                if free == 0 {
                    eprintln!("  shut in by fixed copper: {}.{} [{}] ({} access nodes, fence: {})", pad.ref_, pad.num, self.sc.nets[pad.net as usize].name, self.acc[pi].len(), fenced[pi]);
                    if fenced[pi] && std::env::var("ASTAR_DEBUG").is_ok() {
                        for a in &self.acc[pi] {
                            eprint!("    node ({:.2}, {:.2}) t={}:", self.f.wx(a.x as usize), self.f.wy(a.y as usize), t);
                            for d in 0..8 {
                                let (nx, ny) = (a.x as i32 + crate::search::DX[d], a.y as i32 + crate::search::DY[d]);
                                let c = &self.f.cells[self.f.idx(l, ny as usize, nx as usize)];
                                eprint!(" [{},{}: sd1={} sn1={} sd2={}]", crate::search::DX[d], crate::search::DY[d], c.sd1, c.sn1, c.sd2);
                            }
                            eprintln!();
                        }
                    }
                }
            }
        }
    }

    /// Fronts: a track wider than a fine-pitch pad never stands in front of that pad's end, in the pad's
    /// own width carried straight out as far as a via of the pad's net needs there (clearance, via,
    /// clearance), unless it starts or ends on that pad. Whatever the net, the pad's own included, and
    /// whether or not the pad still has to get out: a bar in the search (`search::Front`), not a price.
    /// A fine-pitch pad is one that would get fences: too narrow for a track on the grid beside it.
    fn build_fronts(&mut self) {
        let pitch = self.cfg.pitch;
        // (the widest track the board draws: no node further off than that one's reach is in a front)
        let half_max = self.sc.nets.iter().map(|n| n.width).fold(0.0f64, f64::max) / 2.0;
        let (mut at, mut home): (Vec<(u32, u32)>, Vec<(u32, u32)>) = (Vec::new(), Vec::new());
        let mut fronts: Vec<crate::search::Front> = Vec::new();
        for pi in 0..self.sc.pads.len() {
            let pad = &self.sc.pads[pi];
            if pad.tht {
                continue;
            }
            let (ux, uy, half_len, half_short) = match &pad.shape {
                Shape::Poly { pts, r } if pts.len() == 4 => {
                    let e0 = (pts[1].0 - pts[0].0, pts[1].1 - pts[0].1);
                    let e1 = (pts[2].0 - pts[1].0, pts[2].1 - pts[1].1);
                    let (l0, l1) = (hypot(e0.0, e0.1), hypot(e1.0, e1.1));
                    if l0 < 1e-9 || l1 < 1e-9 {
                        continue;
                    }
                    if l0 >= l1 {
                        (e0.0 / l0, e0.1 / l0, l0 / 2.0 + r, l1 / 2.0 + r)
                    } else {
                        (e1.0 / l1, e1.1 / l1, l1 / 2.0 + r, l0 / 2.0 + r)
                    }
                }
                Shape::Capsule { ax, ay, bx, by, r } => {
                    let l = hypot(bx - ax, by - ay);
                    if l < 1e-6 {
                        continue;
                    }
                    ((bx - ax) / l, (by - ay) / l, l / 2.0 + r, *r)
                }
                _ => continue,
            };
            let net = pad.net;
            let clr = self.net_clr(net);
            let t_mm = self.t_min(net) as f64 * TICK;
            if half_short >= t_mm + pitch * 0.71 - clr || half_len < 1.3 * half_short || half_short >= half_max - 1e-9 {
                continue;
            }
            let sgn = if ux * (pad.x - pad.fx) + uy * (pad.y - pad.fy) >= 0.0 { 1.0 } else { -1.0 };
            let (out, l) = ((sgn * ux, sgn * uy), if pad.back { self.f.nl - 1 } else { 0 });
            let end = (pad.x + out.0 * half_len, pad.y + out.1 * half_len);
            let depth = 2.0 * clr + self.kind(net).size;
            let k = fronts.len() as u32;
            let far = (end.0 + out.0 * (depth + half_max), end.1 + out.1 * (depth + half_max));
            let m = half_short + half_max + pitch;
            let (x0, y0) = self.f.node_near(end.0.min(far.0) - m, end.1.min(far.1) - m);
            let (x1, y1) = self.f.node_near(end.0.max(far.0) + m, end.1.max(far.1) + m);
            for y in y0..=y1 {
                for x in x0..=x1 {
                    let (dx, dy) = (self.f.wx(x) - end.0, self.f.wy(y) - end.1);
                    let (a, o) = (dx * out.0 + dy * out.1, (dy * out.0 - dx * out.1).abs());
                    if a > -1e-9 && a < depth + half_max && o < half_short + half_max {
                        at.push((self.f.idx(l, y, x) as u32, k));
                    }
                }
            }
            // where a track that starts or ends on the pad stands: the pad's copper and its access nodes
            let b = pad.shape.bbox();
            let ((x0, y0), (x1, y1)) = (self.f.node_near(b.0, b.1), self.f.node_near(b.2, b.3));
            let mut own: Vec<u32> = Vec::new();
            for y in y0..=y1 {
                for x in x0..=x1 {
                    if pad.shape.dist(self.f.wx(x), self.f.wy(y)) <= 0.011 {
                        own.push(self.f.idx(l, y, x) as u32);
                    }
                }
            }
            own.extend(self.acc[pi].iter().map(|a| self.f.idx(l, a.y as usize, a.x as usize) as u32));
            own.sort_unstable();
            own.dedup();
            home.extend(own.iter().map(|&i| (i, k)));
            fronts.push(crate::search::Front { end, out, half: half_short, depth, home: own, stands: Vec::new() });
        }
        at.sort_unstable();
        home.sort_unstable();
        home.dedup();
        let mut bits = vec![0u64; self.f.cells.len() / 64 + 1];
        for &(i, _) in &at {
            bits[i as usize >> 6] |= 1 << (i & 63);
        }
        self.costs.fronts = fronts;
        self.costs.front_at = at;
        self.costs.front_home = home;
        self.costs.in_front = bits;
        // copper the board came with that stands in a front already: its net goes on from it
        let mut stands: Vec<(u32, u16)> = Vec::new();
        for isle in self.old.isles.iter().filter(|i| i.copper) {
            let half = self.sc.nets[isle.net as usize].width / 2.0;
            for &(l, y, x) in &isle.nodes {
                let i = self.f.idx(l as usize, y as usize, x as usize);
                if self.costs.in_front.get(i >> 6).map_or(false, |w| w & (1 << (i & 63)) != 0) {
                    stands.extend(self.costs.fronts_at(i, self.f.wx(x as usize), self.f.wy(y as usize), half).map(|k| (k, isle.net)));
                }
            }
        }
        stands.sort_unstable();
        stands.dedup();
        for (k, net) in stands {
            self.costs.fronts[k as usize].stands.push(net);
        }
    }
}
