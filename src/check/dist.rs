//! Exact distances between two pieces of copper, for the check. Built on `geom::seg_dist2` alone.

use crate::geom::{seg_dist2, Shape};

pub type Pt = (f64, f64);

/// A piece of copper: a segment grown by `r` (a track, an oval or round pad, a via, a hole), or an
/// area: every point inside `outer` and outside each of `holes`, grown by `r`.
#[derive(Clone, Debug)]
pub enum Solid {
    Cap { a: Pt, b: Pt, r: f64 },
    Area { outer: Vec<Pt>, holes: Vec<Vec<Pt>>, r: f64 },
}

/// Far inside: what `gap` gives when one piece lies within the other's area.
pub const WITHIN: f64 = -1.0e9;

impl Solid {
    pub fn circle(x: f64, y: f64, r: f64) -> Solid {
        Solid::Cap { a: (x, y), b: (x, y), r }
    }

    pub fn of_shape(s: &Shape) -> Solid {
        match s {
            Shape::Circle { x, y, r } => Solid::circle(*x, *y, *r),
            Shape::Capsule { ax, ay, bx, by, r } => Solid::Cap { a: (*ax, *ay), b: (*bx, *by), r: *r },
            Shape::Poly { pts, r } => Solid::Area { outer: pts.clone(), holes: Vec::new(), r: *r },
        }
    }

    pub fn bbox(&self) -> (f64, f64, f64, f64) {
        match self {
            Solid::Cap { a, b, r } => (a.0.min(b.0) - r, a.1.min(b.1) - r, a.0.max(b.0) + r, a.1.max(b.1) + r),
            Solid::Area { outer, r, .. } => {
                let mut bb = (f64::MAX, f64::MAX, f64::MIN, f64::MIN);
                for &(x, y) in outer {
                    bb = (bb.0.min(x), bb.1.min(y), bb.2.max(x), bb.3.max(y));
                }
                (bb.0 - r, bb.1 - r, bb.2 + r, bb.3 + r)
            }
        }
    }

    /// Is the point inside the copper (the area itself, not its growth; a segment has no inside).
    pub fn holds(&self, p: Pt) -> bool {
        match self {
            Solid::Cap { .. } => false,
            Solid::Area { outer, holes, .. } => in_loop(outer, p) && !holes.iter().any(|h| in_loop(h, p)),
        }
    }

    /// A point of the piece.
    fn any_point(&self) -> Pt {
        match self {
            Solid::Cap { a, .. } => *a,
            Solid::Area { outer, .. } => outer[0],
        }
    }

    fn r(&self) -> f64 {
        match self {
            Solid::Cap { r, .. } | Solid::Area { r, .. } => *r,
        }
    }

    /// Calls `f` with every segment of the piece's spine: the segment itself, or every edge of the area.
    fn spine(&self, f: &mut dyn FnMut(Pt, Pt)) {
        match self {
            Solid::Cap { a, b, .. } => f(*a, *b),
            Solid::Area { outer, holes, .. } => {
                for l in std::iter::once(outer).chain(holes.iter()) {
                    let n = l.len();
                    for i in 0..n {
                        f(l[i], l[(i + 1) % n]);
                    }
                }
            }
        }
    }
}

/// Even-odd: is the point inside the loop.
pub fn in_loop(l: &[Pt], p: Pt) -> bool {
    let n = l.len();
    let mut inside = false;
    let mut j = n.wrapping_sub(1);
    for i in 0..n {
        let (xi, yi) = l[i];
        let (xj, yj) = l[j];
        if (yi > p.1) != (yj > p.1) && p.0 < (xj - xi) * (p.1 - yi) / (yj - yi) + xi {
            inside = !inside;
        }
        j = i;
    }
    inside
}

fn cross(o: Pt, a: Pt, b: Pt) -> f64 {
    (a.0 - o.0) * (b.1 - o.1) - (a.1 - o.1) * (b.0 - o.0)
}

fn nearest_on(p: Pt, a: Pt, b: Pt) -> Pt {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let l2 = dx * dx + dy * dy;
    let t = if l2 > 0.0 { (((p.0 - a.0) * dx + (p.1 - a.1) * dy) / l2).clamp(0.0, 1.0) } else { 0.0 };
    (a.0 + t * dx, a.1 + t * dy)
}

/// The distance between segments a-b and c-d, and the point of a-b nearest to c-d.
pub fn seg_seg(a: Pt, b: Pt, c: Pt, d: Pt) -> (f64, Pt) {
    // they cross: the distance is 0, at the crossing
    let (d1, d2) = (cross(c, d, a), cross(c, d, b));
    let (d3, d4) = (cross(a, b, c), cross(a, b, d));
    if ((d1 > 0.0 && d2 < 0.0) || (d1 < 0.0 && d2 > 0.0)) && ((d3 > 0.0 && d4 < 0.0) || (d3 < 0.0 && d4 > 0.0)) {
        let t = d1 / (d1 - d2);
        return (0.0, (a.0 + t * (b.0 - a.0), a.1 + t * (b.1 - a.1)));
    }
    // else the nearest pair has an end of one of them in it
    let mut best = (seg_dist2(a.0, a.1, c.0, c.1, d.0, d.1), a);
    let e = seg_dist2(b.0, b.1, c.0, c.1, d.0, d.1);
    if e < best.0 {
        best = (e, b);
    }
    for q in [c, d] {
        let e = seg_dist2(q.0, q.1, a.0, a.1, b.0, b.1);
        if e < best.0 {
            best = (e, nearest_on(q, a, b));
        }
    }
    (best.0.sqrt(), best.1)
}

/// The air between two pieces of copper, and the point of `a`'s spine nearest to `b`: above 0 they are
/// apart by that much, at or below 0 they touch or overlap (by that much, or `WITHIN` when one lies
/// inside the other's area).
pub fn gap(a: &Solid, b: &Solid) -> (f64, Pt) {
    let mut best = (f64::MAX, a.any_point());
    a.spine(&mut |p, q| {
        b.spine(&mut |s, t| {
            let (d, at) = seg_seg(p, q, s, t);
            if d < best.0 {
                best = (d, at);
            }
        });
    });
    let g = best.0 - a.r() - b.r();
    // one lies inside the other's area: whole (no edge of one is near the other), or with its rim just
    // at the other's edge (a hole's round pad in the corner of a thermal pad, a radius from two sides)
    if b.holds(a.any_point()) || a.holds(b.any_point()) {
        return (WITHIN, a.any_point());
    }
    if g > 0.0 {
        return (g, best.1);
    }
    // two areas whose edges meet overlap, however thin their rims
    if best.0 == 0.0 && matches!(a, Solid::Area { .. }) && matches!(b, Solid::Area { .. }) {
        return (WITHIN, best.1);
    }
    (g, best.1)
}

/// An area of many edges (a pour's last fill: tens of thousands), with its edges by where they are, so that
/// asking whether a small piece touches it costs what lies near the piece and not the whole outline.
pub struct AreaIndex {
    x0: f64,
    y0: f64,
    nx: usize,
    ny: usize,
    /// per square of `CELL` mm: the edges that pass its box
    cells: Vec<Vec<(Pt, Pt)>>,
    /// per row of `CELL` mm: the edges that reach into it
    rows: Vec<Vec<(Pt, Pt)>>,
    r: f64,
}

const CELL: f64 = 1.0;

impl AreaIndex {
    /// None for a segment, and for an area of so few edges that measuring it whole is as quick.
    pub fn new(s: &Solid) -> Option<AreaIndex> {
        let Solid::Area { outer, holes, r } = s else { return None };
        if outer.len() + holes.iter().map(|h| h.len()).sum::<usize>() < 48 {
            return None;
        }
        let b = s.bbox();
        let (nx, ny) = (((b.2 - b.0) / CELL) as usize + 1, ((b.3 - b.1) / CELL) as usize + 1);
        let mut me = AreaIndex { x0: b.0, y0: b.1, nx, ny, cells: vec![Vec::new(); nx * ny], rows: vec![Vec::new(); ny], r: *r };
        s.spine(&mut |a, b| {
            let (c0, c1) = (me.col(a.0.min(b.0)), me.col(a.0.max(b.0)));
            let (r0, r1) = (me.row(a.1.min(b.1)), me.row(a.1.max(b.1)));
            for y in r0..=r1 {
                me.rows[y].push((a, b));
                for x in c0..=c1 {
                    me.cells[y * nx + x].push((a, b));
                }
            }
        });
        Some(me)
    }
    fn col(&self, x: f64) -> usize {
        (((x - self.x0) / CELL).max(0.0) as usize).min(self.nx - 1)
    }
    fn row(&self, y: f64) -> usize {
        (((y - self.y0) / CELL).max(0.0) as usize).min(self.ny - 1)
    }
    /// Even-odd over the outline and its holes at once: a hole's edges turn the count back.
    fn holds(&self, p: Pt) -> bool {
        let mut inside = false;
        for &(a, b) in &self.rows[self.row(p.1)] {
            if (a.1 > p.1) != (b.1 > p.1) && p.0 < (b.0 - a.0) * (p.1 - a.1) / (b.1 - a.1) + a.0 {
                inside = !inside;
            }
        }
        inside
    }
    /// Do two areas overlap: an edge of one meets an edge of the other, or one lies inside the other.
    pub fn meets(&self, o: &AreaIndex) -> bool {
        let (a, b) = if self.cells.len() <= o.cells.len() { (self, o) } else { (o, self) };
        let first = |ix: &AreaIndex| ix.rows.iter().flatten().next().map(|e| e.0);
        if first(a).map_or(false, |p| b.holds(p)) || first(b).map_or(false, |p| a.holds(p)) {
            return true;
        }
        // (both stand on squares of one size, each from its own corner: an edge asks the squares its box is in)
        a.rows.iter().flatten().any(|&(p, q)| {
            if p.0.max(q.0) < b.x0 || p.1.max(q.1) < b.y0 {
                return false;
            }
            (b.row(p.1.min(q.1))..=b.row(p.1.max(q.1))).any(|y| (b.col(p.0.min(q.0))..=b.col(p.0.max(q.0))).any(|x| b.cells[y * b.nx + x].iter().any(|&(s, t)| seg_seg(p, q, s, t).0 <= 0.0)))
        })
    }
    /// Does the piece overlap the area by at least `by`? What `gap(piece, area) <= -by` says.
    pub fn touches(&self, piece: &Solid, by: f64) -> bool {
        if self.holds(piece.any_point()) {
            return true;
        }
        let need = piece.r() + self.r - by;
        let mut hit = false;
        piece.spine(&mut |p, q| {
            if hit || need < 0.0 {
                return;
            }
            for y in self.row(p.1.min(q.1) - need)..=self.row(p.1.max(q.1) + need) {
                for x in self.col(p.0.min(q.0) - need)..=self.col(p.0.max(q.0) + need) {
                    if self.cells[y * self.nx + x].iter().any(|&(s, t)| seg_seg(p, q, s, t).0 <= need) {
                        hit = true;
                        return;
                    }
                }
            }
        });
        hit
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_indexed_area_answers_as_the_whole_one_does() {
        // a comb of forty teeth with a hole in its back: every small piece, asked both ways
        let mut outer = vec![(0.0, 0.0), (40.0, 0.0), (40.0, 6.0)];
        for k in (0..40).rev() {
            outer.extend([(k as f64 + 0.6, 6.0), (k as f64 + 0.6, 3.0), (k as f64 + 0.2, 3.0), (k as f64 + 0.2, 6.0)]);
        }
        outer.push((0.0, 6.0));
        let area = Solid::Area { outer, holes: vec![vec![(10.0, 1.0), (12.0, 1.0), (12.0, 2.0), (10.0, 2.0)]], r: 0.0 };
        let ix = AreaIndex::new(&area).unwrap();
        for i in 0..420 {
            for j in 0..70 {
                let (x, y) = (i as f64 * 0.1 - 0.95, j as f64 * 0.1 - 0.45);
                for piece in [Solid::circle(x, y, 0.13), Solid::Cap { a: (x, y), b: (x + 0.37, y + 0.21), r: 0.05 }] {
                    assert_eq!(ix.touches(&piece, 1e-4), gap(&piece, &area).0 <= -1e-4, "({}, {})", x, y);
                }
            }
        }
    }

    fn cap(ax: f64, ay: f64, bx: f64, by: f64, r: f64) -> Solid {
        Solid::Cap { a: (ax, ay), b: (bx, by), r }
    }

    #[test]
    fn segments() {
        assert_eq!(seg_seg((0.0, 0.0), (2.0, 0.0), (1.0, -1.0), (1.0, 1.0)).0, 0.0);
        assert!((seg_seg((0.0, 0.0), (2.0, 0.0), (3.0, 4.0), (3.0, 9.0)).0 - 17f64.sqrt()).abs() < 1e-12);
        assert!((seg_seg((0.0, 0.0), (2.0, 0.0), (0.0, 1.0), (2.0, 1.0)).0 - 1.0).abs() < 1e-12);
        // an end on the other segment
        assert_eq!(seg_seg((0.0, 0.0), (2.0, 0.0), (1.0, 0.0), (1.0, 5.0)).0, 0.0);
    }

    #[test]
    fn tracks_and_pads() {
        // two tracks 0.2 wide whose centre lines are 0.35 apart: 0.15 of air
        let (g, _) = gap(&cap(0.0, 0.0, 5.0, 0.0, 0.1), &cap(0.0, 0.35, 5.0, 0.35, 0.1));
        assert!((g - 0.15).abs() < 1e-12);
        // a track ending in the middle of a square pad lies within it; one beside it does not
        let pad = Solid::Area { outer: vec![(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)], holes: vec![], r: 0.0 };
        assert!(gap(&cap(0.5, 0.5, 0.5, 0.6, 0.05), &pad).0 <= WITHIN);
        assert!(gap(&cap(0.5, 0.5, 3.0, 0.5, 0.05), &pad).0 <= 0.0);
        assert!((gap(&cap(1.3, -1.0, 1.3, 2.0, 0.1), &pad).0 - 0.2).abs() < 1e-12);
        // a rounded pad (a polygon grown by r)
        let round = Solid::Area { outer: vec![(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)], holes: vec![], r: 0.1 };
        assert!((gap(&cap(1.3, -1.0, 1.3, 2.0, 0.1), &round).0 - 0.1).abs() < 1e-12);
        // a via in the hole of an island is outside its copper
        let island = Solid::Area { outer: vec![(0.0, 0.0), (10.0, 0.0), (10.0, 10.0), (0.0, 10.0)], holes: vec![vec![(4.0, 4.0), (6.0, 4.0), (6.0, 6.0), (4.0, 6.0)]], r: 0.0 };
        assert!((gap(&Solid::circle(5.0, 5.0, 0.3), &island).0 - 0.7).abs() < 1e-12);
        assert!(gap(&Solid::circle(2.0, 2.0, 0.3), &island).0 <= WITHIN);
        // a round pad inside a square one, its rim at two of the square's sides: it lies within it
        assert!(gap(&Solid::circle(0.25, 0.25, 0.25), &pad).0 <= WITHIN);
        assert!(gap(&pad, &Solid::circle(0.25, 0.25, 0.25)).0 <= WITHIN);
    }
}
