//! Scoot: a thing on the board moved aside, and the copper on it kept joined.
//!
//! The thing is a part, or a stretch of one track. One behaviour serves both:
//!
//! 1. What is asked to move moves as it is, by the step given: a part with its pads, a stretch of
//!    track with its own shape.
//! 2. Copper held by nothing but what moves, moves with it as it is: a track between two pads of the
//!    part, a via in a pad, a track from a pad to a via nothing else is on (a drop to a pour), a track
//!    that ends loose.
//! 3. A track held somewhere that stays (a pad of another part, a via with more on it, a place where
//!    tracks meet) is cut a lead back from what moved, or where it is held when that is nearer. What
//!    is cut is lifted, and laid again by the router from what moved to where the track was cut, as one
//!    track by the router's own rules (`route::guide`, between two ends).
//! 4. Everything else is left byte for byte.
//!
//! This file is the board's side of it: what moves, what is cut and where, as edits to the board's
//! text, and the tracks to lay again as guides. `cli::scoot_command` routes them, with a longer lead
//! where the short one leaves no way, and writes nothing when none does.

use super::num::{arc_pts, centre3, mm};
use super::scene::Read;
use super::sexpr::{Doc, Edits, Id};
use super::write::num;
use crate::geom::{hypot, seg_dist2, Shape};
use crate::route::Guide;
use crate::scene::PathPiece;
use crate::Scene;

type Pt = (f64, f64);
const EPS: f64 = 1e-6;

/// What is to move.
pub enum What {
    Part(String),
    /// the track of `net` at `at`, `over` mm of it
    Stretch { net: String, at: Pt, layer: Option<String>, over: f64 },
}

/// Copper that moved as it is: (net, layer; None: a via, on every layer, the middle line, half its width).
pub struct Rigid {
    pub net: String,
    pub layer: Option<usize>,
    pub a: Pt,
    pub b: Pt,
    pub half: f64,
}

/// A scoot as edits: the board's text with the thing moved and the copper on it cut, and what is to be
/// laid again.
pub struct Scooted {
    pub text: String,
    pub guides: Vec<Guide>,
    /// the nets that get copper
    pub nets: Vec<String>,
    pub rigid: Vec<Rigid>,
    /// every cut is where its track is held: a longer lead cuts no more
    pub whole: bool,
    /// tracks cut and to be laid again, pieces of copper moved as they are
    pub cut: usize,
    pub moved: usize,
}

struct Pc {
    id: Id,
    net: String,
    layer: usize,
    a: Pt,
    b: Pt,
    mid: Option<Pt>,
    w: f64,
}

struct Via {
    id: Id,
    net: String,
    at: Pt,
    size: f64,
    lo: usize,
    hi: usize,
}

#[derive(Clone, Copy, PartialEq)]
enum Fate {
    Keep,
    Lift,
    Move,
}

/// A piece of a track, or a part of a straight one, in the order a walk came along it.
#[derive(Clone)]
struct Bit {
    src: usize,
    a: Pt,
    b: Pt,
    mid: Option<Pt>,
    fate: Fate,
    /// a via the walk went through, in place of a piece: `src` is the piece that came to it
    via: Option<usize>,
}

/// What a track is held by where a walk along it ends.
#[derive(Clone, Copy)]
enum Hold {
    Pad(usize),
    Via(usize),
    /// a place where tracks meet
    Branch,
    /// nothing: the track ends loose
    Loose,
}

struct Work<'a> {
    rd: &'a Read,
    sc: &'a Scene,
    pcs: Vec<Pc>,
    vias: Vec<Via>,
}

fn line(p: &Pc) -> Vec<Pt> {
    match p.mid {
        Some(m) => arc_pts(p.a, m, p.b, 0.002),
        None => vec![p.a, p.b],
    }
}

/// An arc piece as it stands between two places on it: its circle, the angle it starts at and the
/// angle it turns through (signed), its ends.
struct Curve {
    c: Pt,
    r: f64,
    a0: f64,
    sweep: f64,
    e: (Pt, Pt),
}

impl Curve {
    /// Arc piece `p` between `e`: None for a straight piece and for an arc drawn flat.
    fn of(p: &Pc, e: (Pt, Pt)) -> Option<Curve> {
        let m = p.mid?;
        let c = centre3(p.a, m, p.b)?;
        let ang = |q: Pt| (q.1 - c.1).atan2(q.0 - c.0);
        let tau = std::f64::consts::TAU;
        // the way round the piece was drawn: the one that passes its middle point
        let ccw = (ang(m) - ang(p.a)).rem_euclid(tau) <= (ang(p.b) - ang(p.a)).rem_euclid(tau);
        let turn = (ang(e.1) - ang(e.0)).rem_euclid(tau);
        Some(Curve { c, r: near(c, p.a), a0: ang(e.0), sweep: if ccw || turn == 0.0 { turn } else { turn - tau }, e })
    }

    fn len(&self) -> f64 {
        self.r * self.sweep.abs()
    }

    /// How far along it `q` is (0 its start, 1 its end), by its angle; past an end, that end.
    fn t_of(&self, q: Pt) -> f64 {
        let tau = std::f64::consts::TAU;
        let all = self.sweep.abs();
        let turn = (self.sweep.signum() * ((q.1 - self.c.1).atan2(q.0 - self.c.0) - self.a0)).rem_euclid(tau);
        if turn <= all {
            if all > 0.0 {
                turn / all
            } else {
                0.0
            }
        } else if turn - all < tau - turn {
            1.0
        } else {
            0.0
        }
    }

    /// The place on it `t` of the way along.
    fn at(&self, t: f64) -> Pt {
        if t <= 0.0 {
            return self.e.0;
        }
        if t >= 1.0 {
            return self.e.1;
        }
        let a = self.a0 + self.sweep * t;
        (self.c.0 + self.r * a.cos(), self.c.1 + self.r * a.sin())
    }
}

/// The middle point of arc piece `p` cut to run between `e`, two places on it: None for a straight
/// piece, and for an arc that is whole.
fn arc_mid(p: &Pc, e: (Pt, Pt)) -> Option<Pt> {
    p.mid?;
    if near(e.0, p.a) < EPS && near(e.1, p.b) < EPS {
        return None;
    }
    Some(match Curve::of(p, e) {
        Some(c) => c.at(0.5),
        None => ((e.0 .0 + e.1 .0) / 2.0, (e.0 .1 + e.1 .1) / 2.0),
    })
}

fn poly_len(pts: &[Pt]) -> f64 {
    pts.windows(2).map(|w| hypot(w[1].0 - w[0].0, w[1].1 - w[0].1)).sum()
}

fn bit_len(b: &Bit) -> f64 {
    if b.via.is_some() {
        return 0.0;
    }
    match b.mid {
        Some(m) => poly_len(&arc_pts(b.a, m, b.b, 0.002)),
        None => hypot(b.b.0 - b.a.0, b.b.1 - b.a.1),
    }
}

fn dist_line(p: Pt, pts: &[Pt]) -> f64 {
    pts.windows(2).map(|w| seg_dist2(p.0, p.1, w[0].0, w[0].1, w[1].0, w[1].1)).fold(f64::MAX, f64::min).sqrt()
}

fn near(a: Pt, b: Pt) -> f64 {
    hypot(a.0 - b.0, a.1 - b.1)
}

/// A place as a guide's end: X,Y or X,Y@LAYER.
fn place(p: Pt, layer: Option<&str>) -> String {
    match layer {
        Some(l) => format!("{:.6},{:.6}@{}", p.0, p.1, l),
        None => format!("{:.6},{:.6}", p.0, p.1),
    }
}

/// An id for a piece a cut made of another's: the same piece and place give the same id.
fn new_id(old: &str, nth: usize) -> String {
    let mut h: u64 = 0xcbf29ce484222325;
    for b in old.bytes().chain((nth as u64).to_le_bytes()) {
        h = (h ^ b as u64).wrapping_mul(0x100000001b3);
    }
    let mut word = || {
        h = h.wrapping_add(0x9e3779b97f4a7c15);
        let mut z = h;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d049bb133111eb);
        z ^ (z >> 31)
    };
    let (a, b) = (word(), word());
    format!("{:08x}-{:04x}-4{:03x}-{:04x}-{:012x}", a >> 32, (a >> 16) & 0xffff, a & 0xfff, 0x8000 | (b >> 48) & 0x3fff, b & 0xffff_ffff_ffff)
}

/// Cut a walk at `s` mm along it: a straight bit is split there; a cut within `snap` of where two bits
/// meet, or in an arc, is made where they meet. Where it was made.
fn cut(bits: &mut Vec<Bit>, s: f64, snap: f64) -> f64 {
    let mut acc = 0.0;
    for i in 0..bits.len() {
        let len = bit_len(&bits[i]);
        if s <= acc + snap {
            return acc;
        }
        if s < acc + len - snap {
            if bits[i].mid.is_some() {
                return acc + len;
            }
            let u = (s - acc) / len;
            let (a, b) = (bits[i].a, bits[i].b);
            let x = (a.0 + (b.0 - a.0) * u, a.1 + (b.1 - a.1) * u);
            let mut second = bits[i].clone();
            second.a = x;
            bits[i].b = x;
            bits.insert(i + 1, second);
            return s;
        }
        acc += len;
    }
    acc
}

/// The place `s` mm along a walk, where two of its bits meet.
fn point_at(bits: &[Bit], s: f64) -> Pt {
    let mut acc = 0.0;
    for b in bits {
        if s <= acc + EPS {
            return b.a;
        }
        acc += bit_len(b);
    }
    bits.last().map_or((0.0, 0.0), |b| b.b)
}

fn set_fates(bits: &mut [Bit], fate: impl Fn(f64) -> Fate) {
    let mut acc = 0.0;
    for b in bits.iter_mut() {
        let len = bit_len(b);
        b.fate = fate(acc + len / 2.0);
        acc += len;
    }
}

impl<'a> Work<'a> {
    fn new(rd: &'a Read, sc: &'a Scene) -> Work<'a> {
        let b = &rd.board;
        let d = &b.doc;
        let (mut pcs, mut vias) = (Vec::new(), Vec::new());
        let last = b.copper.len() - 1;
        for k in d.lists(b.root) {
            match d.head(k) {
                "segment" | "arc" => {
                    let (Some(a), Some(e), Some(w)) = (b.xy(k, "start"), b.xy(k, "end"), b.len(k, "width")) else { continue };
                    let (Some(layer), net) = (b.cu(&b.layer_of(k)), b.net_of(k)) else { continue };
                    if w <= 0 || net.is_empty() {
                        continue;
                    }
                    let f = |p: (i64, i64)| (mm(p.0), mm(p.1));
                    pcs.push(Pc { id: k, net, layer, a: f(a), b: f(e), mid: b.xy(k, "mid").map(f), w: mm(w) });
                }
                "via" => {
                    let (Some(at), Some(size)) = (b.xy(k, "at"), b.len(k, "size")) else { continue };
                    let net = b.net_of(k);
                    if size <= 0 || net.is_empty() {
                        continue;
                    }
                    let span = b.cu_layers(k);
                    let (lo, hi) = (span.first().copied().unwrap_or(0), span.last().copied().unwrap_or(last));
                    vias.push(Via { id: k, net, at: (mm(at.0), mm(at.1)), size: mm(size), lo, hi });
                }
                _ => {}
            }
        }
        Work { rd, sc, pcs, vias }
    }

    fn pad_net(&self, p: usize) -> &str {
        &self.sc.nets[self.sc.pads[p].net as usize].name
    }

    fn pad_on(&self, p: usize, l: usize) -> bool {
        let pad = &self.sc.pads[p];
        pad.tht || if pad.back { l == self.sc.layers.len() - 1 } else { l == 0 }
    }

    /// Does the via stand whole inside a pad of its own net (its edge, at sixteen places round it)?
    fn in_own_pad(&self, v: &Via) -> bool {
        let r = v.size / 2.0 - EPS;
        (0..self.sc.pads.len()).any(|p| {
            let pad = &self.sc.pads[p];
            pad.net != 0 && self.pad_net(p) == v.net && (v.lo..=v.hi).any(|l| self.pad_on(p, l)) && pad.shape.dist(v.at.0, v.at.1) == 0.0 && (0..16).all(|k| {
                let t = k as f64 * std::f64::consts::PI / 8.0;
                pad.shape.dist(v.at.0 + r * t.cos(), v.at.1 + r * t.sin()) == 0.0
            })
        })
    }

    /// Is the place in a pour of the net on the layer (its fill where it has one, else its outline)?
    fn in_pour(&self, f: Pt, net: &str, l: usize) -> bool {
        self.sc.copper.zones.iter().filter(|z| z.layer == l && self.sc.nets[z.net as usize].name == net).any(|z| {
            if z.fill.is_empty() {
                super::num::inside(&z.outline, f) && !z.holes.iter().any(|h| super::num::inside(h, f))
            } else {
                z.fill.iter().any(|i| super::num::inside(&i.outline, f) && !i.holes.iter().any(|h| super::num::inside(h, f)))
            }
        })
    }

    /// The trim (`trim_tails`): each piece of the named nets as it stands once its tails are off (None:
    /// gone), and which vias stay. With `list`, nothing is taken: the loose ends as the board is are
    /// listed.
    #[allow(clippy::type_complexity)]
    fn tails(&self, nets: &[String], spare: &[(String, f64, f64, String)], came: Option<&Came>, mut list: Option<&mut Vec<(String, f64, f64, String)>>) -> (Vec<Option<(Pt, Pt)>>, Vec<bool>, Vec<(usize, Pt)>) {
        let sc = self.sc;
        let taps: Vec<(f64, f64, f64, f64)> = sc.keepouts.iter().filter(|k| k.name.starts_with("tap ")).filter_map(|k| super::shapes::bbox(&k.poly)).collect();
        let in_tap = |p: Pt| taps.iter().any(|b| p.0 >= b.0 - 0.05 && p.0 <= b.2 + 0.05 && p.1 >= b.1 - 0.05 && p.1 <= b.3 + 0.05);
        // each piece as it now stands: its ends, or None once it is gone
        let mut now: Vec<Option<(Pt, Pt)>> = self.pcs.iter().map(|p| Some((p.a, p.b))).collect();
        let mut via_on: Vec<bool> = vec![true; self.vias.len()];
        // where a straight piece is made two: (the piece, the place)
        let mut cuts: Vec<(usize, Pt)> = Vec::new();
        let mine: Vec<usize> = (0..self.pcs.len()).filter(|&i| nets.contains(&self.pcs[i].net)).collect();
        let fixed = |i: usize| self.rd.board.locked(self.pcs[i].id) || (in_tap(self.pcs[i].a) && in_tap(self.pcs[i].b));
        let pts = |i: usize, e: (Pt, Pt)| match (arc_mid(&self.pcs[i], e), self.pcs[i].mid) {
            (Some(m), _) => arc_pts(e.0, m, e.1, 0.002),
            (None, Some(_)) => line(&self.pcs[i]),
            (None, None) => vec![e.0, e.1],
        };
        let t_of = |e: (Pt, Pt), q: Pt| {
            let (dx, dy) = (e.1 .0 - e.0 .0, e.1 .1 - e.0 .1);
            (((q.0 - e.0 .0) * dx + (q.1 - e.0 .1) * dy) / (dx * dx + dy * dy).max(1e-18)).clamp(0.0, 1.0)
        };
        let at = |e: (Pt, Pt), t: f64| (e.0 .0 + (e.1 .0 - e.0 .0) * t, e.0 .1 + (e.1 .1 - e.0 .1) * t);
        // After a move (`came`): copper that lies on copper of its own net is not written. A straight
        // piece the route laid (one that did not stand through the lifts) goes where it lies along
        // another straight piece of its net and layer that is at least as wide, middle line on middle
        // line: all of it, or from an end as far in as it lies so. What it was laid to reach is joined
        // by the piece under it, and it ends on that piece. (One after another, each against the pieces
        // as they then stand: of two the route laid on each other one goes.)
        // (the pieces that stood through the lifts, each the once: a piece written a second time on one
        // of them is the route's)
        let mut stood = vec![false; self.pcs.len()];
        if let Some(c) = came {
            let mut left = vec![true; c.stands.len()];
            for &i in &mine {
                let p = &self.pcs[i];
                let k = (0..c.stands.len()).find(|&k| {
                    let s = &c.stands[k];
                    left[k] && s.0 == p.net && s.1 == p.layer && s.4 == p.mid.is_some() && ((near(s.2, p.a) < 1e-4 && near(s.3, p.b) < 1e-4) || (near(s.2, p.b) < 1e-4 && near(s.3, p.a) < 1e-4))
                });
                if let Some(k) = k {
                    (left[k], stood[i]) = (false, true);
                }
            }
            for &i in &mine {
                let (Some(e), p) = (now[i], &self.pcs[i]) else { continue };
                let len = near(e.0, e.1);
                if p.mid.is_some() || len < 1e-3 || fixed(i) || stood[i] {
                    continue;
                }
                let (ux, uy) = ((e.1 .0 - e.0 .0) / len, (e.1 .1 - e.0 .1) / len);
                // (how far along it a place is, in mm, and how far off its line)
                let along = |q: Pt| (q.0 - e.0 .0) * ux + (q.1 - e.0 .1) * uy;
                let off = |q: Pt| ((q.0 - e.0 .0) * uy - (q.1 - e.0 .1) * ux).abs();
                let mut on: Vec<(f64, f64)> = Vec::new();
                for &j in &mine {
                    let (Some(f), q) = (now[j], &self.pcs[j]) else { continue };
                    if j == i || q.mid.is_some() || q.net != p.net || q.layer != p.layer || q.w < p.w - EPS || off(f.0) > 1e-3 || off(f.1) > 1e-3 {
                        continue;
                    }
                    let (lo, hi) = (along(f.0).min(along(f.1)).max(0.0), along(f.0).max(along(f.1)).min(len));
                    if hi - lo > 1e-3 {
                        on.push((lo, hi));
                    }
                }
                on.sort_by(|a, b| a.partial_cmp(b).unwrap());
                // (from each end, as far in as the pieces under it reach without a gap)
                let (mut a, mut b) = (0.0, len);
                for &(lo, hi) in &on {
                    if lo <= a + 1e-3 {
                        a = a.max(hi);
                    }
                }
                for &(lo, hi) in on.iter().rev() {
                    if hi >= b - 1e-3 {
                        b = b.min(lo);
                    }
                }
                if a == 0.0 && b == len {
                    continue;
                }
                now[i] = (b - a > 1e-3).then(|| (at(e, a / len), at(e, b / len)));
            }
        }
        loop {
            let mut changed = false;
            for &i in &mine {
                let Some(e) = now[i] else { continue };
                if fixed(i) {
                    continue;
                }
                let p = &self.pcs[i];
                let spared = |f: Pt| spare.iter().any(|s| s.0 == p.net && s.3 == sc.layers[p.layer] && near((s.1, s.2), f) < 1e-3);
                // (KiCad's reach for an end: half the width of a straight track, nothing for an arc)
                let ha = if p.mid.is_some() { 0.0 } else { p.w / 2.0 };
                let within = |d: f64, more: f64| d == 0.0 || d < more + ha - EPS;
                // what the piece stands on, as places along it (0 its start, 1 its end), and which other
                // piece it is (None: a pad, a via, a pour)
                let mut ts: Vec<(f64, Option<usize>)> = Vec::new();
                let my = pts(i, e);
                // (of a track the route laid, on a piece that stood: the track joins it where it ends,
                // not where it runs by. `tip`: an end of a laid piece that no other laid piece goes on
                // from; `on_line`: how near a middle line counts as on it, an arc's as it is drawn here
                // and by the route)
                let tip = |j: usize, c: Pt| !mine.iter().any(|&o| o != j && !stood[o] && self.pcs[o].net == self.pcs[j].net && self.pcs[o].layer == self.pcs[j].layer && now[o].map_or(false, |g| near(g.0, c) < 1e-3 || near(g.1, c) < 1e-3));
                let on_line = |arc: bool| if arc { 0.01 } else { 1e-3 };
                let laid_on_stood = |j: usize| came.is_some() && stood[i] && !stood[j];
                let curve = Curve::of(p, e);
                let along = |q: Pt| curve.as_ref().map_or_else(|| t_of(e, q), |c| c.t_of(q));
                let spot = |t: f64| curve.as_ref().map_or_else(|| at(e, t), |c| c.at(t));
                for q in 0..sc.pads.len() {
                    let pad = &sc.pads[q];
                    if pad.net == 0 || self.pad_net(q) != p.net || !self.pad_on(q, p.layer) || !my.windows(2).any(|s| within(pad.shape.dist_seg(s[0], s[1]), 0.0)) {
                        continue;
                    }
                    for (f, t) in [(e.0, 0.0), (e.1, 1.0)] {
                        if within(pad.shape.dist(f.0, f.1), 0.0) {
                            ts.push((t, None));
                        }
                    }
                    // (and along the piece: the first and the last place of it in the pad's copper, or,
                    // of one that only comes within its reach, within that)
                    // (one that ends in the pad's copper stands on the pad at that end: what of it is
                    // in the pad besides joins nothing the pad does not)
                    if [e.0, e.1].iter().any(|f| pad.shape.dist(f.0, f.1) == 0.0) {
                        continue;
                    }
                    let near_it: Vec<(f64, f64)> = (0..=400).map(|k| k as f64 / 400.0).map(|t| (t, pad.shape.dist(spot(t).0, spot(t).1))).filter(|x| within(x.1, 0.0)).collect();
                    let deep: Vec<f64> = near_it.iter().filter(|x| x.1 == 0.0).map(|x| x.0).collect();
                    let inside: Vec<f64> = if deep.is_empty() { near_it.iter().map(|x| x.0).collect() } else { deep };
                    ts.extend(inside.first().into_iter().chain(inside.last()).map(|t| (*t, None)));
                }
                for (vi, v) in self.vias.iter().enumerate() {
                    if via_on[vi] && v.net == p.net && v.lo <= p.layer && p.layer <= v.hi && within(dist_line(v.at, &my), v.size / 2.0) {
                        for (f, t) in [(e.0, 0.0), (e.1, 1.0)] {
                            if within(near(f, v.at), v.size / 2.0) {
                                ts.push((t, None));
                            }
                        }
                        ts.push((along(v.at), None));
                    }
                }
                for &j in &mine {
                    let (Some(f), q) = (now[j], &self.pcs[j]) else { continue };
                    if j == i || q.net != p.net || q.layer != p.layer {
                        continue;
                    }
                    let theirs = pts(j, f);
                    // an end of this piece on their copper, or (an arc's) an end of a straight one of theirs on it
                    for (c, t) in [(e.0, 0.0), (e.1, 1.0)] {
                        if near(c, f.0).min(near(c, f.1)) < 1e-3 {
                            // (end to end: held, whatever else)
                            ts.push((t, None));
                        } else if within(dist_line(c, &theirs), q.w / 2.0) || (q.mid.is_none() && (near(c, f.0).min(near(c, f.1)) < (p.w + q.w) / 2.0 - EPS)) {
                            ts.push((t, Some(j)));
                        }
                    }
                    // an end of theirs on this piece's copper, and where the two middle lines cross
                    for c in [f.0, f.1] {
                        if dist_line(c, &my) < p.w / 2.0 + if q.mid.is_some() { 0.0 } else { q.w / 2.0 } - EPS {
                            if laid_on_stood(j) && dist_line(c, &my) >= on_line(p.mid.is_some()) && !tip(j, c) {
                                continue;
                            }
                            ts.push((along(c), Some(j)));
                        }
                    }
                    for a in my.windows(2) {
                        for b in theirs.windows(2) {
                            let (rx, ry, qx, qy) = (a[1].0 - a[0].0, a[1].1 - a[0].1, b[1].0 - b[0].0, b[1].1 - b[0].1);
                            let den = rx * qy - ry * qx;
                            if den.abs() > 1e-12 {
                                let u = ((b[0].0 - a[0].0) * qy - (b[0].1 - a[0].1) * qx) / den;
                                let v = ((b[0].0 - a[0].0) * ry - (b[0].1 - a[0].1) * rx) / den;
                                if (0.0..=1.0).contains(&u) && (0.0..=1.0).contains(&v) {
                                    // (a straight piece is its one line: how far along that is how far along it)
                                    ts.push((if curve.is_some() { along((a[0].0 + rx * u, a[0].1 + ry * u)) } else { u }, Some(j)));
                                }
                            }
                        }
                    }
                }
                for (f, t) in [(e.0, 0.0), (e.1, 1.0)] {
                    if self.in_pour(f, &p.net, p.layer) {
                        ts.push((t, None));
                    }
                }
                // which end is loose, as KiCad's DRC counts it (TestTrackEndpointDangling): each thing
                // joined to the piece counts for the end it is on, within half the piece's width; a
                // track that is on both ends counts for the one its own nearer end is at; a pad, a via
                // or a pour on both ends holds the piece whole
                let len = poly_len(&my).max(EPS);
                let here = |x: f64, t: f64| (x - t).abs() * len < 1e-4;
                let acc = p.w / 2.0;
                let ends = [e.0, e.1];
                // (a pad or a via the piece stands in holds no end of it that is out of its copper, by
                // that end's reach: what is past the pad or the via carries nothing. `in_one`: one that
                // has both ends in its copper, which holds the piece only with something else on it)
                let mut in_one = false;
                // (an end the lifts left on nothing is where a join may end. Copper that only comes
                // within its reach has not joined it: it is held by what it ends on, a track's end
                // or middle line, a pad's or a via's copper)
                let cut = ends.map(|f| stood[i] && came.map_or(false, |c| c.bare.iter().any(|s| s.0 == p.net && s.3 == sc.layers[p.layer] && near((s.1, s.2), f) < 1e-3)));
                let mut st = ([0usize; 2], [false; 2], false);
                let mut both: Vec<usize> = Vec::new();
                fn one(h: [bool; 2], st: &mut ([usize; 2], [bool; 2], bool)) {
                    match h {
                        [true, true] => st.2 = true,
                        [true, false] => (st.0[0], st.1[0]) = (st.0[0] + 1, true),
                        [false, true] => (st.0[1], st.1[1]) = (st.0[1] + 1, true),
                        _ => {}
                    }
                }
                for q in 0..sc.pads.len() {
                    let pad = &sc.pads[q];
                    if pad.net == 0 || self.pad_net(q) != p.net || !self.pad_on(q, p.layer) {
                        continue;
                    }
                    let d = ends.map(|f| pad.shape.dist(f.0, f.1));
                    // (joined to it: a straight track by its width, an arc by its end's own point)
                    if (0..2).any(|k| d[k] == 0.0 || (p.mid.is_none() && d[k] < acc - EPS)) {
                        let stands_in = d[0] == 0.0 || d[1] == 0.0 || my.windows(2).any(|s| pad.shape.dist_seg(s[0], s[1]) == 0.0);
                        if d[0] == 0.0 && d[1] == 0.0 {
                            in_one = true;
                        } else {
                            one([0, 1].map(|k| d[k] == 0.0 || (!stands_in && !cut[k] && d[k] < acc - EPS)), &mut st);
                        }
                    }
                }
                for (vi, v) in self.vias.iter().enumerate() {
                    if via_on[vi] && v.net == p.net && v.lo <= p.layer && p.layer <= v.hi {
                        let d = ends.map(|f| near(f, v.at) - v.size / 2.0);
                        if (0..2).any(|k| d[k] < if p.mid.is_none() { acc } else { 0.0 } - EPS) {
                            let stands_in = dist_line(v.at, &my) < v.size / 2.0 - EPS;
                            if d[0] < EPS && d[1] < EPS {
                                in_one = true;
                            } else {
                                // (an end the lifts left on nothing, in the copper of a via: the via joins
                                // the track where it is nearest the via's middle, and what goes on past
                                // that carries nothing. An end that stops short of the middle is that place)
                                one([0, 1].map(|k| (d[k] < EPS && (!cut[k] || here(along(v.at), k as f64))) || (!stands_in && !cut[k] && d[k] < acc - EPS)), &mut st);
                            }
                        }
                    }
                }
                one(ends.map(|f| self.in_pour(f, &p.net, p.layer)), &mut st);
                for &j in &mine {
                    let (Some(f), q) = (now[j], &self.pcs[j]) else { continue };
                    if j == i || q.net != p.net || q.layer != p.layer {
                        continue;
                    }
                    let theirs = pts(j, f);
                    let d = ends.map(|c| dist_line(c, &theirs) - q.w / 2.0);
                    let (pa, qa) = (if p.mid.is_none() { acc } else { 0.0 }, if q.mid.is_none() { q.w / 2.0 } else { 0.0 });
                    let joined = d.iter().any(|d| *d < pa - EPS) || [f.0, f.1].iter().any(|c| dist_line(*c, &my) - acc < qa - EPS);
                    if !joined {
                        continue;
                    }
                    let h = d.map(|d| d < acc - EPS);
                    let h = [0, 1].map(|k| h[k] && (!cut[k] || stood[j] || dist_line(ends[k], &theirs) < on_line(q.mid.is_some()) || [f.0, f.1].iter().any(|c| near(ends[k], *c) < acc - EPS && tip(j, *c))));
                    if h == [true, true] {
                        // (in whole nanometres, as KiCad counts it: a tie is the far end's)
                        let nm = |p: Pt| ((p.0 * 1e6).round(), (p.1 * 1e6).round());
                        let to = |c: Pt| [f.0, f.1].iter().chain(cuts.iter().filter(|x| x.0 == j).map(|x| &x.1)).map(|x| (nm(*x).0 - nm(c).0).hypot(nm(*x).1 - nm(c).1).trunc()).fold(f64::MAX, f64::min);
                        let k = usize::from(to(e.0) >= to(e.1));
                        (st.0[k], st.1) = (st.0[k] + 1, [true, true]);
                        both.push(j);
                    } else {
                        // (a track that is joined to the piece further back holds no end of it by its
                        // width: what is past the joint carries nothing. One that ends there does)
                        if let Some(k) = h.iter().position(|x| *x) {
                            let butt = near(ends[k], f.0).min(near(ends[k], f.1)) < 1e-3;
                            if !butt && ts.iter().any(|&(t, who)| who == Some(j) && !here(t, k as f64)) {
                                continue;
                            }
                        }
                        one(h, &mut st);
                    }
                }
                let (cnt, any, fine) = st;
                let fine = fine || (in_one && cnt[0] + cnt[1] > 0);
                let mut bare = [false; 2];
                for k in 0..2 {
                    if fine || cnt[k] > 0 || spared(ends[k]) {
                        continue;
                    }
                    if !any[k] {
                        bare[k] = true;
                        continue;
                    }
                    // an end that is only on tracks counted for the other end
                    if let Some(found) = list.as_mut() {
                        found.push((p.net.clone(), ends[k].0, ends[k].1, sc.layers[p.layer].clone()));
                        continue;
                    }
                    // on the middle of a straight track: that track is made two there, and the end is on an end
                    let on = mine.iter().copied().find(|&j| {
                        let (Some(f), q) = (now[j], &self.pcs[j]) else { return false };
                        j != i && q.mid.is_none() && q.net == p.net && q.layer == p.layer && !fixed(j) && dist_line(ends[k], &[f.0, f.1]) < 1e-3 && [f.0, f.1].iter().chain(cuts.iter().filter(|x| x.0 == j).map(|x| &x.1)).all(|c| near(*c, ends[k]) > q.w)
                    });
                    if let Some(j) = on {
                        cuts.push((j, ends[k]));
                        changed = true;
                    } else {
                        // a spur back onto what it came from: all of that is joined without it, each
                        // piece meeting at the spur's other end or, end to end, another that does (a
                        // corner's lead-in, shorter than a track's reach, is on the straight piece
                        // past its arc too). It joins nothing
                        let meets = |j: usize, c: Pt| now[j].map_or(false, |f| [f.0, f.1].iter().chain(cuts.iter().filter(|x| x.0 == j).map(|x| &x.1)).any(|x| near(*x, c) < 1e-3));
                        let mut held: Vec<usize> = both.iter().copied().filter(|&j| meets(j, ends[1 - k])).collect();
                        while let Some(j) = both.iter().copied().find(|j| !held.contains(j) && held.iter().any(|&o| now[o].map_or(false, |f| meets(*j, f.0) || meets(*j, f.1)))) {
                            held.push(j);
                        }
                        if held.len() == both.len() {
                            now[i] = None;
                            changed = true;
                        } else {
                            // (a track of those is joined to it on the way: the end goes back to
                            // there, as an end on nothing does)
                            bare[k] = true;
                        }
                    }
                }
                if now[i].is_none() {
                    continue;
                }
                let (la, lb) = (bare[0], bare[1]);
                // (what a loose end is on does not hold the piece)
                let ts: Vec<f64> = ts.iter().filter(|(x, _)| !(la && here(*x, 0.0)) && !(lb && here(*x, 1.0))).map(|(x, _)| *x).collect();
                if !la && !lb {
                    continue;
                }
                let (lo, hi) = (ts.iter().cloned().fold(f64::MAX, f64::min), ts.iter().cloned().fold(f64::MIN, f64::max));
                let keep = if ts.is_empty() {
                    None
                } else {
                    let (t0, t1) = (if la { lo } else { 0.0 }, if lb { hi } else { 1.0 });
                    let long = curve.as_ref().map_or_else(|| near(at(e, t0), at(e, t1)), |c| (t1 - t0) * c.len());
                    (long > p.w / 2.0).then(|| (spot(t0), spot(t1)))
                };
                if let Some(found) = list.as_mut() {
                    for (l, f) in [(la, e.0), (lb, e.1)] {
                        if l {
                            found.push((p.net.clone(), f.0, f.1, sc.layers[p.layer].clone()));
                        }
                    }
                    continue;
                }
                now[i] = keep;
                changed = true;
            }
            for (vi, v) in self.vias.iter().enumerate() {
                if !via_on[vi] || !nets.contains(&v.net) || self.rd.board.locked(v.id) || in_tap(v.at) || spare.iter().any(|s| s.0 == v.net && s.3 == "*" && near((s.1, s.2), v.at) < 1e-3) {
                    continue;
                }
                let on_pad = (0..sc.pads.len()).any(|q| sc.pads[q].net != 0 && self.pad_net(q) == v.net && (v.lo..=v.hi).any(|l| self.pad_on(q, l)) && sc.pads[q].shape.dist(v.at.0, v.at.1) < v.size / 2.0 - EPS);
                // (by the pour's outline: its fill is as the board came, with a hole wherever other copper
                // stood then, and a via the route laid down into the pour may stand in such a hole until
                // the board is refilled)
                let on_pour = (v.lo..=v.hi).any(|l| sc.copper.zones.iter().any(|z| z.layer == l && sc.nets[z.net as usize].name == v.net && super::num::inside(&z.outline, v.at) && !z.holes.iter().any(|h| super::num::inside(h, v.at))));
                // (KiCad: a via is dangling when all that is on it is on one layer. It goes only where the
                // tracks on it stay joined without it: each ends at its middle, or goes on end to end from
                // one that does)
                let on: Vec<(usize, (Pt, Pt))> = mine.iter().filter_map(|&j| now[j].filter(|f| self.pcs[j].net == v.net && v.lo <= self.pcs[j].layer && self.pcs[j].layer <= v.hi && dist_line(v.at, &pts(j, *f)) < v.size / 2.0 + self.pcs[j].w / 2.0 - EPS).map(|f| (j, f))).collect();
                let layers = on.iter().map(|(j, _)| self.pcs[*j].layer).fold(Vec::new(), |mut ls: Vec<usize>, l| {
                    if !ls.contains(&l) {
                        ls.push(l);
                    }
                    ls
                });
                let mut held: Vec<usize> = (0..on.len()).filter(|&k| near(on[k].1 .0, v.at).min(near(on[k].1 .1, v.at)) < 1e-3).collect();
                while let Some(k) = (0..on.len()).find(|k| !held.contains(k) && held.iter().any(|&h| [on[*k].1 .0, on[*k].1 .1].iter().any(|c| near(*c, on[h].1 .0).min(near(*c, on[h].1 .1)) < 1e-3))) {
                    held.push(k);
                }
                if on_pad || on_pour || layers.len() > 1 || (on.len() > 1 && held.len() < on.len()) {
                    continue;
                }
                if let Some(found) = list.as_mut() {
                    found.push((v.net.clone(), v.at.0, v.at.1, "*".to_string()));
                    continue;
                }
                via_on[vi] = false;
                changed = true;
            }
            if !changed {
                break;
            }
        }
        (now, via_on, cuts)
    }

    fn pad_name(&self, p: usize) -> String {
        format!("{}.{}", self.sc.pads[p].ref_, self.sc.pads[p].num)
    }

    /// The pad of the net a track's end at `f` lies on.
    fn pad_at(&self, f: Pt, net: &str, l: usize, half: f64) -> Option<usize> {
        (0..self.sc.pads.len()).find(|&p| self.sc.pads[p].net != 0 && self.pad_net(p) == net && self.pad_on(p, l) && self.sc.pads[p].shape.dist(f.0, f.1) < half - EPS)
    }

    fn via_at(&self, f: Pt, net: &str, l: usize, half: f64) -> Option<usize> {
        (0..self.vias.len()).find(|&v| self.vias[v].net == net && self.vias[v].lo <= l && l <= self.vias[v].hi && near(f, self.vias[v].at) < self.vias[v].size / 2.0 + half - EPS)
    }

    /// The other pieces of the net that end where piece `pi` ends at `f`: (the piece, whether by its start).
    fn ends_at(&self, f: Pt, pi: usize) -> Vec<(usize, bool)> {
        let p = &self.pcs[pi];
        let mut out = Vec::new();
        for (qi, q) in self.pcs.iter().enumerate().filter(|(qi, q)| *qi != pi && q.net == p.net && q.layer == p.layer) {
            let reach = (p.w + q.w) / 2.0 - EPS;
            if near(f, q.a) < reach {
                out.push((qi, true));
            } else if near(f, q.b) < reach {
                out.push((qi, false));
            }
        }
        out
    }

    /// Does another piece of the net run past where piece `pi` ends at `f`, not ending there?
    fn mid_at(&self, f: Pt, pi: usize) -> bool {
        let p = &self.pcs[pi];
        self.pcs.iter().enumerate().any(|(qi, q)| {
            let reach = (p.w + q.w) / 2.0 - EPS;
            qi != pi && q.net == p.net && q.layer == p.layer && near(f, q.a) >= reach && near(f, q.b) >= reach && dist_line(f, &line(q)) < reach
        })
    }

    /// What holds straight piece `pi` between `p0` and `e`, not at either: the nearest to `p0` of the
    /// pieces that end on it, the vias on it and the pads it runs over. (How far along, what.)
    fn tee(&self, pi: usize, p0: Pt, e: Pt) -> Option<(f64, Hold)> {
        let p = &self.pcs[pi];
        let len = near(p0, e);
        if len < EPS {
            return None;
        }
        let along = |q: Pt| ((q.0 - p0.0) * (e.0 - p0.0) + (q.1 - p0.1) * (e.1 - p0.1)) / len;
        let off = |q: Pt| seg_dist2(q.0, q.1, p0.0, p0.1, e.0, e.1).sqrt();
        let mut best: Option<(f64, Hold)> = None;
        let mut take = |t: f64, room: f64, h: Hold| {
            if t > room && t < len - room && best.map_or(true, |b| t < b.0) {
                best = Some((t, h));
            }
        };
        for (_, q) in self.pcs.iter().enumerate().filter(|(qi, q)| *qi != pi && q.net == p.net && q.layer == p.layer) {
            let reach = (p.w + q.w) / 2.0;
            for end in [q.a, q.b] {
                if off(end) < reach - EPS {
                    take(along(end), reach, Hold::Branch);
                }
            }
        }
        for (vi, v) in self.vias.iter().enumerate().filter(|(_, v)| v.net == p.net && v.lo <= p.layer && p.layer <= v.hi) {
            let reach = v.size / 2.0 + p.w / 2.0;
            if off(v.at) < reach - EPS {
                take(along(v.at), reach, Hold::Via(vi));
            }
        }
        for q in (0..self.sc.pads.len()).filter(|&q| self.sc.pads[q].net != 0 && self.pad_net(q) == p.net && self.pad_on(q, p.layer)) {
            let (s, half) = (&self.sc.pads[q].shape, p.w / 2.0);
            if s.dist_seg(p0, e) < half - EPS && s.dist(p0.0, p0.1) >= half - EPS && s.dist(e.0, e.1) >= half - EPS {
                take(along((self.sc.pads[q].x, self.sc.pads[q].y)).clamp(EPS * 2.0, len - EPS * 2.0), EPS, Hold::Pad(q));
            }
        }
        best
    }

    /// Along a track from `p0` on piece `start` toward its end `e`, piece by piece, to where it is held:
    /// the bits walked, what a piece held part way has left past there, what holds it, and where.
    fn walk(&self, start: usize, p0: Pt, e: Pt, seen: &mut Vec<usize>) -> (Vec<Bit>, Vec<Bit>, Hold, Pt) {
        let (mut cur, mut p0, mut e) = (start, p0, e);
        let (mut bits, mut rest) = (Vec::new(), Vec::new());
        loop {
            seen.push(cur);
            let pc = &self.pcs[cur];
            if pc.mid.is_none() {
                if let Some((t, hold)) = self.tee(cur, p0, e) {
                    let u = t / near(p0, e);
                    let x = (p0.0 + (e.0 - p0.0) * u, p0.1 + (e.1 - p0.1) * u);
                    bits.push(Bit { src: cur, a: p0, b: x, mid: None, fate: Fate::Keep, via: None });
                    rest.push(Bit { src: cur, a: x, b: e, mid: None, fate: Fate::Keep, via: None });
                    return (bits, rest, hold, x);
                }
            }
            bits.push(Bit { src: cur, a: p0, b: e, mid: pc.mid, fate: Fate::Keep, via: None });
            let half = pc.w / 2.0;
            if let Some(p) = self.pad_at(e, &pc.net, pc.layer, half) {
                return (bits, rest, Hold::Pad(p), e);
            }
            if let Some(v) = self.via_at(e, &pc.net, pc.layer, half) {
                // a via with one track more on it and nothing else is a place the track goes on through
                let (others, more) = self.on_via(v, cur);
                if others.len() == 1 && !more && !seen.contains(&others[0].0) {
                    let (q, by_start) = others[0];
                    bits.push(Bit { src: cur, a: self.vias[v].at, b: self.vias[v].at, mid: None, fate: Fate::Keep, via: Some(v) });
                    cur = q;
                    (p0, e) = if by_start { (self.pcs[q].a, self.pcs[q].b) } else { (self.pcs[q].b, self.pcs[q].a) };
                    continue;
                }
                return (bits, rest, Hold::Via(v), e);
            }
            let ends = self.ends_at(e, cur);
            let mid = self.mid_at(e, cur);
            if ends.is_empty() && !mid {
                return (bits, rest, Hold::Loose, e);
            }
            if ends.len() == 1 && !mid && !seen.contains(&ends[0].0) {
                let (q, by_start) = ends[0];
                cur = q;
                (p0, e) = if by_start { (self.pcs[q].a, self.pcs[q].b) } else { (self.pcs[q].b, self.pcs[q].a) };
                continue;
            }
            return (bits, rest, Hold::Branch, e);
        }
    }

    /// What is on a via besides the piece that came to it: the pieces that end on it (the piece, whether
    /// by its start), and whether anything more is (a track that runs past, a pad).
    fn on_via(&self, v: usize, came: usize) -> (Vec<(usize, bool)>, bool) {
        let via = &self.vias[v];
        let (mut ends, mut more) = (Vec::new(), false);
        for (qi, q) in self.pcs.iter().enumerate().filter(|(qi, q)| *qi != came && q.net == via.net && via.lo <= q.layer && q.layer <= via.hi) {
            let reach = via.size / 2.0 + q.w / 2.0 - EPS;
            if near(q.a, via.at) < reach {
                ends.push((qi, true));
            } else if near(q.b, via.at) < reach {
                ends.push((qi, false));
            } else if dist_line(via.at, &line(q)) < reach {
                more = true;
            }
        }
        more |= (0..self.sc.pads.len()).any(|p| self.sc.pads[p].net != 0 && self.pad_net(p) == via.net && (via.lo..=via.hi).any(|l| self.pad_on(p, l)) && self.sc.pads[p].shape.dist(via.at.0, via.at.1) < via.size / 2.0 - EPS);
        (ends, more)
    }

    /// Is the via on nothing but the piece that came to it: no other track, no pad?
    fn alone(&self, v: usize, came: usize) -> bool {
        let (ends, more) = self.on_via(v, came);
        ends.is_empty() && !more
    }

    /// The layer of the piece of a walk that ends (or, `after`, starts) `s` mm along it.
    fn layer_near(&self, bits: &[Bit], s: f64, after: bool) -> usize {
        let (mut acc, mut found) = (0.0, None);
        for b in bits.iter().filter(|b| b.via.is_none()) {
            let len = bit_len(b);
            if after && acc >= s - EPS {
                return self.pcs[b.src].layer;
            }
            if !after && acc + len <= s + EPS {
                found = Some(self.pcs[b.src].layer);
            }
            acc += len;
        }
        found.unwrap_or_else(|| self.pcs[bits.iter().rfind(|b| b.via.is_none()).map_or(0, |b| b.src)].layer)
    }

    /// The end of what a cut `s` mm along a walk leaves standing, as a guide's end: the via the cut
    /// is at, or the end of the piece before it (`after`: the start of the piece after it).
    fn kept_end(&self, bits: &[Bit], s: f64, after: bool) -> String {
        let mut acc = 0.0;
        for b in bits {
            if let Some(v) = b.via {
                if (acc - s).abs() <= EPS && b.fate == Fate::Keep {
                    return place(self.vias[v].at, None);
                }
            }
            acc += bit_len(b);
        }
        place(point_at(bits, s), Some(&self.sc.layers[self.layer_near(bits, s, after)]))
    }

    /// Where a track that is held ends, as a guide's end.
    fn end_of(&self, hold: Hold, at: Pt, layer: usize) -> String {
        match hold {
            Hold::Pad(p) => self.pad_name(p),
            Hold::Via(v) => place(self.vias[v].at, None),
            _ => place(at, Some(&self.sc.layers[layer])),
        }
    }

    /// One piece's text with its ends where they are now, and an id of its own when it is not the first
    /// made of that piece.
    fn item(&self, pc: &Pc, a: Pt, b: Pt, mid: Option<Pt>, nth: usize) -> String {
        let d = &self.rd.board.doc;
        let (s0, _) = d.span(pc.id);
        let mut text = d.raw(pc.id).to_string();
        let mut subs: Vec<(usize, usize, String)> = Vec::new();
        for (name, p) in [("start", Some(a)), ("end", Some(b)), ("mid", mid)] {
            if let (Some(k), Some(p)) = (d.find(pc.id, name), p) {
                let (x, y) = d.span(k);
                subs.push((x - s0, y - s0, format!("({} {} {})", name, num(p.0), num(p.1))));
            }
        }
        if nth > 0 {
            for name in ["uuid", "tstamp"] {
                if let (Some(k), Some(old)) = (d.find(pc.id, name), d.str_of(pc.id, name)) {
                    let (x, y) = d.span(k);
                    subs.push((x - s0, y - s0, d.raw(k).replace(old.as_ref(), &new_id(&old, nth))));
                }
            }
        }
        subs.sort_by(|p, q| q.0.cmp(&p.0));
        for (x, y, with) in subs {
            text.replace_range(x..y, &with);
        }
        text
    }

    /// The white space a node's line starts with.
    fn indent(&self, id: Id) -> String {
        let d = &self.rd.board.doc;
        let (s, _) = d.span(id);
        let t = d.text().as_bytes();
        let mut k = s;
        while k > 0 && matches!(t[k - 1], b' ' | b'\t') {
            k -= 1;
        }
        d.text()[k..s].to_string()
    }

    /// `(name x y ...)` moved by `by`, the rest of it kept.
    fn shifted(&self, id: Id, by: Pt) -> Option<String> {
        let d = &self.rd.board.doc;
        let (x, y) = (d.arg_num(id, 0)?, d.arg_num(id, 1)?);
        let more: String = d.kids(id).skip(3).map(|k| format!(" {}", d.raw(k))).collect();
        Some(format!("({} {} {}{})", d.head(id), num(x + by.0), num(y + by.1), more))
    }

    /// The edits the bits come to, and the copper that moved as it is.
    fn write(&self, all: &[Bit], vias: &[usize], by: Pt, edits: &mut Edits, rigid: &mut Vec<Rigid>) {
        let d = &self.rd.board.doc;
        let mut srcs: Vec<usize> = Vec::new();
        let mut vias: Vec<usize> = vias.to_vec();
        for b in all {
            if let Some(v) = b.via {
                match b.fate {
                    Fate::Lift => edits.remove(d, self.vias[v].id),
                    Fate::Move if !vias.contains(&v) => vias.push(v),
                    _ => {}
                }
                continue;
            }
            if !srcs.contains(&b.src) {
                srcs.push(b.src);
            }
        }
        for src in srcs {
            let pc = &self.pcs[src];
            // the piece's bits, those that lie on one line and share a fate as one
            let mut bs: Vec<Bit> = Vec::new();
            for b in all.iter().filter(|b| b.src == src && b.via.is_none()) {
                match bs.last_mut() {
                    Some(l) if l.fate == b.fate && l.mid.is_none() && b.mid.is_none() && near(l.b, b.a) < 1e-9 => l.b = b.b,
                    _ => bs.push(b.clone()),
                }
            }
            if bs.len() == 1 && bs[0].fate == Fate::Keep {
                continue;
            }
            let mut items = Vec::new();
            for b in bs.iter().filter(|b| b.fate != Fate::Lift && bit_len(b) > EPS) {
                let sh = |p: Pt| if b.fate == Fate::Move { (p.0 + by.0, p.1 + by.1) } else { p };
                items.push(self.item(pc, sh(b.a), sh(b.b), b.mid.map(sh), items.len()));
                if b.fate == Fate::Move {
                    for w in match b.mid {
                        Some(m) => arc_pts(sh(b.a), sh(m), sh(b.b), 0.01),
                        None => vec![sh(b.a), sh(b.b)],
                    }
                    .windows(2)
                    {
                        rigid.push(Rigid { net: pc.net.clone(), layer: Some(pc.layer), a: w[0], b: w[1], half: pc.w / 2.0 });
                    }
                }
            }
            if items.is_empty() {
                edits.remove(d, pc.id);
            } else {
                edits.replace(d, pc.id, items.join(&format!("\n{}", self.indent(pc.id))));
            }
        }
        for &v in &vias {
            let via = &self.vias[v];
            if let Some(with) = d.find(via.id, "at").and_then(|at| self.shifted(at, by).map(|w| (at, w))) {
                edits.replace(d, with.0, with.1);
            }
            let at = (via.at.0 + by.0, via.at.1 + by.1);
            rigid.push(Rigid { net: via.net.clone(), layer: None, a: at, b: at, half: via.size / 2.0 });
        }
    }

    fn part(&self, name: &str, by: Pt, lead: f64) -> Result<Scooted, String> {
        let d = &self.rd.board.doc;
        let pads: Vec<usize> = (0..self.sc.pads.len()).filter(|&p| self.sc.pads[p].ref_ == name).collect();
        let fp = d.lists(self.rd.board.root).filter(|k| matches!(d.head(*k), "footprint" | "module")).find(|&fp| {
            let r = d.all(fp, "property").find(|p| d.arg_str(*p, 0).as_deref() == Some("Reference")).and_then(|p| d.arg_str(p, 1)).or_else(|| d.all(fp, "fp_text").find(|t| d.arg_str(*t, 0).as_deref() == Some("reference")).and_then(|t| d.arg_str(t, 1)));
            r.as_deref() == Some(name)
        });
        let Some(fp) = fp else { return Err(format!("the board has no part {}", name)) };
        let mut edits = Edits::new();
        let at = d.find(fp, "at").or_else(|| d.find(fp, "transform").and_then(|t| d.find(t, "translate")));
        match at.and_then(|at| self.shifted(at, by).map(|w| (at, w))) {
            Some((at, with)) => edits.replace(d, at, with),
            None => return Err(format!("{} has no place on the board to move from", name)),
        }
        // (its own rule areas with it)
        for k in zone_points(d, fp) {
            if let Some(with) = self.shifted(k, by) {
                edits.replace(d, k, with);
            }
        }
        // what moves with the part: its pads, and the vias in them
        let in_pad = |v: &Via| pads.iter().any(|&p| self.sc.pads[p].net != 0 && self.pad_net(p) == v.net && (v.lo..=v.hi).any(|l| self.pad_on(p, l)) && self.sc.pads[p].shape.dist(v.at.0, v.at.1) <= 0.0);
        let mut vias: Vec<usize> = (0..self.vias.len()).filter(|&v| in_pad(&self.vias[v])).collect();
        // the tracks that leave them: (the piece, from which of its ends, the end of the guide there)
        let mut starts: Vec<(usize, Pt, Pt, String)> = Vec::new();
        let mut all: Vec<Bit> = Vec::new();
        let mut seen: Vec<usize> = Vec::new();
        for (pi, pc) in self.pcs.iter().enumerate() {
            let half = pc.w / 2.0;
            let on = |f: Pt| -> Option<String> {
                if let Some(&p) = pads.iter().find(|&&p| self.sc.pads[p].net != 0 && self.pad_net(p) == pc.net && self.pad_on(p, pc.layer) && self.sc.pads[p].shape.dist(f.0, f.1) < half - EPS) {
                    return Some(self.pad_name(p));
                }
                vias.iter().map(|&v| &self.vias[v]).find(|v| v.net == pc.net && v.lo <= pc.layer && pc.layer <= v.hi && near(f, v.at) < v.size / 2.0 + half - EPS).map(|v| place((v.at.0 + by.0, v.at.1 + by.1), None))
            };
            match (on(pc.a), on(pc.b)) {
                (Some(_), Some(_)) => {
                    seen.push(pi);
                    all.push(Bit { src: pi, a: pc.a, b: pc.b, mid: pc.mid, fate: Fate::Move, via: None });
                }
                (Some(from), None) => starts.push((pi, pc.a, pc.b, from)),
                (None, Some(from)) => starts.push((pi, pc.b, pc.a, from)),
                _ => {
                    // a track that runs over a pad of the part and on: it leaves the pad both ways
                    if let Some(&p) = pads.iter().find(|&&p| self.sc.pads[p].net != 0 && self.pad_net(p) == pc.net && self.pad_on(p, pc.layer) && line(pc).windows(2).any(|w| self.sc.pads[p].shape.dist_seg(w[0], w[1]) < half - EPS)) {
                        if pc.mid.is_some() {
                            return Err(format!("an arc of {} runs over {} and does not end on it: it is not cut there", pc.net, self.pad_name(p)));
                        }
                        let c = (self.sc.pads[p].x, self.sc.pads[p].y);
                        let len2 = (pc.b.0 - pc.a.0).powi(2) + (pc.b.1 - pc.a.1).powi(2);
                        let u = (((c.0 - pc.a.0) * (pc.b.0 - pc.a.0) + (c.1 - pc.a.1) * (pc.b.1 - pc.a.1)) / len2).clamp(0.0, 1.0);
                        let q = (pc.a.0 + (pc.b.0 - pc.a.0) * u, pc.a.1 + (pc.b.1 - pc.a.1) * u);
                        starts.push((pi, q, pc.a, self.pad_name(p)));
                        starts.push((pi, q, pc.b, self.pad_name(p)));
                    }
                }
            }
        }
        let (mut guides, mut nets, mut whole, mut cut_n) = (Vec::new(), Vec::new(), true, 0);
        for (pi, p0, e, from) in starts {
            let pc = &self.pcs[pi];
            // (a piece a walk from another pad of the part came along already)
            if seen.contains(&pi) && (near(p0, pc.a) < EPS || near(p0, pc.b) < EPS) {
                continue;
            }
            let (mut bits, rest, hold, at) = self.walk(pi, p0, e, &mut seen);
            let total: f64 = bits.iter().map(bit_len).sum();
            let came = bits.last().map_or(pi, |b| b.src);
            // held by nothing that stays: it moves as it is
            let with = match hold {
                Hold::Pad(p) => pads.contains(&p),
                Hold::Via(v) => vias.contains(&v) || self.alone(v, came),
                Hold::Loose => true,
                Hold::Branch => false,
            };
            if with {
                if let Hold::Via(v) = hold {
                    if !vias.contains(&v) {
                        vias.push(v);
                    }
                }
                set_fates(&mut bits, |_| Fate::Move);
                all.extend(bits);
                continue;
            }
            if !nets.contains(&pc.net) {
                nets.push(pc.net.clone());
            }
            // a net with a plane has no track to lay again: what the pad had to where it was held is
            // lifted, and the pad goes down to its plane as every pad of the net does
            if self.sc.nets.iter().any(|n| n.name == pc.net && n.plane.is_some()) {
                for b in bits.iter_mut().filter(|b| b.via.is_none()) {
                    b.fate = Fate::Lift;
                }
                all.extend(bits);
                all.extend(rest);
                continue;
            }
            let snap = pc.w.min(lead / 4.0);
            let c = if lead >= total - snap { total } else { cut(&mut bits, lead, snap) };
            set_fates(&mut bits, |m| if m < c { Fate::Lift } else { Fate::Keep });
            let last = bits.iter().rfind(|b| b.via.is_none()).map_or(pc.layer, |b| self.pcs[b.src].layer);
            let to = if c >= total - EPS { self.end_of(hold, at, last) } else { self.kept_end(&bits, c, true) };
            whole &= c >= total - EPS;
            all.extend(bits);
            all.extend(rest);
            guides.push(Guide { net: pc.net.clone(), from, to, through: Vec::new() });
            cut_n += 1;
        }
        let mut rigid = Vec::new();
        self.write(&all, &vias, by, &mut edits, &mut rigid);
        let moved = rigid.len();
        Ok(Scooted { text: edits.apply(d)?, guides, nets, rigid, whole, cut: cut_n, moved })
    }

    fn stretch(&self, net: &str, at: Pt, layer: Option<&str>, over: f64, by: Pt, lead: f64) -> Result<Scooted, String> {
        let d = &self.rd.board.doc;
        if !self.sc.nets.iter().any(|n| n.name == net) {
            return Err(format!("the board has no net {}", net));
        }
        let l = match layer {
            Some(l) => Some(self.sc.layers.iter().position(|n| n == l).ok_or_else(|| format!("the board has no copper layer {} (it has {})", l, self.sc.layers.join(", ")))?),
            None => None,
        };
        let found = self.pcs.iter().enumerate().filter(|(_, p)| p.net == net && l.map_or(true, |l| p.layer == l)).map(|(i, p)| (dist_line(at, &line(p)), i)).min_by(|a, b| a.0.partial_cmp(&b.0).unwrap());
        let Some((_, pi)) = found.filter(|f| f.0 <= 1.0) else {
            return Err(format!("{} has no track within 1 mm of ({}, {}){}", net, at.0, at.1, found.map_or(String::new(), |f| format!(": the nearest is {:.2} mm off", f.0))));
        };
        let pc = &self.pcs[pi];
        if self.sc.nets.iter().any(|n| n.name == net && n.plane.is_some()) {
            return Err(format!("{} has a plane, and its pads go down to it: no track of it is scooted", net));
        }
        let mut seen = Vec::new();
        // the track through the place, from where it is held on the one side to where on the other
        let (mut bits, mut rests, hl, pl, hr, pr);
        if pc.mid.is_some() {
            // (the place is on an arc: the walk starts where the arc starts)
            let (b, r, h, p) = self.walk(pi, pc.a, pc.b, &mut seen);
            (bits, rests, hr, pr) = (b, r, h, p);
            let back = self.ends_at(pc.a, pi);
            let half = pc.w / 2.0;
            if let Some(p) = self.pad_at(pc.a, &pc.net, pc.layer, half) {
                (hl, pl) = (Hold::Pad(p), pc.a);
            } else if let Some(v) = self.via_at(pc.a, &pc.net, pc.layer, half) {
                (hl, pl) = (Hold::Via(v), pc.a);
            } else if back.len() == 1 && !self.mid_at(pc.a, pi) {
                let (q, by_start) = back[0];
                let (p0, e) = if by_start { (self.pcs[q].a, self.pcs[q].b) } else { (self.pcs[q].b, self.pcs[q].a) };
                let (b, r, h, p) = self.walk(q, p0, e, &mut seen);
                let mut left: Vec<Bit> = b.into_iter().rev().map(|x| Bit { a: x.b, b: x.a, ..x }).collect();
                left.extend(bits);
                bits = left;
                rests.extend(r);
                (hl, pl) = (h, p);
            } else {
                (hl, pl) = (if back.is_empty() { Hold::Loose } else { Hold::Branch }, pc.a);
            }
        } else {
            let len2 = (pc.b.0 - pc.a.0).powi(2) + (pc.b.1 - pc.a.1).powi(2);
            let u = if len2 < 1e-18 { 0.0 } else { (((at.0 - pc.a.0) * (pc.b.0 - pc.a.0) + (at.1 - pc.a.1) * (pc.b.1 - pc.a.1)) / len2).clamp(0.0, 1.0) };
            let q = (pc.a.0 + (pc.b.0 - pc.a.0) * u, pc.a.1 + (pc.b.1 - pc.a.1) * u);
            let (lb, lr, h0, p0) = self.walk(pi, q, pc.a, &mut seen);
            let (rb, rr, h1, p1) = self.walk(pi, q, pc.b, &mut seen);
            bits = lb.into_iter().rev().map(|x| Bit { a: x.b, b: x.a, ..x }).collect();
            bits.extend(rb);
            bits.retain(|b| bit_len(b) > EPS);
            rests = lr;
            rests.extend(rr);
            (hl, pl, hr, pr) = (h0, p0, h1, p1);
        }
        let total: f64 = bits.iter().map(bit_len).sum();
        // how far along it the place is
        let mut q = 0.0;
        {
            let (mut acc, mut best) = (0.0, f64::MAX);
            for b in &bits {
                let pts = match b.mid {
                    Some(m) => arc_pts(b.a, m, b.b, 0.002),
                    None => vec![b.a, b.b],
                };
                for w in pts.windows(2) {
                    let len = near(w[0], w[1]);
                    let u = if len < EPS { 0.0 } else { (((at.0 - w[0].0) * (w[1].0 - w[0].0) + (at.1 - w[0].1) * (w[1].1 - w[0].1)) / (len * len)).clamp(0.0, 1.0) };
                    let dd = near(at, (w[0].0 + (w[1].0 - w[0].0) * u, w[0].1 + (w[1].1 - w[0].1) * u));
                    if dd < best {
                        (best, q) = (dd, acc + u * len);
                    }
                    acc += len;
                }
            }
        }
        // the stretch that moves, and a lead each side of it that is cut (none on a side that ends loose:
        // the track moves to its end there)
        let loose = |h: Hold| matches!(h, Hold::Loose);
        let snap = pc.w.min(lead / 4.0);
        let mut s0 = if loose(hl) { 0.0 } else { (q - over / 2.0).max(lead.min(q)) };
        let mut s1 = if loose(hr) { total } else { (q + over / 2.0).min(total - lead.min(total - q)) };
        s0 = cut(&mut bits, s0, snap);
        s1 = cut(&mut bits, s1, snap);
        if s1 - s0 < snap.max(EPS) {
            return Err(format!("the track of {} at ({}, {}) is {:.2} mm between what holds it: too short for a stretch of it to move with {} mm cut each side. Scoot what holds it", net, at.0, at.1, total, lead));
        }
        let c0 = if loose(hl) || s0 - lead <= snap { 0.0 } else { cut(&mut bits, s0 - lead, snap) };
        let c1 = if loose(hr) || s1 + lead >= total - snap { total } else { cut(&mut bits, s1 + lead, snap) };
        set_fates(&mut bits, |m| if m > s0 && m < s1 { Fate::Move } else if m > c0 && m < c1 { Fate::Lift } else { Fate::Keep });
        let sh = |p: Pt| (p.0 + by.0, p.1 + by.1);
        let mut guides = Vec::new();
        let name = |l: usize| self.sc.layers[l].clone();
        if !loose(hl) {
            let to = if c0 <= EPS { self.end_of(hl, pl, self.layer_near(&bits, 0.0, true)) } else { self.kept_end(&bits, c0, false) };
            guides.push(Guide { net: net.to_string(), from: place(sh(point_at(&bits, s0)), Some(&name(self.layer_near(&bits, s0, true)))), to, through: Vec::new() });
        }
        if !loose(hr) {
            let to = if c1 >= total - EPS { self.end_of(hr, pr, self.layer_near(&bits, total, false)) } else { self.kept_end(&bits, c1, true) };
            guides.push(Guide { net: net.to_string(), from: place(sh(point_at(&bits, s1)), Some(&name(self.layer_near(&bits, s1, false)))), to, through: Vec::new() });
        }
        let whole = c0 <= EPS && c1 >= total - EPS;
        let mut all = bits;
        all.extend(rests);
        let (mut edits, mut rigid) = (Edits::new(), Vec::new());
        self.write(&all, &[], by, &mut edits, &mut rigid);
        let (cut_n, moved) = (guides.len(), rigid.len());
        Ok(Scooted { text: edits.apply(d)?, guides, nets: vec![net.to_string()], rigid, whole, cut: cut_n, moved })
    }
}

/// The scoot as edits to the board that was read, with tracks cut `lead` mm back from what moves.
pub fn edit(rd: &Read, sc: &Scene, what: &What, by: Pt, lead: f64) -> Result<Scooted, String> {
    let w = Work::new(rd, sc);
    match what {
        What::Part(name) => w.part(name, by, lead),
        What::Stretch { net, at, layer, over } => w.stretch(net, *at, layer.as_deref(), *over, by, lead),
    }
}

/// The points of the rule areas a footprint carries: every `xy` of a zone's outlines and fills, and an
/// arc's three. Where the footprint is placed by `at` they are written in board coordinates
/// (`copper.rs` reads them so, as KiCad does), and they go with the part when it moves or turns.
fn zone_points(d: &Doc, fp: Id) -> Vec<Id> {
    fn walk(d: &Doc, k: Id, in_arc: bool, out: &mut Vec<Id>) {
        for c in d.lists(k) {
            match d.head(c) {
                "xy" => out.push(c),
                "start" | "mid" | "end" if in_arc => out.push(c),
                h => walk(d, c, h == "arc", out),
            }
        }
    }
    let mut out = Vec::new();
    if d.find(fp, "at").is_some() {
        for z in d.all(fp, "zone") {
            walk(d, z, false, &mut out);
        }
    }
    out
}

/// A part moved in the board's text and nothing else: where its pads were and are.
pub struct Moved {
    pub text: String,
    /// (REF.NUM, where it was, where it is)
    pub pads: Vec<(String, Pt, Pt)>,
    /// which pad of the scene each of those is (a footprint may have several pads of one name)
    pub idx: Vec<usize>,
    /// vias that stood in its pads and went with it
    pub vias: usize,
}

/// The part moved by `by`, with the vias that stand in its pads and the rule areas it carries. No
/// track is touched: the copper that came to it is left where it was, for a lift round the old and
/// the new places and a route to see to.
pub fn move_part(rd: &Read, sc: &Scene, name: &str, by: Pt) -> Result<Moved, String> {
    let w = Work::new(rd, sc);
    let d = &rd.board.doc;
    let pads: Vec<usize> = (0..sc.pads.len()).filter(|&p| sc.pads[p].ref_ == name).collect();
    let fp = d.lists(rd.board.root).filter(|k| matches!(d.head(*k), "footprint" | "module")).find(|&fp| {
        let r = d.all(fp, "property").find(|p| d.arg_str(*p, 0).as_deref() == Some("Reference")).and_then(|p| d.arg_str(p, 1)).or_else(|| d.all(fp, "fp_text").find(|t| d.arg_str(*t, 0).as_deref() == Some("reference")).and_then(|t| d.arg_str(t, 1)));
        r.as_deref() == Some(name)
    });
    let Some(fp) = fp else { return Err(format!("the board has no part {}", name)) };
    if rd.board.locked(fp) {
        return Err(format!("{} is locked", name));
    }
    let mut edits = Edits::new();
    let at = d.find(fp, "at").or_else(|| d.find(fp, "transform").and_then(|t| d.find(t, "translate")));
    match at.and_then(|at| w.shifted(at, by).map(|with| (at, with))) {
        Some((at, with)) => edits.replace(d, at, with),
        None => return Err(format!("{} has no place on the board to move from", name)),
    }
    // (its own rule areas with it)
    for k in zone_points(d, fp) {
        if let Some(with) = w.shifted(k, by) {
            edits.replace(d, k, with);
        }
    }
    let mut vias = 0;
    for v in w.vias.iter().filter(|v| pads.iter().any(|&p| sc.pads[p].net != 0 && w.pad_net(p) == v.net && (v.lo..=v.hi).any(|l| w.pad_on(p, l)) && sc.pads[p].shape.dist(v.at.0, v.at.1) <= 0.0)) {
        if let Some((at, with)) = d.find(v.id, "at").and_then(|at| w.shifted(at, by).map(|with| (at, with))) {
            edits.replace(d, at, with);
            vias += 1;
        }
    }
    Ok(Moved { text: edits.apply(d)?, pads: pads.iter().map(|&p| (w.pad_name(p), (sc.pads[p].x, sc.pads[p].y), (sc.pads[p].x + by.0, sc.pads[p].y + by.1))).collect(), idx: pads, vias })
}

/// How a group of parts is moved as one.
#[derive(Clone, Debug)]
pub enum Shift {
    /// slid by (dx, dy) mm, and turned by `turn` degrees (KiCad's sense, as a footprint's own angle
    /// counts) about `about`, or about the middle of the parts' places when none is given
    By { by: Pt, turn: f64, about: Option<Pt> },
    /// the first part named goes to this place and, when an angle is given, to this angle; the others
    /// keep their places against it
    To { at: Pt, rot: Option<f64> },
}

/// Where a footprint's place and angle stand in the board's text: `(at x y deg)`, or the house
/// format's `(transform (translate x y) (rotate deg) (scale sx sy))`, its place and its angle each
/// in a list of its own (`foot.rs` reads both). KiCad writes all three lists always, `(rotate 0)` for
/// a part that is not turned; a transform that has no rotate list is one KiCad did not write.
enum Seat {
    At(Id),
    Transform { place: Id, angle: Option<Id> },
}

/// The parts moved as one body in the board's text, with the vias that stand in their pads and the
/// rule areas they carry (`zone_points`). No track is touched. A turn turns each footprint about the
/// one point: its place, its own angle, and the angles its pads and texts carry (a footprint's
/// children state their angle with the footprint's in it). A footprint's place is written back in
/// the form it came in (`Seat`).
pub fn move_parts(rd: &Read, sc: &Scene, names: &[String], how: &Shift) -> Result<Moved, String> {
    let w = Work::new(rd, sc);
    let d = &rd.board.doc;
    let mut fps: Vec<(Id, Seat, Pt, f64)> = Vec::new();
    for name in names {
        let fp = d.lists(rd.board.root).filter(|k| matches!(d.head(*k), "footprint" | "module")).find(|&fp| {
            let r = d.all(fp, "property").find(|p| d.arg_str(*p, 0).as_deref() == Some("Reference")).and_then(|p| d.arg_str(p, 1)).or_else(|| d.all(fp, "fp_text").find(|t| d.arg_str(*t, 0).as_deref() == Some("reference")).and_then(|t| d.arg_str(t, 1)));
            r.as_deref() == Some(name.as_str())
        });
        let Some(fp) = fp else { return Err(format!("the board has no part {}", name)) };
        if rd.board.locked(fp) {
            return Err(format!("{} is locked", name));
        }
        let none = || format!("{} has no place on the board to move from", name);
        let (seat, xy, rot) = match (d.find(fp, "at"), d.find(fp, "transform")) {
            (Some(at), _) => (Seat::At(at), at, d.arg_num(at, 2).unwrap_or(0.0)),
            (None, Some(tr)) => {
                let Some(place) = d.find(tr, "translate") else { return Err(none()) };
                let angle = d.find(tr, "rotate");
                (Seat::Transform { place, angle }, place, angle.and_then(|a| d.arg_num(a, 0)).unwrap_or(0.0))
            }
            _ => return Err(none()),
        };
        let (Some(x), Some(y)) = (d.arg_num(xy, 0), d.arg_num(xy, 1)) else { return Err(none()) };
        fps.push((fp, seat, (x, y), rot));
    }
    // (no part named: the board as it is, nothing moved)
    let Some(first) = fps.first() else { return Ok(Moved { text: d.text().to_string(), pads: Vec::new(), idx: Vec::new(), vias: 0 }) };
    let (pivot, turn, by) = match how {
        Shift::By { by, turn, about } => (about.unwrap_or_else(|| (fps.iter().map(|f| f.2 .0).sum::<f64>() / fps.len() as f64, fps.iter().map(|f| f.2 .1).sum::<f64>() / fps.len() as f64)), *turn, *by),
        Shift::To { at, rot } => (first.2, rot.map_or(0.0, |r| r - first.3), (at.0 - first.2 .0, at.1 - first.2 .1)),
    };
    // (a footprint at angle a has its pad (px, py) at (x + px cos a + py sin a, y - px sin a + py cos a))
    let (sn, cs) = turn.to_radians().sin_cos();
    let xf = |p: Pt| -> Pt {
        let (dx, dy) = (p.0 - pivot.0, p.1 - pivot.1);
        (pivot.0 + dx * cs + dy * sn + by.0, pivot.1 - dx * sn + dy * cs + by.1)
    };
    let angle = |a: f64| {
        let a = (a + turn).rem_euclid(360.0);
        if a > 180.0 { a - 360.0 } else { a }
    };
    let mut edits = Edits::new();
    for (fp, seat, was, rot) in &fps {
        let (fp, to, a) = (*fp, xf(*was), angle(*rot));
        match *seat {
            Seat::At(at) => {
                let more: String = d.kids(at).skip(4).map(|k| format!(" {}", d.raw(k))).collect();
                edits.replace(d, at, if a == 0.0 && more.is_empty() { format!("(at {} {})", num(to.0), num(to.1)) } else { format!("(at {} {} {}{})", num(to.0), num(to.1), num(a), more) });
            }
            // (the place where it stood; the angle where it stood, and only where the part turns)
            Seat::Transform { place, angle: Some(list) } => {
                edits.replace(d, place, format!("(translate {} {})", num(to.0), num(to.1)));
                if turn != 0.0 {
                    edits.replace(d, list, format!("(rotate {})", num(a)));
                }
            }
            // (no angle stood there: a part that turns gains the list where KiCad writes it, after the
            // place, set off from it as the place is from what stands before it)
            Seat::Transform { place, angle: None } => {
                let before = &d.text()[..d.span(place).0];
                let gap = &before[before.trim_end().len()..];
                edits.replace(d, place, if turn == 0.0 { format!("(translate {} {})", num(to.0), num(to.1)) } else { format!("(translate {} {}){}(rotate {})", num(to.0), num(to.1), gap, num(a)) });
            }
        }
        if turn != 0.0 {
            for k in d.lists(fp).filter(|k| matches!(d.head(*k), "pad" | "property" | "fp_text")) {
                let Some(kat) = d.find(k, "at") else { continue };
                let (Some(x), Some(y)) = (d.arg_num(kat, 0), d.arg_num(kat, 1)) else { continue };
                let more: String = d.kids(kat).skip(4).map(|k| format!(" {}", d.raw(k))).collect();
                edits.replace(d, kat, format!("(at {} {} {}{})", num(x), num(y), num(angle(d.arg_num(kat, 2).unwrap_or(0.0))), more));
            }
        }
        // (its own rule areas with it, moved and turned as the part is)
        for k in zone_points(d, fp) {
            let (Some(x), Some(y)) = (d.arg_num(k, 0), d.arg_num(k, 1)) else { continue };
            let to = xf((x, y));
            edits.replace(d, k, format!("({} {} {})", d.head(k), num(to.0), num(to.1)));
        }
    }
    let pads: Vec<usize> = (0..sc.pads.len()).filter(|&p| names.iter().any(|n| *n == sc.pads[p].ref_)).collect();
    let mut vias = 0;
    for v in w.vias.iter().filter(|v| pads.iter().any(|&p| sc.pads[p].net != 0 && w.pad_net(p) == v.net && (v.lo..=v.hi).any(|l| w.pad_on(p, l)) && sc.pads[p].shape.dist(v.at.0, v.at.1) <= 0.0)) {
        if let Some(at) = d.find(v.id, "at") {
            let to = xf(v.at);
            let more: String = d.kids(at).skip(3).map(|k| format!(" {}", d.raw(k))).collect();
            edits.replace(d, at, format!("(at {} {}{})", num(to.0), num(to.1), more));
            vias += 1;
        }
    }
    Ok(Moved { text: edits.apply(d)?, pads: pads.iter().map(|&p| (w.pad_name(p), (sc.pads[p].x, sc.pads[p].y), xf((sc.pads[p].x, sc.pads[p].y)))).collect(), idx: pads, vias })
}

/// What a window lift took off the board.
#[derive(Clone)]
pub struct Lifted {
    /// the board's text with the copper lifted
    pub text: String,
    /// the nets that lost copper, in the order they were met
    pub nets: Vec<String>,
    /// pieces of track taken off whole or in part, and vias taken off
    pub tracks: usize,
    pub vias: usize,
    /// where a track was cut and what is left of it ends: (net, x, y, layer). Old copper of its net, which
    /// a route of the board joins again
    pub stumps: Vec<(String, f64, f64, String)>,
}

/// The copper within `reach` mm of each place lifted: every stretch of a track whose middle line is
/// within the reach, and every via whose copper is. A straight piece is cut where it crosses the
/// reach and what lies outside is kept as it is (a part of it shorter than the track is wide goes with
/// what is lifted); an arc with any of it inside goes whole. Copper that lies in a keep-out named
/// "tap ..." (both its ends in the keep-out's box; a via's middle) stays: a tap's run is the pin's
/// only copper, and is not a route's to lay again (the copper of the net of the pin the keep-out is
/// named for; another net's copper in the box is lifted like any). A via that stands whole inside a pad of its own net
/// stays too: it is the pad's (an exposed pad's vias to its plane). Nothing else on the board changes.
pub fn lift_window(rd: &Read, sc: &Scene, windows: &[(Pt, f64)]) -> Result<Lifted, String> {
    lift_window_sparing(rd, sc, windows, &[])
}

/// As `lift_window`, with the copper of the nets named in `spare` left where it lies.
pub fn lift_window_sparing(rd: &Read, sc: &Scene, windows: &[(Pt, f64)], spare: &[String]) -> Result<Lifted, String> {
    let all: Vec<Window> = windows.iter().map(|&(c, r)| (c, r, u32::MAX, None, None)).collect();
    lift(rd, sc, &all, spare, None)
}

/// A place a lift reaches round, the layers it reaches on (a bit a layer, the top the first: a track
/// on another layer stays, and a via whose span holds none of them), and a net whose copper it leaves
/// there (a pad's own). The reach is to copper: a via comes up where its own copper is within it, and
/// a piece of track where its edge is, its middle line within the reach and half its own width; what
/// is left of the piece has no copper nearer. With a shape (a pad as it stood) the reach is from that
/// shape in place of the point, and only track comes up: what stood on the pad, by its middle line.
/// A via there stays.
pub type Window = (Pt, f64, u32, Option<String>, Option<Shape>);

/// Where along a-b (0 to 1) the line is no further than `r` from a shape: looked for by steps much
/// shorter than a track is wide, each edge found between two steps.
fn in_shape(a: Pt, b: Pt, shape: &Shape, r: f64) -> Vec<(f64, f64)> {
    let n = ((near(a, b) / 0.02).ceil() as usize).max(1);
    let inside = |t: f64| shape.dist(a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t) <= r;
    let edge = |mut lo: f64, mut hi: f64| {
        let at_lo = inside(lo);
        for _ in 0..30 {
            let m = (lo + hi) / 2.0;
            if inside(m) == at_lo {
                lo = m;
            } else {
                hi = m;
            }
        }
        (lo + hi) / 2.0
    };
    let mut out = Vec::new();
    let mut from: Option<f64> = inside(0.0).then_some(0.0);
    for k in 1..=n {
        let (t0, t1) = ((k - 1) as f64 / n as f64, k as f64 / n as f64);
        match (from, inside(t1)) {
            (None, true) => from = Some(edge(t0, t1)),
            (Some(f), false) => {
                out.push((f, edge(t0, t1)));
                from = None;
            }
            _ => {}
        }
    }
    out.extend(from.map(|f| (f, 1.0)));
    out
}

/// The layers a pad has copper on, as a `Window`'s.
pub fn pad_mask(sc: &Scene, p: usize) -> u32 {
    let nl = sc.layers.len();
    if sc.pads[p].tht {
        (1u32 << nl) - 1
    } else if sc.pads[p].back {
        1 << (nl - 1)
    } else {
        1
    }
}

/// How far past its half diagonal (`corner`) a lift round pad `p`, set down at `at`, must reach so that
/// no other net's track or via it stands too near stays: the most that any such copper within its own
/// ask of the pad asks of it, by the measure `stands_near` takes (the check's: the rule between the two
/// nets on the layers they share, and the pad's own clearance), and never less than the board's
/// clearance, the reach the lift had before.
pub fn asks_round(sc: &Scene, p: usize, at: (f64, f64), corner: f64) -> f64 {
    let rules = crate::check::rules::Rules::new(sc);
    let pad = &sc.pads[p];
    let pm = pad_mask(sc, p);
    let need = |net: u16, common: u32| rules.between(pad.net, net, common).max(pad.clearance);
    let to_seg = |a: (f64, f64), b: (f64, f64)| {
        let (dx, dy) = (b.0 - a.0, b.1 - a.1);
        let len2 = dx * dx + dy * dy;
        let u = if len2 < 1e-18 { 0.0 } else { (((at.0 - a.0) * dx + (at.1 - a.1) * dy) / len2).clamp(0.0, 1.0) };
        hypot(a.0 + u * dx - at.0, a.1 + u * dy - at.1)
    };
    let mut most = sc.rules.clearance;
    for t in sc.copper.tracks.iter().filter(|t| (t.net != pad.net || pad.net == 0) && pm >> t.layer & 1 == 1) {
        let n = need(t.net, 1 << t.layer);
        if n <= most {
            continue;
        }
        let near = t.path.iter().any(|piece| {
            let pts = match piece {
                PathPiece::Line(v) => vec![(v[0], v[1]), (v[2], v[3])],
                PathPiece::Arc(v) => crate::geom::arc_points((v[0], v[1]), (v[2], v[3]), (v[4], v[5]), 0.005),
            };
            pts.windows(2).any(|w| to_seg(w[0], w[1]) - t.width / 2.0 < corner + n)
        });
        if near {
            most = n;
        }
    }
    for v in sc.copper.vias.iter().filter(|v| v.net != pad.net || pad.net == 0) {
        let common = pm & v.span.map_or(u32::MAX, |(a, z)| (a.min(z)..=a.max(z)).fold(0u32, |m, l| m | (1 << l)));
        if common == 0 {
            continue;
        }
        let n = need(v.net, common);
        if n > most && hypot(v.x - at.0, v.y - at.1) - v.size / 2.0 < corner + n {
            most = n;
        }
    }
    most
}

/// As `lift_window_sparing`, each place reaching only on its own layers: what a pad on one side of
/// the board is too near.
pub fn lift_at(rd: &Read, sc: &Scene, windows: &[Window], spare: &[String]) -> Result<Lifted, String> {
    lift(rd, sc, windows, spare, None)
}

/// Named copper of a net: its pieces of track, each by its two ends, and its vias, each by its middle.
pub type Named = (String, Vec<(Pt, Pt)>, Vec<Pt>);

/// As `lift_at`, of the named pieces of track only: each comes up where it is within a place's reach,
/// and no other copper does.
pub fn lift_at_named(rd: &Read, sc: &Scene, windows: &[Window], named: &[Named]) -> Result<Lifted, String> {
    lift(rd, sc, windows, &[], Some(named))
}

/// The taps' keep-outs ("tap REF.NUM ..."), each as its box and its pin's net: the run in one is that
/// net's, and a lift leaves it on the board.
pub fn tap_boxes(sc: &Scene) -> Vec<((f64, f64, f64, f64), Option<String>)> {
    let tap_net = |name: &str| name.split(' ').nth(1).and_then(|pin| sc.pads.iter().find(|p| format!("{}.{}", p.ref_, p.num) == pin)).map(|p| sc.nets[p.net as usize].name.clone());
    sc.keepouts.iter().filter(|k| k.name.starts_with("tap ")).filter_map(|k| super::shapes::bbox(&k.poly).map(|b| (b, tap_net(&k.name)))).collect()
}

/// Is this point of a net's copper in one of those boxes?
pub fn in_tap(taps: &[((f64, f64, f64, f64), Option<String>)], p: Pt, net: &str) -> bool {
    taps.iter().any(|(b, n)| n.as_deref().map_or(true, |n| n == net) && p.0 >= b.0 - 0.05 && p.0 <= b.2 + 0.05 && p.1 >= b.1 - 0.05 && p.1 <= b.3 + 0.05)
}

/// The named pieces of track and vias lifted whole, and nothing else (what `lift_window` never lifts
/// stays here too).
pub fn lift_named(rd: &Read, sc: &Scene, named: &[Named]) -> Result<Lifted, String> {
    lift(rd, sc, &[((0.0, 0.0), 1e9, u32::MAX, None, None)], &[], Some(named))
}

fn lift(rd: &Read, sc: &Scene, windows: &[Window], spare: &[String], only: Option<&[Named]>) -> Result<Lifted, String> {
    let same = |p: Pt, q: Pt| near(p, q) < 1e-6;
    let named_pc = |net: &str, a: Pt, b: Pt| only.map_or(true, |o| o.iter().any(|(n, segs, _)| n == net && segs.iter().any(|&(c, d)| (same(a, c) && same(b, d)) || (same(a, d) && same(b, c)))));
    let named_via = |net: &str, at: Pt| only.map_or(true, |o| o.iter().any(|(n, _, vias)| n == net && vias.iter().any(|&c| same(at, c))));
    let w = Work::new(rd, sc);
    let d = &rd.board.doc;
    let taps = tap_boxes(sc);
    let in_tap = |p: Pt, net: &str| in_tap(&taps, p, net);
    let mut out = Lifted { text: String::new(), nets: Vec::new(), tracks: 0, vias: 0, stumps: Vec::new() };
    let mut all: Vec<Bit> = Vec::new();
    for (pi, pc) in w.pcs.iter().enumerate() {
        if (in_tap(pc.a, &pc.net) && in_tap(pc.b, &pc.net)) || spare.contains(&pc.net) || !named_pc(&pc.net, pc.a, pc.b) {
            continue;
        }
        let layer = sc.layers[pc.layer].clone();
        if pc.mid.is_some() {
            let pts = line(pc);
            if windows.iter().any(|(c, r, m, own, shape)| m >> pc.layer & 1 == 1 && own.as_deref() != Some(pc.net.as_str()) && shape.as_ref().map_or_else(|| dist_line(*c, &pts) < *r + pc.w / 2.0, |s| pts.windows(2).any(|q| s.dist_seg(q[0], q[1]) <= *r))) {
                all.push(Bit { src: pi, a: pc.a, b: pc.b, mid: pc.mid, fate: Fate::Lift, via: None });
                out.tracks += 1;
                if !out.nets.contains(&pc.net) {
                    out.nets.push(pc.net.clone());
                }
            }
            continue;
        }
        // where along the piece (0 to 1) it is inside a window
        let (dx, dy) = (pc.b.0 - pc.a.0, pc.b.1 - pc.a.1);
        let len = hypot(dx, dy);
        if len < EPS {
            continue;
        }
        let mut inside: Vec<(f64, f64)> = Vec::new();
        for (c, r, _, _, shape) in windows.iter().filter(|w| w.2 >> pc.layer & 1 == 1 && w.3.as_deref() != Some(pc.net.as_str())) {
            if let Some(s) = shape {
                inside.extend(in_shape(pc.a, pc.b, s, *r));
                continue;
            }
            // |a + t (b - a) - c| = r, the reach and half the piece's own width
            let r = r + pc.w / 2.0;
            let (fx, fy) = (pc.a.0 - c.0, pc.a.1 - c.1);
            let (qa, qb, qc) = (len * len, 2.0 * (fx * dx + fy * dy), fx * fx + fy * fy - r * r);
            let disc = qb * qb - 4.0 * qa * qc;
            if disc <= 0.0 {
                continue;
            }
            let (t0, t1) = ((-qb - disc.sqrt()) / (2.0 * qa), (-qb + disc.sqrt()) / (2.0 * qa));
            if t1 > 0.0 && t0 < 1.0 {
                inside.push((t0.max(0.0), t1.min(1.0)));
            }
        }
        if inside.is_empty() {
            continue;
        }
        inside.sort_by(|p, q| p.0.partial_cmp(&q.0).unwrap());
        let mut spans: Vec<(f64, f64)> = Vec::new();
        for (t0, t1) in inside {
            match spans.last_mut() {
                // (what would be left between two windows, or at an end, shorter than the track is wide, goes too)
                Some(l) if t0 - l.1 < pc.w / len => l.1 = l.1.max(t1),
                _ => spans.push((if t0 < pc.w / len { 0.0 } else { t0 }, t1)),
            }
        }
        if let Some(l) = spans.last_mut() {
            if 1.0 - l.1 < pc.w / len {
                l.1 = 1.0;
            }
        }
        let at = |t: f64| (pc.a.0 + dx * t, pc.a.1 + dy * t);
        let mut t = 0.0;
        for (t0, t1) in spans {
            if t0 > t {
                all.push(Bit { src: pi, a: at(t), b: at(t0), mid: None, fate: Fate::Keep, via: None });
                out.stumps.push((pc.net.clone(), at(t0).0, at(t0).1, layer.clone()));
            }
            all.push(Bit { src: pi, a: at(t0), b: at(t1), mid: None, fate: Fate::Lift, via: None });
            if t1 < 1.0 {
                out.stumps.push((pc.net.clone(), at(t1).0, at(t1).1, layer.clone()));
            }
            t = t1;
        }
        if t < 1.0 {
            all.push(Bit { src: pi, a: at(t), b: pc.b, mid: None, fate: Fate::Keep, via: None });
        }
        out.tracks += 1;
        if !out.nets.contains(&pc.net) {
            out.nets.push(pc.net.clone());
        }
    }
    let mut edits = Edits::new();
    for v in w.vias.iter().filter(|v| !in_tap(v.at, &v.net) && !w.in_own_pad(v) && !spare.contains(&v.net) && named_via(&v.net, v.at) && windows.iter().any(|(c, r, m, own, shape)| shape.is_none() && own.as_deref() != Some(v.net.as_str()) && (v.lo..=v.hi).any(|l| m >> l & 1 == 1) && near(v.at, *c) < r + v.size / 2.0)) {
        edits.remove(d, v.id);
        out.vias += 1;
        if !out.nets.contains(&v.net) {
            out.nets.push(v.net.clone());
        }
    }
    w.write(&all, &[], (0.0, 0.0), &mut edits, &mut Vec::new());
    out.text = edits.apply(d)?;
    Ok(out)
}

/// What stands of a net's copper: its straight pieces (layer, width, the two ends), its arcs (the two
/// ends) and its vias (the middle).
pub struct Stands {
    pub net: String,
    pub lines: Vec<(usize, f64, Pt, Pt)>,
    pub arcs: Vec<(Pt, Pt)>,
    pub vias: Vec<Pt>,
}

/// Of each net named, only what stands is left on the board. A straight piece keeps the stretches of it
/// that stand (each given piece that lies on it, same layer and width) and loses the rest; an arc or a
/// via stays where one stands with the same ends or middle, and goes otherwise. A piece that stands
/// whole is not touched. Nothing else on the board changes.
pub fn lift_but(rd: &Read, sc: &Scene, stands: &[Stands]) -> Result<Lifted, String> {
    let same = |p: Pt, q: Pt| near(p, q) < 1e-6;
    let w = Work::new(rd, sc);
    let d = &rd.board.doc;
    let mut out = Lifted { text: String::new(), nets: Vec::new(), tracks: 0, vias: 0, stumps: Vec::new() };
    let mut all: Vec<Bit> = Vec::new();
    for (pi, pc) in w.pcs.iter().enumerate() {
        let Some(st) = stands.iter().find(|s| s.net == pc.net) else { continue };
        let mut gone = false;
        if pc.mid.is_some() {
            if !st.arcs.iter().any(|&(a, b)| (same(a, pc.a) && same(b, pc.b)) || (same(a, pc.b) && same(b, pc.a))) {
                all.push(Bit { src: pi, a: pc.a, b: pc.b, mid: pc.mid, fate: Fate::Lift, via: None });
                gone = true;
            }
        } else {
            let (dx, dy) = (pc.b.0 - pc.a.0, pc.b.1 - pc.a.1);
            let len = hypot(dx, dy);
            if len < EPS {
                continue;
            }
            // the stretches of it that stand: where along it (0 to 1) each begins and ends, and the places
            let along = |p: Pt| ((p.0 - pc.a.0) * dx + (p.1 - pc.a.1) * dy) / (len * len);
            let off = |p: Pt| ((p.0 - pc.a.0) * dy - (p.1 - pc.a.1) * dx).abs() / len;
            let tol = 2e-6 / len;
            let mut kept: Vec<(f64, f64, Pt, Pt)> = Vec::new();
            for &(_, _, a, b) in st.lines.iter().filter(|x| x.0 == pc.layer && (x.1 - pc.w).abs() < 1e-9) {
                if off(a) > 2e-6 || off(b) > 2e-6 {
                    continue;
                }
                let (a, b) = if along(a) <= along(b) { (a, b) } else { (b, a) };
                let (t0, t1) = (along(a), along(b));
                if t0 < -tol || t1 > 1.0 + tol || t1 - t0 < tol {
                    continue;
                }
                kept.push((t0, t1, if t0 <= tol { pc.a } else { a }, if t1 >= 1.0 - tol { pc.b } else { b }));
            }
            kept.sort_by(|p, q| p.0.partial_cmp(&q.0).unwrap());
            let mut spans: Vec<(f64, f64, Pt, Pt)> = Vec::new();
            for k in kept {
                match spans.last_mut() {
                    Some(l) if k.0 <= l.1 + tol => {
                        if k.1 > l.1 {
                            (l.1, l.3) = (k.1, k.3);
                        }
                    }
                    _ => spans.push(k),
                }
            }
            if spans.len() == 1 && spans[0].0 <= tol && spans[0].1 >= 1.0 - tol {
                continue;
            }
            let mut from = pc.a;
            let mut t = 0.0;
            for (t0, t1, a, b) in spans {
                if t0 > t + tol {
                    all.push(Bit { src: pi, a: from, b: a, mid: None, fate: Fate::Lift, via: None });
                    out.stumps.push((pc.net.clone(), a.0, a.1, sc.layers[pc.layer].clone()));
                }
                all.push(Bit { src: pi, a, b, mid: None, fate: Fate::Keep, via: None });
                (from, t) = (b, t1);
            }
            if t < 1.0 - tol {
                all.push(Bit { src: pi, a: from, b: pc.b, mid: None, fate: Fate::Lift, via: None });
                if t > tol {
                    out.stumps.push((pc.net.clone(), from.0, from.1, sc.layers[pc.layer].clone()));
                }
            }
            gone = true;
        }
        if gone {
            out.tracks += 1;
            if !out.nets.contains(&pc.net) {
                out.nets.push(pc.net.clone());
            }
        }
    }
    let mut edits = Edits::new();
    for v in &w.vias {
        let Some(st) = stands.iter().find(|s| s.net == v.net) else { continue };
        if !st.vias.iter().any(|&c| same(v.at, c)) {
            edits.remove(d, v.id);
            out.vias += 1;
            if !out.nets.contains(&v.net) {
                out.nets.push(v.net.clone());
            }
        }
    }
    w.write(&all, &[], (0.0, 0.0), &mut edits, &mut Vec::new());
    out.text = edits.apply(d)?;
    Ok(out)
}

/// What a trim took off the board.
pub struct Trimmed {
    pub text: String,
    /// pieces of track taken off or cut shorter, and vias taken off
    pub tracks: usize,
    pub vias: usize,
    /// places where a track was made two, a short piece's end being on its middle
    pub split: usize,
}

/// The ends of the named nets that `trim_tails` would take, as the board is: (net, x, y, layer), and
/// a via with copper on one layer only as (net, x, y, "*"). Taken before a lift, it is what
/// `trim_tails` spares.
pub fn loose_ends(rd: &Read, sc: &Scene, nets: &[String]) -> Vec<(String, f64, f64, String)> {
    let mut found = Vec::new();
    let w = Work::new(rd, sc);
    w.tails(nets, &[], None, Some(&mut found));
    found
}

/// The tails a lift left taken off, once the board is routed again, by KiCad's own count of a dangling
/// end (its DRC's TestTrackEndpointDangling): each thing joined to a track counts for the end of it
/// that it is on, within half the track's width; a track that is on both ends counts only for the end
/// its own nearer end is at (in whole nanometres, and a tie is the far end's); a pad, a via or a pour
/// on both ends holds the track. Three ends more are loose, that KiCad lets stand. Where a track is
/// on the end by its width alone and is joined to the piece further back, what is past that joint
/// carries nothing (a track that ends at the end holds it). A pad or a via the track stands in holds
/// the end that is in its copper, and not one that is out of it and only within the end's reach: what
/// is past the pad or the via carries nothing. And one that has both ends of a track in its copper
/// holds the track only with something else on it: alone in the pad it joins nothing. An end with
/// nothing on it is taken back to the nearest thing along the track that it does stand on (a pad the
/// track ends in is at that end): the piece is cut there, a straight one and an arc alike. An end that is only on tracks
/// counted for the other end is on the middle of a track, which is made two there so the end is on an
/// end; or it is a spur back onto what it came from, which goes where all of that is joined without
/// it (each piece meets the spur's other end, or meets end to end one that does); or one of those
/// tracks is joined to it on the way, and it is taken back to there. What this leaves loose is
/// trimmed the same way, until nothing is. A via left with copper on one layer only, no pad and no
/// pour of its net on it, goes too where the tracks on it stay joined without it: each ends at its
/// middle, or goes on end to end from one that does. Never taken: an end or a
/// via at a place in `spare` (the board's `loose_ends` before the lift: what dangled there before
/// stays), copper in a keep-out named "tap ...", locked copper.
pub fn trim_tails(rd: &Read, sc: &Scene, nets: &[String], spare: &[(String, f64, f64, String)]) -> Result<Trimmed, String> {
    trim(rd, sc, nets, spare, None)
}

/// What a move knows of the board it trims (`trim_moved`): the pieces of the named nets that stood
/// through its lifts (net, layer, the two ends, whether an arc), whole or as the cut left them, each
/// as often as it stood. Every other piece is one the route laid.
pub struct Came {
    pub stands: Vec<(String, usize, Pt, Pt, bool)>,
    /// the ends of those pieces that the lifts left on nothing (`loose_ends` of that board)
    pub bare: Vec<(String, f64, f64, String)>,
}

/// `Came`, of the board as it stands with everything lifted, for the named nets.
pub fn came(rd_cut: &Read, sc_cut: &Scene, nets: &[String]) -> Came {
    let w = Work::new(rd_cut, sc_cut);
    let mut bare = Vec::new();
    w.tails(nets, &[], None, Some(&mut bare));
    Came { stands: w.pcs.iter().filter(|p| nets.contains(&p.net)).map(|p| (p.net.clone(), p.layer, p.a, p.b, p.mid.is_some())).collect(), bare }
}

/// `trim_tails` after a move, which knows what stood through its lifts (`Came`). Copper the route
/// laid that lies on copper of its own net is not written: a straight piece that did not stand
/// through the lifts goes where it lies along another of its net and layer at least as wide, middle
/// line on middle line (a track laid on a track, a piece written twice). What stood is not shortened
/// for it. And an end the lifts left on nothing (`Came::bare`) is where a join may end, so it is held
/// by what joins it and by nothing that only comes within its reach: a track that ends on it or with
/// its own end in the end's copper, a track whose middle line it is on, a pad's copper, a via where
/// the track is nearest its middle. A stub the cut left with the new track laid beside it goes, and
/// a cut end that goes on past the middle of a via goes back to it. A track the route laid is on a piece that
/// stood where it ends on it or lies on its middle line, not where it runs by within reach: the
/// piece is taken back to where the track joins it.
pub fn trim_moved(rd: &Read, sc: &Scene, nets: &[String], spare: &[(String, f64, f64, String)], came: &Came) -> Result<Trimmed, String> {
    trim(rd, sc, nets, spare, Some(came))
}

fn trim(rd: &Read, sc: &Scene, nets: &[String], spare: &[(String, f64, f64, String)], came: Option<&Came>) -> Result<Trimmed, String> {
    let w = Work::new(rd, sc);
    let d = &rd.board.doc;
    let (now, via_on, made_two) = w.tails(nets, spare, came, None);
    let mine: Vec<usize> = (0..w.pcs.len()).filter(|&i| nets.contains(&w.pcs[i].net)).collect();
    let mut out = Trimmed { text: String::new(), tracks: 0, vias: 0, split: 0 };
    let mut edits = Edits::new();
    for &i in &mine {
        let p = &w.pcs[i];
        let Some(k) = now[i] else {
            edits.remove(d, p.id);
            out.tracks += 1;
            continue;
        };
        let (dx, dy) = (k.1 .0 - k.0 .0, k.1 .1 - k.0 .1);
        let len = hypot(dx, dy).max(EPS);
        let mut cuts: Vec<f64> = made_two.iter().filter(|c| c.0 == i).map(|c| ((c.1 .0 - k.0 .0) * dx + (c.1 .1 - k.0 .1) * dy) / (len * len)).filter(|t| t * len > 1e-3 && (1.0 - t) * len > 1e-3).collect();
        cuts.sort_by(|a, b| a.partial_cmp(b).unwrap());
        let whole = near(k.0, p.a) < EPS && near(k.1, p.b) < EPS;
        if whole && cuts.is_empty() {
            continue;
        }
        let mut ends = vec![k.0];
        ends.extend(cuts.iter().map(|t| (k.0 .0 + (k.1 .0 - k.0 .0) * t, k.0 .1 + (k.1 .1 - k.0 .1) * t)));
        ends.push(k.1);
        let items: Vec<String> = ends.windows(2).enumerate().map(|(n, e)| w.item(p, e[0], e[1], arc_mid(p, (e[0], e[1])), n)).collect();
        edits.replace(d, p.id, items.join(&format!("\n{}", w.indent(p.id))));
        out.tracks += usize::from(!whole);
        out.split += cuts.len();
    }
    for vi in (0..w.vias.len()).filter(|&vi| !via_on[vi]) {
        edits.remove(d, w.vias[vi].id);
        out.vias += 1;
    }
    out.text = edits.apply(d)?;
    Ok(out)
}

/// A place where a pad of a part stands nearer than its clearance to what is not its own: the pad (its
/// place among the scene's pads), the net of what it is too near, whether that is another part's pad,
/// what it is too near (`of`: the other pad by its place among the scene's pads, a track by its layer,
/// width and points, a via by its place and size: the same on two reads of a board for what stood),
/// the gap between the two coppers, and the line that says it.
pub struct Near {
    pub pad: usize,
    pub net: u16,
    pub to_pad: bool,
    pub of: String,
    /// a track's layer, width and straight pieces (`None` for a pad or a via, or a track with an arc)
    pub track: Option<(usize, f64, Vec<[f64; 4]>)>,
    pub gap: f64,
    pub line: String,
}

impl Near {
    /// Is this the same copper as `b`, a place found on the board as it came: the same pad or via, or a
    /// track of the same net, layer and width whose every straight piece lies on one of `b`'s (a track
    /// a lift elsewhere cut, or a trim shortened, is still the copper the board came with).
    pub fn same_copper(&self, b: &Near) -> bool {
        if self.pad != b.pad || self.net != b.net {
            return false;
        }
        if self.of == b.of {
            return true;
        }
        let on = |p: (f64, f64), q: &[f64; 4]| seg_dist2(p.0, p.1, q[0], q[1], q[2], q[3]).sqrt() < 1e-4;
        match (&self.track, &b.track) {
            (Some((l, w, now)), Some((bl, bw, was))) => l == bl && (w - bw).abs() < 1e-6 && now.iter().all(|s| was.iter().any(|q| on((s[0], s[1]), q) && on((s[2], s[3]), q))),
            _ => false,
        }
    }
}

/// Where a part stands too near what is not its own: its pads against the other nets' copper and the
/// other parts' pads, one a place. What a pair asks is what the board's own check asks of it: the
/// rule between the two nets on the layers they share (`check::rules`) and each one's own clearance
/// (a pad's); and a gap is short where that check finds it short (`check::EPS`): the route lays to
/// within less of a clearance than that.
pub fn stands_near(sc: &Scene, part: &str) -> Vec<Near> {
    let mut out = Vec::new();
    let nl = sc.layers.len();
    let mask = |p: &crate::scene::Pad| if p.tht { (1u32 << nl) - 1 } else if p.back { 1 << (nl - 1) } else { 1 };
    let short = |gap: f64, clr: f64| gap < clr - crate::check::EPS;
    let rules = crate::check::rules::Rules::new(sc);
    for (pi, p) in sc.pads.iter().enumerate().filter(|(_, p)| p.ref_ == part) {
        // (what the pad and another net's copper on the layers of `common` ask, `own` the other's own)
        let need = |net: u16, common: u32, own: f64| rules.between(p.net, net, common).max(p.clearance).max(own);
        let name = format!("{}.{}", p.ref_, p.num);
        for t in sc.copper.tracks.iter().filter(|t| (t.net != p.net || p.net == 0) && mask(p) & (1 << t.layer) != 0) {
            let clr = need(t.net, 1 << t.layer, 0.0);
            // the place on the track nearest the pad, where it is too near: a place to scoot the track at
            let mut at: Option<(f64, (f64, f64))> = None;
            let mut least = f64::INFINITY;
            for piece in &t.path {
                let pts = match piece {
                    PathPiece::Line(v) => vec![(v[0], v[1]), (v[2], v[3])],
                    PathPiece::Arc(v) => crate::geom::arc_points((v[0], v[1]), (v[2], v[3]), (v[4], v[5]), 0.005),
                };
                for w in pts.windows(2) {
                    let gap = p.shape.dist_seg(w[0], w[1]) - t.width / 2.0;
                    if !short(gap, clr) {
                        continue;
                    }
                    least = least.min(gap);
                    let (dx, dy) = (w[1].0 - w[0].0, w[1].1 - w[0].1);
                    let len2 = dx * dx + dy * dy;
                    let u = if len2 < 1e-18 { 0.0 } else { (((p.x - w[0].0) * dx + (p.y - w[0].1) * dy) / len2).clamp(0.0, 1.0) };
                    let q = (w[0].0 + u * dx, w[0].1 + u * dy);
                    let d = hypot(q.0 - p.x, q.1 - p.y);
                    if at.map_or(true, |a| d < a.0) {
                        at = Some((d, q));
                    }
                }
            }
            if let Some((_, q)) = at {
                let pts: Vec<String> = t.path.iter().map(|piece| match piece {
                    PathPiece::Line(v) => format!("{:.4},{:.4},{:.4},{:.4}", v[0], v[1], v[2], v[3]),
                    PathPiece::Arc(v) => format!("{:.4},{:.4},{:.4},{:.4},{:.4},{:.4}", v[0], v[1], v[2], v[3], v[4], v[5]),
                }).collect();
                let of = format!("track {} {:.4} {}", t.layer, t.width, pts.join(" "));
                let lines: Vec<[f64; 4]> = t.path.iter().filter_map(|piece| match piece {
                    PathPiece::Line(v) => Some(*v),
                    PathPiece::Arc(_) => None,
                }).collect();
                let track = (lines.len() == t.path.len()).then(|| (t.layer, t.width, lines));
                out.push(Near { pad: pi, net: t.net, to_pad: false, of, track, gap: least, line: format!("{} stands within {} mm of a track of {} at {:.2},{:.2}@{}", name, clr, sc.nets[t.net as usize].name, q.0, q.1, sc.layers[t.layer]) });
            }
        }
        for v in sc.copper.vias.iter().filter(|v| v.net != p.net || p.net == 0) {
            let common = mask(p) & v.span.map_or(u32::MAX, |(a, z)| (a.min(z)..=a.max(z)).fold(0u32, |m, l| m | (1 << l)));
            if common == 0 {
                continue;
            }
            let clr = need(v.net, common, 0.0);
            let gap = p.shape.dist(v.x, v.y) - v.size / 2.0;
            if short(gap, clr) {
                out.push(Near { pad: pi, net: v.net, to_pad: false, of: format!("via {:.4},{:.4} {:.4}", v.x, v.y, v.size), track: None, gap, line: format!("{} stands within {} mm of a via of {} at {:.2},{:.2}", name, clr, sc.nets[v.net as usize].name, v.x, v.y) });
            }
        }
        for (oi, o) in sc.pads.iter().enumerate().filter(|(_, o)| o.ref_ != part && (o.net != p.net || p.net == 0) && mask(o) & mask(p) != 0) {
            let clr = need(o.net, mask(o) & mask(p), o.clearance);
            let (a, b) = (p.shape.bbox(), o.shape.bbox());
            if a.0 - clr > b.2 || b.0 - clr > a.2 || a.1 - clr > b.3 || b.1 - clr > a.3 {
                continue;
            }
            let gap = p.shape.gap(&o.shape);
            if short(gap, clr) {
                out.push(Near { pad: pi, net: o.net, to_pad: true, of: format!("pad {}", oi), track: None, gap, line: format!("{} stands within {} mm of pad {}.{}", name, clr, o.ref_, o.num) });
            }
        }
    }
    out
}

/// `stands_near` as its lines, one a place.
pub fn pads_stand(sc: &Scene, part: &str) -> Vec<String> {
    let mut out: Vec<String> = stands_near(sc, part).into_iter().map(|n| n.line).collect();
    out.sort();
    out.dedup();
    out
}
