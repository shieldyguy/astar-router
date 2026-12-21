//! Exits: a pad is left by its front or its back.

use super::{Pass, Step};
use crate::field::sdist;
use crate::geom::{hypot, Shape};
use crate::route::access::Access;
use crate::route::Router;
use crate::search::{DX, DY, LEVEL};
use std::collections::HashMap;

pub const PASS: Pass = Pass {
    name: "exits",
    about: "a long pad is left along its length, down its middle, toward the inside of its part or away from it, where that is as good a way; a track that crosses the pad's side pays a little",
    step: Step::Plan(Router::build_exits),
};

impl Router {
    /// Exits: a track leaves a long pad (and arrives at one) along the pad's length, down its middle:
    /// toward the inside of its part or away from it. Any other crossing of the pad's edge costs
    /// `Cfg::exit_mm` (the search: `Costs::exits`): little, so that the end is taken where it is as good
    /// a way and the side wherever the side is shorter. A net that lies straight off a pad's side goes
    /// straight to it, between its part's pins too; what keeps it clear of them is the field, not this
    /// price. (At a price that outweighed the way round, such a net left by the pad's end and came back.)
    /// A pad has a front and a back when it is at least 1.3
    /// times as long as it is wide and its length points out of its part, read off where the pad lies
    /// among the part's pads: a pin on a chip's side and a pad in a connector's row have; a square pad,
    /// a tab that lies across its part, and the two pads of a wide capacitor (longer across the part than
    /// along it) have not. A pad with a fence has its way out already; a through-hole pad has no front.
    /// Such a pad is stood on in three places: its centre, and the last node at each end of its middle
    /// line where a track of its net may stand (`Access::mid`). A track that starts or ends on an end
    /// node goes on to the centre down the middle, in the pad's own copper (`route::lay`), and a search
    /// is aimed at whichever of the three is nearest where it starts: one point, so a greedy search has
    /// no flat stretch of estimate to put its last bend off along and come in by the far end. A path
    /// ends on an end node along the pad or at 45 degrees, never square on (`Costs::lands`), and inside
    /// the pad's copper it runs down the middle or straight across, with no bend (`Costs::axis`): a
    /// track crosses the side only at the centre, straight to it.
    pub(crate) fn build_exits(&mut self) {
        let pitch = self.f.pitch;
        let mut of: HashMap<&str, Vec<usize>> = HashMap::new();
        for (pi, p) in self.sc.pads.iter().enumerate() {
            of.entry(p.ref_.as_str()).or_default().push(pi);
        }
        let mut exits: HashMap<u32, u8> = HashMap::new();
        // the nodes down a pad's middle where a track of its net may stand, with how far along from the
        // centre each is: the outermost at each end are kept
        let mut starts: Vec<(usize, u16, u16, (f64, f64), bool, f64, u32, u8)> = Vec::new();
        let mut lands: HashMap<u32, u8> = HashMap::new();
        let mut axis: HashMap<u32, u8> = HashMap::new();
        // the pads with a fence at one end only (the pad, its axis)
        let mut half_fenced: Vec<(usize, f64, f64)> = Vec::new();
        for (pi, pad) in self.sc.pads.iter().enumerate() {
            if pad.net == 0 || pad.tht || self.sc.nets[pad.net as usize].pads.len() < 2 {
                continue;
            }
            // the pad's long axis, and half its length and half its width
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
            // A pad with fences has its ways out already, at the fences' ends (`passes::fences`). One whose
            // fence away from its part did not fit has only the end toward the part to be met at, and
            // a track from outside goes round the pad, or through it, to come in from behind: its outer
            // end is stood on as any long pad's is
            let away = if ux * (pad.x - pad.fx) + uy * (pad.y - pad.fy) >= 0.0 { 1.0 } else { -1.0 };
            let fence_at = |sgn: f64| self.acc[pi].iter().filter_map(|a| a.via).any(|e| ((e.0 - pad.x) * ux + (e.1 - pad.y) * uy) * sgn > 0.0);
            let fenced = (fence_at(1.0), fence_at(-1.0));
            if fence_at(away) {
                continue;
            }
            // how far out the pad lies among its part's pads, along each of its axes: 0 in the middle,
            // 1 on the outermost row (a single row is its own outermost)
            let (mut lo, mut hi) = ((0.0f64, 0.0f64), (0.0f64, 0.0f64));
            let mates = &of[pad.ref_.as_str()];
            for &qi in mates {
                let q = &self.sc.pads[qi];
                let (dx, dy) = (q.x - pad.x, q.y - pad.y);
                let (a, b) = (dx * ux + dy * uy, -dx * uy + dy * ux);
                lo = (lo.0.min(a), lo.1.min(b));
                hi = (hi.0.max(a), hi.1.max(b));
            }
            let out = |lo: f64, hi: f64| if hi - lo > 1e-6 { ((lo + hi) / 2.0).abs() / ((hi - lo) / 2.0) } else { 1.0 };
            let (along, across) = (out(lo.0, hi.0), out(lo.1, hi.1));
            // the two pads of a part that face each other along their long sides have the part between them
            let facing = mates.len() == 2 && (hi.1 - lo.1) > (hi.0 - lo.0);
            if half_len < 1.3 * half_short || across > along + 0.1 || facing {
                continue;
            }
            let (ax, ay, half_across) = (ux, uy, half_short);
            if fenced.0 || fenced.1 {
                half_fenced.push((pi, ux, uy));
            }
            // the axis as one of the eight headings; a pad turned to none of them has no exit to prefer
            let Some(h) = (0..8).find(|&h| (DX[h] as f64 * ax + DY[h] as f64 * ay) / hypot(DX[h] as f64, DY[h] as f64) > 0.985) else { continue };
            let mask = (1u8 << h) | (1u8 << ((h + 4) & 7));
            // down the middle: the grid line nearest the pad's centre line, and on a broad pad its middle half
            let band = if half_across >= 0.6 { half_across * 0.5 } else { pitch * 0.5 + 1e-6 };
            let l = if pad.back { self.f.nl - 1 } else { 0 };
            // how far along the pad each node stands that a track may end on at its centre
            let centre: Vec<f64> = self.acc[pi].iter().map(|a| (self.f.wx(a.x as usize) - pad.x) * ax + (self.f.wy(a.y as usize) - pad.y) * ay).collect();
            let b = pad.shape.bbox();
            let ((x0, y0), (x1, y1)) = (self.f.node_near(b.0, b.1), self.f.node_near(b.2, b.3));
            for y in y0..=y1 {
                for x in x0..=x1 {
                    let ci = self.f.idx(l, y, x);
                    let c = &self.f.cells[ci];
                    let (px, py) = (self.f.wx(x), self.f.wy(y));
                    if c.sn1 != pad.net || c.sd1 != 0 || pad.shape.dist(px, py) > 0.011 {
                        continue;
                    }
                    let off = (-(px - pad.x) * ay + (py - pad.y) * ax).abs();
                    *exits.entry(ci as u32).or_insert(0) |= if off <= band { mask } else { 0 };
                    let t = (px - pad.x) * ax + (py - pad.y) * ay;
                    // (a pad with a fence has no node at its centre: it is not crossed)
                    let level = !(fenced.0 || fenced.1) && centre.iter().any(|&c| (t - c).abs() < pitch * 0.25);
                    axis.entry(ci as u32).or_insert(h as u8 | if level { LEVEL } else { 0 });
                    if off <= band {
                        // (half a node inside the copper, so that the track's end is in it as KiCad counts; and
                        // only where the net's narrowest track is no wider than the pad, so that the piece
                        // down the middle stays in the pad's own copper)
                        let w_low = self.w_min(pad.net);
                        if w_low <= 2.0 * half_across + 1e-9 && pad.shape.depth(px, py) >= pitch * 0.5 && sdist(c, pad.net) >= self.t_min(pad.net) && !self.acc[pi].iter().any(|a| a.x as usize == x && a.y as usize == y) {
                            let t = (px - pad.x) * ax + (py - pad.y) * ay;
                            if t.abs() > 1e-6 && !(if t > 0.0 { fenced.0 } else { fenced.1 }) {
                                let full = self.sc.nets[pad.net as usize].width <= 2.0 * half_across + 1e-9;
                                starts.push((pi, x as u16, y as u16, (pad.x + t * ax, pad.y + t * ay), full, t, ci as u32, if t > 0.0 { ((h + 4) & 7) as u8 } else { h as u8 }));
                            }
                        }
                    }
                }
            }
        }
        self.costs.exits = exits;
        let mut far: HashMap<(usize, bool), f64> = HashMap::new();
        for s in &starts {
            let e = far.entry((s.0, s.5 > 0.0)).or_insert(0.0);
            *e = e.max(s.5.abs());
        }
        // (the copper of a pad with a fence is closed to a track but as its start or its end,
        // `Costs::fenced`: at an end stood on here, as far as the end node; what lies level with the node
        // and beyond is the way onto it)
        for &(pi, ux, uy) in &half_fenced {
            let pad = &self.sc.pads[pi];
            let l = if pad.back { self.f.nl - 1 } else { 0 };
            let b = pad.shape.bbox();
            let ((x0, y0), (x1, y1)) = (self.f.node_near(b.0, b.1), self.f.node_near(b.2, b.3));
            for y in y0..=y1 {
                for x in x0..=x1 {
                    let t = (self.f.wx(x) - pad.x) * ux + (self.f.wy(y) - pad.y) * uy;
                    if far.get(&(pi, t > 0.0)).map_or(false, |&ft| t.abs() >= ft - 1e-6) {
                        let i = self.f.idx(l, y, x);
                        if let Some(w) = self.costs.fenced.get_mut(i >> 6) {
                            *w &= !(1 << (i & 63));
                        }
                    }
                }
            }
        }
        for (pi, x, y, mid, full, t, ci, back) in starts {
            if t.abs() >= far[&(pi, t > 0.0)] - 1e-6 {
                lands.insert(ci, back);
                self.acc[pi].push(Access { x, y, via: None, wide: full, mid: Some(mid) });
            }
        }
        self.costs.lands = lands;
        self.costs.in_pad = vec![0; self.f.cells.len() / 64 + 1];
        for &ci in axis.keys() {
            self.costs.in_pad[ci as usize >> 6] |= 1 << (ci & 63);
        }
        self.costs.axis = axis;
    }
}
