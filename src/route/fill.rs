//! The pour model: where a pour's copper will stand once KiCad has filled it round the copper there is,
//! and which pads of its net that copper joins.
//!
//! A model, kept on the safe side: where it is in doubt whether copper stands, it says none does (the
//! net then gets a track it may not have needed). A node is in the fill when a disc of half the pour's
//! least width fits there at the pour's clearance from everything of another net: the fill's spine. Two
//! spine nodes side by side are one piece of copper.

use super::{Router, Track};
use crate::field::{ddist, DynObj, Field, Kind, ALL_LAYERS, TICK};
use crate::geom::{hypot, Shape};
use crate::scene::{PathPiece, Zone, ZonePads};
use std::collections::HashMap;

/// The job that holds a plane net's relief tracks (`Router::make_relief_jobs`).
pub const RELIEF: super::JobKind = super::JobKind { name: "relief", pass: "route", route: Router::route_relief };

/// kept beyond every distance the fill needs, mm: the model errs toward no copper
const EPS: f64 = 0.03;

#[derive(Clone, Copy)]
enum Join {
    Solid,
    /// a thermal relief with this gap
    Spokes(f64),
}

/// What never changes about a net's pours.
pub(crate) struct PourBase {
    /// the layers the net has a pour on
    pub(crate) layers: Vec<usize>,
    /// per node, a bit: far enough from every fixed thing of another net
    open: Vec<u64>,
    /// per node, a bit: in the gap a thermal relief leaves round a pad of the net
    gap: Vec<u64>,
    /// per layer: the clearance the pour keeps from other nets' copper, and half its least width
    clr: Vec<f64>,
    half: Vec<f64>,
    /// per pad of the net, in the net's order: the layers a pour joins it on, and how
    joins: Vec<Vec<(usize, Join)>>,
}

/// A net's pours as they would be filled now.
pub(crate) struct Pour {
    /// per node: the piece of fill it is in (0: none)
    pub comp: Vec<u32>,
    /// the nodes of each piece
    pub cells: Vec<Vec<u32>>,
    /// per piece, and per pad of the net (in the net's order): its group. Pads and pieces in one group
    /// are joined by the pour.
    pub comp_group: Vec<u32>,
    pub pad_group: Vec<u32>,
    /// every thermal relief: (the pad, in the net's order; the layer; its gap; the piece each of its
    /// spokes lands in)
    pub reliefs: Vec<(u32, u8, f64, Vec<u32>)>,
    /// every (pad, piece) the pour joins
    pub joined: Vec<(u32, u32)>,
}

#[inline]
fn get(b: &[u64], i: usize) -> bool {
    b[i >> 6] & (1 << (i & 63)) != 0
}
#[inline]
pub(crate) fn set(b: &mut [u64], i: usize) {
    b[i >> 6] |= 1 << (i & 63);
}
#[inline]
fn unset(b: &mut [u64], i: usize) {
    b[i >> 6] &= !(1 << (i & 63));
}

/// Every node inside a polygon, a row at a time.
pub(crate) fn scan(f: &Field, pts: &[(f64, f64)], mut each: impl FnMut(usize, usize, usize)) {
    let (mut lo, mut hi) = (f64::MAX, f64::MIN);
    for p in pts {
        lo = lo.min(p.1);
        hi = hi.max(p.1);
    }
    let ya = ((lo - f.y0) / f.pitch).ceil().max(0.0) as usize;
    let yb = ((hi - f.y0) / f.pitch).floor().min((f.h - 1) as f64);
    if yb < 0.0 {
        return;
    }
    let mut xs: Vec<f64> = Vec::new();
    for y in ya..=yb as usize {
        let py = f.wy(y);
        xs.clear();
        let mut j = pts.len() - 1;
        for i in 0..pts.len() {
            let ((xi, yi), (xj, yj)) = (pts[i], pts[j]);
            if (yi > py) != (yj > py) {
                xs.push((xj - xi) * (py - yi) / (yj - yi) + xi);
            }
            j = i;
        }
        xs.sort_by(|a, b| a.partial_cmp(b).unwrap());
        for pair in xs.chunks(2) {
            if pair.len() < 2 {
                break;
            }
            let xa = ((pair[0] - f.x0) / f.pitch).ceil().max(0.0);
            let xb = ((pair[1] - f.x0) / f.pitch).floor().min((f.w - 1) as f64);
            if xa <= xb {
                each(y, xa as usize, xb as usize);
            }
        }
    }
}

/// Every node nearer a shape than `need`.
fn near(f: &Field, shape: &Shape, need: f64, mut each: impl FnMut(usize)) {
    let (bx0, by0, bx1, by1) = shape.bbox();
    let Some((x0, y0, x1, y1)) = f.range(bx0 - need, by0 - need, bx1 + need, by1 + need) else { return };
    for y in y0..=y1 {
        let py = f.wy(y);
        for x in x0..=x1 {
            if shape.dist(f.wx(x), py) < need {
                each(y * f.w + x);
            }
        }
    }
}

/// Every node nearer a closed line than `need`.
fn ring(f: &Field, pts: &[(f64, f64)], need: f64, mut each: impl FnMut(usize)) {
    for k in 0..pts.len() {
        let (a, b) = (pts[k], pts[(k + 1) % pts.len()]);
        near(f, &Shape::Capsule { ax: a.0, ay: a.1, bx: b.0, by: b.1, r: 0.0 }, need, &mut each);
    }
}

/// Where the four spokes of a pad's thermal relief end, as KiCad builds them: from the middle of the pad's
/// shape, at `angle` (degrees) in the pad's own frame, out to its box grown by `grow`. Each end with the
/// unit vector the spoke runs along.
fn spoke_ends(shape: &Shape, angle: f64, grow: f64) -> Vec<((f64, f64), (f64, f64))> {
    // the pad's frame: its middle, its x axis, its half sizes; and whether it is round
    let (c, u, hx, hy, round) = match shape {
        Shape::Circle { x, y, r } => ((*x, *y), (1.0, 0.0), *r, *r, true),
        Shape::Capsule { ax, ay, bx, by, r } => {
            let d = hypot(bx - ax, by - ay);
            if d < 1e-9 {
                ((*ax, *ay), (1.0, 0.0), *r, *r, true)
            } else {
                (((ax + bx) / 2.0, (ay + by) / 2.0), ((bx - ax) / d, (by - ay) / d), d / 2.0 + r, *r, false)
            }
        }
        Shape::Poly { pts, r } => {
            let side = if pts.len() == 4 { hypot(pts[1].0 - pts[0].0, pts[1].1 - pts[0].1) } else { 0.0 };
            if side > 1e-9 {
                let c = (pts.iter().map(|p| p.0).sum::<f64>() / 4.0, pts.iter().map(|p| p.1).sum::<f64>() / 4.0);
                (c, ((pts[1].0 - pts[0].0) / side, (pts[1].1 - pts[0].1) / side), side / 2.0 + r, hypot(pts[2].0 - pts[1].0, pts[2].1 - pts[1].1) / 2.0 + r, false)
            } else {
                let (x0, y0, x1, y1) = shape.bbox();
                (((x0 + x1) / 2.0, (y0 + y1) / 2.0), (1.0, 0.0), (x1 - x0) / 2.0, (y1 - y0) / 2.0, false)
            }
        }
    };
    let (hx, hy) = (hx + grow, hy + grow);
    (0..4)
        .map(|k| {
            let a = (angle + 90.0 * k as f64).to_radians();
            let (dx, dy) = (a.cos(), a.sin());
            // to the side of the box the spoke meets first; a round pad's spokes are all one length
            let t = if round {
                hx
            } else if dx.abs() < 1e-9 {
                hy
            } else if dy.abs() < 1e-9 {
                hx
            } else {
                (hx / dx.abs()).min(hy / dy.abs())
            };
            let (px, py) = (dx * t, dy * t);
            ((c.0 + px * u.0 - py * u.1, c.1 + px * u.1 + py * u.0), (dx * u.0 - dy * u.1, dx * u.1 + dy * u.0))
        })
        .collect()
}

/// The nodes where a relief's spoke that ends at `end` and runs along `dir` may meet the fill: from its
/// end outward. `each` is given each in turn until it says true.
fn spoke_lands(f: &Field, end: (f64, f64), dir: (f64, f64), mut each: impl FnMut(usize, usize) -> bool) {
    let mut t = 0.0;
    while t <= 3.0 * f.pitch {
        let (x, y) = f.node_near(end.0 + dir.0 * t, end.1 + dir.1 * t);
        if each(x, y) {
            return;
        }
        t += f.pitch / 2.0;
    }
}

impl Router {
    /// The pours of a net that the board fills again round new copper: not a plane (the drops' business),
    /// not a shape drawn in copper.
    fn pour_zones(&self, net: u16) -> Vec<&Zone> {
        self.sc.copper.zones.iter().filter(|z| z.net == net && z.outline.len() >= 3 && !(z.locked && z.min_width == Some(0.0)) && (self.routable.contains(&z.layer) || self.cfg.closed.contains(&self.sc.layers[z.layer]))).collect()
    }

    /// The zones of a net that has a plane: the one that draws the plane, on its own layer, which is
    /// closed to tracks, and the net's pours on the other layers. What the net joins by is the drops'
    /// business; how these meet the net's pads (a relief's spokes, and whether other nets' copper has
    /// left enough of them) is modelled like a pour's (`relieve`).
    fn plane_zones(&self, net: u16) -> Vec<&Zone> {
        if self.sc.nets[net as usize].plane.is_none() {
            return Vec::new();
        }
        self.sc.copper.zones.iter().filter(|z| z.net == net && z.outline.len() >= 3 && !(z.locked && z.min_width == Some(0.0))).collect()
    }

    /// What never changes about a net's pours; None for a net without one.
    pub(crate) fn pour_base(&self, net: u16) -> Option<PourBase> {
        self.base_of(net, self.pour_zones(net))
    }

    /// A net's pours as they would be filled now, for a caller that comes before the route has them
    /// (`Router::pours`); None for a net without one.
    pub(crate) fn pour_now(&self, net: u16) -> Option<Pour> {
        self.pour_base(net).map(|base| self.filled(&base, net, None))
    }

    /// What never changes about the fill of a net's plane; None for a net with no plane a zone draws.
    pub(crate) fn plane_base(&self, net: u16) -> Option<PourBase> {
        self.base_of(net, self.plane_zones(net))
    }

    fn base_of(&self, net: u16, zones: Vec<&Zone>) -> Option<PourBase> {
        if zones.is_empty() || net == 0 {
            return None;
        }
        let f = &self.f;
        let (w, per, nl) = (f.w, f.w * f.h, f.nl);
        let mut open = vec![0u64; per * nl / 64 + 1];
        let mut gap = vec![0u64; per * nl / 64 + 1];
        let (mut clr, mut half) = (vec![0.0f64; nl], vec![0.0f64; nl]);
        let mut layers: Vec<usize> = Vec::new();
        let board = self.sc.rules.clearance;
        let pads: Vec<usize> = self.sc.nets[net as usize].pads.clone();
        let mut joins: Vec<Vec<(usize, Join)>> = vec![Vec::new(); pads.len()];
        for z in &zones {
            let l = z.layer;
            let zc = z.clearance.unwrap_or(0.0).max(self.net_clr(net));
            let hw = z.min_width.unwrap_or(0.25) / 2.0;
            clr[l] = clr[l].max(zc);
            half[l] = half[l].max(hw);
            if !layers.contains(&l) {
                layers.push(l);
            }
            // inside its outline, half its least width from the line itself
            let mut zb = vec![0u64; per / 64 + 1];
            scan(f, &z.outline, |y, xa, xb| {
                for x in xa..=xb {
                    set(&mut zb, y * w + x);
                }
            });
            // (where another pour of the net on the layer laps over the line, the two fills are one copper:
            // a node stays when the disc round it lies in the two together)
            let mates: Vec<&&Zone> = zones.iter().filter(|o| o.layer == l && !std::ptr::eq(**o, *z)).collect();
            let within = |o: &Zone, x: f64, y: f64| Shape::Poly { pts: o.outline.clone(), r: 0.0 }.dist(x, y) == 0.0 && !o.holes.iter().any(|h| h.len() >= 3 && Shape::Poly { pts: h.clone(), r: 0.0 }.dist(x, y) == 0.0);
            ring(f, &z.outline, hw + EPS, |i| {
                let (x, y) = (f.wx(i % w), f.wy(i / w));
                let r = hw + 2.0 * EPS;
                let lapped = !mates.is_empty()
                    && mates.iter().any(|o| within(o, x, y))
                    && (0..8).all(|k| {
                        let t = k as f64 * std::f64::consts::FRAC_PI_4;
                        let (qx, qy) = (x + r * t.cos(), y + r * t.sin());
                        within(z, qx, qy) || mates.iter().any(|o| within(o, qx, qy))
                    });
                if !lapped {
                    unset(&mut zb, i);
                }
            });
            // not in its holes, in an area that keeps pours out, or in another net's pour that goes first
            let cut = |pts: &[(f64, f64)], need: f64, zb: &mut Vec<u64>| {
                scan(f, pts, |y, xa, xb| {
                    for x in xa..=xb {
                        unset(zb, y * w + x);
                    }
                });
                ring(f, pts, need, |i| unset(zb, i));
            };
            for h in &z.holes {
                if h.len() >= 3 {
                    cut(h, hw + EPS, &mut zb);
                }
            }
            for k in &self.sc.keepouts {
                if k.forbid.zones && k.layers.contains(&l) && k.poly.len() >= 3 {
                    cut(&k.poly, hw + EPS, &mut zb);
                }
            }
            for o in &self.sc.copper.zones {
                if o.net != net && o.net != 0 && o.layer == l && o.priority > z.priority && o.outline.len() >= 3 && !(o.locked && o.min_width == Some(0.0)) {
                    cut(&o.outline, self.pour_keep(zc.max(o.clearance.unwrap_or(0.0)), net, o.net) + hw + EPS, &mut zb);
                }
            }
            // far enough from every fixed thing of another net: its copper by the pour's clearance, or by
            // what a rule between the two nets' classes asks where that is more; the edge and the holes by
            // their own
            for o in &self.statics.objs {
                if o.lmask & (1 << l) == 0 || o.kind == Kind::Keepout {
                    continue;
                }
                let copper = !matches!(o.kind, Kind::Edge | Kind::Hole);
                if o.net == net && (copper || o.net != 0) {
                    continue;
                }
                let need = if copper { self.pour_keep(zc.max(board + o.extra), net, o.net) } else { board + o.extra } + hw + EPS;
                near(f, &o.shape, need, |i| unset(&mut zb, i));
            }
            // how this zone joins the net's pads that stand in it
            for (i, &p) in pads.iter().enumerate() {
                let pad = &self.sc.pads[p];
                let on = if pad.tht { true } else { l == if pad.back { nl - 1 } else { 0 } };
                if !on || joins[i].iter().any(|&(ll, _)| ll == l) {
                    continue;
                }
                let inside = Shape::Poly { pts: z.outline.clone(), r: 0.0 }.dist(pad.x, pad.y) == 0.0 && !z.holes.iter().any(|h| h.len() >= 3 && Shape::Poly { pts: h.clone(), r: 0.0 }.dist(pad.x, pad.y) == 0.0);
                if !inside {
                    continue;
                }
                let thermal = match pad.pour.unwrap_or(z.pads) {
                    ZonePads::Solid => false,
                    ZonePads::Thermal => true,
                    ZonePads::ThermalTht => pad.tht,
                    ZonePads::None => {
                        // the pour keeps off the pad as off another net's
                        near(f, &pad.shape, zc.max(board + pad.clearance) + hw + EPS, |i| set(&mut gap, l * per + i));
                        continue;
                    }
                };
                if thermal {
                    let g = pad.thermal_gap.or(z.thermal_gap).unwrap_or(0.5);
                    near(f, &pad.shape, g + hw + EPS, |i| set(&mut gap, l * per + i));
                    // a spoke is no wider than the pad is across, and KiCad draws none narrower than the
                    // pour's least width: such a pad stands in its gap, joined to nothing
                    let across = match &pad.shape {
                        Shape::Circle { r, .. } | Shape::Capsule { r, .. } => 2.0 * r,
                        Shape::Poly { pts, r } if pts.len() == 4 => hypot(pts[1].0 - pts[0].0, pts[1].1 - pts[0].1).min(hypot(pts[2].0 - pts[1].0, pts[2].1 - pts[1].1)) + 2.0 * r,
                        s => {
                            let (x0, y0, x1, y1) = s.bbox();
                            (x1 - x0).min(y1 - y0)
                        }
                    };
                    if z.spoke_width.unwrap_or(0.5).min(across) + 1e-6 >= 2.0 * hw {
                        joins[i].push((l, Join::Spokes(g)));
                    }
                } else {
                    joins[i].push((l, Join::Solid));
                }
            }
            for i in 0..per {
                if get(&zb, i) {
                    set(&mut open, l * per + i);
                }
            }
        }
        Some(PourBase { layers, open, gap, clr, half, joins })
    }

    /// A net's pours as KiCad would fill them round the copper that stands now; None for a net without one.
    pub(crate) fn pour(&self, net: u16) -> Option<Pour> {
        self.pours.get(&net).map(|base| self.filled(base, net, None))
    }

    /// A net's plane as KiCad would fill it round the vias that stand now; None for a net without one.
    pub(crate) fn plane_fill(&self, net: u16) -> Option<Pour> {
        self.plane_bases.get(&net).map(|base| self.filled(base, net, None))
    }

    /// The fill round the copper that stands, and round `with` as well when it is given: a piece of
    /// copper that is not laid yet.
    fn filled(&self, base: &PourBase, net: u16, with: Option<&DynObj>) -> Pour {
        let f = &self.f;
        let (w, h, per) = (f.w, f.h, f.w * f.h);
        let mut open = base.open.clone();
        for o in f.objs.iter().chain(with) {
            if !o.alive || o.net == net {
                continue;
            }
            let real = o.r - self.more_clr(o.net);
            let shape = Shape::Capsule { ax: o.ax, ay: o.ay, bx: o.bx, by: o.by, r: 0.0 };
            for &l in &base.layers {
                if o.layer != ALL_LAYERS && o.layer as usize != l {
                    continue;
                }
                let need = real + self.pour_keep(base.clr[l].max(self.net_clr(o.net)), net, o.net) + base.half[l] + EPS;
                near(f, &shape, need, |i| unset(&mut open, l * per + i));
            }
        }
        let fill = |i: usize| get(&open, i) && !get(&base.gap, i);
        // the pieces
        let mut comp = vec![0u32; per * f.nl];
        let mut cells: Vec<Vec<u32>> = vec![Vec::new()];
        let mut stack: Vec<usize> = Vec::new();
        for &l in &base.layers {
            for i0 in l * per..(l + 1) * per {
                if comp[i0] != 0 || !fill(i0) {
                    continue;
                }
                let id = cells.len() as u32;
                let mut mine: Vec<u32> = Vec::new();
                comp[i0] = id;
                stack.push(i0);
                while let Some(i) = stack.pop() {
                    mine.push(i as u32);
                    let (x, y) = ((i - l * per) % w, (i - l * per) / w);
                    let mut go = |k: usize, stack: &mut Vec<usize>| {
                        if comp[k] == 0 && fill(k) {
                            comp[k] = id;
                            stack.push(k);
                        }
                    };
                    if x > 0 {
                        go(i - 1, &mut stack);
                    }
                    if x + 1 < w {
                        go(i + 1, &mut stack);
                    }
                    if y > 0 {
                        go(i - w, &mut stack);
                    }
                    if y + 1 < h {
                        go(i + w, &mut stack);
                    }
                }
                cells.push(mine);
            }
        }
        // pads and pieces into groups
        let pads = &self.sc.nets[net as usize].pads;
        let n = pads.len();
        let mut up: Vec<u32> = (0..(n + cells.len()) as u32).collect();
        fn find(up: &mut Vec<u32>, mut a: u32) -> u32 {
            while up[a as usize] != a {
                up[a as usize] = up[up[a as usize] as usize];
                a = up[a as usize];
            }
            a
        }
        let join = |up: &mut Vec<u32>, a: u32, b: u32| {
            let (ra, rb) = (find(up, a), find(up, b));
            if ra != rb {
                up[ra.max(rb) as usize] = ra.min(rb);
            }
        };
        let mut reliefs: Vec<(u32, u8, f64, Vec<u32>)> = Vec::new();
        let mut joined: Vec<(u32, u32)> = Vec::new();
        for (i, &p) in pads.iter().enumerate() {
            let pad = &self.sc.pads[p];
            for &(l, how) in &base.joins[i] {
                if let Join::Spokes(g) = how {
                    reliefs.push((i as u32, l as u8, g, Vec::new()));
                }
                match how {
                    Join::Solid => {
                        // the pour runs over the pad: any fill at the pad's copper is one with it
                        let mut hit: Vec<u32> = Vec::new();
                        near(f, &pad.shape, f.pitch * 0.75, |k| {
                            let c = comp[l * per + k];
                            if c != 0 && !hit.contains(&c) {
                                hit.push(c);
                            }
                        });
                        for c in hit {
                            join(&mut up, i as u32, n as u32 + c);
                            joined.push((i as u32, c));
                        }
                    }
                    Join::Spokes(g) => {
                        let angle = pad.spoke_angle.unwrap_or(90.0);
                        for ((ex, ey), (dx, dy)) in spoke_ends(&pad.shape, angle, g + base.half[l] + 0.005) {
                            // KiCad keeps a spoke whose end is in the fill; here the end must be clear of
                            // other nets on the four nodes round it, and the way to it from the pad too
                            let (x0, y0) = (((ex - f.x0) / f.pitch).floor(), ((ey - f.y0) / f.pitch).floor());
                            if x0 < 1.0 || y0 < 1.0 || x0 + 2.0 >= w as f64 || y0 + 2.0 >= h as f64 {
                                continue;
                            }
                            let (x0, y0) = (x0 as usize, y0 as usize);
                            let at = |x: usize, y: usize| l * per + y * w + x;
                            if ![at(x0, y0), at(x0 + 1, y0), at(x0, y0 + 1), at(x0 + 1, y0 + 1)].iter().all(|&k| get(&open, k)) {
                                continue;
                            }
                            let len = hypot(ex - pad.x, ey - pad.y);
                            let mut t = 0.0;
                            let mut clear = true;
                            while t < len {
                                let (px, py) = (ex - dx * t, ey - dy * t);
                                if pad.shape.dist(px, py) <= 0.0 {
                                    break;
                                }
                                let (x, y) = f.node_near(px, py);
                                clear &= get(&open, at(x, y));
                                t += f.pitch / 2.0;
                            }
                            if !clear {
                                continue;
                            }
                            // the fill the spoke runs into: the first there is from its end outward
                            spoke_lands(f, (ex, ey), (dx, dy), |x, y| {
                                let c = comp[at(x, y)];
                                if c != 0 {
                                    join(&mut up, i as u32, n as u32 + c);
                                    joined.push((i as u32, c));
                                    reliefs.last_mut().unwrap().3.push(c);
                                }
                                c != 0
                            });
                        }
                    }
                }
            }
        }
        let pad_group: Vec<u32> = (0..n as u32).map(|i| find(&mut up, i)).collect();
        let comp_group: Vec<u32> = (0..cells.len() as u32).map(|c| find(&mut up, n as u32 + c)).collect();
        Pour { comp, cells, comp_group, pad_group, reliefs, joined }
    }

    /// Does job j stand on fill that is no longer there: pads it took as joined by the pour that the pour
    /// no longer joins, or a track that ends in fill since cut off?
    pub(crate) fn pour_stale(&self, j: usize) -> bool {
        let job = &self.jobs[j];
        if (job.pour_pads.is_empty() && job.pour_ends.is_empty()) || !job.done {
            return false;
        }
        self.pour(job.net).map_or(false, |pm| self.stale_on(j, &pm))
    }

    /// `pour_stale`, for a job of the net whose pours, as they would be filled now, are `pm`: one fill
    /// answers for every job of the net.
    pub(crate) fn stale_on(&self, j: usize, pm: &Pour) -> bool {
        let job = &self.jobs[j];
        if (job.pour_pads.is_empty() && job.pour_ends.is_empty()) || !job.done {
            return false;
        }
        let mut now: HashMap<u32, u32> = HashMap::new();
        for (i, &old) in job.pour_pads.iter().enumerate() {
            if *now.entry(old).or_insert(pm.pad_group[i]) != pm.pad_group[i] {
                return true;
            }
        }
        // (an end leans on the piece it is in being one with what the piece was one with: the pads of its
        // group then, and the other ends in it, which is all there is where the pour touches no pad)
        if job.pour_ends.iter().any(|&(cell, old)| {
            let c = pm.comp[cell as usize];
            c == 0 || *now.entry(old).or_insert(pm.comp_group[c as usize]) != pm.comp_group[c as usize]
        }) {
            return true;
        }
        // (the net's own job has its pads' own jobs to answer for: each stands in a piece of fill the
        // net's job has, or the net is in two; and each way down it took as joining a pad stands yet)
        if job.pad.is_some() {
            return false;
        }
        let drops: Vec<&super::job::Job> = self.jobs.iter().filter(|d| d.net == job.net && d.pad.is_some() && d.done && d.kind.name == super::net::POUR_DROP.name).collect();
        job.pour_leans.iter().any(|cell| !drops.iter().any(|d| d.pour_ends.iter().any(|e| e.0 == *cell)))
            || drops.iter().any(|d| {
                d.pour_ends.iter().any(|&(cell, _)| {
                    let c = pm.comp[cell as usize];
                    c != 0 && !now.values().any(|&g| g == pm.comp_group[c as usize])
                })
            })
    }

    /// Is the via site marked: a via of the connection now looked for would leave another net's pour in two there?
    fn is_cut(&self, vi: usize) -> bool {
        self.cut.get(vi >> 6).map_or(false, |m| m & (1 << (vi & 63)) != 0)
    }

    /// A way found for one connection, before it is laid: would a via of it part what another net's
    /// pour joins? Then every via site round that one where a hole does as much is marked for the
    /// search (`search::Query::cut`), and true is returned: the way is looked for again.
    ///
    /// A pour's fill is its net's copper. A via of another net takes a hole out of it (the via, the
    /// clearance, half the pour's least width: what `filled` takes), and the fill goes round the hole:
    /// nothing is parted and the pour is none the worse. Where what the fill joined is joined no longer
    /// (pads of the net that stand over one piece of it, ends of the net's tracks in it), because the
    /// hole leaves fill on two sides of it and none round it or takes the fill an end of a track stands
    /// in, the via has gone through that net's copper as a track through a track does. So a marked site
    /// is another net's copper to the search: one that touches nothing (`Router::strict`: what follows
    /// the rounds, but for a try of `mend`) never takes it; every other sets it aside while it looks
    /// for a way clear of other nets' copper and takes it where that look ends without one (past its
    /// count of nodes, `Ask::hard` or `Ask::cap`, or with no ground left); one that weighs the two
    /// ways (`Ask::priced`: a net's link and a near pair's way, where the whole board is laid) takes
    /// it also where the clear way costs more; and a net laid first (`laid_first`) goes through it
    /// as through other copper, at no price. The pour's net is then laid again where it leans on fill
    /// that is gone (`pour_stale`): after the rounds, touching nothing.
    pub(crate) fn mark_cuts(&mut self, ask: &super::solve::Ask, path: &[(u8, u16, u16)]) -> bool {
        let net = ask.net;
        let mut nets: Vec<u16> = self.pours.keys().copied().filter(|&p| p != net).collect();
        if nets.is_empty() {
            return false;
        }
        nets.sort_unstable();
        let (w, h) = (self.f.w, self.f.h);
        let mut found: Vec<u32> = Vec::new();
        // (the ends of each pour's net's tracks in its fill, gathered when a via first asks)
        let mut ends: HashMap<u16, Vec<(usize, usize, usize)>> = HashMap::new();
        for k in 1..path.len() {
            let (a, b) = (path[k - 1], path[k]);
            // (a via: two nodes at one place on two layers; none is laid where the net goes through the board already)
            if a.0 == b.0 || ask.own_vias.contains(&(b.2, b.1)) {
                continue;
            }
            let (x, y) = (b.2 as usize, b.1 as usize);
            let vi = y * w + x;
            if self.is_cut(vi) || found.contains(&(vi as u32)) {
                continue;
            }
            // (the via that is laid there: a link that lays only the net's own via, `Ask::full`, lays it
            // whatever stands near)
            let r = if !ask.full && self.via_is_small(net, x, y) { self.via_r_s } else { self.kind(net).r };
            for &p in &nets {
                let base = &self.pours[&p];
                let ends = &ends.entry(p).or_insert_with(|| self.pour_end_nodes(p))[..];
                let Some((l, end)) = self.hole_parts(base, p, net, x, y, r, ends) else { continue };
                if self.hole_keeps(base, p, net, x, y, r, ends) {
                    continue;
                }
                // the sites round it where a hole does as much to this pour, as far as they go on from one
                // another: the neck the via stands in, the sites round the end
                let first = found.len();
                found.push(vi as u32);
                let mut seen: std::collections::HashSet<u32> = std::collections::HashSet::new();
                seen.insert(vi as u32);
                let mut at = first;
                while at < found.len() {
                    let (sx, sy) = ((found[at] as usize % w) as i64, (found[at] as usize / w) as i64);
                    at += 1;
                    for (dx, dy) in [(-1i64, -1i64), (0, -1), (1, -1), (-1, 0), (1, 0), (-1, 1), (0, 1), (1, 1)] {
                        let (nx, ny) = (sx + dx, sy + dy);
                        if nx < 0 || ny < 0 || nx >= w as i64 || ny >= h as i64 {
                            continue;
                        }
                        let ni = (ny as usize * w + nx as usize) as u32;
                        if seen.insert(ni) && !self.is_cut(ni as usize) && self.hole_parts(base, p, net, nx as usize, ny as usize, r, ends).is_some() {
                            found.push(ni);
                        }
                    }
                }
                if self.cfg.verbose {
                    let what = if end { "with no fill under the end of a track of its net" } else { "in two" };
                    eprintln!("  {}: a via at ({:.2}, {:.2}) would leave {}'s pour on {} {}: {} via sites there cost a clash, and the way is looked for again", ask.what, self.f.wx(x), self.f.wy(y), self.sc.nets[p as usize].name, self.sc.layers[l], what, found.len() - first);
                }
                break;
            }
        }
        if found.is_empty() {
            return false;
        }
        if self.cut.is_empty() {
            self.cut = vec![0u64; w * h / 64 + 1];
        }
        for vi in found {
            if !self.is_cut(vi as usize) {
                self.cut[vi as usize >> 6] |= 1 << (vi & 63);
                self.cut_sites.push(vi);
            }
        }
        true
    }

    /// The ends of net p's tracks in its pour's fill as the jobs have them (`Job::pour_ends`), as
    /// layer, x, y. Whether one stands is `end_stands`' to say.
    fn pour_end_nodes(&self, p: u16) -> Vec<(usize, usize, usize)> {
        let (w, per) = (self.f.w, self.f.w * self.f.h);
        self.jobs.iter().filter(|j| j.net == p && j.done).flat_map(|j| j.pour_ends.iter()).map(|e| (e.0 as usize / per, e.0 as usize % per % w, e.0 as usize % per / w)).collect()
    }

    /// Does the end of a track of net p at node (ex, ey) of layer l stand once a via of `net`, `r` in
    /// radius, stands at node (x, y): routed copper of p is on the end's node, and the via is clear of
    /// that copper?
    /// An end with no copper on it is none: no track ends there, and a hole beside it takes nothing
    /// from the net. A record (`Job::pour_ends`) can outlive its copper in two ways. A net's own job
    /// takes as its ends those of each pad's way down it leans on (`route_net`: `leans`) and has no
    /// copper there itself: the way down lifted and laid elsewhere, the net's job has the node still,
    /// until it is laid again (`pour_stale` calls it stale by that lean). And a link keeps its last
    /// node whatever copper is there: where that was another job's and is gone, the node is bare. (A
    /// link that changes layer through another job's via is lifted with that job, `lay`, its records
    /// with it.) And a via that stands in the end's copper (as the search and the lay measure a via:
    /// `thr`) is through it already: the two jobs settle that as any two that clash do, and the end
    /// is laid again or the via is.
    fn end_stands(&self, p: u16, (l, ex, ey): (usize, usize, usize), net: u16, x: usize, y: usize, r: f64) -> bool {
        let f = &self.f;
        let (at, via) = ((f.wx(ex), f.wy(ey)), (f.wx(x), f.wy(y)));
        // (and further off by what a rule between the two nets' classes asks beyond their own clearances)
        let reach = Self::thr(self.cfg.pitch, r, self.net_clr(net), false) as f64 * TICK + 1e-6 + self.beyond(net, p);
        let more = self.more_clr(p);
        let (mut on, mut hit) = (false, false);
        f.each_near(l, at, at, |o| {
            if o.net == p && crate::geom::seg_dist2(at.0, at.1, o.ax, o.ay, o.bx, o.by).sqrt() <= o.r - more + 1e-6 {
                on = true;
                hit |= crate::geom::seg_dist2(via.0, via.1, o.ax, o.ay, o.bx, o.by).sqrt() - o.r < reach;
            }
        });
        on && !hit
    }

    /// Would the hole of a via of `net`, `r` in radius, at node (x, y) take the fill an end of this
    /// pour's net's tracks stands in (`ends`, those that stand with the via, `end_stands`: such an end
    /// is in no fill then, whatever the fill round the hole does, and `pour_stale` reads its track as
    /// cut off), or leave fill of this pour on two
    /// sides of it, as far as the fill near the hole shows: the fill as `filled` has it, in a window
    /// four times the hole's reach each way? The layer where it would, and whether it is an end the
    /// hole takes. A side counts where it goes on past the window, or holds something the pour joins
    /// (a pad of the net the pour runs into or that stands over it, an end of the net's tracks that
    /// stands): a pocket of fill with nothing in it loses nothing. Where every node just outside the hole is fill,
    /// the fill goes round and there is no side to ask about.
    /// (Where a hole leaves fill in two with something on both sides, this never says no: it says yes
    /// too often, where two sides are one further off than the window shows, and the window's size
    /// decides how often and nothing else. A hole that parts no fill and takes a pad's spokes is not
    /// asked about: that pad's net is laid again for its fill, `pour_stale`.)
    fn hole_parts(&self, base: &PourBase, p: u16, net: u16, x: usize, y: usize, r: f64, ends: &[(usize, usize, usize)]) -> Option<(usize, bool)> {
        let f = &self.f;
        let (w, per) = (f.w, f.w * f.h);
        let (cx, cy) = (f.wx(x), f.wy(y));
        for &l in &base.layers {
            let need = r + self.pour_keep(base.clr[l].max(self.net_clr(net)), p, net) + base.half[l] + EPS;
            let fill = |xx: usize, yy: usize| get(&base.open, l * per + yy * w + xx) && !get(&base.gap, l * per + yy * w + xx);
            if ends.iter().any(|&(el, ex, ey)| el == l && hypot(f.wx(ex) - cx, f.wy(ey) - cy) < need && fill(ex, ey) && self.end_stands(p, (el, ex, ey), net, x, y, r)) {
                return Some((l, true));
            }
            // the hole takes fill, and the nodes just outside it are not all fill (routed copper of another
            // net further off than the pour's clearance and half its width takes none of it)
            // (the field keeps that distance to `rmax`, in ticks, from copper drawn out by what its net asks
            // over the board's clearance: so the board's clearance at least, and a tick)
            // (where a rule between classes asks more of this pour's net than the pour keeps of every net,
            // the field's one distance does not say how far the fill stands off each net's copper: the
            // nodes round the hole are then read below, each net's copper by what is asked of it)
            let m = (need / f.pitch).ceil() as usize + 2;
            let most = self.most_asked(p);
            let far = base.clr[l].max(most) + base.half[l] + EPS;
            let off = base.clr[l].max(self.sc.rules.clearance) + base.half[l] + EPS + TICK;
            let (mut takes, mut whole) = (false, most <= base.clr[l] && off <= f.rmax && x >= m && y >= m && x + m < f.w && y + m < f.h);
            for yy in y.saturating_sub(m)..=(y + m).min(f.h - 1) {
                for xx in x.saturating_sub(m)..=(x + m).min(f.w - 1) {
                    let d = hypot(f.wx(xx) - cx, f.wy(yy) - cy);
                    if d < need {
                        takes |= fill(xx, yy);
                    } else if d < need + 1.5 * f.pitch {
                        whole &= fill(xx, yy) && ddist(&f.cells[f.idx(l, yy, xx)], p) as f64 * TICK >= off;
                    }
                }
            }
            if !takes || whole {
                continue;
            }
            // the window: 0 no fill, 1 fill, 2 fill the hole takes, 3 fill of a side already seen
            let m = 4 * (need / f.pitch).ceil() as usize + 1;
            let (x0, y0, x1, y1) = (x.saturating_sub(m), y.saturating_sub(m), (x + m).min(f.w - 1), (y + m).min(f.h - 1));
            let (ww, wh) = (x1 - x0 + 1, y1 - y0 + 1);
            let mut cell = vec![0u8; ww * wh];
            for yy in y0..=y1 {
                for xx in x0..=x1 {
                    if fill(xx, yy) {
                        cell[(yy - y0) * ww + (xx - x0)] = if hypot(f.wx(xx) - cx, f.wy(yy) - cy) < need { 2 } else { 1 };
                    }
                }
            }
            f.each_near(l, (f.wx(x0) - far, f.wy(y0) - far), (f.wx(x1) + far, f.wy(y1) + far), |o| {
                if o.net == p {
                    return;
                }
                let need = o.r - self.more_clr(o.net) + self.pour_keep(base.clr[l].max(self.net_clr(o.net)), p, o.net) + base.half[l] + EPS;
                let shape = Shape::Capsule { ax: o.ax, ay: o.ay, bx: o.bx, by: o.by, r: 0.0 };
                let Some((ox0, oy0, ox1, oy1)) = f.range(o.ax.min(o.bx) - need, o.ay.min(o.by) - need, o.ax.max(o.bx) + need, o.ay.max(o.by) + need) else { return };
                for yy in oy0.max(y0)..=oy1.min(y1) {
                    for xx in ox0.max(x0)..=ox1.min(x1) {
                        if shape.dist(f.wx(xx), f.wy(yy)) < need {
                            cell[(yy - y0) * ww + (xx - x0)] = 0;
                        }
                    }
                }
            });
            // where something the pour joins stands: the net's pads over the fill, those the pour runs into
            // (at the pad, or where a relief's spokes may land: as `filled` joins them), the ends of the
            // net's tracks in the fill
            let mut thing = vec![false; ww * wh];
            for (i, &pi) in self.sc.nets[p as usize].pads.iter().enumerate() {
                let pad = &self.sc.pads[pi];
                let (nx, ny) = f.node_near(pad.x, pad.y);
                if (x0..=x1).contains(&nx) && (y0..=y1).contains(&ny) {
                    thing[(ny - y0) * ww + (nx - x0)] = true;
                }
                for &(jl, how) in &base.joins[i] {
                    if jl != l {
                        continue;
                    }
                    match how {
                        Join::Solid => {
                            let reach = 0.75 * f.pitch;
                            let (bx0, by0, bx1, by1) = pad.shape.bbox();
                            let Some((px0, py0, px1, py1)) = f.range(bx0 - reach, by0 - reach, bx1 + reach, by1 + reach) else { continue };
                            for yy in py0.max(y0)..=py1.min(y1) {
                                for xx in px0.max(x0)..=px1.min(x1) {
                                    if pad.shape.dist(f.wx(xx), f.wy(yy)) <= reach {
                                        thing[(yy - y0) * ww + (xx - x0)] = true;
                                    }
                                }
                            }
                        }
                        Join::Spokes(g) => {
                            for (end, dir) in spoke_ends(&pad.shape, pad.spoke_angle.unwrap_or(90.0), g + base.half[l] + 0.005) {
                                spoke_lands(f, end, dir, |xx, yy| {
                                    if (x0..=x1).contains(&xx) && (y0..=y1).contains(&yy) {
                                        thing[(yy - y0) * ww + (xx - x0)] = true;
                                    }
                                    false
                                });
                            }
                        }
                    }
                }
            }
            for &(el, ex, ey) in ends {
                if el == l && (x0..=x1).contains(&ex) && (y0..=y1).contains(&ey) && self.end_stands(p, (el, ex, ey), net, x, y, r) {
                    thing[(ey - y0) * ww + (ex - x0)] = true;
                }
            }
            // the sides: the pieces of fill that stand beside what the hole takes
            let mut sides = 0;
            let mut stack: Vec<usize> = Vec::new();
            for i0 in 0..ww * wh {
                let beside = |i: usize, cell: &[u8]| (i % ww > 0 && cell[i - 1] == 2) || (i % ww + 1 < ww && cell[i + 1] == 2) || (i >= ww && cell[i - ww] == 2) || (i + ww < ww * wh && cell[i + ww] == 2);
                if cell[i0] != 1 || !beside(i0, &cell) {
                    continue;
                }
                let mut counts = false;
                cell[i0] = 3;
                stack.push(i0);
                while let Some(i) = stack.pop() {
                    counts |= thing[i] || i % ww == 0 || i % ww + 1 == ww || i < ww || i + ww >= ww * wh;
                    for k in [(i % ww > 0).then(|| i - 1), (i % ww + 1 < ww).then(|| i + 1), (i >= ww).then(|| i - ww), (i + ww < ww * wh).then(|| i + ww)].into_iter().flatten() {
                        if cell[k] == 1 {
                            cell[k] = 3;
                            stack.push(k);
                        }
                    }
                }
                sides += counts as usize;
                if sides == 2 {
                    return Some((l, false));
                }
            }
        }
        None
    }

    /// With a via of `net` standing at node (x, y), does this pour join all it joins now? What it joins:
    /// the pads of its net it runs into, the pads of its net that stand over a piece of it (each goes
    /// down into the piece under its middle), and the ends of its net's tracks in it (`ends`, as
    /// `pour_end_nodes` gives them, those that stand with the via: `end_stands`). As `pour_stale` reads
    /// a net once the via stands, but for the ends that do not stand: `pour_stale` reads every record,
    /// so a via that says yes here can leave a job of the pour's net stale by such an end, and that
    /// job is laid again after the rounds.
    fn hole_keeps(&self, base: &PourBase, p: u16, net: u16, x: usize, y: usize, r: f64, ends: &[(usize, usize, usize)]) -> bool {
        let f = &self.f;
        let (w, per) = (f.w, f.w * f.h);
        let (px, py) = (f.wx(x), f.wy(y));
        let via = DynObj { kind: Kind::Via, net, job: crate::field::NO_JOB, locked: false, layer: ALL_LAYERS, ax: px, ay: py, bx: px, by: py, r: r + self.more_clr(net), alive: true };
        let (now, then) = (self.filled(base, p, None), self.filled(base, p, Some(&via)));
        // (two things in one group now are in one group then)
        let mut to: HashMap<u32, u32> = HashMap::new();
        let mut kept = |a: u32, b: u32| *to.entry(a).or_insert(b) == b;
        for i in 0..now.pad_group.len() {
            if !kept(now.pad_group[i], then.pad_group[i]) {
                return false;
            }
        }
        for &pi in &self.sc.nets[p as usize].pads {
            let pad = &self.sc.pads[pi];
            let (nx, ny) = f.node_near(pad.x, pad.y);
            for &l in &base.layers {
                let cell = l * per + ny * w + nx;
                let (c0, c1) = (now.comp[cell] as usize, then.comp[cell] as usize);
                // (a pad's middle the hole takes is no piece's: the pad's own copper holds a via off it,
                // and a pad with none on this layer goes down elsewhere)
                if c0 != 0 && c1 != 0 && !kept(now.comp_group[c0], then.comp_group[c1]) {
                    return false;
                }
            }
        }
        for &(l, ex, ey) in ends {
            if !self.end_stands(p, (l, ex, ey), net, x, y, r) {
                continue;
            }
            let cell = l * per + ey * w + ex;
            let (c0, c1) = (now.comp[cell] as usize, then.comp[cell] as usize);
            // (an end the hole takes stands in no fill: its track is cut off, as `pour_stale` has it)
            if c0 != 0 && (c1 == 0 || !kept(now.comp_group[c0], then.comp_group[c1])) {
                return false;
            }
        }
        true
    }

    /// Is the straight piece a-b of this net, `half` wide each side, clear of everything of another net
    /// on layer l, by the exact shapes?
    pub(crate) fn piece_clear(&self, a: (f64, f64), b: (f64, f64), half: f64, net: u16, l: usize) -> bool {
        self.statics.track_clear(a, b, half, self.net_clr(net), 1 << l, net) && self.piece_off(a, b, half, net, l)
    }

    /// Does the piece keep its clearance from every other net's routed copper on layer l? (To within
    /// `SLACK`, as everywhere.)
    pub(crate) fn piece_off(&self, a: (f64, f64), b: (f64, f64), half: f64, net: u16, l: usize) -> bool {
        self.tight().routed(&self.f, a, b, half, net, l)
    }

    /// A thermal relief that other nets' copper has left with too few spokes, or whose spokes all run
    /// into fill that reaches nothing else, is what KiCad's DRC calls starved. Such a pad gets a short
    /// track of its own from its middle into the fill its spokes land in: KiCad counts that track as a
    /// spoke, and the fill then joins two things. Returns how many were laid.
    pub(crate) fn relieve(&mut self) -> usize {
        let min = self.sc.rules.min_spokes.unwrap_or(2.0).round() as usize;
        let mut laid = 0;
        if min < 2 {
            return 0;
        }
        let mut nets: Vec<(u16, bool)> = self.pours.keys().map(|&n| (n, false)).chain(self.plane_bases.keys().map(|&n| (n, true))).collect();
        nets.sort();
        let (w, per) = (self.f.w, self.f.w * self.f.h);
        for (net, plane) in nets {
            // the job the tracks go to: the net's own job for a pour; for a plane, which has none, the
            // job that holds its reliefs (`RELIEF`)
            let found = if plane { (0..self.jobs.len()).find(|&j| self.jobs[j].net == net && self.jobs[j].kind.name == RELIEF.name) } else { (0..self.jobs.len()).find(|&j| self.jobs[j].net == net && !self.jobs[j].pour_pads.is_empty() && !self.jobs[j].locked) };
            let Some(j) = found else { continue };
            let Some(pm) = (if plane { self.plane_fill(net) } else { self.pour(net) }) else { continue };
            let pads: Vec<usize> = self.sc.nets[net as usize].pads.clone();
            // what each piece of fill joins: pads, ends of the net's tracks, and in a plane the net's vias
            let mut things = vec![0u32; pm.cells.len()];
            let mut seen = pm.joined.clone();
            seen.sort();
            seen.dedup();
            for &(_, c) in &seen {
                things[c as usize] += 1;
            }
            let piece_at = |l: usize, p: (f64, f64)| {
                let (x, y) = self.f.node_near(p.0, p.1);
                pm.comp[l * per + y * w + x] as usize
            };
            // (the net's tracks, whichever job holds them: a plane net's are its drops', a job each, and
            // in a move a pad's way down into a pour stands as that pad's own job)
            for t in self.jobs.iter().filter(|o| o.net == net).flat_map(|o| o.tracks.iter()) {
                for &p in &t.pts {
                    things[piece_at(t.layer as usize, p)] += 1;
                }
            }
            // The net's tracks the board came with and keeps (`Scene::copper`), each by its layer and the
            // points of its middle line, count as the run's own do: a board routed before carries the
            // tracks an earlier run gave its reliefs, and a read of it lays none of them again.
            let stands: Vec<(usize, Vec<(f64, f64)>)> = self.sc.copper.tracks.iter().filter(|t| t.net == net && !t.drawn).map(|t| {
                let end = |p: &PathPiece| match p {
                    PathPiece::Line(v) => ((v[0], v[1]), (v[2], v[3])),
                    PathPiece::Arc(v) => ((v[0], v[1]), (v[4], v[5])),
                };
                (t.layer, t.path.first().map(|p| end(p).0).into_iter().chain(t.path.iter().map(|p| end(p).1)).collect())
            }).collect();
            for (tl, pts) in &stands {
                for &p in pts {
                    things[piece_at(*tl, p)] += 1;
                }
            }
            if plane {
                for &pl in &self.plane_bases[&net].layers {
                    for &(x, y) in &self.net_vias[net as usize] {
                        // (a via stands in its own antipad-free hole in the fill: the piece round it)
                        let k = pl * per + y as usize * w + x as usize;
                        let c = [k, k + 1, k - 1, k + w, k - w].iter().map(|&q| pm.comp[q]).find(|&c| c != 0).unwrap_or(0);
                        things[c as usize] += 1;
                    }
                    for v in self.sc.copper.vias.iter().filter(|v| v.net == net) {
                        things[piece_at(pl, (v.x, v.y))] += 1;
                    }
                }
            }
            let half = self.w_min(net) / 2.0;
            let mut stubs: Vec<(usize, (f64, f64), (f64, f64))> = Vec::new();
            for (i, l, g, lands) in &pm.reliefs {
                let (l, pad) = (*l as usize, &self.sc.pads[pads[*i as usize]]);
                let good = lands.iter().filter(|&&c| things[c as usize] >= 2).count();
                if good >= min {
                    continue;
                }
                // a track of the net that leaves the pad counts as a spoke when its far end lies over this
                // layer's fill, whatever layer the track is on (so KiCad counts them)
                let (mut manual, mut leaves) = (0, false);
                // (which way each such track leaves: one more is laid another way, never on top of one)
                let mut ways: Vec<(f64, f64)> = Vec::new();
                let laid = self.jobs.iter().filter(|o| o.net == net).flat_map(|o| o.tracks.iter()).map(|t| (t.layer as usize, &t.pts));
                for (_, pts) in laid.chain(stands.iter().map(|(tl, pts)| (*tl, pts))).filter(|t| pad.tht || t.0 == l) {
                    for s in pts.windows(2) {
                        let far = if pad.shape.dist(s[0].0, s[0].1) <= g / 2.0 {
                            s[1]
                        } else if pad.shape.dist(s[1].0, s[1].1) <= g / 2.0 {
                            s[0]
                        } else {
                            continue;
                        };
                        leaves = true;
                        manual += (piece_at(l, far) != 0) as usize;
                        let d = hypot(far.0 - pad.x, far.1 - pad.y).max(1e-9);
                        ways.push(((far.0 - pad.x) / d, (far.1 - pad.y) / d));
                    }
                }
                // enough for sure; or spokes into fill that joins nothing else and no track that might be
                // counted beside them, which KiCad leaves to its connectivity check
                if good + manual >= min || (good == 0 && !leaves && lands.len() >= min) {
                    continue;
                }
                // the nearest node well inside that fill which a straight track from the pad's middle
                // reaches clear of every other net
                let (bx0, by0, bx1, by1) = pad.shape.bbox();
                let reach = g + 1.0;
                let Some((x0, y0, x1, y1)) = self.f.range(bx0 - reach, by0 - reach, bx1 + reach, by1 + reach) else { continue };
                // (a relief the model sees no spoke of may have one all the same, where the fill comes up to
                // its gap: the model errs toward none. KiCad passes over a relief with no spoke at all, so
                // a track too many there does no harm)
                let mut best: Option<(f64, (f64, f64))> = None;
                let mut at_gap = false;
                for y in y0.max(1)..=y1.min(self.f.h - 2) {
                    for x in x0.max(1)..=x1.min(w - 2) {
                        let k = l * per + y * w + x;
                        let c = pm.comp[k];
                        if c == 0 {
                            continue;
                        }
                        let e = (self.f.wx(x), self.f.wy(y));
                        at_gap |= pad.shape.dist(e.0, e.1) <= g + 0.6;
                        if ![k - 1, k + 1, k - w, k + w].iter().all(|&q| pm.comp[q] == c) {
                            continue;
                        }
                        let len = hypot(e.0 - pad.x, e.1 - pad.y).max(1e-9);
                        if ways.iter().any(|u| (u.0 * (e.0 - pad.x) + u.1 * (e.1 - pad.y)) / len > 0.7) {
                            continue;
                        }
                        // into the fill its spokes land in if there is a way, else into any
                        let d = len + if lands.contains(&c) { 0.0 } else { 100.0 };
                        if best.map_or(true, |(bd, _)| d < bd) && self.piece_clear((pad.x, pad.y), e, half, net, l) {
                            best = Some((d, e));
                        }
                    }
                }
                if lands.is_empty() && !at_gap {
                    continue;
                }
                if let Some((_, e)) = best {
                    stubs.push((l, (pad.x, pad.y), e));
                }
            }
            let more = self.more_clr(net);
            for (l, a, b) in stubs {
                let id = self.f.add_obj(DynObj { kind: Kind::Track, net, job: j as u32, locked: false, layer: l as u8, ax: a.0, ay: a.1, bx: b.0, by: b.1, r: half + more, alive: true });
                self.jobs[j].objs.push(id);
                self.jobs[j].tracks.push(Track { layer: l as u8, width: 2.0 * half, pts: vec![a, b], arcs: Vec::new() });
                laid += 1;
            }
        }
        laid
    }

    /// One job a net that has a plane and zones that meet its pads by reliefs (the plane's own, the net's
    /// pours on the other layers): it routes nothing, and holds the short tracks that `relieve` gives the
    /// net's starved reliefs.
    pub(crate) fn make_relief_jobs(&mut self) {
        for ni in 1..self.sc.nets.len() {
            if self.sc.nets[ni].pads.len() >= 2 && self.sc.nets[ni].in_scope && self.sc.nets[ni].plane.is_some() {
                if let Some(b) = self.plane_base(ni as u16) {
                    self.plane_bases.insert(ni as u16, b);
                    let j = self.add_job(super::Job::new(RELIEF, ni as u16, None));
                    self.jobs[j].done = true;
                }
            }
        }
    }

    fn route_relief(&mut self, j: usize) {
        self.jobs[j].done = true;
    }

    /// (for looking at the model) Every net's pours as the model has them, one grey image a net and layer:
    /// `DIR/NET.LAYER.pgm`, a pixel a node; fill is light, lighter the bigger its group.
    pub(crate) fn dump_pours(&self, dir: &str) {
        let (w, h, per) = (self.f.w, self.f.h, self.f.w * self.f.h);
        let mut nets: Vec<u16> = self.pours.keys().copied().collect();
        nets.sort();
        for net in nets {
            let Some(pm) = self.pour(net) else { continue };
            let base = &self.pours[&net];
            let mut size: HashMap<u32, usize> = HashMap::new();
            for &g in &pm.pad_group {
                *size.entry(g).or_insert(0) += 1;
            }
            eprintln!("pour {}: {} pads in {} groups, {} pieces of fill; x0 {} y0 {} pitch {}", self.sc.nets[net as usize].name, pm.pad_group.len(), size.len(), pm.cells.len() - 1, self.f.x0, self.f.y0, self.f.pitch);
            for (i, &p) in self.sc.nets[net as usize].pads.iter().enumerate() {
                let pad = &self.sc.pads[p];
                let mine: Vec<usize> = (1..pm.cells.len()).filter(|&c| pm.comp_group[c] == pm.pad_group[i]).collect();
                eprintln!("  pad {}.{} at {:.2} {:.2}: group {}, {} joins, pieces {:?} ({} nodes)", pad.ref_, pad.num, pad.x, pad.y, pm.pad_group[i], base.joins[i].len(), &mine[..mine.len().min(6)], mine.iter().map(|&c| pm.cells[c].len()).sum::<usize>());
            }
            for (j, job) in self.jobs.iter().enumerate() {
                if job.net != net {
                    continue;
                }
                eprintln!("  job {}: stale {}, open {:?}", j, self.pour_stale(j), job.open);
                for &(cell, old) in &job.pour_ends {
                    let k = cell as usize;
                    let (x, y) = ((k % per) % w, (k % per) / w);
                    let c = pm.comp[k] as usize;
                    eprintln!("    end at {:.2} {:.2} layer {}: piece {} group {} (group {} when laid)", self.f.wx(x), self.f.wy(y), k / per, c, pm.comp_group[c], old);
                }
            }
            for &l in &base.layers {
                let mut img = format!("P5\n{} {}\n255\n", w, h).into_bytes();
                for i in l * per..(l + 1) * per {
                    let c = pm.comp[i] as usize;
                    img.push(if c == 0 { 0 } else { 90 + (size.get(&pm.comp_group[c]).copied().unwrap_or(0).min(11) * 15) as u8 });
                }
                let name: String = self.sc.nets[net as usize].name.chars().map(|c| if c.is_alphanumeric() { c } else { '_' }).collect();
                let _ = std::fs::write(format!("{}/{}.{}.pgm", dir, name, self.sc.layers[l]), img);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::route::{route, Cfg};
    use crate::scene::Scene;

    /// A 20 x 10 mm board of two layers, GND poured over the whole front and joining its pads solid, three
    /// GND pads, and (with `wall`) a signal whose two pads stand at the top and the bottom edge, so that
    /// its track cuts the front's fill in two.
    fn board(wall: bool) -> crate::route::Router {
        let pad = |r: &str, net: &str, x: f64, y: f64| format!(r#"{{"ref": "{r}", "num": "1", "net": "{net}", "at": [{x}, {y}], "tht": false, "shape": {{"poly": [[{}, {}], [{}, {}], [{}, {}], [{}, {}]], "r": 0}}}}"#, x - 0.4, y - 0.4, x + 0.4, y - 0.4, x + 0.4, y + 0.4, x - 0.4, y + 0.4);
        let mut pads = vec![pad("C1", "GND", 3.0, 5.0), pad("C2", "GND", 7.0, 3.0), pad("C3", "GND", 17.0, 5.0)];
        if wall {
            pads.push(pad("R1", "SIG", 10.0, 0.9));
            pads.push(pad("R2", "SIG", 10.0, 9.1));
        }
        let text = format!(
            r#"{{"version": 2, "units": "mm", "stack": {{"copper": ["F.Cu", "B.Cu"]}},
                "outline": [{{"line": [0, 0, 20, 0]}}, {{"line": [20, 0, 20, 10]}}, {{"line": [20, 10, 0, 10]}}, {{"line": [0, 10, 0, 0]}}],
                "rules": {{"track": 0.2, "clearance": 0.2, "via": 0.6, "drill": 0.3, "edge": 0.3, "hole_clearance": 0.25}},
                "nets": [{{"name": "GND", "role": "ground"}}, {{"name": "SIG"}}],
                "pads": [{}],
                "copper": {{"zones": [{{"net": "GND", "layer": "F.Cu", "outline": [[0, 0], [20, 0], [20, 10], [0, 10]], "pads": "solid", "min_width": 0.25}}]}}}}"#,
            pads.join(", ")
        );
        route(Scene::from_json(&crate::json::parse(&text).unwrap()).unwrap(), &Cfg::default()).unwrap().router
    }

    #[test]
    fn pads_a_pour_joins_get_no_track() {
        let r = board(false);
        let gnd = r.jobs.iter().find(|j| r.sc.nets[j.net as usize].name == "GND").unwrap();
        assert!(gnd.open.is_empty() && gnd.tracks.is_empty() && gnd.vias.is_empty(), "the pour joins the three pads: nothing to lay");
        let pm = r.pour(gnd.net).unwrap();
        assert!(pm.pad_group.iter().all(|&g| g == pm.pad_group[0]));
    }

    #[test]
    fn a_pour_another_net_cuts_is_bridged() {
        let r = board(true);
        assert!(r.jobs.iter().all(|j| j.open.is_empty()), "both nets are joined");
        let gnd = r.jobs.iter().find(|j| r.sc.nets[j.net as usize].name == "GND").unwrap();
        // the signal's track cuts the fill between C2 and C3: the pour no longer joins them, and GND has
        // copper of its own across the cut
        let pm = r.pour(gnd.net).unwrap();
        assert_eq!(pm.pad_group[0], pm.pad_group[1]);
        assert_ne!(pm.pad_group[1], pm.pad_group[2]);
        assert!(!gnd.tracks.is_empty() || !gnd.vias.is_empty());
        assert!((0..r.jobs.len()).all(|j| !r.pour_stale(j)), "no net leans on fill that is not there");
    }

    /// Two pours of the one net on the one layer that lap over each other by 0.2 mm are one copper: the
    /// pads in the one are joined to the pad in the other, and nothing is laid.
    #[test]
    fn two_pours_that_lap_are_one() {
        let pad = |r: &str, x: f64, y: f64| format!(r#"{{"ref": "{r}", "num": "1", "net": "GND", "at": [{x}, {y}], "tht": false, "shape": {{"poly": [[{}, {}], [{}, {}], [{}, {}], [{}, {}]], "r": 0}}}}"#, x - 0.4, y - 0.4, x + 0.4, y - 0.4, x + 0.4, y + 0.4, x - 0.4, y + 0.4);
        let zone = |x0: f64, x1: f64| format!(r#"{{"net": "GND", "layer": "F.Cu", "outline": [[{x0}, 0], [{x1}, 0], [{x1}, 10], [{x0}, 10]], "pads": "solid", "min_width": 0.25}}"#);
        let text = format!(
            r#"{{"version": 2, "units": "mm", "stack": {{"copper": ["F.Cu", "B.Cu"]}},
                "outline": [{{"line": [0, 0, 20, 0]}}, {{"line": [20, 0, 20, 10]}}, {{"line": [20, 10, 0, 10]}}, {{"line": [0, 10, 0, 0]}}],
                "rules": {{"track": 0.2, "clearance": 0.2, "via": 0.6, "drill": 0.3, "edge": 0.3, "hole_clearance": 0.25}},
                "nets": [{{"name": "GND", "role": "ground"}}],
                "pads": [{}, {}, {}],
                "copper": {{"zones": [{}, {}]}}}}"#,
            pad("C1", 3.0, 5.0),
            pad("C2", 7.0, 3.0),
            pad("C3", 17.0, 5.0),
            zone(0.0, 10.1),
            zone(9.9, 20.0)
        );
        let r = route(Scene::from_json(&crate::json::parse(&text).unwrap()).unwrap(), &Cfg::default()).unwrap().router;
        let gnd = r.jobs.iter().find(|j| r.sc.nets[j.net as usize].name == "GND").unwrap();
        let pm = r.pour(gnd.net).unwrap();
        assert!(pm.pad_group.iter().all(|&g| g == pm.pad_group[0]), "the two fills are one piece");
        assert!(gnd.open.is_empty() && gnd.tracks.is_empty() && gnd.vias.is_empty(), "nothing to lay");
    }

    /// A layer the run closes (`Cfg::closed`) takes no track, and a pour on it is fill all the same: the
    /// pads of its net, on the front, go down to it by a via each and are joined by it.
    #[test]
    fn a_pour_on_a_closed_layer_is_gone_down_to() {
        let pad = |r: &str, net: &str, x: f64, y: f64| format!(r#"{{"ref": "{r}", "num": "1", "net": "{net}", "at": [{x}, {y}], "tht": false, "shape": {{"poly": [[{}, {}], [{}, {}], [{}, {}], [{}, {}]], "r": 0}}}}"#, x - 0.4, y - 0.4, x + 0.4, y - 0.4, x + 0.4, y + 0.4, x - 0.4, y + 0.4);
        let text = format!(
            r#"{{"version": 2, "units": "mm", "stack": {{"copper": ["F.Cu", "In1.Cu", "In2.Cu", "B.Cu"]}},
                "outline": [{{"line": [0, 0, 20, 0]}}, {{"line": [20, 0, 20, 10]}}, {{"line": [20, 10, 0, 10]}}, {{"line": [0, 10, 0, 0]}}],
                "rules": {{"track": 0.2, "clearance": 0.2, "via": 0.6, "drill": 0.3, "edge": 0.3, "hole_clearance": 0.25}},
                "nets": [{{"name": "VCC"}}, {{"name": "SIG"}}],
                "pads": [{}, {}, {}, {}],
                "copper": {{"zones": [{{"net": "VCC", "layer": "In2.Cu", "outline": [[0, 0], [20, 0], [20, 10], [0, 10]], "pads": "solid", "min_width": 0.25}}]}}}}"#,
            pad("C1", "VCC", 3.0, 5.0),
            pad("C2", "VCC", 17.0, 5.0),
            pad("R1", "SIG", 10.0, 1.5),
            pad("R2", "SIG", 10.0, 8.5)
        );
        let cfg = Cfg { closed: vec!["In2.Cu".to_string()], ..Cfg::default() };
        let r = route(Scene::from_json(&crate::json::parse(&text).unwrap()).unwrap(), &cfg).unwrap().router;
        assert!(r.jobs.iter().all(|j| j.done && j.open.is_empty()), "both nets are joined");
        assert!(r.jobs.iter().flat_map(|j| j.tracks.iter()).all(|t| t.layer != 2), "no track on the closed layer");
        let vcc = r.jobs.iter().find(|j| r.sc.nets[j.net as usize].name == "VCC").unwrap();
        assert_eq!(vcc.vias.len(), 2, "each pad goes down to the pour");
        let reach: f64 = vcc.tracks.iter().flat_map(|t| t.pts.windows(2)).map(|w| crate::geom::hypot(w[1].0 - w[0].0, w[1].1 - w[0].1)).sum();
        assert!(reach < 6.0, "and is not wired to the other across the board ({} mm)", reach);
    }

    /// A pour on a closed layer in two lobes joined by a bar no wider than a via's hole, a pad of its net
    /// over each lobe; and a signal from the front to the back whose two pads stand over the bar, so that
    /// the nearest place for its via is in the bar. Its via stands clear of the bar: the fill is one
    /// piece still, and the pour's net is joined by it, not by a track round a cut.
    #[test]
    fn a_via_leaves_another_nets_pour_in_one_where_there_is_a_way_that_does() {
        let pad = |r: &str, net: &str, x: f64, y: f64, side: &str| format!(r#"{{"ref": "{r}", "num": "1", "net": "{net}", "side": "{side}", "at": [{x}, {y}], "tht": false, "shape": {{"poly": [[{}, {}], [{}, {}], [{}, {}], [{}, {}]], "r": 0}}}}"#, x - 0.4, y - 0.4, x + 0.4, y - 0.4, x + 0.4, y + 0.4, x - 0.4, y + 0.4);
        let text = format!(
            r#"{{"version": 2, "units": "mm", "stack": {{"copper": ["F.Cu", "In1.Cu", "In2.Cu", "B.Cu"]}},
                "outline": [{{"line": [0, 0, 20, 0]}}, {{"line": [20, 0, 20, 10]}}, {{"line": [20, 10, 0, 10]}}, {{"line": [0, 10, 0, 0]}}],
                "rules": {{"track": 0.2, "clearance": 0.2, "via": 0.6, "drill": 0.3, "edge": 0.3, "hole_clearance": 0.25}},
                "nets": [{{"name": "VCC"}}, {{"name": "SIG"}}],
                "pads": [{}, {}, {}, {}],
                "copper": {{"zones": [{{"net": "VCC", "layer": "In2.Cu", "outline": [[0, 0], [6, 0], [6, 4.6], [14, 4.6], [14, 0], [20, 0], [20, 10], [14, 10], [14, 5.4], [6, 5.4], [6, 10], [0, 10]], "pads": "solid", "min_width": 0.25}}]}}}}"#,
            pad("C1", "VCC", 3.0, 5.0, "F"),
            pad("C2", "VCC", 17.0, 5.0, "F"),
            pad("R1", "SIG", 10.0, 4.7, "F"),
            pad("R2", "SIG", 10.0, 5.3, "B")
        );
        let cfg = Cfg { closed: vec!["In2.Cu".to_string()], ..Cfg::default() };
        let r = route(Scene::from_json(&crate::json::parse(&text).unwrap()).unwrap(), &cfg).unwrap().router;
        assert!(r.jobs.iter().all(|j| j.done && j.open.is_empty()), "both nets are joined");
        // the signal has its one via, and the hole of it leaves fill in the bar (y 4.6 to 5.4 between the
        // lobes): the piece under the one pad of the pour's net is the piece under the other
        let sig = r.jobs.iter().find(|j| r.sc.nets[j.net as usize].name == "SIG").unwrap();
        assert_eq!(sig.vias.len(), 1);
        let pm = r.pour(r.jobs.iter().find(|j| r.sc.nets[j.net as usize].name == "VCC").unwrap().net).unwrap();
        let under = |x: f64, y: f64| pm.comp[r.f.idx(2, r.f.node_near(x, y).1, r.f.node_near(x, y).0)];
        assert!(under(3.0, 5.0) != 0 && under(3.0, 5.0) == under(17.0, 5.0), "the via at ({}, {}) leaves the pour in two", r.f.wx(sig.vias[0].0 as usize), r.f.wy(sig.vias[0].1 as usize));
        // so the pour joins its two pads' vias, and no track of the net runs from one lobe to the other
        let vcc = r.jobs.iter().find(|j| r.sc.nets[j.net as usize].name == "VCC").unwrap();
        assert_eq!(vcc.vias.len(), 2, "each pad goes down to the pour");
        let reach: f64 = vcc.tracks.iter().flat_map(|t| t.pts.windows(2)).map(|w| crate::geom::hypot(w[1].0 - w[0].0, w[1].1 - w[0].1)).sum();
        assert!(reach < 6.0, "the net is wired round the cut ({} mm)", reach);
        assert!((0..r.jobs.len()).all(|j| !r.pour_stale(j)), "no net leans on fill that is not there");
    }

    /// A pour over part of the front, a pad of its net outside it: the pad's track runs into the fill and
    /// ends there, in open fill. A via of another net as near that end as the clearance lets it stand
    /// takes the fill from under the end (the hole is the via, the clearance and half the pour's least
    /// width; the track is narrower than that width), though the fill goes round the hole. That is
    /// asked about and not passed, as `pour_stale` reads the net once the via stands; a site a step
    /// further off is not asked about at all. Nor is a via that stands in the track's own copper, nor
    /// one beside an end that no copper of the net stands on.
    #[test]
    fn a_via_that_takes_the_fill_from_under_a_tracks_end_is_not_passed() {
        use crate::field::{DynObj, Kind, ALL_LAYERS};
        let pad = |r: &str, net: &str, x: f64, y: f64| format!(r#"{{"ref": "{r}", "num": "1", "net": "{net}", "side": "F", "at": [{x}, {y}], "tht": false, "shape": {{"poly": [[{}, {}], [{}, {}], [{}, {}], [{}, {}]], "r": 0}}}}"#, x - 0.4, y - 0.4, x + 0.4, y - 0.4, x + 0.4, y + 0.4, x - 0.4, y + 0.4);
        let text = format!(
            r#"{{"version": 2, "units": "mm", "stack": {{"copper": ["F.Cu", "B.Cu"]}},
                "outline": [{{"line": [0, 0, 20, 0]}}, {{"line": [20, 0, 20, 10]}}, {{"line": [20, 10, 0, 10]}}, {{"line": [0, 10, 0, 0]}}],
                "rules": {{"track": 0.2, "clearance": 0.2, "via": 0.6, "drill": 0.3, "edge": 0.3, "hole_clearance": 0.25}},
                "nets": [{{"name": "VCC"}}, {{"name": "SIG"}}],
                "pads": [{}, {}, {}, {}],
                "copper": {{"zones": [{{"net": "VCC", "layer": "F.Cu", "outline": [[6, 0], [20, 0], [20, 10], [6, 10]], "pads": "solid", "min_width": 0.25}}]}}}}"#,
            pad("C1", "VCC", 2.0, 5.0),
            pad("C2", "VCC", 12.0, 5.0),
            pad("R1", "SIG", 1.0, 1.0),
            pad("R2", "SIG", 1.0, 2.4)
        );
        let mut r = route(Scene::from_json(&crate::json::parse(&text).unwrap()).unwrap(), &Cfg::default()).unwrap().router;
        assert!(r.jobs.iter().all(|j| j.done && j.open.is_empty()), "both nets are joined");
        let net = |name: &str| (0..r.sc.nets.len()).find(|&n| r.sc.nets[n].name == name).unwrap() as u16;
        let (vcc, sig) = (net("VCC"), net("SIG"));
        let j = (0..r.jobs.len()).find(|&j| r.jobs[j].net == vcc && !r.jobs[j].pour_ends.is_empty()).expect("the pad outside the pour is joined by a track that ends in its fill");
        assert!(!r.pour_stale(j));
        // the end of that track: the westmost end on the front
        let ends = r.pour_end_nodes(vcc);
        let (_, ex, ey) = ends.iter().copied().filter(|e| e.0 == 0).min_by_key(|e| e.1).unwrap();
        let rr = r.kind(sig).r;
        let (clr, half_track) = (r.sc.rules.clearance, r.sc.rules.track / 2.0);
        let need = rr + clr + r.pours[&vcc].half[0] + super::EPS;
        assert!(half_track < r.pours[&vcc].half[0], "the track is narrower than the pour's least width");
        // sites east of the end, on from the track: the nearest a via may stand at, and the nearest whose hole leaves the end its fill
        let off = |dx: usize, dy: usize| crate::geom::hypot(r.f.wx(ex + dx) - r.f.wx(ex), r.f.wy(ey + dy) - r.f.wy(ey));
        let sites: Vec<(usize, usize, f64)> = (1..12).flat_map(|dx| (0..3).map(move |dy| (dx, dy))).map(|(dx, dy)| (ex + dx, ey + dy, off(dx, dy))).collect();
        let nearest = |from: f64| sites.iter().copied().filter(|s| s.2 >= from).min_by(|a, b| a.2.total_cmp(&b.2)).unwrap();
        let (sx, sy, d) = nearest(rr + clr + half_track + 1e-6);
        assert!(d < need, "a via the clearance off the end ({} mm) has the end in its hole ({} mm)", d, need);
        let (fx, fy, _) = nearest(need + 1e-3);
        // a site in the track's own copper, two steps on from its end; and a node in open fill with no
        // copper on it, with a site as near it as the first is to the end
        let (ix, iy) = (ex + 2, ey);
        assert!(off(2, 0) < rr + clr + half_track - r.f.pitch / 2.0, "a via two steps on from the end stands in the track");
        let (bx, by) = (ex + 90, ey + 25);
        let (vx, vy) = (bx + sx - ex, by + sy - ey);
        {
            let base = &r.pours[&vcc];
            assert_eq!(r.hole_parts(base, vcc, sig, sx, sy, rr, &ends), Some((0, true)), "the hole takes the fill from under the end");
            assert!(!r.hole_keeps(base, vcc, sig, sx, sy, rr, &ends), "and the pour does not join all it joined");
            assert_eq!(r.hole_parts(base, vcc, sig, fx, fy, rr, &ends), None, "a step further off the fill goes round the hole and the end keeps its fill");
        }
        // the way a search would hand over with a via there is sent back, the sites round the end marked
        let ask = crate::route::Ask { net: sig, sources: vec![], tbox: (0, 0, 0, 0), tlayers: 0, plane_goal: None, own_vias: vec![], own_pads: vec![], via_mm: 0.0, rip_mm: 0.0, hard: 0, cap: 0, priced: false, shut: false, down: false, full: false, what: String::new() };
        assert!(!r.mark_cuts(&ask, &[(0, fy as u16, fx as u16), (1, fy as u16, fx as u16)]), "the further site is passed");
        assert!(r.mark_cuts(&ask, &[(0, sy as u16, sx as u16), (1, sy as u16, sx as u16)]), "the nearer is not");
        assert!(r.cut_sites.contains(&((sy * r.f.w + sx) as u32)) && !r.cut_sites.contains(&((fy * r.f.w + fx) as u32)));
        // a via in the track's own copper is the two nets' to settle, as any two that clash: the end
        // does not stand with it, and the pour is not asked
        assert!(r.end_stands(vcc, (0, ex, ey), sig, sx, sy, rr) && !r.end_stands(vcc, (0, ex, ey), sig, ix, iy, rr));
        assert_eq!(r.hole_parts(&r.pours[&vcc], vcc, sig, ix, iy, rr, &ends), None, "a via in the track's own copper is not asked about its end");
        assert!(!r.mark_cuts(&ask, &[(0, iy as u16, ix as u16), (1, iy as u16, ix as u16)]), "and its way is passed");
        // an end the job has kept where no copper of the net stands is none: a via as near it as the
        // clearance let one stand to the track's end is not asked about it
        let cell = r.f.idx(0, by, bx);
        let group = {
            let pm = r.pour(vcc).unwrap();
            assert!(pm.comp[cell] != 0, "the bare node is in the pour's fill");
            pm.comp_group[pm.comp[cell] as usize]
        };
        r.jobs[j].pour_ends.push((cell as u32, group));
        let ends = r.pour_end_nodes(vcc);
        assert!(ends.contains(&(0, bx, by)) && !r.end_stands(vcc, (0, bx, by), sig, vx, vy, rr));
        assert_eq!(r.hole_parts(&r.pours[&vcc], vcc, sig, vx, vy, rr, &ends), None, "an end no copper stands on is none");
        assert!(!r.mark_cuts(&ask, &[(0, vy as u16, vx as u16), (1, vy as u16, vx as u16)]), "and a way with a via beside it is passed");
        r.jobs[j].pour_ends.pop();
        // and that is how the net is read once a via stands there
        let via = |r: &crate::route::Router, x: usize, y: usize| DynObj { kind: Kind::Via, net: sig, job: crate::field::NO_JOB, locked: true, layer: ALL_LAYERS, ax: r.f.wx(x), ay: r.f.wy(y), bx: r.f.wx(x), by: r.f.wy(y), r: rr + r.more_clr(sig), alive: true };
        let far = via(&r, fx, fy);
        let id = r.f.add_obj(far);
        assert!(!r.pour_stale(j), "the via a step further off leaves the net as it was");
        r.f.set_locked(&[id], false);
        r.f.remove_objs(&[id]);
        let near = via(&r, sx, sy);
        r.f.add_obj(near);
        assert!(r.pour_stale(j), "the via at the clearance leaves the track with its end in no fill");
    }

    /// A 20 x 10 mm board of two layers with a rule of 0.5 mm between the classes QUIET and LOUD. L, of
    /// LOUD, has a pour on the front in the shape of an H on its side: a bar along the top (y 1 to 4),
    /// a bar along the bottom (y 6 to 9), and between them a neck 2 mm wide (x 9 to 11) whose fill is
    /// 1.6 mm wide; a pad of L in each bar, joined solid, so nothing is laid. QA, of QUIET, has one pad
    /// and a pour of its own that goes first, in the notch right of the neck; X, of no class, one pad
    /// in the notch left of it.
    fn ruled() -> crate::route::Router {
        let pad = |r: &str, net: &str, x: f64, y: f64| format!(r#"{{"ref": "{r}", "num": "1", "net": "{net}", "at": [{x}, {y}], "tht": false, "shape": {{"poly": [[{}, {}], [{}, {}], [{}, {}], [{}, {}]], "r": 0}}}}"#, x - 0.4, y - 0.4, x + 0.4, y - 0.4, x + 0.4, y + 0.4, x - 0.4, y + 0.4);
        let text = format!(
            r#"{{"version": 2, "units": "mm", "stack": {{"copper": ["F.Cu", "B.Cu"]}},
                "outline": [{{"line": [0, 0, 20, 0]}}, {{"line": [20, 0, 20, 10]}}, {{"line": [20, 10, 0, 10]}}, {{"line": [0, 10, 0, 0]}}],
                "rules": {{"track": 0.2, "clearance": 0.2, "via": 0.6, "drill": 0.3, "edge": 0.3, "hole_clearance": 0.25}},
                "classes": [{{"name": "QUIET"}}, {{"name": "LOUD"}}], "class_pairs": [{{"a": "QUIET", "b": "LOUD", "clearance": 0.5}}],
                "nets": [{{"name": "L", "class": "LOUD"}}, {{"name": "QA", "class": "QUIET"}}, {{"name": "X"}}],
                "pads": [{}, {}, {}, {}],
                "copper": {{"zones": [
                    {{"net": "L", "layer": "F.Cu", "outline": [[1, 1], [19, 1], [19, 4], [11, 4], [11, 6], [19, 6], [19, 9], [1, 9], [1, 6], [9, 6], [9, 4], [1, 4]], "pads": "solid", "min_width": 0.25}},
                    {{"net": "QA", "layer": "F.Cu", "outline": [[13, 4.2], [19, 4.2], [19, 5.8], [13, 5.8]], "pads": "solid", "min_width": 0.25, "priority": 1}}]}}}}"#,
            pad("L1", "L", 5.0, 2.5),
            pad("L2", "L", 5.0, 7.5),
            pad("QA1", "QA", 17.0, 5.0),
            pad("X1", "X", 3.0, 5.0)
        );
        let r = route(Scene::from_json(&crate::json::parse(&text).unwrap()).unwrap(), &Cfg::default()).unwrap().router;
        assert!(r.jobs.iter().all(|j| j.open.is_empty() && j.tracks.is_empty() && j.vias.is_empty()), "the pour joins L's two pads: nothing is laid");
        r
    }

    fn net_of(r: &crate::route::Router, name: &str) -> u16 {
        (0..r.sc.nets.len()).find(|&n| r.sc.nets[n].name == name).unwrap() as u16
    }

    /// A pour's fill stands off the copper of a net that a rule between classes holds its own net off
    /// by that rule: off another net's pour that goes first, and off routed copper.
    #[test]
    fn a_pours_fill_keeps_the_rule_between_classes_from_another_pour_and_from_routed_copper() {
        use crate::field::{DynObj, Kind, NO_JOB};
        let mut r = ruled();
        let (l, qa, x) = (net_of(&r, "L"), net_of(&r, "QA"), net_of(&r, "X"));
        let fill = |r: &crate::route::Router, px: f64, py: f64| {
            let (nx, ny) = r.f.node_near(px, py);
            r.pour(l).unwrap().comp[r.f.idx(0, ny, nx)] != 0
        };
        // the top bar's own line is at y 4, QUIET's pour's line at y 4.2. Where no other pour is near
        // the fill comes to 0.2 mm from its own line; it stays the rule and half its least width from
        // QUIET's line (0.655 mm as the fill is made)
        assert!(fill(&r, 7.0, 3.8) && !fill(&r, 7.0, 3.9));
        assert!(fill(&r, 15.0, 3.5) && !fill(&r, 15.0, 3.6) && !fill(&r, 15.0, 3.8));
        // a track along y = 7, 0.2 mm wide, in the bottom bar: QUIET's, then one of no class
        let track = |net: u16| DynObj { kind: Kind::Track, net, job: NO_JOB, locked: false, layer: 0, ax: 12.0, ay: 7.0, bx: 16.0, by: 7.0, r: 0.1, alive: true };
        let id = r.f.add_obj(track(qa));
        assert!(!fill(&r, 14.0, 7.7) && fill(&r, 14.0, 7.8), "the rule from QUIET's track: no fill within 0.755 mm of its middle");
        r.f.remove_objs(&[id]);
        r.f.add_obj(track(x));
        assert!(!fill(&r, 14.0, 7.4) && fill(&r, 14.0, 7.5), "the pour's clearance from another's: 0.455 mm");
    }

    /// The hole a via makes in a pour is as wide as the rule between the two nets' classes, and the
    /// fill beside the hole is read as the rule leaves it beside each net's routed copper.
    #[test]
    fn a_hole_in_a_pour_and_the_fill_beside_it_are_as_the_rule_between_classes_leaves_them() {
        use crate::field::{DynObj, Kind, NO_JOB};
        let mut r = ruled();
        let (l, qa, x) = (net_of(&r, "L"), net_of(&r, "QA"), net_of(&r, "X"));
        let (vx, vy) = r.f.node_near(10.0, 5.0);
        let rr = r.kind(x).r;
        let parts = |r: &crate::route::Router, net: u16| r.hole_parts(&r.pours[&l], l, net, vx, vy, rr, &[]);
        // the neck's fill is 1.6 mm wide. The hole of a via of no class in its middle is 1.31 mm across:
        // fill goes round it on both sides. QUIET's is 0.3 mm more each way: it takes the neck, and the
        // two bars are two sides
        assert_eq!(parts(&r, x), None);
        assert_eq!(parts(&r, qa), Some((0, false)));
        // a track on each side of the neck, outside the pour, 0.5 mm of air from the fill: of no class,
        // it takes none of the fill; QUIET's takes 0.2 mm of it on each side, all that the first hole left
        let beside = |net: u16, tx: f64| DynObj { kind: Kind::Track, net, job: NO_JOB, locked: false, layer: 0, ax: tx, ay: 4.2, bx: tx, by: 5.8, r: 0.1, alive: true };
        let ids = [r.f.add_obj(beside(x, 8.6)), r.f.add_obj(beside(x, 11.4))];
        assert_eq!(parts(&r, x), None);
        r.f.remove_objs(&ids);
        r.f.add_obj(beside(qa, 8.6));
        r.f.add_obj(beside(qa, 11.4));
        assert_eq!(parts(&r, x), Some((0, false)));
    }

    /// A via that a rule between classes holds off the end of a track is in clash with the track, as
    /// one inside the board's clearance of it is: such an end does not stand with the via.
    #[test]
    fn an_end_does_not_stand_with_a_via_that_a_rule_between_classes_holds_off_it() {
        use crate::field::{DynObj, Kind, NO_JOB};
        let mut r = ruled();
        let (l, qa, x) = (net_of(&r, "L"), net_of(&r, "QA"), net_of(&r, "X"));
        // a track of L's along y = 7.5, 0.2 mm wide, its end at x 15
        r.f.add_obj(DynObj { kind: Kind::Track, net: l, job: NO_JOB, locked: false, layer: 0, ax: 13.0, ay: 7.5, bx: 15.0, by: 7.5, r: 0.1, alive: true });
        let (ex, ey) = r.f.node_near(15.0, 7.5);
        let rr = r.kind(x).r;
        let stands = |r: &crate::route::Router, net: u16, off: f64| {
            let (vx, vy) = r.f.node_near(15.0 + off, 7.5);
            r.end_stands(l, (0, ex, ey), net, vx, vy, rr)
        };
        // a via with its middle 0.8 mm past the end leaves 0.4 mm of air: room for a net of no class,
        // not for QUIET; at 1.0 mm QUIET's leaves 0.6 mm
        assert!(stands(&r, x, 0.8) && !stands(&r, qa, 0.8));
        assert!(stands(&r, qa, 1.0));
    }

    /// The pour on the back, the pads on the front: no pad touches the fill, each goes down to it by a via.
    /// A track then laid across the back cuts the fill between two of those vias, and the net is found
    /// to stand on fill that is no longer one piece.
    #[test]
    fn a_pour_no_pad_touches_is_watched_too() {
        use crate::field::{DynObj, Kind};
        let text = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/scenes/pour_bottom.json")).unwrap();
        let mut r = route(Scene::from_json(&crate::json::parse(&text).unwrap()).unwrap(), &Cfg::default()).unwrap().router;
        let j = (0..r.jobs.len()).find(|&j| r.sc.nets[r.jobs[j].net as usize].name == "GND").unwrap();
        assert!(r.jobs[j].open.is_empty() && r.jobs[j].vias.len() >= 2 && !r.jobs[j].pour_ends.is_empty());
        assert!(!r.pour_stale(j));
        let (a, b) = (r.jobs[j].vias[0], r.jobs[j].vias[1]);
        let (ax, ay, bx, by) = (r.f.wx(a.0 as usize), r.f.wy(a.1 as usize), r.f.wx(b.0 as usize), r.f.wy(b.1 as usize));
        // a ring of another net's track round the first via, on the pour's layer
        let (mx, my) = ((bx - ax) / 2.0, (by - ay) / 2.0);
        let d = (mx.abs().max(my.abs())).min(1.5).max(0.9);
        let sig = (1..r.sc.nets.len()).find(|&n| r.sc.nets[n].name != "GND").unwrap() as u16;
        let ring = [(ax - d, ay - d), (ax + d, ay - d), (ax + d, ay + d), (ax - d, ay + d), (ax - d, ay - d)];
        for s in ring.windows(2) {
            r.f.add_obj(DynObj { kind: Kind::Track, net: sig, job: u32::MAX, locked: true, layer: (r.f.nl - 1) as u8, ax: s[0].0, ay: s[0].1, bx: s[1].0, by: s[1].1, r: 0.1, alive: true });
        }
        assert!(r.pour_stale(j), "the fill round one via is cut off from the rest");
    }
}
