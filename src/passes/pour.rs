//! The rail pour: on a board with inner layers a rail is a pour, never track.
//!
//! The rule, the same on every board:
//!
//! - A rail is a net the board marks as one (a net class whose track is wider than the Default's; a
//!   scene's `"role": "rail"`) that is to be routed here, has `--pour` pads or more (5) and no plane or
//!   pour of its own yet. A rail with fewer pads is a wide track from one part to the next.
//! - An inner layer is free for a rail when nothing is on it (no plane, no pour, no track the board
//!   came with) and the board keeps its signal layers: of N inner layers N/2 + 1 may carry a plane or
//!   a pour (2 of 2, 3 of 4, 4 of 6), counting those the board and the ground already have.
//! - The free layers go to the rails, the one with the most pads first, a layer each, as a pour over
//!   the whole board: every pad of the rail goes down to it, the layer stays open to tracks, and a
//!   track crosses the pour only where the way round is dearer (`cross`). The board is routed with the
//!   pour and only with it: no version of the board with the rail as track is routed, tried or kept,
//!   and a net left open on the poured board is open.
//! - A rail no layer is free for is routed as track at its class's width, and the run says so by name
//!   and says why: every inner layer and what is on it. So does a board with no inner layer.
//!
//! `--plane NET=LAYER` says a rail's layer outright (a plane, closed to tracks); `--pour 0` wires every
//! rail as a net, and the run says that too.

use super::{Pass, Step};
use crate::route::Cfg;
use crate::scene::{Class, Scene};

pub const PASS: Pass = Pass {
    name: "pour",
    about: "on a board with inner layers a rail (5 pads or more: --pour) is a pour, never track: each free inner layer goes to a rail as its pour, most pads first, while no more than N/2 + 1 of N inner layers carry a plane or a pour; the board is routed that way only; a rail no layer is free for is track, and the run names it",
    step: Step::Draw(pour),
};

/// What the rule gives on a board: the rails that get a layer, and what the run has to say about the rest.
pub struct Rails {
    /// (net, layer): the rail is poured on the layer
    pub give: Vec<(usize, usize)>,
    /// the rails left as track and why; nothing when every rail has its copper
    pub said: Vec<String>,
}

/// How many of a board's `inner` inner layers may carry a plane or a pour: the rest stay for signals.
pub fn planes_most(inner: usize) -> usize {
    inner / 2 + 1
}

/// The rails of the board that the rule is about, the one with the most pads first.
fn rails(sc: &Scene, cfg: &Cfg) -> Vec<usize> {
    let drawn = |i: usize| sc.copper.zones.iter().any(|z| z.net as usize == i && z.outline.len() >= 3);
    let mut v: Vec<usize> =
        (1..sc.nets.len()).filter(|&i| sc.nets[i].class == Class::Rail && sc.nets[i].wanted() && sc.nets[i].plane.is_none() && !drawn(i) && sc.nets[i].pads.len() >= cfg.pour_pads.max(1) && !cfg.drops.contains(&sc.nets[i].name)).collect();
    v.sort_by_key(|&i| (std::cmp::Reverse(sc.nets[i].pads.len()), i));
    v
}

/// The rule applied to a board (after the ground has its copper: `ground`).
pub fn plan(sc: &Scene, cfg: &Cfg) -> Rails {
    let rails = rails(sc, cfg);
    let mut out = Rails { give: Vec::new(), said: Vec::new() };
    if rails.is_empty() {
        return out;
    }
    let names = |v: &[usize]| {
        let first: Vec<String> = v.iter().take(8).map(|&i| format!("{} ({} pads)", sc.nets[i].name, sc.nets[i].pads.len())).collect();
        format!("{}{}", first.join(", "), if v.len() > 8 { format!(" and {} more", v.len() - 8) } else { String::new() })
    };
    let count = |n: usize| if n == 1 { "1 rail is".to_string() } else { format!("{} rails are", n) };
    let nl = sc.layers.len();
    if cfg.pour_pads == 0 {
        out.said.push(format!("{} routed as track, as --pour 0 says: {}", count(rails.len()), names(&rails)));
        return out;
    }
    if nl <= 2 {
        out.said.push(format!("{} routed as track at the class's width: the board has no inner layer to pour a rail on: {}", count(rails.len()), names(&rails)));
        return out;
    }
    // what is on each inner layer, and whether it counts as a plane or a pour
    let inner: Vec<usize> = (1..nl - 1).collect();
    let on = |l: usize, given: &[(usize, usize)]| -> Option<(String, bool)> {
        if let Some(&(i, _)) = given.iter().find(|g| g.1 == l) {
            return Some((format!("{}'s pour", sc.nets[i].name), true));
        }
        if let Some(n) = sc.nets.iter().find(|n| n.plane == Some(l)) {
            return Some((format!("{}'s plane", n.name), true));
        }
        if let Some(z) = sc.copper.zones.iter().find(|z| z.layer == l && z.net != 0 && !(z.locked && z.min_width == Some(0.0))) {
            return Some((format!("{}'s pour", sc.nets[z.net as usize].name), true));
        }
        if sc.copper.tracks.iter().any(|t| t.layer == l) {
            return Some(("tracks the board came with".to_string(), false));
        }
        None
    };
    let most = planes_most(inner.len());
    let mut left = rails.clone();
    for &l in &inner {
        let planes = inner.iter().filter(|&&k| on(k, &out.give).map_or(false, |x| x.1)).count();
        if left.is_empty() || planes >= most {
            break;
        }
        if on(l, &out.give).is_none() {
            out.give.push((left.remove(0), l));
        }
    }
    if !left.is_empty() {
        let planes = inner.iter().filter(|&&k| on(k, &out.give).map_or(false, |x| x.1)).count();
        let layers: Vec<String> = inner
            .iter()
            .map(|&l| match on(l, &out.give) {
                Some((what, _)) => format!("{} {}", sc.layers[l], what),
                None => format!("{} stays for signals", sc.layers[l]),
            })
            .collect();
        let why = if planes >= most { format!(" ({} of {} inner layers carry a plane or a pour, the most the board may have)", planes, inner.len()) } else { String::new() };
        out.said.push(format!("{} routed as track at the class's width: no inner layer is free for {}: {}{}. Left as track: {}. A pour drawn on the board for a rail is used, and --plane NET=LAYER gives one a layer", count(left.len()), if left.len() == 1 { "it" } else { "them" }, layers.join(", "), why, names(&left)));
    }
    out
}

/// The rails that get a layer are poured on it: over the whole board, the layer open to tracks.
fn pour(sc: &mut Scene, cfg: &Cfg) -> Vec<(u16, usize)> {
    let give = plan(sc, cfg).give;
    for &(i, layer) in &give {
        sc.draw_pour(i, layer);
    }
    give.into_iter().map(|(i, l)| (i as u16, l)).collect()
}
