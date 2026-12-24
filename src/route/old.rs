//! Copper the board came with: the tracks and vias already on it are part of their nets.
//!
//! Nothing here is moved or lifted. What it joins is joined: the pads a piece of old copper touches, and
//! the pieces that touch each other, are one island, and an island comes into its net's tree whole, pads
//! and copper. A new track may start or end anywhere on it. Two pieces touch as KiCad counts it: their
//! copper overlaps on a layer both are on, by a nanometre or more. That is so of a track whose round end
//! lies on a pad (of an arc only where its line comes onto the pad: KiCad 10.99 does not join an arc to a
//! pad that only its width lies on), of a track that runs over a pad, of two tracks that cross, and of two pads that lie on
//! each other with no track at all (a pin over the edge of a thermal pad, a hole's pad inside it): pads
//! that touch are an island too. What a footprint draws in copper round a pad (a tab, an antenna) is not
//! old copper in this sense: KiCad gives it no net and joins nothing through it, so a track of the pad's
//! net that ends on it is not joined, and the track goes on to the pad.
//!
//! One pad is read more strictly: a pad a move set down on the rim of copper of its own net
//! (`Scene::rim`). That copper was not laid to the pad, and it joins the pad only where its middle comes
//! onto it. The pad then stands alone, and its own job lays its way from its middle.

use super::{Node, Router};
use crate::field::sdist;
use crate::geom::{arc_points, hypot, seg_seg_dist2, Shape};
use crate::scene::{PathPiece, Scene};
use std::collections::HashMap;

/// Pieces of old copper of one net that touch, with the pads they touch.
#[derive(Clone)]
pub(crate) struct Isle {
    pub net: u16,
    /// the pads it joins (indices into the scene's pads)
    pub pads: Vec<usize>,
    /// the nodes that stand on its copper, where a track of the net may stand
    pub nodes: Vec<Node>,
    /// where its vias pass through a layer no track is laid on (a plane's, a closed one): no track
    /// starts there, and a pour of the net on that layer is one copper with the island all the same
    pub through: Vec<Node>,
    /// the layers it reaches: its tracks' own, every layer of a via's span, every layer for a through pad
    pub layers: u32,
    /// whether it has copper of its own: false for pads that lie on each other with no track between
    pub copper: bool,
}

#[derive(Default)]
pub(crate) struct Old {
    pub isles: Vec<Isle>,
    /// pad -> the island it stands in
    pub of_pad: HashMap<usize, usize>,
    /// node -> the point of old copper it stands for: the nearest on a track's middle line, a via's middle
    pub at: HashMap<Node, (f64, f64)>,
    /// how many tracks and vias with a net the board came with
    pub pieces: (usize, usize),
    /// how many pads of how many nets stood on it, counted before the ties were laid (`passes::ties`)
    pub stood: Option<(usize, usize)>,
    /// how many islands are pads alone, lying on each other
    pub pad_isles: usize,
    /// shorts the board came with: a pad, the other net whose copper or pad it lies on, and where. (Pads
    /// of one part that lie on each other are a net tie, the part's own business.)
    pub shorts: Vec<(usize, u16, (f64, f64))>,
    /// the tapped pins (`Scene::taps`) whose run from their pad stands on the board: such a pin is done
    pub tapped: std::collections::HashSet<usize>,
    /// the near pairs (`Scene::near`) the board's copper does not join on their own layer yet: the pad
    /// to join, and the pads of the copper it is to be joined to
    pub near: Vec<(usize, Vec<usize>)>,
    /// with each of them, the nodes on the tracks that copper has on the pads' own layer, no via
    /// between: the pad's track may end on any of them, as on the pads themselves
    pub near_on: Vec<Vec<Node>>,
}

/// One piece: a straight stretch of track, or a via.
pub(crate) struct Piece {
    net: u16,
    lmask: u32,
    a: (f64, f64),
    b: (f64, f64),
    r: f64,
    via: bool,
    /// a stretch of an arc: KiCad joins an arc to a pad by its line, not by its width
    arc: bool,
}

/// How much two pieces of copper must overlap to be one: KiCad's unit of length, a nanometre.
const TOUCH: f64 = 1e-6;

/// How much copper of two nets must overlap to be called a short the board came with: a micron, well
/// past what rounding leaves between two things drawn edge to edge.
const SHORT: f64 = 1e-3;

impl Piece {
    fn touches(&self, o: &Piece) -> bool {
        seg_seg_dist2(self.a, self.b, o.a, o.b).sqrt() <= self.r + o.r - TOUCH
    }
    fn on(&self, pad: &Shape) -> bool {
        pad.dist_seg(self.a, self.b) <= if self.arc { 0.0 } else { self.r } - TOUCH
    }
    /// Does its middle come onto the pad: a track's middle line, a via's middle?
    fn line_on(&self, pad: &Shape) -> bool {
        pad.dist_seg(self.a, self.b) <= 0.0
    }
}

/// The copper as pieces: each straight stretch of a track (an arc as its chords), each via. With each,
/// where it came from: the track and the piece of its path, or the via.
pub(crate) fn pieces_of<'a>(tracks: impl Iterator<Item = &'a crate::scene::OldTrack>, vias: impl Iterator<Item = &'a crate::scene::OldVia>, nl: usize) -> Vec<(Piece, Src)> {
    let all: u32 = (1u32 << nl) - 1;
    let mut pieces: Vec<(Piece, Src)> = Vec::new();
    for (ti, t) in tracks.enumerate() {
        for (pi, piece) in t.path.iter().enumerate() {
            let pts: Vec<(f64, f64)> = match piece {
                PathPiece::Line(v) => vec![(v[0], v[1]), (v[2], v[3])],
                PathPiece::Arc(v) => arc_points((v[0], v[1]), (v[2], v[3]), (v[4], v[5]), 0.005),
            };
            let arc = matches!(piece, PathPiece::Arc(_));
            for w in pts.windows(2) {
                pieces.push((Piece { net: t.net, lmask: 1 << t.layer, a: w[0], b: w[1], r: t.width / 2.0, via: false, arc }, Src::Track(ti, pi)));
            }
        }
    }
    for (vi, v) in vias.enumerate() {
        let lmask = v.span.map_or(all, |(a, z)| (a.min(z)..=a.max(z)).fold(0u32, |m, l| m | (1 << l)));
        pieces.push((Piece { net: v.net, lmask, a: (v.x, v.y), b: (v.x, v.y), r: v.size / 2.0, via: true, arc: false }, Src::Via(vi)));
    }
    pieces
}

/// Where a piece came from (`pieces_of`): the nth track given and the piece of its path, or the nth via.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum Src {
    Track(usize, usize),
    Via(usize),
}

fn find(up: &mut [usize], mut a: usize) -> usize {
    while up[a] != a {
        up[a] = up[up[a]];
        a = up[a];
    }
    a
}

/// One net's pieces (`ks`, among `pieces`) and its pads, where they touch: each joint as two of them,
/// the pieces counted first (0..ks.len()) and the net's pads after them. This is the route's reading of
/// what copper joins, and the one place it is made: the islands are made of it (`Router::touching`),
/// and a move asks it which copper may stand as one pad's own (`io::free::plane_drops`).
pub(crate) fn joints(sc: &Scene, net: u16, pieces: &[Piece], ks: &[usize]) -> Vec<(usize, usize)> {
    let nl = sc.layers.len();
    let all: u32 = (1u32 << nl) - 1;
    let pads = &sc.nets[net as usize].pads;
    let n = ks.len();
    let mut out: Vec<(usize, usize)> = Vec::new();
    let boxes: Vec<(f64, f64, f64, f64)> = ks.iter().map(|&k| (pieces[k].a.0.min(pieces[k].b.0) - pieces[k].r, pieces[k].a.1.min(pieces[k].b.1) - pieces[k].r, pieces[k].a.0.max(pieces[k].b.0) + pieces[k].r, pieces[k].a.1.max(pieces[k].b.1) + pieces[k].r)).collect();
    for i in 0..n {
        for j in i + 1..n {
            let (p, q) = (&pieces[ks[i]], &pieces[ks[j]]);
            let (bi, bj) = (boxes[i], boxes[j]);
            if p.lmask & q.lmask == 0 || bi.0 > bj.2 || bj.0 > bi.2 || bi.1 > bj.3 || bj.1 > bi.3 {
                continue;
            }
            if p.touches(q) {
                out.push((i, j));
            }
        }
    }
    let pmask = |p: usize| if sc.pads[p].tht { all } else if sc.pads[p].back { 1 << (nl - 1) } else { 1 };
    let pboxes: Vec<(f64, f64, f64, f64)> = pads.iter().map(|&p| sc.pads[p].shape.bbox()).collect();
    for pi in 0..pads.len() {
        for pj in pi + 1..pads.len() {
            let (bi, bj) = (pboxes[pi], pboxes[pj]);
            if pmask(pads[pi]) & pmask(pads[pj]) == 0 || bi.0 > bj.2 || bj.0 > bi.2 || bi.1 > bj.3 || bj.1 > bi.3 {
                continue;
            }
            if sc.pads[pads[pi]].shape.overlaps(&sc.pads[pads[pj]].shape, TOUCH) {
                out.push((n + pi, n + pj));
            }
        }
    }
    for (pi, &p) in pads.iter().enumerate() {
        let pad = &sc.pads[p];
        let pmask = pmask(p);
        let pb = pboxes[pi];
        for i in 0..n {
            let q = &pieces[ks[i]];
            let bi = boxes[i];
            if pmask & q.lmask == 0 || bi.0 > pb.2 || pb.0 > bi.2 || bi.1 > pb.3 || pb.1 > bi.3 {
                continue;
            }
            // (a pad a move set down on the rim of its net's copper, `Scene::rim`: the overlap is
            // no joint, and the pad's job lays its way)
            if if sc.rim.contains(&p) { q.line_on(&pad.shape) } else { q.on(&pad.shape) } {
                out.push((i, n + pi));
            }
        }
    }
    out
}

impl Old {
    /// How many pads of how many nets stand on its copper.
    pub fn stand(&self) -> (usize, usize) {
        let mut n: Vec<u16> = self.isles.iter().filter(|i| i.copper && !i.pads.is_empty()).map(|i| i.net).collect();
        n.sort();
        n.dedup();
        (self.isles.iter().filter(|i| i.copper).map(|i| i.pads.len()).sum::<usize>(), n.len())
    }
}

impl Router {
    /// The piece of the board's own copper a pad is on, where it is on any.
    pub fn old_isle(&self, pad: usize) -> Option<usize> {
        self.old.of_pad.get(&pad).copied()
    }

    /// One net's pieces (`ks`, among `pieces`) and its pads, joined where they touch (`joints`): for each
    /// piece, then each pad of the net, the one it is joined up to (`find`).
    fn touching(&self, net: u16, pieces: &[Piece], ks: &[usize]) -> Vec<usize> {
        let mut up: Vec<usize> = (0..ks.len() + self.sc.nets[net as usize].pads.len()).collect();
        for (a, b) in joints(&self.sc, net, pieces, ks) {
            let (ra, rb) = (find(&mut up, a), find(&mut up, b));
            if ra != rb {
                up[ra.max(rb)] = ra.min(rb);
            }
        }
        up
    }

    /// The islands those groups make (`touching`), added to `old`: every group that holds a piece, and
    /// pads that touch each other with no piece between them. No node stands for a piece of a tap's run
    /// (`run`). Returns the island each piece is in.
    fn isles_into(&self, old: &mut Old, net: u16, pieces: &[Piece], ks: &[usize], up: &mut Vec<usize>, run: &[bool]) -> Vec<usize> {
        let sc = &self.sc;
        let nl = sc.layers.len();
        let all: u32 = (1u32 << nl) - 1;
        let pads = &sc.nets[net as usize].pads;
        let n = ks.len();
        let pmask = |p: usize| if sc.pads[p].tht { all } else if sc.pads[p].back { 1 << (nl - 1) } else { 1 };
        let (pitch, reach) = (self.f.pitch, self.f.pitch * 0.5 + 1e-9);
        let mut isle_of: HashMap<usize, usize> = HashMap::new();
        let mut of_piece: Vec<usize> = Vec::with_capacity(n);
        for i in 0..n {
            let root = find(up, i);
            let next = old.isles.len();
            let k = *isle_of.entry(root).or_insert(next);
            if k == next {
                old.isles.push(Isle { net, pads: Vec::new(), nodes: Vec::new(), through: Vec::new(), layers: 0, copper: true });
            }
            of_piece.push(k);
            let q = &pieces[ks[i]];
            old.isles[k].layers |= q.lmask;
            // the nodes on it: along a track's middle line, the node nearest each point of it that lies
            // within half a pitch of the line; a via's nearest node, on each layer it has
            let t = self.t_min(net);
            let len = hypot(q.b.0 - q.a.0, q.b.1 - q.a.1);
            let steps = if q.via { 0 } else { (len / (pitch / 4.0)).ceil() as usize };
            for s in (0..=steps).filter(|_| !run[i]) {
                let u = if steps == 0 { 0.0 } else { s as f64 / steps as f64 };
                let at = (q.a.0 + (q.b.0 - q.a.0) * u, q.a.1 + (q.b.1 - q.a.1) * u);
                let (x, y) = self.f.node_near(at.0, at.1);
                let (wx, wy) = (self.f.wx(x), self.f.wy(y));
                // the point of the piece's middle line nearest the node
                let foot = if len < 1e-9 {
                    q.a
                } else {
                    let v = (((wx - q.a.0) * (q.b.0 - q.a.0) + (wy - q.a.1) * (q.b.1 - q.a.1)) / (len * len)).clamp(0.0, 1.0);
                    (q.a.0 + (q.b.0 - q.a.0) * v, q.a.1 + (q.b.1 - q.a.1) * v)
                };
                let d = hypot(wx - foot.0, wy - foot.1);
                if d > if q.via { pitch } else { reach } {
                    continue;
                }
                if q.via {
                    for l in (0..nl).filter(|l| q.lmask & (1 << l) != 0 && !self.routable.contains(l)) {
                        let node = (l as u8, y as u16, x as u16);
                        if !old.isles[k].through.contains(&node) {
                            old.isles[k].through.push(node);
                        }
                    }
                }
                for &l in self.routable.iter().filter(|&&l| q.lmask & (1 << l) != 0) {
                    if sdist(&self.f.cells[self.f.idx(l, y, x)], net) < t {
                        continue;
                    }
                    let node = (l as u8, y as u16, x as u16);
                    match old.at.get(&node) {
                        Some(&was) if hypot(wx - was.0, wy - was.1) <= d => {}
                        Some(_) => {
                            old.at.insert(node, foot);
                        }
                        None => {
                            old.at.insert(node, foot);
                            old.isles[k].nodes.push(node);
                        }
                    }
                }
            }
        }
        // pads that touch each other with no piece between them are an island too
        let mut mates: HashMap<usize, usize> = HashMap::new();
        for pi in 0..pads.len() {
            *mates.entry(find(up, n + pi)).or_insert(0) += 1;
        }
        for (pi, &p) in pads.iter().enumerate() {
            let root = find(up, n + pi);
            if !isle_of.contains_key(&root) && mates[&root] >= 2 {
                isle_of.insert(root, old.isles.len());
                old.isles.push(Isle { net, pads: Vec::new(), nodes: Vec::new(), through: Vec::new(), layers: 0, copper: false });
                old.pad_isles += 1;
            }
            if let Some(&k) = isle_of.get(&root) {
                old.isles[k].pads.push(p);
                old.of_pad.insert(p, k);
                old.isles[k].layers |= pmask(p);
            }
        }
        of_piece
    }

    /// The islands one net's copper makes with its pads, as `find_old` finds them for the copper the
    /// board came with: for copper that stands as a job's own (`warm`, `tear`). With each piece
    /// (`pieces_of`), the island it is in.
    pub(crate) fn isles_of(&self, net: u16, tracks: &[crate::scene::OldTrack], vias: &[crate::scene::OldVia]) -> (Old, Vec<(Src, usize)>) {
        let (pieces, srcs): (Vec<Piece>, Vec<Src>) = pieces_of(tracks.iter(), vias.iter(), self.sc.layers.len()).into_iter().unzip();
        let ks: Vec<usize> = (0..pieces.len()).collect();
        let mut up = self.touching(net, &pieces, &ks);
        let mut old = Old::default();
        let of_piece = self.isles_into(&mut old, net, &pieces, &ks, &mut up, &vec![false; ks.len()]);
        (old, srcs.into_iter().zip(of_piece).collect())
    }

    /// A net's islands are these from now on (`isles_of`): those it had stand for nothing, and no pad
    /// or node of theirs is kept. Returns where the new ones are among the islands.
    pub(crate) fn set_isles(&mut self, net: u16, new: Old) -> Vec<usize> {
        for k in 0..self.old.isles.len() {
            if self.old.isles[k].net != net {
                continue;
            }
            let dead = std::mem::replace(&mut self.old.isles[k], Isle { net: 0, pads: Vec::new(), nodes: Vec::new(), through: Vec::new(), layers: 0, copper: false });
            for p in &dead.pads {
                self.old.of_pad.remove(p);
            }
            for node in &dead.nodes {
                self.old.at.remove(node);
            }
            if !dead.copper {
                self.old.pad_isles -= 1;
            }
        }
        let base = self.old.isles.len();
        let n = new.isles.len();
        self.old.pad_isles += new.isles.iter().filter(|i| !i.copper).count();
        self.old.isles.extend(new.isles);
        self.old.of_pad.extend(new.of_pad.into_iter().map(|(p, k)| (p, base + k)));
        self.old.at.extend(new.at);
        (base..base + n).collect()
    }

    /// The islands of old copper (`Router::old`). Called once, when the field and the pads' nodes stand.
    pub(crate) fn find_old(&mut self) {
        let sc = &self.sc;
        let nl = sc.layers.len();
        let wired = |n: u16| n != 0 && sc.nets[n as usize].pads.len() >= 2;
        let count = (sc.copper.tracks.iter().filter(|t| wired(t.net) && !t.drawn).count(), sc.copper.vias.iter().filter(|v| wired(v.net)).count());
        let pieces: Vec<Piece> = pieces_of(sc.copper.tracks.iter().filter(|t| wired(t.net) && !t.drawn), sc.copper.vias.iter().filter(|v| wired(v.net)), nl).into_iter().map(|p| p.0).collect();
        let mut old = Old { pieces: count, ..Old::default() };
        // per net: its pieces, then its pads, joined where they touch
        let mut by_net: HashMap<u16, Vec<usize>> = HashMap::new();
        for (k, p) in pieces.iter().enumerate() {
            by_net.entry(p.net).or_default().push(k);
        }
        let none: Vec<usize> = Vec::new();
        for net in (1..sc.nets.len() as u16).filter(|&n| sc.nets[n as usize].pads.len() >= 2) {
            let ks = by_net.get(&net).unwrap_or(&none);
            let pads = &sc.nets[net as usize].pads;
            let n = ks.len();
            let all: u32 = (1u32 << nl) - 1;
            let pmask = |p: usize| if sc.pads[p].tht { all } else if sc.pads[p].back { 1 << (nl - 1) } else { 1 };
            let mut up = self.touching(net, &pieces, ks);
            // a tap (`Scene::taps`): the pin's run is the copper that starts on the pin, as far as the
            // pieces that lie on its pad. Where it gets there the tap stands: no track of the net may
            // start or end on the run, so no node stands for it
            let mut run = vec![false; n];
            for &(pin, mate) in sc.taps.iter().filter(|t| sc.pads[t.0].net == net) {
                let (pp, pm) = (pads.iter().position(|&p| p == pin), pads.iter().position(|&p| p == mate));
                let (Some(pp), Some(pm)) = (pp, pm) else { continue };
                if find(&mut up, n + pp) != find(&mut up, n + pm) {
                    continue;
                }
                let on = |i: usize, p: usize| pmask(p) & pieces[ks[i]].lmask != 0 && pieces[ks[i]].on(&sc.pads[p].shape);
                let mut seen = vec![false; n];
                let mut todo: Vec<usize> = (0..n).filter(|&i| on(i, pin)).collect();
                let mut reaches = false;
                while let Some(i) = todo.pop() {
                    if std::mem::replace(&mut seen[i], true) {
                        continue;
                    }
                    if on(i, mate) {
                        reaches = true;
                        continue;
                    }
                    for j in 0..n {
                        if !seen[j] && pieces[ks[i]].lmask & pieces[ks[j]].lmask != 0 && pieces[ks[i]].touches(&pieces[ks[j]]) {
                            todo.push(j);
                        }
                    }
                }
                if reaches {
                    old.tapped.insert(pin);
                    for i in 0..n {
                        run[i] |= seen[i];
                    }
                }
            }
            // a near pair (`Scene::near`): is the pad joined to its mate by tracks on their own layer, no
            // via between? The mate's copper there: the pads and tracks that touch, from the mate on
            // (per such pair that is not joined: the layers, and the tracks of the mate's copper there)
            let mut on_layer: Vec<(u32, Vec<usize>)> = Vec::new();
            for &(pad, to) in sc.near.iter().filter(|t| sc.pads[t.0].net == net) {
                let lm = pmask(to);
                if pmask(pad) & lm == 0 {
                    continue;
                }
                let on = |i: usize, p: usize| !pieces[ks[i]].via && lm & pieces[ks[i]].lmask != 0 && pmask(p) & pieces[ks[i]].lmask != 0 && pieces[ks[i]].on(&sc.pads[p].shape);
                let mut got: Vec<usize> = vec![to];
                let mut seen = vec![false; n];
                let mut todo: Vec<usize> = (0..n).filter(|&i| on(i, to)).collect();
                while let Some(i) = todo.pop() {
                    if std::mem::replace(&mut seen[i], true) {
                        continue;
                    }
                    for &p in pads.iter() {
                        if !got.contains(&p) && on(i, p) {
                            got.push(p);
                            todo.extend((0..n).filter(|&k| !seen[k] && on(k, p)));
                        }
                    }
                    for k in 0..n {
                        if !seen[k] && !pieces[ks[k]].via && pieces[ks[i]].lmask & pieces[ks[k]].lmask != 0 && pieces[ks[i]].touches(&pieces[ks[k]]) {
                            todo.push(k);
                        }
                    }
                }
                if !got.contains(&pad) {
                    old.near.push((pad, got));
                    on_layer.push((lm & pmask(pad), (0..n).filter(|&i| seen[i] && !run[i]).collect()));
                }
            }
            self.isles_into(&mut old, net, &pieces, ks, &mut up, &run);
            // (the nodes that stand for those tracks, now that the islands have theirs)
            let (pitch, reach) = (self.f.pitch, self.f.pitch * 0.5 + 1e-9);
            for (lm, on) in on_layer {
                let mut nodes: Vec<Node> = Vec::new();
                for i in on {
                    let q = &pieces[ks[i]];
                    let len = hypot(q.b.0 - q.a.0, q.b.1 - q.a.1);
                    let steps = (len / (pitch / 4.0)).ceil() as usize;
                    for s in 0..=steps {
                        let u = if steps == 0 { 0.0 } else { s as f64 / steps as f64 };
                        let (x, y) = self.f.node_near(q.a.0 + (q.b.0 - q.a.0) * u, q.a.1 + (q.b.1 - q.a.1) * u);
                        for &l in self.routable.iter().filter(|&&l| lm & q.lmask & (1 << l) != 0) {
                            let node = (l as u8, y as u16, x as u16);
                            // (a node of the island that this track's own line passes)
                            let near = old.at.get(&node).map_or(false, |_| {
                                let (wx, wy) = (self.f.wx(x), self.f.wy(y));
                                let v = if len < 1e-9 { 0.0 } else { (((wx - q.a.0) * (q.b.0 - q.a.0) + (wy - q.a.1) * (q.b.1 - q.a.1)) / (len * len)).clamp(0.0, 1.0) };
                                hypot(wx - (q.a.0 + (q.b.0 - q.a.0) * v), wy - (q.a.1 + (q.b.1 - q.a.1) * v)) <= reach
                            });
                            if near && !nodes.contains(&node) {
                                nodes.push(node);
                            }
                        }
                    }
                }
                old.near_on.push(nodes);
            }
        }
        // shorts the board came with: a pad that lies on old copper of another net, or on a pad of
        // another net of another part. Nothing here can mend one: it is said, and the run is not whole
        let all: u32 = (1u32 << nl) - 1;
        let pmask = |p: usize| if sc.pads[p].tht { all } else if sc.pads[p].back { 1 << (nl - 1) } else { 1 };
        let wired: Vec<usize> = (0..sc.pads.len()).filter(|&p| sc.pads[p].net != 0).collect();
        let pboxes: Vec<(f64, f64, f64, f64)> = wired.iter().map(|&p| sc.pads[p].shape.bbox()).collect();
        for (i, &p) in wired.iter().enumerate() {
            let (pad, pb) = (&sc.pads[p], pboxes[i]);
            for q in pieces.iter().filter(|q| q.net != pad.net && pmask(p) & q.lmask != 0) {
                if q.a.0.min(q.b.0) - q.r > pb.2 || q.a.0.max(q.b.0) + q.r < pb.0 || q.a.1.min(q.b.1) - q.r > pb.3 || q.a.1.max(q.b.1) + q.r < pb.1 {
                    continue;
                }
                if pad.shape.dist_seg(q.a, q.b) <= q.r - SHORT && !old.shorts.iter().any(|s| s.0 == p && s.1 == q.net) {
                    old.shorts.push((p, q.net, (pad.x, pad.y)));
                }
            }
            for (j, &o) in wired.iter().enumerate().skip(i + 1) {
                let (other, ob) = (&sc.pads[o], pboxes[j]);
                if other.net == pad.net || other.ref_ == pad.ref_ || pmask(p) & pmask(o) == 0 || pb.0 > ob.2 || ob.0 > pb.2 || pb.1 > ob.3 || ob.1 > pb.3 {
                    continue;
                }
                if pad.shape.overlaps(&other.shape, SHORT) {
                    old.shorts.push((p, other.net, (other.x, other.y)));
                }
            }
        }
        self.old = old;
    }

    /// Where the copper is that a path's end node stands for: a track of the job's own that was drawn off
    /// its node, or old copper of the net.
    pub(crate) fn copper_at(&self, j: usize, node: Node) -> Option<(f64, f64)> {
        self.jobs[j].moved.iter().rev().find(|m| m.0 == node).map(|m| m.1).or_else(|| self.old.at.get(&node).copied()).or_else(|| self.kin_at.get(&node).copied())
    }

    /// A join is the copper between the two things it joins. The search starts a path on one node of
    /// the copper it leaves and ends it on the first node of the tree it takes; drawn tight, the path
    /// may stay on the standing track it starts on past that first node, or come onto the one it ends
    /// on before its last, and run along it: track laid on track of its own net, with a hook where it
    /// turns off. So a drawn path starts where it last leaves the island of old copper its first node
    /// stands on, and ends where it first comes onto the island its last node stands on. `joints`: the
    /// nodes other paths end on; one that is not on that island stays in the path. (A net that goes
    /// down into fill ends on pads and vias alone, never on a track: its paths are left whole.)
    /// Returns whether the start moved, and whether the end did.
    pub(crate) fn between(&self, net: u16, path: &mut Vec<Node>, joints: &[Node]) -> (bool, bool) {
        let n = path.len();
        if n < 3 || self.old.at.is_empty() || self.pours.contains_key(&net) {
            return (false, false);
        }
        let isle_of = |node: &Node| self.old.at.get(node).and_then(|_| self.old.isles.iter().position(|i| i.net == net && i.nodes.contains(node)));
        let (first, last) = (isle_of(&path[0]), isle_of(&path[n - 1]));
        if first.is_none() && last.is_none() {
            return (false, false);
        }
        let on: Vec<Option<usize>> = path.iter().map(|node| isle_of(node)).collect();
        let held = |k: usize, isle: Option<usize>| joints.contains(&path[k]) && on[k] != isle;
        let mut b = n - 1;
        if last.is_some() {
            let hi = (1..n - 1).rev().find(|&k| held(k, last)).unwrap_or(0);
            if let Some(k) = (hi + 1..n - 1).find(|&k| on[k] == last) {
                b = k;
            }
        }
        let mut a = 0;
        if first.is_some() {
            let lo = (1..b).find(|&k| held(k, first)).unwrap_or(b);
            if let Some(k) = (1..lo).rev().find(|&k| on[k] == first) {
                a = k;
            }
        }
        path.truncate(b + 1);
        path.drain(..a);
        (a > 0, b < n - 1)
    }
}

#[cfg(test)]
mod tests {
    use crate::route::{route, Cfg, Node};
    use crate::scene::Scene;

    /// A join's drawn path ends where it first comes onto the old copper it ends on, and starts where
    /// it last leaves the old copper it starts on (`Router::between`). T's old track runs west from
    /// its pad along y = 5 and ends on nothing at x = 6.
    #[test]
    fn a_join_is_the_copper_between_the_two_things_it_joins() {
        let pad = |r: &str, x: f64, y: f64| {
            let h = 0.3;
            format!(
                r#"{{"ref": "{r}", "num": "1", "net": "N", "at": [{x}, {y}], "fp": [{x}, {y}], "size": [0.6, 0.6], "tht": false, "shape": {{"poly": [[{}, {}], [{}, {}], [{}, {}], [{}, {}]], "r": 0}}}}"#,
                x - h, y - h, x + h, y - h, x + h, y + h, x - h, y + h
            )
        };
        let text = format!(
            r#"{{"version": 2, "units": "mm", "stack": {{"copper": ["F.Cu", "B.Cu"]}},
 "outline": [{{"line": [0, 0, 12, 0]}}, {{"line": [12, 0, 12, 10]}}, {{"line": [12, 10, 0, 10]}}, {{"line": [0, 10, 0, 0]}}],
 "rules": {{"track": 0.2, "clearance": 0.2, "via": 0.6, "drill": 0.3, "edge": 0.3, "hole_clearance": 0.25}},
 "nets": [{{"name": "N"}}],
 "pads": [{}, {}],
 "copper": {{"tracks": [{{"net": "N", "layer": "F.Cu", "width": 0.2, "path": [{{"line": [10, 5, 6, 5]}}]}}], "vias": [], "zones": []}}}}"#,
            pad("A", 2.0, 5.0),
            pad("T", 10.0, 5.0)
        );
        let sc = Scene::from_json(&crate::json::parse(&text).unwrap()).unwrap();
        let r = route(sc, &Cfg { radius_mm: 0.0, ..Cfg::default() }).unwrap().router;
        assert!(r.open_nets().is_empty());
        let net = r.sc.nets.iter().position(|n| n.name == "N").unwrap() as u16;
        let isle = r.old.isles.iter().find(|i| i.net == net && i.copper).unwrap();
        // three nodes on the old track, from its loose end on, and three off it
        let mut on: Vec<Node> = isle.nodes.iter().copied().filter(|n| r.old.at.contains_key(n)).collect();
        on.sort_by(|a, b| r.old.at[a].partial_cmp(&r.old.at[b]).unwrap());
        on.dedup_by(|a, b| r.old.at[a] == r.old.at[b]);
        assert!(on.len() > 3 && r.old.at[&on[0]].0 < 6.5, "{:?}", on);
        let off = |k: u16| -> Node { (on[0].0, on[0].1 - k, on[0].2 - k) };
        assert!([5, 10, 15].iter().all(|&k| !r.old.at.contains_key(&off(k))));
        // a path that comes onto the track and runs on along it: it ends where it first comes onto it
        let mut path = vec![off(10), off(5), on[0], on[1], on[2]];
        assert_eq!(r.between(net, &mut path, &[]), (false, true));
        assert_eq!(path, vec![off(10), off(5), on[0]]);
        // one that starts on the track and runs along it before it leaves: it starts where it last leaves
        let mut path = vec![on[2], on[1], on[0], off(5), off(10)];
        assert_eq!(r.between(net, &mut path, &[]), (true, false));
        assert_eq!(path, vec![on[0], off(5), off(10)]);
        // a node another path ends on, off the track, stays in the path with what leads to it
        let mut path = vec![off(10), on[0], off(15), on[1], on[2]];
        assert_eq!(r.between(net, &mut path, &[off(15)]), (false, true));
        assert_eq!(path, vec![off(10), on[0], off(15), on[1]]);
        // and a path that only ends on it is as it was
        let mut path = vec![off(10), off(5), on[0]];
        assert_eq!(r.between(net, &mut path, &[]), (false, false));
        assert_eq!(path.len(), 3);
    }
}
