//! Pull tight: a found path redrawn as the fewest straight runs and 45 degree elbows the field allows.

use crate::field::NO_DIR;
use crate::search::{DX, DY};
use crate::passes::{Pass, Step};
use crate::route::stub::Held;
use crate::route::Router;

pub const PASS: Pass = Pass {
    name: "tight",
    about: "every path the route finds is redrawn, before it is laid, as the fewest straight runs and 45 degree elbows the field allows",
    step: Step::Path(Router::smooth),
};

impl Router {
    /// How many steps of the straight run from (x, y), `k` steps along (dx, dy), are a stub's (narrower than the net's full width: `stub`); None
    /// when one may not be taken at all: not clear at the width it would be taken at, or too tight for the full width outside a stub.
    pub(crate) fn line_stubs(&self, net: u16, l: usize, x: i32, y: i32, dx: i32, dy: i32, k: i32, h: &Held) -> Option<u32> {
        let mut n = 0;
        let keep = self.keeps.get(&net);
        for s in 1..=k {
            let (nx, ny) = (x + dx * s, y + dy * s);
            if nx < 0 || ny < 0 || nx >= self.f.w as i32 || ny >= self.f.h as i32 {
                return None;
            }
            // (a net kept to layers stays where it may run)
            if keep.map_or(false, |q| q.off(l, self.f.wx(nx as usize), self.f.wy(ny as usize))) {
                return None;
            }
            // (pulled tight, a track stands in no pin's front the found path was not in: `search::Front`)
            let i = self.f.idx(l, ny as usize, nx as usize);
            if self.costs.in_front.get(i >> 6).map_or(false, |w| w & (1 << (i & 63)) != 0) {
                if let Some(open) = self.front_path.borrow().as_ref() {
                    if self.costs.fronts_at(i, self.f.wx(nx as usize), self.f.wy(ny as usize), self.sc.nets[net as usize].width / 2.0).any(|k| !open.contains(&k)) {
                        return None;
                    }
                }
            }
            let room = |i: usize| self.sroom(i, net).min(self.droom(i, net));
            let d = room(i);
            // (a step the grid is not sure of is measured, as the search measured it)
            let narrow = if d < h.t_nom || room(self.f.idx(l, (ny - dy) as usize, (nx - dx) as usize)) < h.t_nom { self.step_way(h, net, l, ((nx - dx) as usize, (ny - dy) as usize), (nx as usize, ny as usize))? } else { false };
            // (a node another net's cost term prices counts like a stub's: the search paid to keep
            // out of a pin's lane, and the redrawing does not take the track back into it)
            n += narrow as u32 + (!h.wide && h.t_nom > h.t_min && d < h.t_nom) as u32 + (self.costs.step_price(&self.f, self.f.idx(l, ny as usize, nx as usize), net, 1) > 0) as u32;
        }
        Some(n)
    }

    /// Pull a found path tight: on each layer, replace stretches of it by a straight run or one 45 degree
    /// elbow wherever that is clear, taking the longest stretch first. The search only promises a short
    /// path; this is what makes it a drawn one. Ends, vias and the length (never longer) are kept.
    pub(crate) fn smooth(&self, net: u16, path: &[(u8, u16, u16)]) -> Vec<(u8, u16, u16)> {
        let h = self.held(net);
        let mut open: Vec<u32> = Vec::new();
        if !self.costs.fronts.is_empty() && self.sc.nets[net as usize].width > self.sc.rules.track + 1e-9 {
            let half = self.sc.nets[net as usize].width / 2.0;
            for &(l, y, x) in path {
                let i = self.f.idx(l as usize, y as usize, x as usize);
                if self.costs.in_front.get(i >> 6).map_or(false, |w| w & (1 << (i & 63)) != 0) {
                    open.extend(self.costs.fronts_at(i, self.f.wx(x as usize), self.f.wy(y as usize), half));
                }
            }
            open.sort_unstable();
            open.dedup();
        }
        *self.front_path.borrow_mut() = (self.sc.nets[net as usize].width > self.sc.rules.track + 1e-9).then_some(open);
        let out = self.smooth_in(net, path, &h);
        *self.front_path.borrow_mut() = None;
        out
    }

    fn smooth_in(&self, net: u16, path: &[(u8, u16, u16)], h: &Held) -> Vec<(u8, u16, u16)> {
        let h = h.clone();
        let mut out: Vec<(u8, u16, u16)> = Vec::with_capacity(path.len());
        let mut i = 0;
        while i < path.len() {
            let l = path[i].0;
            let mut k = i;
            while k + 1 < path.len() && path[k + 1].0 == l {
                k += 1;
            }
            let run = &path[i..=k];
            if self.costs.step[l as usize][0] == 0 {
                out.extend_from_slice(run);
            } else {
                // a pad with a front and a back is left and reached where the search did it
                // (`passes::exits`), and so is a pad with fences by a free side (`passes::fences`, the
                // sides): the stretch in such a pad and the stretches between are redrawn each by itself,
                // and none turns 90 degrees where it meets the pad's edge
                let pinned = |n: &(u8, u16, u16)| {
                    let i = self.f.idx(n.0 as usize, n.1 as usize, n.2 as usize);
                    self.costs.exits.contains_key(&(i as u32)) || self.costs.in_side(i)
                };
                let step = |a: (u8, u16, u16), b: (u8, u16, u16)| (b.2 as i32 - a.2 as i32, b.1 as i32 - a.1 as i32);
                let fence = |n: &(u8, u16, u16)| {
                    let c = &self.f.cells[self.f.idx(n.0 as usize, n.1 as usize, n.2 as usize)];
                    (c.fdir != NO_DIR && c.sn1 == net).then(|| (DX[c.fdir as usize], DY[c.fdir as usize]))
                };
                let mut s = 0;
                while s < run.len() {
                    let pin = pinned(&run[s]);
                    let mut e = s;
                    while e + 1 < run.len() && pinned(&run[e + 1]) == pin {
                        e += 1;
                    }
                    if e - s < 2 {
                        out.extend_from_slice(&run[s..=e]);
                    } else {
                        // (a run that starts or ends at a pin's fence leaves it, and meets it, on its line)
                        let from = if s > 0 { Some(step(run[s - 1], run[s])) } else { fence(&run[s]) };
                        let to = if e + 1 < run.len() { Some(step(run[e], run[e + 1])) } else { fence(&run[e]).map(|h| (-h.0, -h.1)) };
                        match (from, to) {
                            // the hops are taken from the pad's end, so that the longest one is the one at
                            // the pad
                            (None, Some(t)) => {
                                let back: Vec<(u8, u16, u16)> = run[s..=e].iter().rev().copied().collect();
                                let mut drawn = Vec::with_capacity(back.len());
                                self.smooth_run(net, l as usize, &back, &h, Some((-t.0, -t.1)), None, &mut drawn);
                                out.extend(drawn.into_iter().rev());
                            }
                            _ => self.smooth_run(net, l as usize, &run[s..=e], &h, from, to, &mut out),
                        }
                    }
                    s = e + 1;
                }
            }
            i = k + 1;
        }
        out
    }

    /// `from`, `to`: the heading in which the track comes off a pad on to the run's first node (over
    /// the pad's edge, or out of a pin's fence), and the one in which it goes on from the last. The run
    /// turns less than 90 degrees there, and where it can it runs straight on at the pad and bends at its
    /// other end: between two pads that face each other a row apart, in the middle.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn smooth_run(&self, net: u16, l: usize, run: &[(u8, u16, u16)], h: &Held, from: Option<(i32, i32)>, to: Option<(i32, i32)>, out: &mut Vec<(u8, u16, u16)>) {
        let m = run.len() - 1;
        // per node: is the step on to it a stub's (narrower than the net's full width), and does another
        // net's cost term price it (a pin's lane)? `line_stubs` counts the same
        let costs: Vec<u32> = (0..run.len())
            .map(|k| {
                let (_, y, x) = run[k];
                let i = self.f.idx(l, y as usize, x as usize);
                let narrow = k > 0 && self.step_fixed(h, net, l, (run[k - 1].2 as usize, run[k - 1].1 as usize), (x as usize, y as usize)) == Some(true);
                // (a net that is not held to its width, a pair's centre line: a node too tight for it)
                let tight = !h.wide && h.t_nom > h.t_min && (self.sroom(i, net) < h.t_nom || self.droom(i, net) < h.t_nom);
                narrow as u32 + tight as u32 + (self.costs.step_price(&self.f, i, net, 1) > 0) as u32
            })
            .collect();
        // prefix sums, to ask how much of that a stretch i..=j has at once
        let mut bad = vec![0u32; m + 2];
        for i in 0..=m {
            bad[i + 1] = bad[i] + costs[i];
        }
        let marks = self.marks_of(net);
        let sgn = |v: i32| v.signum();
        // one hop from node i to node j: straight, or an elbow tried both ways; the legs as (dx, dy, steps)
        // (`straight`: only a hop that begins in the heading `from`)
        let connect = |i: usize, j: usize, prev: Option<(i32, i32)>, straight: bool| -> Option<Vec<(i32, i32, i32)>> {
            let (ax, ay) = (run[i].2 as i32, run[i].1 as i32);
            let (bx, by) = (run[j].2 as i32, run[j].1 as i32);
            let (dx, dy) = (bx - ax, by - ay);
            let (adx, ady) = (dx.abs(), dy.abs());
            let nd = adx.min(ady);
            let no = (adx - ady).abs();
            let dd = (sgn(dx), sgn(dy));
            let od = if adx > ady { (sgn(dx), 0) } else { (0, sgn(dy)) };
            // a stretch is never redrawn with more of it too tight for the full width than it had (its
            // first node stays where it is, so it is not counted)
            let had = bad[j + 1] - bad[i + 1];
            let mut opts: Vec<Vec<(i32, i32, i32)>> = Vec::new();
            if nd == 0 || no == 0 {
                opts.push(vec![if nd == 0 { (od.0, od.1, no) } else { (dd.0, dd.1, nd) }]);
            } else {
                opts.push(vec![(od.0, od.1, no), (dd.0, dd.1, nd)]);
                opts.push(vec![(dd.0, dd.1, nd), (od.0, od.1, no)]);
                // the headings the hop should begin and end in: off a pad and on to one, straight
                let (begin, end) = (if i == 0 { from } else { None }, if j == m { to } else { None });
                if let (Some(b), Some(e)) = (begin, end) {
                    // straight at both pads, the other leg between: its two halves as even as they come
                    if b == e && b == od && no >= 2 {
                        opts.push(vec![(od.0, od.1, no - no / 2), (dd.0, dd.1, nd), (od.0, od.1, no / 2)]);
                    } else if b == e && b == dd && nd >= 2 {
                        opts.push(vec![(dd.0, dd.1, nd - nd / 2), (od.0, od.1, no), (dd.0, dd.1, nd / 2)]);
                    }
                }
                // first the one that is straight at a pad; then the one that carries on the way the
                // track was going
                let score = |legs: &Vec<(i32, i32, i32)>| {
                    let (f, g) = ((legs[0].0, legs[0].1), (legs[legs.len() - 1].0, legs[legs.len() - 1].1));
                    2 * (begin == Some(f)) as i32 + 2 * (end == Some(g)) as i32 + (prev == Some(f)) as i32
                };
                opts.sort_by_key(|legs| -score(legs));
            }
            'opt: for legs in opts {
                let f = (legs[0].0, legs[0].1);
                if let Some(p) = prev {
                    // no bend sharper than 90 degrees where this hop joins the last
                    if p.0 * f.0 + p.1 * f.1 < 0 {
                        continue;
                    }
                }
                // nor one of 90 degrees at a pad's edge
                if let (0, Some(p)) = (i, from) {
                    if p.0 * f.0 + p.1 * f.1 <= 0 || (straight && p != f) {
                        continue;
                    }
                }
                if let (true, Some(p)) = (j == m, to) {
                    let g = legs[legs.len() - 1];
                    if p.0 * g.0 + p.1 * g.1 <= 0 {
                        continue;
                    }
                }
                let (mut x, mut y) = (ax, ay);
                let mut necks = 0;
                for &(sx, sy, n) in &legs {
                    match self.line_stubs(net, l, x, y, sx, sy, n, h) {
                        Some(k) => necks += k,
                        None => continue 'opt,
                    }
                    x += sx * n;
                    y += sy * n;
                }
                if necks > had {
                    continue;
                }
                // nor is a track pulled off a checkpoint it passes (`route::guide`)
                let drawn = || {
                    let (mut x, mut y) = (ax, ay);
                    let mut nodes = vec![run[i]];
                    for &(sx, sy, n) in &legs {
                        for _ in 0..n {
                            x += sx;
                            y += sy;
                            nodes.push((l as u8, y as u16, x as u16));
                        }
                    }
                    nodes
                };
                if !marks.is_empty() && !self.keeps_marks(&marks, &run[i..=j], drawn) {
                    continue;
                }
                return Some(legs);
            }
            None
        };
        let first = out.len();
        out.push(run[0]);
        let mut i = 0;
        let mut prev: Option<(i32, i32)> = None;
        while i < m {
            // the farthest node reachable by one hop: try the end, then halve; then feel forward again.
            // Off a pad, first the farthest that a hop reaches which begins straight on the pad's line:
            // a hop that bends at the pad reaches further, and is not wanted for that
            let reach = |straight: bool| -> Option<(usize, Vec<(i32, i32, i32)>)> {
                let mut j = m;
                let mut fail = m + 1;
                let mut legs = None;
                loop {
                    if let Some(v) = connect(i, j, prev, straight) {
                        legs = Some(v);
                        break;
                    }
                    if j == i + 1 {
                        break;
                    }
                    fail = j;
                    j = i + ((j - i) / 2).max(1);
                }
                let mut legs = legs?;
                while fail > j + 1 && fail <= m {
                    let mid = (j + fail) / 2;
                    match connect(i, mid, prev, straight) {
                        Some(v) => {
                            j = mid;
                            legs = v;
                        }
                        None => fail = mid,
                    }
                }
                Some((j, legs))
            };
            let hop = if i == 0 && from.is_some() { reach(true).or_else(|| reach(false)) } else { reach(false) };
            let (j, legs) = hop.unwrap_or_else(|| {
                // the next node as the search had it (a bend the rule above refused, kept as found)
                let (ax, ay) = (run[i].2 as i32, run[i].1 as i32);
                let (bx, by) = (run[i + 1].2 as i32, run[i + 1].1 as i32);
                (i + 1, vec![(bx - ax, by - ay, 1)])
            });
            let (mut x, mut y) = (run[i].2 as i32, run[i].1 as i32);
            for &(sx, sy, n) in &legs {
                for _ in 0..n {
                    x += sx;
                    y += sy;
                    out.push((l as u8, y as u16, x as u16));
                }
                prev = Some((sx, sy));
            }
            i = j;
        }
        let drawn = out.split_off(first);
        out.extend(self.meet(net, l, h, from, to, &marks, drawn));
    }

    /// The bend goes where the lines meet. The hops are taken longest first, and a hop can end a step
    /// past the place the next piece leaves from: then a short piece stands between two long ones, with a
    /// corner at each end of it. Wherever three pieces in a row can be two, the first and the last each run
    /// on along its own line to where the two lines cross, they are: when that is shorter, clear, no
    /// tighter than it was, on every checkpoint the three passed, and turns no more than the pieces did.
    #[allow(clippy::too_many_arguments)]
    fn meet(&self, net: u16, l: usize, h: &Held, from: Option<(i32, i32)>, to: Option<(i32, i32)>, marks: &[(i32, i32, u32)], nodes: Vec<(u8, u16, u16)>) -> Vec<(u8, u16, u16)> {
        if nodes.len() < 4 {
            return nodes;
        }
        // the pieces: (dx, dy, steps)
        let mut legs: Vec<(i32, i32, i32)> = Vec::new();
        for w in nodes.windows(2) {
            let d = (w[1].2 as i32 - w[0].2 as i32, w[1].1 as i32 - w[0].1 as i32);
            match legs.last_mut() {
                Some(last) if (last.0, last.1) == d => last.2 += 1,
                _ => legs.push((d.0, d.1, 1)),
            }
        }
        let p0 = (nodes[0].2 as i32, nodes[0].1 as i32);
        let len = |g: &(i32, i32, i32)| g.2 as f64 * if g.0 != 0 && g.1 != 0 { std::f64::consts::SQRT_2 } else { 1.0 };
        let walk = |at: (i32, i32), g: &[(i32, i32, i32)]| {
            let (mut x, mut y) = at;
            let mut v = vec![(l as u8, y as u16, x as u16)];
            for &(sx, sy, n) in g {
                for _ in 0..n {
                    x += sx;
                    y += sy;
                    v.push((l as u8, y as u16, x as u16));
                }
            }
            v
        };
        // how much of these pieces is too tight for the net's full width; None: not clear at all
        let necks = |at: (i32, i32), g: &[(i32, i32, i32)]| -> Option<u32> {
            let (mut x, mut y) = at;
            let mut n = 0;
            for &(sx, sy, k) in g {
                n += self.line_stubs(net, l, x, y, sx, sy, k, h)?;
                x += sx * k;
                y += sy * k;
            }
            Some(n)
        };
        let mut changed = true;
        while changed {
            changed = false;
            let mut at = p0;
            for k in 0..legs.len().saturating_sub(2) {
                let (a, b, c) = (legs[k], legs[k + 1], legs[k + 2]);
                let here = at;
                at = (at.0 + a.0 * a.2, at.1 + a.1 * a.2);
                // where the first piece's line and the last one's cross: s steps along the first, t along the last
                let det = a.0 * c.1 - a.1 * c.0;
                if det == 0 || a.0 * c.0 + a.1 * c.1 < 0 {
                    continue;
                }
                let d = (a.0 * a.2 + b.0 * b.2 + c.0 * c.2, a.1 * a.2 + b.1 * b.2 + c.1 * c.2);
                let (sn, tn) = (d.0 * c.1 - d.1 * c.0, a.0 * d.1 - a.1 * d.0);
                // (a crossing between two nodes is not one a path of nodes can turn at)
                if sn % det != 0 || tn % det != 0 || sn / det < 0 || tn / det < 0 {
                    continue;
                }
                let new: Vec<(i32, i32, i32)> = [(a.0, a.1, sn / det), (c.0, c.1, tn / det)].into_iter().filter(|g| g.2 > 0).collect();
                if new.iter().map(len).sum::<f64>() > [a, b, c].iter().map(len).sum::<f64>() - 1e-9 {
                    continue;
                }
                // a piece that is gone takes its heading with it: not at a pad, and no turn past 90 degrees
                // where the one left meets its neighbour
                let ahead = |g: (i32, i32, i32), o: Option<(i32, i32)>| o.map_or(true, |o| g.0 * o.0 + g.1 * o.1 >= 0);
                let before = if k == 0 { None } else { Some((legs[k - 1].0, legs[k - 1].1)) };
                let after = legs.get(k + 3).map(|g| (g.0, g.1));
                if (sn == 0 && ((k == 0 && from.is_some()) || !ahead(c, before))) || (tn == 0 && ((k + 3 == legs.len() && to.is_some()) || !ahead(a, after))) {
                    continue;
                }
                let Some(tight) = necks(here, &new) else { continue };
                if necks(here, &[a, b, c]).map_or(false, |had| tight > had) {
                    continue;
                }
                if !marks.is_empty() && !self.keeps_marks(marks, &walk(here, &[a, b, c]), || walk(here, &new)) {
                    continue;
                }
                legs.splice(k..k + 3, new);
                changed = true;
                break;
            }
        }
        walk(p0, &legs)
    }
}
