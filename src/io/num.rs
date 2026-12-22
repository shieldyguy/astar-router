//! Numbers as KiCad keeps them: whole nanometres, turned the way KiCad turns them, so that what the
//! reader gives is what KiCad itself would say of the board.

/// Nanometres in a millimetre.
pub const NM: f64 = 1e6;

/// Millimetres (as a board file writes them) to whole nanometres.
/// A board is not a kilometre across: a length beyond that is held there, so that sums of lengths
/// cannot overflow. (The scene's validator then refuses it, with the place.)
pub fn nm(mm: f64) -> i64 {
    (mm * NM).round().clamp(-1e15, 1e15) as i64
}

/// Whole nanometres to millimetres.
pub fn mm(nm: i64) -> f64 {
    nm as f64 / NM
}

/// A point in nanometres.
pub type P = (i64, i64);

/// KiCad's turn of a point about the origin by `deg` (counter-clockwise on the screen, y down):
/// exact for the four right angles, rounded to the nanometre otherwise.
pub fn rot(p: P, deg: f64) -> P {
    let (x, y) = rotf((p.0 as f64, p.1 as f64), deg);
    (x.round() as i64, y.round() as i64)
}

/// The same turn of a point that is not on the nanometre grid.
pub fn rotf(p: (f64, f64), deg: f64) -> (f64, f64) {
    let a = deg.rem_euclid(360.0);
    if a == 0.0 {
        p
    } else if a == 90.0 {
        (p.1, -p.0)
    } else if a == 180.0 {
        (-p.0, -p.1)
    } else if a == 270.0 {
        (-p.1, p.0)
    } else {
        let (s, c) = a.to_radians().sin_cos();
        (p.1 * s + p.0 * c, p.1 * c - p.0 * s)
    }
}

/// Where a thing drawn in a footprint is on the board.
#[derive(Clone, Copy)]
pub struct Frame {
    pub at: P,
    pub deg: f64,
}

impl Frame {
    pub const BOARD: Frame = Frame { at: (0, 0), deg: 0.0 };

    pub fn put(&self, local: P) -> P {
        let r = rot(local, self.deg);
        (self.at.0 + r.0, self.at.1 + r.1)
    }
}

/// The centre of the circle through three points, None when they lie on a line.
pub fn centre3(a: (f64, f64), b: (f64, f64), c: (f64, f64)) -> Option<(f64, f64)> {
    let d = 2.0 * (a.0 * (b.1 - c.1) + b.0 * (c.1 - a.1) + c.0 * (a.1 - b.1));
    if d.abs() < 1e-9 {
        return None;
    }
    let (a2, b2, c2) = (a.0 * a.0 + a.1 * a.1, b.0 * b.0 + b.1 * b.1, c.0 * c.0 + c.1 * c.1);
    Some(((a2 * (b.1 - c.1) + b2 * (c.1 - a.1) + c2 * (a.1 - b.1)) / d, (a2 * (c.0 - b.0) + b2 * (a.0 - c.0) + c2 * (b.0 - a.0)) / d))
}

/// Points along the arc from `s` through `m` to `e`, both ends included, no chord farther than `err`
/// from the arc. A flat "arc" is its two ends.
pub fn arc_pts(s: (f64, f64), m: (f64, f64), e: (f64, f64), err: f64) -> Vec<(f64, f64)> {
    let Some(c) = centre3(s, m, e) else { return vec![s, e] };
    let r = ((s.0 - c.0).powi(2) + (s.1 - c.1).powi(2)).sqrt();
    let ang = |p: (f64, f64)| (p.1 - c.1).atan2(p.0 - c.0);
    let (a0, am, a1) = (ang(s), ang(m), ang(e));
    let tau = std::f64::consts::TAU;
    // the sweep that passes through m
    let mut sweep = (a1 - a0).rem_euclid(tau);
    if (am - a0).rem_euclid(tau) > sweep {
        sweep -= tau;
    }
    if s == e {
        sweep = tau;
    }
    let step = if r > err { 2.0 * (1.0 - err / r).acos() } else { tau / 8.0 };
    let n = ((sweep.abs() / step).ceil() as usize).clamp(1, 720);
    let mut out = Vec::with_capacity(n + 1);
    out.push(s);
    for k in 1..n {
        let a = a0 + sweep * k as f64 / n as f64;
        out.push((c.0 + r * a.cos(), c.1 + r * a.sin()));
    }
    out.push(e);
    out
}

/// A cubic Bezier as points, both ends included.
pub fn bezier_pts(p: [(f64, f64); 4], n: usize) -> Vec<(f64, f64)> {
    (0..=n)
        .map(|k| {
            let t = k as f64 / n as f64;
            let u = 1.0 - t;
            let w = [u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t];
            (w[0] * p[0].0 + w[1] * p[1].0 + w[2] * p[2].0 + w[3] * p[3].0, w[0] * p[0].1 + w[1] * p[1].1 + w[2] * p[2].1 + w[3] * p[3].1)
        })
        .collect()
}

/// A polygon's area, mm2 for points in mm (always 0 or more).
pub fn area(pts: &[(f64, f64)]) -> f64 {
    let mut a = 0.0;
    for i in 0..pts.len() {
        let (p, q) = (pts[i], pts[(i + 1) % pts.len()]);
        a += p.0 * q.1 - q.0 * p.1;
    }
    a.abs() / 2.0
}

/// Is the point inside the polygon (even-odd)?
pub fn inside(pts: &[(f64, f64)], p: (f64, f64)) -> bool {
    let mut inside = false;
    let mut j = pts.len().wrapping_sub(1);
    for i in 0..pts.len() {
        let (a, b) = (pts[i], pts[j]);
        if (a.1 > p.1) != (b.1 > p.1) && p.0 < (b.0 - a.0) * (p.1 - a.1) / (b.1 - a.1) + a.0 {
            inside = !inside;
        }
        j = i;
    }
    inside
}

/// The ground inside drawn lines, as convex pieces. An open line's end that meets no other end is
/// joined to the nearest such end within 0.02 mm, as KiCad joins an outline's; the ground between the
/// lines, counted in from outside so that a ring inside a ring is a hole, is cut along the level of
/// every corner into pieces of four sides, or three. Ground with no dent in it is one piece, its
/// hull. None where the lines do not close, or cross each other.
pub fn ground(open: &[Vec<(f64, f64)>], closed: &[Vec<(f64, f64)>]) -> Option<Vec<Vec<(f64, f64)>>> {
    // (each line from its lower end; a line drawn twice is one line)
    let up = |a: (f64, f64), b: (f64, f64)| if (a.1, a.0) <= (b.1, b.0) { (a, b) } else { (b, a) };
    let mut segs: Vec<((f64, f64), (f64, f64))> = open.iter().flat_map(|p| p.windows(2).map(|w| up(w[0], w[1]))).collect();
    for r in closed.iter().filter(|r| r.len() >= 3) {
        segs.extend((0..r.len()).map(|i| up(r[i], r[(i + 1) % r.len()])));
    }
    let far = |a: (f64, f64), b: (f64, f64)| (a.0 - b.0).hypot(a.1 - b.1);
    let ends: Vec<(f64, f64)> = open.iter().filter(|p| p.len() >= 2).flat_map(|p| [p[0], p[p.len() - 1]]).collect();
    let loose: Vec<(f64, f64)> = (0..ends.len()).filter(|&i| !(0..ends.len()).any(|j| j != i && far(ends[i], ends[j]) < 1e-9)).map(|i| ends[i]).collect();
    for (i, &e) in loose.iter().enumerate() {
        if let Some(&f) = loose.iter().enumerate().filter(|&(j, &f)| j != i && far(e, f) <= 0.02).min_by(|a, b| far(e, *a.1).total_cmp(&far(e, *b.1))).map(|(_, f)| f) {
            segs.push(up(e, f));
        }
    }
    let same = |a: (f64, f64), b: (f64, f64)| (a.0 - b.0).abs() < 1e-9 && (a.1 - b.1).abs() < 1e-9;
    segs.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    segs.dedup_by(|a, b| same(a.0, b.0) && same(a.1, b.1));
    let mut ys: Vec<f64> = segs.iter().flat_map(|s| [s.0 .1, s.1 .1]).collect();
    ys.sort_by(|a, b| a.total_cmp(b));
    ys.dedup_by(|a, b| (*a - *b).abs() < 1e-9);
    let mut out: Vec<Vec<(f64, f64)>> = Vec::new();
    for w in ys.windows(2) {
        let (y0, y1) = (w[0], w[1]);
        // the lines that cross this band, each by where it stands on the band's two levels
        let mut cut: Vec<(f64, f64)> = segs
            .iter()
            .filter(|(lo, hi)| hi.1 - lo.1 > 2e-9 && lo.1 <= y0 + 1e-9 && hi.1 >= y1 - 1e-9)
            .map(|(lo, hi)| {
                let at = |y: f64| lo.0 + (hi.0 - lo.0) * (y - lo.1) / (hi.1 - lo.1);
                (at(y0), at(y1))
            })
            .collect();
        cut.sort_by(|a, b| (a.0 + a.1).total_cmp(&(b.0 + b.1)));
        if cut.len() % 2 == 1 || cut.windows(2).any(|c| c[0].0 > c[1].0 + 1e-9 || c[0].1 > c[1].1 + 1e-9) {
            return None;
        }
        for c in cut.chunks(2) {
            let mut p = vec![(c[0].0, y0), (c[1].0, y0), (c[1].1, y1), (c[0].1, y1)];
            p.dedup_by(|a, b| same(*a, *b));
            if p.len() >= 3 {
                out.push(p);
            }
        }
    }
    let whole: f64 = out.iter().map(|p| area(p)).sum();
    let round = hull(segs.iter().flat_map(|s| [s.0, s.1]).collect());
    if !(whole > 0.0) {
        None
    } else if (area(&round) - whole).abs() <= 1e-9 * whole.max(1.0) {
        Some(vec![round])
    } else {
        Some(out)
    }
}

/// How far two shapes reach into each other, mm, each given as convex pieces: the least move of one
/// that leaves them sharing no ground, 0 where they share none. A move leaves a piece of the one on
/// a piece of the other while it lies inside the ground of (a point of the other's piece less a point
/// of the one's). The least move inside no such ground is on a side of one of them: at a corner, at
/// the foot of no move at all on it, or where two sides cross.
pub fn into(a: &[Vec<(f64, f64)>], b: &[Vec<(f64, f64)>]) -> f64 {
    let bx = |s: &[Vec<(f64, f64)>]| s.iter().flatten().fold((f64::MAX, f64::MAX, f64::MIN, f64::MIN), |r, p| (r.0.min(p.0), r.1.min(p.1), r.2.max(p.0), r.3.max(p.1)));
    let (ba, bb) = (bx(a), bx(b));
    // (straight along x or y until the boxes round them part: a move that parts them, so the least is no more)
    let mut least = (ba.2 - bb.0).min(bb.2 - ba.0).min(ba.3 - bb.1).min(bb.3 - ba.1);
    if !(least > 0.0) {
        return 0.0;
    }
    let mut ms: Vec<Vec<(f64, f64)>> = Vec::new();
    for p in a {
        for q in b {
            let m = hull(q.iter().flat_map(|q| p.iter().map(move |p| (q.0 - p.0, q.1 - p.1))).collect());
            // (ground further off than the least so far holds no lesser move)
            let far = m.iter().all(|c| c.0 > least) || m.iter().all(|c| c.0 < -least) || m.iter().all(|c| c.1 > least) || m.iter().all(|c| c.1 < -least);
            if m.len() >= 3 && !far {
                ms.push(m);
            }
        }
    }
    let within = |t: (f64, f64)| ms.iter().any(|m| (0..m.len()).all(|i| (m[(i + 1) % m.len()].0 - m[i].0) * (t.1 - m[i].1) - (m[(i + 1) % m.len()].1 - m[i].1) * (t.0 - m[i].0) > 1e-9 * (m[(i + 1) % m.len()].0 - m[i].0).hypot(m[(i + 1) % m.len()].1 - m[i].1)));
    if !within((0.0, 0.0)) {
        return 0.0;
    }
    let sides: Vec<((f64, f64), (f64, f64))> = ms.iter().flat_map(|m| (0..m.len()).map(move |i| (m[i], m[(i + 1) % m.len()]))).collect();
    let foot = |(s, e): ((f64, f64), (f64, f64))| {
        let (dx, dy) = (e.0 - s.0, e.1 - s.1);
        let k = (-(s.0 * dx + s.1 * dy) / (dx * dx + dy * dy)).clamp(0.0, 1.0);
        (s.0 + k * dx, s.1 + k * dy)
    };
    // (the lesser of the least so far and this move, where this move is inside no such ground)
    let lesser = |least: f64, t: (f64, f64)| if t.0.hypot(t.1) < least && !within(t) { t.0.hypot(t.1) } else { least };
    for &sd in &sides {
        least = lesser(lesser(least, sd.0), foot(sd));
    }
    let near: Vec<((f64, f64), (f64, f64))> = sides.iter().copied().filter(|&sd| { let f = foot(sd); f.0.hypot(f.1) < least }).collect();
    for i in 0..near.len() {
        for j in i + 1..near.len() {
            let ((a0, a1), (b0, b1)) = (near[i], near[j]);
            let (r, s, q) = ((a1.0 - a0.0, a1.1 - a0.1), (b1.0 - b0.0, b1.1 - b0.1), (b0.0 - a0.0, b0.1 - a0.1));
            let den = r.0 * s.1 - r.1 * s.0;
            if den.abs() < 1e-18 {
                continue;
            }
            let (t, u) = ((q.0 * s.1 - q.1 * s.0) / den, (q.0 * r.1 - q.1 * r.0) / den);
            if (-1e-9..=1.0 + 1e-9).contains(&t) && (-1e-9..=1.0 + 1e-9).contains(&u) {
                least = lesser(least, (a0.0 + t * r.0, a0.1 + t * r.1));
            }
        }
    }
    least
}

fn crosses(a: (f64, f64), b: (f64, f64), c: (f64, f64), d: (f64, f64)) -> bool {
    let o = |p: (f64, f64), q: (f64, f64), r: (f64, f64)| (q.0 - p.0) * (r.1 - p.1) - (q.1 - p.1) * (r.0 - p.0);
    let (d1, d2, d3, d4) = (o(c, d, a), o(c, d, b), o(a, b, c), o(a, b, d));
    (d1 > 0.0) != (d2 > 0.0) && (d3 > 0.0) != (d4 > 0.0) && d1 != 0.0 && d2 != 0.0 && d3 != 0.0 && d4 != 0.0
}

/// A ring with holes as one ring: each hole is joined to the ring by a seam there and back (as KiCad
/// itself keeps a filled polygon), along the shortest line from a corner of the hole to a corner of
/// the ring that crosses no edge. Inside and outside stay what they were.
pub fn keyhole(outer: &[(f64, f64)], holes: &[Vec<(f64, f64)>]) -> Vec<(f64, f64)> {
    let mut ring = outer.to_vec();
    for (hi, h) in holes.iter().enumerate() {
        if h.len() < 3 {
            continue;
        }
        let mut pairs: Vec<(f64, usize, usize)> = Vec::with_capacity(ring.len() * h.len());
        for (i, a) in ring.iter().enumerate() {
            for (j, b) in h.iter().enumerate() {
                pairs.push(((a.0 - b.0).powi(2) + (a.1 - b.1).powi(2), i, j));
            }
        }
        pairs.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        let clear = |a: (f64, f64), b: (f64, f64)| {
            let hit = |r: &[(f64, f64)]| (0..r.len()).any(|k| crosses(a, b, r[k], r[(k + 1) % r.len()]));
            !hit(&ring) && !holes[hi..].iter().any(|r| hit(r))
        };
        let &(_, i, j) = pairs.iter().take(4000).find(|p| clear(ring[p.1], h[p.2])).unwrap_or(&pairs[0]);
        let mut next = Vec::with_capacity(ring.len() + h.len() + 2);
        next.extend_from_slice(&ring[..=i]);
        next.extend(h[j..].iter().chain(h[..=j].iter()));
        next.extend_from_slice(&ring[i..]);
        ring = next;
    }
    ring
}

/// The convex hull of the points, counter-clockwise in a y-up reading (Andrew's chain).
pub fn hull(mut pts: Vec<(f64, f64)>) -> Vec<(f64, f64)> {
    pts.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    pts.dedup();
    if pts.len() < 3 {
        return pts;
    }
    let cross = |o: (f64, f64), a: (f64, f64), b: (f64, f64)| (a.0 - o.0) * (b.1 - o.1) - (a.1 - o.1) * (b.0 - o.0);
    let mut h: Vec<(f64, f64)> = Vec::with_capacity(pts.len() * 2);
    for pass in 0..2 {
        let start = h.len();
        let it: Box<dyn Iterator<Item = &(f64, f64)>> = if pass == 0 { Box::new(pts.iter()) } else { Box::new(pts.iter().rev()) };
        for &p in it {
            while h.len() >= start + 2 && cross(h[h.len() - 2], h[h.len() - 1], p) <= 0.0 {
                h.pop();
            }
            h.push(p);
        }
        h.pop();
    }
    h
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn how_far_two_shapes_are_into_each_other_is_the_least_move_that_parts_them() {
        let bx = |x0: f64, y0: f64, x1: f64, y1: f64| vec![(x0, y0), (x1, y0), (x1, y1), (x0, y1)];
        let near = |a: f64, b: f64| (a - b).abs() < 1e-9;
        // side by side, apart, and edge on edge: nothing shared
        assert_eq!(into(&[bx(0.0, 0.0, 2.0, 1.0)], &[bx(3.0, 0.0, 5.0, 1.0)]), 0.0);
        assert_eq!(into(&[bx(0.0, 0.0, 2.0, 1.0)], &[bx(2.0, 0.0, 4.0, 1.0)]), 0.0);
        // 0.158 mm over in x, a millimetre in y: the x way parts them, whichever is asked of which
        assert!(near(into(&[bx(13.101, -11.0, 15.354, -9.0)], &[bx(15.196, -12.0, 17.449, -10.0)]), 0.158));
        assert!(near(into(&[bx(15.196, -12.0, 17.449, -10.0)], &[bx(13.101, -11.0, 15.354, -9.0)]), 0.158));
        // one inside the other: out by the nearest side
        assert!(near(into(&[bx(1.0, 1.0, 2.0, 2.0)], &[bx(0.0, 0.0, 10.0, 10.0)]), 2.0));
        // a square turned an eighth, its corner 0.1 mm over a box's side; and the same corner past the
        // box's own corner, where the two boxes round them share ground and the shapes share none
        let turned = |cx: f64, cy: f64| vec![(cx - 1.0, cy), (cx, cy - 1.0), (cx + 1.0, cy), (cx, cy + 1.0)];
        assert!(near(into(&[turned(2.9, 0.5)], &[bx(0.0, 0.0, 2.0, 1.0)]), 0.1));
        assert_eq!(into(&[turned(2.8, 1.8)], &[bx(0.0, 0.0, 2.0, 1.0)]), 0.0);
    }

    #[test]
    fn a_shape_with_a_dent_is_asked_as_its_pieces_together() {
        let bx = |x0: f64, y0: f64, x1: f64, y1: f64| vec![(x0, y0), (x1, y0), (x1, y1), (x0, y1)];
        let near = |a: f64, b: f64| (a - b).abs() < 1e-9;
        // an L: 4 wide and 2 high along the bottom, 2 wide and 5 high up the left
        let l = [bx(0.0, 0.0, 4.0, 2.0), bx(0.0, 2.0, 2.0, 5.0)];
        // a box in the L's dent, corner to corner with it, shares nothing, though it is inside the L's hull
        assert_eq!(into(&[bx(2.0, 2.0, 3.0, 3.0)], &l), 0.0);
        // a box across the cut between the two pieces: half a millimetre would take it off either piece
        // and leave it on the other; off both it is a millimetre and a half, out by the left
        assert!(near(into(&[bx(0.5, 1.5, 1.5, 2.5)], &l), 1.5));
        assert!(near(into(&l, &[bx(0.5, 1.5, 1.5, 2.5)]), 1.5));
        // a box over the dent's inner corner by 0.3 and 0.2: off the foot by 0.2, off the leg by 0.3,
        // and each of those moves alone leaves it on the other piece; the least is the two together
        let d = into(&[bx(1.7, 1.8, 2.7, 2.8)], &l);
        assert!(near(d, 0.3f64.hypot(0.2)), "{}", d);
    }

    #[test]
    fn the_ground_inside_drawn_lines() {
        let near = |a: f64, b: f64| (a - b).abs() < 1e-9;
        let line = |a: (f64, f64), b: (f64, f64)| vec![a, b];
        // four lines round a box: one piece, the box
        let four = [line((0.0, 0.0), (2.0, 0.0)), line((2.0, 0.0), (2.0, 1.0)), line((2.0, 1.0), (0.0, 1.0)), line((0.0, 1.0), (0.0, 0.0))];
        let g = ground(&four, &[]).unwrap();
        assert_eq!(g.len(), 1);
        assert!(near(area(&g[0]), 2.0));
        // an end 0.01 mm short of the corner is joined to it, as KiCad joins it; one 0.1 mm short is not
        let mut short = four.clone();
        short[1][1] = (2.0, 0.99);
        assert!(near(area(&ground(&short, &[]).unwrap()[0]), 2.0));
        short[1][1] = (2.0, 0.9);
        assert!(ground(&short, &[]).is_none());
        // the box drawn twice is the box
        let twice: Vec<Vec<(f64, f64)>> = four.iter().chain(four.iter()).cloned().collect();
        assert!(near(ground(&twice, &[]).unwrap().iter().map(|p| area(p)).sum::<f64>(), 2.0));
        // an L, drawn closed: two pieces, 8 and 6 mm2, and not its hull
        let l = vec![(0.0, 0.0), (4.0, 0.0), (4.0, 2.0), (2.0, 2.0), (2.0, 5.0), (0.0, 5.0)];
        let g = ground(&[], &[l.clone()]).unwrap();
        assert_eq!(g.len(), 2);
        assert!(near(area(&g[0]), 8.0) && near(area(&g[1]), 6.0));
        // the same L turned by a sixth of a turn: its pieces are others, its ground is the same
        let turn = |p: &(f64, f64)| (p.0 * 0.5 - p.1 * 0.75f64.sqrt(), p.0 * 0.75f64.sqrt() + p.1 * 0.5);
        let g = ground(&[], &[l.iter().map(turn).collect()]).unwrap();
        assert!(near(g.iter().map(|p| area(p)).sum::<f64>(), 14.0));
        // a ring inside a ring is a hole
        let (outer, inner) = (vec![(0.0, 0.0), (4.0, 0.0), (4.0, 4.0), (0.0, 4.0)], vec![(1.0, 1.0), (3.0, 1.0), (3.0, 3.0), (1.0, 3.0)]);
        assert!(near(ground(&[], &[outer.clone(), inner]).unwrap().iter().map(|p| area(p)).sum::<f64>(), 12.0));
        // two rings that cross are not read
        assert!(ground(&[], &[outer, vec![(2.0, 2.0), (6.0, 2.5), (6.0, 6.0), (2.5, 6.0)]]).is_none());
    }

    #[test]
    fn turns_as_kicad_does() {
        assert_eq!(rot((1000, 0), 90.0), (0, -1000));
        assert_eq!(rot((1000, 0), 180.0), (-1000, 0));
        assert_eq!(rot((1000, 0), 270.0), (0, 1000));
        assert_eq!(rot((1000, 0), -90.0), (0, 1000));
        assert_eq!(rot((1_000_000, 0), 45.0), (707_107, -707_107));
        assert_eq!(nm(30.5499), 30_549_900);
        assert_eq!(mm(30_549_900), 30.5499);
    }

    #[test]
    fn arcs_and_hulls() {
        let pts = arc_pts((1.0, 0.0), (0.0, 1.0), (-1.0, 0.0), 0.001);
        assert!(pts.len() > 8);
        assert!(pts.iter().all(|p| ((p.0 * p.0 + p.1 * p.1).sqrt() - 1.0).abs() < 1e-9 && p.1 >= -1e-9));
        assert_eq!(arc_pts((0.0, 0.0), (1.0, 0.0), (2.0, 0.0), 0.001).len(), 2);
        let h = hull(vec![(0.0, 0.0), (2.0, 0.0), (1.0, 0.5), (2.0, 2.0), (0.0, 2.0)]);
        assert_eq!(h.len(), 4);
        assert!((area(&h) - 4.0).abs() < 1e-12);
        assert!(inside(&h, (1.0, 1.0)) && !inside(&h, (3.0, 1.0)));
        // a square with a square hole: the hole is outside, the area is the difference
        let outer = [(0.0, 0.0), (10.0, 0.0), (10.0, 10.0), (0.0, 10.0)];
        let hole = vec![(4.0, 4.0), (6.0, 4.0), (6.0, 6.0), (4.0, 6.0)];
        let k = keyhole(&outer, &[hole]);
        assert_eq!(k.len(), 10);
        assert!(inside(&k, (1.0, 5.0)) && !inside(&k, (5.0, 5.0)) && !inside(&k, (11.0, 5.0)));
    }
}
