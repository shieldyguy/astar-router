//! The clearance field: for every grid node on every copper layer, how far the nearest copper is.
//!
//! Two fields share one cell. The static one holds what never moves (pads, the board edge, holes,
//! keep-outs); the dynamic one holds the copper the router has laid and may lift again. Each stores the
//! distance to the nearest object, that object's net, and the distance to the nearest object of any
//! *other* net. So "may net N put a track of half-width h here?" is two compares, for any N and any h,
//! with no per-net bookkeeping: if the nearest object is N's own, look at the second distance.
//!
//! Distances are in ticks of 0.01 mm, rounded down, `FAR` = far (a `Dist` holds 655 mm of them: a wide
//! rail's half-width and a mains net's clearance fit, as a signal's do).
//!
//! One distance a node holds one clearance a net. Where a rule asks more between the nets of two classes
//! only, the copper it is about is held a second time, each kind in a layer of its own (`PairCell`), as
//! the distance to the copper itself; a net that is asked more of that copper reads the layer beside the
//! cell, less what it is asked more (`Field::pair_s`, `Field::pair_d`; `route::pairs` says who reads what).

use crate::geom::{seg_dist2, Shape};

/// A distance in ticks.
pub type Dist = u16;
pub const FAR: Dist = Dist::MAX;
pub const TICK: f64 = 0.01;
/// How much further than a grid step a reach is held past what is asked of it, mm: the rounding of
/// distances to ticks. In the field's own reach (`Field::rmax`) and in that of each layer a rule
/// between classes has (`route::pairs`); the grid step is for a piece between two nodes that sags
/// toward a corner.
pub const REACH_ROUND: f64 = 0.03;

#[derive(Clone, Copy)]
#[repr(C)]
pub struct Cell {
    /// static: distance to the nearest fixed object
    pub sd1: Dist,
    /// static: distance to the nearest fixed object of a net other than `sn1`
    pub sd2: Dist,
    /// dynamic: the same pair for routed copper
    pub dd1: Dist,
    pub dd2: Dist,
    pub sn1: u16,
    pub dn1: u16,
    /// the one net that does not pay this node's toll (0: every net pays)
    pub toll_net: u16,
    /// for the node at a fence's far end: the heading (0..7) in which the fence leaves its pad; NO_DIR
    /// elsewhere. A track of the fence's net starts here in that heading and may not arrive against it.
    pub fdir: u8,
    /// what a step onto this node costs more, as a price class of the cost terms (`search::Costs`);
    /// 0: nothing
    pub toll: u8,
}

const _: () = assert!(std::mem::size_of::<Cell>() == 16);

pub const NO_DIR: u8 = 255;
const EMPTY: Cell = Cell { sd1: FAR, sd2: FAR, dd1: FAR, dd2: FAR, sn1: 0, dn1: 0, toll_net: 0, fdir: NO_DIR, toll: 0 };

/// One node of a layer (`Field::pcells`): the two fields of a cell again, for one kind of copper by
/// itself, each distance that to the copper as it is, with no clearance in it.
#[derive(Clone, Copy)]
#[repr(C)]
pub struct PairCell {
    pub sd1: Dist,
    pub sd2: Dist,
    pub dd1: Dist,
    pub dd2: Dist,
    pub sn1: u16,
    pub dn1: u16,
}

const _: () = assert!(std::mem::size_of::<PairCell>() == 12);

const PEMPTY: PairCell = PairCell { sd1: FAR, sd2: FAR, dd1: FAR, dd2: FAR, sn1: 0, dn1: 0 };

impl PairCell {
    /// Something fixed of `id` is `q` from the node: the nearest and whose it is, and the nearest of
    /// another id.
    #[inline(always)]
    fn put_s(&mut self, id: u16, q: Dist) {
        if id == self.sn1 {
            if q < self.sd1 {
                self.sd1 = q;
            }
        } else if q < self.sd1 {
            self.sd2 = self.sd1;
            self.sd1 = q;
            self.sn1 = id;
        } else if q < self.sd2 {
            self.sd2 = q;
        }
    }
}

/// The layer of a net whose copper is in none (`Field::set_pairs`).
pub const NO_LAYER: u16 = u16::MAX;

/// What an object in the field is (docs/hooks.md, "Copper kind").
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    /// the board's edge, a hole, a keep-out: not copper, but in the way like copper
    Edge,
    Hole,
    Keepout,
    Pad,
    /// the exact stub out of a fine-pitch pad
    Fence,
    Track,
    Via,
    Zone,
    /// copper the board came with
    Existing,
}

impl Kind {
    /// Copper of a net, which a rule between net classes is about; not the edge, a hole or a keep-out.
    pub fn copper(self) -> bool {
        !matches!(self, Kind::Edge | Kind::Hole | Kind::Keepout)
    }
}

/// `job` of an object that no job laid.
pub const NO_JOB: u32 = u32::MAX;

/// A piece of routed copper: a track segment (a capsule on one layer) or a via (a == b, every layer).
#[derive(Clone)]
pub struct DynObj {
    pub kind: Kind,
    pub net: u16,
    /// the job that laid it, or NO_JOB
    pub job: u32,
    /// locked copper is never lifted
    pub locked: bool,
    /// The copper layer, or ALL_LAYERS for a via.
    pub layer: u8,
    pub ax: f64,
    pub ay: f64,
    pub bx: f64,
    pub by: f64,
    pub r: f64,
    pub alive: bool,
}

pub const ALL_LAYERS: u8 = 0xff;
const BSHIFT: usize = 4;

pub struct Field {
    pub w: usize,
    pub h: usize,
    pub nl: usize,
    pub pitch: f64,
    pub x0: f64,
    pub y0: f64,
    pub cells: Vec<Cell>,
    /// How far from an object its distance is recorded, mm. Past it a node reads FAR.
    pub rmax: f64,
    pub objs: Vec<DynObj>,
    bw: usize,
    bh: usize,
    buckets: Vec<Vec<u32>>,
    dirty_mark: Vec<bool>,
    /// How near the middle of a routed via another via's middle may stand, mm, by the board's hole to
    /// hole rule (0: the board has no such rule). The router sets it once, before any via is laid.
    pub hole_reach: f64,
    /// Per node (y * w + x): how many live routed vias stand nearer than `hole_reach`.
    pub holes: Vec<u16>,
    /// The layers (`PairCell`), per node and layer (`ci * pk + k`); empty on a board with no rule
    /// between net classes.
    pub pcells: Vec<PairCell>,
    /// How many layers there are.
    pub pk: usize,
    /// Per net: the layer its copper is in, or NO_LAYER.
    p_of: Vec<u16>,
    /// Per layer: how far from copper its distance is recorded, mm.
    p_reach: Vec<f64>,
    /// Per net: how much wider than its copper a routed piece of it stands (`DynObj::r`), mm.
    p_more: Vec<f64>,
    /// Per layer: is it one of areas (`stamp_area`), whose ids are not nets.
    p_areas: Vec<bool>,
}

#[inline]
fn quant(d: f64) -> Dist {
    let q = (d / TICK).floor();
    if q >= 65534.0 {
        65534
    } else if q <= 0.0 {
        0
    } else {
        q as Dist
    }
}

impl Field {
    /// The grid over a box, mm: where it starts and how many nodes it has each way. Its nodes sit at
    /// `off` plus multiples of the pitch.
    pub fn grid(minx: f64, miny: f64, maxx: f64, maxy: f64, pitch: f64, off: (f64, f64)) -> (f64, f64, usize, usize) {
        let x0 = (((minx - off.0) / pitch).floor() - 2.0) * pitch + off.0;
        let y0 = (((miny - off.1) / pitch).floor() - 2.0) * pitch + off.1;
        let w = ((maxx - x0) / pitch).ceil() as usize + 3;
        let h = ((maxy - y0) / pitch).ceil() as usize + 3;
        (x0, y0, w, h)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn new(minx: f64, miny: f64, maxx: f64, maxy: f64, pitch: f64, nl: usize, rmax: f64, off: (f64, f64)) -> Field {
        let (x0, y0, w, h) = Field::grid(minx, miny, maxx, maxy, pitch, off);
        let bw = (w >> BSHIFT) + 1;
        let bh = (h >> BSHIFT) + 1;
        Field {
            w,
            h,
            nl,
            pitch,
            x0,
            y0,
            cells: vec![EMPTY; w * h * nl],
            rmax,
            objs: Vec::new(),
            bw,
            bh,
            buckets: vec![Vec::new(); bw * bh * nl],
            dirty_mark: vec![false; bw * bh * nl],
            hole_reach: 0.0,
            holes: vec![0; w * h],
            pcells: Vec::new(),
            pk: 0,
            p_of: Vec::new(),
            p_reach: Vec::new(),
            p_more: Vec::new(),
            p_areas: Vec::new(),
        }
    }

    /// Give the field its layers, before anything is recorded. `of`: per net, the layer its copper is
    /// in, or NO_LAYER. `reach`: per layer, how far from copper its distance is recorded, mm. `more`: per
    /// net, how much wider than its copper a routed piece of it stands in the field (`DynObj::r`).
    /// `areas`: per layer, is it one of areas and not of a net's copper (`stamp_area`).
    pub fn set_pairs(&mut self, of: Vec<u16>, reach: Vec<f64>, more: Vec<f64>, areas: Vec<bool>) {
        debug_assert!(self.objs.is_empty() && areas.len() == reach.len());
        self.pk = reach.len();
        self.pcells = vec![PEMPTY; self.cells.len() * self.pk];
        self.p_of = of;
        self.p_reach = reach;
        self.p_more = more;
        self.p_areas = areas;
    }

    /// The layer a net's copper of this kind is in, with how far its distance is recorded there.
    #[inline]
    fn layer_of(&self, net: u16, kind: Kind) -> Option<(usize, f64)> {
        match self.p_of.get(net as usize) {
            Some(&k) if k != NO_LAYER && kind.copper() => Some((k as usize, self.p_reach[k as usize])),
            _ => None,
        }
    }

    #[inline]
    pub fn idx(&self, l: usize, y: usize, x: usize) -> usize {
        (l * self.h + y) * self.w + x
    }
    #[inline]
    pub fn wx(&self, x: usize) -> f64 {
        self.x0 + x as f64 * self.pitch
    }
    #[inline]
    pub fn wy(&self, y: usize) -> f64 {
        self.y0 + y as f64 * self.pitch
    }
    /// The node nearest a point, clamped to the grid.
    pub fn node_near(&self, x: f64, y: f64) -> (usize, usize) {
        let gx = ((x - self.x0) / self.pitch).round().clamp(0.0, (self.w - 1) as f64) as usize;
        let gy = ((y - self.y0) / self.pitch).round().clamp(0.0, (self.h - 1) as f64) as usize;
        (gx, gy)
    }

    /// Node range covering a box in mm, clamped; None when it misses the grid.
    pub(crate) fn range(&self, minx: f64, miny: f64, maxx: f64, maxy: f64) -> Option<(usize, usize, usize, usize)> {
        let x0 = ((minx - self.x0) / self.pitch).ceil().max(0.0);
        let y0 = ((miny - self.y0) / self.pitch).ceil().max(0.0);
        let x1 = ((maxx - self.x0) / self.pitch).floor().min((self.w - 1) as f64);
        let y1 = ((maxy - self.y0) / self.pitch).floor().min((self.h - 1) as f64);
        if x1 < x0 || y1 < y0 {
            return None;
        }
        Some((x0 as usize, y0 as usize, x1 as usize, y1 as usize))
    }

    /// Record a fixed object. `extra` (mm) is how much more than the board's clearance it asks for
    /// (the edge rule, a fiducial's own clearance); negative for less (a keep-out wants none). Copper
    /// of a net that has a layer goes into the layer too, as it is.
    pub fn stamp_static(&mut self, shape: &Shape, lmask: u32, net: u16, extra: f64, kind: Kind) {
        let layer = self.layer_of(net, kind);
        let reach = (self.rmax + extra.max(0.0)).max(layer.map_or(0.0, |(_, r)| r));
        let (bx0, by0, bx1, by1) = shape.bbox();
        let Some((x0, y0, x1, y1)) = self.range(bx0 - reach, by0 - reach, bx1 + reach, by1 + reach) else { return };
        for y in y0..=y1 {
            let py = self.wy(y);
            for x in x0..=x1 {
                let d0 = shape.dist(self.wx(x), py);
                let d = d0 - extra;
                if d < self.rmax {
                    let q = quant(d);
                    for l in 0..self.nl {
                        if lmask & (1 << l) == 0 {
                            continue;
                        }
                        let i = (l * self.h + y) * self.w + x;
                        let c = &mut self.cells[i];
                        if net == c.sn1 {
                            if q < c.sd1 {
                                c.sd1 = q;
                            }
                        } else if q < c.sd1 {
                            c.sd2 = c.sd1;
                            c.sd1 = q;
                            c.sn1 = net;
                        } else if q < c.sd2 {
                            c.sd2 = q;
                        }
                    }
                }
                let Some((k, _)) = layer.filter(|(_, r)| d0 < *r) else { continue };
                let q = quant(d0);
                for l in 0..self.nl {
                    if lmask & (1 << l) == 0 {
                        continue;
                    }
                    self.pcells[((l * self.h + y) * self.w + x) * self.pk + k].put_s(net, q);
                }
            }
        }
    }

    /// Record an area that keeps out some nets only: in layer `k`, a layer of areas, and nowhere else,
    /// so that it is in the way of the nets that read the layer and of no other. It is recorded as
    /// `stamp_static` records a keep-out in the field (`extra`), under `owner`: the id of the nets it
    /// lets through, who read past it there as a net reads past its own copper.
    pub fn stamp_area(&mut self, shape: &Shape, lmask: u32, k: usize, owner: u16, extra: f64) {
        debug_assert!(self.p_areas[k]);
        let reach = self.p_reach[k];
        let (bx0, by0, bx1, by1) = shape.bbox();
        let m = reach + extra.max(0.0);
        let Some((x0, y0, x1, y1)) = self.range(bx0 - m, by0 - m, bx1 + m, by1 + m) else { return };
        for y in y0..=y1 {
            let py = self.wy(y);
            for x in x0..=x1 {
                let d = shape.dist(self.wx(x), py) - extra;
                if d >= reach {
                    continue;
                }
                let q = quant(d);
                for l in 0..self.nl {
                    if lmask & (1 << l) != 0 {
                        self.pcells[((l * self.h + y) * self.w + x) * self.pk + k].put_s(owner, q);
                    }
                }
            }
        }
    }

    /// A routed object in its layer: the layer, the radius of its copper as it is, and how far from its
    /// middle line the layer records it.
    #[inline]
    fn obj_layer(&self, o: &DynObj) -> Option<(usize, f64, f64)> {
        let (k, reach) = self.layer_of(o.net, o.kind)?;
        let r = o.r - self.p_more[o.net as usize];
        Some((k, r, r + reach))
    }

    /// The nodes an object's distance is recorded at, in the field or in its layer: where it is filed.
    fn obj_range(&self, o: &DynObj) -> Option<(usize, usize, usize, usize)> {
        let m = (o.r + self.rmax).max(self.obj_layer(o).map_or(0.0, |(_, _, lim)| lim));
        self.range(o.ax.min(o.bx) - m, o.ay.min(o.by) - m, o.ax.max(o.bx) + m, o.ay.max(o.by) + m)
    }

    /// Write one object's distances into the dynamic field, within `clip` (nodes, inclusive) on layer l.
    fn stamp_obj(&mut self, id: usize, l: usize, clip: (usize, usize, usize, usize)) {
        // (one text built twice, as the search is: copper with no layer is written by code that has
        // none to write to, and takes the time it took before there were layers)
        if self.obj_layer(&self.objs[id]).is_some() {
            self.stamp_obj_as::<true>(id, l, clip)
        } else {
            self.stamp_obj_as::<false>(id, l, clip)
        }
    }

    /// `LAYER`: the object's copper has a layer (`obj_layer`).
    fn stamp_obj_as<const LAYER: bool>(&mut self, id: usize, l: usize, clip: (usize, usize, usize, usize)) {
        let o = &self.objs[id];
        let Some((mut x0, mut y0, mut x1, mut y1)) = self.obj_range(o) else { return };
        x0 = x0.max(clip.0);
        y0 = y0.max(clip.1);
        x1 = x1.min(clip.2);
        y1 = y1.min(clip.3);
        if x1 < x0 || y1 < y0 {
            return;
        }
        let (ax, ay, bx, by, r, net) = (o.ax, o.ay, o.bx, o.by, o.r, o.net);
        let lim = r + self.rmax;
        let lim2 = lim * lim;
        // (in its layer too, as it is: `PairCell`)
        let layer = if LAYER { self.obj_layer(o) } else { None };
        let (k, rk, limk2) = layer.map_or((0, 0.0, -1.0), |(k, rk, lim)| (k, rk, lim * lim));
        for y in y0..=y1 {
            let py = self.y0 + y as f64 * self.pitch;
            let row = (l * self.h + y) * self.w;
            for x in x0..=x1 {
                let px = self.x0 + x as f64 * self.pitch;
                let d2 = seg_dist2(px, py, ax, ay, bx, by);
                if d2 < lim2 {
                    let q = quant(d2.sqrt() - r);
                    let c = &mut self.cells[row + x];
                    if net == c.dn1 {
                        if q < c.dd1 {
                            c.dd1 = q;
                        }
                    } else if q < c.dd1 {
                        c.dd2 = c.dd1;
                        c.dd1 = q;
                        c.dn1 = net;
                    } else if q < c.dd2 {
                        c.dd2 = q;
                    }
                }
                if LAYER && d2 < limk2 {
                    let q = quant(d2.sqrt() - rk);
                    let c = &mut self.pcells[(row + x) * self.pk + k];
                    if net == c.dn1 {
                        if q < c.dd1 {
                            c.dd1 = q;
                        }
                    } else if q < c.dd1 {
                        c.dd2 = c.dd1;
                        c.dd1 = q;
                        c.dn1 = net;
                    } else if q < c.dd2 {
                        c.dd2 = q;
                    }
                }
            }
        }
    }

    /// One object's distance at every cell it reaches: `mark(cell, ticks)`, as the dynamic field holds
    /// it; nearer by `beyond` mm, and that much further out, for a net that keeps `beyond` more from it
    /// than the field holds (`route::pairs`).
    pub fn obj_cells(&self, id: u32, beyond: f64, mut mark: impl FnMut(usize, Dist)) {
        let o = &self.objs[id as usize];
        let Some((x0, y0, x1, y1)) = self.obj_range(o) else { return };
        let lim = o.r + self.rmax + beyond;
        for l in self.layers_of(o.layer) {
            for y in y0..=y1 {
                for x in x0..=x1 {
                    let d2 = seg_dist2(self.wx(x), self.wy(y), o.ax, o.ay, o.bx, o.by);
                    if d2 < lim * lim {
                        mark(self.idx(l, y, x), quant(d2.sqrt() - o.r - beyond));
                    }
                }
            }
        }
    }

    fn layers_of(&self, layer: u8) -> std::ops::Range<usize> {
        if layer == ALL_LAYERS {
            0..self.nl
        } else {
            layer as usize..layer as usize + 1
        }
    }

    /// Lay a piece of copper: it is written into the dynamic field and remembered so it can be lifted.
    /// A routed via's hole into `holes`, or out of it.
    fn count_hole(&mut self, x: f64, y: f64, add: bool) {
        if self.hole_reach <= 0.0 {
            return;
        }
        let r = self.hole_reach;
        let ((x0, y0), (x1, y1)) = (self.node_near(x - r, y - r), self.node_near(x + r, y + r));
        for ny in y0..=y1 {
            for nx in x0..=x1 {
                if (self.wx(nx) - x).hypot(self.wy(ny) - y) < r {
                    let c = &mut self.holes[ny * self.w + nx];
                    *c = if add { c.saturating_add(1) } else { c.saturating_sub(1) };
                }
            }
        }
    }

    /// The live routed vias of other nets whose middle is nearer than `hole_reach` to a node: (job, net).
    pub fn holes_near(&self, y: usize, x: usize, net: u16, out: &mut Vec<(u32, u16)>) {
        let (px, py) = (self.wx(x), self.wy(y));
        for &i in &self.buckets[(y >> BSHIFT) * self.bw + (x >> BSHIFT)] {
            let o = &self.objs[i as usize];
            if o.alive && o.kind == Kind::Via && o.net != net && (o.ax - px).hypot(o.ay - py) < self.hole_reach && !out.contains(&(o.job, o.net)) {
                out.push((o.job, o.net));
            }
        }
    }

    pub fn add_obj(&mut self, o: DynObj) -> u32 {
        let id = self.objs.len();
        if o.kind == Kind::Via {
            self.count_hole(o.ax, o.ay, true);
        }
        let rng = self.obj_range(&o);
        let layers = self.layers_of(o.layer);
        self.objs.push(o);
        if let Some((x0, y0, x1, y1)) = rng {
            for l in layers {
                self.stamp_obj(id, l, (x0, y0, x1, y1));
                for by in (y0 >> BSHIFT)..=(y1 >> BSHIFT) {
                    for bx in (x0 >> BSHIFT)..=(x1 >> BSHIFT) {
                        self.buckets[(l * self.bh + by) * self.bw + bx].push(id as u32);
                    }
                }
            }
        }
        id as u32
    }

    /// Lock or unlock copper: locked copper is never lifted.
    pub fn set_locked(&mut self, ids: &[u32], locked: bool) {
        for &id in ids {
            self.objs[id as usize].locked = locked;
        }
    }

    /// Lift copper: the blocks it reached are wiped and rebuilt from the copper that stays. Locked
    /// copper is refused: it stays, and the number refused is returned.
    pub fn remove_objs(&mut self, ids: &[u32]) -> usize {
        let mut dirty: Vec<usize> = Vec::new();
        let mut refused = 0;
        for &id in ids {
            let id = id as usize;
            if !self.objs[id].alive {
                continue;
            }
            if self.objs[id].locked {
                refused += 1;
                continue;
            }
            self.objs[id].alive = false;
            if self.objs[id].kind == Kind::Via {
                self.count_hole(self.objs[id].ax, self.objs[id].ay, false);
            }
            let Some((x0, y0, x1, y1)) = self.obj_range(&self.objs[id]) else { continue };
            for l in self.layers_of(self.objs[id].layer) {
                for by in (y0 >> BSHIFT)..=(y1 >> BSHIFT) {
                    for bx in (x0 >> BSHIFT)..=(x1 >> BSHIFT) {
                        let b = (l * self.bh + by) * self.bw + bx;
                        if !self.dirty_mark[b] {
                            self.dirty_mark[b] = true;
                            dirty.push(b);
                        }
                    }
                }
            }
        }
        for b in dirty {
            self.dirty_mark[b] = false;
            let l = b / (self.bw * self.bh);
            let by = (b / self.bw) % self.bh;
            let bx = b % self.bw;
            let x0 = bx << BSHIFT;
            let y0 = by << BSHIFT;
            let x1 = (x0 + (1 << BSHIFT) - 1).min(self.w - 1);
            let y1 = (y0 + (1 << BSHIFT) - 1).min(self.h - 1);
            if x0 >= self.w || y0 >= self.h {
                continue;
            }
            for y in y0..=y1 {
                let row = (l * self.h + y) * self.w;
                for c in &mut self.cells[row + x0..=row + x1] {
                    c.dd1 = FAR;
                    c.dd2 = FAR;
                    c.dn1 = 0;
                }
                if self.pk != 0 {
                    for c in &mut self.pcells[(row + x0) * self.pk..(row + x1 + 1) * self.pk] {
                        c.dd1 = FAR;
                        c.dd2 = FAR;
                        c.dn1 = 0;
                    }
                }
            }
            let mut list = std::mem::take(&mut self.buckets[b]);
            list.retain(|&i| self.objs[i as usize].alive);
            for &i in &list {
                self.stamp_obj(i as usize, l, (x0, y0, x1, y1));
            }
            self.buckets[b] = list;
        }
        refused
    }

    /// Every piece of live routed copper on layer l that may lie within the field's reach of the straight
    /// piece a-b (a piece that reaches further than a block is given more than once).
    pub fn each_near(&self, l: usize, a: (f64, f64), b: (f64, f64), mut f: impl FnMut(&DynObj)) {
        let ((x0, y0), (x1, y1)) = (self.node_near(a.0.min(b.0), a.1.min(b.1)), self.node_near(a.0.max(b.0), a.1.max(b.1)));
        for by in (y0 >> BSHIFT)..=(y1 >> BSHIFT) {
            for bx in (x0 >> BSHIFT)..=(x1 >> BSHIFT) {
                for &i in &self.buckets[(l * self.bh + by) * self.bw + bx] {
                    let o = &self.objs[i as usize];
                    if o.alive {
                        f(o);
                    }
                }
            }
        }
    }

    /// The live routed copper of other nets within `reach` mm of a node on layer l: (job, net) pairs.
    pub fn foreign_near(&self, l: usize, y: usize, x: usize, net: u16, reach: f64, out: &mut Vec<(u32, u16)>) {
        self.foreign_near_by(l, y, x, net, reach, |_| 0.0, out)
    }

    /// The same, where the net keeps further from some nets' copper than the field holds: `beyond(net
    /// of the copper)` mm further (`route::pairs`; within what that copper's layer records).
    #[allow(clippy::too_many_arguments)]
    pub fn foreign_near_by(&self, l: usize, y: usize, x: usize, net: u16, reach: f64, beyond: impl Fn(u16) -> f64, out: &mut Vec<(u32, u16)>) {
        let b = (l * self.bh + (y >> BSHIFT)) * self.bw + (x >> BSHIFT);
        let (px, py) = (self.wx(x), self.wy(y));
        for &i in &self.buckets[b] {
            let o = &self.objs[i as usize];
            if !o.alive || o.net == net {
                continue;
            }
            let d = seg_dist2(px, py, o.ax, o.ay, o.bx, o.by).sqrt() - o.r;
            if d < reach + beyond(o.net) && !out.contains(&(o.job, o.net)) {
                out.push((o.job, o.net));
            }
        }
    }

    /// The static clearance left for a net that reads layers: `d`, what the cell leaves it, or less
    /// where copper in a layer is nearer once what the net is asked more of it is taken off. `foes`: the
    /// layers the net reads, each with what it is asked more there, in ticks, and whose the net is
    /// there: the net itself in a layer of copper, the areas that let it through in one of areas.
    #[inline]
    pub fn pair_s(&self, ci: usize, foes: &[(u16, Dist, u16)], mut d: Dist) -> Dist {
        for &(k, more, me) in foes {
            let c = &self.pcells[ci * self.pk + k as usize];
            let v = if c.sn1 == me { c.sd2 } else { c.sd1 };
            if v != FAR {
                d = d.min(v.saturating_sub(more));
            }
        }
        d
    }

    /// The dynamic clearance left for a net that reads layers (`pair_s`).
    #[inline]
    pub fn pair_d(&self, ci: usize, foes: &[(u16, Dist, u16)], mut d: Dist) -> Dist {
        for &(k, more, me) in foes {
            let c = &self.pcells[ci * self.pk + k as usize];
            let v = if c.dn1 == me { c.dd2 } else { c.dd1 };
            if v != FAR {
                d = d.min(v.saturating_sub(more));
            }
        }
        d
    }

    /// The net whose fixed copper leaves a net less than `t` in one of its layers, where one does; 0,
    /// what has no net, where it is an area.
    pub fn pair_by(&self, ci: usize, foes: &[(u16, Dist, u16)], t: Dist) -> Option<u16> {
        foes.iter().find_map(|&(k, more, me)| {
            let c = &self.pcells[ci * self.pk + k as usize];
            (c.sn1 != me && c.sd1 != FAR && c.sd1.saturating_sub(more) < t).then_some(if self.p_areas[k as usize] { 0 } else { c.sn1 })
        })
    }

    /// Is the routed copper that leaves the net less than `t` in one of its layers that of a net of
    /// `shun`? (As a cell tells it: by the nearest copper there, where that is not the net's own.)
    #[inline]
    pub fn pair_shun(&self, ci: usize, foes: &[(u16, Dist, u16)], t: Dist, shun: &[u16]) -> bool {
        foes.iter().any(|&(k, more, me)| {
            let c = &self.pcells[ci * self.pk + k as usize];
            c.dn1 != me && c.dd1 != FAR && c.dd1.saturating_sub(more) < t && shun.contains(&c.dn1)
        })
    }
}

/// Static clearance left for net `net` at a cell, in ticks.
#[inline(always)]
pub fn sdist(c: &Cell, net: u16) -> Dist {
    if c.sn1 == net {
        c.sd2
    } else {
        c.sd1
    }
}

/// Dynamic clearance left for net `net` at a cell, in ticks.
#[inline(always)]
pub fn ddist(c: &Cell, net: u16) -> Dist {
    if c.dn1 == net {
        c.dd2
    } else {
        c.dd1
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn track(net: u16, job: u32, y: f64, locked: bool) -> DynObj {
        DynObj { kind: Kind::Track, net, job, locked, layer: 0, ax: 1.0, ay: y, bx: 4.0, by: y, r: 0.1, alive: true }
    }

    #[test]
    fn one_objects_distances_are_given_at_the_cells_it_reaches_and_no_others() {
        // two tracks of one net 2 mm apart: the cells one of them is told of are its own, at the
        // distance the field holds there, and none of them lies on the other
        let mut f = Field::new(0.0, 0.0, 5.0, 5.0, 0.1, 2, 0.5, (0.0, 0.0));
        let a = f.add_obj(track(1, 0, 1.0, false));
        f.add_obj(track(1, 1, 3.0, true));
        let mut got: Vec<(usize, Dist)> = Vec::new();
        f.obj_cells(a, 0.0, |ci, d| got.push((ci, d)));
        let at = |x: f64, y: f64| f.idx(0, f.node_near(x, y).1, f.node_near(x, y).0);
        assert!(got.contains(&(at(2.0, 1.0), 0)), "on the track");
        assert!(got.iter().any(|&(ci, d)| ci == at(2.0, 1.3) && d == f.cells[ci].dd1 && d > 0), "beside it, as the field has it");
        assert!(!got.iter().any(|&(ci, _)| ci == at(2.0, 3.0)), "the other track's cells are not its own");
        assert!(got.iter().all(|&(ci, _)| ci < f.w * f.h), "a track is on its own layer");
    }

    #[test]
    fn lifting_takes_copper_out_of_the_field_and_refuses_locked_copper() {
        let mut f = Field::new(0.0, 0.0, 5.0, 5.0, 0.1, 2, 0.5, (0.0, 0.0));
        let free = f.add_obj(track(1, 0, 1.0, false));
        let held = f.add_obj(track(2, 1, 3.0, true));
        let (on_free, on_held) = (f.idx(0, f.node_near(2.0, 1.0).1, f.node_near(2.0, 1.0).0), f.idx(0, f.node_near(2.0, 3.0).1, f.node_near(2.0, 3.0).0));
        assert_eq!((f.cells[on_free].dd1, f.cells[on_free].dn1), (0, 1));
        assert_eq!((f.cells[on_held].dd1, f.cells[on_held].dn1), (0, 2));
        // both asked for: the free one goes, the locked one is refused and still reads as copper
        assert_eq!(f.remove_objs(&[free, held]), 1);
        assert!(!f.objs[free as usize].alive && f.objs[held as usize].alive);
        assert_eq!(f.cells[on_free].dd1, FAR);
        assert_eq!((f.cells[on_held].dd1, f.cells[on_held].dn1), (0, 2));
        // unlocked, it lifts like any other
        f.set_locked(&[held], false);
        assert_eq!(f.remove_objs(&[held]), 0);
        assert_eq!(f.cells[on_held].dd1, FAR);
    }

    /// (a count of ticks, to the tick the rounding of a sum leaves open)
    fn near(got: Dist, want: Dist) -> bool {
        (got as i32 - want as i32).abs() <= 1
    }

    /// An area is in its layer and nowhere else. Two areas on the front, 1 mm apart, each recorded as a
    /// keep-out is (0.2 mm less than its distance is left, less a micron): the first as nobody's, the
    /// second as the nets of id 1's. A net of no area reads the nearer of the two; a net of id 1 reads
    /// past the second to the first; a net that does not read the layer has neither.
    #[test]
    fn an_area_is_in_its_layer_alone_and_the_nets_it_lets_through_read_past_it() {
        let mut f = Field::new(0.0, 0.0, 6.0, 6.0, 0.1, 2, 0.5, (0.0, 0.0));
        f.set_pairs(vec![NO_LAYER; 4], vec![0.5], vec![0.0; 4], vec![true]);
        let at = |f: &Field, l: usize, x: f64, y: f64| f.idx(l, f.node_near(x, y).1, f.node_near(x, y).0);
        let sq = |x0: f64, x1: f64| Shape::Poly { pts: vec![(x0, 2.0), (x1, 2.0), (x1, 4.0), (x0, 4.0)], r: 0.0 };
        f.stamp_area(&sq(1.0, 2.0), 1, 0, 0, -0.2 + 0.001);
        f.stamp_area(&sq(3.0, 4.0), 1, 0, 1, -0.2 + 0.001);
        assert!(f.cells.iter().all(|c| c.sd1 == FAR && c.sn1 == 0), "the field itself has neither");
        const NONE: u16 = u16::MAX;
        let read = |f: &Field, ci: usize, me: u16| f.pair_s(ci, &[(0, 0, me)], FAR);
        // in the first every net is left what a keep-out leaves in it, the clearance it does not ask
        // less a micron, under what any track needs; in the second, a net it does not let through
        let (in1, in2) = (at(&f, 0, 1.5, 3.0), at(&f, 0, 3.5, 3.0));
        assert_eq!((read(&f, in1, NONE), read(&f, in1, 1), read(&f, in2, NONE)), (19, 19, 19));
        assert_eq!(read(&f, in2, 1), FAR, "the first is 1.5 mm off, past what the layer holds");
        // 0.1 mm outside the second, toward the first (0.9 mm off)
        let by2 = at(&f, 0, 2.9, 3.0);
        assert!(near(read(&f, by2, NONE), 30) && read(&f, by2, 1) == FAR, "{}", read(&f, by2, NONE));
        // 0.2 mm outside the first: 0.4 mm are left every net, the second being 0.8 mm off
        let by1 = at(&f, 0, 2.2, 3.0);
        assert!(near(read(&f, by1, NONE), 40) && near(read(&f, by1, 1), 40));
        // on the back, and for a net that reads no layer: nothing
        assert_eq!((read(&f, at(&f, 1, 1.5, 3.0), NONE), f.pair_s(in1, &[], FAR)), (FAR, FAR));
        // what leaves a net too little is said as what has no net, and not said of a net it lets through
        assert_eq!((f.pair_by(in2, &[(0, 0, NONE)], 30), f.pair_by(in2, &[(0, 0, 1)], 30), f.pair_by(by1, &[(0, 0, 1)], 50)), (Some(0), None, Some(0)));
        // nothing routed is ever in it
        assert_eq!(f.pair_d(in1, &[(0, 0, NONE)], FAR), FAR);
        // two areas 0.4 mm apart, the second recorded the nearer to a node between them (0.1 mm off; the
        // first 0.3 mm): a net of the second's id reads past it to the first
        let mut g = Field::new(0.0, 0.0, 6.0, 6.0, 0.1, 2, 0.5, (0.0, 0.0));
        g.set_pairs(vec![NO_LAYER; 4], vec![0.5], vec![0.0; 4], vec![true]);
        g.stamp_area(&sq(1.0, 2.0), 1, 0, 0, -0.2 + 0.001);
        g.stamp_area(&sq(2.4, 3.4), 1, 0, 1, -0.2 + 0.001);
        let mid = at(&g, 0, 2.3, 3.0);
        assert!(near(read(&g, mid, NONE), 30) && near(read(&g, mid, 1), 50), "{} {}", read(&g, mid, NONE), read(&g, mid, 1));
    }

    #[test]
    fn a_layer_holds_a_nets_copper_as_it_is_further_out_than_the_field() {
        // the field records copper to 0.5 mm; net 2's copper has a layer, which records it to 1 mm; a
        // routed piece of net 2 stands 0.1 mm wider in the field than its copper is
        let mut f = Field::new(0.0, 0.0, 6.0, 6.0, 0.1, 2, 0.5, (0.0, 0.0));
        f.set_pairs(vec![NO_LAYER, NO_LAYER, 0, NO_LAYER], vec![1.0], vec![0.0, 0.0, 0.1, 0.0], vec![false]);
        let at = |f: &Field, x: f64, y: f64| f.idx(0, f.node_near(x, y).1, f.node_near(x, y).0);
        // a pad of net 2 that asks 0.1 mm more than the board: nearer by that in the cell, as it is in
        // the layer
        f.stamp_static(&Shape::Circle { x: 3.0, y: 4.0, r: 0.5 }, 1, 2, 0.1, Kind::Pad);
        let (c3, c8, c12) = (at(&f, 3.8, 4.0), at(&f, 4.3, 4.0), at(&f, 4.7, 4.0));
        assert!(near(f.cells[c3].sd1, 20) && near(f.pcells[c3].sd1, 30) && f.pcells[c3].sn1 == 2);
        assert!(f.cells[c8].sd1 == FAR && near(f.pcells[c8].sd1, 80), "past the field's reach, within the layer's");
        assert!(f.cells[c12].sd1 == FAR && f.pcells[c12].sd1 == FAR, "past both");
        assert_eq!(f.pcells[f.idx(1, f.node_near(3.8, 4.0).1, f.node_near(3.8, 4.0).0)].sd1, FAR, "on the pad's layer only");
        // what is not copper of the net, and the copper of a net that has no layer, are in none
        f.stamp_static(&Shape::Circle { x: 1.0, y: 4.0, r: 0.2 }, 1, 2, 0.0, Kind::Hole);
        f.stamp_static(&Shape::Circle { x: 1.0, y: 5.0, r: 0.2 }, 1, 1, 0.0, Kind::Pad);
        assert!(f.cells[at(&f, 1.4, 4.0)].sd1 != FAR && f.pcells[at(&f, 1.4, 4.0)].sd1 == FAR);
        assert!(f.cells[at(&f, 1.4, 5.0)].sd1 != FAR && f.pcells[at(&f, 1.4, 5.0)].sd1 == FAR);
        // a net that is asked 0.6 mm more of net 2's copper reads the layer less that; net 2 itself reads
        // past its own
        assert!(near(f.pair_s(c8, &[(0, 60, 3)], sdist(&f.cells[c8], 3)), 20));
        assert_eq!(f.pair_s(c8, &[(0, 60, 2)], sdist(&f.cells[c8], 2)), FAR);
        assert_eq!(f.pair_s(c8, &[], sdist(&f.cells[c8], 3)), FAR, "a net that reads no layer has the cell's");
        // whose fixed copper leaves such a net too little: net 2's; and nobody's leaves net 2 itself any less
        assert_eq!(f.pair_by(c8, &[(0, 60, 3)], 30), Some(2));
        assert_eq!(f.pair_by(c8, &[(0, 60, 3)], 15), None, "20 ticks are left it there");
        assert_eq!(f.pair_by(c8, &[(0, 60, 2)], 30), None, "the net's own copper");
        assert_eq!(f.pair_by(c12, &[(0, 60, 3)], 30), None, "past the layer's reach");
        // a routed track of net 2, 0.2 mm wide, 0.1 mm wider in the field
        let t = f.add_obj(DynObj { kind: Kind::Track, net: 2, job: 7, locked: false, layer: 0, ax: 1.0, ay: 1.0, bx: 4.0, by: 1.0, r: 0.2, alive: true });
        let (d4, d9) = (at(&f, 2.0, 1.4), at(&f, 2.0, 1.9));
        assert!(near(f.cells[d4].dd1, 20) && near(f.pcells[d4].dd1, 30) && f.pcells[d4].dn1 == 2);
        assert!(f.cells[d9].dd1 == FAR && near(f.pcells[d9].dd1, 80));
        assert!(near(f.pair_d(d9, &[(0, 60, 3)], ddist(&f.cells[d9], 3)), 20));
        assert_eq!(f.pair_d(d9, &[(0, 60, 2)], ddist(&f.cells[d9], 2)), FAR, "net 2 itself reads past its own");
        assert!(f.pair_shun(d9, &[(0, 60, 3)], 30, &[2]) && !f.pair_shun(d9, &[(0, 60, 3)], 10, &[2]) && !f.pair_shun(d9, &[(0, 60, 3)], 30, &[1]));
        // who is too near a node: nobody as the field holds it, the track for a net that keeps 0.5 mm more
        let (x, y) = f.node_near(2.0, 1.9);
        let mut hit = Vec::new();
        f.foreign_near(0, y, x, 3, 0.3, &mut hit);
        assert!(hit.is_empty());
        f.foreign_near_by(0, y, x, 3, 0.3, |of| if of == 2 { 0.5 } else { 0.0 }, &mut hit);
        assert_eq!(hit, [(7, 2)]);
        // and its cells as such a net reads them
        let mut got: Vec<(usize, Dist)> = Vec::new();
        f.obj_cells(t, 0.0, |ci, d| got.push((ci, d)));
        assert!(!got.iter().any(|&(ci, _)| ci == d9));
        got.clear();
        f.obj_cells(t, 0.5, |ci, d| got.push((ci, d)));
        assert!(got.iter().any(|&(ci, d)| ci == d9 && near(d, 20)));
        // lifted, it leaves the layer as it leaves the field; the pad stays in both
        assert_eq!(f.remove_objs(&[t]), 0);
        assert!(f.cells[d4].dd1 == FAR && f.pcells[d4].dd1 == FAR && f.pcells[d9].dd1 == FAR && f.pcells[d9].dn1 == 0);
        assert!(near(f.pcells[c3].sd1, 30));
        // a second track beside the place of the first is found again where the first was lifted
        let a = f.add_obj(DynObj { kind: Kind::Track, net: 2, job: 8, locked: false, layer: 0, ax: 1.0, ay: 1.0, bx: 4.0, by: 1.0, r: 0.2, alive: true });
        let b = f.add_obj(DynObj { kind: Kind::Track, net: 2, job: 9, locked: false, layer: 0, ax: 1.0, ay: 2.4, bx: 4.0, by: 2.4, r: 0.2, alive: true });
        assert!(near(f.pcells[d9].dd1, 40), "the nearer of the two: {}", f.pcells[d9].dd1);
        f.remove_objs(&[b]);
        assert!(near(f.pcells[d9].dd1, 80), "the one that stays, laid again: {}", f.pcells[d9].dd1);
        f.remove_objs(&[a]);
        assert_eq!(f.pcells[d9].dd1, FAR);
    }
}
