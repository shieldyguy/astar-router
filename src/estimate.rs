//! What a piece of copper costs the path it is part of: milliohms, nanohenries and amps, in closed form.
//!
//! One file, std only. The formulas are those of `pcb/pcb/estimate.py` on tools' branch `copper-estimate`
//! (not on tools' main), whose tests carry the hand arithmetic for the values this file's tests hold.
//! Lengths in mm, resistance in mohm, inductance in nH, current in A, temperature in C. Every figure is
//! DC resistance and low-frequency inductance: no skin effect, no proximity effect.
//!
//! What the router asks of it: a strip ([`strip`]) and a via's barrel ([`via`]), over the board's
//! stackup ([`Stackup`]). `route::bypass` compares a pair's track with the way through the board by them.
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
//! its barrel's cross-section.
//!
//! Where it is trusted (`pcb coupling` on a routed four-layer board): a track's resistance to 5 % with
//! its length taken between the pads' edges; the change a width or length makes to 5 % in mohm and nH.
//! An absolute loop inductance is a lower bound.

use std::f64::consts::PI;

/// Annealed copper at 20 C, ohm mm (IACS).
pub const RHO20: f64 = 1.724e-5;
/// Copper's temperature coefficient of resistance, per C.
pub const ALPHA: f64 = 0.00393;
/// mu0 / 2 pi, nH/mm.
pub const MU: f64 = 0.2;
/// The speed of light, mm/ns: Z0 / C0 is nH/mm.
pub const C0: f64 = 299.792458;
pub const MIL: f64 = 0.0254;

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
        Stackup::plain(4)
    }

    /// A stated choice, for a board that gives no stackup of its own: `layers` layers of 35 um copper
    /// in the 1.51 mm of `four_layer_1v6`, 0.12 mm of prepreg under each outer layer and the rest
    /// shared equally by the dielectrics between the inner layers (two layers: one dielectric; three:
    /// two equal ones). 20 C, 10 C rise.
    pub fn plain(layers: usize) -> Stackup {
        let k = layers.max(2);
        let (t, outer) = (0.035, 0.12);
        let rest = 1.51 - t * k as f64;
        let dielectric = match k {
            2 => vec![rest],
            3 => vec![rest / 2.0; 2],
            _ => (0..k - 1).map(|i| if i == 0 || i == k - 2 { outer } else { (rest - 2.0 * outer) / (k - 3) as f64 }).collect(),
        };
        Stackup { copper: vec![t; k], dielectric, via_plating: 0.020, temp: 20.0, rise: 10.0 }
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

/// One piece of copper: mohm, nH, and the amps it may carry.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Piece {
    pub r: f64,
    pub l: f64,
    pub amps: f64,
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

    // every value below is what that estimate.py gives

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
    }

    fn board() -> Stackup {
        // the Python reference took the far plane 1.25 mm away: a core of 1.095 between the inner layers
        Stackup { copper: vec![T; 4], dielectric: vec![0.12, 1.095, 0.12], via_plating: 0.020, temp: 20.0, rise: 10.0 }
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
    fn a_board_without_a_stackup_is_the_plain_one_of_its_layers() {
        let four = Stackup::plain(4);
        assert_eq!(four.dielectric.len(), 3);
        close(four.dielectric[1], 1.13);
        for k in [2usize, 3, 6, 8] {
            let st = Stackup::plain(k);
            assert_eq!((st.copper.len(), st.dielectric.len()), (k, k - 1));
            // the same board thickness, and no two layers in one place
            close(st.span(0, k - 1) + 2.0 * T, 1.51);
            assert!(st.dielectric.iter().all(|&d| d > 0.0), "{k} layers: {:?}", st.dielectric);
        }
        close(Stackup::plain(6).span(0, 1), 0.12);
        close(Stackup::plain(6).dielectric[2], (1.51 - 6.0 * T - 0.24) / 3.0);
    }
}
