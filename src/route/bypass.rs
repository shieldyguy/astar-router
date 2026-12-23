//! A stated bypass pair (`Cfg::bypass`): a capacitor's pad and the chip pin it serves, joined by a short
//! track of their own on their layer.
//!
//! The rule: a pair's track is laid before any other copper of any net, the nearest pairs first, and it
//! stays: no net is laid through it, and a net that would have stood where it runs goes round. It is a
//! job of its own (`PAIR`), routed before every other job, from the capacitor's pad to any access point
//! of the pin (or of a pad the board's copper already joins to the pin on that layer), touching
//! nothing, on the one layer.
//!
//! How long it may be is the one figure, and the board gives it (`Router::pair_reach`): the track is
//! the pair's way only while its inductance is under that of the shortest other way there could be,
//! down through the board by a via at each end and straight across on another layer, or with no track
//! at all where the net has a pour under both pads. A pair whose pads are further apart than that, or
//! whose way round what stands between them is, has no job's track: its net joins the two like any
//! other pads, and the report says which way was the shorter. The search stands on no node a track of
//! that length could not pass (`search::Query::reach`), so it needs no count of nodes to stop it; a
//! way among those nodes can still be the longer, so the track is measured as its job lays it, between
//! the two pads' copper (`Router::lay_pair`, `Router::off_pads`), and one longer than that length
//! comes up again. The measure is taken before the rounds are over: the copper as it is written has
//! its corners rounded and an end into a fine pin may be drawn again, and differs by that shaping.
//! A pair whose two pads copper that stands joins already (`Router::joined`) is laid no track: it
//! would be a second way between them, and a net's copper is a tree. Where a read of a board looks at
//! such a pair (`Cfg::pairs_at`), its way is laid, measured and taken up again, and noted where a
//! route would keep it (`Router::room`).
//!
//! A track that stays is not gone through while there is another way: a net whose search comes out
//! through one looks again with that copper shut (`Router::solve`). Where that finds nothing the net
//! is laid through it, and the track gives way (`Router::yield_pairs`): it is lifted and looks again,
//! touching nothing, for another way inside its reach, then and each time its net is laid again; the
//! net that went through stands. The net's own job (`net::NET`) starts with the track in its tree
//! and takes the pin on from the capacitor.

use super::{Ask, Job, JobKind, Node, Router};
use crate::estimate::{strip, via, Stackup};

pub const PAIR: JobKind = JobKind { name: "bypass", pass: "route", route: Router::route_pair };

/// How far the estimate can tell two different ways of joining a pair apart: its whole pour-side figure
/// against the solver's on three pairs of the 345-net board came out 0.88 for 0.74, 0.91 for 1.17 and
/// 0.75 for 1.00 nH, a quarter either way. Inside that the two are the same to the chip, and the track
/// is kept: its figure does not depend on the pour staying whole under the chip.
const TIE: f64 = 1.25;

/// Why a pair whose pads stand joined (`Router::joined`) has no track of its own.
pub(crate) const JOINED: &str = "its two pads are joined already by copper that stands, and no second way is laid between them";

impl Router {
    /// One job a stated pair that the board's copper does not join yet (`Old::near`), in the order
    /// they were stated. A net with a plane has no tree to take the pin on from the capacitor, and a
    /// tapped pin's capacitor is joined by its tap run: neither gets one.
    pub(crate) fn make_pair_jobs(&mut self) {
        let name = |p: usize| format!("{}.{}", self.sc.pads[p].ref_, self.sc.pads[p].num);
        let mut todo: Vec<(usize, u16)> = Vec::new();
        for (k, (b, mates)) in self.old.near.iter().enumerate() {
            let net = self.sc.pads[*b].net;
            let n = &self.sc.nets[net as usize];
            if net == 0 || !n.wanted() || n.plane.is_some() || self.old.tapped.contains(b) {
                continue;
            }
            if self.cfg.bypass.iter().any(|x| x.0 == name(*b) && mates.iter().any(|&q| x.1 == name(q))) {
                todo.push((k, net));
            }
        }
        // (the nearest first: a pair one pad-length apart is not walled off by one six apart)
        let gap = |k: usize| {
            let (b, mates) = &self.old.near[k];
            mates.iter().map(|&q| self.sc.pads[*b].shape.gap(&self.sc.pads[q].shape)).fold(f64::MAX, f64::min)
        };
        todo.sort_by(|a, b| gap(a.0).partial_cmp(&gap(b.0)).unwrap().then(a.0.cmp(&b.0)));
        for (k, net) in todo {
            let j = self.add_job(Job::new(PAIR, net, None));
            self.bypass_job.insert(k, (j, None));
        }
    }

    /// How long a pair's track from pad `b` on layer `l` may be, in mm, and what the other way is: the
    /// length at which the track's inductance is that of the shortest way through the board, which is
    /// a via at each end (the net's own, a stub away from a pad that cannot hold it) and, on the layer
    /// they come out on, the net's pour where it
    /// has one under both pads (the loop of the two barrels, as far apart as the pads), else a
    /// track straight across the `d` mm between them. A board that
    /// gives no stackup is taken as the plain board of its layers (`Stackup::plain`). A track's inductance is its loop
    /// over the nearest solid copper under both pads, of any net.
    /// Third, the inductance in nH of a track of `at` mm between them on `l`, by the same figures.
    fn pair_reach(&self, net: u16, b: usize, mates: &[usize], l: usize, d: f64, at: f64) -> (f64, String, f64) {
        let n = &self.sc.nets[net as usize];
        // (the track as `commit` lays it: at the net's width, and no wider than a pad narrower than that
        // until its full width is clear of the pad, half that width past the pad's edge: the neck)
        let w = n.width;
        let neck = |p: usize| Some(self.pad_width(p)).filter(|&pw| !self.sc.pads[p].tht && pw < w - 1e-9);
        let necks: Vec<f64> = neck(b).into_iter().chain(mates.iter().filter(|&&q| self.pad_layers(q).contains(&l)).filter_map(|&q| neck(q)).fold(None, |a: Option<f64>, x| Some(a.map_or(x, |a| a.min(x))))).collect();
        let (pad, drill) = self.sc.via_of(net as usize);
        let k = self.sc.layers.len();
        let st: &Stackup = &self.stack;
        // (copper of net `of`, or of any net, on layer `m` under both pads: a plane, or a zone both stand in)
        let both = |m: usize, of: Option<u16>| {
            let on = |p: usize| self.sc.copper.zones.iter().any(|z| of.map_or(z.net != 0, |n| z.net == n) && z.layer == m && z.outline.len() >= 3 && crate::io::num::inside(&z.outline, (self.sc.pads[p].x, self.sc.pads[p].y)));
            (of.is_none() && self.sc.nets.iter().any(|n| n.plane == Some(m))) || (on(b) && mates.iter().any(|&q| on(q)))
        };
        // (the solid copper a track on `m` runs over: the nearest layer that has some under both pads)
        let h = |m: usize| (0..k).filter(|&p| p != m && both(p, None)).map(|p| st.span(m, p)).fold(None, |a: Option<f64>, x| Some(a.map_or(x, |a| a.min(x))));
        let wide = |len: f64, w: f64, m: usize| strip(len, w, st.copper[m], h(m), st.temp, st.rise, st.inner(m)).l;
        // (the whole length at the net's width, and what each neck's stretch has more at the pad's width)
        let track = |len: f64, m: usize| {
            let a = super::neck(w).min(len / necks.len().max(1) as f64);
            wide(len, w, m) + if m == l { necks.iter().map(|&pw| wide(a, pw, m) - wide(a, w, m)).sum::<f64>() } else { 0.0 }
        };
        let poured = |m: usize| both(m, Some(net));
        // (a via stands off a pad too small to hold it by a stub one via across, as `route::ask` takes it)
        let stub = |p: usize| if self.holds_via(p) { 0.0 } else { track(pad, l) };
        let stubs = stub(b) + mates.iter().map(|&q| stub(q)).fold(f64::MAX, f64::min);
        let mut best: Option<(f64, String)> = None;
        for m in (0..k).filter(|&m| m != l) {
            let pour = poured(m);
            if !pour && !self.routable.contains(&m) {
                continue;
            }
            let span = st.span(l, m);
            // (through a pour: the loop of the two barrels `d` apart, which is the pour's spreading between
            // them too; else each barrel by itself and the track across)
            let nh = stubs + if pour { 2.0 * via(drill, span, st.via_plating, st.temp, st.rise, Some(d.max(drill / 2.0))).l } else { 2.0 * via(drill, span, st.via_plating, st.temp, st.rise, None).l + track(d, m) };
            if best.as_ref().map_or(true, |x| nh < x.0) {
                let what = if pour { format!("two {:.2} mm vias into its pour on {}", pad, self.sc.layers[m]) } else { format!("two {:.2} mm vias and a track on {}", pad, self.sc.layers[m]) };
                best = Some((nh, format!("{}, {:.2} nH", what, nh)));
            }
        }
        let Some((nh, what)) = best else { return (f64::MAX, String::new(), track(at, l)) };
        // (two different ways of joining a pair are told apart only to `TIE`: within it the track is kept)
        let nh = nh * TIE;
        // (the length whose inductance that is: the figure only rises with length)
        let (mut lo, mut hi) = (0.0, 1.0);
        while track(hi, l) < nh {
            hi *= 2.0;
        }
        for _ in 0..40 {
            let mid = (lo + hi) / 2.0;
            if track(mid, l) < nh {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        (lo, what, track(at, l))
    }

    /// What pair `k`'s capacitor is joined to: its pin, or, where another stated capacitor of the same
    /// pin has its track to the pin, stands nearer the pin, and stands nearer this capacitor than the
    /// pin does, that capacitor's pad (the nearest the pin of those). Two capacitors on one pin are a
    /// chain, the farther going on from the nearer, not two tracks to the pin; one on the pin's other
    /// side is farther from this capacitor than the pin, and is no step on its way. Gaps are between
    /// the pads' copper.
    pub(crate) fn chain(&self, k: usize) -> Vec<usize> {
        let (b, mates) = &self.old.near[k];
        let l = self.pad_layers(*b)[0];
        let gap = |c: usize, ms: &[usize]| ms.iter().filter(|&&q| self.pad_layers(q).contains(&l)).map(|&q| self.sc.pads[c].shape.gap(&self.sc.pads[q].shape)).fold(f64::MAX, f64::min);
        let mine = gap(*b, mates);
        let mut best: Option<(f64, usize)> = None;
        for (&k2, (_, laid)) in &self.bypass_job {
            let (c, ms) = &self.old.near[k2];
            if k2 == k || laid.is_none() || !self.pad_layers(*c).contains(&l) || !ms.iter().any(|q| mates.contains(q)) {
                continue;
            }
            // (it was joined to the pin itself, is the nearer of the two, and is on this one's way)
            let g = gap(*c, ms);
            let to = self.sc.pads[*b].shape.gap(&self.sc.pads[*c].shape);
            if self.bypass_to.get(&k2).map_or(false, |t| t == ms) && g < mine && to < mine && best.map_or(true, |x| g < x.0) {
                best = Some((g, *c));
            }
        }
        best.map_or(mates.clone(), |x| vec![x.1])
    }

    /// A pair on opposite sides of the board, as it is joined: down through the board by a via at the
    /// pin (a stub away where the pad cannot hold it) and across to the capacitor's pad on its side.
    /// The gap between the two pads as seen from above, in mm, and that way's inductance in nH.
    pub(crate) fn across(&self, cap: usize, pin: usize) -> (f64, f64) {
        let net = self.sc.pads[cap].net;
        let (lc, lp) = (self.pad_layers(cap)[0], self.pad_layers(pin)[0]);
        let d = self.sc.pads[cap].shape.gap(&self.sc.pads[pin].shape);
        let (pad, drill) = self.sc.via_of(net as usize);
        let st = &self.stack;
        let barrel = via(drill, st.span(lc, lp), st.via_plating, st.temp, st.rise, None).l;
        let stub = if self.holds_via(pin) { 0.0 } else { self.pair_reach(net, pin, &[], lp, 0.0, pad).2 };
        (d, stub + barrel + self.pair_reach(net, cap, &[], lc, 0.0, d).2)
    }

    /// What a capacitor's ground pad adds to its pin's loop, in nH: nothing where the pad stands in a
    /// ground pour or plane on its own layer, else the board's via from it to the nearest layer that
    /// has ground under it. None where the part has no ground pad or no ground is under it. (Whether
    /// that ground reaches the chip's own ground pin unbroken is not looked at.)
    pub(crate) fn ground_side(&self, cap: usize) -> Option<f64> {
        let c = &self.sc.pads[cap];
        let g = (0..self.sc.pads.len()).find(|&q| q != cap && self.sc.pads[q].ref_ == c.ref_ && self.is_ground(self.sc.pads[q].net))?;
        let (gn, l) = (self.sc.pads[g].net, self.pad_layers(g)[0]);
        let at = (self.sc.pads[g].x, self.sc.pads[g].y);
        let under = |m: usize| self.sc.nets[gn as usize].plane == Some(m) || self.sc.copper.zones.iter().any(|z| z.net == gn && z.layer == m && z.outline.len() >= 3 && crate::io::num::inside(&z.outline, at));
        if under(l) {
            return Some(0.0);
        }
        let st = &self.stack;
        let (_, drill) = self.sc.via_of(gn as usize);
        (0..self.sc.layers.len()).filter(|&m| m != l && under(m)).map(|m| via(drill, st.span(l, m), st.via_plating, st.temp, st.rise, None).l).fold(None, |a: Option<f64>, x| Some(a.map_or(x, |a| a.min(x))))
    }

    /// Is this stated pair, which the board came without a track for, left unlooked-for? Not in a
    /// route of a board. Where the caller says where copper changed (`Cfg::pairs_at`: a read of a
    /// board, a move's route) every pair is, but one whose pads' bounds, taken together, reach into
    /// such a place: a pair's lane lies between its pads.
    pub(crate) fn pair_skips(&self, b: usize, mates: &[usize]) -> bool {
        let Some(at) = &self.cfg.pairs_at else { return false };
        let bx = mates.iter().map(|&p| self.sc.pads[p].shape.bbox()).fold(self.sc.pads[b].shape.bbox(), |a, c| (a.0.min(c.0), a.1.min(c.1), a.2.max(c.2), a.3.max(c.3)));
        !at.iter().any(|r| bx.2 >= r.0 && bx.0 <= r.2 && bx.3 >= r.1 && bx.1 <= r.3)
    }

    /// Does copper that stands join pad `b` to one of these pads already? The board's own copper, one
    /// island of it holding both; or each by a way of its own to the rest of the net: a pad's own job
    /// that stands (`warm`), or old copper on the pad that reaches a layer the net is poured on. A
    /// pair's track would be a second way between the two. None is laid: a net's copper is a tree.
    pub(crate) fn joined(&self, b: usize, mates: &[usize]) -> bool {
        let isle = |p: usize| self.old.of_pad.get(&p).copied();
        if isle(b).map_or(false, |k| mates.iter().any(|&m| isle(m) == Some(k))) {
            return true;
        }
        let poured: u32 = self.pours.get(&self.sc.pads[b].net).map_or(0, |base| base.layers.iter().fold(0, |m, &l| m | 1 << l));
        let stands = |p: usize| {
            self.drop_of.get(&p).map_or(false, |&q| self.jobs[q].done && !self.jobs[q].objs.is_empty()) || isle(p).map_or(false, |k| self.old.isles[k].copper && self.old.isles[k].layers & poured != 0)
        };
        stands(b) && mates.iter().any(|&m| stands(m))
    }

    /// A near track that runs through a pad of its net is the tracks that end in that pad: the pieces
    /// the track from pad `b` to pad `t` is laid as, each with the pad it leaves, the pad it comes to
    /// and its nodes, cut at its node in each such pad's copper that is nearest the pad's middle. An
    /// end of a piece stays where it is when the copper is drawn again (`redraw`), so the pad the track
    /// ran through stays on it; a pad the track only lay on would not. (Not a tapped pin whose run
    /// stands: nothing ends on it.)
    pub(crate) fn near_pieces(&self, net: u16, path: &[Node], b: usize, t: usize) -> Vec<(usize, usize, Vec<Node>)> {
        let m = path.len();
        let at: Vec<(f64, f64)> = path.iter().map(|n| (self.f.wx(n.2 as usize), self.f.wy(n.1 as usize))).collect();
        let (x0, y0, x1, y1) = at.iter().fold((f64::MAX, f64::MAX, f64::MIN, f64::MIN), |a, p| (a.0.min(p.0), a.1.min(p.1), a.2.max(p.0), a.3.max(p.1)));
        // (the node a pad is cut at, the pad: one pad to a node)
        let mut cuts: Vec<(usize, usize)> = Vec::new();
        for &q in self.sc.nets[net as usize].pads.iter().filter(|&&q| q != b && q != t && !self.old.tapped.contains(&q)) {
            let s = &self.sc.pads[q].shape;
            let bb = s.bbox();
            if m < 3 || bb.2 < x0 || bb.0 > x1 || bb.3 < y0 || bb.1 > y1 {
                continue;
            }
            let ls = self.pad_layers(q);
            let c = (self.sc.pads[q].x, self.sc.pads[q].y);
            let mid = (1..m - 1).filter(|&k| ls.contains(&(path[k].0 as usize)) && s.dist(at[k].0, at[k].1) <= 0.0).map(|k| ((at[k].0 - c.0).hypot(at[k].1 - c.1), k)).min_by(|a, c| a.0.total_cmp(&c.0));
            if let Some((_, k)) = mid {
                if !cuts.iter().any(|c| c.0 == k) {
                    cuts.push((k, q));
                }
            }
        }
        cuts.sort();
        let mut pieces = Vec::with_capacity(cuts.len() + 1);
        let (mut a, mut from) = (0, b);
        for (k, q) in cuts {
            pieces.push((from, q, path[a..=k].to_vec()));
            (a, from) = (k, q);
        }
        pieces.push((from, t, path[a..].to_vec()));
        pieces
    }

    /// How much of a line through `pts` lies between the copper of two pads, in mm: its length less
    /// what of it is on either pad. (Each piece between two points is looked at in eighths, and where
    /// one end of an eighth is on a pad and the other off it, the pad's edge is found between them.)
    pub(crate) fn off_pads(&self, pts: &[(f64, f64)], a: usize, b: usize) -> f64 {
        let on = |x: f64, y: f64| self.sc.pads[a].shape.dist(x, y) <= 0.0 || self.sc.pads[b].shape.dist(x, y) <= 0.0;
        let mut mm = 0.0;
        for w in pts.windows(2) {
            let (p, q) = (w[0], w[1]);
            let len = (q.0 - p.0).hypot(q.1 - p.1);
            let pt = |t: f64| (p.0 + (q.0 - p.0) * t, p.1 + (q.1 - p.1) * t);
            for k in 0..8 {
                let (mut t0, mut t1) = (k as f64 / 8.0, (k + 1) as f64 / 8.0);
                let (in0, in1) = (on(pt(t0).0, pt(t0).1), on(pt(t1).0, pt(t1).1));
                if in0 == in1 {
                    mm += if in0 { 0.0 } else { len / 8.0 };
                    continue;
                }
                let (lo, hi) = (t0, t1);
                for _ in 0..30 {
                    let m = (t0 + t1) / 2.0;
                    if on(pt(m).0, pt(m).1) == in0 {
                        t0 = m;
                    } else {
                        t1 = m;
                    }
                }
                mm += len * if in0 { hi - t1 } else { t0 - lo };
            }
        }
        mm
    }

    /// A pair's way laid as its job's track, from pad `b`: the pad it came to, the path as it is laid,
    /// and the track's length between the two pads' copper (`off_pads`). `None`, and nothing laid,
    /// where the path ends on no access point of a mate.
    ///
    /// The length is of the track as the job lays it here, its ends into the two pads with it. The
    /// rounds are not over then: the copper as it is written has its corners rounded, and an end into
    /// a fine pin may be drawn again on its true line (`redraw`), and differs from the measure by that
    /// shaping. The measure is the one figure: what is compared with the reach, and the pair's row.
    fn lay_pair(&mut self, j: usize, b: usize, mates: &[usize], l: usize, path: Vec<Node>) -> Option<(usize, Vec<Node>, f64)> {
        let net = self.jobs[j].net;
        // (the pad it came to: the mate whose access point the path ends on)
        let last = *path.last().unwrap();
        let &t = mates.iter().find(|&&q| self.pad_layers(q).contains(&l) && self.acc[q].iter().any(|a| (a.y, a.x) == (last.1, last.2)))?;
        let path = self.shape(net, path);
        // (laid as the tracks it is: where it runs through a pad of the net it ends in it, `near_pieces`)
        let pieces = self.near_pieces(net, &path, b, t);
        for (q, (_, _, nodes)) in pieces.iter().enumerate() {
            self.commit(j, nodes, (q == 0).then_some(b), (q + 1 == pieces.len()).then_some(t));
        }
        let run = self.jobs[j].tracks.iter().map(|tr| self.off_pads(&tr.pts, b, t)).sum();
        Some((t, path, run))
    }

    /// A pair's track just laid (`lay_pair`) comes up again. Nothing is built on a track just laid:
    /// what depends on the job stays as it was.
    fn take_up(&mut self, j: usize) {
        let deps = std::mem::take(&mut self.deps[j]);
        self.lift(j);
        self.deps[j] = deps;
        self.jobs[j].done = true;
    }

    /// A pair's track: found touching nothing, laid, no longer between the two pads than the length at
    /// which it is the longer way than through the board (`pair_reach`, `lay_pair`), and locked. A pair
    /// whose pads copper that stands joins already (`joined`) is laid none; where the caller says where
    /// copper changed (`Cfg::pairs_at`) it is looked at there all the same, and one with a way now that
    /// a route would keep is noted (`Router::room`): its way is laid, measured and taken up again.
    pub(crate) fn route_pair(&mut self, j: usize) {
        self.jobs[j].done = true;
        if self.jobs[j].locked {
            return;
        }
        let Some(k) = self.bypass_job.iter().find(|x| x.1 .0 == j).map(|x| *x.0) else { return };
        self.bypass_job.insert(k, (j, None));
        let b = self.old.near[k].0;
        let mates = self.chain(k);
        self.bypass_to.insert(k, mates.clone());
        let net = self.jobs[j].net;
        let l = self.pad_layers(b)[0];
        let d = mates.iter().filter(|&&q| self.pad_layers(q).contains(&l)).map(|&q| self.sc.pads[b].shape.gap(&self.sc.pads[q].shape)).fold(f64::MAX, f64::min);
        let (reach, other, _) = self.pair_reach(net, b, &mates, l, d, d);
        self.bypass_fig.insert(b, super::PairFig { gap: d, reach, other: other.clone(), mm: None, nh: None, to: Some(mates[0]).filter(|_| mates != self.old.near[k].1), pour: other.contains("into its pour") });
        let unread = self.pair_skips(b, &mates);
        let stands = self.joined(b, &mates) || self.joined(b, &self.old.near[k].1);
        let found = if d > reach || unread || (stands && self.cfg.pairs_at.is_none()) { None } else { self.pair_way(net, b, &mates, l, reach) };
        // (a way a pair that stands joined has now is noted where a route would keep it: laid as the
        // route lays it, it is no longer than the reach. Each look says it anew, of this pair: a pad
        // may stand in two)
        let own = (b, self.old.near[k].1[0]);
        self.room.retain(|x| *x != own);
        if let Some((path, _)) = found.clone().filter(|_| stands && self.near_fault(net, l, &found).is_none()) {
            if let Some((_, _, run)) = self.lay_pair(j, b, &mates, l, path) {
                self.take_up(j);
                if run <= reach {
                    self.room.push(own);
                }
            }
        }
        let why = match &found {
            _ if d > reach => Some(format!("the pads are {:.1} mm apart on {}, and past {:.1} mm a track is the longer way: {}", d, self.sc.layers[l], reach, other)),
            _ if stands => Some(JOINED.to_string()),
            None if unread => Some("the board came without it, and no way is looked for for it where no copper changed".to_string()),
            None => Some(format!("no way on {} of {:.1} mm or less, past which a track is the longer way: {}", self.sc.layers[l], reach, other)),
            Some(_) => self.near_fault(net, l, &found),
        };
        if let Some(why) = why {
            self.bypass_ok.retain(|&c| c != b);
            self.bypass_why.insert(b, why);
            return;
        }
        let (path, _) = found.unwrap();
        let Some((t, path, run)) = self.lay_pair(j, b, &mates, l, path) else { return };
        // The search keeps every node within the reach of the two pads, and a way among such nodes can
        // still be the longer. The track is measured as the job lays it (`lay_pair`), between the two
        // pads' copper as the reach is: one past the reach comes up again, and the pair has no track of
        // its own.
        if run > reach {
            self.take_up(j);
            self.bypass_ok.retain(|&c| c != b);
            self.bypass_why.insert(b, format!("its way on {} is {:.1} mm between the two pads, and past {:.1} mm a track is the longer way: {}", self.sc.layers[l], run, reach, other));
            return;
        }
        self.lock_job(j);
        self.bypass_job.insert(k, (j, Some((t, path))));
        let nh = self.pair_reach(net, b, &mates, l, d, run).2;
        if let Some(f) = self.bypass_fig.get_mut(&b) {
            (f.mm, f.nh) = (Some(run), Some(nh));
        }
        self.bypass_why.remove(&b);
        if !self.bypass_ok.contains(&b) {
            self.bypass_ok.push(b);
        }
    }

    /// A pair's track that a net has been laid through gives way: it is lifted, with what was built on
    /// it, and laid again where there is another way inside its reach that touches nothing; where
    /// there is none the pair is two pads of its net like any. A net goes through copper only where
    /// its way round is much the longer or there is none (`Cfg::rip_mm`, as for any copper), so it is
    /// the track that moves.
    pub(crate) fn yield_pairs(&mut self) {
        // (the jobs that give their track up, and why)
        let mut todo: Vec<(usize, String)> = Vec::new();
        for j in 0..self.jobs.len() {
            if self.jobs[j].kind.name != PAIR.name || !self.jobs[j].locked || !self.clashing(j) {
                continue;
            }
            let Some(k) = self.bypass_job.iter().find(|x| x.1 .0 == j).map(|x| *x.0) else { continue };
            let mut who: Vec<String> = Vec::new();
            for p in self.pairs.iter().filter(|p| p.0 == j || p.1 == j) {
                let name = self.sc.nets[self.jobs[if p.0 == j { p.1 } else { p.0 }].net as usize].name.clone();
                if !who.contains(&name) {
                    who.push(name);
                }
            }
            let b = self.old.near[k].0;
            todo.push((j, format!("its track on {} was in the way of {}, whose way round it was much the longer or none", self.sc.layers[self.pad_layers(b)[0]], who.join(", "))));
        }
        let mut at = 0;
        while at < todo.len() {
            let (j, why) = todo[at].clone();
            at += 1;
            let Some(k) = self.bypass_job.iter().find(|x| x.1 .0 == j).map(|x| *x.0) else { continue };
            let b = self.old.near[k].0;
            self.jobs[j].locked = false;
            let objs = self.jobs[j].objs.clone();
            self.f.set_locked(&objs, false);
            // (its net's job is laid again, also where the track was all the copper the net had)
            let nets: Vec<usize> = self.deps[j].clone();
            let lifted = self.lift(j);
            for v in nets {
                if !lifted.contains(&v) && !self.jobs[v].locked {
                    self.jobs[v].done = false;
                }
            }
            // (it looks again, touching nothing, for another way inside its reach: the net that went
            // through stands where it was)
            self.jobs[j].done = false;
            self.bypass_job.insert(k, (j, None));
            self.bypass_ok.retain(|&c| c != b);
            self.bypass_why.insert(b, why);
            // A capacitor that goes on from this one's pad (`chain`) went on by the track that is gone:
            // its own comes up with it and it looks again in its turn, after this one, for this
            // capacitor's pad where this one finds another way and for the pin where it finds none.
            let from = format!("{}.{}", self.sc.pads[b].ref_, self.sc.pads[b].num);
            for (k2, (j2, laid)) in &self.bypass_job {
                if *k2 != k && laid.is_some() && self.jobs[*j2].locked && self.bypass_to.get(k2).map_or(false, |t| t.as_slice() == [b]) && !todo.iter().any(|t| t.0 == *j2) {
                    todo.push((*j2, format!("the capacitor it went on from, {}, gave its track up", from)));
                }
            }
        }
    }

    /// The way from pad `b` to any access point of its mates on layer `l`, no longer than `reach` mm
    /// between the two pads' copper.
    fn pair_way(&mut self, net: u16, b: usize, mates: &[usize], l: usize, reach: f64) -> Option<(Vec<Node>, bool)> {
        let mut sources = Vec::new();
        self.pad_sources(b, &mut sources);
        let (mut x0, mut y0, mut x1, mut y1) = (i32::MAX, i32::MAX, i32::MIN, i32::MIN);
        for &q in mates {
            if !self.pad_layers(q).contains(&l) {
                continue;
            }
            for a in &self.acc[q] {
                self.search.mark_target(&self.f, l, a.y as usize, a.x as usize);
                (x0, y0, x1, y1) = (x0.min(a.x as i32), y0.min(a.y as i32), x1.max(a.x as i32), y1.max(a.y as i32));
            }
        }
        if sources.is_empty() || x0 > x1 {
            self.search.clear_targets();
            return None;
        }
        let ask = Ask {
            net,
            sources,
            tbox: (x0, y0, x1, y1),
            tlayers: 1 << l,
            plane_goal: None,
            own_vias: Vec::new(),
            own_pads: Vec::new(),
            via_mm: 1000.0,
            rip_mm: self.cfg.rip_mm,
            hard: u64::MAX,
            cap: u64::MAX,
            priced: false,
            shut: false,
            down: false, full: false,
            what: if self.cfg.verbose { format!("bypass {} {}.{}", self.sc.nets[net as usize].name, self.sc.pads[b].ref_, self.sc.pads[b].num) } else { String::new() },
        };
        // (the ellipse a track of that length lies in: from the capacitor's pad to the pin's, each a
        // box of nodes its copper covers, so the length is between the two pads' copper)
        let boxed = |r: &Router, p: usize| {
            let (a, c, e, g) = r.sc.pads[p].shape.bbox();
            let node = |v: f64, o: f64| ((v - o) / r.f.pitch).round() as i32;
            (node(a, r.f.wx(0)), node(c, r.f.wy(0)), node(e, r.f.wx(0)), node(g, r.f.wy(0)))
        };
        let mut tb = (i32::MAX, i32::MAX, i32::MIN, i32::MIN);
        for &q in mates.iter().filter(|&&q| self.pad_layers(q).contains(&l)) {
            let x = boxed(self, q);
            tb = (tb.0.min(x.0), tb.1.min(x.1), tb.2.max(x.2), tb.3.max(x.3));
        }
        let ask = Ask { tbox: tb, ..ask };
        self.reach = Some((boxed(self, b), ((reach / self.f.pitch + 2.0) * self.costs.h_orth as f64) as u64));
        let found = self.solve(&ask);
        self.reach = None;
        self.search.clear_targets();
        found
    }
}
