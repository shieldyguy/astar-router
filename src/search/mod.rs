//! The search: weighted A* over (layer, node) on the clearance field.
//!
//! Moves are the eight compass steps and a via in place. A node keeps its best score and the heading it
//! was reached by, and a bend is charged against that heading. Scores live in 16 x 16 tiles handed out
//! on first touch, so a search pays for the ground it covers and no more. The queue is a bucket queue.
//!
//! A search runs in two phases over the same scores. First it may not touch other nets' routed copper;
//! every step that would have is set aside with its price. If that phase runs dry or runs long, the
//! steps set aside join the queue and the search carries on, now allowed through such copper at a
//! price (the router then has two nets in one place, and settles that by routing them again at a
//! rising price). So the ground covered in the first phase is never covered twice.
//!
//! A search that is priced (`Query::priced`) also goes on when the first phase has found an end, where
//! a step set aside can still lead to a cheaper one with its price in: the way clear of other copper
//! is then the way to beat, and it is the way unless one through other copper costs less.

mod cost;
mod queue;

pub use cost::{Costs, Front, Price, Term, TermId, SEVERAL, SEVERAL_NETS};

use crate::field::{ddist, sdist, Cell, Dist, Field, NO_DIR};
use queue::{Entry, Queue};

pub const DX: [i32; 8] = [1, 1, 0, -1, -1, -1, 0, 1];
pub const DY: [i32; 8] = [0, 1, 1, 1, 0, -1, -1, -1];
/// `Costs::axis`: the node is level with its pad's centre
pub const LEVEL: u8 = 0x80;
const TSHIFT: usize = 4;
const TCELLS: usize = (1 << TSHIFT) * (1 << TSHIFT);
const INF: u32 = u32::MAX;
const PAR_SOURCE: u8 = 255;
const PAR_VIA: u8 = 16;

/// A step set aside in the first phase: it would have crossed another net's copper.
#[derive(Clone, Copy)]
struct Aside {
    g: u32,
    x: u16,
    y: u16,
    l: u8,
    par: u8,
    since: u8,
    how: u8,
}
/// How a path came to a node (`Search::how`).
const FULL: u8 = 0;
const OUT: u8 = 1;
const IN: u8 = 2;
const NEAR: u8 = 3;
/// A net kept to layers: where its tracks may run.
pub struct Keep {
    /// the layers it may run on, as a mask
    pub layers: u32,
    /// its pads: the layers each is on, and its copper
    pub pads: Vec<(u32, crate::geom::Shape)>,
    /// how far from the copper of a pad of its own it may run on that pad's layer
    pub reach: f64,
}

impl Keep {
    /// Whether a node on layer l is closed to the net: the layer is not one of its own, and no pad of the
    /// net on that layer is near enough for this to be the way from the pad to its via.
    #[inline]
    pub fn off(&self, l: usize, x: f64, y: f64) -> bool {
        self.layers & (1 << l) == 0 && !self.pads.iter().any(|(m, pad)| m & (1 << l) != 0 && pad.dist(x, y) <= self.reach)
    }
}

pub struct Query<'a> {
    pub net: u16,
    /// the net is kept to layers (`Keep`)
    pub keep: Option<&'a Keep>,
    /// thresholds in ticks: the narrowest track, the net's own width, a via
    pub t_min: Dist,
    /// below `t_low` a node is surely too near other copper; from there up to `t_min` the grid cannot
    /// tell (`Router::t_low`), and the step is measured by `tight`, at half-width `half`
    pub t_low: Dist,
    pub half: f64,
    pub tight: &'a crate::route::exact::Tight<'a>,
    /// nets whose routed copper this search may not go through (`Router::mend`)
    pub shun: &'a [u16],
    /// when not empty: at every cell, how far copper is that this search may not go through (the one
    /// locked track a way was found through, `Router::solve`), in ticks
    pub shut: &'a [Dist],
    pub t_nom: Dist,
    /// the net keeps its width (`route::stub`): a step is taken at the net's own width, measured like
    /// the narrowest (`t_low_nom`, `half_nom`), and narrower only in a stub: onto a node of `stub` (the
    /// net's stub pockets, sorted), in a stretch that stands on the net's own copper at one end. Not held (a pair's centre line, which its own clearance holds): a tight step
    /// only costs more.
    pub held: bool,
    pub t_low_nom: Dist,
    pub half_nom: f64,
    pub stub: &'a [u32],
    pub t_via: Dist,
    /// when not 0: the threshold of the smaller via the board allows, used where the full one does not
    /// fit (`small` of `run` says where fixed copper lets it stand), and what such a via costs more
    pub t_via_s: Dist,
    pub small_cost: u32,
    /// when not 0: the via must also be this far from fixed copper (a net with more clearance than the
    /// board's, or one a rule between classes asks more of, for which the board's via sites are not
    /// enough)
    pub t_via_fixed: Dist,
    /// the layers the net reads beside the field, each with what it is asked more of the copper there,
    /// in ticks (`route::pairs`); empty for a net no rule between classes asks more of
    pub foes: &'a [(u16, Dist, u16)],
    /// (layer, y, x, starting cost)
    pub sources: &'a [(u8, u16, u16, u32)],
    /// where the heuristic aims: a node box and the layers the target sits on
    pub tbox: (i32, i32, i32, i32),
    pub tlayers: u32,
    /// Some(layer): the goal is to reach this plane layer by a via.
    pub plane_goal: Option<u8>,
    /// start in the second phase: other nets' routed copper may be crossed from the first step
    pub soft: bool,
    /// go on to the second phase when the first runs dry or passes `hard_pops`
    pub then_soft: bool,
    pub hard_pops: u64,
    /// an end the first phase finds is the way only where no way through other nets' copper costs less
    /// with its price in: where a step set aside can still lead to a cheaper end, the second phase
    /// looks for it with the first end in hand, over the nodes a cheaper way can stand on and for
    /// `hard_pops` nodes more at most. Which of two nets has the other way round is then settled by
    /// what that way costs each (`Router::run`), not by which of them is asked first
    pub priced: bool,
    /// what standing in another net's copper costs, per node
    pub rip_cell: u32,
    /// per net, the nets that give way (`Router::slow`; empty where none does), whether this net is one
    /// of them, and what standing in the copper of a net of the other kind costs it, per node: the
    /// factor times `rip_cell` for a net that gives way, in the copper of one that does not, and
    /// `rip_cell` over the factor for a net that does not, in the copper of one that does. Between
    /// two nets of one kind the price is `rip_cell`. Whose copper a node is in is the field's word:
    /// the nearest routed copper there (`Cell::dn1`). Where that is the net's own (the copper it
    /// stands in is then the next nearest, which the field does not name), and for a via by another
    /// net's hole or one that cuts another net's pour, the price is `rip_cell`
    pub slow: &'a [bool],
    pub gives: bool,
    pub rip_other: u32,
    pub via_cost: u32,
    /// what a plane drop pays to end on a via or a pad its net already has, in place of a via of its own
    pub share_cost: u32,
    /// when not 0, of a net with copper to go down into (`route::net`, a pour): what a via that lands in
    /// that copper costs, in place of `via_cost`
    pub fill_cost: u32,
    /// when not 0: what it costs to end on a node marked dear (`Search::mark_dear`), copper the net has
    /// already that is not what it goes down into: the price of sharing
    pub dear_cost: u32,
    /// how many default track widths this net is wide: what it pays of a price by the width
    /// (`cost::Price::per_width`)
    pub toll_mul: u32,
    /// the heuristic's weight, x256: 256 is exact A*, more is greedier; and the weight from the second
    /// phase on
    pub weight256: u64,
    pub weight256_soft: u64,
    /// nodes (x, y) where this net already goes through the board: a layer change there is free
    pub own_vias: &'a [(u16, u16)],
    /// nodes (layer, x, y) on pads of this net that already reach its plane: for a plane goal, arriving
    /// there is as good as a via
    pub own_pads: &'a [(u8, u16, u16)],
    /// two vias of one net keep this many nodes apart, squared
    pub via_gap2: i64,
    /// and two vias of one path keep this many steps apart
    pub via_steps: u8,
    pub max_pops: u64,
    /// Some((box, length)): the way from the box to the target's box may be no longer than `length` (in
    /// `Costs::h_orth` a node), so no node outside the two is stood on that is further than that from
    /// them together: the ellipse every such way lies in
    pub reach: Option<((i32, i32, i32, i32), u64)>,
    /// a stub may stand in a pin's front (`cost::Front`) where it is no wider than the pin: asked only
    /// when the board leaves the net no way without it (`Router::solve`)
    pub front_neck: bool,
    /// the net is wider than the board's own track: the fronts bar it (`cost::Front`). A net at the
    /// board's width is what a pin is left with, and no front bars it
    pub front_bar: bool,
    /// when not empty: one bit per via site (y * w + x), set where a via of this net would leave another
    /// net's pour in two (`Router::mark_cuts`). The fill is that net's copper: such a via is settled as
    /// one that stands too near another net's hole is
    pub cut: &'a [u64],
}

pub enum Outcome {
    /// nodes (layer, y, x) from source to goal, the cost, and whether the path may cross other nets'
    /// copper (it was found in the second phase); a change of layer shows as two consecutive nodes at
    /// one place
    Found(Vec<(u8, u16, u16)>, u32, bool),
    /// every reachable node was tried: there is no way
    Exhausted,
    /// stopped at the query's limit
    Capped,
}

pub struct Search {
    tw: usize,
    th: usize,
    tile_ref: Vec<u64>,
    stamp: u32,
    used: usize,
    g: Vec<u32>,
    par: Vec<u8>,
    /// steps since the path to this node last changed layer (255: never, or long ago)
    since: Vec<u8>,
    /// how the path came to this node: at full width (`FULL`; `NEAR`: and still in the stub pocket of
    /// the net's own copper it left, so that a tight step from here is that copper's stub), or in a
    /// narrow stretch that began on the net's own copper (`OUT`) or in the open (`IN`: it may not widen
    /// again before it is on the net's copper)
    how: Vec<u8>,
    queue: Queue,
    aside: Vec<Aside>,
    /// a front has refused a step since this was last cleared (`Router::solve`)
    pub front_shut: bool,
    /// the last search's first phase ran dry: it tried every node it could reach without touching
    /// another net's routed copper, and none was a goal
    pub dry: bool,
    /// when not 0: the last search found a way clear of other nets' copper at this cost, and the way it
    /// gave is one through other copper that costs less with its price in (`Query::priced`)
    pub beat: u32,
    tmark: Vec<u64>,
    tlist: Vec<usize>,
    /// goals that cost `Query::dear_cost` to end on
    dmark: Vec<u64>,
    dlist: Vec<usize>,
    pub pops: u64,
    pub searches: u64,
}

impl Search {
    pub fn new(f: &Field, bshift: u32) -> Search {
        let tw = (f.w >> TSHIFT) + 1;
        let th = (f.h >> TSHIFT) + 1;
        Search {
            tw,
            th,
            tile_ref: vec![0; tw * th * f.nl],
            stamp: 0,
            used: 0,
            g: Vec::new(),
            par: Vec::new(),
            since: Vec::new(),
            how: Vec::new(),
            queue: Queue::new(bshift),
            aside: Vec::new(),
            front_shut: false,
            dry: false,
            beat: 0,
            tmark: vec![0; (f.w * f.h * f.nl) / 64 + 1],
            tlist: Vec::new(),
            dmark: vec![0; (f.w * f.h * f.nl) / 64 + 1],
            dlist: Vec::new(),
            pops: 0,
            searches: 0,
        }
    }

    pub fn mark_target(&mut self, f: &Field, l: usize, y: usize, x: usize) {
        let i = f.idx(l, y, x);
        if self.tmark[i >> 6] & (1 << (i & 63)) == 0 {
            self.tmark[i >> 6] |= 1 << (i & 63);
            self.tlist.push(i);
        }
    }

    /// The same by the node's index in the field.
    pub fn mark_target_at(&mut self, i: usize) {
        if self.tmark[i >> 6] & (1 << (i & 63)) == 0 {
            self.tmark[i >> 6] |= 1 << (i & 63);
            self.tlist.push(i);
        }
    }

    pub fn is_target(&self, i: usize) -> bool {
        self.tmark[i >> 6] & (1 << (i & 63)) != 0
    }

    /// A goal that costs the price of sharing to end on (`Query::dear_cost`): copper the net has already,
    /// where the net has other copper to go down into. With no such price in the query it is a goal like any.
    pub fn mark_dear(&mut self, f: &Field, l: usize, y: usize, x: usize) {
        let i = f.idx(l, y, x);
        if self.dmark[i >> 6] & (1 << (i & 63)) == 0 {
            self.dmark[i >> 6] |= 1 << (i & 63);
            self.dlist.push(i);
        }
    }

    pub fn clear_targets(&mut self) {
        for &i in &self.tlist {
            self.tmark[i >> 6] = 0;
        }
        self.tlist.clear();
        for &i in &self.dlist {
            self.dmark[i >> 6] = 0;
        }
        self.dlist.clear();
    }

    #[inline(always)]
    fn node(&mut self, l: usize, y: usize, x: usize) -> usize {
        let t = (l * self.th + (y >> TSHIFT)) * self.tw + (x >> TSHIFT);
        let r = self.tile_ref[t];
        let slot = if (r >> 32) as u32 == self.stamp { (r & 0xffff_ffff) as usize } else { self.new_tile(t) };
        slot * TCELLS + (((y & 15) << 4) | (x & 15))
    }

    #[cold]
    fn new_tile(&mut self, t: usize) -> usize {
        let s = self.used;
        self.used += 1;
        let need = (s + 1) * TCELLS;
        if self.g.len() < need {
            self.g.resize(need, INF);
            self.par.resize(need, 0);
            self.since.resize(need, 255);
            self.how.resize(need, FULL);
        } else {
            self.g[s * TCELLS..need].fill(INF);
        }
        self.tile_ref[t] = ((self.stamp as u64) << 32) | s as u64;
        s
    }

    pub fn run(&mut self, f: &Field, c: &Costs, wear: &[u8], via_ok: &[u64], small: &[u64], q: &Query) -> Outcome {
        // (one text built twice: the search for a net no rule between classes asks more of has no layer
        // to read and no test for one, and takes the time it took before there was such a rule)
        if q.foes.is_empty() {
            self.run_as::<false>(f, c, wear, via_ok, small, q)
        } else {
            self.run_as::<true>(f, c, wear, via_ok, small, q)
        }
    }

    /// `PAIRS`: the net reads layers beside the field (`Query::foes`).
    fn run_as<const PAIRS: bool>(&mut self, f: &Field, c: &Costs, wear: &[u8], via_ok: &[u64], small: &[u64], q: &Query) -> Outcome {
        self.searches += 1;
        self.stamp = self.stamp.wrapping_add(1);
        if self.stamp == 0 {
            self.tile_ref.fill(0);
            self.stamp = 1;
        }
        self.used = 0;
        self.queue.clear();
        self.aside.clear();
        self.dry = false;
        self.beat = 0;

        let nl = f.nl;
        let net = q.net;
        // what fixed and routed copper leave the net at a cell: the field's, and its layers' where it reads any
        let sroom = |ci: usize, cell: &Cell| if PAIRS { f.pair_s(ci, q.foes, sdist(cell, net)) } else { sdist(cell, net) };
        let droom = |ci: usize, cell: &Cell| if PAIRS { f.pair_d(ci, q.foes, ddist(cell, net)) } else { ddist(cell, net) };
        let (tx0, ty0, tx1, ty1) = q.tbox;
        let plane = q.plane_goal.map(|p| p as usize);
        let weight = std::cell::Cell::new(if q.soft { q.weight256_soft } else { q.weight256 });
        let heur = |l: usize, x: i32, y: i32| -> u64 {
            if plane.is_some() {
                return 0;
            }
            let dx = if x < tx0 { tx0 - x } else if x > tx1 { x - tx1 } else { 0 } as u64;
            let dy = if y < ty0 { ty0 - y } else if y > ty1 { y - ty1 } else { 0 } as u64;
            let (mn, mx) = if dx < dy { (dx, dy) } else { (dy, dx) };
            let hh = ((mn * c.h_diag + (mx - mn) * c.h_orth) * weight.get()) >> 8;
            if q.tlayers & (1 << l) == 0 {
                hh + q.via_cost as u64
            } else {
                hh
            }
        };

        // (the same with no weight: the least a way from the node to the target can cost)
        let least = |l: usize, x: i32, y: i32| -> u64 {
            if plane.is_some() {
                return 0;
            }
            let dx = if x < tx0 { tx0 - x } else if x > tx1 { x - tx1 } else { 0 } as u64;
            let dy = if y < ty0 { ty0 - y } else if y > ty1 { y - ty1 } else { 0 } as u64;
            let (mn, mx) = if dx < dy { (dx, dy) } else { (dy, dx) };
            let hh = mn * c.h_diag + (mx - mn) * c.h_orth;
            if q.tlayers & (1 << l) == 0 {
                hh + q.via_cost as u64
            } else {
                hh
            }
        };

        // (how far a node is from a box, as the straightest way on the grid goes)
        let away = |b: (i32, i32, i32, i32), x: i32, y: i32| -> u64 {
            let dx = if x < b.0 { b.0 - x } else if x > b.2 { x - b.2 } else { 0 } as u64;
            let dy = if y < b.1 { b.1 - y } else if y > b.3 { y - b.3 } else { 0 } as u64;
            let (mn, mx) = if dx < dy { (dx, dy) } else { (dy, dx) };
            mn * c.h_diag + (mx - mn) * c.h_orth
        };

        // (the search may stand only on nodes that have all eight neighbours: the grid's outermost nodes
        // are closed to every step, and a source there is not taken)
        let inside = |l: u8, y: u16, x: u16| (l as usize) < nl && x >= 1 && y >= 1 && (x as usize) < f.w - 1 && (y as usize) < f.h - 1;
        if !q.sources.iter().any(|&(l, y, x, _)| inside(l, y, x)) {
            return Outcome::Exhausted;
        }
        for &(l, y, x, c0) in q.sources {
            if !inside(l, y, x) {
                continue;
            }
            let b = self.node(l as usize, y as usize, x as usize);
            if c0 < self.g[b] {
                self.g[b] = c0;
                self.par[b] = PAR_SOURCE;
                self.since[b] = 255;
                self.how[b] = FULL;
                let ff = c0 as u64 + heur(l as usize, x as i32, y as i32);
                self.queue.push(ff, Entry { g: c0, x, y, l });
            }
        }

        // what a step in heading `nd` costs in bends after arriving in heading `pd` (row 8: no heading);
        // u32::MAX: a turn back, never taken
        let mut turn_tab = [[0u32; 8]; 9];
        for pd in 0..8usize {
            for nd in 0..8usize {
                let k = (nd as i32 - pd as i32).rem_euclid(8);
                let k = if k > 4 { 8 - k } else { k };
                turn_tab[pd][nd] = if k == 4 { u32::MAX } else { c.turn[k as usize] };
            }
        }
        let wide = q.t_nom > q.t_min;
        // the fronts this search may stand in: those of the pads it starts on (here) or ends on (asked
        // when a step first comes to one). 0: not asked yet, 1: open, 2: shut
        let mut front_open = vec![0u8; c.fronts.len()];
        if q.front_bar && !c.fronts.is_empty() {
            for &(l, y, x, _) in q.sources {
                let i = ((l as usize * f.h + y as usize) * f.w + x as usize) as u32;
                let k = c.front_home.partition_point(|e| e.0 < i);
                for e in c.front_home[k..].iter().take_while(|e| e.0 == i) {
                    front_open[e.1 as usize] = 1;
                }
            }
        }
        // the cost terms' prices for this net, by price class
        let tolls = c.price_table(q.toll_mul);
        let mut soft = q.soft;
        let mut pops = 0u64;
        let mut goal: Option<Entry> = None;
        // the best end so far that has its price in it: a via down into the net's fill, an end on copper
        // the net shares (the price, the node)
        let mut best: Option<(u32, Entry)> = None;
        // the end the first phase found, while the second looks for a cheaper way through other nets'
        // copper (`Query::priced`): its cost and its way; and the node count at which that look ends
        let mut clear: Option<(u32, u32, Vec<(u8, u16, u16)>)> = None;
        let mut limit = u64::MAX;
        let mut capped = false;
        loop {
            let popped = self.queue.pop();
            // the first phase is over when it runs dry or has run long: the steps set aside come in
            if !soft && q.then_soft && (popped.is_none() || pops >= q.hard_pops) {
                // (an end found without going through another net's copper is taken before any that would)
                if let Some((_, be)) = best {
                    goal = Some(be);
                    break;
                }
                soft = true;
                self.dry = popped.is_none();
                weight.set(q.weight256_soft);
                if !self.second_phase(popped, &heur) {
                    break;
                }
                continue;
            }
            let Some(e) = popped else { break };
            let (l, y, x) = (e.l as usize, e.y as usize, e.x as usize);
            let b = self.node(l, y, x);
            if self.g[b] != e.g {
                continue;
            }
            if let Some((t, _, _)) = &clear {
                // with an end in hand: only a node a cheaper way can stand on, and for no more nodes
                // than the first phase may take
                if e.g as u64 + least(l, x as i32, y as i32) >= *t as u64 {
                    continue;
                }
                if pops >= limit {
                    break;
                }
            }
            pops += 1;
            if pops > q.max_pops {
                capped = true;
                break;
            }
            match plane {
                Some(pl) => {
                    if l == pl {
                        goal = Some(e);
                        break;
                    }
                }
                None => {
                    let i = (l * f.h + y) * f.w + x;
                    if self.tmark[i >> 6] & (1 << (i & 63)) != 0 {
                        let (t, end) = match best {
                            Some((t, be)) if t < e.g => (t, be),
                            _ => (e.g, e),
                        };
                        // a priced search's first end is the way unless a step set aside can still lead
                        // to a cheaper one with its price in: then the second phase looks, this end in hand
                        if q.priced && !soft && q.then_soft && self.aside.iter().any(|a| a.g as u64 + least(a.l as usize, a.x as i32, a.y as i32) < t as u64) {
                            clear = Some((t, end.g, self.path_to(end)));
                            limit = pops + q.hard_pops;
                            soft = true;
                            weight.set(q.weight256_soft);
                            self.second_phase(None, &heur);
                            continue;
                        }
                        goal = Some(end);
                        break;
                    }
                    if self.dmark[i >> 6] & (1 << (i & 63)) != 0 {
                        // copper the net has already: an end at the price of sharing, and the search goes on
                        // past it for what is cheaper with its price in
                        if q.dear_cost == 0 {
                            goal = Some(e);
                            break;
                        }
                        let t = e.g.saturating_add(q.dear_cost);
                        if best.map_or(true, |(bt, _)| t < bt) {
                            best = Some((t, e));
                        }
                    }
                    // (nothing still to come is cheaper than an end the search has, once a way costs as much)
                    if let Some((t, be)) = best {
                        if e.g >= t {
                            goal = Some(be);
                            break;
                        }
                    }
                }
            }
            let pd = self.par[b];
            let since = self.since[b];
            let how = self.how[b];
            let step = c.step[l];
            if step[0] != 0 {
                // a track that starts at a fence's end carries on the way the fence was going
                let mut head = if pd < 8 { pd as usize } else { 8 };
                if pd == PAR_SOURCE {
                    let here = &f.cells[(l * f.h + y) * f.w + x];
                    if here.fdir != NO_DIR && here.sn1 == net {
                        head = here.fdir as usize;
                    }
                }
                let turns = &turn_tab[head];
                let tile = b & !(TCELLS - 1);
                let layer_base = l * f.h * f.w;
                // where the step starts: in a pad of the net's own, and whether the full width fits there
                let hi = layer_base + y * f.w + x;
                let here = unsafe { f.cells.get_unchecked(hi) };
                let here_own = here.sn1 == net && here.sd1 == 0;
                let here_pad = here_own && c.in_long_pad(hi);
                // the node a pad of the net has on a free side (`Costs::sides`): the heading out across that
                // side; and whether the step that came here left such a node
                let here_side = if c.sides_open && here_own && c.in_side(hi) { c.sides.get(&(hi as u32)).map(|&out| out as usize) } else { None };
                let from_side = c.sides_open && pd < 8 && c.in_side((hi as i64 - DY[pd as usize] as i64 * f.w as i64 - DX[pd as usize] as i64) as usize);
                // (a step from or to a node the grid is not sure of is measured: `Query::t_low`)
                let (here_s, here_d) = (sroom(hi, here), droom(hi, here));
                let (here_ts, here_td) = (here_s < q.t_min, here_d < q.t_min);
                let at = (f.wx(x), f.wy(y));
                let (here_sn, here_dn) = (here_s < q.t_nom, here_d < q.t_nom);
                let here_narrow = wide && !here_own && (here_sn || here_dn);
                // (a narrow stretch that leaves the net's own fixed copper, a pad or its way out, is a
                // stub's from its first step; so is one that leaves a stub the net already has)
                let here_base = here_own;
                let own_stub = |pt: (f64, f64)| q.tight.own_narrow(f, pt, q.half_nom, f.pitch * 0.75, net, l);
                let stub = q.keep.map_or(false, |k| k.layers & (1 << l) == 0);
                for nd in 0..8usize {
                    let mut turn = turns[nd];
                    if turn == u32::MAX {
                        continue;
                    }
                    // (the grid's outermost nodes are closed to every net, so a neighbour of a node a
                    // search stands on is always on the grid)
                    let nx = (x as i32 + DX[nd]) as usize;
                    let ny = (y as i32 + DY[nd]) as usize;
                    if let Some((sb, lim)) = q.reach {
                        // (the length is between the two boxes: a node in either is on no part of it)
                        let (a, b) = (away(sb, nx as i32, ny as i32), away(q.tbox, nx as i32, ny as i32));
                        if a != 0 && b != 0 && a + b > lim {
                            continue;
                        }
                    }
                    let ci = layer_base + ny * f.w + nx;
                    debug_assert!(ci < f.cells.len());
                    let cell = unsafe { f.cells.get_unchecked(ci) };
                    let sd = sroom(ci, cell);
                    if sd < q.t_low {
                        continue;
                    }
                    let to = (f.wx(nx), f.wy(ny));
                    if q.keep.map_or(false, |k| k.off(l, to.0, to.1)) {
                        continue;
                    }
                    if (here_ts || sd < q.t_min) && !q.tight.fixed(at, to, q.half, net, l) {
                        continue;
                    }
                    let own = cell.sn1 == net && cell.sd1 == 0;
                    // the copper of a pad that has fences is stepped onto from a start or as an end, and
                    // nothing runs through it (`Costs::fenced`)
                    if own && c.in_fenced(ci) && pd != PAR_SOURCE && (self.tmark[ci >> 6] | self.dmark[ci >> 6]) & (1 << (ci & 63)) == 0 {
                        continue;
                    }
                    // the node such a pad has on a free side (`Costs::sides`) is left straight across that
                    // side and met straight across it, and the track stands in that line on the two nodes
                    // outside: no step joins the node to the pad's other copper or to the nodes along the
                    // pad's edge, so a track does not come along the pad and turn in, nor start along it
                    if from_side && nd != head {
                        continue;
                    }
                    if here_side.map_or(false, |out| nd != out) {
                        continue;
                    }
                    let to_side = c.sides_open && own && c.in_side(ci);
                    if to_side && c.sides.get(&(ci as u32)).map_or(false, |&out| nd != (out as usize + 4) & 7 || (head != nd && head != 8)) {
                        continue;
                    }
                    // a net that keeps its width: the step at its own width, or a stub's
                    let mut narrow = false;
                    if wide && q.held {
                        if (here_sn || sd < q.t_nom) && (sd < q.t_low_nom || !q.tight.fixed(at, to, q.half_nom, net, l)) {
                            if q.stub.binary_search(&(ci as u32)).is_err() {
                                continue;
                            }
                            narrow = true;
                        } else if (how == OUT || how == IN) && !here_base {
                            // a stub goes on at its width as far as its pocket does; past that, one that
                            // began in the open has not ended on the net's copper, and may not widen
                            if q.stub.binary_search(&(ci as u32)).is_ok() {
                                narrow = true;
                            } else if how == IN {
                                continue;
                            }
                        }
                    }
                    // a track wider than a fine-pitch pad does not stand in front of that pad's end, unless
                    // it starts or ends on that pad (`cost::Front`). A node in the copper of a pad of the net's
                    // own is that pad, which the board put there, and no track in a front: a capacitor that
                    // stands in front of a chip's pins is reached and left across its own copper
                    if q.front_bar && !own && c.in_front.get(ci >> 6).map_or(false, |w| w & (1 << (ci & 63)) != 0) {
                        // (at the net's own width, in a stub too: a neck is not a way along the row. The
                        // middle of the front of a pad the search starts or ends on is that pin's way
                        // out, and open whatever the pins beside it are)
                        let (mut shut, mut way) = (false, false);
                        for k in c.fronts_at(ci, to.0, to.1, if narrow && q.front_neck { q.half } else { q.half_nom }) {
                            let k = k as usize;
                            if front_open[k] == 0 {
                                let ends = c.fronts[k].stands.contains(&net) || c.fronts[k].home.iter().any(|&i| (self.tmark[i as usize >> 6] | self.dmark[i as usize >> 6]) & (1 << (i & 63)) != 0);
                                front_open[k] = if ends { 1 } else { 2 };
                            }
                            if front_open[k] == 2 {
                                shut = true;
                            } else if c.fronts[k].off(to.0, to.1) <= c.fronts[k].half.max(f.pitch * 0.5) + 1e-9 {
                                way = true;
                            }
                        }
                        if shut && !way {
                            self.front_shut = true;
                            continue;
                        }
                    }
                    let dd = droom(ci, cell);
                    // through another net's routed copper? (at the width the step is taken at)
                    let through = if narrow || !wide || !q.held {
                        dd < q.t_low || ((here_td || dd < q.t_min) && !q.tight.routed(f, at, to, q.half, net, l))
                    } else {
                        dd < q.t_low_nom || ((here_dn || dd < q.t_nom) && !q.tight.routed(f, at, to, q.half_nom, net, l))
                    };
                    // (off the layers a net is kept to, it runs only from a pad to that pad's via: the
                    // shorter that is the better, so a step there costs three)
                    let mut cost = if stub { step[nd & 1] * 3 } else { step[nd & 1] };
                    if own {
                        // inside a pad of its own: the copper is there already
                        cost /= 4;
                        turn /= 4;
                    } else if narrow {
                        // a stub: dear to begin and dear to go on with, so a pad is left at full width
                        // where it can be
                        cost *= c.narrow_mul;
                        if (how == FULL || how == NEAR || here_own) && !through {
                            cost += c.narrow_in;
                        }
                    } else if wide && !q.held && (sd < q.t_nom || dd < q.t_nom) {
                        cost *= c.narrow_mul;
                        if !here_narrow && !through {
                            cost += c.narrow_in;
                        }
                    }
                    let nhow = if narrow {
                        if here_base || how == OUT || how == NEAR || (how == FULL && own_stub(at)) {
                            OUT
                        } else if self.tmark[ci >> 6] & (1 << (ci & 63)) != 0 && !own && !own_stub(to) {
                            // (a narrow stretch that began in the open ends on a pad or on a stub of the
                            // net, not on the side of a full-width track of it)
                            continue;
                        } else {
                            IN
                        }
                    } else if wide && q.held && (here_base || how == NEAR) && q.stub.binary_search(&(ci as u32)).is_ok() {
                        NEAR
                    } else {
                        FULL
                    };
                    if own != here_own && here_side.is_none() && !to_side {
                        // over the edge of a pad that has a front and a back: by one of them, or at a price
                        // (a step across a free side, above, is neither priced nor barred here)
                        let pc = (if here_own { hi } else { ci }) as u32;
                        if let Some(&m) = if (here_own && here_pad) || (own && c.in_long_pad(ci)) { c.exits.get(&pc) } else { None } {
                            if m & (1 << nd) == 0 {
                                cost += c.exit_price;
                            }
                            // and only three ways: through an end, along the middle; straight across the
                            // side, in line with the centre and already heading that way (not along the
                            // pad's edge and then in); or at an end node, up to 45 degrees off the pad's
                            // length. (A search keeps one way into each node, so what a path may do
                            // inside the pad is settled by where and how it comes in, not by its bends there.)
                            if let Some(&a) = c.axis.get(&pc) {
                                let (ax, level) = ((a & 7) as usize, a & LEVEL != 0);
                                let along = (nd == ax || nd == (ax + 4) & 7) && m != 0;
                                let across = (nd == (ax + 2) & 7 || nd == (ax + 6) & 7) && level;
                                let ok = if own {
                                    along || (across && turns[nd] == 0) || (c.lands.contains_key(&pc) && self.tmark[ci >> 6] & (1 << (ci & 63)) != 0)
                                } else {
                                    along || (across && turns[nd] == 0) || c.lands.get(&pc).map_or(false, |&tc| turn_tab[nd][(tc as usize + 4) & 7] <= c.turn[1])
                                };
                                if !ok {
                                    continue;
                                }
                            }
                        }
                    } else if own && here_pad && c.in_long_pad(ci) {
                        // inside such a pad: down its middle, or straight across in line with its centre
                        if let (Some(&a), Some(&b), Some(&m0), Some(&m1)) = (c.axis.get(&(hi as u32)), c.axis.get(&(ci as u32)), c.exits.get(&(hi as u32)), c.exits.get(&(ci as u32))) {
                            let ax = (a & 7) as usize;
                            let along = (nd == ax || nd == (ax + 4) & 7) && m0 != 0 && m1 != 0;
                            let across = (nd == (ax + 2) & 7 || nd == (ax + 6) & 7) && a & LEVEL != 0 && b & LEVEL != 0;
                            if !along && !across {
                                continue;
                            }
                        }
                    }
                    if own && c.in_long_pad(ci) && self.tmark[ci >> 6] & (1 << (ci & 63)) != 0 {
                        // a path that ends down a long pad's middle goes on to the pad's centre: it comes
                        // in along the pad or at 45 degrees and pays that bend; square on, it ends at the
                        // centre or not on this pad
                        if let Some(&tc) = c.lands.get(&(ci as u32)) {
                            let t = turn_tab[nd][tc as usize];
                            if t >= c.turn[2] && c.turn[2] > 0 {
                                continue;
                            }
                            cost += t;
                        }
                    }
                    if cell.toll != 0 {
                        // the cost terms: what this node costs every net but its owner
                        if cell.toll == SEVERAL {
                            cost = cost.saturating_add(c.several_price(ci, net, q.toll_mul));
                        } else if cell.toll_net != net {
                            cost += tolls[cell.toll as usize];
                        }
                    }
                    if cell.fdir != NO_DIR && cell.sn1 == net {
                        // arriving at a fence's end of its own net, the track turns into the fence:
                        // never back on itself, and a sharp turn there is as dear as anywhere
                        let into = turn_tab[nd][(cell.fdir as usize + 4) & 7];
                        if into == u32::MAX {
                            continue;
                        }
                        turn += into;
                    }
                    let mut ng = e.g.saturating_add(cost).saturating_add(turn);
                    if through {
                        if cell.dn1 != net && q.shun.contains(&cell.dn1) {
                            continue;
                        }
                        if PAIRS && f.pair_shun(ci, q.foes, if narrow || !wide || !q.held { q.t_min } else { q.t_nom }, q.shun) {
                            continue;
                        }
                        if !q.shut.is_empty() && q.shut[ci] < if narrow || !wide || !q.held { q.t_min } else { q.t_nom } {
                            continue;
                        }
                        // through another net's copper: the price, more where nets have clashed before;
                        // and of two nets of which one gives way, more for it and less for the other
                        let rip = if q.slow.get(cell.dn1 as usize).is_some_and(|&s| s != q.gives) { q.rip_other } else { q.rip_cell };
                        ng = ng.saturating_add(rip.saturating_mul(1 + wear[ci] as u32));
                        if !soft {
                            if q.then_soft {
                                self.aside.push(Aside { g: ng, x: nx as u16, y: ny as u16, l: l as u8, par: nd as u8, since: since.saturating_add(1), how: nhow });
                            }
                            continue;
                        }
                    }
                    // most neighbours lie in the tile the node itself is in
                    let nb = if (nx >> TSHIFT) == (x >> TSHIFT) && (ny >> TSHIFT) == (y >> TSHIFT) { tile + (((ny & 15) << 4) | (nx & 15)) } else { self.node(l, ny, nx) };
                    debug_assert!(nb < self.g.len());
                    let gn = unsafe { self.g.get_unchecked_mut(nb) };
                    if ng < *gn {
                        *gn = ng;
                        unsafe {
                            *self.par.get_unchecked_mut(nb) = nd as u8;
                            *self.since.get_unchecked_mut(nb) = since.saturating_add(1);
                            *self.how.get_unchecked_mut(nb) = nhow;
                        }
                        let ff = ng as u64 + heur(l, nx as i32, ny as i32);
                        self.queue.push(ff, Entry { g: ng, x: nx as u16, y: ny as u16, l: l as u8 });
                    }
                }
            }
            // a via: not straight after another, and not within a via's width of the last one (a place
            // where the net already goes through the board is free of both rules)
            if pd >= PAR_VIA && pd != PAR_SOURCE {
                continue;
            }
            // (nor does a narrow stretch that began in the open end on a via)
            if how == IN {
                let here = &f.cells[(l * f.h + y) * f.w + x];
                if !(here.sn1 == net && here.sd1 == 0) {
                    continue;
                }
            }
            let vi = y * f.w + x;
            // (for a plane drop a marked node is copper of the net that is down already: `passes::drops`)
            let own = q.own_vias.iter().any(|&(vx, vy)| vx as usize == x && vy as usize == y)
                || (plane.is_some() && (q.own_pads.iter().any(|&(pl, vx, vy)| pl as usize == l && vx as usize == x && vy as usize == y) || {
                    let i = (l * f.h + y) * f.w + x;
                    self.tmark[i >> 6] & (1 << (i & 63)) != 0
                }));
            if !own && since < q.via_steps {
                continue;
            }
            let mut pen = 0u32;
            let mut crosses = false;
            if !own {
                // where the full via may stand as far as fixed copper goes, and where only the small one
                let big = via_ok[vi >> 6] & (1 << (vi & 63)) != 0;
                let sm = q.t_via_s != 0 && q.t_via_fixed == 0 && !small.is_empty() && small[vi >> 6] & (1 << (vi & 63)) != 0;
                if !big && !sm {
                    continue;
                }
                // a site a cost term reserved for other nets is closed; one reserved for this net and
                // another's (the shared mouth of two fan lanes) is open at a price
                let vl = c.via_net[vi];
                if vl != 0 && vl != net {
                    match c.via_price(vi, net) {
                        Some(p) => pen = pen.saturating_add(p),
                        None => continue,
                    }
                }
                let mut ok = true;
                for &(vx, vy) in q.own_vias {
                    let ddx = vx as i64 - x as i64;
                    let ddy = vy as i64 - y as i64;
                    if ddx * ddx + ddy * ddy < q.via_gap2 {
                        ok = false;
                        break;
                    }
                }
                if !ok {
                    continue;
                }
                let at = |ll: usize| (ll * f.h + y) * f.w + x;
                if q.t_via_fixed != 0 && (0..nl).any(|ll| sroom(at(ll), &f.cells[at(ll)]) < q.t_via_fixed) {
                    continue;
                }
                // the largest via that stands clear of routed copper; when none does, the largest the
                // fixed copper allows, through it (`Router::via_is_small` lays the same)
                let free = |t: Dist| (0..nl).all(|ll| droom(at(ll), &f.cells[at(ll)]) >= t);
                let t_via = if big && free(q.t_via) {
                    q.t_via
                } else if sm && free(q.t_via_s) {
                    pen = pen.saturating_add(q.small_cost);
                    q.t_via_s
                } else if big {
                    q.t_via
                } else {
                    pen = pen.saturating_add(q.small_cost);
                    q.t_via_s
                };
                for ll in 0..nl {
                    let ci = (ll * f.h + y) * f.w + x;
                    if droom(ci, &f.cells[ci]) < t_via {
                        if (f.cells[ci].dn1 != net && q.shun.contains(&f.cells[ci].dn1)) || (PAIRS && f.pair_shun(ci, q.foes, t_via, q.shun)) {
                            ok = false;
                        }
                        if !q.shut.is_empty() && q.shut[ci] < t_via {
                            ok = false;
                        }
                        crosses = true;
                        let rip = if q.slow.get(f.cells[ci].dn1 as usize).is_some_and(|&s| s != q.gives) { q.rip_other } else { q.rip_cell };
                        pen = pen.saturating_add(rip.saturating_mul(3).saturating_mul(1 + wear[ci] as u32));
                    }
                }
                // nor may its hole stand too near another net's via's (one of its own net is `via_gap2`'s):
                // that is a clash like copper too near, settled the same way
                if f.holes[vi] != 0 {
                    crosses = true;
                    pen = pen.saturating_add(q.rip_cell.saturating_mul(3));
                }
                // nor may it leave another net's pour in two (`Query::cut`): the same again
                if !q.cut.is_empty() && q.cut[vi >> 6] & (1 << (vi & 63)) != 0 {
                    crosses = true;
                    pen = pen.saturating_add(q.rip_cell.saturating_mul(3));
                }
                if !ok || (crosses && !soft && !q.then_soft) {
                    continue;
                }
            }
            let vc = if !own { q.via_cost.saturating_add(pen) } else if plane.is_some() { q.share_cost } else { 0 };
            let ng = e.g.saturating_add(vc);
            let par = PAR_VIA + l as u8;
            let put_aside = crosses && !soft;
            match plane {
                Some(pl) => {
                    if put_aside {
                        self.aside.push(Aside { g: ng, x: x as u16, y: y as u16, l: pl as u8, par, since: 0, how: FULL });
                    } else {
                        let nb = self.node(pl, y, x);
                        if ng < self.g[nb] {
                            self.g[nb] = ng;
                            self.par[nb] = par;
                            self.since[nb] = 0;
                            self.how[nb] = FULL;
                            self.queue.push(ng as u64, Entry { g: ng, x: x as u16, y: y as u16, l: pl as u8 });
                        }
                    }
                }
                None => {
                    // a via up out of the fill the way starts in (a source on a layer without tracks) is
                    // that fill's own way out: it costs what a via down into fill does
                    let lifts = q.fill_cost != 0 && !own && c.step[l][0] == 0 && self.par[b] == PAR_SOURCE;
                    for l2 in 0..nl {
                        // (a layer with no tracks is landed on only where the goal is: fill to go down into)
                        let shut = c.step[l2][0] == 0 && {
                            let i = (l2 * f.h + y) * f.w + x;
                            self.tmark[i >> 6] & (1 << (i & 63)) == 0
                        };
                        if l2 == l || shut || q.keep.map_or(false, |k| k.off(l2, f.wx(x), f.wy(y))) {
                            continue;
                        }
                        // a via that lands in what the net goes down into (its pour's fill) is that copper's
                        // own way in: it costs what a plane drop's via does, and it is an end
                        let i2 = (l2 * f.h + y) * f.w + x;
                        // (down a via the net has already it is that via shared, at the price of sharing)
                        let lands = q.fill_cost != 0 && self.tmark[i2 >> 6] & (1 << (i2 & 63)) != 0;
                        let ng = if !lands {
                            if lifts { e.g.saturating_add(q.fill_cost.saturating_add(pen)) } else { ng }
                        } else if own {
                            e.g.saturating_add(q.dear_cost)
                        } else {
                            e.g.saturating_add(q.fill_cost.saturating_add(pen))
                        };
                        if put_aside {
                            self.aside.push(Aside { g: ng, x: x as u16, y: y as u16, l: l2 as u8, par, since: 0, how: FULL });
                            continue;
                        }
                        let nb = self.node(l2, y, x);
                        if ng < self.g[nb] {
                            self.g[nb] = ng;
                            self.par[nb] = par;
                            self.since[nb] = 0;
                            self.how[nb] = FULL;
                            if lands {
                                if best.map_or(true, |(bt, _)| ng < bt) {
                                    best = Some((ng, Entry { g: ng, x: x as u16, y: y as u16, l: l2 as u8 }));
                                }
                                continue;
                            }
                            let ff = ng as u64 + heur(l2, x as i32, y as i32);
                            self.queue.push(ff, Entry { g: ng, x: x as u16, y: y as u16, l: l2 as u8 });
                        }
                    }
                }
            }
        }
        self.pops += pops;

        // (the search ran dry or to its limit with an end in hand: that end is the way; with the first
        // phase's end in hand too, only where it is the cheaper)
        let goal = goal.or(best.filter(|b| clear.as_ref().map_or(true, |c| b.0 < c.0)).map(|(_, e)| e));
        let Some(e) = goal else {
            // (nothing through other nets' copper costs less: the first phase's end is the way, as found)
            if let Some((_, g, path)) = clear {
                return Outcome::Found(path, g, false);
            }
            return if capped { Outcome::Capped } else { Outcome::Exhausted };
        };
        if let Some((t, _, _)) = clear {
            self.beat = t;
        }
        Outcome::Found(self.path_to(e), e.g, soft)
    }

    /// The second phase begins: what is still queued is scored again (`heur` has the second phase's
    /// weight by now), with `popped`, the entry just taken out, among it; and every step set aside comes
    /// in at its price. False when there is nothing to go on with.
    fn second_phase(&mut self, popped: Option<Entry>, heur: &dyn Fn(usize, i32, i32) -> u64) -> bool {
        let mut rest: Vec<Entry> = Vec::new();
        if let Some(e) = popped {
            rest.push(e);
        }
        self.queue.drain(&mut rest);
        let aside = std::mem::take(&mut self.aside);
        let any = !rest.is_empty() || !aside.is_empty();
        for e in rest {
            let ff = e.g as u64 + heur(e.l as usize, e.x as i32, e.y as i32);
            self.queue.push(ff, e);
        }
        for a in &aside {
            let nb = self.node(a.l as usize, a.y as usize, a.x as usize);
            if a.g < self.g[nb] {
                self.g[nb] = a.g;
                self.par[nb] = a.par;
                self.since[nb] = a.since;
                self.how[nb] = a.how;
                let ff = a.g as u64 + heur(a.l as usize, a.x as i32, a.y as i32);
                self.queue.push(ff, Entry { g: a.g, x: a.x, y: a.y, l: a.l });
            }
        }
        self.aside = aside;
        self.aside.clear();
        any
    }

    /// The way the search has to the node of `e`, from its source: nodes (layer, y, x).
    fn path_to(&mut self, e: Entry) -> Vec<(u8, u16, u16)> {
        let mut path = Vec::new();
        let (mut l, mut y, mut x) = (e.l as usize, e.y as usize, e.x as usize);
        loop {
            path.push((l as u8, y as u16, x as u16));
            let b = self.node(l, y, x);
            let p = self.par[b];
            if p == PAR_SOURCE {
                break;
            }
            if p >= PAR_VIA {
                l = (p - PAR_VIA) as usize;
            } else {
                x = (x as i32 - DX[p as usize]) as usize;
                y = (y as i32 - DY[p as usize]) as usize;
            }
            if path.len() > 4_000_000 {
                break;
            }
        }
        path.reverse();
        path
    }
}
