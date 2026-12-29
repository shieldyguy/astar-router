//! A net keeps its width: one width, the one its class asks, along its whole run. It is drawn narrower
//! only in a stub, and a place where it cannot pass at its width is a pinch, said and not squeezed through.
//!
//! The rule that tells a stub from a narrowing in the middle of a run:
//!
//! - **Where.** In the tight pocket at a pad of the net: the nodes where the full width does not fit
//!   beside what stays (pads, the ways out of pins, the edge, keep-outs, copper the board came with),
//!   reached from the pad's own copper through such nodes without a break of more than 0.3 mm
//!   (`BRIDGE_MM`), and no further than the stub's reach (`Cfg::stub_mm`) from that pad's copper. That
//!   is the way out of a fine-pitch pin past its neighbours, and the way out between the pins of a dense
//!   part. A gap between two other parts is not in it, however near the pad: full width fits between
//!   the pad and the gap, and that breaks it. A pad no narrower than its net, and a through-hole pad,
//!   has a pocket only where the full width cannot leave it from where its track starts
//!   (`leaves_whole`): a pad the net leaves at its width, further than a stub reaches, is left at its
//!   width. A net that then finds no way has the pocket all the same (`give_back`).
//! - **How.** A stub is one narrow piece that stands on the net's copper at a pad at one of its ends
//!   (on the pad, on its way out, on copper the board came with there, or on a stub that already
//!   stands there): it begins there or it ends there, and it is narrow from there to where its pocket
//!   ends. It never ends on the side of a full-width track or on a via. A run that narrows and widens again between two
//!   full-width stretches is never laid.
//! - **Against what.** Only against what stays. Beside another net's routed copper a net is never
//!   narrowed: the two settle it like any other clash, at full width.
//!
//! Everywhere else a step is taken at the net's own width or not at all. The search holds every step to
//! this (`search::Query::held`), the path passes keep it (`step_way`, `stubs_ok`), `commit` draws a
//! narrow piece only where `step_fixed` says stub, and a net left open because of it gets a pinch
//! (`pinch_of`): the place, the layer, the width that fits there and the room that is missing.

use super::Router;
use crate::field::{Dist, TICK};
use crate::search::{DX, DY};
use std::cmp::Reverse;
use std::collections::BinaryHeap;

/// Where a net cannot pass at its width: the tightest place on the roomiest way from an open pad to the
/// rest of its net, by what stays on the board.
#[derive(Clone, Debug, PartialEq)]
pub struct Pinch {
    pub net: u16,
    /// the pad left open behind it
    pub pad: usize,
    /// where, mm, and on which layer
    pub at: (f64, f64),
    pub layer: usize,
    /// the width the net asks and the widest track that fits there, mm
    pub asks: f64,
    pub fits: f64,
    /// what stands on either side, as a person would call it, nearest first
    pub between: Vec<String>,
}

/// What a net's steps are measured by: the thresholds and half-widths of its narrowest track and of its
/// own width (`Router::t_low`), and whether it is wide at all.
#[derive(Clone, Copy)]
pub(crate) struct Held {
    pub wide: bool,
    pub t_low: Dist,
    pub t_min: Dist,
    pub half: f64,
    pub t_low_nom: Dist,
    pub t_nom: Dist,
    pub half_nom: f64,
}

impl Pinch {
    /// How much room is missing, mm.
    pub fn missing(&self) -> f64 {
        ((self.asks - self.fits) * 1000.0).round() / 1000.0
    }
}

/// The longest break in a stub's pocket: a stretch where the full width would fit, between two where it
/// does not, that the pocket goes on over, mm.
const BRIDGE_MM: f64 = 0.3;

impl Router {
    /// Is the net one that may be drawn narrower than it asks at all: wider than the narrowest track of
    /// the board, and a net with pads (a pair's centre line is held to its width by its own clearance).
    pub(crate) fn wide(&self, net: u16) -> bool {
        !self.sc.nets[net as usize].pads.is_empty() && self.t_nom(net) > self.t_min(net)
    }

    /// Below this a node is surely too near fixed copper for the net's full width (`t_low` for the
    /// narrowest): from here up to `t_nom` the step is measured.
    pub(crate) fn t_low_nom(&self, net: u16) -> Dist {
        (((self.sc.nets[net as usize].width / 2.0 + self.net_clr(net) - crate::geom::SLACK) / TICK).floor().max(0.0) as Dist).min(self.t_nom(net))
    }

    pub(crate) fn held(&self, net: u16) -> Held {
        Held { wide: self.wide(net), t_low: self.t_low(net), t_min: self.t_min(net), half: self.w_min(net) / 2.0, t_low_nom: self.t_low_nom(net), t_nom: self.t_nom(net), half_nom: self.sc.nets[net as usize].width / 2.0 }
    }

    /// The stub pockets of every wide net (the module's "Where"), as sorted node indices. After the plan
    /// passes: the ways out of pins are part of what stays.
    pub(crate) fn find_stubs(&mut self) {
        let f = &self.f;
        let mut zones: Vec<Vec<u32>> = vec![Vec::new(); self.sc.nets.len()];
        // (the pockets kept back, each pad's apart, and their nodes net by net)
        let mut back: Vec<Vec<Vec<u32>>> = vec![Vec::new(); self.sc.nets.len()];
        let mut back_any: Vec<Vec<u32>> = vec![Vec::new(); self.sc.nets.len()];
        let mut seen = vec![0u64; f.cells.len() / 64 + 1];
        // (a narrow piece is drawn three nodes past the last tight one and ends on the node after, four
        // steps: the pocket ends that much short of the reach. Four steps across the grid are longer
        // than four along it, and there `commit` ends the piece a node or two sooner, within the reach)
        let reach = self.cfg.stub_mm - 4.0 * f.pitch;
        let grow = self.cfg.fence_mm + 2.0 * f.pitch;
        // a break in a pocket: the grid reads a node or two roomy between two tight stretches of one way
        // out (a pin's way out ends, the next part's pads begin), and the pocket goes on over it
        let bridge = ((BRIDGE_MM / f.pitch).round() as u8).max(2);
        for ni in 1..self.sc.nets.len() {
            let net = ni as u16;
            if !self.wide(net) || self.sc.nets[ni].pads.len() < 2 || reach <= 0.0 {
                continue;
            }
            let (t_low, t_nom) = (self.t_low(net), self.t_nom(net));
            let h = self.held(net);
            let asks = self.sc.nets[ni].width;
            let zone = &mut zones[ni];
            let own = |i: usize| f.cells[i].sn1 == net && f.cells[i].sd1 == 0;
            for &p in &self.sc.nets[ni].pads {
                let pad = &self.sc.pads[p];
                // (a pad narrower than its net is necked at the pad whatever stands beside it, and is
                // not asked whether the full width leaves it)
                let asked = pad.tht || self.pad_width(p) >= asks - 1e-9;
                let (x0, y0, x1, y1) = pad.shape.bbox();
                let ((gx0, gy0), (gx1, gy1)) = (f.node_near(x0 - grow, y0 - grow), f.node_near(x1 + grow, y1 + grow));
                for l in self.pad_layers(p) {
                    let whole = asked && self.leaves_whole(&h, net, p, l, reach, &mut seen);
                    // from the net's own copper at the pad (the pad, its way out) ...
                    let mut todo: std::collections::VecDeque<(usize, u8)> = std::collections::VecDeque::new();
                    let first = zone.len();
                    for y in gy0.max(1)..=gy1.min(f.h - 2) {
                        for x in gx0.max(1)..=gx1.min(f.w - 2) {
                            let i = f.idx(l, y, x);
                            if own(i) && seen[i >> 6] & (1 << (i & 63)) == 0 && pad.shape.dist(f.wx(x), f.wy(y)) <= reach {
                                seen[i >> 6] |= 1 << (i & 63);
                                todo.push_back((i, 0));
                                zone.push(i as u32);
                            }
                        }
                    }
                    // ... through the nodes too tight for the full width, over breaks of a few nodes
                    // (`roomy`: how many roomy nodes lie behind this one), as far as the stub reaches.
                    // Nearest first, so a node is come to by the way with the fewest roomy nodes behind it.
                    while let Some((i, roomy)) = todo.pop_front() {
                        let k = i % (f.w * f.h);
                        let (x, y) = (k % f.w, k / f.w);
                        for nd in 0..8 {
                            let (nx, ny) = ((x as i32 + DX[nd]) as usize, (y as i32 + DY[nd]) as usize);
                            if nx < 1 || ny < 1 || nx + 1 >= f.w || ny + 1 >= f.h {
                                continue;
                            }
                            let n = f.idx(l, ny, nx);
                            if seen[n >> 6] & (1 << (n & 63)) != 0 {
                                continue;
                            }
                            let sd = self.sroom(n, net);
                            if !(own(n) || sd >= t_low) || pad.shape.dist(f.wx(nx), f.wy(ny)) > reach {
                                continue;
                            }
                            let tight = own(n) || sd < t_nom;
                            if !tight && roomy >= bridge {
                                continue;
                            }
                            seen[n >> 6] |= 1 << (n & 63);
                            zone.push(n as u32);
                            // (a tight node first: what lies past it is come to with no break behind)
                            if tight {
                                todo.push_front((n, 0));
                            } else {
                                todo.push_back((n, roomy + 1));
                            }
                        }
                    }
                    // (the marks come off pad by pad: a node within reach of two pads is in both pockets)
                    for &i in &zone[first..] {
                        seen[i as usize >> 6] &= !(1 << (i & 63));
                    }
                    if whole {
                        let mut z = zone.split_off(first);
                        z.sort_unstable();
                        back_any[ni].extend_from_slice(&z);
                        back[ni].push(z);
                    }
                }
            }
            zone.sort_unstable();
            zone.dedup();
            back_any[ni].sort_unstable();
            back_any[ni].dedup();
        }
        self.stubs = zones;
        self.stubs_back = back;
        self.stubs_back_any = back_any;
    }

    /// The net's pockets that were kept back come into force: those at the pads these sources stand
    /// on, or with `None` all of them. True when one did. A search that insists and finds no way
    /// asks for them (`solve`): `leaves_whole` reads the board more freely than a search goes (a long
    /// pad is left three ways, a net keeps to its layers, a way is one heading into each node), and a
    /// pad it called open that no search leaves at the net's width is one the full width does not
    /// leave. The net then has the stub there that it would have had.
    pub(crate) fn give_back(&mut self, net: u16, at: Option<&[(u8, u16, u16, u32)]>) -> bool {
        let f = &self.f;
        let Some(back) = self.stubs_back.get_mut(net as usize) else { return false };
        let mut given: Vec<u32> = Vec::new();
        back.retain(|z| {
            let here = at.map_or(true, |s| s.iter().any(|&(l, y, x, _)| (l as usize) < f.nl && z.binary_search(&(f.idx(l as usize, y as usize, x as usize) as u32)).is_ok()));
            if here {
                given.extend_from_slice(z);
            }
            !here
        });
        if given.is_empty() {
            return false;
        }
        let zone = &mut self.stubs[net as usize];
        zone.extend(given);
        zone.sort_unstable();
        zone.dedup();
        true
    }

    /// Does the net's full width leave this pad on layer l: from where a track of the pad starts at
    /// that width (`Router::acc`: the pad's nodes round its centre, the outer end of a long pad's
    /// middle, the end of a way out that leads away from the part and stands at the net's width), by
    /// steps the full width may take beside what stays (`step_fixed`), to further from the pad than a
    /// stub reaches? Such a pad has no pocket and the net leaves it at its width: with one, the tight
    /// board beside the pad (behind a connector's peg, between the pad and its neighbours) is a short
    /// way round at the narrowest track, taken though the pad stands open in front. A pad the full
    /// width cannot leave (shut in by its neighbours, a part in front of it) keeps its pocket. So does
    /// a pin whose way out stands narrower than its net: its track starts at that way's end, the
    /// search runs nothing through the pin's copper (`Costs::fenced`), and the walk does not either,
    /// though the full width would fit off the pin's side.
    fn leaves_whole(&self, h: &Held, net: u16, p: usize, l: usize, reach: f64, seen: &mut [u64]) -> bool {
        let f = &self.f;
        let pad = &self.sc.pads[p];
        // (the last node come to is gone on from first: a pad that stands open is left in a line of
        // steps, and one that is shut in is walked whole either way)
        let mut todo: Vec<usize> = Vec::new();
        let mut marks: Vec<usize> = Vec::new();
        for a in self.acc[p].iter().filter(|a| if a.via.is_some() || a.mid.is_some() { a.wide && self.faces_out(p, a) } else { true }) {
            let i = f.idx(l, a.y as usize, a.x as usize);
            if seen[i >> 6] & (1 << (i & 63)) == 0 {
                seen[i >> 6] |= 1 << (i & 63);
                todo.push(i);
                marks.push(i);
            }
        }
        let mut out = false;
        'walk: while let Some(i) = todo.pop() {
            let k = i % (f.w * f.h);
            let (x, y) = (k % f.w, k / f.w);
            for nd in 0..8 {
                let (nx, ny) = ((x as i32 + DX[nd]) as usize, (y as i32 + DY[nd]) as usize);
                if nx < 1 || ny < 1 || nx + 1 >= f.w || ny + 1 >= f.h {
                    continue;
                }
                let n = f.idx(l, ny, nx);
                if seen[n >> 6] & (1 << (n & 63)) != 0 || self.costs.in_fenced(n) || self.step_fixed(h, net, l, (x, y), (nx, ny)) != Some(false) {
                    continue;
                }
                if pad.shape.dist(f.wx(nx), f.wy(ny)) > reach {
                    out = true;
                    break 'walk;
                }
                seen[n >> 6] |= 1 << (n & 63);
                todo.push(n);
                marks.push(n);
            }
        }
        for &i in &marks {
            seen[i >> 6] &= !(1 << (i & 63));
        }
        out
    }

    /// Could a track of the net stand on this node as far as what stays goes, by the grid's freer reading
    /// (what a flood asks, that must reach wherever a search can: `walled_in`, `wall_of`)? At the net's
    /// full width, or at its narrowest in a stub pocket.
    #[inline]
    pub(crate) fn may_stand(&self, net: u16, wide: bool, t_low: Dist, t_low_nom: Dist, n: usize) -> bool {
        let sd = self.sroom(n, net);
        // (a pocket kept back is the net's as soon as a search asks for it: `give_back`)
        sd >= t_low && (!wide || sd >= t_low_nom || self.in_stub(net, n) || self.stubs_back_any.get(net as usize).map_or(false, |z| z.binary_search(&(n as u32)).is_ok()))
    }

    /// Is the node in one of the net's stub pockets?
    #[inline]
    pub(crate) fn in_stub(&self, net: u16, i: usize) -> bool {
        self.stubs.get(net as usize).map_or(false, |z| z.binary_search(&(i as u32)).is_ok())
    }

    /// How a track of the net may take the step from node a to its neighbour b (x, y) on layer l, as far
    /// as what stays goes: Some(false) at its own width, Some(true) only narrow, as a stub's (the full
    /// width does not fit and b is in a stub pocket of the net), None not at all.
    /// By the grid where the grid is sure, else measured. The search takes its steps by the same rule.
    pub(crate) fn step_fixed(&self, h: &Held, net: u16, l: usize, a: (usize, usize), b: (usize, usize)) -> Option<bool> {
        let (ia, ib) = (self.f.idx(l, a.1, a.0), self.f.idx(l, b.1, b.0));
        let (sa, sb) = (self.sroom(ia, net), self.sroom(ib, net));
        if sb < h.t_low {
            return None;
        }
        let (pa, pb) = ((self.f.wx(a.0), self.f.wy(a.1)), (self.f.wx(b.0), self.f.wy(b.1)));
        if (sa < h.t_min || sb < h.t_min) && !self.tight().fixed(pa, pb, h.half, net, l) {
            return None;
        }
        if h.wide && (sa < h.t_nom || sb < h.t_nom) && (sb < h.t_low_nom || !self.tight().fixed(pa, pb, h.half_nom, net, l)) {
            return if self.in_stub(net, ib) { Some(true) } else { None };
        }
        Some(false)
    }

    /// The same with the other nets' routed copper counted: a step is clear of it at the width it is
    /// taken at, and never narrowed for it.
    pub(crate) fn step_way(&self, h: &Held, net: u16, l: usize, a: (usize, usize), b: (usize, usize)) -> Option<bool> {
        let narrow = self.step_fixed(h, net, l, a, b)?;
        let (t_low, t, half) = if narrow || !h.wide { (h.t_low, h.t_min, h.half) } else { (h.t_low_nom, h.t_nom, h.half_nom) };
        let (da, db) = (self.droom(self.f.idx(l, a.1, a.0), net), self.droom(self.f.idx(l, b.1, b.0), net));
        if db < t_low {
            return None;
        }
        let (pa, pb) = ((self.f.wx(a.0), self.f.wy(a.1)), (self.f.wx(b.0), self.f.wy(b.1)));
        ((da >= t && db >= t) || self.tight().routed(&self.f, pa, pb, half, net, l)).then_some(narrow)
    }

    /// A path of the net walked by the rule (the module's "How"): per node, is the track drawn narrow
    /// there, and does the path keep the rule? A stub is narrow from its first tight step to its last,
    /// and on to where its pocket ends: the steps between that would fit the full width are part of it.
    fn walk(&self, net: u16, path: &[(u8, u16, u16)]) -> (Vec<bool>, bool) {
        let mut out = vec![false; path.len()];
        let h = self.held(net);
        if !h.wide {
            return (out, true);
        }
        let at = |n: (u8, u16, u16)| self.f.idx(n.0 as usize, n.1 as usize, n.2 as usize);
        let own = |n: (u8, u16, u16)| {
            let c = &self.f.cells[at(n)];
            c.sn1 == net && c.sd1 == 0
        };
        // on a stub the net already has
        let own_stub = |n: (u8, u16, u16)| self.tight().own_narrow(&self.f, (self.f.wx(n.2 as usize), self.f.wy(n.1 as usize)), h.half_nom, self.f.pitch * 0.75, net, n.0 as usize);
        // FULL: at full width. NEAR: at full width and still in the pocket of the copper it left (from
        // node `since`): a tight step from here makes the piece back to that copper part of the stub.
        // OUT: in a stub that began on the net's copper. IN: in one that began in the open (it ends on
        // the net's copper, and does not widen before).
        const FULL: u8 = 0;
        const NEAR: u8 = 1;
        const OUT: u8 = 2;
        const IN: u8 = 3;
        let (mut state, mut since, mut ok) = (FULL, 0usize, true);
        for k in 1..path.len() {
            let (a, b) = (path[k - 1], path[k]);
            let base = own(a);
            if a.0 != b.0 || self.costs.step[a.0 as usize][0] == 0 {
                ok &= state != IN || base;
                state = FULL;
                continue;
            }
            let step = self.step_fixed(&h, net, a.0 as usize, (a.2 as usize, a.1 as usize), (b.2 as usize, b.1 as usize));
            ok &= step.is_some();
            if step == Some(false) {
                let pocket = self.in_stub(net, at(b));
                if (state == OUT || state == IN) && !base && pocket {
                    // (the stub goes on at its width as far as its pocket does)
                } else {
                    ok &= state != IN || base;
                    if base && pocket {
                        since = k - 1;
                    }
                    state = if (base || state == NEAR) && pocket { NEAR } else { FULL };
                }
            } else if base || state == OUT || (state == FULL && own_stub(a)) {
                state = OUT;
            } else if state == NEAR {
                for q in since..k {
                    out[q] = true;
                }
                state = OUT;
            } else {
                state = IN;
            }
            if state == OUT || state == IN {
                out[k - 1] = true;
                out[k] = true;
            }
        }
        // (a stub that began in the open ends on a pad or on a stub of the net)
        if let (IN, Some(&last)) = (state, path.last()) {
            ok &= own(last) || own_stub(last);
        }
        (out, ok)
    }

    /// Per node of a path: is the track drawn narrow there (it is in a stub)?
    pub(crate) fn narrow_nodes(&self, net: u16, path: &[(u8, u16, u16)]) -> Vec<bool> {
        self.walk(net, path).0
    }

    /// Does a path of the net keep the rule: every narrow stretch of it stands on the net's own copper
    /// at one of its ends, and no step is too tight for the width it is taken at?
    pub(crate) fn stubs_ok(&self, net: u16, path: &[(u8, u16, u16)]) -> bool {
        self.walk(net, path).1
    }

    /// The pinch that keeps a pad from the rest of its net, when there is one: the roomiest way from the
    /// pad to any other copper of its net over what stays (through every via site, a stub where the rule
    /// allows one), and the tightest place on it. None when the net's own width passes all the way (what
    /// is in the way is the other nets), or when nothing passes at all (the pad is shut in: `wall_of`).
    pub(crate) fn pinch_of(&self, p: usize) -> Option<Pinch> {
        let f = &self.f;
        let (w, h_nodes, nl, per) = (f.w, f.h, f.nl, f.w * f.h);
        let pad = &self.sc.pads[p];
        let net = pad.net;
        if self.sc.nets[net as usize].plane.is_some() || self.acc[p].is_empty() {
            return None;
        }
        let asks = self.sc.nets[net as usize].width;
        let clr = self.net_clr(net);
        let t_nom = self.t_nom(net);
        // the least a node must be from other copper for any track at all, and what a node is worth:
        // its distance, no more than the full width needs; a stub's node is worth the full width
        let t0 = ((clr / TICK).ceil() as Dist).max(1);
        // where a via of the net may stand: a site of its own via or of the small one, that no cost term
        // keeps for another net (the mouth of another pin's way out)
        let small_too = self.small_via(net);
        let bit = |m: &[u64], k: usize| m.get(k >> 6).map_or(false, |v| v & (1 << (k & 63)) != 0);
        let site = |k: usize| (bit(&self.kind(net).ok, k) || (small_too && bit(&self.via_ok_s, k))) && (self.costs.via_net[k] == 0 || self.costs.via_net[k] == net || self.costs.via_price(k, net).is_some());
        let keep = self.keeps.get(&net);
        let off = |n: usize| keep.map_or(false, |k| k.off(n / per, f.wx((n % per) % w), f.wy((n % per) / w)));
        // the rest of the net: its other pads' nodes, and the nodes its copper was laid from
        let mut target = vec![0u64; per * nl / 64 + 1];
        let mut any = false;
        for &q in self.sc.nets[net as usize].pads.iter().filter(|&&q| q != p) {
            for a in &self.acc[q] {
                for l in self.pad_layers(q) {
                    let i = f.idx(l, a.y as usize, a.x as usize);
                    target[i >> 6] |= 1 << (i & 63);
                    any = true;
                }
            }
        }
        for j in self.jobs.iter().filter(|j| j.net == net) {
            for &(l, y, x) in j.paths.iter().flat_map(|path| path.0.iter()) {
                let i = f.idx(l as usize, y as usize, x as usize);
                target[i >> 6] |= 1 << (i & 63);
                any = true;
            }
        }
        if !any {
            return None;
        }
        // what a step is worth: the full width's threshold where the net may take it by its rule (at full
        // width, or as a stub's), else the room at the node it goes to, which is less
        let h = self.held(net);
        let xy = |n: usize| ((n % per) % w, (n % per) / w);
        let worth = |i: usize, n: usize| -> Dist {
            let (si, sn) = (self.sroom(i, net), self.sroom(n, net));
            if (si >= t_nom && sn >= t_nom) || self.step_fixed(&h, net, n / per, xy(i), xy(n)).is_some() {
                t_nom
            } else {
                sn.min(t_nom - 1)
            }
        };
        let mut best = vec![0 as Dist; per * nl];
        let mut from = vec![u32::MAX; per * nl];
        let mut heap: BinaryHeap<(Dist, Reverse<usize>)> = BinaryHeap::new();
        for a in &self.acc[p] {
            for l in self.pad_layers(p) {
                let i = f.idx(l, a.y as usize, a.x as usize);
                if best[i] == 0 {
                    best[i] = t_nom;
                    heap.push((t_nom, Reverse(i)));
                }
            }
        }
        let mut end = None;
        let mut count = 0usize;
        while let Some((b, Reverse(i))) = heap.pop() {
            if b < best[i] {
                continue;
            }
            if target[i >> 6] & (1 << (i & 63)) != 0 {
                end = Some(i);
                break;
            }
            count += 1;
            if count > 4_000_000 {
                return None;
            }
            let (l, k) = (i / per, i % per);
            let (x, y) = (k % w, k / w);
            if x < 1 || y < 1 || x + 1 >= w || y + 1 >= h_nodes {
                continue;
            }
            if self.costs.step[l][0] != 0 {
                for nd in 0..8 {
                    let n = l * per + ((y as i32 + DY[nd]) as usize) * w + (x as i32 + DX[nd]) as usize;
                    if best[n] >= b {
                        continue;
                    }
                    let v = worth(i, n).min(b);
                    if v >= t0 && v > best[n] && !off(n) {
                        best[n] = v;
                        from[n] = i as u32;
                        heap.push((v, Reverse(n)));
                    }
                }
            }
            if site(k) {
                for l2 in (0..nl).filter(|&l2| l2 != l && self.costs.step[l2][0] != 0) {
                    let n = l2 * per + k;
                    if b > best[n] && !off(n) {
                        best[n] = b;
                        from[n] = i as u32;
                        heap.push((b, Reverse(n)));
                    }
                }
            }
        }
        let end = end?;
        if best[end] >= t_nom {
            return None;
        }
        // the way back to the pad, and the tightest step on it nearest the pad
        let mut way = vec![end];
        while from[*way.last().unwrap()] != u32::MAX {
            way.push(from[*way.last().unwrap()] as usize);
        }
        way.reverse();
        // (the middle of the tight stretch: the steps on from the first that are as tight, or nearly)
        let tight = |k: usize| k < way.len() && way[k] / per == way[k - 1] / per && worth(way[k - 1], way[k]) < t_nom;
        let first = (1..way.len()).find(|&k| tight(k) && worth(way[k - 1], way[k]) <= best[end])?;
        let last = (first..way.len()).take_while(|&k| tight(k)).last().unwrap_or(first);
        let at_k = (first + last) / 2;
        let (n, l) = (way[at_k], way[at_k] / per);
        let pt = |n: usize| (f.wx((n % per) % w), f.wy((n % per) / w));
        let pieces: Vec<((f64, f64), (f64, f64))> = [at_k - 1, at_k + 1].iter().filter_map(|&k| way.get(k)).filter(|&&m| m / per == l).map(|&m| (pt(m), pt(n))).collect();
        let clear = |width: f64| pieces.iter().all(|s| self.statics.track_clear(s.0, s.1, width / 2.0, clr, 1 << l, net));
        if clear(asks) {
            return None;
        }
        let (mut lo, mut hi) = (0.0, asks);
        for _ in 0..12 {
            let mid = (lo + hi) / 2.0;
            if clear(mid) {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        let fits = (lo * 100.0 + 1e-9).floor() / 100.0;
        Some(Pinch { net, pad: p, at: pt(n), layer: l, asks, fits, between: self.fixed_near(pt(n), l, net, 2) })
    }

    /// A pinch as one line: what the run says of it and what the plan's note carries.
    pub(crate) fn pinch_said(&self, q: &Pinch) -> String {
        let pad = &self.sc.pads[q.pad];
        let between = match q.between.len() {
            0 => String::new(),
            1 => format!(", beside {}", q.between[0]),
            _ => format!(", between {} and {}", q.between[0], q.between[1]),
        };
        format!(
            "its {} mm track does not pass at ({:.2}, {:.2}) on {}{}, on the way to {}.{}: {} mm fits there, {} mm of room is missing",
            crate::json::num(q.asks),
            q.at.0,
            q.at.1,
            self.sc.layers[q.layer],
            between,
            pad.ref_,
            pad.num,
            crate::json::num(q.fits),
            crate::json::num(q.missing())
        )
    }
}
