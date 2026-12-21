//! What a piece of copper costs the path it is part of: milliohms, nanohenries and amps, in closed form.
//!
//! The same formulas as tools' `pcb/pcb/estimate.py` (branch `copper-estimate`), one file, std only.
//! Lengths in mm, resistance in mohm, inductance in nH, current in A, temperature in C. Every figure is
//! DC resistance and low-frequency inductance: no skin effect, no proximity effect.
//!
//! The one call a router needs is [`judge`]: a piece's path and a candidate change in, the fraction of
//! the whole path the change moves in mohm and in nH out, and whether the piece carries more than it may.
//!
//! Stated choices, not physics: the pin and its bond wire are [`PIN_MOHM`] and [`PIN_NH`] unless the
//! caller gives its own (1 mm of 25 um gold wire is 49.7 mohm and about 1 nH; not a datasheet's figure),
//! and a change "pays" at [`TENTH`] of the whole path.
//!
//! The formulas and where each is from
//!
//! Resistivity. Annealed copper, 1.724e-8 ohm m at 20 C (IACS), 0.00393 per C.
//!
//! Sheet resistance. Rs = rho / t; a strip is Rs length / width.
//!
//! Partial self inductance of a strip. The Neumann integral of a thin tape l long, w wide, exact at every
//! aspect ratio (Hoer and Love, IBM J. Res. Dev. 16, 1972, at zero thickness; Ruehli, same volume), u = l/w:
//!   L = (mu0 l / 2 pi) [asinh(u) + u asinh(1/u) + u^2/3 + 1/(3u) - (u^2 + 1)^1.5 / (3u)]
//! with w + t for w (Rosa, Grover: the geometric mean distance of a rectangle is 0.2235 (w + t)).
//!
//! Loop inductance of a strip a height h over a plane. Per length Z0(er = 1) / c. Z0 from Wheeler as
//! fitted by Hammerstad (European Microwave Conf., 1975), u = w/h:
//!   u <= 1: 60 ln(8/u + u/4)        u >= 1: 120 pi / (u + 1.393 + 0.667 ln(u + 1.444))
//! The plane is any solid copper under the strip, whatever its net. Never taken above the partial figure.
//!
//! Via barrel. A tube of the drill's diameter d, plating p, over the span s that carries the current:
//!   R = rho s / (pi ((d/2)^2 - (d/2 - p)^2))
//! Partial self inductance of a thin tube of radius r (Grover, Inductance Calculations, 1946, ch. 5;
//! Rosa, Bull. Bur. Standards 4, 1908):
//!   L = (mu0 s / 2 pi) [asinh(s/r) - sqrt(1 + (r/s)^2) + r/s]
//! With a return a distance `ret` away between two planes: (mu0 s / 2 pi) ln(ret / r).
//!
//! Current. IPC-2221: I = k dT^0.44 A^0.725, A in square mils, k 0.048 outside, 0.024 inside; a via at
//! its barrel's cross-section. A short neck between wider copper, ends held at the board's temperature:
//! I = (w t / l) sqrt(8 k dT / rho), k = 385 W/m/K (steady conduction, uniform heating); an upper bound.
//!
//! Spreading into a sheet. A track of width w ending in a sheet's edge, out to D: (Rs / pi) ln(4D / w).
//! A via of radius r in a sheet: (Rs / 2 pi) ln(D / r). Between two vias d apart: (Rs / pi) ln(d / r).
//!
//! Where it is trusted (`pcb coupling` on a routed four-layer board): a track's resistance to 5 % with
//! its length taken between the pads' edges; the change a width or length makes to 5 % in mohm and nH.
//! A path through a pour reads up to a fifth low. An absolute loop inductance is a lower bound.

#![allow(dead_code)]

use std::f64::consts::PI;

/// Annealed copper at 20 C, ohm mm (IACS).
pub const RHO20: f64 = 1.724e-5;
/// Copper's temperature coefficient of resistance, per C.
pub const ALPHA: f64 = 0.00393;
/// mu0 / 2 pi, nH/mm.
pub const MU: f64 = 0.2;
/// The speed of light, mm/ns: Z0 / C0 is nH/mm.
pub const C0: f64 = 299.792458;
/// Copper's thermal conductivity, W/mm/K.
pub const K_CU: f64 = 0.385;
pub const MIL: f64 = 0.0254;
/// A stated choice: a package pin with its bond wire, mohm.
pub const PIN_MOHM: f64 = 50.0;
/// A stated choice: a package pin with its bond wire, nH.
pub const PIN_NH: f64 = 1.5;
/// A stated choice: a change pays when it moves the whole path by this fraction or more.
pub const TENTH: f64 = 0.1;
/// Where a track's current is taken to have spread to in a pour, mm (a logarithm: it matters little).
pub const POUR_FAR: f64 = 10.0;

/// The board, as the router fills it from its scene.
#[derive(Clone, Debug)]
pub struct Stackup {
    /// Copper thickness of each layer, top to bottom, mm.
    pub copper: Vec<f64>,
    /// Dielectric height between layer i and layer i + 1, mm (one fewer than `copper`).
    pub dielectric: Vec<f64>,
    /// A via barrel's plating, mm (0.020: IPC-6012 class 2's average; a fab's figure where known).
    pub via_plating: f64,
    /// The copper's temperature, C.
    pub temp: f64,
    /// The temperature rise the currents are stated for, C.
    pub rise: f64,
}

impl Stackup {
    /// Four layers of 35 um copper, 0.12 mm prepreg each side of a 1.13 mm core, 20 C, 10 C rise.
    pub fn four_layer_1v6() -> Stackup {
        Stackup { copper: vec![0.035; 4], dielectric: vec![0.12, 1.13, 0.12], via_plating: 0.020, temp: 20.0, rise: 10.0 }
    }

    /// The distance between two layers' facing copper surfaces: the dielectrics between them and the
    /// copper of the layers between. What a via's barrel spans; a strip's height over a plane.
    pub fn span(&self, a: usize, b: usize) -> f64 {
        let (lo, hi) = if a <= b { (a, b) } else { (b, a) };
        let mut s = 0.0;
        for i in lo..hi {
            s += self.dielectric[i];
            if i > lo {
                s += self.copper[i];
            }
        }
        s
    }

    pub fn inner(&self, layer: usize) -> bool {
        layer > 0 && layer + 1 < self.copper.len()
    }
}

/// Copper's resistivity at `temp`, ohm mm.
pub fn rho(temp: f64) -> f64 {
    RHO20 * (1.0 + ALPHA * (temp - 20.0))
}

/// Sheet resistance, mohm a square: rho / t.
pub fn sheet(t: f64, temp: f64) -> f64 {
    1e3 * rho(temp) / t
}

/// IPC-2221: the current that raises a long conductor of this cross-section (mm2) by `rise` C.
pub fn ipc_amps(area: f64, rise: f64, inner: bool) -> f64 {
    (if inner { 0.024 } else { 0.048 }) * rise.powf(0.44) * (area / (MIL * MIL)).powf(0.725)
}

/// The current that raises the middle of a short neck by `rise` C with its ends held at the board's
/// temperature: (w t / l) sqrt(8 k dT / rho). An upper bound.
pub fn neck_amps(length: f64, width: f64, t: f64, rise: f64, temp: f64) -> f64 {
    width * t / length * (8.0 * K_CU * rise / rho(temp)).sqrt()
}

/// Partial self inductance of a thin tape, nH (Hoer and Love at zero thickness).
pub fn tape_nh(length: f64, width: f64) -> f64 {
    let u = length / width;
    MU * length * (u.asinh() + u * (1.0 / u).asinh() + u * u / 3.0 + 1.0 / (3.0 * u) - (u * u + 1.0).powf(1.5) / (3.0 * u))
}

/// A microstrip's impedance with no dielectric, ohms, u = w / h (Wheeler, Hammerstad 1975).
pub fn z0_air(u: f64) -> f64 {
    if u <= 1.0 {
        60.0 * (8.0 / u + u / 4.0).ln()
    } else {
        120.0 * PI / (u + 1.393 + 0.667 * (u + 1.444).ln())
    }
}

/// Loop inductance per mm of a strip a height h over a plane, nH/mm: Z0(air) / c.
pub fn over_plane_nh_mm(width: f64, h: f64) -> f64 {
    z0_air(width / h) / C0
}

/// One piece of a path: mohm, nH, and the amps it may carry (infinite: not a limit).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Piece {
    pub r: f64,
    pub l: f64,
    pub amps: f64,
}

/// A piece stated outright: a package pin, a capacitor's own ESR and ESL.
pub fn lump(r: f64, l: f64) -> Piece {
    Piece { r, l, amps: f64::INFINITY }
}

/// A straight strip. R = Rs length / width. L: the loop over a plane `h` away when given, never above
/// the partial figure; else the partial self inductance. amps: IPC-2221.
pub fn strip(length: f64, width: f64, t: f64, h: Option<f64>, temp: f64, rise: f64, inner: bool) -> Piece {
    if length <= 0.0 {
        return Piece { r: 0.0, l: 0.0, amps: ipc_amps(width * t, rise, inner) };
    }
    let r = sheet(t, temp) * length / width;
    let lp = tape_nh(length, width + t);
    let l = match h {
        Some(h) => lp.min(length * over_plane_nh_mm(width, h)),
        None => lp,
    };
    Piece { r, l, amps: ipc_amps(width * t, rise, inner) }
}

/// A via's barrel over the span that carries the current. `ret`: the distance to the return via between
/// two planes, for the loop figure in place of the partial one.
pub fn via(drill: f64, span: f64, plating: f64, temp: f64, rise: f64, ret: Option<f64>) -> Piece {
    let ro = drill / 2.0;
    let ri = (ro - plating).max(0.0);
    let area = PI * (ro * ro - ri * ri);
    let r = 1e3 * rho(temp) * span / area;
    let l = match ret {
        None => MU * span * ((span / ro).asinh() - (1.0 + (ro / span).powi(2)).sqrt() + ro / span),
        Some(d) => MU * span * (d / ro).ln(),
    };
    Piece { r, l, amps: ipc_amps(area, rise, false) }
}

/// A track of this width ending in a wide sheet's edge, out to `reach`: (Rs / pi) ln(4 reach / width).
pub fn spread_track(reach: f64, width: f64, t: f64, temp: f64) -> Piece {
    lump(sheet(t, temp) / PI * (reach / (width / 4.0)).max(1.0).ln(), 0.0)
}

/// A via of this radius in a wide sheet, out to `reach`: (Rs / 2 pi) ln(reach / radius).
pub fn spread_via(reach: f64, radius: f64, t: f64, temp: f64) -> Piece {
    lump(sheet(t, temp) / (2.0 * PI) * (reach / radius).max(1.0).ln(), 0.0)
}

/// A wide sheet between two vias of this radius `dist` apart: (Rs / pi) ln(dist / radius).
pub fn between_vias(dist: f64, radius: f64, t: f64, temp: f64) -> Piece {
    lump(sheet(t, temp) / PI * (dist / radius).max(1.0).ln(), 0.0)
}

/// A pad's way to a same-net pour on its own layer: a strip as long as the pour is away, then the
/// spreading into the pour out to `far`.
pub fn to_pour(reach: f64, width: f64, far: f64, t: f64, h: Option<f64>, temp: f64, rise: f64, inner: bool) -> Piece {
    let s = strip(reach, width, t, h, temp, rise, inner);
    Piece { r: s.r + spread_track(far, width, t, temp).r, l: s.l, amps: s.amps }
}

/// Pieces side by side and far enough apart not to share flux: reciprocal sums, currents added.
pub fn parallel(pieces: &[Piece]) -> Piece {
    let r = if pieces.iter().all(|p| p.r != 0.0) { 1.0 / pieces.iter().map(|p| 1.0 / p.r).sum::<f64>() } else { 0.0 };
    let l = if pieces.iter().all(|p| p.l != 0.0) { 1.0 / pieces.iter().map(|p| 1.0 / p.l).sum::<f64>() } else { 0.0 };
    Piece { r, l, amps: pieces.iter().map(|p| p.amps).sum() }
}

/// Pieces in series: the sums, and the least current.
pub fn series(pieces: &[Piece]) -> Piece {
    Piece {
        r: pieces.iter().map(|p| p.r).sum(),
        l: pieces.iter().map(|p| p.l).sum(),
        amps: pieces.iter().map(|p| p.amps).fold(f64::INFINITY, f64::min),
    }
}

/// What one change does to a whole path.
#[derive(Clone, Copy, Debug)]
pub struct Change {
    pub r0: f64,
    pub r1: f64,
    pub l0: f64,
    pub l1: f64,
    pub amps0: f64,
    pub amps1: f64,
}

impl Change {
    /// mohm; negative is saved.
    pub fn d_r(&self) -> f64 { self.r1 - self.r0 }
    /// nH; negative is saved.
    pub fn d_l(&self) -> f64 { self.l1 - self.l0 }
    /// d_r as a fraction of the path before.
    pub fn f_r(&self) -> f64 { if self.r0 != 0.0 { self.d_r() / self.r0 } else { 0.0 } }
    /// d_l as a fraction of the path before.
    pub fn f_l(&self) -> f64 { if self.l0 != 0.0 { self.d_l() / self.l0 } else { 0.0 } }
}

/// The path with piece `i` replaced.
pub fn swap(pieces: &[Piece], i: usize, piece: Piece) -> Change {
    let a = series(pieces);
    let mut v = pieces.to_vec();
    v[i] = piece;
    let b = series(&v);
    Change { r0: a.r, r1: b.r, l0: a.l, l1: b.l, amps0: a.amps, amps1: b.amps }
}

/// A short narrow neck in series with a run: what drawing the run `wide` buys over drawing it `narrow`.
pub fn constriction(neck: Piece, run_length: f64, wide: f64, narrow: f64, t: f64, h: Option<f64>, temp: f64, rise: f64) -> Change {
    let before = [neck, strip(run_length, narrow, t, h, temp, rise, false)];
    swap(&before, 1, strip(run_length, wide, t, h, temp, rise, false))
}

/// A via as the router has it.
#[derive(Clone, Copy, Debug)]
pub struct ViaSpec {
    pub drill: f64,
    pub pad: f64,
    /// The two layers it carries the current between (indices into the stackup).
    pub from: usize,
    pub to: usize,
}

/// The path a piece is part of: pin, the track from its pad (the stub), then a via, or the net's pour
/// on the stub's own layer, or neither (the stub ends at a part).
#[derive(Clone, Copy, Debug)]
pub struct PathSpec {
    /// The package pin and its bond wire; `None`: [`PIN_MOHM`] and [`PIN_NH`], a stated choice.
    pub pin: Option<(f64, f64)>,
    /// The stub: its copper length (from the pad's edge), width and layer.
    pub stub_length: f64,
    pub stub_width: f64,
    pub stub_layer: usize,
    /// The solid copper under (or over) the stub, whatever its net; `None`: no plane, partial inductance.
    pub plane_layer: Option<usize>,
    /// The via the stub ends in.
    pub via: Option<ViaSpec>,
    /// The stub ends in its net's pour on its own layer (the stub's length is the distance to the pour):
    /// the spreading into it is counted, out to this distance. `Some(POUR_FAR)` when not known.
    pub pour_far: Option<f64>,
    /// The current the path carries, A.
    pub amps: f64,
}

/// A candidate change to one piece of the path.
#[derive(Clone, Copy, Debug)]
pub enum Candidate {
    /// The stub at this width.
    Wider(f64),
    /// The via with this drill and pad.
    Via { drill: f64, pad: f64 },
    /// The stub at this length (the via or the pour nearer).
    Length(f64),
}

/// What a candidate does. Fractions are of the whole path before, pin included; negative is saved.
#[derive(Clone, Copy, Debug)]
pub struct Verdict {
    pub change: Change,
    pub f_r: f64,
    pub f_l: f64,
    /// The changed piece carries more than IPC-2221 allows it, before and after the change. A stub
    /// shorter than a few widths between wider copper carries more than this says (`neck_amps`).
    pub over_before: bool,
    pub over_after: bool,
    /// The change saves [`TENTH`] of the path or more in mohm or in nH, or brings the piece back
    /// within its current.
    pub pays: bool,
}

fn pieces_of(st: &Stackup, p: &PathSpec) -> (Vec<Piece>, usize, Option<usize>) {
    let (pr, pl) = p.pin.unwrap_or((PIN_MOHM, PIN_NH));
    let t = st.copper[p.stub_layer];
    let h = p.plane_layer.map(|k| st.span(p.stub_layer, k));
    let inner = st.inner(p.stub_layer);
    let mut v = vec![lump(pr, pl)];
    let stub = match (p.pour_far, p.via) {
        (Some(far), None) => to_pour(p.stub_length, p.stub_width, far, t, h, st.temp, st.rise, inner),
        _ => strip(p.stub_length, p.stub_width, t, h, st.temp, st.rise, inner),
    };
    v.push(stub);
    let mut vi = None;
    if let Some(w) = p.via {
        vi = Some(v.len());
        v.push(via(w.drill, st.span(w.from, w.to), st.via_plating, st.temp, st.rise, None));
        if let Some(far) = p.pour_far {
            v.push(spread_via(far, w.drill / 2.0, st.copper[w.to], st.temp));
        }
    }
    (v, 1, vi)
}

/// The path's pieces in order (pin, stub, then the via and the spreading where there are any), summed.
pub fn whole(st: &Stackup, p: &PathSpec) -> Piece {
    series(&pieces_of(st, p).0)
}

/// The one question: this piece, in this path, with this change. A candidate that names a via on a
/// path with none changes nothing.
pub fn judge(st: &Stackup, p: &PathSpec, c: &Candidate) -> Verdict {
    let (before, si, vi) = pieces_of(st, p);
    let mut q = *p;
    let which = match *c {
        Candidate::Wider(w) => { q.stub_width = w; Some(si) }
        Candidate::Length(l) => { q.stub_length = l; Some(si) }
        Candidate::Via { drill, pad } => {
            if let Some(v) = q.via.as_mut() { v.drill = drill; v.pad = pad; }
            vi
        }
    };
    let (after, _, _) = pieces_of(st, &q);
    let (a, b) = (series(&before), series(&after));
    let change = Change { r0: a.r, r1: b.r, l0: a.l, l1: b.l, amps0: a.amps, amps1: b.amps };
    let (over_before, over_after) = match which {
        Some(i) => (p.amps > before[i].amps, p.amps > after[i].amps),
        None => (false, false),
    };
    let (f_r, f_l) = (change.f_r(), change.f_l());
    Verdict { change, f_r, f_l, over_before, over_after, pays: f_r <= -TENTH || f_l <= -TENTH || (over_before && !over_after) }
}

#[cfg(test)]
mod tests {
    use super::*;

    const T: f64 = 0.035;
    const H: f64 = 0.12;

    fn close(got: f64, want: f64) {
        assert!(((got - want) / want).abs() < 1e-6, "got {got}, want {want}");
    }

    fn s(length: f64, width: f64, h: Option<f64>) -> Piece {
        strip(length, width, T, h, 20.0, 10.0, false)
    }

    // every value below is what tools' pcb/pcb/estimate.py gives (its tests carry the hand arithmetic)

    #[test]
    fn sheet_and_strip_resistance() {
        close(sheet(T, 20.0), 0.4925714285714286);
        close(s(10.0, 0.2, None).r, 24.62857142857143);
        close(strip(10.0, 0.2, T, None, 70.0, 10.0, false).r, 29.46808571428571);
        close(strip(10.0, 0.2, 0.070, None, 20.0, 10.0, false).r, 24.62857142857143 / 2.0);
    }

    #[test]
    fn partial_inductance() {
        close(s(10.0, 0.2, None).l, 9.903424723888065);
        close(tape_nh(100.0, 1.0), 116.03293066472361);
        close(tape_nh(1.0, 1.0), 0.2973209598247379);
        assert!(s(3.0, 0.5, None).l < s(3.0, 0.2, None).l);
    }

    #[test]
    fn loop_over_a_plane() {
        close(z0_air(0.2 / 0.12), 98.77661351804832);
        close(over_plane_nh_mm(0.2, 0.12), 0.3294833171488534);
        close(s(3.0, 0.2, Some(H)).l, 0.9884499514465603);
        close(z0_air(0.5), 166.82225176091018);
        assert!(s(1.0, 0.2, Some(50.0)).l == s(1.0, 0.2, None).l);
    }

    #[test]
    fn via_barrel() {
        close(via(0.2, 0.12, 0.025, 20.0, 10.0, None).r, 0.15051874115132025);
        let big = via(0.4064, 1.37, 0.020, 20.0, 10.0, None);
        close(big.r, 0.9728387085659574);
        close(big.l, 0.47795433132071913);
        close(big.amps, 1.8344871043490476);
        close(via(0.2, 100.0, 0.020, 20.0, 10.0, None).l, 132.03804419084227);
        close(via(0.2, 0.12, 0.020, 20.0, 10.0, Some(1.0)).l, 0.0552620422318571);
        close(via(0.2, 1.37, 0.020, 20.0, 10.0, None).amps, 1.0543512543215048);
    }

    #[test]
    fn current() {
        close(s(5.0, 0.2, None).amps, 0.7446092505049391);
        close(strip(5.0, 0.2, T, None, 20.0, 10.0, true).amps, 0.37230462525246955);
        close(neck_amps(0.5, 0.2, T, 10.0, 20.0), 18.71262710025077);
    }

    #[test]
    fn spreading() {
        close(spread_track(10.0, 0.2, T, 20.0).r, 0.8307250627426966);
        close(spread_via(10.0, 0.1, T, 20.0).r, 0.36102313499089533);
        close(between_vias(6.45, 0.225, T, 20.0).r, 0.5261468843533024);
        close(to_pour(0.3, 0.2, 10.0, T, None, 20.0, 10.0, false).r, 1.5695822055998394);
        close(to_pour(2.0, 0.2, 10.0, T, None, 20.0, 10.0, false).r, 5.756439348456983);
    }

    #[test]
    fn path_and_swap() {
        let stub = s(1.0, 0.2, Some(H));
        let p = [lump(60.0, 2.0), stub, via(0.2, 0.12, 0.025, 20.0, 10.0, None)];
        let w = series(&p);
        close(w.r, 62.61337588400847);
        close(w.l, 2.3426256736655393);
        close(stub.r / w.r, 0.03933436119815031);
        assert!(w.amps == stub.amps);
        let c = swap(&p, 1, s(1.0, 0.5, Some(H)));
        close(c.d_r(), -1.477714285714292);
        close(c.f_r(), -0.023600616718890282);
        close(c.d_l(), -0.14207601017291172);
        close(c.f_l(), -0.06064819137348708);
        assert!(c.amps1 > c.amps0);
    }

    #[test]
    fn neck_and_run() {
        let neck = s(0.4, 0.2, Some(H));
        let c = constriction(neck, 10.0, 0.5, 0.2, T, Some(H), 20.0, 10.0);
        close(c.d_r(), -14.777142857142858);
        close(c.d_l(), -1.4207601017291194);
        assert!(c.amps0 == neck.amps && c.amps1 == neck.amps);
    }

    #[test]
    fn two_in_parallel() {
        let v = via(0.2, 1.37, 0.020, 20.0, 10.0, None);
        let two = parallel(&[v, v]);
        close(two.r, v.r / 2.0);
        close(two.l, v.l / 2.0);
        close(two.amps, 2.0 * v.amps);
    }

    fn board() -> Stackup {
        // the Python reference took the far plane 1.25 mm away: a core of 1.095 between the inner layers
        Stackup { copper: vec![T; 4], dielectric: vec![0.12, 1.095, 0.12], via_plating: 0.020, temp: 20.0, rise: 10.0 }
    }

    fn spec(len: f64, to: usize) -> PathSpec {
        PathSpec { pin: None, stub_length: len, stub_width: 0.2, stub_layer: 0, plane_layer: Some(1),
                   via: Some(ViaSpec { drill: 0.2, pad: 0.45, from: 0, to }), pour_far: None, amps: 0.064 }
    }

    #[test]
    fn spans() {
        let st = board();
        close(st.span(0, 1), 0.12);
        close(st.span(0, 2), 1.25);
        close(st.span(3, 0), 1.405);
        close(Stackup::four_layer_1v6().span(0, 3), 1.44);
        assert!(st.inner(1) && st.inner(2) && !st.inner(0) && !st.inner(3));
    }

    #[test]
    fn judge_a_stub() {
        let st = board();
        // pin 50 mohm 1.5 nH, 1 mm of 0.2 mm stub, the board's via to the near plane; the stub at 0.508 mm
        let p = spec(1.0, 1);
        let w = whole(&st, &p);
        close(w.r, 52.64577922411743);
        close(w.l, 1.8426256736655393);
        let v = judge(&st, &p, &Candidate::Wider(0.508));
        close(v.f_r, -0.028363685911075603);
        close(v.f_l, -0.07822269461575916);
        assert!(!v.pays && !v.over_before && !v.over_after);
        // 3 mm of stub and the via through to the far plane
        let p = spec(3.0, 2);
        let v = judge(&st, &p, &Candidate::Wider(0.508));
        close(v.f_r, -0.07555038116609832);
        close(v.f_l, -0.1411812004239175);
        assert!(v.pays);
        let v = judge(&st, &p, &Candidate::Via { drill: 0.4064, pad: 0.8128 });
        close(v.f_r, -0.017165507804454996);
        close(v.f_l, -0.05154213115336426);
        assert!(!v.pays);
        let v = judge(&st, &p, &Candidate::Length(2.0));
        close(v.f_r, -0.041536356744997796);
        close(v.f_l, -0.10757693209338362);
        assert!(v.pays);
    }

    #[test]
    fn judge_current_and_pour() {
        let st = board();
        // 1 A through a 0.2 mm stub (0.745 A): over; at 0.508 mm (1.46 A) it is not, and that pays
        let mut p = spec(1.0, 1);
        p.amps = 1.0;
        let v = judge(&st, &p, &Candidate::Wider(0.508));
        assert!(v.over_before && !v.over_after && v.pays);
        // 1.2 A through the board's via across the core (1.05 A): over; the larger one (1.83 A) is not
        let mut p = spec(1.0, 2);
        p.stub_width = 0.508;
        p.amps = 1.2;
        let v = judge(&st, &p, &Candidate::Via { drill: 0.4064, pad: 0.8128 });
        assert!(v.over_before && !v.over_after && v.pays);
        // a pour 2 mm away on the stub's own layer, no via: the track at 0.508 mm
        let p = PathSpec { pin: None, stub_length: 2.0, stub_width: 0.2, stub_layer: 0, plane_layer: Some(1), via: None, pour_far: Some(POUR_FAR), amps: 0.064 };
        let v = judge(&st, &p, &Candidate::Wider(0.508));
        close(v.f_r, -0.056183842925475895);
        close(v.f_l, -0.13352234636009824);
        assert!(v.pays);
        // a via candidate on a path with no via changes nothing
        let v = judge(&st, &p, &Candidate::Via { drill: 0.4064, pad: 0.8128 });
        assert!(v.f_r == 0.0 && v.f_l == 0.0 && !v.pays);
    }
}
