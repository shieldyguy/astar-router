//! Ties: neighbouring pins of one part on one net are one piece of copper.

use super::{Pass, Step};
use crate::field::Kind;
use crate::geom::{hypot, Shape};
use crate::route::{Router, StaticObj, Track};
use crate::scene::{OldTrack, PathPiece};

pub const PASS: Pass = Pass {
    name: "ties",
    about: "two pins of one part that stand side by side on one net, too near each other for a track to pass between, are joined by one straight piece from centre to centre before anything is routed",
    step: Step::Plan(Router::build_ties),
};

/// A pad's long axis, half its length and half its width, when it has a length.
fn long(shape: &Shape) -> Option<(f64, f64, f64, f64)> {
    match shape {
        Shape::Poly { pts, r } if pts.len() == 4 => {
            let e0 = (pts[1].0 - pts[0].0, pts[1].1 - pts[0].1);
            let e1 = (pts[2].0 - pts[1].0, pts[2].1 - pts[1].1);
            let (l0, l1) = (hypot(e0.0, e0.1), hypot(e1.0, e1.1));
            if l0 < 1e-9 || l1 < 1e-9 {
                None
            } else if l0 >= l1 {
                Some((e0.0 / l0, e0.1 / l0, l0 / 2.0 + r, l1 / 2.0 + r))
            } else {
                Some((e1.0 / l1, e1.1 / l1, l1 / 2.0 + r, l0 / 2.0 + r))
            }
        }
        Shape::Capsule { ax, ay, bx, by, r } => {
            let l = hypot(bx - ax, by - ay);
            if l < 1e-6 {
                None
            } else {
                Some(((bx - ax) / l, (by - ay) / l, l / 2.0 + r, *r))
            }
        }
        _ => None,
    }
}

impl Router {
    /// Ties: two surface pads of one part on one net that stand side by side, level with each other,
    /// with less room between them than another net's narrowest track would need to pass, are joined
    /// first: one straight piece from the one's centre to the other's, as wide as the net's track and no
    /// wider than the pads. Nothing else could have used the room. From then on the two are one piece of
    /// copper, as pads joined by copper the board came with are (`route::old`): the net reaches them
    /// once and leaves them once, from either pad or from the piece between, and on a net with a plane
    /// they go down by one via. Without it each pin was a pad of its own: two pins of a track net were
    /// joined past their ends (a track crosses a long pad's side at a price and starts free at its end,
    /// `passes::exits`), and two of a plane net took a stub and a via each.
    /// Left alone: a pair the board's own copper joins already, a pair a piece between would not stand
    /// clear at (measured exactly against the fixed copper), a net that is not asked for.
    pub(crate) fn build_ties(&mut self) {
        let clr = self.sc.rules.clearance;
        // the narrowest track any net of the board is drawn at
        let narrow = (1..self.sc.nets.len()).map(|n| self.w_min(n as u16)).fold(self.sc.rules.track, f64::min);
        let room = 2.0 * clr + narrow;
        let mut of: std::collections::HashMap<(&str, u16, bool), Vec<usize>> = std::collections::HashMap::new();
        for (pi, p) in self.sc.pads.iter().enumerate() {
            if p.net != 0 && !p.tht && self.sc.nets[p.net as usize].wanted() {
                of.entry((p.ref_.as_str(), p.net, p.back)).or_default().push(pi);
            }
        }
        let mut groups: Vec<Vec<usize>> = of.into_values().filter(|v| v.len() >= 2).collect();
        groups.sort();
        let mut made: Vec<(u16, usize, f64, (f64, f64), (f64, f64))> = Vec::new();
        for g in &groups {
            for (k, &a) in g.iter().enumerate() {
                for &b in &g[k + 1..] {
                    let (pa, pb) = (&self.sc.pads[a], &self.sc.pads[b]);
                    let (Some((ux, uy, la, sa)), Some((vx, vy, lb, sb))) = (long(&pa.shape), long(&pb.shape)) else { continue };
                    if la < 1.3 * sa || lb < 1.3 * sb || (ux * vx + uy * vy).abs() < 0.9999 {
                        continue;
                    }
                    // side by side and level: the line between the centres is square to the pads' length
                    let (dx, dy) = (pb.x - pa.x, pb.y - pa.y);
                    let (along, across) = ((dx * ux + dy * uy).abs(), (-dx * uy + dy * ux).abs());
                    let gap = across - sa - sb;
                    if along > 1e-3 || gap <= 0.0 || gap >= room {
                        continue;
                    }
                    if self.old.of_pad.get(&a).is_some() && self.old.of_pad.get(&a) == self.old.of_pad.get(&b) {
                        continue;
                    }
                    let net = pa.net;
                    let l = if pa.back { self.f.nl - 1 } else { 0 };
                    let half = self.sc.nets[net as usize].width.min(2.0 * sa).min(2.0 * sb) / 2.0;
                    let (p, q) = ((pa.x, pa.y), (pb.x, pb.y));
                    if !self.statics.track_clear(p, q, half, self.net_clr(net), 1 << l, net) {
                        continue;
                    }
                    made.push((net, l, 2.0 * half, p, q));
                }
            }
        }
        if made.is_empty() {
            return;
        }
        for &(net, l, w, p, q) in &made {
            let shape = Shape::Capsule { ax: p.0, ay: p.1, bx: q.0, by: q.1, r: w / 2.0 };
            let more = self.more_clr(net);
            self.f.stamp_static(&shape, 1 << l, net, more);
            self.statics.add(StaticObj::fixed(Kind::Existing, shape, 1 << l, net, more));
            self.sc.copper.tracks.push(OldTrack { net, layer: l, width: w, path: vec![PathPiece::Line([p.0, p.1, q.0, q.1])], locked: false, drawn: false });
            self.ties.push((net, Track { layer: l as u8, width: w, pts: vec![p, q], arcs: Vec::new() }));
        }
        // the islands of the board's copper again, with the ties in them
        let stood = self.old.stand();
        self.find_old();
        self.old.stood = Some(stood);
    }
}
