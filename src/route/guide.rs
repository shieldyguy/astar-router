//! A guided connection: one net taken from one pad to another through checkpoints, in order.
//!
//! A checkpoint is a place the track is to pass, not a point it is pinned to: the track passes within
//! `Cfg::guide_mm` of it, wherever in that round is tidiest. The way is found leg by leg (the pad to
//! the first checkpoint, each checkpoint to the next, the last to the far pad), every leg by the
//! search every connection is found by, and the legs are laid as one path: pulled tight as one, drawn
//! as one, so nothing marks a checkpoint in the copper but that the track passes there. The path is
//! found and pulled tight to within half the round (`Router::keeps_marks`); the other half is the room
//! an arc has to cut the corner the track turns there (`Router::arc_keeps_marks`).
//!
//! A leg the board leaves no way for is not forced. A checkpoint given where no track of the net can
//! come (in a keep-out, in another net's clearance, behind a wall) is moved to the nearest place one
//! can, when that is within `Cfg::guide_reach_mm`, and the report says so. Past that the guide is not
//! laid at all: the leg is named, with how near the track comes and what stands there, and the net is
//! left open.
//!
//! Nothing is lifted for a guide: a leg goes where no other copper is.
//!
//! An end of a guide is a pad, or a place on copper the net has on the board already (`End::At`): the
//! end of a track, a via, a place where tracks meet. The track starts or ends at that very place, on
//! the copper's own line: what was cut from a track to move a thing is laid again so (`io::scoot`).

use super::{Ask, Node, Router};
use crate::geom::hypot;
use crate::search::{DX, DY};

/// A guide as it is asked for (`Cfg::guides`): names, and places in mm.
#[derive(Clone, Debug)]
pub struct Guide {
    pub net: String,
    /// the ends the connection runs between: a pad, REF.NUM, or a place on the net's own copper,
    /// X,Y or X,Y@LAYER
    pub from: String,
    pub to: String,
    /// the checkpoints in order: (x, y, the layer the track is to be on there; None: any)
    pub through: Vec<(f64, f64, Option<String>)>,
}

/// A checkpoint on the grid.
#[derive(Clone)]
pub struct Mark {
    /// where it was asked for, mm
    pub asked: (f64, f64),
    /// its middle now, as a node (x, y): where it was asked, or where it was moved to
    pub x: i32,
    pub y: i32,
    /// the layers the track may be on there, as a mask
    pub layers: u32,
    /// moved from where it was asked: how far, mm, and what stood there
    pub moved: Option<(f64, String)>,
}

/// An end of a guide: a pad, or a place on copper the net has already, with the nodes that stand for
/// it and the island of old copper it is on.
#[derive(Clone)]
pub enum End {
    Pad(usize),
    At { at: (f64, f64), nodes: Vec<Node>, isle: Option<usize> },
}

/// A place given as an end: X,Y or X,Y@LAYER.
pub fn place_of(s: &str) -> Option<(f64, f64, Option<String>)> {
    let (at, layer) = match s.split_once('@') {
        Some((at, l)) if !l.is_empty() => (at, Some(l.to_string())),
        Some(_) => return None,
        None => (s, None),
    };
    let (x, y) = at.split_once(',')?;
    Some((x.trim().parse().ok()?, y.trim().parse().ok()?, layer))
}

/// A guide of the board: resolved, and what became of it the last time its net was routed.
#[derive(Clone)]
pub struct Guided {
    pub net: u16,
    pub from: End,
    pub to: End,
    pub marks: Vec<Mark>,
    /// laid: how many nodes the path through the checkpoints has
    pub laid: Option<usize>,
    /// not laid: which leg, and what is in the way
    pub failed: Option<String>,
}

impl Router {
    /// The guides the settings ask for, on this board's grid.
    pub(crate) fn find_guides(&mut self) {
        for g in self.cfg.guides.clone() {
            let Some(net) = self.sc.nets.iter().position(|n| n.name == g.net) else { continue };
            let all: u32 = self.routable.iter().fold(0, |m, &l| m | (1 << l));
            let end = |r: &Router, name: &str| match place_of(name) {
                Some((x, y, layer)) => {
                    let layers = layer.as_ref().and_then(|l| r.sc.layers.iter().position(|n| n == l)).map_or(all, |l| (1 << l) & all);
                    let (nodes, isle) = r.copper_nodes(net as u16, (x, y), layers);
                    Some(End::At { at: (x, y), nodes, isle })
                }
                None => r.sc.pads.iter().position(|p| format!("{}.{}", p.ref_, p.num) == name).map(End::Pad),
            };
            let (Some(from), Some(to)) = (end(self, &g.from), end(self, &g.to)) else { continue };
            let marks = g
                .through
                .iter()
                .map(|(x, y, layer)| {
                    let (nx, ny) = self.f.node_near(*x, *y);
                    let layers = layer.as_ref().and_then(|l| self.sc.layers.iter().position(|n| n == l)).map_or(all, |l| (1 << l) & all);
                    Mark { asked: (*x, *y), x: nx as i32, y: ny as i32, layers, moved: None }
                })
                .collect();
            self.guided.push(Guided { net: net as u16, from, to, marks, laid: None, failed: None });
        }
    }

    /// The nodes that stand for a place on the net's old copper: those of its islands whose copper is
    /// within a node's reach of the place, on these layers, and the island they are of.
    fn copper_nodes(&self, net: u16, at: (f64, f64), layers: u32) -> (Vec<Node>, Option<usize>) {
        // (the nodes within three quarters of a pitch; where the copper there is too thin or too far off
        // the grid for one, those within a pitch and a half: the track is drawn to the place itself)
        for reach in [self.cfg.pitch * 0.75, self.cfg.pitch * 1.5] {
            let found = self.copper_nodes_within(net, at, layers, reach);
            if !found.0.is_empty() {
                return found;
            }
        }
        (Vec::new(), None)
    }

    fn copper_nodes_within(&self, net: u16, at: (f64, f64), layers: u32, reach: f64) -> (Vec<Node>, Option<usize>) {
        let mut best: (f64, Vec<Node>, Option<usize>) = (f64::MAX, Vec::new(), None);
        for (k, isle) in self.old.isles.iter().enumerate().filter(|(_, i)| i.net == net) {
            let near: Vec<(f64, Node)> = isle
                .nodes
                .iter()
                .filter(|n| layers & (1 << n.0) != 0)
                .map(|&n| {
                    let p = self.old.at.get(&n).copied().unwrap_or((self.f.wx(n.2 as usize), self.f.wy(n.1 as usize)));
                    (hypot(p.0 - at.0, p.1 - at.1), n)
                })
                .filter(|(d, _)| *d <= reach)
                .collect();
            let Some(least) = near.iter().map(|x| x.0).min_by(|a, b| a.partial_cmp(b).unwrap()) else { continue };
            if least < best.0 {
                best = (least, near.into_iter().map(|x| x.1).collect(), Some(k));
            }
        }
        (best.1, best.2)
    }

    /// An end as the report names it.
    fn end_name(&self, e: &End) -> String {
        match e {
            End::Pad(p) => format!("{}.{}", self.sc.pads[*p].ref_, self.sc.pads[*p].num),
            End::At { at, .. } => format!("its copper at ({:.2}, {:.2})", at.0, at.1),
        }
    }

    /// How far round a checkpoint a path is found and pulled tight, in nodes, squared: half the round.
    fn mark_r2(&self) -> i32 {
        let r = (self.cfg.guide_mm / 2.0 / self.cfg.pitch).round().max(1.0) as i32;
        r * r
    }

    fn mark_mm(&self) -> f64 {
        (self.mark_r2() as f64).sqrt() * self.cfg.pitch + 1e-9
    }

    /// The checkpoints of a net's guides: (x, y, layers), as nodes.
    pub(crate) fn marks_of(&self, net: u16) -> Vec<(i32, i32, u32)> {
        self.guided.iter().filter(|g| g.net == net).flat_map(|g| g.marks.iter().map(|m| (m.x, m.y, m.layers))).collect()
    }

    /// Is the node within a checkpoint's round?
    fn at_mark(&self, m: &(i32, i32, u32), n: Node) -> bool {
        let (dx, dy) = (n.2 as i32 - m.0, n.1 as i32 - m.1);
        m.2 & (1 << n.0) != 0 && dx * dx + dy * dy <= self.mark_r2()
    }

    /// Pulling tight keeps a track on its checkpoints: a stretch of a path (`old`, the nodes as found) may
    /// be redrawn as `new` only when `new` passes every checkpoint `old` passed.
    pub(crate) fn keeps_marks(&self, marks: &[(i32, i32, u32)], old: &[Node], new: impl Fn() -> Vec<Node>) -> bool {
        let passed: Vec<&(i32, i32, u32)> = marks.iter().filter(|m| old.iter().any(|&n| self.at_mark(m, n))).collect();
        if passed.is_empty() {
            return true;
        }
        let new = new();
        passed.iter().all(|m| new.iter().any(|&n| self.at_mark(m, n)))
    }

    /// Rounding a corner keeps a track on its checkpoints: where the tip an arc cuts off (the corner `p`,
    /// from `s` to `e`) passes within a checkpoint's round, the arc (`chords`) passes within it too.
    pub(crate) fn arc_keeps_marks(&self, net: u16, layer: u8, s: (f64, f64), p: (f64, f64), e: (f64, f64), chords: &[(f64, f64)]) -> bool {
        let r2 = self.cfg.guide_mm * self.cfg.guide_mm;
        self.marks_of(net).iter().filter(|m| m.2 & (1 << layer) != 0).all(|m| {
            let (x, y) = (self.f.wx(m.0 as usize), self.f.wy(m.1 as usize));
            let tip = crate::geom::seg_dist2(x, y, s.0, s.1, p.0, p.1).min(crate::geom::seg_dist2(x, y, p.0, p.1, e.0, e.1));
            tip > r2 || chords.windows(2).any(|w| crate::geom::seg_dist2(x, y, w[0].0, w[0].1, w[1].0, w[1].1) <= r2)
        })
    }

    /// Every node a track of the net may come to from these, as far as what stays and what is laid goes:
    /// the flood of `walled_in`, kept. A bit a node of the field.
    fn flood(&self, net: u16, sources: &[(u8, u16, u16, u32)]) -> Vec<u64> {
        let f = &self.f;
        let (w, h, nl, per) = (f.w, f.h, f.nl, f.w * f.h);
        let (wide, t_low, t_low_nom) = (self.wide(net), self.t_low(net), self.t_low_nom(net));
        let sites = &self.kind(net).ok;
        let site = |k: usize| sites.get(k >> 6).map_or(false, |m| m & (1 << (k & 63)) != 0);
        let keep = self.keeps.get(&net);
        let off = |n: usize| keep.map_or(false, |k| k.off(n / per, f.wx((n % per) % w), f.wy((n % per) / w)));
        // (other nets' laid copper stops a guide as fixed copper does: nothing is lifted for it)
        let free = |n: usize| crate::field::ddist(&f.cells[n], net) >= t_low;
        let mut seen = vec![0u64; per * nl / 64 + 1];
        let mut todo: Vec<usize> = Vec::new();
        for &(l, y, x, _) in sources {
            let i = f.idx(l as usize, y as usize, x as usize);
            if seen[i >> 6] & (1 << (i & 63)) == 0 {
                seen[i >> 6] |= 1 << (i & 63);
                todo.push(i);
            }
        }
        while let Some(i) = todo.pop() {
            let (l, k) = (i / per, i % per);
            let (x, y) = (k % w, k / w);
            if x < 1 || y < 1 || x + 1 >= w || y + 1 >= h {
                continue;
            }
            if self.costs.step[l][0] != 0 {
                for nd in 0..8 {
                    let n = l * per + ((y as i32 + DY[nd]) as usize) * w + (x as i32 + DX[nd]) as usize;
                    if seen[n >> 6] & (1 << (n & 63)) == 0 && self.may_stand(net, wide, t_low, t_low_nom, n) && free(n) && !off(n) {
                        seen[n >> 6] |= 1 << (n & 63);
                        todo.push(n);
                    }
                }
            }
            if site(k) {
                for l2 in (0..nl).filter(|&l2| l2 != l && self.costs.step[l2][0] != 0) {
                    let n = l2 * per + k;
                    if seen[n >> 6] & (1 << (n & 63)) == 0 && free(n) && !off(n) {
                        seen[n >> 6] |= 1 << (n & 63);
                        todo.push(n);
                    }
                }
            }
        }
        seen
    }

    /// The node of a flood nearest a place, on these layers: (how far, mm; the node).
    fn nearest_reached(&self, seen: &[u64], at: (i32, i32), layers: u32) -> Option<(f64, Node)> {
        let (w, per) = (self.f.w, self.f.w * self.f.h);
        let mut best: Option<(i64, Node)> = None;
        for l in (0..self.f.nl).filter(|l| layers & (1 << l) != 0 && self.costs.step[*l][0] != 0) {
            for k in 0..per {
                let i = l * per + k;
                if seen[i >> 6] & (1 << (i & 63)) == 0 {
                    continue;
                }
                let (dx, dy) = ((k % w) as i64 - at.0 as i64, (k / w) as i64 - at.1 as i64);
                let d = dx * dx + dy * dy;
                if best.map_or(true, |b| d < b.0) {
                    best = Some((d, (l as u8, (k / w) as u16, (k % w) as u16)));
                }
            }
        }
        best.map(|(d, n)| ((d as f64).sqrt() * self.cfg.pitch, n))
    }

    /// One leg of a guide: from `sources` to the round of checkpoint `mark`, or to pad `to` when there is
    /// none. The way, when one is free.
    fn guide_leg(&mut self, net: u16, sources: &[(u8, u16, u16, u32)], mark: Option<&Mark>, to: &End, own_vias: &[(u16, u16)], what: String) -> Option<Vec<Node>> {
        let (fw, fh) = (self.f.w as i32, self.f.h as i32);
        let (aim, tlayers) = match mark {
            Some(m) => {
                let r2 = self.mark_r2();
                let r = (r2 as f64).sqrt().ceil() as i32;
                for l in (0..self.f.nl).filter(|l| m.layers & (1 << l) != 0) {
                    for y in (m.y - r).max(1)..=(m.y + r).min(fh - 2) {
                        for x in (m.x - r).max(1)..=(m.x + r).min(fw - 2) {
                            if (x - m.x) * (x - m.x) + (y - m.y) * (y - m.y) <= r2 {
                                self.search.mark_target(&self.f, l, y as usize, x as usize);
                            }
                        }
                    }
                }
                ((m.x, m.y), m.layers)
            }
            None => {
                // (the far pad: the node of it nearest where the leg starts, as a track aims at a pad)
                let (sx, sy) = (sources[0].2 as i32, sources[0].1 as i32);
                let mut aim = (sx, sy);
                let mut best = i64::MAX;
                // (the nodes the leg may end on: the pad's on each of its layers, or the copper's own)
                let ends: Vec<Node> = match to {
                    End::Pad(to) => {
                        let layers = self.pad_layers(*to);
                        self.acc[*to].iter().flat_map(|a| layers.iter().map(move |&l| (l as u8, a.y, a.x))).collect()
                    }
                    End::At { nodes, .. } => nodes.clone(),
                };
                let mut mask = 0u32;
                for (l, y, x) in ends {
                    self.search.mark_target(&self.f, l as usize, y as usize, x as usize);
                    mask |= 1 << l;
                    let (dx, dy) = ((x as i32 - sx) as i64, (y as i32 - sy) as i64);
                    if dx * dx + dy * dy < best {
                        best = dx * dx + dy * dy;
                        aim = (x as i32, y as i32);
                    }
                }
                (aim, mask)
            }
        };
        let cells = (self.f.w * self.f.h) as u64;
        let ask = Ask {
            net,
            sources: sources.to_vec(),
            tbox: (aim.0, aim.1, aim.0, aim.1),
            tlayers,
            plane_goal: None,
            own_vias: own_vias.to_vec(),
            own_pads: Vec::new(),
            via_mm: self.cfg.via_mm,
            rip_mm: self.cfg.rip_mm,
            hard: u64::MAX,
            cap: 2_000_000 + 4 * cells,
            priced: false,
            shut: false,
            down: false, full: false,
            what: if self.cfg.verbose { what } else { String::new() },
        };
        // (no way through another net's copper is taken: a guide lifts nothing)
        let was = std::mem::replace(&mut self.strict, true);
        let found = self.solve(&ask);
        self.strict = was;
        self.search.clear_targets();
        found.map(|(path, _)| path)
    }

    /// A guide of job j's net, laid: the path from its first pad to its last through its checkpoints, as
    /// one path, shaped and committed. None when a leg has no way (`Guided::failed` says which) or the
    /// board's copper joins the two pads already.
    pub(crate) fn lay_guide(&mut self, j: usize, gi: usize) -> Option<Vec<Node>> {
        let (net, from, to) = (self.guided[gi].net, self.guided[gi].from.clone(), self.guided[gi].to.clone());
        self.guided[gi].laid = None;
        self.guided[gi].failed = None;
        let name = |r: &Router, e: &End| r.end_name(e);
        if let (End::Pad(a), End::Pad(b)) = (&from, &to) {
            if self.old.of_pad.get(a).is_some() && self.old.of_pad.get(a) == self.old.of_pad.get(b) {
                self.guided[gi].failed = Some(format!("copper the board came with joins {} and {} already: nothing is laid over it", name(self, &from), name(self, &to)));
                return None;
            }
        }
        let n = self.guided[gi].marks.len();
        let mut sources: Vec<(u8, u16, u16, u32)> = Vec::new();
        match &from {
            End::Pad(p) => self.pad_sources(*p, &mut sources),
            End::At { nodes, .. } => sources.extend(nodes.iter().map(|&(l, y, x)| (l, y, x, 0))),
        }
        let mut own_vias = self.net_vias[net as usize].clone();
        let mut path: Vec<Node> = Vec::new();
        let place = |r: &Router, x: i32, y: i32| format!("({:.2}, {:.2})", r.f.wx(x as usize), r.f.wy(y as usize));
        for leg in 0..=n {
            let ends = |r: &Router| {
                let a = if leg == 0 { name(r, &from) } else { format!("checkpoint {} {}", leg, place(r, r.guided[gi].marks[leg - 1].x, r.guided[gi].marks[leg - 1].y)) };
                let b = if leg == n { name(r, &to) } else { format!("checkpoint {} {}", leg + 1, place(r, r.guided[gi].marks[leg].x, r.guided[gi].marks[leg].y)) };
                format!("leg {} of {}, {} to {}", leg + 1, n + 1, a, b)
            };
            let mark = self.guided[gi].marks.get(leg).cloned();
            let what = format!("guide {} {}", self.sc.nets[net as usize].name, ends(self));
            let mut found = if sources.is_empty() { None } else { self.guide_leg(net, &sources, mark.as_ref(), &to, &own_vias, what.clone()) };
            if found.is_none() {
                // what the leg can reach at all, and how near that comes to where it is headed
                let seen = self.flood(net, &sources);
                let (at, layers) = match &mark {
                    Some(m) => ((m.x, m.y), m.layers),
                    None => match &to {
                        End::Pad(to) => {
                            let (x, y) = self.f.node_near(self.sc.pads[*to].x, self.sc.pads[*to].y);
                            ((x as i32, y as i32), self.pad_layers(*to).iter().fold(0, |m, &l| m | (1 << l)))
                        }
                        End::At { at, nodes, .. } => {
                            let (x, y) = self.f.node_near(at.0, at.1);
                            ((x as i32, y as i32), nodes.iter().fold(0, |m, n| m | (1 << n.0)))
                        }
                    },
                };
                let near = self.nearest_reached(&seen, at, layers);
                let in_way = |r: &Router, n: Node| {
                    let names = r.fixed_near((r.f.wx(n.2 as usize), r.f.wy(n.1 as usize)), n.0 as usize, net, 2);
                    if names.is_empty() { "copper laid since".to_string() } else { names.join(" and ") }
                };
                // a checkpoint no track can come to is moved to the nearest place one can, when that is near
                if let (Some(m), Some((far, node))) = (&mark, near) {
                    if far > self.mark_mm() && far <= self.cfg.guide_reach_mm {
                        let by = in_way(self, node);
                        let mk = &mut self.guided[gi].marks[leg];
                        (mk.x, mk.y) = (node.2 as i32, node.1 as i32);
                        mk.moved = Some((hypot(self.f.wx(node.2 as usize) - m.asked.0, self.f.wy(node.1 as usize) - m.asked.1), by));
                        let moved = self.guided[gi].marks[leg].clone();
                        found = self.guide_leg(net, &sources, Some(&moved), &to, &own_vias, what);
                    }
                }
                if found.is_none() {
                    let why = match near {
                        _ if sources.is_empty() => format!("{} has no place a track can start from", name(self, &from)),
                        Some((far, node)) if far > self.mark_mm() || mark.is_none() => {
                            format!("the board leaves no way: the track comes no nearer than {:.2} mm, at {}, where {} stands in the way", far, place(self, node.2 as i32, node.1 as i32), in_way(self, node))
                        }
                        Some(_) => "the board leaves a way and the search found none within its limit".to_string(),
                        None => "the board leaves no way out of where the leg starts".to_string(),
                    };
                    self.guided[gi].failed = Some(format!("{}: {}; nothing of the guide is laid", ends(self), why));
                    return None;
                }
            }
            let found = found.unwrap();
            for k in 1..found.len() {
                if found[k].0 != found[k - 1].0 {
                    own_vias.push((found[k].2, found[k].1));
                }
            }
            let last = *found.last().unwrap();
            path.extend_from_slice(&found[if path.is_empty() { 0 } else { 1 }..]);
            sources = vec![(last.0, last.1, last.2, 0)];
        }
        // a leg that came back over an earlier one: the loop is left out, unless a checkpoint was on it
        let marks = self.marks_of(net);
        let mut cut: Vec<Node> = Vec::with_capacity(path.len());
        for &node in &path {
            match cut.iter().position(|&c| c == node) {
                Some(k) => cut.truncate(k + 1),
                None => cut.push(node),
            }
        }
        if cut.len() < path.len() && self.keeps_marks(&marks, &path, || cut.clone()) {
            path = cut;
        }
        let path = self.shape(net, path);
        // (an end on the net's own copper is drawn to the very place it was given)
        for e in [&from, &to] {
            if let End::At { at, nodes, .. } = e {
                for &node in nodes {
                    self.jobs[j].moved.push((node, *at));
                }
            }
        }
        let pad = |e: &End| if let End::Pad(p) = e { Some(*p) } else { None };
        self.commit(j, &path, pad(&from), pad(&to));
        self.guided[gi].laid = Some(path.len());
        Some(path)
    }

    /// Where the net's copper as it is drawn passes a checkpoint: the point of it nearest where the
    /// checkpoint was given, and how far that is.
    fn passes(&self, net: u16, m: &Mark) -> ((f64, f64), f64) {
        let mut best = (m.asked, f64::MAX);
        for t in self.jobs.iter().filter(|j| j.net == net).flat_map(|j| j.tracks.iter()).filter(|t| m.layers & (1 << t.layer) != 0) {
            for piece in t.pieces() {
                let pts = match piece {
                    super::Piece::Line(a, b) => vec![a, b],
                    super::Piece::Arc(s, mid, e) => crate::geom::arc_points(s, mid, e, 0.002),
                };
                for w in pts.windows(2) {
                    // the point of the piece nearest the checkpoint
                    let (dx, dy) = (w[1].0 - w[0].0, w[1].1 - w[0].1);
                    let len2 = dx * dx + dy * dy;
                    let u = if len2 < 1e-18 { 0.0 } else { (((m.asked.0 - w[0].0) * dx + (m.asked.1 - w[0].1) * dy) / len2).clamp(0.0, 1.0) };
                    let q = (w[0].0 + u * dx, w[0].1 + u * dy);
                    let d = hypot(q.0 - m.asked.0, q.1 - m.asked.1);
                    if d < best.1 {
                        best = (q, d);
                    }
                }
            }
        }
        best
    }

    /// What the report says of each guide: laid, with where the track passes each checkpoint and which
    /// were moved; or not laid, and why.
    pub(crate) fn guides_said(&self) -> Vec<(u16, Option<(f64, f64)>, String)> {
        let name = |e: &End| self.end_name(e);
        let mut out = Vec::new();
        for g in &self.guided {
            let ends = if g.marks.is_empty() { format!("{} to {}", name(&g.from), name(&g.to)) } else { format!("{} to {} through {} {}", name(&g.from), name(&g.to), g.marks.len(), if g.marks.len() == 1 { "checkpoint" } else { "checkpoints" }) };
            match (&g.laid, &g.failed) {
                (Some(_), _) => {
                    let marks: Vec<String> = g
                        .marks
                        .iter()
                        .enumerate()
                        .map(|(k, m)| {
                            let (at, off) = self.passes(g.net, m);
                            let moved = m.moved.as_ref().map_or(String::new(), |(far, by)| format!(", the checkpoint moved {:.2} mm to a place a track can come: {} stands where it was given", far, by));
                            format!("{} given ({:.2}, {:.2}), passed at ({:.2}, {:.2}), {:.2} mm off{}", k + 1, m.asked.0, m.asked.1, at.0, at.1, off, moved)
                        })
                        .collect();
                    out.push((g.net, None, if marks.is_empty() { format!("{}: laid as one track", ends) } else { format!("{}: laid as one track; {}", ends, marks.join("; ")) }));
                }
                (None, Some(why)) => {
                    let at = match &g.to {
                        End::Pad(p) => (self.sc.pads[*p].x, self.sc.pads[*p].y),
                        End::At { at, .. } => *at,
                    };
                    out.push((g.net, Some(at), format!("{}: not laid: {}", ends, why)))
                }
                _ => {}
            }
        }
        out
    }
}
