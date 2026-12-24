//! Ties: two pads of one part on one net that stand too near each other for anything to stand between
//! are one piece of copper.

use super::{Pass, Step};
use crate::field::Kind;
use crate::geom::{hypot, Shape};
use crate::route::{Router, StaticObj, Track};
use crate::scene::{OldTrack, PathPiece};

pub const PASS: Pass = Pass {
    name: "ties",
    about: "two pads of one part on one net are joined by one straight piece before anything is routed: a pin into the pad it points at, when no via could stand between them or the pad is one that holds a via, and two pins side by side from centre to centre, when no track could pass between them",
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
    /// Ties: two surface pads of one part on one net are joined first, by one straight piece as wide as
    /// the net's track and no wider than the pin, where they stand too near each other for anything to
    /// stand between.
    ///
    /// A pin that points at a pad (a QFN's ground pin at its exposed pad, a regulator's pin at its tab):
    /// the pin's own middle line, carried on past its end, enters the other pad's copper with less room
    /// between the two than a via and its two clearances, so the pin could not have gone down on its
    /// way there. The piece runs from the pin's centre along that line and ends where its round end
    /// lies wholly inside the other pad: in its copper, not at its centre.
    ///
    /// Two pins side by side, level with each other, with less room between them than another net's
    /// narrowest track would need to pass: the piece runs from centre to centre. Nothing else could
    /// have used the room.
    ///
    /// A pin goes into the pad it points at before any pin is joined to its neighbour, and two pads that
    /// are one piece of copper already (by the board's own copper, or by ties laid) get no second piece:
    /// of a row of ground pins beside an exposed pad each goes straight in, and only a pin that points
    /// past the pad (a corner pin) is joined to the pin beside it.
    ///
    /// From then on the pads are one piece of copper, as pads joined by copper the board came with are
    /// (`route::old`): the net reaches them once and leaves them once, and on a net with a plane they go
    /// down by one via, the exposed pad's own where it has one. Without it each pin was a pad of its
    /// own: two pins of a track net were joined past their ends (a track crosses a long pad's side at a
    /// price and starts free at its end, `passes::exits`), a pin of a plane net took a stub and a via of
    /// its own, away from the exposed pad whose copper is no way down to a drop (only a via is), and a
    /// track net's pin was joined to the middle of its tab, across the tab's own copper.
    /// Left alone: a piece that would not stand clear (measured exactly against the fixed copper; a
    /// keep-out over a pin, a tap's fence, is such), a net that is not asked for.
    pub(crate) fn build_ties(&mut self) {
        let clr = self.sc.rules.clearance;
        // the narrowest track any net of the board is drawn at, and the smallest via it lays
        let narrow = (1..self.sc.nets.len()).map(|n| self.w_min(n as u16)).fold(self.sc.rules.track, f64::min);
        let small = self.kinds.iter().map(|k| k.size).fold(self.sc.rules.via, f64::min);
        let (room, room_via) = (2.0 * clr + narrow, 2.0 * clr + small);
        let mut of: std::collections::HashMap<(&str, u16, bool), Vec<usize>> = std::collections::HashMap::new();
        for (pi, p) in self.sc.pads.iter().enumerate() {
            // (a tapped pin's only copper is its run: `Scene::taps`)
            if p.net != 0 && !p.tht && self.sc.nets[p.net as usize].wanted() && !self.sc.taps.iter().any(|t| t.0 == pi) {
                of.entry((p.ref_.as_str(), p.net, p.back)).or_default().push(pi);
            }
        }
        let mut groups: Vec<Vec<usize>> = of.into_values().filter(|v| v.len() >= 2).collect();
        groups.sort();
        // which pads are one piece of copper: by the board's own copper to begin with
        let mut up: Vec<usize> = (0..self.sc.pads.len()).collect();
        fn find(up: &mut [usize], mut a: usize) -> usize {
            while up[a] != a {
                up[a] = up[up[a]];
                a = up[a];
            }
            a
        }
        let mut first: std::collections::HashMap<usize, usize> = std::collections::HashMap::new();
        for (&pad, &isle) in self.old.of_pad.iter().filter(|_| !self.ties_bare) {
            let f = *first.entry(isle).or_insert(pad);
            let (ra, rb) = (find(&mut up, pad), find(&mut up, f));
            up[ra] = rb;
        }
        let mut made: Vec<(u16, usize, f64, (f64, f64), (f64, f64))> = Vec::new();
        let mut faced = 0;
        for pointing in [true, false] {
            for g in &groups {
                for (k, &a) in g.iter().enumerate() {
                    for &b in &g[k + 1..] {
                        if find(&mut up, a) == find(&mut up, b) {
                            continue;
                        }
                        let (pa, pb) = (&self.sc.pads[a], &self.sc.pads[b]);
                        let net = pa.net;
                        let l = if pa.back { self.f.nl - 1 } else { 0 };
                        let ends = if pointing {
                            // (a pad that holds a via, an exposed pad or a tab, is pointed at from as far as the
                            // part is wide: the straight piece is laid where it is clear)
                            let far = |q: usize| if self.holds_via(q) { 10.0 } else { room_via };
                            self.points_at(a, b, far(b)).or_else(|| self.points_at(b, a, far(a)))
                        } else {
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
                            let half = self.sc.nets[net as usize].width.min(2.0 * sa).min(2.0 * sb) / 2.0;
                            Some((half, (pa.x, pa.y), (pb.x, pb.y)))
                        };
                        let Some((half, p, q)) = ends else { continue };
                        if !self.statics.track_clear(p, q, half, self.net_clr(net), 1 << l, net) {
                            continue;
                        }
                        let (ra, rb) = (find(&mut up, a), find(&mut up, b));
                        up[ra] = rb;
                        faced += pointing as usize;
                        self.tie_pads.push((a, b, pointing));
                        made.push((net, l, 2.0 * half, p, q));
                    }
                }
            }
        }
        if made.is_empty() {
            return;
        }
        self.faced = faced;
        for &(net, l, w, p, q) in &made {
            let shape = Shape::Capsule { ax: p.0, ay: p.1, bx: q.0, by: q.1, r: w / 2.0 };
            let more = self.more_clr(net);
            self.f.stamp_static(&shape, 1 << l, net, more, Kind::Existing);
            self.statics.add(StaticObj::fixed(Kind::Existing, shape, 1 << l, net, more));
            self.sc.copper.tracks.push(OldTrack { net, layer: l, width: w, path: vec![PathPiece::Line([p.0, p.1, q.0, q.1])], locked: false, drawn: false });
            self.ties.push((net, Track { layer: l as u8, width: w, pts: vec![p, q], arcs: Vec::new() }));
        }
        // the islands of the board's copper again, with the ties in them
        let stood = self.old.stand();
        self.find_old();
        self.old.stood = Some(stood);
    }

    /// The piece that takes pin `a` into pad `b` it points at: its half width and its two ends. `a` is a
    /// pad with a length; its middle line, carried on past one of its ends, enters `b`'s copper less
    /// than `room` from that end, and the piece's round end lies wholly inside `b` there.
    fn points_at(&self, a: usize, b: usize, room: f64) -> Option<(f64, (f64, f64), (f64, f64))> {
        let (pa, pb) = (&self.sc.pads[a], &self.sc.pads[b]);
        let (ux, uy, la, sa) = long(&pa.shape)?;
        if la < 1.3 * sa {
            return None;
        }
        let half = self.sc.nets[pa.net as usize].width.min(2.0 * sa) / 2.0;
        for s in [1.0, -1.0] {
            let at = |t: f64| (pa.x + s * ux * t, pa.y + s * uy * t);
            let out = |t: f64| pb.shape.dist(at(t).0, at(t).1);
            // the pin's end is off the pad, and the line is in its copper before the room runs out
            if out(la) <= 0.0 {
                continue;
            }
            // (the first place along the line that is in the pad, looked for a twentieth of a millimetre at a time)
            let steps = (room / 0.05).ceil() as usize;
            let Some(k) = (1..=steps).find(|&k| out(la + room * k as f64 / steps as f64) <= 0.0) else { continue };
            let (mut lo, mut hi) = (la + room * (k - 1) as f64 / steps as f64, la + room * k as f64 / steps as f64);
            for _ in 0..40 {
                let mid = (lo + hi) / 2.0;
                if out(mid) > 0.0 {
                    lo = mid;
                } else {
                    hi = mid;
                }
            }
            if hi - la >= room {
                continue;
            }
            // (rounded to a tenth of a micron, which KiCad keeps)
            let t = ((hi + half) * 1e4).ceil() / 1e4;
            let e = at(t);
            if pb.shape.depth(e.0, e.1) < half - 1e-6 {
                continue;
            }
            return Some((half, (pa.x, pa.y), e));
        }
        None
    }
}
