//! The exact index: the fixed copper as shapes, for the questions the grid cannot answer.

use super::pairs::PairTab;
use crate::field::{Field, Kind};
use crate::geom::{Shape, SLACK};
use std::sync::Arc;

/// The fixed copper as shapes, for exact questions the grid cannot answer (is this off-grid piece of
/// track clear?).
pub struct StaticObj {
    pub kind: Kind,
    pub shape: Shape,
    pub lmask: u32,
    pub net: u16,
    pub extra: f64,
    /// the job that laid it, or NO_JOB (the board's own: pads, the edge, holes, keep-outs)
    pub job: u32,
    /// fixed copper is locked: nothing lifts it
    pub locked: bool,
    /// an area that keeps out some nets only (`PairTab::shut`): which, counted from 1; 0 for all else.
    /// It has no net, and is in the way of the nets it keeps out alone
    pub area: u16,
}

impl StaticObj {
    /// An object of the board itself: no job laid it, nothing lifts it.
    pub fn fixed(kind: Kind, shape: Shape, lmask: u32, net: u16, extra: f64) -> StaticObj {
        StaticObj { kind, shape, lmask, net, extra, job: crate::field::NO_JOB, locked: true, area: 0 }
    }
}

/// What an object that asks less than the board's clearance (`extra` below 0: a keep-out, which asks
/// none) is stamped into the field with. The field holds one distance a node, the object's own grown by
/// the clearance it does not ask, and a track is cleared for a step between two nodes by that distance
/// with an allowance for the sag of the straight piece toward a corner (`Router::thr`). The sag is that
/// of a track as wide as its half-width and the clearance together; past a corner that asks no clearance
/// the real sag, of the half-width alone, is more. The difference at the narrowest track of the board
/// (half-width `half`), where it is most, comes off what is stamped, so the grid is sure only where the
/// piece is clear and the band below it is measured (`Tight`).
pub(crate) fn stamped(extra: f64, pitch: f64, half: f64) -> f64 {
    if extra >= 0.0 {
        return extra;
    }
    let (c, s) = (-extra, pitch * pitch / 2.0);
    extra + ((half * half + s).sqrt() - ((half + c) * (half + c) + s).sqrt() + c).max(0.0)
}

pub struct StaticIndex {
    pub objs: Vec<StaticObj>,
    pub(crate) x0: f64,
    pub(crate) y0: f64,
    pub(crate) cell: f64,
    pub(crate) nx: usize,
    pub(crate) ny: usize,
    pub(crate) reach: f64,
    pub(crate) buckets: Vec<Vec<u32>>,
    /// what the rules between net classes ask between two nets, where the board has such a rule
    pub(crate) pairs: Option<Arc<PairTab>>,
}

impl StaticIndex {
    /// `reach`: how far from a piece of track fixed copper is asked after (the most any net keeps, and
    /// where `pairs` ask more between two nets, that).
    pub(crate) fn new(minx: f64, miny: f64, maxx: f64, maxy: f64, reach: f64, pairs: Option<Arc<PairTab>>) -> StaticIndex {
        let cell = 2.0;
        let nx = ((maxx - minx) / cell).ceil() as usize + 2;
        let ny = ((maxy - miny) / cell).ceil() as usize + 2;
        StaticIndex { objs: Vec::new(), x0: minx - cell, y0: miny - cell, cell, nx, ny, reach, buckets: vec![Vec::new(); nx * ny], pairs }
    }
    pub(crate) fn bucket(&self, x: f64, y: f64) -> (usize, usize) {
        let bx = ((x - self.x0) / self.cell).floor().clamp(0.0, (self.nx - 1) as f64) as usize;
        let by = ((y - self.y0) / self.cell).floor().clamp(0.0, (self.ny - 1) as f64) as usize;
        (bx, by)
    }
    pub(crate) fn add(&mut self, o: StaticObj) {
        let (x0, y0, x1, y1) = o.shape.bbox();
        let m = self.reach + o.extra.max(0.0);
        let (bx0, by0) = self.bucket(x0 - m, y0 - m);
        let (bx1, by1) = self.bucket(x1 + m, y1 + m);
        let id = self.objs.len() as u32;
        for by in by0..=by1 {
            for bx in bx0..=bx1 {
                self.buckets[by * self.nx + bx].push(id);
            }
        }
        self.objs.push(o);
    }
    /// Is a pad of this net on these layers nearer than `t` to a point?
    pub(crate) fn own_pad_within(&self, p: (f64, f64), lmask: u32, net: u16, t: f64) -> bool {
        let (cx, cy) = self.bucket(p.0, p.1);
        for by in cy.saturating_sub(1)..=(cy + 1).min(self.ny - 1) {
            for bx in cx.saturating_sub(1)..=(cx + 1).min(self.nx - 1) {
                for &i in &self.buckets[by * self.nx + bx] {
                    let o = &self.objs[i as usize];
                    if o.kind == Kind::Pad && o.net == net && o.lmask & lmask != 0 && o.shape.dist(p.0, p.1) < t {
                        return true;
                    }
                }
            }
        }
        false
    }
    /// Is the object in the way of a net: all that is fixed is, but an area that does not keep the net
    /// out.
    #[inline]
    pub(crate) fn in_way(&self, o: &StaticObj, net: u16) -> bool {
        o.area == 0 || self.pairs.as_deref().map_or(true, |t| t.shut(o.area as usize - 1, net))
    }

    /// The areas that keep a net out in which copper of the net lies: a straight piece a-b of
    /// half-width `half` on the layers of `lmask` (a via: its middle twice, its radius, every layer).
    /// In one by more than `SLACK`, the measure of everything. Each area once, by its place among the
    /// areas (`PairTab::keepout_of`). The piece is looked for as wide as it is: copper the board came
    /// with may be wider than any the index was built to ask after (`reach`).
    pub(crate) fn shut_areas(&self, a: (f64, f64), b: (f64, f64), half: f64, lmask: u32, net: u16) -> Vec<usize> {
        let mut out: Vec<usize> = Vec::new();
        let Some(t) = self.pairs.as_deref() else { return out };
        let (bx0, by0) = self.bucket(a.0.min(b.0) - half, a.1.min(b.1) - half);
        let (bx1, by1) = self.bucket(a.0.max(b.0) + half, a.1.max(b.1) + half);
        for by in by0..=by1 {
            for bx in bx0..=bx1 {
                for &i in &self.buckets[by * self.nx + bx] {
                    let o = &self.objs[i as usize];
                    if o.area != 0 && o.lmask & lmask != 0 && t.shut(o.area as usize - 1, net) && !out.contains(&(o.area as usize - 1)) && o.shape.dist_seg(a, b) < half - SLACK {
                        out.push(o.area as usize - 1);
                    }
                }
            }
        }
        out
    }

    /// Does copper of a net lie in an area that keeps the net out (`shut_areas`)?
    pub(crate) fn in_shut_area(&self, a: (f64, f64), b: (f64, f64), half: f64, lmask: u32, net: u16) -> bool {
        !self.shut_areas(a, b, half, lmask, net).is_empty()
    }

    /// Is a straight piece of track a-b of half-width `half` at least `clr` from every other net's fixed
    /// copper, and as far from each net's copper as a rule between its class and that net's asks?
    /// Measured exactly, piece against shape, and to within `SLACK`, as everywhere.
    pub(crate) fn track_clear(&self, a: (f64, f64), b: (f64, f64), half: f64, clr: f64, lmask: u32, net: u16) -> bool {
        let (bx0, by0) = self.bucket(a.0.min(b.0), a.1.min(b.1));
        let (bx1, by1) = self.bucket(a.0.max(b.0), a.1.max(b.1));
        let need = half + clr - SLACK;
        let pairs = self.pairs.as_deref();
        for by in by0..=by1 {
            for bx in bx0..=bx1 {
                for &i in &self.buckets[by * self.nx + bx] {
                    let o = &self.objs[i as usize];
                    if o.lmask & lmask == 0 || (o.net == net && net != 0) || !self.in_way(o, net) {
                        continue;
                    }
                    let d = o.shape.dist_seg(a, b);
                    if d - o.extra < need {
                        return false;
                    }
                    // (a rule between two classes is about copper: no clearance of the object's own is in
                    // the distance. A via the board came with stands as the circle its hole's room makes
                    // of it where that is wider than its copper, and the rule is kept from that)
                    if let Some(t) = pairs.filter(|_| o.kind.copper()) {
                        if d < half + t.ask(net, o.net) - SLACK {
                            return false;
                        }
                    }
                }
            }
        }
        true
    }
}

/// What measures a piece of track of one net exactly, where the grid cannot tell (`Router::t_low`): the
/// fixed copper as shapes, the routed copper as it lies, and every net's clearance.
pub struct Tight<'a> {
    pub statics: &'a StaticIndex,
    /// per net: the clearance it keeps (the board's, or its own when that is more), and how much more
    /// than the board's that is
    pub clr: &'a [f64],
    pub more: &'a [f64],
    /// what the rules between net classes ask between two nets, where the board has such a rule
    pub pairs: Option<&'a PairTab>,
}

impl Tight<'_> {
    /// Is the piece a-b of half-width `half` clear of every other net's fixed copper on layer l?
    pub fn fixed(&self, a: (f64, f64), b: (f64, f64), half: f64, net: u16, l: usize) -> bool {
        self.statics.track_clear(a, b, half, self.clr[net as usize], 1 << l, net)
    }

    /// How far short of its clearance from a piece of routed copper the piece a-b is, when it is.
    fn short(&self, o: &crate::field::DynObj, a: (f64, f64), b: (f64, f64), half: f64, net: u16) -> bool {
        let need = half + (o.r - self.more[o.net as usize]) + super::pairs::keep(self.clr, self.pairs, net, o.net) - SLACK;
        crate::geom::seg_seg_dist2(a, b, (o.ax, o.ay), (o.bx, o.by)) < need * need
    }

    /// Does the point stand on a routed track of the net's own that is narrower than `half` each side: a
    /// stub's piece (`route::stub`)? Within `slack` of the track's copper: an end drawn on its pad's own
    /// line lies a little off its nodes.
    pub fn own_narrow(&self, f: &Field, at: (f64, f64), half: f64, slack: f64, net: u16, l: usize) -> bool {
        let mut yes = false;
        let more = self.more[net as usize];
        f.each_near(l, at, at, |o| {
            yes |= o.net == net && o.kind == Kind::Track && o.r - more < half - 1e-6 && crate::geom::seg_dist2(at.0, at.1, o.ax, o.ay, o.bx, o.by).sqrt() <= o.r + slack;
        });
        yes
    }

    /// Is it clear of every other net's routed copper on layer l?
    pub fn routed(&self, f: &Field, a: (f64, f64), b: (f64, f64), half: f64, net: u16, l: usize) -> bool {
        let mut clear = true;
        f.each_near(l, a, b, |o| clear &= o.net == net || !self.short(o, a, b, half, net));
        clear
    }

    /// The jobs whose routed copper it is too near, with their nets, added to `out`.
    pub fn routed_hits(&self, f: &Field, a: (f64, f64), b: (f64, f64), half: f64, net: u16, l: usize, out: &mut Vec<(u32, u16)>) {
        f.each_near(l, a, b, |o| {
            if o.net != net && self.short(o, a, b, half, net) && !out.contains(&(o.job, o.net)) {
                out.push((o.job, o.net));
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::{stamped, StaticIndex, StaticObj, Tight};
    use crate::field::{DynObj, Field, Kind};
    use crate::geom::Shape;
    use crate::route::pairs::tests::{reach_of, scene, NETS, THREE};
    use crate::route::pairs::PairTab;
    use std::sync::Arc;

    /// QUIET is net 1, LOUD net 2, net 3 of neither: 0.5 mm between QUIET and LOUD, on a board that
    /// keeps 0.2 mm.
    fn table() -> PairTab {
        let sc = scene("", THREE, r#"{"a": "QUIET", "b": "LOUD", "clearance": 0.5}"#, NETS);
        PairTab::new(&sc, &[], &reach_of(&sc), 0.1).expect("a table")
    }

    #[test]
    fn a_piece_keeps_the_rule_between_two_classes_from_fixed_copper_and_from_copper_only() {
        let (q, l, d) = (1u16, 2u16, 3u16);
        let pad = || StaticObj::fixed(Kind::Pad, Shape::Poly { pts: vec![(4.5, 4.5), (5.5, 4.5), (5.5, 5.5), (4.5, 5.5)], r: 0.0 }, 1, q, 0.0);
        let mut ix = StaticIndex::new(0.0, 0.0, 20.0, 20.0, 0.8, Some(Arc::new(table())));
        ix.add(pad());
        ix.add(StaticObj::fixed(Kind::Hole, Shape::Circle { x: 15.0, y: 5.0, r: 0.5 }, 1, q, 0.0));
        // a piece 0.2 mm wide over the pad (at x 5) or the hole (at x 15), its edge `gap` above it
        let clear = |ix: &StaticIndex, gap: f64, x: f64, net: u16| ix.track_clear((x - 1.0, 5.6 + gap), (x + 1.0, 5.6 + gap), 0.1, 0.2, 1, net);
        assert!(clear(&ix, 0.3, 5.0, d) && !clear(&ix, 0.19, 5.0, d), "a net of neither class keeps the board's clearance");
        assert!(!clear(&ix, 0.3, 5.0, l) && !clear(&ix, 0.49, 5.0, l) && clear(&ix, 0.5, 5.0, l), "LOUD keeps the rule from QUIET's pad");
        assert!(clear(&ix, 0.3, 15.0, l) && !clear(&ix, 0.19, 15.0, l), "a hole is no copper: the rule asks nothing of it");
        assert!(ix.track_clear((4.0, 5.9), (6.0, 5.9), 0.1, 0.2, 2, l), "on the other layer the pad is not there");
        // with no rule the same piece is clear at the board's clearance
        let mut plain = StaticIndex::new(0.0, 0.0, 20.0, 20.0, 0.8, None);
        plain.add(pad());
        assert!(clear(&plain, 0.3, 5.0, l));
    }

    /// An area that keeps out some nets only is in the way of the nets it keeps out, on its layers, and
    /// of no other net: a piece of a net it keeps out is not clear where it would lie in it, a piece of
    /// any other net is. Copper lies in it (`in_shut_area`) where it is a net's the area keeps out, on a
    /// layer of the area, and in it by more than the slack.
    #[test]
    fn an_area_is_in_the_way_of_the_nets_it_keeps_out_and_of_no_other() {
        use crate::route::pairs::tests::area;
        // Q 1, L 2 (LOUD), D 3; the area: on the front, x and y from 8 to 12, closed to LOUD
        let (q, l, d) = (1u16, 2u16, 3u16);
        let mut sc = scene("", THREE, "", NETS);
        let k = area(&sc, Some("LOUD"), "", &[]);
        sc.keepouts.push(k);
        let t = PairTab::new(&sc, &[], &reach_of(&sc), 0.1).expect("a table");
        let mut ix = StaticIndex::new(0.0, 0.0, 20.0, 20.0, 0.8, Some(Arc::new(t)));
        let sq = || Shape::Poly { pts: vec![(8.0, 8.0), (12.0, 8.0), (12.0, 12.0), (8.0, 12.0)], r: 0.0 };
        // (a keep-out is held to its edge: the board's clearance is not asked of it)
        ix.add(StaticObj { area: 1, ..StaticObj::fixed(Kind::Keepout, sq(), 1, 0, -0.2) });
        assert!(ix.in_way(&ix.objs[0], l) && !ix.in_way(&ix.objs[0], d) && !ix.in_way(&ix.objs[0], q));
        // a piece 0.2 mm wide across the area at y, on the layers of `lmask`
        let clear = |ix: &StaticIndex, y: f64, net: u16, lmask: u32| ix.track_clear((6.0, y), (14.0, y), 0.1, 0.2, lmask, net);
        assert!(!clear(&ix, 10.0, l, 1) && clear(&ix, 10.0, d, 1) && clear(&ix, 10.0, q, 1), "in the way of LOUD alone");
        assert!(clear(&ix, 10.0, l, 2), "and on its own layer alone");
        assert!(clear(&ix, 7.9, l, 1) && !clear(&ix, 7.95, l, 1), "to its edge");
        let lies = |ix: &StaticIndex, y: f64, net: u16, lmask: u32| ix.in_shut_area((6.0, y), (14.0, y), 0.1, lmask, net);
        assert!(lies(&ix, 10.0, l, 1), "LOUD's copper on the front lies in it");
        assert!(!lies(&ix, 10.0, d, 1) && !lies(&ix, 10.0, q, 1), "no other net's does");
        assert!(!lies(&ix, 10.0, l, 2), "nor LOUD's on the back");
        assert!(!lies(&ix, 7.9, l, 1) && lies(&ix, 7.95, l, 1), "by more than the slack");
        // a piece wider than the index was built to ask after (0.8 mm), its middle line 2.1 mm from the area
        let wide = |ix: &StaticIndex, half: f64| ix.in_shut_area((9.0, 5.9), (11.0, 5.9), half, 1, l);
        assert!(wide(&ix, 2.5) && !wide(&ix, 2.0), "a wide piece lies in it by its edge");
        // the same square as a keep-out of all is in every net's way
        let mut all = StaticIndex::new(0.0, 0.0, 20.0, 20.0, 0.8, None);
        all.add(StaticObj::fixed(Kind::Keepout, sq(), 1, 0, -0.2));
        assert!(all.in_way(&all.objs[0], d) && !clear(&all, 10.0, d, 1) && !lies(&all, 10.0, l, 1), "and no copper is said to lie in it");
    }

    #[test]
    fn a_piece_keeps_the_rule_between_two_classes_from_routed_copper() {
        let t = table();
        let (q, l, d) = (1u16, 2u16, 3u16);
        let ix = StaticIndex::new(0.0, 0.0, 6.0, 6.0, 0.8, None);
        let mut f = Field::new(0.0, 0.0, 6.0, 6.0, 0.1, 2, 0.5, (0.0, 0.0));
        f.set_pairs(t.layer_of.clone(), t.reach.clone(), vec![0.0; 5], t.of_areas.clone());
        // a routed track of QUIET along y = 1, 0.2 mm wide
        f.add_obj(DynObj { kind: Kind::Track, net: q, job: 7, locked: false, layer: 0, ax: 1.0, ay: 1.0, bx: 4.0, by: 1.0, r: 0.1, alive: true });
        let (clr, more) = (vec![0.2; 5], vec![0.0; 5]);
        let tight = Tight { statics: &ix, clr: &clr, more: &more, pairs: Some(&t) };
        // a piece 0.2 mm wide beside it, `gap` between the two edges
        let clear = |tight: &Tight, gap: f64, net: u16| tight.routed(&f, (1.0, 1.2 + gap), (4.0, 1.2 + gap), 0.1, net, 0);
        assert!(clear(&tight, 0.3, d) && !clear(&tight, 0.19, d), "a net of neither class keeps the board's clearance");
        assert!(!clear(&tight, 0.3, l) && !clear(&tight, 0.49, l) && clear(&tight, 0.5, l), "LOUD keeps the rule from QUIET's track");
        let mut hits = Vec::new();
        tight.routed_hits(&f, (1.0, 1.5), (4.0, 1.5), 0.1, l, 0, &mut hits);
        assert_eq!(hits, [(7, q)]);
        hits.clear();
        tight.routed_hits(&f, (1.0, 1.5), (4.0, 1.5), 0.1, d, 0, &mut hits);
        assert!(hits.is_empty());
        let plain = Tight { statics: &ix, clr: &clr, more: &more, pairs: None };
        assert!(clear(&plain, 0.3, l), "with no rule: the board's clearance");
    }

    /// Two nodes a diagonal step apart, a corner that asks no clearance anywhere beside them: wherever
    /// the grid is sure of both nodes, the track between them is clear of the corner.
    #[test]
    fn where_the_grid_is_sure_beside_a_keep_out_the_track_is_clear_of_it() {
        let (p, c): (f64, f64) = (0.1, 0.2);
        for &low in &[0.05f64, 0.0635, 0.1] {
            for &half in &[low, 0.15, 0.25] {
                let sure = ((half + c) * (half + c) + p * p / 2.0).sqrt();
                let extra = stamped(-c, p, low);
                let (a, b) = ((0.0, 0.0), (p, -p));
                let mut tightest = f64::MAX;
                for i in -80..=120 {
                    for j in -120..=80 {
                        let k = (i as f64 * 0.005, j as f64 * 0.005);
                        let d = |q: (f64, f64)| crate::geom::hypot(k.0 - q.0, k.1 - q.1);
                        if d(a) - extra >= sure && d(b) - extra >= sure {
                            tightest = tightest.min(crate::geom::seg_seg_dist2(a, b, k, k).sqrt());
                        }
                    }
                }
                assert!(tightest >= half, "half {half}, narrowest {low}: {tightest}");
            }
        }
        assert_eq!(stamped(0.1, p, 0.05), 0.1, "what asks more than the board's clearance is stamped as it is");
    }
}
