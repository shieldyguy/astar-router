//! What a net's copper has that a tree has not, read off the tracks, vias and pads a board carries (a
//! pour or a plane joins nothing here): its loops, the stretches of its track that lie on track of its
//! own, and its vias with no track and no pad of the net on them. `astar move` and `astar free` say
//! which of these the board they write has that the board they read had not (`free.rs`, `read_back`).
//!
//! Track laid on track is found first: two straight pieces on one layer that run the same way with
//! their copper overlapping, as far as they run beside each other. That stretch of the later piece is
//! taken out of what follows, so it closes no loop.
//!
//! The rest is read as middle lines. Two pieces are joined where an end of one is on the other's line
//! and where the two lines cross; an end on no line, via or pad is joined to the piece whose copper it
//! lies in, the nearest. A via is one place and so is a pad: every piece whose copper touches its
//! copper is joined to it, and every joint that lies in it is that place. A way round through the
//! joints, one for each stretch of a piece between two joints that the rest joins already, is a loop
//! where it goes through a via to another layer or has board inside it that the net's copper does not
//! cover (`open`): bare board that a circle as wide as the narrowest gap the board lets copper have
//! fits in (the fab's floor of clearance where the board states one, else its clearance), since a gap
//! narrower than that is none on the board as made. One with no such board inside is track laid on
//! track too: the stretch that closes it lies on the rest.
//!
//! A way round no longer than a circle as wide as its track goes round (pi times the width) is how
//! tracks meet, a joint: it has no board inside it and reaches no further than the round end of a
//! track does. Nothing is said of it, nor of track that lies on track for no more than half that.

use crate::geom::{arc_points, Shape};
use crate::scene::{OldVia, PathPiece, Scene};
use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap};
use std::f64::consts::PI;

type Pt = (f64, f64);

/// Places nearer than this are one place, and a stretch no longer is none: 1 um.
const SAME: f64 = 1e-3;
const EPS: f64 = 1e-6;

/// A piece of track as a board has it: its layer, and its line's or arc's numbers to the 0.1 um.
pub type Key = (usize, Vec<i64>);

pub struct Loop {
    /// its length round, mm
    pub len: f64,
    /// the box it lies in
    pub bbox: (f64, f64, f64, f64),
    /// the middle of the stretch that closes it, and that stretch's layer
    pub at: Pt,
    pub layer: usize,
    /// closed by a piece that is not among those the board came with
    pub fresh: bool,
}

/// A stretch of track that lies on track of its net.
pub struct On {
    pub layer: usize,
    pub a: Pt,
    pub b: Pt,
    /// its length, mm
    pub len: f64,
    /// the place: the box the two tracks' middle lines lie in where the one is on the other, or the
    /// box of the way round. The same whichever of the tracks is taken to lie on the other.
    pub place: (f64, f64, f64, f64),
    /// of a piece that is not among those the board came with
    pub fresh: bool,
    /// the width of the track it is a stretch of
    pub w: f64,
}

pub struct Extra {
    pub loops: Vec<Loop>,
    pub twice: Vec<On>,
    /// the vias with no track and no pad of the net on them
    pub bare: Vec<Pt>,
    /// the net's pieces, and how often each is written
    pub keys: HashMap<Key, usize>,
}

#[derive(Clone)]
struct Piece {
    layer: usize,
    w: f64,
    /// the points along its middle line: two of a straight piece
    pts: Vec<Pt>,
    straight: bool,
    fresh: bool,
}

struct Uf(Vec<usize>);

impl Uf {
    fn add(&mut self) -> usize {
        self.0.push(self.0.len());
        self.0.len() - 1
    }

    fn find(&mut self, mut a: usize) -> usize {
        while self.0[a] != a {
            self.0[a] = self.0[self.0[a]];
            a = self.0[a];
        }
        a
    }

    fn union(&mut self, a: usize, b: usize) {
        let (a, b) = (self.find(a), self.find(b));
        self.0[a] = b;
    }
}

fn length(pts: &[Pt]) -> f64 {
    pts.windows(2).map(|s| (s[1].0 - s[0].0).hypot(s[1].1 - s[0].1)).sum()
}

/// The place `s` mm along a line of points.
fn place(pts: &[Pt], s: f64) -> Pt {
    let mut acc = 0.0;
    for w in pts.windows(2) {
        let l = (w[1].0 - w[0].0).hypot(w[1].1 - w[0].1);
        if l > 0.0 && s <= acc + l {
            let t = ((s - acc) / l).clamp(0.0, 1.0);
            return (w[0].0 + (w[1].0 - w[0].0) * t, w[0].1 + (w[1].1 - w[0].1) * t);
        }
        acc += l;
    }
    pts[pts.len() - 1]
}

/// The place on a line of points nearest a point: how far along the line it is, and how far off.
fn nearest(pts: &[Pt], p: Pt) -> (f64, f64) {
    let (mut best, mut acc) = ((0.0, f64::MAX), 0.0);
    for w in pts.windows(2) {
        let (dx, dy) = (w[1].0 - w[0].0, w[1].1 - w[0].1);
        let l2 = dx * dx + dy * dy;
        let t = if l2 > 0.0 { (((p.0 - w[0].0) * dx + (p.1 - w[0].1) * dy) / l2).clamp(0.0, 1.0) } else { 0.0 };
        let d = (w[0].0 + dx * t - p.0).hypot(w[0].1 + dy * t - p.1);
        if d < best.1 {
            best = (acc + l2.sqrt() * t, d);
        }
        acc += l2.sqrt();
    }
    best
}

/// The joint of a piece `s` mm along it: the one it has there, or a new one.
fn joint(cuts: &mut Vec<(f64, usize)>, uf: &mut Uf, s: f64) -> usize {
    if let Some(c) = cuts.iter().find(|c| (c.0 - s).abs() <= SAME) {
        return c.1;
    }
    let id = uf.add();
    cuts.push((s, id));
    id
}

/// The loops, the track on track and the bare vias of one net. `came`: the pieces the net had on the
/// board as it came (`Extra::keys` of that board), each as often as it was written there; a piece not
/// among them is fresh, and so is one written once more than the board came with it.
pub fn of_net(sc: &Scene, net: u16, came: &HashMap<Key, usize>) -> Extra {
    let q = |v: f64| (v * 1e4).round() as i64;
    let mut keys: HashMap<Key, usize> = HashMap::new();
    let mut whole: Vec<Piece> = Vec::new();
    for t in sc.copper.tracks.iter().filter(|t| t.net == net && !t.drawn) {
        for p in &t.path {
            let (pts, straight, nums) = match p {
                PathPiece::Line(v) => (vec![(v[0], v[1]), (v[2], v[3])], true, v.iter().map(|&x| q(x)).collect::<Vec<i64>>()),
                PathPiece::Arc(v) => (arc_points((v[0], v[1]), (v[2], v[3]), (v[4], v[5]), 0.002), false, v.iter().map(|&x| q(x)).collect()),
            };
            let key = (t.layer, nums);
            let nth = keys.entry(key.clone()).or_insert(0);
            *nth += 1;
            whole.push(Piece { layer: t.layer, w: t.width, pts, straight, fresh: *nth > came.get(&key).copied().unwrap_or(0) });
        }
    }
    // (the pieces the board came with first: what is laid on them is the fresh piece's stretch, and
    // a loop they close among themselves is none of the fresh copper's)
    whole.sort_by_key(|p| p.fresh);
    let len: Vec<f64> = whole.iter().map(|p| length(&p.pts)).collect();
    let mut twice = Vec::new();
    let mut ps: Vec<Piece> = Vec::new();
    for k in 0..whole.len() {
        let p = &whole[k];
        // (from, to along it, how far to its side the other's middle line is, and the other's width)
        let mut on: Vec<(f64, f64, f64, f64)> = Vec::new();
        let mut across = (0.0, 0.0);
        if p.straight && len[k] > SAME {
            let (a, b) = (p.pts[0], p.pts[1]);
            let u = ((b.0 - a.0) / len[k], (b.1 - a.1) / len[k]);
            across = (u.1, -u.0);
            let side = |c: Pt| (c.0 - a.0) * u.1 - (c.1 - a.1) * u.0;
            let along = |c: Pt| (c.0 - a.0) * u.0 + (c.1 - a.1) * u.1;
            for i in 0..k {
                let o = &whole[i];
                if !o.straight || o.layer != p.layer || len[i] <= SAME {
                    continue;
                }
                let (c, d) = (o.pts[0], o.pts[1]);
                if (side(c) - side(d)).abs() > SAME || side(c).abs() >= (o.w + p.w) / 2.0 - EPS {
                    continue;
                }
                let (lo, hi) = (along(c).min(along(d)).max(0.0), along(c).max(along(d)).min(len[k]));
                if hi - lo > SAME {
                    on.push((lo, hi, side(c), o.w));
                }
            }
        }
        on.sort_by(|x, y| x.0.partial_cmp(&y.0).unwrap());
        let mut s = 0.0;
        let mut i = 0;
        while i < on.len() {
            let (lo, mut hi) = (on[i].0, on[i].1);
            let from = i;
            while i + 1 < on.len() && on[i + 1].0 <= hi + SAME {
                hi = hi.max(on[i + 1].1);
                i += 1;
            }
            i += 1;
            // (out along the one and back along the other is the way round)
            if 2.0 * (hi - lo) > PI * on[from..i].iter().map(|o| o.3).fold(p.w, f64::min) {
                let lines: Vec<Pt> = on[from..i].iter().flat_map(|o| [o.0, o.1].map(|s| place(&p.pts, s)).into_iter().flat_map(move |c| [c, (c.0 + across.0 * o.2, c.1 + across.1 * o.2)])).collect();
                twice.push(On { layer: p.layer, a: place(&p.pts, lo), b: place(&p.pts, hi), len: hi - lo, place: bounds(&lines), fresh: p.fresh, w: p.w });
            }
            if lo - s > SAME {
                ps.push(Piece { pts: vec![place(&p.pts, s), place(&p.pts, lo)], ..p.clone() });
            }
            s = hi;
        }
        if on.is_empty() {
            ps.push(p.clone());
        } else if len[k] - s > SAME {
            ps.push(Piece { pts: vec![place(&p.pts, s), p.pts[1]], ..p.clone() });
        }
    }

    let n = ps.len();
    let vias: Vec<&OldVia> = sc.copper.vias.iter().filter(|v| v.net == net).collect();
    let pads: Vec<usize> = (0..sc.pads.len()).filter(|&p| sc.pads[p].net == net).collect();
    let last = sc.layers.len().saturating_sub(1);
    let via_on = |v: &OldVia, l: usize| v.span.map_or(true, |(lo, hi)| lo <= l && l <= hi);
    let pad_on = |p: usize, l: usize| sc.pads[p].tht || if sc.pads[p].back { l == last } else { l == 0 };
    // the joints: a via each, a pad each, then the places along the pieces as they are met
    let mut uf = Uf((0..vias.len() + pads.len()).collect());
    let plen: Vec<f64> = ps.iter().map(|p| length(&p.pts)).collect();
    let mut cuts: Vec<Vec<(f64, usize)>> = vec![Vec::new(); n];
    for i in 0..n {
        joint(&mut cuts[i], &mut uf, 0.0);
        joint(&mut cuts[i], &mut uf, plen[i]);
    }
    let end = |i: usize, e: usize| if e == 0 { ps[i].pts[0] } else { ps[i].pts[ps[i].pts.len() - 1] };
    let bbox: Vec<(f64, f64, f64, f64)> = ps.iter().map(|p| bounds(&p.pts)).collect();
    let apart = |i: usize, j: usize, r: f64| bbox[i].0 > bbox[j].2 + r || bbox[j].0 > bbox[i].2 + r || bbox[i].1 > bbox[j].3 + r || bbox[j].1 > bbox[i].3 + r;
    let mut held = vec![[false; 2]; n];
    for i in 0..n {
        for j in 0..n {
            if i == j || ps[i].layer != ps[j].layer || apart(i, j, SAME) {
                continue;
            }
            for e in 0..2 {
                let (t, d) = nearest(&ps[j].pts, end(i, e));
                if d <= SAME {
                    let (a, b) = (joint(&mut cuts[i], &mut uf, if e == 0 { 0.0 } else { plen[i] }), joint(&mut cuts[j], &mut uf, t));
                    uf.union(a, b);
                    held[i][e] = true;
                }
            }
            if i > j {
                continue;
            }
            let (mut si, mut found) = (0.0, Vec::new());
            for a in ps[i].pts.windows(2) {
                let (rx, ry) = (a[1].0 - a[0].0, a[1].1 - a[0].1);
                let mut sj = 0.0;
                for b in ps[j].pts.windows(2) {
                    let (qx, qy) = (b[1].0 - b[0].0, b[1].1 - b[0].1);
                    let den = rx * qy - ry * qx;
                    if den.abs() > 1e-12 {
                        let u = ((b[0].0 - a[0].0) * qy - (b[0].1 - a[0].1) * qx) / den;
                        let v = ((b[0].0 - a[0].0) * ry - (b[0].1 - a[0].1) * rx) / den;
                        if u > 0.0 && u < 1.0 && v > 0.0 && v < 1.0 {
                            found.push((si + rx.hypot(ry) * u, sj + qx.hypot(qy) * v));
                        }
                    }
                    sj += qx.hypot(qy);
                }
                si += rx.hypot(ry);
            }
            for (s, t) in found {
                let (a, b) = (joint(&mut cuts[i], &mut uf, s), joint(&mut cuts[j], &mut uf, t));
                uf.union(a, b);
            }
        }
    }
    // an end on no line: joined to the nearest piece whose copper it lies in, unless a via or a pad has it
    for i in 0..n {
        for e in 0..2 {
            let c = end(i, e);
            let l = ps[i].layer;
            if held[i][e] || vias.iter().any(|v| via_on(v, l) && (c.0 - v.x).hypot(c.1 - v.y) < (v.size + ps[i].w) / 2.0 - EPS) || pads.iter().any(|&p| pad_on(p, l) && sc.pads[p].shape.dist(c.0, c.1) < ps[i].w / 2.0 - EPS) {
                continue;
            }
            let mut best: Option<(usize, f64, f64)> = None;
            for j in 0..n {
                let r = (ps[i].w + ps[j].w) / 2.0;
                if j == i || ps[j].layer != l || apart(i, j, r) {
                    continue;
                }
                let (t, d) = nearest(&ps[j].pts, c);
                if d < r - EPS && best.map_or(true, |b| d < b.2) {
                    best = Some((j, t, d));
                }
            }
            if let Some((j, t, _)) = best {
                let (a, b) = (joint(&mut cuts[i], &mut uf, if e == 0 { 0.0 } else { plen[i] }), joint(&mut cuts[j], &mut uf, t));
                uf.union(a, b);
            }
        }
    }
    let mut touched = vec![false; vias.len()];
    for (vi, v) in vias.iter().enumerate() {
        for i in 0..n {
            if !via_on(v, ps[i].layer) {
                continue;
            }
            let (t, d) = nearest(&ps[i].pts, (v.x, v.y));
            if d < (v.size + ps[i].w) / 2.0 - EPS {
                let a = joint(&mut cuts[i], &mut uf, t);
                uf.union(vi, a);
                touched[vi] = true;
            }
        }
        for (pi, &p) in pads.iter().enumerate() {
            if (0..=last).any(|l| via_on(v, l) && pad_on(p, l)) && sc.pads[p].shape.dist(v.x, v.y) < v.size / 2.0 - EPS {
                uf.union(vi, vias.len() + pi);
                touched[vi] = true;
            }
        }
        for (wi, w) in vias.iter().enumerate().skip(vi + 1) {
            if (0..=last).any(|l| via_on(v, l) && via_on(w, l)) && (v.x - w.x).hypot(v.y - w.y) < (v.size + w.size) / 2.0 - EPS {
                uf.union(vi, wi);
            }
        }
    }
    for (pi, &p) in pads.iter().enumerate() {
        let pad = &sc.pads[p];
        for i in 0..n {
            if pad_on(p, ps[i].layer) && ps[i].pts.windows(2).any(|s| pad.shape.dist_seg(s[0], s[1]) < ps[i].w / 2.0 - EPS) {
                let (t, _) = nearest(&ps[i].pts, (pad.x, pad.y));
                let a = joint(&mut cuts[i], &mut uf, t);
                uf.union(vias.len() + pi, a);
            }
        }
    }
    // (a joint that lies in a via or in a pad is that via or pad)
    for i in 0..n {
        for k in 0..cuts[i].len() {
            let (s, id) = cuts[i][k];
            let (c, l) = (place(&ps[i].pts, s), ps[i].layer);
            for (vi, v) in vias.iter().enumerate() {
                if via_on(v, l) && (c.0 - v.x).hypot(c.1 - v.y) < v.size / 2.0 - EPS {
                    uf.union(vi, id);
                }
            }
            for (pi, &p) in pads.iter().enumerate() {
                if pad_on(p, l) && sc.pads[p].shape.dist(c.0, c.1) <= 0.0 {
                    uf.union(vias.len() + pi, id);
                }
            }
        }
    }

    // the stretches between joints: (joint, joint, mm, piece, from, to along it)
    let mut edges: Vec<(usize, usize, f64, usize, f64, f64)> = Vec::new();
    for i in 0..n {
        cuts[i].sort_by(|x, y| x.0.partial_cmp(&y.0).unwrap());
        for w in cuts[i].windows(2) {
            let (a, b) = (uf.find(w[0].1), uf.find(w[1].1));
            if a != b {
                edges.push((a, b, w[1].0 - w[0].0, i, w[0].0, w[1].0));
            }
        }
    }
    let mut adj: Vec<Vec<(usize, usize)>> = vec![Vec::new(); uf.0.len()];
    for (k, e) in edges.iter().enumerate() {
        adj[e.0].push((e.1, k));
        adj[e.1].push((e.0, k));
    }
    // (the net's copper, for what lies inside a loop: each straight stretch of its tracks with its
    // layer, and its vias; its pads are in the scene)
    let cover: Vec<(usize, Shape)> = whole.iter().flat_map(|p| p.pts.windows(2).map(move |s| (p.layer, Shape::Capsule { ax: s[0].0, ay: s[0].1, bx: s[1].0, by: s[1].1, r: p.w / 2.0 }))).collect();
    let discs: Vec<Shape> = vias.iter().map(|v| Shape::Circle { x: v.x, y: v.y, r: v.size / 2.0 }).collect();
    // (the narrowest gap the board lets copper have)
    let gap = sc.rules.floors.clearance.unwrap_or(sc.rules.clearance);
    let mut comp = Uf((0..uf.0.len()).collect());
    let mut loops = Vec::new();
    for (k, e) in edges.iter().enumerate() {
        if comp.find(e.0) != comp.find(e.1) {
            comp.union(e.0, e.1);
            continue;
        }
        // the shortest way round through this stretch: from its one end to its other without it
        let nm = |mm: f64| (mm * 1e6).round() as i64;
        let mut dist: Vec<i64> = vec![i64::MAX; adj.len()];
        let mut by: Vec<usize> = vec![usize::MAX; adj.len()];
        let mut heap = BinaryHeap::new();
        dist[e.0] = 0;
        heap.push((Reverse(0i64), e.0));
        while let Some((Reverse(d), a)) = heap.pop() {
            if d > dist[a] {
                continue;
            }
            if a == e.1 {
                break;
            }
            for &(b, x) in &adj[a] {
                if x != k && d + nm(edges[x].2) < dist[b] {
                    dist[b] = d + nm(edges[x].2);
                    by[b] = x;
                    heap.push((Reverse(dist[b]), b));
                }
            }
        }
        if dist[e.1] == i64::MAX {
            continue;
        }
        // (its stretches in order from the one end, each the way it is gone along)
        let (mut round, mut at) = (vec![(k, true)], e.1);
        while at != e.0 {
            let x = by[at];
            let on = edges[x].0 == at;
            round.push((x, on));
            at = if on { edges[x].1 } else { edges[x].0 };
        }
        let mut pts: Vec<Pt> = Vec::new();
        for &(x, on) in &round {
            let mut s = stretch(&ps[edges[x].3].pts, edges[x].4, edges[x].5);
            if !on {
                s.reverse();
            }
            pts.extend(s);
        }
        // (no longer than a circle as wide as its narrowest track goes round: a joint)
        let len: f64 = round.iter().map(|&(x, _)| edges[x].2).sum();
        if len <= PI * round.iter().map(|&(x, _)| ps[edges[x].3].w).fold(f64::MAX, f64::min) {
            continue;
        }
        // A loop on one layer with no board inside it that the net's copper does not cover is track
        // laid on track: the stretch that closes it lies on the rest.
        let l = ps[e.3].layer;
        if round.iter().all(|&(x, _)| ps[edges[x].3].layer == l) {
            let copper: Vec<&Shape> = cover.iter().filter(|c| c.0 == l).map(|c| &c.1).chain(vias.iter().zip(&discs).filter(|(v, _)| via_on(v, l)).map(|(_, s)| s)).chain(pads.iter().filter(|&&p| pad_on(p, l)).map(|&p| &sc.pads[p].shape)).collect();
            if !open(&pts, &copper, gap) {
                twice.push(On { layer: l, a: place(&ps[e.3].pts, e.4), b: place(&ps[e.3].pts, e.5), len: e.2, place: bounds(&pts), fresh: ps[e.3].fresh, w: ps[e.3].w });
                continue;
            }
        }
        loops.push(Loop { len, bbox: bounds(&pts), at: place(&ps[e.3].pts, (e.4 + e.5) / 2.0), layer: l, fresh: ps[e.3].fresh });
    }
    let bare = vias.iter().zip(&touched).filter(|(_, t)| !**t).map(|(v, _)| (v.x, v.y)).collect();
    Extra { loops, twice, bare, keys }
}

/// Is there board inside a loop that the net's copper on its layer (its tracks' straight stretches,
/// its vias, its pads) does not cover, where a circle `gap` mm wide fits? The middle of such a circle
/// is outside every piece of copper grown by half the gap. A region no grown piece covers has its
/// corners where the edges of two of them cross, so those crossings are the places looked at: one
/// that lies inside the loop, on the edge of both pieces and outside every other is such a corner.
fn open(poly: &[Pt], copper: &[&Shape], gap: f64) -> bool {
    let b = bounds(poly);
    let grown = |s: &Shape| match s {
        Shape::Circle { x, y, r } => Shape::Circle { x: *x, y: *y, r: r + gap / 2.0 },
        Shape::Capsule { ax, ay, bx, by, r } => Shape::Capsule { ax: *ax, ay: *ay, bx: *bx, by: *by, r: r + gap / 2.0 },
        Shape::Poly { pts, r } => Shape::Poly { pts: pts.clone(), r: r + gap / 2.0 },
    };
    let copper: Vec<Shape> = copper.iter().map(|s| grown(s)).filter(|s| (|c: (f64, f64, f64, f64)| c.2 >= b.0 && c.0 <= b.2 && c.3 >= b.1 && c.1 <= b.3)(s.bbox())).collect();
    // the edges of the copper, straight ones and circles, each with the piece it is an edge of: the
    // lines beside a side at the shape's radius (both, the one inside the shape being no edge of it)
    // and the circles round its ends
    let mut lines: Vec<((Pt, Pt), usize)> = Vec::new();
    let mut rings: Vec<(Pt, f64, usize)> = Vec::new();
    for (k, s) in copper.iter().enumerate() {
        let mut side = |a: Pt, b: Pt, r: f64| {
            let l = (b.0 - a.0).hypot(b.1 - a.1);
            if l > 0.0 && r > 0.0 {
                let n = (-(b.1 - a.1) / l * r, (b.0 - a.0) / l * r);
                lines.push((((a.0 + n.0, a.1 + n.1), (b.0 + n.0, b.1 + n.1)), k));
                lines.push((((a.0 - n.0, a.1 - n.1), (b.0 - n.0, b.1 - n.1)), k));
            } else if l > 0.0 {
                lines.push(((a, b), k));
            }
            if r > 0.0 {
                rings.push((a, r, k));
                rings.push((b, r, k));
            }
        };
        match s {
            Shape::Circle { x, y, r } => side((*x, *y), (*x, *y), *r),
            Shape::Capsule { ax, ay, bx, by, r } => side((*ax, *ay), (*bx, *by), *r),
            Shape::Poly { pts, r } => (0..pts.len()).for_each(|i| side(pts[i], pts[(i + 1) % pts.len()], *r)),
        }
    }
    // how far outside a piece of copper a place is: under 0 inside it
    let off = |p: Pt, k: usize| copper[k].dist(p.0, p.1) - copper[k].depth(p.0, p.1);
    let bare = |p: Pt, i: usize, j: usize| off(p, i) > -EPS && off(p, j) > -EPS && super::num::inside(poly, p) && (0..copper.len()).all(|k| k == i || k == j || off(p, k) > EPS);
    for (x, &(a, i)) in lines.iter().enumerate() {
        for &(c, j) in &lines[x + 1..] {
            if i != j && line_line(a, c).map_or(false, |p| bare(p, i, j)) {
                return true;
            }
        }
        for &(c, r, j) in &rings {
            if i != j && line_ring(a, c, r).into_iter().any(|p| bare(p, i, j)) {
                return true;
            }
        }
    }
    for (x, &(c, r, i)) in rings.iter().enumerate() {
        for &(d, s, j) in &rings[x + 1..] {
            if i != j && ring_ring(c, r, d, s).into_iter().any(|p| bare(p, i, j)) {
                return true;
            }
        }
    }
    false
}

/// Where two straight stretches cross.
fn line_line(a: (Pt, Pt), b: (Pt, Pt)) -> Option<Pt> {
    let (rx, ry, qx, qy) = (a.1 .0 - a.0 .0, a.1 .1 - a.0 .1, b.1 .0 - b.0 .0, b.1 .1 - b.0 .1);
    let den = rx * qy - ry * qx;
    if den.abs() < 1e-12 {
        return None;
    }
    let u = ((b.0 .0 - a.0 .0) * qy - (b.0 .1 - a.0 .1) * qx) / den;
    let v = ((b.0 .0 - a.0 .0) * ry - (b.0 .1 - a.0 .1) * rx) / den;
    ((0.0..=1.0).contains(&u) && (0.0..=1.0).contains(&v)).then(|| (a.0 .0 + rx * u, a.0 .1 + ry * u))
}

/// Where a straight stretch crosses a circle.
fn line_ring(a: (Pt, Pt), c: Pt, r: f64) -> Vec<Pt> {
    let (dx, dy, fx, fy) = (a.1 .0 - a.0 .0, a.1 .1 - a.0 .1, a.0 .0 - c.0, a.0 .1 - c.1);
    let (qa, qb, qc) = (dx * dx + dy * dy, 2.0 * (fx * dx + fy * dy), fx * fx + fy * fy - r * r);
    let disc = qb * qb - 4.0 * qa * qc;
    if qa <= 0.0 || disc < 0.0 {
        return Vec::new();
    }
    [(-qb - disc.sqrt()) / (2.0 * qa), (-qb + disc.sqrt()) / (2.0 * qa)].into_iter().filter(|t| (0.0..=1.0).contains(t)).map(|t| (a.0 .0 + dx * t, a.0 .1 + dy * t)).collect()
}

/// Where two circles cross.
fn ring_ring(c: Pt, r: f64, d: Pt, s: f64) -> Vec<Pt> {
    let (dx, dy) = (d.0 - c.0, d.1 - c.1);
    let l = dx.hypot(dy);
    if l <= 0.0 || l > r + s || l < (r - s).abs() {
        return Vec::new();
    }
    let a = (r * r - s * s + l * l) / (2.0 * l);
    let h = (r * r - a * a).max(0.0).sqrt();
    let (mx, my) = (c.0 + dx * a / l, c.1 + dy * a / l);
    vec![(mx - dy * h / l, my + dx * h / l), (mx + dy * h / l, my - dx * h / l)]
}

fn bounds(pts: &[Pt]) -> (f64, f64, f64, f64) {
    pts.iter().fold((f64::MAX, f64::MAX, f64::MIN, f64::MIN), |r, p| (r.0.min(p.0), r.1.min(p.1), r.2.max(p.0), r.3.max(p.1)))
}

/// The points of a line of points from `s0` to `s1` mm along it.
fn stretch(pts: &[Pt], s0: f64, s1: f64) -> Vec<Pt> {
    let mut out = vec![place(pts, s0)];
    let mut acc = 0.0;
    for w in pts.windows(2) {
        acc += (w[1].0 - w[0].0).hypot(w[1].1 - w[0].1);
        if acc > s0 && acc < s1 {
            out.push(w[1]);
        }
    }
    out.push(place(pts, s1));
    out
}

#[cfg(test)]
mod tests {
    use super::of_net;
    use crate::scene::{OldTrack, OldVia, PathPiece, Scene};
    use std::collections::HashMap;

    /// 12 x 10 mm, two layers, one net N with a 0.6 mm square pad at each place given.
    fn scene(pads: &[(f64, f64)]) -> Scene {
        let h = 0.3;
        let pads: Vec<String> = pads
            .iter()
            .enumerate()
            .map(|(i, &(x, y))| {
                format!(
                    r#"{{"ref": "P{i}", "num": "1", "net": "N", "at": [{x}, {y}], "fp": [{x}, {y}], "size": [0.6, 0.6], "tht": false, "shape": {{"poly": [[{}, {}], [{}, {}], [{}, {}], [{}, {}]], "r": 0}}}}"#,
                    x - h, y - h, x + h, y - h, x + h, y + h, x - h, y + h
                )
            })
            .collect();
        let text = format!(
            r#"{{"version": 2, "units": "mm", "stack": {{"copper": ["F.Cu", "B.Cu"]}},
 "outline": [{{"line": [0, 0, 12, 0]}}, {{"line": [12, 0, 12, 10]}}, {{"line": [12, 10, 0, 10]}}, {{"line": [0, 10, 0, 0]}}],
 "rules": {{"track": 0.2, "clearance": 0.2, "via": 0.6, "drill": 0.3, "edge": 0.3, "hole_clearance": 0.25}},
 "nets": [{{"name": "N"}}],
 "pads": [{}],
 "keepouts": [],
 "copper": {{"tracks": [], "vias": [], "zones": []}}}}"#,
            pads.join(", ")
        );
        Scene::from_json(&crate::json::parse(&text).unwrap()).unwrap()
    }

    fn lay(sc: &mut Scene, layer: usize, pts: &[(f64, f64)]) {
        let net = sc.nets.iter().position(|n| n.name == "N").unwrap() as u16;
        for w in pts.windows(2) {
            sc.copper.tracks.push(OldTrack { net, layer, width: 0.2, path: vec![PathPiece::Line([w[0].0, w[0].1, w[1].0, w[1].1])], locked: false, drawn: false });
        }
    }

    fn via(sc: &mut Scene, at: (f64, f64)) {
        let net = sc.nets.iter().position(|n| n.name == "N").unwrap() as u16;
        sc.copper.vias.push(OldVia { net, x: at.0, y: at.1, size: 0.6, drill: 0.3, span: None, locked: false });
    }

    fn read(sc: &Scene) -> (usize, usize, usize) {
        let net = sc.nets.iter().position(|n| n.name == "N").unwrap() as u16;
        let x = of_net(sc, net, &HashMap::new());
        (x.loops.len(), x.twice.len(), x.bare.len())
    }

    #[test]
    fn a_tree_has_none_of_the_three() {
        // a trunk between two pads, a branch that ends on the middle of it, a branch off a bend, and
        // a hop to the bottom and back through two vias
        let mut sc = scene(&[(2.0, 2.0), (9.0, 2.0), (5.0, 6.0), (7.0, 8.0)]);
        lay(&mut sc, 0, &[(2.0, 2.0), (4.0, 2.0)]);
        via(&mut sc, (4.0, 2.0));
        lay(&mut sc, 1, &[(4.0, 2.0), (6.0, 2.0)]);
        via(&mut sc, (6.0, 2.0));
        lay(&mut sc, 0, &[(6.0, 2.0), (9.0, 2.0)]);
        lay(&mut sc, 0, &[(7.0, 2.0), (7.0, 4.0), (5.0, 6.0)]);
        lay(&mut sc, 0, &[(7.0, 4.0), (7.0, 8.0)]);
        assert_eq!(read(&sc), (0, 0, 0));
    }

    #[test]
    fn a_second_way_between_two_places_is_a_loop() {
        // two pads joined along the top of a square and along its bottom
        let mut sc = scene(&[(2.0, 2.0), (6.0, 2.0)]);
        lay(&mut sc, 0, &[(2.0, 2.0), (6.0, 2.0)]);
        lay(&mut sc, 0, &[(2.0, 2.0), (2.0, 5.0), (6.0, 5.0), (6.0, 2.0)]);
        let net = sc.nets.iter().position(|n| n.name == "N").unwrap() as u16;
        let x = of_net(&sc, net, &HashMap::new());
        assert_eq!((x.loops.len(), x.twice.len(), x.bare.len()), (1, 0, 0));
        assert!((x.loops[0].len - 14.0).abs() < 1e-9, "{} mm round", x.loops[0].len);
        assert_eq!(x.loops[0].bbox, (2.0, 2.0, 6.0, 5.0));
        // a way over the other layer between the same two vias is one too
        let mut sc = scene(&[(2.0, 2.0), (9.0, 2.0)]);
        lay(&mut sc, 0, &[(2.0, 2.0), (9.0, 2.0)]);
        via(&mut sc, (4.0, 2.0));
        via(&mut sc, (7.0, 2.0));
        lay(&mut sc, 1, &[(4.0, 2.0), (4.0, 3.0), (7.0, 3.0), (7.0, 2.0)]);
        assert_eq!(read(&sc), (1, 0, 0));
    }

    #[test]
    fn track_laid_on_track_is_said_as_that_and_is_no_loop() {
        // a track from a pad, and a second laid up the last 0.6 mm of it from the side
        let mut sc = scene(&[(5.0, 2.0), (2.0, 6.0)]);
        lay(&mut sc, 0, &[(5.0, 2.0), (5.0, 3.0)]);
        lay(&mut sc, 0, &[(2.0, 6.0), (4.0, 3.4), (5.0, 2.4), (5.0, 3.0)]);
        let net = sc.nets.iter().position(|n| n.name == "N").unwrap() as u16;
        let x = of_net(&sc, net, &HashMap::new());
        assert_eq!((x.loops.len(), x.twice.len(), x.bare.len()), (0, 1, 0));
        let (a, b) = (x.twice[0].a, x.twice[0].b);
        assert!(((a.0 - b.0).hypot(a.1 - b.1) - 0.6).abs() < 1e-9 && (x.twice[0].len - 0.6).abs() < 1e-9 && a.0 == 5.0 && b.0 == 5.0, "{:?} to {:?}", a, b);
        // the same piece written twice, and a track beside another with their copper overlapping
        let mut sc = scene(&[(2.0, 2.0), (6.0, 2.0)]);
        lay(&mut sc, 0, &[(2.0, 2.0), (6.0, 2.0)]);
        lay(&mut sc, 0, &[(2.0, 2.0), (6.0, 2.0)]);
        lay(&mut sc, 0, &[(3.0, 2.0), (3.0, 2.1), (5.0, 2.1), (5.0, 2.0)]);
        assert_eq!(read(&sc), (0, 2, 0));
        // two tracks that meet end to end, or at a bend, lie on nothing
        let mut sc = scene(&[(2.0, 2.0), (6.0, 2.0)]);
        lay(&mut sc, 0, &[(2.0, 2.0), (4.0, 2.0), (6.0, 2.0)]);
        assert_eq!(read(&sc), (0, 0, 0));
        // and a track that runs on over the next for no more than a joint's own reach (out and back no
        // longer than a circle as wide as the track goes round: 0.314 mm of a 0.2 mm track) is how
        // the two meet
        let mut sc = scene(&[(2.0, 2.0), (6.0, 2.0)]);
        lay(&mut sc, 0, &[(2.0, 2.0), (4.3, 2.0)]);
        lay(&mut sc, 0, &[(4.0, 2.0), (6.0, 2.0)]);
        assert_eq!(read(&sc), (0, 0, 0));
        let mut sc = scene(&[(2.0, 2.0), (6.0, 2.0)]);
        lay(&mut sc, 0, &[(2.0, 2.0), (4.35, 2.0)]);
        lay(&mut sc, 0, &[(4.0, 2.0), (6.0, 2.0)]);
        assert_eq!(read(&sc), (0, 1, 0));
    }

    #[test]
    fn a_way_round_no_longer_than_a_joint_is_none() {
        // a track's last piece and a second piece from the same place to the same end, 0.3 mm each
        let mut sc = scene(&[(2.0, 2.0), (6.0, 2.0)]);
        lay(&mut sc, 0, &[(2.0, 2.0), (5.7, 2.0), (6.0, 2.0)]);
        lay(&mut sc, 0, &[(5.7, 2.0), (5.85, 2.05), (6.0, 2.0)]);
        assert_eq!(read(&sc), (0, 0, 0));
        // the same a millimetre long is track on track
        let mut sc = scene(&[(2.0, 2.0), (6.0, 2.0)]);
        lay(&mut sc, 0, &[(2.0, 2.0), (4.0, 2.0), (5.0, 2.0)]);
        lay(&mut sc, 0, &[(4.0, 2.0), (4.5, 2.05), (5.0, 2.0)]);
        assert_eq!(read(&sc), (0, 1, 0));
    }

    #[test]
    fn a_way_round_with_no_board_inside_it_is_track_on_track() {
        // a rounded corner and a square one laid on it: between the two there is only their copper
        let mut sc = scene(&[(2.0, 4.0), (5.0, 7.0)]);
        let net = sc.nets.iter().position(|n| n.name == "N").unwrap() as u16;
        lay(&mut sc, 0, &[(2.0, 4.0), (4.7, 4.0)]);
        let s = std::f64::consts::FRAC_1_SQRT_2;
        sc.copper.tracks.push(OldTrack { net, layer: 0, width: 0.2, path: vec![PathPiece::Arc([4.7, 4.0, 5.0 - 0.3 * (1.0 - s), 4.3 - 0.3 * s, 5.0, 4.3])], locked: false, drawn: false });
        lay(&mut sc, 0, &[(5.0, 4.3), (5.0, 7.0)]);
        assert_eq!(read(&sc), (0, 0, 0));
        lay(&mut sc, 0, &[(4.0, 4.0), (5.0, 4.0), (5.0, 5.0)]);
        let x = of_net(&sc, net, &HashMap::new());
        // (the two straight stretches that lie on the old straights, and the corner's way round)
        assert_eq!((x.loops.len(), x.twice.len(), x.bare.len()), (0, 3, 0));
        // the same square corner a millimetre out is a loop: there is board between the two
        let mut sc = scene(&[(2.0, 4.0), (5.0, 7.0)]);
        lay(&mut sc, 0, &[(2.0, 4.0), (4.0, 4.0), (5.0, 5.0), (5.0, 7.0)]);
        lay(&mut sc, 0, &[(4.0, 4.0), (5.0, 4.0), (5.0, 5.0)]);
        assert_eq!(read(&sc), (1, 0, 0));
        // two tracks side by side that touch along their edges have no board between them
        let mut sc = scene(&[(2.0, 4.0), (8.0, 4.0)]);
        lay(&mut sc, 0, &[(2.0, 4.0), (8.0, 4.0)]);
        lay(&mut sc, 0, &[(3.0, 4.0), (3.0, 4.2), (7.0, 4.2), (7.0, 4.0)]);
        assert_eq!(read(&sc).0, 0);
        // nor with a tenth of a millimetre between their edges, where the board lets copper have no gap
        // under 0.2 mm: such a gap is none on the board as made
        let mut sc = scene(&[(2.0, 4.0), (8.0, 4.0)]);
        lay(&mut sc, 0, &[(2.0, 4.0), (8.0, 4.0)]);
        lay(&mut sc, 0, &[(3.0, 4.0), (3.0, 4.3), (7.0, 4.3), (7.0, 4.0)]);
        assert_eq!(read(&sc), (0, 1, 0));
        // with 0.25 mm between them there is, and with the tenth where the fab's floor is 0.09 mm
        let mut sc = scene(&[(2.0, 4.0), (8.0, 4.0)]);
        lay(&mut sc, 0, &[(2.0, 4.0), (8.0, 4.0)]);
        lay(&mut sc, 0, &[(3.0, 4.0), (3.0, 4.45), (7.0, 4.45), (7.0, 4.0)]);
        assert_eq!(read(&sc), (1, 0, 0));
        let mut sc = scene(&[(2.0, 4.0), (8.0, 4.0)]);
        sc.rules.floors.clearance = Some(0.09);
        lay(&mut sc, 0, &[(2.0, 4.0), (8.0, 4.0)]);
        lay(&mut sc, 0, &[(3.0, 4.0), (3.0, 4.3), (7.0, 4.3), (7.0, 4.0)]);
        assert_eq!(read(&sc), (1, 0, 0));
    }

    #[test]
    fn track_on_track_has_the_same_place_whichever_track_is_taken_to_lie_on_the_other() {
        // two tracks side by side with their copper overlapping, read in the one order and the other
        let place = |first: [(f64, f64); 2], second: [(f64, f64); 2]| {
            let mut sc = scene(&[(2.0, 2.0), (8.0, 2.0)]);
            lay(&mut sc, 0, &first);
            lay(&mut sc, 0, &second);
            let net = sc.nets.iter().position(|n| n.name == "N").unwrap() as u16;
            let x = of_net(&sc, net, &HashMap::new());
            assert_eq!(x.twice.len(), 1);
            (x.twice[0].place, x.twice[0].a)
        };
        let (a, b) = ([(2.0, 2.0), (8.0, 2.0)], [(3.0, 2.1), (5.0, 2.1)]);
        let (one, other) = (place(a, b), place(b, a));
        assert_eq!(one.0, (3.0, 2.0, 5.0, 2.1));
        assert_eq!(one.0, other.0);
        assert!(one.1 != other.1);
        // and a way round with no board inside it, closed by the one piece or by the other
        let round = |order: [usize; 3]| {
            let pieces = [[(2.0, 2.0), (5.0, 2.0)], [(3.0, 2.0), (3.5, 2.15)], [(3.5, 2.15), (4.0, 2.0)]];
            let mut sc = scene(&[(2.0, 2.0), (5.0, 2.0)]);
            for k in order {
                lay(&mut sc, 0, &pieces[k]);
            }
            let net = sc.nets.iter().position(|n| n.name == "N").unwrap() as u16;
            let x = of_net(&sc, net, &HashMap::new());
            assert_eq!((x.loops.len(), x.twice.len()), (0, 1));
            (x.twice[0].place, x.twice[0].a)
        };
        let (one, other) = (round([0, 1, 2]), round([2, 1, 0]));
        assert_eq!(one.0, (3.0, 2.0, 4.0, 2.15));
        assert_eq!(one.0, other.0);
        assert!(one.1 != other.1);
    }

    #[test]
    fn the_board_inside_a_loop_may_lie_between_pads_and_vias() {
        // two straight tracks from one pad to another with 0.3 mm of board between them: the corners
        // of that board are where a track's edge meets a pad's
        let mut sc = scene(&[(2.0, 2.0), (6.0, 2.0)]);
        lay(&mut sc, 0, &[(2.0, 2.25), (6.0, 2.25)]);
        lay(&mut sc, 0, &[(2.0, 1.75), (6.0, 1.75)]);
        assert_eq!(read(&sc), (1, 0, 0));
        // the two tracks edge to edge: none between them
        let mut sc = scene(&[(2.0, 2.0), (6.0, 2.0)]);
        lay(&mut sc, 0, &[(2.0, 2.1), (6.0, 2.1)]);
        lay(&mut sc, 0, &[(2.0, 1.9), (6.0, 1.9)]);
        assert_eq!(read(&sc).0, 0);
        // a pad that fills what two tracks go round leaves none
        let mut sc = scene(&[(2.0, 2.0), (4.0, 2.25), (6.0, 2.0)]);
        lay(&mut sc, 0, &[(2.0, 2.0), (6.0, 2.0)]);
        lay(&mut sc, 0, &[(3.6, 2.0), (3.6, 2.5), (4.4, 2.5), (4.4, 2.0)]);
        assert_eq!(read(&sc).0, 0);
        // and so does a via: 0.6 by 0.5 mm of board in a way round, then a via that leaves only its corners
        let mut sc = scene(&[(2.0, 2.0), (6.0, 2.0)]);
        lay(&mut sc, 0, &[(2.0, 2.0), (6.0, 2.0)]);
        lay(&mut sc, 0, &[(3.6, 2.0), (3.6, 2.7), (4.4, 2.7), (4.4, 2.0)]);
        assert_eq!(read(&sc), (1, 0, 0));
        via(&mut sc, (4.0, 2.35));
        assert_eq!(read(&sc).0, 0);
        // a via that leaves 0.4 mm of board to each side of it leaves the two loops round those
        let mut sc = scene(&[(2.0, 2.0), (6.0, 2.0)]);
        lay(&mut sc, 0, &[(2.0, 2.0), (6.0, 2.0)]);
        lay(&mut sc, 0, &[(3.2, 2.0), (3.2, 2.6), (4.8, 2.6), (4.8, 2.0)]);
        assert_eq!(read(&sc), (1, 0, 0));
        via(&mut sc, (4.0, 2.3));
        assert_eq!(read(&sc).0, 2);
    }

    #[test]
    fn a_via_with_no_track_and_no_pad_on_it_is_bare() {
        let mut sc = scene(&[(2.0, 2.0), (6.0, 2.0)]);
        lay(&mut sc, 0, &[(2.0, 2.0), (6.0, 2.0)]);
        via(&mut sc, (4.0, 2.0)); // on the track
        via(&mut sc, (6.2, 2.0)); // in a pad
        via(&mut sc, (4.0, 5.0)); // on nothing
        let net = sc.nets.iter().position(|n| n.name == "N").unwrap() as u16;
        let x = of_net(&sc, net, &HashMap::new());
        assert_eq!(x.bare, vec![(4.0, 5.0)]);
        assert_eq!(x.loops.len(), 0);
    }

    #[test]
    fn tracks_that_meet_in_a_pad_or_a_via_close_no_loop_there() {
        // a track through a pad written as the two tracks that end in it, off the pad's middle; a
        // third track that ends at the pad's edge; and three short pieces round a via's middle
        let mut sc = scene(&[(2.0, 2.0), (5.0, 2.0), (9.0, 2.0), (5.0, 6.0)]);
        lay(&mut sc, 0, &[(2.0, 2.0), (5.1, 2.0)]);
        lay(&mut sc, 0, &[(5.1, 2.0), (9.0, 2.0)]);
        lay(&mut sc, 0, &[(5.0, 6.0), (5.0, 2.25)]);
        via(&mut sc, (7.0, 2.0));
        lay(&mut sc, 1, &[(7.0, 2.0), (7.1, 2.1), (7.2, 2.1), (7.2, 4.0)]);
        assert_eq!(read(&sc), (0, 0, 0));
    }

    #[test]
    fn a_loop_fresh_copper_closes_is_marked_fresh() {
        let mut sc = scene(&[(2.0, 2.0), (6.0, 2.0)]);
        lay(&mut sc, 0, &[(2.0, 2.0), (2.0, 5.0), (6.0, 5.0), (6.0, 2.0)]);
        let net = sc.nets.iter().position(|n| n.name == "N").unwrap() as u16;
        let came = of_net(&sc, net, &HashMap::new());
        assert_eq!(came.loops.len(), 0);
        lay(&mut sc, 0, &[(2.0, 2.0), (6.0, 2.0)]);
        let x = of_net(&sc, net, &came.keys);
        assert_eq!(x.loops.len(), 1);
        assert!(x.loops[0].fresh && x.loops[0].at == (4.0, 2.0), "closed at {:?}", x.loops[0].at);
    }
}
