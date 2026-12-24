//! Differential pairs: two nets that run side by side.
//!
//! A pair runs between two parts that both of its nets have a pad on (a connector or its ESD array, the
//! chip). Between them the two tracks are one thing in the negotiation: a centre line, found by the
//! search for a net of its own that has no pad and keeps half the pair's breadth more from everything
//! than a plain net does, and the two tracks drawn off that line, one to each side, the pair's gap apart
//! (`Trunk`). The line pays for what it runs through like any path, so the pair and its neighbours
//! settle who gives way by price; lifting either net of the pair lifts both, and both are routed again
//! together, the first of them (the lead) finding the line.
//!
//! The rule: a pair is a pair from pad to pad. At each of its two parts the two pads have a port: the
//! point on the line midway between them, square to the line from one pad to the other, where two
//! tracks that leave the pads straight out and then turn 45 degrees toward each other are the pair's
//! gap apart (`port`). The centre line runs from a port at one part to a port at the other, and each
//! net's track is one track from its pad to its pad: out of the pad, the 45, the run beside the centre
//! line, the 45, into the pad. Which side a net is on is where its pad lies at each end. The two pads
//! are in the net's tree from the start, and every other pad of the net goes to the nearer.
//!
//! What this is not: the pair stays on one layer between its two parts, and a pair whose pads lie the
//! other way round at one end than at the other is not laid (no via swaps its two tracks): such a pair
//! is routed as two nets, and the plan says so. Its two halves are not made the same length (the plan
//! gives the difference). A pair that is laid stays a pair: a pad of its nets that then finds no way
//! is open, and said.

use super::solve::Ask;
use super::{Node, Router, Track};
use crate::geom::hypot;
use crate::scene::{Class, Net, Scene};

type Pt = (f64, f64);

pub(crate) struct Duo {
    pub name: String,
    pub p: u16,
    pub n: u16,
    /// the pad-less net the centre line is searched as
    pub centre: u16,
    pub layer: usize,
    pub width: f64,
    pub gap: f64,
    /// at each of the two parts the pair runs between: the pad of p, the pad of n
    pub ends: [(usize, usize); 2],
    /// how often the pair found no way side by side among the copper that stood then
    pub fails: u32,
    /// given up: its nets are routed as two nets from here on
    pub off: bool,
    /// what the plan says of it
    pub said: String,
    /// where its two tracks found no way at the last try because the board itself leaves them none,
    /// by either hand: the other nets with track or a via that stays on the rim of what the tracks
    /// can reach (`Router::shut_by`), the net with the most of the rim first. Empty after any other
    /// try.
    pub shut: Vec<u16>,
}

/// A net's half of its pair: the track from pad to pad, the two pads it joins, and the nodes that stand
/// on it, each with the point of the track it stands for: another pad of the net may be joined to the
/// track at any of them.
#[derive(Clone)]
pub struct Trunk {
    pub track: Track,
    pub pads: [usize; 2],
    pub on: Vec<(Node, Pt)>,
}

/// The port of two pads, `cp` and `cn`, on the side `out` points to (a unit vector square to the line
/// from one pad to the other): each pad's track runs straight out as far as `t0` from the pads' line,
/// then at 45 degrees toward the middle (or away from it, where the pads are nearer each other than
/// the pair's tracks) until the two are `2 * d` apart, middle to middle. The port is the point midway
/// between them there. `lean` 0: both tracks turn, and the port is in front of the middle between the
/// pads. `lean` -1: p's track runs straight on and n's alone turns, over to it, so the port is in front
/// of p's pad, the pair's half pitch to n's side; 1: the same with n's straight. Returns the port, and
/// where each track turns: p's, n's.
pub(crate) fn port(cp: Pt, cn: Pt, out: Pt, t0: f64, d: f64, lean: f64) -> (Pt, [Pt; 2]) {
    let m = ((cp.0 + cn.0) / 2.0, (cp.1 + cn.1) / 2.0);
    let sep = hypot(cn.0 - cp.0, cn.1 - cp.1);
    let (row, half) = (((cn.0 - cp.0) / sep, (cn.1 - cp.1) / sep), sep / 2.0 - d);
    let (conv, side) = (half.abs() * (1.0 + lean.abs()), half * lean);
    let q = (m.0 + out.0 * (t0 + conv) + row.0 * side, m.1 + out.1 * (t0 + conv) + row.1 * side);
    (q, [(cp.0 + out.0 * t0, cp.1 + out.1 * t0), (cn.0 + out.0 * t0, cn.1 + out.1 * t0)])
}

/// A centre line found from a port's node on, begun at the port itself: it leaves the port `q` straight
/// out (`out`) and turns once, less than 90 degrees, onto the first leg of the found line that heads
/// outward and whose own line crosses the way out ahead of the port. What the search drew between the
/// port and that leg (its first node, a step aside before a slant) is gone. A line with no such leg
/// keeps its points, after the port.
fn lead(pts: &mut Vec<Pt>, q: Pt, out: Pt) {
    for i in 0..pts.len().saturating_sub(1) {
        let (a, b) = (pts[i], pts[i + 1]);
        let (v, l) = ((b.0 - a.0, b.1 - a.1), hypot(b.0 - a.0, b.1 - a.1));
        if l < 1e-9 || (v.0 * out.0 + v.1 * out.1) / l <= 1e-6 {
            continue;
        }
        let det = out.0 * v.1 - out.1 * v.0;
        // (a leg along the way out, on the port's own line or a hair beside it: the line runs to its far end)
        let x = if det.abs() < 1e-9 * l {
            let side = ((a.0 - q.0) * out.1 - (a.1 - q.1) * out.0).abs();
            if side > 1e-6 {
                continue;
            }
            b
        } else {
            // q + out * t = a + v * u
            let (t, u) = (((a.0 - q.0) * v.1 - (a.1 - q.1) * v.0) / det, ((a.0 - q.0) * out.1 - (a.1 - q.1) * out.0) / det);
            if t < -1e-9 || u > 1.0 - 1e-9 {
                continue;
            }
            (q.0 + out.0 * t, q.1 + out.1 * t)
        };
        pts.drain(..=i);
        if hypot(x.0 - pts[0].0, x.1 - pts[0].1) > 1e-7 {
            pts.insert(0, x);
        }
        if hypot(x.0 - q.0, x.1 - q.1) > 1e-7 {
            pts.insert(0, q);
        }
        return;
    }
    pts.insert(0, q);
}

/// What an end of a pair with no port wants of (`Router::ports_why`).
#[derive(Default)]
struct NoPort {
    /// one of its two pads is narrower than the pair's track
    narrow: bool,
    /// the two tracks have their way out of the pads, and the middle line no node to begin on within
    /// this far of them, mm (0: the two tracks have no way out)
    far: f64,
    /// the nets whose pads or fixed copper stand too near that line (0: what has no net)
    by: Vec<u16>,
}

/// A port on the board: the point, the way out, the node the centre line starts from, and where the
/// two tracks turn.
struct Port {
    q: Pt,
    out: Pt,
    node: (usize, usize),
    turn: [Pt; 2],
}

/// The two ends a pair runs between: the two farthest apart of the parts both nets have a pad on, with
/// the pad of each net there (the nearest two, where a part has more); or the one part they share and
/// the two pads their legs end on.
fn ends(sc: &Scene, p: usize, n: usize) -> Option<[(usize, usize); 2]> {
    let mut shared: Vec<(usize, usize)> = Vec::new();
    for &a in &sc.nets[p].pads {
        let ref_ = &sc.pads[a].ref_;
        if ref_.is_empty() || shared.iter().any(|e| sc.pads[e.0].ref_ == *ref_) {
            continue;
        }
        let mut best: Option<(f64, usize, usize)> = None;
        for &x in sc.nets[p].pads.iter().filter(|&&x| sc.pads[x].ref_ == *ref_) {
            for &y in sc.nets[n].pads.iter().filter(|&&y| sc.pads[y].ref_ == *ref_) {
                let d = hypot(sc.pads[x].x - sc.pads[y].x, sc.pads[x].y - sc.pads[y].y);
                if best.map_or(true, |b| d < b.0) {
                    best = Some((d, x, y));
                }
            }
        }
        if let Some((_, x, y)) = best {
            shared.push((x, y));
        }
    }
    // One part shared: the pair leaves that part's two pins, and its other end is where its legs end,
    // each on a pad of its own (the nearest two of the two nets' other pads), as long as the legs head
    // the same way: those two pads nearer each other than they are to the pins the pair leaves.
    if shared.len() == 1 {
        let ref_ = &sc.pads[shared[0].0].ref_;
        let mut best: Option<(f64, usize, usize)> = None;
        let here = |q: usize| sc.pads[q].ref_ != *ref_;
        for &x in sc.nets[p].pads.iter().filter(|&&x| here(x)) {
            for &y in sc.nets[n].pads.iter().filter(|&&y| here(y)) {
                let d = hypot(sc.pads[x].x - sc.pads[y].x, sc.pads[x].y - sc.pads[y].y);
                if best.map_or(true, |b| d < b.0) {
                    best = Some((d, x, y));
                }
            }
        }
        let (d, x, y) = best?;
        let near = ((sc.pads[shared[0].0].x + sc.pads[shared[0].1].x) / 2.0, (sc.pads[shared[0].0].y + sc.pads[shared[0].1].y) / 2.0);
        let far = ((sc.pads[x].x + sc.pads[y].x) / 2.0, (sc.pads[x].y + sc.pads[y].y) / 2.0);
        if d >= hypot(far.0 - near.0, far.1 - near.1) {
            return None;
        }
        return Some([shared[0], (x, y)]);
    }
    if shared.len() < 2 {
        return None;
    }
    let mid = |e: &(usize, usize)| ((sc.pads[e.0].x + sc.pads[e.1].x) / 2.0, (sc.pads[e.0].y + sc.pads[e.1].y) / 2.0);
    let (mut bi, mut bj, mut bd) = (0, 1, -1.0);
    for i in 0..shared.len() {
        for j in i + 1..shared.len() {
            let (a, b) = (mid(&shared[i]), mid(&shared[j]));
            let d = hypot(a.0 - b.0, a.1 - b.1);
            if d > bd {
                (bi, bj, bd) = (i, j, d);
            }
        }
    }
    Some([shared[bi], shared[bj]])
}

/// A pair's own sizes: its width, its gap, which is no less than the clearance between its nets, and
/// that clearance.
fn sizes(sc: &Scene, i: usize) -> (f64, f64, f64) {
    let (p, n) = (sc.pairs[i].p as usize, sc.pairs[i].n as usize);
    let clr = sc.rules.clearance.max(sc.nets[p].clearance).max(sc.nets[n].clearance);
    let width = sc.pairs[i].width.unwrap_or(sc.nets[p].width.max(sc.nets[n].width));
    // (the two keep from each other what any two nets do: where a rule between their classes asks more
    // than their clearance, that)
    let apart = clr.max(super::pairs::between(sc, sc.nets[p].netclass, sc.nets[n].netclass));
    (width, sc.pairs[i].gap.unwrap_or(apart).max(apart), clr)
}

/// How far the board's own copper carries a pair side by side, in mm: the straight track of its one
/// net that lies along straight track of the other on the same layer, the two middle lines the
/// pair's width and its gap apart from end to end of the stretch they share. To `geom::SLACK`, which
/// is what the rounding of a board that is written is let. Two nets of a pair that were routed as
/// two nets lie a grid step or more apart, and carry none unless that is the pair's own pitch.
pub(crate) fn carried(sc: &Scene, i: usize) -> f64 {
    let (p, n) = (sc.pairs[i].p, sc.pairs[i].n);
    let (width, gap, _) = sizes(sc, i);
    let pitch = width + gap;
    let lines = |net: u16| -> Vec<(usize, Pt, Pt)> {
        sc.copper.tracks.iter().filter(|t| t.net == net && !t.drawn).flat_map(|t| t.path.iter().filter_map(move |q| match q {
            crate::scene::PathPiece::Line(v) => Some((t.layer, (v[0], v[1]), (v[2], v[3]))),
            _ => None,
        })).collect()
    };
    let (of_p, of_n) = (lines(p), lines(n));
    let mut mm = 0.0;
    for &(la, a0, a1) in &of_p {
        let len = hypot(a1.0 - a0.0, a1.1 - a0.1);
        if len < crate::geom::SLACK {
            continue;
        }
        let u = ((a1.0 - a0.0) / len, (a1.1 - a0.1) / len);
        // (a point of the other net's piece: how far along this piece it lies, and how far to its left)
        let at = |q: Pt| ((q.0 - a0.0) * u.0 + (q.1 - a0.1) * u.1, (q.1 - a0.1) * u.0 - (q.0 - a0.0) * u.1);
        for &(_, b0, b1) in of_n.iter().filter(|b| b.0 == la) {
            let ((s0, e0), (s1, e1)) = (at(b0), at(b1));
            let (lo, hi) = (s0.min(s1).max(0.0), s0.max(s1).min(len));
            if hi - lo <= crate::geom::SLACK {
                continue;
            }
            // (the other piece's distance at the two ends of the stretch they share)
            let off = |s: f64| e0 + (e1 - e0) * (s - s0) / (s1 - s0);
            let (d0, d1) = (off(lo), off(hi));
            if d0 * d1 > 0.0 && (d0.abs() - pitch).abs() <= crate::geom::SLACK && (d1.abs() - pitch).abs() <= crate::geom::SLACK {
                mm += hi - lo;
            }
        }
    }
    mm
}

/// The pairs of the scene that can be routed side by side, each with a net of its own for its centre
/// line added to the scene; and what the plan says of those that cannot: (net, why).
pub(crate) fn plan(sc: &mut Scene, skip: bool) -> (Vec<Duo>, Vec<(u16, String)>) {
    let (mut duos, mut not) = (Vec::new(), Vec::new());
    if skip {
        return (duos, not);
    }
    let nl = sc.layers.len();
    for i in 0..sc.pairs.len() {
        let (p, n) = (sc.pairs[i].p as usize, sc.pairs[i].n as usize);
        if !sc.nets[p].wanted() || !sc.nets[n].wanted() || sc.nets[p].plane.is_some() || sc.nets[n].plane.is_some() {
            continue;
        }
        let two = |why: String| (p as u16, format!("routed as two nets, not as a pair: {}", why));
        // a pair the board already carries track of is a designer's, or an earlier run's: what is open of
        // it is finished as two nets, and no second run is laid beside the first
        if sc.copper.tracks.iter().any(|t| !t.drawn && (t.net as usize == p || t.net as usize == n)) {
            not.push((p as u16, "the board carries track of it already: no pair is laid, and what is open of it is routed as two nets".into()));
            continue;
        }
        let Some(e) = ends(sc, p, n) else {
            not.push(two("its two nets share no part, or share one and their legs end further apart than they run".into()));
            continue;
        };
        let side = |q: usize| if sc.pads[q].tht { None } else { Some(if sc.pads[q].back { nl - 1 } else { 0 }) };
        let sides: Vec<usize> = [e[0].0, e[0].1, e[1].0, e[1].1].iter().filter_map(|&q| side(q)).collect();
        let layer = sides.first().copied().unwrap_or(0);
        if sides.iter().any(|&l| l != layer) {
            not.push(two("its pads are on both sides of the board, and a pair is kept to one layer".into()));
            continue;
        }
        if sc.nets.iter().any(|x| x.plane == Some(layer)) || [p, n].iter().any(|&x| sc.nets[x].keep != 0 && sc.nets[x].keep & (1 << layer) == 0) {
            not.push(two(format!("its pads' layer, {}, is not open to its tracks", sc.layers[layer])));
            continue;
        }
        let (width, gap, clr) = sizes(sc, i);
        // the centre line's net keeps from everything what the outer edge of either track must: half the
        // pair's breadth more than the clearance. It is searched at the narrowest a track of its width is
        // drawn (`Router::w_min`), so it keeps the difference to its full width too: the pair is never narrowed.
        let narrow = {
            let w = width.min(sc.rules.track);
            match sc.rules.floors.track {
                Some(f) if f > 0.0 && f < w => f,
                _ => w,
            }
        };
        let centre = sc.nets.len() as u16;
        let mut line = Net::plain(format!("{} (centre line)", sc.pairs[i].name), Class::Signal, width, clr + (width + gap) / 2.0 + 0.01 + (width - narrow) / 2.0);
        // (kept to the pair's layer: its search never looks on another)
        line.keep = 1 << layer;
        sc.nets.push(line);
        duos.push(Duo { name: sc.pairs[i].name.clone(), p: p as u16, n: n as u16, centre, layer, width, gap, ends: e, fails: 0, off: false, said: String::new(), shut: Vec::new() });
    }
    (duos, not)
}

/// A line of points drawn `d` to its left (negative: to its right). On the inside of a turn the corner
/// is mitred; on the outside it is cut flat, so that no point of the drawn line is further than `d`
/// from the line it is drawn beside. None where a run is too short for its corners at that distance.
fn beside(pts: &[Pt], d: f64) -> Option<Vec<Pt>> {
    let k = pts.len();
    let dir = |i: usize| {
        let (a, b) = (pts[i], pts[i + 1]);
        let l = hypot(b.0 - a.0, b.1 - a.1);
        ((b.0 - a.0) / l, (b.1 - a.1) / l)
    };
    let left = |u: Pt| (-u.1, u.0);
    let mut out = Vec::with_capacity(k + 2);
    // (the run each point of `out` starts, to see below that it still points the way it did)
    let mut run_of: Vec<usize> = Vec::with_capacity(k + 2);
    for j in 0..k {
        if j == 0 || j == k - 1 {
            let m = left(dir(if j == 0 { 0 } else { k - 2 }));
            out.push((pts[j].0 + m.0 * d, pts[j].1 + m.1 * d));
            run_of.push(j);
            continue;
        }
        let (u, v) = (dir(j - 1), dir(j));
        let (a, b) = (left(u), left(v));
        let s = 1.0 + a.0 * b.0 + a.1 * b.1;
        if s < 0.3 {
            return None; // a turn too sharp
        }
        // a turn to the left has its inside on the left
        let turn = u.0 * v.1 - u.1 * v.0;
        if turn * d >= 0.0 {
            out.push((pts[j].0 + (a.0 + b.0) / s * d, pts[j].1 + (a.1 + b.1) / s * d));
            run_of.push(j);
        } else {
            out.push((pts[j].0 + a.0 * d, pts[j].1 + a.1 * d));
            run_of.push(usize::MAX);
            out.push((pts[j].0 + b.0 * d, pts[j].1 + b.1 * d));
            run_of.push(j);
        }
    }
    for i in 0..out.len() - 1 {
        if run_of[i] == usize::MAX {
            continue;
        }
        let (u, v) = (dir(run_of[i]), (out[i + 1].0 - out[i].0, out[i + 1].1 - out[i].1));
        if u.0 * v.0 + u.1 * v.1 <= 1e-6 {
            return None;
        }
    }
    Some(out)
}

/// A line with each step too short for a track `d` beside it made one corner. Between two turns the same
/// way the inner track loses `d tan(turn / 2)` at each end of the step; a step no longer than that has no
/// inner side, and the line that goes in and the line that comes out meet at one point instead.
fn tidy(mut pts: Vec<Pt>, d: f64) -> Vec<Pt> {
    let unit = |a: Pt, b: Pt| {
        let l = hypot(b.0 - a.0, b.1 - a.1);
        ((b.0 - a.0) / l, (b.1 - a.1) / l)
    };
    let mut j = 1;
    while j + 2 < pts.len() {
        let (p, a, b, q) = (pts[j - 1], pts[j], pts[j + 1], pts[j + 2]);
        let (u, v, w) = (unit(p, a), unit(a, b), unit(b, q));
        let (t0, t1) = (u.0 * v.1 - u.1 * v.0, v.0 * w.1 - v.1 * w.0);
        let half_tan = |s: f64, c: f64| s.abs() / (1.0 + c);
        let lost = d * (half_tan(t0, u.0 * v.0 + u.1 * v.1) + half_tan(t1, v.0 * w.0 + v.1 * w.1));
        let across = u.0 * w.1 - u.1 * w.0;
        if t0 * t1 > 0.0 && hypot(b.0 - a.0, b.1 - a.1) <= lost && across.abs() > 1e-9 {
            // where the line through p and a meets the line through b and q
            let t = ((b.0 - a.0) * w.1 - (b.1 - a.1) * w.0) / across;
            pts[j] = (a.0 + u.0 * t, a.1 + u.1 * t);
            pts.remove(j + 1);
            j = j.saturating_sub(1).max(1);
        } else {
            j += 1;
        }
    }
    pts
}

fn length(pts: &[Pt]) -> f64 {
    pts.windows(2).map(|w| hypot(w[1].0 - w[0].0, w[1].1 - w[0].1)).sum()
}

impl Router {
    /// The pair a net is in, while that pair is still routed side by side.
    pub(crate) fn duo_of(&self, net: u16) -> Option<usize> {
        self.duos.iter().position(|d| !d.off && (d.p == net || d.n == net))
    }

    /// The pairs as the route left them: each with its two nets, whether its two tracks stand side by
    /// side (`Job::trunk`), and, where they found no way because the board itself leaves them none,
    /// the nets with track or a via that stays on the rim of what they can reach (`Duo::shut`).
    pub(crate) fn pairs_left(&self) -> Vec<(u16, u16, bool, Vec<u16>)> {
        self.duos.iter().map(|d| (d.p, d.n, [d.p, d.n].iter().all(|&k| self.net_job(k).map_or(false, |j| self.jobs[j].trunk.is_some())), d.shut.clone())).collect()
    }

    /// The job that routes a net's pads (`net::NET`).
    pub(crate) fn net_job(&self, net: u16) -> Option<usize> {
        self.jobs.iter().position(|j| j.net == net && j.kind.name == super::net::NET.name)
    }

    /// A net's half of its pair's run, on the board and in its job.
    pub(crate) fn stand_trunk(&mut self, j: usize) {
        let Some(t) = self.jobs[j].trunk.clone() else { return };
        self.stand(j, std::slice::from_ref(&t.track));
        self.jobs[j].tracks.push(t.track);
        self.jobs[j].moved.extend(t.on);
    }

    /// The ports of a pair's two pads at one part (`port`): on the side of the line between the pads
    /// that is out of their part (either side, for pads level with the part's middle), where the board leaves the two tracks room to come out of the pads so: each no wider than
    /// its pad, and clear of everything fixed.
    fn ports(&self, di: usize, e: (usize, usize), leans: bool) -> Vec<Port> {
        self.ports_why(di, e, leans, None)
    }

    /// `ports`, and for an end that has none what it wants of (`NoPort`).
    fn ports_why(&self, di: usize, e: (usize, usize), leans: bool, mut why: Option<&mut NoPort>) -> Vec<Port> {
        let (net, layer, w, gap) = { let d = &self.duos[di]; (d.centre, d.layer, d.width, d.gap) };
        let (p, n) = (self.duos[di].p, self.duos[di].n);
        let (d, half, pitch) = ((w + gap) / 2.0, w / 2.0, self.f.pitch);
        let (cp, cn) = ((self.sc.pads[e.0].x, self.sc.pads[e.0].y), (self.sc.pads[e.1].x, self.sc.pads[e.1].y));
        let sep = hypot(cn.0 - cp.0, cn.1 - cp.1);
        let mut out = Vec::new();
        if sep < 1e-6 || self.pad_width(e.0) < w - 1e-9 || self.pad_width(e.1) < w - 1e-9 {
            if let Some(y) = why.as_deref_mut() {
                y.narrow = true;
            }
            return out;
        }
        let row = ((cn.0 - cp.0) / sep, (cn.1 - cp.1) / sep);
        let t_min = self.t_min(net);
        // (the centre line keeps the pair's half breadth and its clearance from the pads it leaves: its
        // first node is no further out than that, past the port)
        let far = sep + 4.0 * d + 2.0 * self.net_clr(net);
        for s in [1.0, -1.0] {
            let a = (-row.1 * s, row.0 * s);
            // (out of the part: where the pads lie to one side of their part's middle, the port is on that
            // side, and no pair comes at its pads from under the part or round it)
            let side = |q: usize| a.0 * (self.sc.pads[q].x - self.sc.pads[q].fx) + a.1 * (self.sc.pads[q].y - self.sc.pads[q].fy);
            if side(e.0) + side(e.1) < -1e-6 {
                continue;
            }
            // how far out each pad's copper goes, and the further of the two
            let edge = |q: usize, c: Pt| (1..).map(|k| k as f64 * 0.01).find(|t| self.sc.pads[q].shape.dist(c.0 + a.0 * t, c.1 + a.1 * t) > 0.0 || *t > 100.0).unwrap();
            // (the turn begins at the pads' ends where that is clear, else the first step further out that is)
            let t_edge = edge(e.0, cp).max(edge(e.1, cn));
            let clear = |own: u16, pts: [Pt; 3]| pts.windows(2).all(|x| hypot(x[1].0 - x[0].0, x[1].1 - x[0].1) < 1e-7 || self.statics.track_clear(x[0], x[1], half, self.net_clr(own), 1 << layer, own));
            // (a port in front of the middle, and one in front of each pad where the pads are not at the
            // pair's own pitch: the line comes to whichever it reaches the sooner)
            for lean in [0.0, -1.0, 1.0] {
            if lean != 0.0 && (!leans || (sep / 2.0 - d).abs() < pitch) {
                continue;
            }
            // (the straight track comes into its pad anywhere across it that it lies wholly on the pad:
            // by a grid step either way from the pad's middle to its sides)
            let across: Vec<f64> = if lean == 0.0 {
                vec![0.0]
            } else {
                let (q, c) = if lean < 0.0 { (e.0, cp) } else { (e.1, cn) };
                let reach = |dir: f64| (1..).map(|k| k as f64 * 0.01).find(|t| self.sc.pads[q].shape.dist(c.0 + row.0 * dir * t, c.1 + row.1 * dir * t) > 0.0 || *t > 100.0).unwrap() - half;
                let steps = |dir: f64| (1..=(reach(dir).max(0.0) / pitch) as usize).map(move |k| dir * k as f64 * pitch);
                std::iter::once(0.0).chain(steps(1.0)).chain(steps(-1.0)).collect()
            };
            for by in across {
            let (sp, sn) = (if lean < 0.0 { (cp.0 + row.0 * by, cp.1 + row.1 * by) } else { cp }, if lean > 0.0 { (cn.0 + row.0 * by, cn.1 + row.1 * by) } else { cn });
            if hypot(sn.0 - sp.0, sn.1 - sp.1) < 1e-6 {
                continue;
            }
            let fit = (0..=(far / pitch) as usize).map(|k| port(sp, sn, a, t_edge + k as f64 * pitch, d, lean)).find(|(q, turn)| {
                let ends = [(q.0 - row.0 * d, q.1 - row.1 * d), (q.0 + row.0 * d, q.1 + row.1 * d)];
                clear(p, [cp, turn[0], ends[0]]) && clear(n, [cn, turn[1], ends[1]])
            });
            let Some((q, turn)) = fit else { continue };
            // (the first clear node out from the port and no nearer it than the pair's half pitch: the line
            // leaves the port forward, and two tracks `d` either side of it have no room to turn sooner, the
            // inner one's corner standing d * tan(turn / 2) before the line's)
            let node = (0..=(far / pitch) as usize).map(|k| self.f.node_near(q.0 + a.0 * k as f64 * pitch, q.1 + a.1 * k as f64 * pitch)).find(|&(x, y)| x > 0 && y > 0 && x + 1 < self.f.w && y + 1 < self.f.h && self.sroom(self.f.idx(layer, y, x), net) >= t_min && (self.f.wx(x) - q.0) * a.0 + (self.f.wy(y) - q.1) * a.1 >= d - 1e-9);
            // (the two tracks have their way out of the pads, and the line no node: what stands too near it)
            if let (None, Some(y)) = (node, why.as_deref_mut()) {
                y.far = far;
                for k in 0..=(far / pitch) as usize {
                    let (x, yy) = self.f.node_near(q.0 + a.0 * k as f64 * pitch, q.1 + a.1 * k as f64 * pitch);
                    if x > 0 && yy > 0 && x + 1 < self.f.w && yy + 1 < self.f.h {
                        let ci = self.f.idx(layer, yy, x);
                        let c = &self.f.cells[ci];
                        if crate::field::sdist(c, net) < t_min && !y.by.contains(&c.sn1) {
                            y.by.push(c.sn1);
                        }
                        // (and the net a rule between classes keeps the line further from)
                        if let Some(n) = self.f.pair_by(ci, net, self.foes(net), t_min).filter(|n| !y.by.contains(n)) {
                            y.by.push(n);
                        }
                    }
                }
            }
            if let Some(node) = node.filter(|k| out.iter().all(|o: &Port| o.node != *k)) {
                out.push(Port { q, out: a, node, turn });
            }
            }
            }
        }
        out
    }

    /// A pair one of whose ends has no port (`ports`) is routed as two nets, and the plan says so. The
    /// ports are a matter of the pads and the fixed copper alone: true before anything is routed.
    pub(crate) fn no_ports(&mut self, di: usize) -> bool {
        let e = self.duos[di].ends;
        if self.duos[di].off || e.iter().all(|&e| !self.ports(di, e, true).is_empty()) {
            return false;
        }
        self.duos[di].said = format!("routed as two nets, not as a pair: {}", self.no_port(di, true));
        self.duos[di].off = true;
        true
    }

    /// What is said of a pair an end of which has no port (`ports`): for each such end its two pads and
    /// what the port wants of there. A pad narrower than the pair's track; or the two tracks, straight
    /// out of the pads and turned to the pair's pitch, not clear of what stays; or those clear, and no
    /// place for the run side by side to begin: its middle line, which keeps the pair's half breadth
    /// more than its clearance from everything, the pair's own other pads too, has no node clear of
    /// what stays, as far out as a port is looked for.
    fn no_port(&self, di: usize, leans: bool) -> String {
        let name = |p: usize| format!("{}.{}", self.sc.pads[p].ref_, self.sc.pads[p].num);
        let mut said: Vec<String> = Vec::new();
        for &e in self.duos[di].ends.iter() {
            let mut y = NoPort::default();
            if !self.ports_why(di, e, leans, Some(&mut y)).is_empty() {
                continue;
            }
            let pads = format!("{} and {}", name(e.0), name(e.1));
            said.push(if y.narrow {
                format!("of {} one is narrower than the pair's {:.2} mm track", pads, self.duos[di].width)
            } else if y.far > 0.0 {
                let of: Vec<&str> = y.by.iter().map(|&n| if n == 0 { "what has no net" } else { self.sc.nets[n as usize].name.as_str() }).collect();
                format!("out of {} the two tracks have room, and their run side by side has no place to begin within {:.1} mm: pads or copper that stay stand too near its middle line{}", pads, y.far, if of.is_empty() { String::new() } else { format!(" (of {})", of.join(", ")) })
            } else {
                format!("the two tracks, drawn straight out of {} and turned to run side by side, are not clear of the pads and the copper that stay there", pads)
            });
        }
        said.join("; ")
    }

    /// Both nets of a pair, routed together: the two tracks from pad to pad (`lay_duo`), then each net's
    /// other pads. `pj`, `nj`: the jobs of the pair's two nets, the lead's first. A pair that finds no
    /// way side by side three times running is routed as two nets, and the plan says why.
    pub(crate) fn route_duo(&mut self, di: usize, pj: usize, nj: usize) {
        // (both nets' jobs are laid here, whichever of the two is being routed: a try of `mend` has
        // touched both)
        self.touch(pj);
        self.touch(nj);
        // (the mate stands or falls with the lead)
        if self.jobs[nj].done || !self.jobs[nj].objs.is_empty() {
            self.lift(nj);
        }
        let laid = self.lay_duo(di, pj, nj);
        // (the board leaves it no way, and a net the move can take up has track or a via on the rim
        // of what it can reach: the move routes again with that net up, and nothing more is routed
        // here, `Scene::lifts`)
        if !laid && self.duos[di].shut.iter().any(|k| self.sc.lifts.contains(k)) {
            self.halt = true;
            return;
        }
        self.route_tree(pj);
        self.route_tree(nj);
        if !laid {
            // no room at its pads, or no way at all: given up at once. Not laid for the copper that stands
            // today: given up the third time
            self.duos[di].fails += 1;
            self.duos[di].off |= self.duos[di].fails >= 3;
            return;
        }
        for (a, b) in [(pj, nj), (nj, pj)] {
            if !self.deps[a].contains(&b) {
                self.deps[a].push(b);
            }
        }
    }

    /// The run of a pair side by side: its centre line found, the two tracks drawn off it and stood on
    /// the board, one in each net's job (`Job::trunk`). False when the pair has no such run here; what
    /// the plan says of it is in `Duo::said` either way.
    fn lay_duo(&mut self, di: usize, pj: usize, nj: usize) -> bool {
        // (a line found from a port in front of one pad whose two tracks cannot be drawn beside it is looked
        // for again from the ports in front of the middle alone)
        let (laid, undrawn) = self.lay_duo_from(di, pj, nj, true);
        let e = self.duos[di].ends;
        if laid || !undrawn || e.iter().all(|&e| self.ports(di, e, true).len() == self.ports(di, e, false).len()) {
            return laid;
        }
        self.lay_duo_from(di, pj, nj, false).0
    }

    /// `lay_duo` with the ports in front of each pad (`leans`) or without them: (laid, a line was found
    /// and its two tracks could not be drawn).
    fn lay_duo_from(&mut self, di: usize, pj: usize, nj: usize, leans: bool) -> (bool, bool) {
        let (net, layer, w, gap, e) = { let d = &self.duos[di]; (d.centre, d.layer, d.width, d.gap, d.ends) };
        let (p, n) = (self.duos[di].p, self.duos[di].n);
        let d = (w + gap) / 2.0;
        let two = |why: String| format!("routed as two nets, not as a pair: {}", why);
        // (what an earlier try said of the rim is not this try's to say)
        self.duos[di].shut.clear();
        // the ports at each end: the centre line runs from one of the first part's to one of the second's
        let (from, to) = (self.ports(di, e[0], leans), self.ports(di, e[1], leans));
        if from.is_empty() || to.is_empty() {
            self.duos[di].said = two(self.no_port(di, leans));
            self.duos[di].off = true;
            return (false, false);
        }
        // A port has a hand: which of the two nets is on the left of a line that leaves it. The line ends
        // on a port of the same hand as it began on (seen the way the line runs), or its two tracks would
        // have to cross: so the way is looked for hand by hand, and the shorter that touches nothing is taken
        let hand = |q: &Port, e: (usize, usize), s: f64| (q.out.0 * (self.sc.pads[e.0].y - self.sc.pads[e.1].y) - q.out.1 * (self.sc.pads[e.0].x - self.sc.pads[e.1].x)) * s > 0.0;
        let (hf, ht): (Vec<bool>, Vec<bool>) = (from.iter().map(|q| hand(q, e[0], 1.0)).collect(), to.iter().map(|q| hand(q, e[1], -1.0)).collect());
        let cells = (self.f.w * self.f.h) as u64;
        let mut found: Option<(Vec<Node>, bool)> = None;
        let mut matched = false;
        // (where the board itself leaves the two tracks no way by any hand they are tried by: whose
        // track or via is on the rim of what they can reach, each rim node the once over the hands)
        let mut walled = true;
        let mut rim: std::collections::BTreeMap<u16, Vec<usize>> = std::collections::BTreeMap::new();
        for left in [true, false] {
            let sources: Vec<(u8, u16, u16, u32)> = from.iter().zip(&hf).filter(|(_, h)| **h == left).map(|(q, _)| (layer as u8, q.node.1 as u16, q.node.0 as u16, 0)).collect();
            let ends: Vec<(usize, usize)> = to.iter().zip(&ht).filter(|(_, h)| **h == left).map(|(q, _)| q.node).collect();
            if sources.is_empty() || ends.is_empty() {
                continue;
            }
            matched = true;
            let mut tbox = (i32::MAX, i32::MAX, i32::MIN, i32::MIN);
            for &(x, y) in &ends {
                let i = self.f.idx(layer, y, x);
                self.search.mark_target_at(i);
                tbox = (tbox.0.min(x as i32), tbox.1.min(y as i32), tbox.2.max(x as i32), tbox.3.max(y as i32));
            }
            let what = if self.cfg.verbose { format!("pair {}", self.duos[di].name) } else { String::new() };
            let ask = Ask { net, sources, tbox, tlayers: 1 << layer, plane_goal: None, own_vias: Vec::new(), own_pads: Vec::new(), via_mm: 1.0e4, rip_mm: if self.laid_first(net) { 0.0 } else { self.cfg.rip_mm }, hard: 30_000 + cells / 40, cap: 400_000 + cells / 4, priced: false, shut: self.laid_first(net), down: false, full: false, what };
            // where the board itself leaves the two tracks no way there is nothing to search for
            let way = if self.walled_in(&ask) {
                let to: Vec<usize> = ends.iter().map(|&(x, y)| self.f.idx(layer, y, x)).collect();
                for (k, nodes) in self.shut_by(&ask, &to) {
                    rim.entry(k).or_default().extend(nodes);
                }
                None
            } else {
                walled = false;
                self.solve(&ask)
            };
            self.search.clear_targets();
            if let Some(w) = way {
                if found.as_ref().map_or(true, |f| (w.1, w.0.len()) < (f.1, f.0.len())) {
                    found = Some(w);
                }
            }
        }
        if !matched {
            self.duos[di].said = two("it is crossed: its pads lie the other way round at one part than at the other, seen from where the tracks can leave them, and the two tracks may not cross".into());
            self.duos[di].off = true;
            return (false, false);
        }
        let on = self.sc.layers[layer].clone();
        let Some((path, may_clash)) = found else {
            // (a hand that had ground to its ports and found no way in its search says nothing of the
            // board: nets are named only where no hand had ground. The pair's own two nets are not
            // among them: a via of theirs that the board came with is the pair's own)
            let mut shut: Vec<(usize, u16)> = if walled {
                rim.into_iter().filter(|(k, _)| *k != p && *k != n).map(|(k, mut nodes)| { nodes.sort_unstable(); nodes.dedup(); (nodes.len(), k) }).collect()
            } else {
                Vec::new()
            };
            shut.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
            let shut: Vec<u16> = shut.into_iter().map(|x| x.1).collect();
            let by = if shut.is_empty() { String::new() } else { format!(": what stays on the board leaves them none, with track or a via of {} on the rim of what they can reach", shut.iter().map(|&k| self.sc.nets[k as usize].name.as_str()).collect::<Vec<_>>().join(", ")) };
            self.duos[di].said = two(format!("the two tracks side by side find no way on {} from its pads to its pads{}", on, by));
            self.duos[di].shut = shut;
            return (false, false);
        };
        // what the line runs through is the pair's clash, noted on the lead
        let (cells_before, pairs_before) = (self.jobs[pj].clash_cells.len(), self.pairs.len());
        if may_clash {
            self.note_clashes_as(pj, net, &path);
        }
        let clashed = self.jobs[pj].clash_cells.len() > cells_before;
        // (laid first, `Router::laid_first`: what stands in the line is lifted now and routed again in
        // the rounds, round the pair, as it would have been had the pair been there before it)
        let clashed = clashed && !self.press(pj, net, Some(nj), pairs_before, cells_before);
        let path = if clashed { path } else { self.shape(net, path) };
        let mut centre: Vec<Pt> = Vec::new();
        for q in &path {
            let pt = (self.f.wx(q.2 as usize), self.f.wy(q.1 as usize));
            if centre.last().map_or(true, |l| hypot(l.0 - pt.0, l.1 - pt.1) > 1e-9) {
                // (a point on the line of the two before it only lengthens that run)
                if centre.len() >= 2 {
                    let (a, b) = (centre[centre.len() - 2], centre[centre.len() - 1]);
                    if ((b.0 - a.0) * (pt.1 - a.1) - (b.1 - a.1) * (pt.0 - a.0)).abs() < 1e-9 {
                        centre.pop();
                    }
                }
                centre.push(pt);
            }
        }
        let give_up = |r: &mut Router, why: String| {
            r.jobs[pj].clash_cells.truncate(cells_before);
            r.pairs.truncate(pairs_before);
            r.duos[di].said = why;
            (false, true)
        };
        // the line begins and ends on its ports, straight out of each (`lead`)
        let at = |n: &Node| (n.2 as usize, n.1 as usize);
        let (Some(pa), Some(pb)) = (from.iter().find(|q| q.node == at(&path[0])), to.iter().find(|q| q.node == at(&path[path.len() - 1]))) else {
            return give_up(self, two("its centre line does not begin and end in front of its pads".into()));
        };
        lead(&mut centre, pa.q, pa.out);
        centre.reverse();
        lead(&mut centre, pb.q, pb.out);
        centre.reverse();
        if centre.len() < 2 || length(&centre) < 4.0 * d {
            return give_up(self, two("its pads are too near each other for a run side by side".into()));
        }
        // which side each net is on, by where its pads lie at each end: the same at both, or the pair is crossed
        let cross = |u: Pt, e: (usize, usize)| u.0 * (self.sc.pads[e.0].y - self.sc.pads[e.1].y) - u.1 * (self.sc.pads[e.0].x - self.sc.pads[e.1].x);
        let k = centre.len();
        let u0 = (centre[1].0 - centre[0].0, centre[1].1 - centre[0].1);
        let u1 = (centre[k - 1].0 - centre[k - 2].0, centre[k - 1].1 - centre[k - 2].1);
        let (sa, sb) = (cross(u0, e[0]), cross(u1, e[1]));
        if sa * sb < 0.0 {
            return give_up(self, two("it is crossed: one net is on the left at one end and on the right at the other, and the two tracks may not cross".into()));
        }
        let p_left = if sa.abs() >= sb.abs() { sa > 0.0 } else { sb > 0.0 };
        // the two tracks, pad to pad: out of the pad, the turn, the run beside the centre line, the
        // turn, into the pad. The run is clear by the exact measure of everything fixed, and once no
        // clash may stay of the routed copper too (a clash is the centre line's to pay); what joins it to
        // the pads is clear of both always, and the two tracks of each other
        let half = w / 2.0;
        let strict = self.strict || !clashed;
        let centre = tidy(centre, d);
        let (Some(l), Some(rt)) = (beside(&centre, d), beside(&centre, -d)) else {
            return give_up(self, two("its centre line turns too sharply for two tracks beside it".into()));
        };
        let (pp, nn) = if p_left { (l, rt) } else { (rt, l) };
        let run = length(&centre);
        let whole = |c0: Pt, t0: Pt, mid: &[Pt], t1: Pt, c1: Pt| -> Vec<Pt> {
            let mut out: Vec<Pt> = Vec::new();
            for q in [c0, t0].into_iter().chain(mid.iter().copied()).chain([t1, c1]) {
                if out.last().map_or(true, |l| hypot(l.0 - q.0, l.1 - q.1) > 1e-7) {
                    out.push(q);
                }
            }
            out
        };
        let c = |q: usize| (self.sc.pads[q].x, self.sc.pads[q].y);
        let fp = whole(c(e[0].0), pa.turn[0], &pp, pb.turn[0], c(e[1].0));
        let fn_ = whole(c(e[0].1), pa.turn[1], &nn, pb.turn[1], c(e[1].1));
        let clear = |r: &Router, pts: &[Pt], own: u16| {
            let k = pts.len() - 1;
            pts.windows(2).enumerate().all(|(i, s)| if strict || i < 2 || i + 2 >= k { r.piece_clear(s[0], s[1], half, own, layer) } else { r.statics.track_clear(s[0], s[1], half, r.net_clr(own), 1 << layer, own) })
        };
        // the two halves keep from each other what any two nets do (`keeps`), the turns at the pads as
        // the line. Two things refuse a pair at its pads apart from this: a pad narrower than the
        // pair's track gives no port (`ports_why`), and each half is held off the other's pad (`clear`).
        // This test alone decides where a pad passes for wider than it is, its width being measured by
        // its bounding box (`lay::pad_width`, a pad of more than four points): the turns out of two
        // such pads can stand nearer each other than a rule between the pair's own classes asks
        let apart = w + self.keeps(p, n) - crate::geom::SLACK;
        let each = fp.windows(2).all(|s| fn_.windows(2).all(|t| crate::geom::seg_seg_dist2(s[0], s[1], t[0], t[1]).sqrt() >= apart));
        if !each || !clear(self, &fp, p) || !clear(self, &fn_, n) {
            return give_up(self, two("its two tracks side by side do not fit among the copper at its pads".into()));
        }
        // on the board, each in its net's job
        for (j, pts, pads) in [(pj, &fp, [e[0].0, e[1].0]), (nj, &fn_, [e[0].1, e[1].1])] {
            let track = Track { layer: layer as u8, width: w, pts: pts.clone(), arcs: Vec::new() };
            self.stand(j, std::slice::from_ref(&track));
            self.jobs[j].tracks.push(track.clone());
            // the nodes that stand on it: the nearest to each half step of it, where a track of the net may stand
            let (own, step) = (self.jobs[j].net, self.f.pitch);
            let t = self.t_min(own);
            let mut on: Vec<(f64, Node, Pt)> = Vec::new();
            for sg in pts.windows(2) {
                let len = hypot(sg[1].0 - sg[0].0, sg[1].1 - sg[0].1);
                for k in 0..=(2.0 * len / step) as usize {
                    let u = (k as f64 * step / 2.0 / len.max(1e-9)).min(1.0);
                    let at = (sg[0].0 + (sg[1].0 - sg[0].0) * u, sg[0].1 + (sg[1].1 - sg[0].1) * u);
                    let (x, y) = self.f.node_near(at.0, at.1);
                    let dd = hypot(self.f.wx(x) - at.0, self.f.wy(y) - at.1);
                    if x == 0 || y == 0 || x + 1 >= self.f.w || y + 1 >= self.f.h || self.sroom(self.f.idx(layer, y, x), own) < t || self.droom(self.f.idx(layer, y, x), own) < t {
                        continue;
                    }
                    let node = (layer as u8, y as u16, x as u16);
                    match on.iter_mut().find(|o| o.1 == node) {
                        Some(o) if dd < o.0 => *o = (dd, node, at),
                        Some(_) => {}
                        None => on.push((dd, node, at)),
                    }
                }
            }
            let on: Vec<(Node, Pt)> = on.into_iter().map(|o| (o.1, o.2)).collect();
            self.jobs[j].moved.extend(on.iter().copied());
            self.jobs[j].trunk = Some(Trunk { track, pads, on });
        }
        let (lp, ln) = (length(&fp), length(&fn_));
        self.duos[di].said = format!(
            "laid as a pair on {}: {:.1} mm side by side, {} mm wide and {} mm apart, from the pads of {} to the pads of {}; {} is {:.2} mm the longer (the halves are not made the same length)",
            on,
            run,
            crate::json::num(w),
            crate::json::num(gap),
            self.sc.pads[e[0].0].ref_,
            // (an end on two parts, where the nets share one part only: both are named)
            if self.sc.pads[e[1].0].ref_ == self.sc.pads[e[1].1].ref_ { self.sc.pads[e[1].0].ref_.clone() } else { format!("{} and {}", self.sc.pads[e[1].0].ref_, self.sc.pads[e[1].1].ref_) },
            if lp >= ln { &self.sc.nets[p as usize].name } else { &self.sc.nets[n as usize].name },
            (lp - ln).abs()
        );
        (true, false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What a board carries of a pair side by side is the track of its two nets that lies the pair's
    /// width and gap apart, as far as the two run along each other. A track a grid step further off,
    /// one that slants away, and one on another layer carry none.
    #[test]
    fn a_board_carries_a_pair_as_far_as_its_two_tracks_lie_the_pairs_width_and_gap_apart() {
        let j = crate::json::parse(&std::fs::read_to_string(format!("{}/tests/scenes/pair.json", env!("CARGO_MANIFEST_DIR"))).unwrap()).unwrap();
        let bare = crate::json::write(&j);
        let with = |tracks: &[String]| Scene::from_json(&crate::json::parse(&format!("{}, \"copper\": {{\"tracks\": [{}]}}}}", bare.trim_end().trim_end_matches('}'), tracks.join(", "))).unwrap()).unwrap();
        let track = |net: &str, layer: &str, v: [f64; 4]| format!(r#"{{"net": "{}", "layer": "{}", "width": 0.2, "path": [{{"line": [{}, {}, {}, {}]}}]}}"#, net, layer, v[0], v[1], v[2], v[3]);
        let of = |dm: String| {
            let sc = with(&[track("DP", "F.Cu", [2.0, 3.0, 8.0, 3.0]), dm]);
            let i = sc.pairs.iter().position(|p| p.name == "USB").unwrap();
            carried(&sc, i)
        };
        // (the pair is 0.2 wide and 0.2 apart: its middle lines 0.4 apart. The two share 4 mm)
        assert!((of(track("DM", "F.Cu", [4.0, 3.4, 10.0, 3.4])) - 4.0).abs() < 1e-9);
        assert!((of(track("DM", "F.Cu", [10.0, 2.6, 4.0, 2.6])) - 4.0).abs() < 1e-9, "the other side, drawn the other way");
        assert!((of(track("DM", "F.Cu", [4.0, 3.4003, 10.0, 3.4003])) - 4.0).abs() < 1e-9, "what a written board is rounded by");
        assert_eq!(of(track("DM", "F.Cu", [4.0, 3.5, 10.0, 3.5])), 0.0, "a grid step further off");
        assert_eq!(of(track("DM", "F.Cu", [4.0, 3.4, 10.0, 3.6])), 0.0, "slanting away");
        assert_eq!(of(track("DM", "B.Cu", [4.0, 3.4, 10.0, 3.4])), 0.0, "on another layer");
        assert_eq!(of(track("DM", "F.Cu", [8.5, 3.4, 10.0, 3.4])), 0.0, "past its end");
    }

    #[test]
    fn a_line_drawn_beside_another_keeps_its_distance_round_a_corner() {
        let c = [(0.0, 0.0), (4.0, 0.0), (6.0, 2.0), (6.0, 6.0)];
        let (l, r) = (beside(&c, 0.2).unwrap(), beside(&c, -0.2).unwrap());
        for (a, b) in [(&l, &r), (&r, &l)] {
            for w in a.windows(2) {
                for v in b.windows(2) {
                    assert!(crate::geom::seg_seg_dist2(w[0], w[1], v[0], v[1]).sqrt() >= 0.4 - 1e-9);
                }
            }
        }
        // and neither is further than its distance from the line it is drawn beside
        for q in l.iter().chain(&r) {
            let far = c.windows(2).map(|w| crate::geom::seg_seg_dist2(w[0], w[1], *q, *q).sqrt()).fold(f64::MAX, f64::min);
            assert!(far <= 0.2 + 1e-9, "{:?} is {} from the line", q, far);
        }
        // the inner one is the shorter by what the two 45 degree corners take
        assert!((length(&l) - length(&r)).abs() > 0.3);
        // a run too short for its corners at that distance is refused
        assert!(beside(&[(0.0, 0.0), (1.0, 0.0), (1.1, 0.1), (1.1, 2.0)], 0.5).is_none());
    }

    /// Two pads 0.5 mm apart, the pair's tracks 0.4: each track leaves its pad straight out, turns 45
    /// degrees toward the other, and at the port the two are 0.4 apart, each on its own pad's side.
    #[test]
    fn a_port_takes_two_tracks_from_their_pads_to_the_pairs_gap_each_on_its_pads_side() {
        let (cp, cn, d) = ((1.0, 0.0), (1.5, 0.0), 0.2);
        let (q, turn) = port(cp, cn, (0.0, -1.0), 0.6, d, 0.0);
        assert!((q.0 - 1.25).abs() < 1e-9 && (q.1 + 0.65).abs() < 1e-9, "{:?}", q);
        assert_eq!(turn, [(1.0, -0.6), (1.5, -0.6)]);
        let ends = [(q.0 - d, q.1), (q.0 + d, q.1)];
        for i in 0..2 {
            let v = (ends[i].0 - turn[i].0, ends[i].1 - turn[i].1);
            assert!((v.0.abs() - v.1.abs()).abs() < 1e-9, "the turn is 45 degrees: {:?}", v);
        }
        // p's pad is the left one, and so is p's track
        assert!(ends[0].0 < ends[1].0 && (ends[1].0 - ends[0].0 - 0.4).abs() < 1e-9);
        // the centre line as the search found it from the port's node: a step aside, then a slant. It
        // leaves the port straight out and turns once, onto the slant
        let mut c = vec![(1.25, -1.7), (1.55, -1.7), (2.15, -2.3), (2.15, -9.0)];
        lead(&mut c, q, (0.0, -1.0));
        assert_eq!(c.len(), 4, "{:?}", c);
        assert!(c[0] == q && (c[1].0 - 1.25).abs() < 1e-9 && (c[1].1 + 1.4).abs() < 1e-9 && c[2] == (2.15, -2.3), "{:?}", c);
        // pads nearer each other than the pair's tracks: the tracks turn away from each other
        let (q, _) = port((1.0, 0.0), (1.2, 0.0), (0.0, -1.0), 0.6, d, 0.0);
        assert!((q.1 + 0.7).abs() < 1e-9, "{:?}", q);
        // a port in front of p's pad: p's track straight out, n's over to it at 45 degrees
        let (q, turn) = port(cp, cn, (0.0, -1.0), 0.6, d, -1.0);
        assert!((q.0 - 1.2).abs() < 1e-9 && (q.1 + 0.7).abs() < 1e-9, "{:?}", q);
        let (ep, en) = ((q.0 - d, q.1), (q.0 + d, q.1));
        assert!((ep.0 - turn[0].0).abs() < 1e-9 && ((en.0 - turn[1].0).abs() - (en.1 - turn[1].1).abs()).abs() < 1e-9, "{:?} {:?}", ep, en);
    }

    /// Two pads at the pair's own pitch, a keep-out that closes the ground behind them to tracks, and
    /// ahead of them the pad of another net, its edge 0.7 mm from the middle line of the pair's run.
    /// The two tracks have room out of their pads. With no rule between classes the line begins, 0.4
    /// mm of air between the outer track and the pad. With 0.5 mm asked between the pair's class and
    /// the pad's the line has no place to begin, and what is said names the pad's net with what the
    /// field itself holds too near: a net that only the rule holds the line off is read from its layer.
    #[test]
    fn a_pair_with_no_place_to_begin_names_the_net_a_rule_holds_its_line_off() {
        let said = |pairs: &str| {
            let text = format!(
                r#"{{"version": 2, "stack": {{"copper": ["F.Cu", "B.Cu"]}},
                   "rules": {{"track": 0.2, "clearance": 0.2, "via": 0.6, "drill": 0.3, "edge": 0.3, "hole_clearance": 0.25}},
                   "classes": [{{"name": "QUIET"}}, {{"name": "LOUD"}}], "class_pairs": [{}],
                   "outline": [{{"line": [0, 0, 30, 0]}}, {{"line": [30, 0, 30, 12]}}, {{"line": [30, 12, 0, 12]}}, {{"line": [0, 12, 0, 0]}}],
                   "nets": [{{"name": "DP", "class": "QUIET"}}, {{"name": "DM", "class": "QUIET"}}, {{"name": "L", "class": "LOUD"}}],
                   "pads": [{{"ref": "J1", "num": "1", "net": "DP", "at": [4, 5.8], "tht": false, "side": "F", "shape": {{"poly": [[3.5, 5.7], [4.5, 5.7], [4.5, 5.9], [3.5, 5.9]]}}}},
                            {{"ref": "J1", "num": "2", "net": "DM", "at": [4, 6.2], "tht": false, "side": "F", "shape": {{"poly": [[3.5, 6.1], [4.5, 6.1], [4.5, 6.3], [3.5, 6.3]]}}}},
                            {{"ref": "U1", "num": "1", "net": "DP", "at": [26, 5.8], "tht": false, "side": "F", "shape": {{"poly": [[25.5, 5.7], [26.5, 5.7], [26.5, 5.9], [25.5, 5.9]]}}}},
                            {{"ref": "U1", "num": "2", "net": "DM", "at": [26, 6.2], "tht": false, "side": "F", "shape": {{"poly": [[25.5, 6.1], [26.5, 6.1], [26.5, 6.3], [25.5, 6.3]]}}}},
                            {{"ref": "L1", "num": "1", "net": "L", "at": [7.2, 7.5], "tht": false, "side": "F", "shape": {{"poly": [[5.2, 6.7], [9.2, 6.7], [9.2, 8.3], [5.2, 8.3]]}}}}],
                   "pairs": [{{"name": "USB", "p": "DP", "n": "DM", "width": 0.2, "gap": 0.2}}],
                   "keepouts": [{{"layers": ["F.Cu"], "poly": [[0, 0], [3.3, 0], [3.3, 12], [0, 12]], "forbid": ["tracks"]}}]}}"#,
                pairs
            );
            let r = Router::new(Scene::parse(&text).expect("the scene reads"), crate::Cfg::default()).expect("the router is built");
            assert_eq!(r.duos.len(), 1);
            r.no_port(0, true)
        };
        assert_eq!(said(""), "", "with no rule each end has its port");
        let told = said(r#"{"a": "QUIET", "b": "LOUD", "clearance": 0.5}"#);
        assert!(told.starts_with("out of J1.1 and J1.2 the two tracks have room, and their run side by side has no place to begin"), "{}", told);
        let named: Vec<&str> = told.rsplit_once("(of ").map_or(Vec::new(), |(_, t)| t.split(')').next().unwrap().split(", ").collect());
        assert!(named.contains(&"L") && !told.contains("U1."), "{}", told);
    }
}
