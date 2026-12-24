//! What the rules between classes (`Scene::class_pairs`) ask of the route.
//!
//! Between two nets the route keeps the larger of their own clearances: the field holds one distance a
//! node, each object's less the clearance it asks of every net. A rule between two classes asks more of
//! some nets against some others only, which one distance cannot say. So the copper such a rule is about
//! is held a second time, as plain distance in a layer of its own (`Field::pcells`), and a net that is
//! asked more of that copper reads the layer beside the field, less what it is asked more
//! (`Field::pair_s`, `Field::pair_d`). What measures copper against copper asks this table: the exact
//! tests (`exact::Tight`, `StaticIndex::track_clear`), the fill of a pour and the hole a via makes in
//! it (`fill`), the arcs (`finish::arcs`), the cut of standing copper (`tear`), the two halves of a
//! pair laid side by side (`duo`), and what stands in a net's way (`report::inway`).

use crate::field::{Dist, NO_LAYER, REACH_ROUND, TICK};
use crate::scene::{ClassPair, Scene};
use std::collections::HashMap;

/// The pair that holds between a net of class `a` and a net of class `b`, where one does. It is the
/// pair `astar check` holds (`check::rules`): the last in the list that names a class of each (a class
/// is named by its own name or by that of one it is made of), where some copper layer leaves it
/// standing: the layer has no clearance of its own, or the pair holds over it (`ClassPair::over`). The
/// route keeps one clearance on every layer, so a pair that stands on one layer is kept on all.
pub(crate) fn holds(sc: &Scene, a: usize, b: usize) -> Option<&ClassPair> {
    let both = |x: usize, y: usize| sc.class_is(a, x) && sc.class_is(b, y);
    let p = sc.class_pairs.iter().rev().find(|p| both(p.a, p.b) || both(p.b, p.a))?;
    let ruled = |l: usize| sc.rules.layer_rules.iter().any(|r| r.layer == l && r.clearance.is_some());
    (0..sc.layers.len()).any(|l| !ruled(l) || p.over.contains(&l)).then_some(p)
}

/// What the pair that holds between a net of class `a` and a net of class `b` asks, mm; 0 where none
/// holds (`holds`).
pub(crate) fn between(sc: &Scene, a: usize, b: usize) -> f64 {
    holds(sc, a, b).map_or(0.0, |p| p.clearance)
}

/// What two nets keep between them, mm: the larger of their own clearances (`clr`, per net: its own or
/// the board's), or what the rule that holds between their classes asks where that is more. The one
/// statement of it: the router's (`Router::keeps`), the exact test's of routed copper (`exact::Tight`)
/// and the arcs' (`finish::arcs`) are this.
pub(crate) fn keep(clr: &[f64], tab: Option<&PairTab>, a: u16, b: u16) -> f64 {
    clr[a as usize].max(clr[b as usize]).max(tab.map_or(0.0, |t| t.ask(a, b)))
}

/// Per class: the least the pairs ask between a net of it and a net of any class that has a net; empty
/// where the scene has no pair. It is what a rule that names one class comes to, which a scene states
/// as a pair with every class: a clearance of the class's nets from everything, and so theirs like
/// their own, kept in the field. A layer holds only what a pair asks beyond it (`PairTab`).
pub(crate) fn least(sc: &Scene) -> Vec<f64> {
    if sc.class_pairs.is_empty() {
        return Vec::new();
    }
    let n = sc.classes.len();
    let mut has = vec![false; n];
    for x in &sc.nets {
        if let Some(h) = has.get_mut(x.netclass) {
            *h = true;
        }
    }
    (0..n).map(|c| (0..n).filter(|&d| has[d]).map(|d| between(sc, c, d)).fold(f64::MAX, f64::min)).map(|v| if v == f64::MAX { 0.0 } else { v }).collect()
}

/// What the pairs ask between any two nets, and which nets read which layer.
pub struct PairTab {
    /// per net: its kind. Nets of which the pairs ask the same against every class there is are one
    /// kind, whatever their classes are called.
    kind: Vec<u16>,
    nk: usize,
    /// per kind and kind: what the pair that holds between a net of each asks, mm (0: none holds)
    ask: Vec<f64>,
    /// per net: the clearance the edge of its copper keeps of every net: its own or the board's. For
    /// the centre line of a side-by-side pair (`duo`), which is no net of the board: its two nets'.
    edge: Vec<f64>,
    /// the board's clearance
    board: f64,
    /// per net: the layers it reads, each with what it is asked more than `edge` there, in ticks
    /// (rounded up: on the grid a pair is kept to a tick more at most, never less)
    foes: Vec<Vec<(u16, Dist)>>,
    /// per net: the layer its copper is held in, `NO_LAYER` where no net reads one for it
    pub(crate) layer_of: Vec<u16>,
    /// per layer: how far from copper its distance is held, mm
    pub(crate) reach: Vec<f64>,
}

impl PairTab {
    /// The table of a scene: None where no pair holds between two nets there are. `centres`: the
    /// centre lines of the side-by-side pairs, each with its two nets (centre, p, n). `own_reach`: per
    /// net, how far from copper the field holds distance for it (its widest half-width or its via's
    /// radius, and its clearance); 0 for a net that is never searched for. A centre line is asked the
    /// most either of its nets is, beyond the clearance its pair keeps.
    pub(crate) fn new(sc: &Scene, centres: &[(u16, u16, u16)], own_reach: &[f64], pitch: f64) -> Option<PairTab> {
        if sc.class_pairs.is_empty() {
            return None;
        }
        let (n, board) = (sc.nets.len(), sc.rules.clearance);
        // the classes a net is asked by: its own, or for a centre line those of its pair's two nets
        let mut of: Vec<[usize; 2]> = sc.nets.iter().map(|x| [x.netclass; 2]).collect();
        let mut edge: Vec<f64> = sc.nets.iter().map(|x| board.max(x.clearance)).collect();
        let mut line = vec![false; n];
        for &(c, p, q) in centres {
            of[c as usize] = [sc.nets[p as usize].netclass, sc.nets[q as usize].netclass];
            edge[c as usize] = edge[p as usize].max(edge[q as usize]);
            line[c as usize] = true;
        }
        // the classes that have a net, and between each class and each of those, once
        let nc = sc.classes.len();
        let mut has = vec![false; nc];
        for (i, x) in sc.nets.iter().enumerate() {
            if !line[i] {
                has[x.netclass] = true;
            }
        }
        let there: Vec<usize> = (0..nc).filter(|&c| has[c]).collect();
        let nt = there.len();
        let mut cc = vec![0.0f64; nc * nt];
        for c in 0..nc {
            for (j, &d) in there.iter().enumerate() {
                cc[c * nt + j] = between(sc, c, d);
            }
        }
        if cc.iter().all(|v| *v <= 0.0) {
            return None;
        }
        // a net's row: what it is asked against each class there is. One row, one kind
        let row = |cl: [usize; 2]| -> Vec<u64> { (0..nt).map(|j| cc[cl[0] * nt + j].max(cc[cl[1] * nt + j]).to_bits()).collect() };
        let (mut rows, mut reps): (Vec<Vec<u64>>, Vec<[usize; 2]>) = (Vec::new(), Vec::new());
        let mut seen: HashMap<[usize; 2], u16> = HashMap::new();
        let mut kind = vec![0u16; n];
        for i in 0..n {
            kind[i] = match seen.get(&of[i]) {
                Some(&k) => k,
                None => {
                    let r = row(of[i]);
                    let k = rows.iter().position(|x| *x == r).unwrap_or_else(|| {
                        rows.push(r);
                        reps.push(of[i]);
                        rows.len() - 1
                    }) as u16;
                    seen.insert(of[i], k);
                    k
                }
            };
        }
        let nk = rows.len();
        // between two kinds: a net of the one (by the classes of the first net found of it; every net of
        // a kind gives the same, their rows being one) against the row of the other
        let place = |c: usize| there.iter().position(|&d| d == c);
        let mut ask = vec![0.0f64; nk * nk];
        for k1 in 0..nk {
            for k2 in 0..nk {
                ask[k1 * nk + k2] = reps[k1].iter().filter_map(|&c| place(c)).map(|j| f64::from_bits(rows[k2][j])).fold(0.0, f64::max);
            }
        }
        // what the field gives a kind's copper already, at the least: the least of its nets' own
        let mut least = vec![f64::MAX; nk];
        for i in 0..n {
            if !line[i] {
                let k = kind[i] as usize;
                least[k] = least[k].min(edge[i]);
            }
        }
        // a net that is searched for reads a kind's layer where their pair asks more than the field keeps
        // between the two (the larger of their own clearances)
        let mut layer_of_kind = vec![NO_LAYER; nk];
        let mut reach: Vec<f64> = Vec::new();
        let mut foes: Vec<Vec<(u16, Dist)>> = vec![Vec::new(); n];
        for i in 1..n {
            if own_reach.get(i).map_or(true, |r| *r <= 0.0) {
                continue;
            }
            for k2 in 0..nk {
                let a = ask[kind[i] as usize * nk + k2];
                if least[k2] == f64::MAX || a <= edge[i].max(least[k2]) + 1e-9 {
                    continue;
                }
                if layer_of_kind[k2] == NO_LAYER {
                    layer_of_kind[k2] = reach.len() as u16;
                    reach.push(0.0);
                }
                let (l, more) = (layer_of_kind[k2], a - edge[i]);
                reach[l as usize] = reach[l as usize].max(own_reach[i] + more);
                foes[i].push((l, (more / TICK - 1e-9).ceil() as Dist));
            }
        }
        // (as the field's own reach: a grid step for the sag of a piece between two nodes, and the rounding)
        for r in reach.iter_mut() {
            *r += pitch + REACH_ROUND;
        }
        let layer_of: Vec<u16> = (0..n).map(|i| if line[i] { NO_LAYER } else { layer_of_kind[kind[i] as usize] }).collect();
        Some(PairTab { kind, nk, ask, edge, board, foes, layer_of, reach })
    }

    /// What the pair that holds between two nets asks, mm; 0 where none holds.
    #[inline]
    pub(crate) fn ask(&self, a: u16, b: u16) -> f64 {
        self.ask[self.kind[a as usize] as usize * self.nk + self.kind[b as usize] as usize]
    }

    /// The layers a net reads, each with what it is asked more there, in ticks.
    #[inline]
    pub(crate) fn foes(&self, net: u16) -> &[(u16, Dist)] {
        &self.foes[net as usize]
    }

    /// How much further than the field holds it net `net` keeps from routed copper of net `of`, mm:
    /// what their pair asks beyond `net`'s own clearance and beyond the room `of`'s copper has in the
    /// field already (what `of` asks more than the board, by which its copper stands wider there).
    pub(crate) fn beyond(&self, net: u16, of: u16) -> f64 {
        (self.ask(net, of) - self.edge[net as usize] - (self.edge[of as usize] - self.board)).max(0.0)
    }

    /// The most a pair asks between a net and any net there is, mm; 0 where none names it.
    pub(crate) fn most(&self, net: u16) -> f64 {
        let k = self.kind[net as usize] as usize;
        self.ask[k * self.nk..(k + 1) * self.nk].iter().cloned().fold(0.0, f64::max)
    }

    /// How many layers there are.
    pub(crate) fn layers(&self) -> usize {
        self.reach.len()
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A scene of four pads a net, on a board of two layers: `classes`, `pairs` and `rules` as scene 2
    /// states them, and the nets by name and class.
    pub(crate) fn scene(rules: &str, classes: &str, pairs: &str, nets: &[(&str, &str)]) -> Scene {
        let nets_j: Vec<String> = nets.iter().map(|(n, c)| format!(r#"{{"name": "{}", "class": "{}"}}"#, n, c)).collect();
        let pads: Vec<String> = nets
            .iter()
            .enumerate()
            .flat_map(|(i, (n, _))| {
                let y = 2.0 + 2.0 * i as f64;
                [2.0, 18.0].into_iter().enumerate().map(move |(k, x)| {
                    format!(
                        r#"{{"ref": "{}{}", "num": "1", "net": "{}", "at": [{}, {}], "tht": false, "shape": {{"poly": [[{}, {}], [{}, {}], [{}, {}], [{}, {}]]}}}}"#,
                        n,
                        k,
                        n,
                        x,
                        y,
                        x - 0.5,
                        y - 0.5,
                        x + 0.5,
                        y - 0.5,
                        x + 0.5,
                        y + 0.5,
                        x - 0.5,
                        y + 0.5
                    )
                })
            })
            .collect();
        let text = format!(
            r#"{{"version": 2, "stack": {{"copper": ["F.Cu", "B.Cu"]}},
               "rules": {{"track": 0.2, "clearance": 0.2, "via": 0.6, "drill": 0.3, "edge": 0.3, "hole_clearance": 0.25{}}},
               "classes": [{}], "class_pairs": [{}],
               "outline": [{{"line": [0, 0, 20, 0]}}, {{"line": [20, 0, 20, 20]}}, {{"line": [20, 20, 0, 20]}}, {{"line": [0, 20, 0, 0]}}],
               "nets": [{}], "pads": [{}]}}"#,
            rules,
            classes,
            pairs,
            nets_j.join(", "),
            pads.join(", ")
        );
        Scene::parse(&text).expect("the scene reads")
    }

    pub(crate) const THREE: &str = r#"{"name": "QUIET"}, {"name": "SURGE"}, {"name": "LOUD"}"#;
    const MADE: &str = r#"{"name": "QUIET"}, {"name": "SURGE"}, {"name": "LOUD"}, {"name": "SURGE,QUIET", "of": ["SURGE", "QUIET"]}"#;
    pub(crate) const NETS: &[(&str, &str)] = &[("Q", "QUIET"), ("L", "LOUD"), ("D", "Default"), ("S", "SURGE")];

    /// (a net's reach as the router gives it: half a track and the board's clearance)
    pub(crate) fn reach_of(sc: &Scene) -> Vec<f64> {
        sc.nets.iter().enumerate().map(|(i, x)| if i == 0 { 0.0 } else { x.width / 2.0 + sc.rules.clearance.max(x.clearance) }).collect()
    }

    #[test]
    fn without_a_pair_there_is_no_table() {
        let sc = scene("", THREE, "", NETS);
        assert!(least(&sc).is_empty());
        assert!(PairTab::new(&sc, &[], &reach_of(&sc), 0.1).is_none());
    }

    #[test]
    fn a_pair_of_two_classes_gives_each_a_layer_the_other_reads() {
        let sc = scene("", THREE, r#"{"a": "QUIET", "b": "LOUD", "clearance": 0.5}"#, NETS);
        // (no class is asked anything of every class: nothing is a net's own)
        assert!(least(&sc).iter().all(|v| *v == 0.0), "{:?}", least(&sc));
        let t = PairTab::new(&sc, &[], &reach_of(&sc), 0.1).expect("a table");
        let (q, l, d, s) = (1u16, 2u16, 3u16, 4u16);
        assert_eq!((t.ask(q, l), t.ask(l, q), t.ask(q, d), t.ask(q, q), t.ask(l, l), t.ask(d, s)), (0.5, 0.5, 0.0, 0.0, 0.0, 0.0));
        // D and S are asked the same of everything: one kind, and of no layer
        assert_eq!(t.kind[d as usize], t.kind[s as usize]);
        assert_eq!(t.layers(), 2);
        assert_eq!((t.layer_of[d as usize], t.layer_of[s as usize], t.layer_of[0]), (NO_LAYER, NO_LAYER, NO_LAYER));
        assert!(t.layer_of[q as usize] != NO_LAYER && t.layer_of[l as usize] != NO_LAYER && t.layer_of[q as usize] != t.layer_of[l as usize]);
        // each reads the other's layer, 0.3 mm beyond its own 0.2: thirty ticks
        assert_eq!(t.foes(q), &[(t.layer_of[l as usize], 30)]);
        assert_eq!(t.foes(l), &[(t.layer_of[q as usize], 30)]);
        assert!(t.foes(d).is_empty() && t.foes(s).is_empty());
        // a layer is held as far as its reader's own reach and what is asked more, a step and the rounding
        for r in &t.reach {
            assert!((r - (0.1 + 0.2 + 0.3 + 0.1 + 0.03)).abs() < 1e-9, "{}", r);
        }
        assert!((t.beyond(q, l) - 0.3).abs() < 1e-12 && t.beyond(q, d) == 0.0);
    }

    #[test]
    fn the_most_a_net_is_asked_is_over_every_net_there_is() {
        let pairs = r#"{"a": "QUIET", "b": "LOUD", "clearance": 0.5}, {"a": "SURGE", "b": "LOUD", "clearance": 1.0}"#;
        let sc = scene("", THREE, pairs, NETS);
        let t = PairTab::new(&sc, &[], &reach_of(&sc), 0.1).expect("a table");
        let (q, l, d, s) = (1u16, 2u16, 3u16, 4u16);
        assert_eq!((t.most(q), t.most(l), t.most(d), t.most(s)), (0.5, 1.0, 0.0, 1.0));
    }

    #[test]
    fn a_rule_of_one_class_is_that_class_s_own_clearance_and_no_layer() {
        // QUIET against every class, as a scene made from a board states a rule that names QUIET alone
        let all = ["Default", "QUIET", "SURGE", "LOUD"].iter().map(|c| format!(r#"{{"a": "QUIET", "b": "{}", "clearance": 0.5}}"#, c)).collect::<Vec<_>>().join(", ");
        let mut sc = scene("", THREE, &all, NETS);
        let l = least(&sc);
        assert_eq!(l, [0.0, 0.5, 0.0, 0.0], "QUIET is asked 0.5 of everything");
        // (as the router takes it: the net's own)
        for i in 1..sc.nets.len() {
            let c = sc.nets[i].netclass;
            sc.nets[i].clearance = sc.nets[i].clearance.max(l[c]);
        }
        let t = PairTab::new(&sc, &[], &reach_of(&sc), 0.1).expect("a table");
        assert_eq!((t.ask(1, 2), t.ask(1, 3), t.ask(2, 3)), (0.5, 0.5, 0.0));
        assert_eq!(t.layers(), 0, "the field keeps 0.5 round QUIET's copper already");
        assert!((1..5).all(|i| t.foes(i).is_empty()));
        // a later rule between two classes asks more of QUIET and LOUD alone: that is a layer each
        let more = format!(r#"{}, {{"a": "QUIET", "b": "LOUD", "clearance": 0.8}}"#, all);
        let mut sc = scene("", THREE, &more, NETS);
        let l = least(&sc);
        assert_eq!(l, [0.0, 0.5, 0.0, 0.0]);
        for i in 1..sc.nets.len() {
            let c = sc.nets[i].netclass;
            sc.nets[i].clearance = sc.nets[i].clearance.max(l[c]);
        }
        let t = PairTab::new(&sc, &[], &reach_of(&sc), 0.1).expect("a table");
        assert_eq!((t.ask(1, 2), t.ask(1, 3)), (0.8, 0.5));
        assert_eq!(t.layers(), 2);
        // QUIET keeps 0.5 of its own already: 0.3 more of LOUD; LOUD 0.2 of its own: 0.6 more of QUIET
        assert_eq!((t.foes(1), t.foes(2)), (&[(t.layer_of[2], 30)][..], &[(t.layer_of[1], 60)][..]));
        // what LOUD keeps of QUIET's routed copper beyond the field: QUIET's copper stands 0.3 wider there
        assert!((t.beyond(2, 1) - 0.3).abs() < 1e-12 && (t.beyond(1, 2) - 0.3).abs() < 1e-12);
    }

    #[test]
    fn the_pair_that_holds_is_the_checks() {
        let (wide, fine) = (r#"{"a": "QUIET", "b": "LOUD", "clearance": 0.5}"#, r#"{"a": "LOUD", "b": "SURGE", "clearance": 0.25}"#);
        let nets: &[(&str, &str)] = &[("Q", "QUIET"), ("L", "LOUD"), ("B", "SURGE,QUIET")];
        // the last pair that names a class of each: for the net in both, whichever comes last
        let sc = scene("", MADE, &format!("{}, {}", wide, fine), nets);
        let t = PairTab::new(&sc, &[], &reach_of(&sc), 0.1).expect("a table");
        assert_eq!((t.ask(1, 2), t.ask(3, 2)), (0.5, 0.25));
        assert!(t.kind[1] != t.kind[3], "a pair tells the two apart");
        let sc = scene("", MADE, &format!("{}, {}", fine, wide), nets);
        let t = PairTab::new(&sc, &[], &reach_of(&sc), 0.1).expect("a table");
        assert_eq!((t.ask(1, 2), t.ask(3, 2)), (0.5, 0.5));
        assert_eq!(t.kind[1], t.kind[3], "and here none does: one kind, one layer");
        // a pair the layers' own rules stand over everywhere is no pair; over one layer it is kept on all
        let layers = r#", "layers": [{"layer": "F.Cu", "clearance": 0.2}, {"layer": "B.Cu", "clearance": 0.2}]"#;
        let sc = scene(layers, THREE, wide, NETS);
        assert_eq!(between(&sc, 1, 3), 0.0);
        assert!(PairTab::new(&sc, &[], &reach_of(&sc), 0.1).is_none());
        let sc = scene(layers, THREE, r#"{"a": "QUIET", "b": "LOUD", "clearance": 0.5, "over": ["B.Cu"]}"#, NETS);
        assert_eq!(between(&sc, 1, 3), 0.5);
        let sc = scene(r#", "layers": [{"layer": "F.Cu", "clearance": 0.2}]"#, THREE, wide, NETS);
        assert_eq!(between(&sc, 1, 3), 0.5, "B.Cu has no clearance of its own");
        // a layer with a width alone has no clearance for a pair to stand under
        let sc = scene(r#", "layers": [{"layer": "F.Cu", "track": 0.3}, {"layer": "B.Cu", "track": 0.3}]"#, THREE, wide, NETS);
        assert_eq!(between(&sc, 1, 3), 0.5);
    }

    #[test]
    fn a_centre_line_is_asked_the_most_either_of_its_nets_is() {
        let pair = r#"{"a": "QUIET", "b": "LOUD", "clearance": 0.5}"#;
        let mut sc = scene("", THREE, pair, &[("P", "QUIET"), ("N", "Default"), ("L", "LOUD")]);
        // (the line as `duo::plan` adds it: a net of no class, its clearance the pair's and half its breadth)
        sc.nets.push(crate::scene::Net::plain("P/N (centre line)".into(), crate::scene::Class::Signal, 0.2, 0.2 + 0.2 + 0.01));
        let mut reach = reach_of(&sc);
        reach[4] = 0.1 + sc.nets[4].clearance;
        let t = PairTab::new(&sc, &[(4, 1, 2)], &reach, 0.1).expect("a table");
        assert_eq!((t.ask(4, 3), t.ask(1, 3), t.ask(2, 3)), (0.5, 0.5, 0.0));
        // beyond the clearance its pair keeps (0.2), not its own (which carries half the pair's breadth)
        assert_eq!(t.foes(4), &[(t.layer_of[3], 30)]);
        assert_eq!(t.layer_of[4], NO_LAYER, "a centre line is no copper");
        // LOUD reads QUIET's layer; the line's reach is its own and what is asked more
        assert_eq!(t.foes(3), &[(t.layer_of[1], 30)]);
        assert!((t.reach[t.layer_of[3] as usize] - (reach[4] + 0.3 + 0.1 + 0.03)).abs() < 1e-9);
    }

    /// The router takes a rule that names one class as its nets' own clearance: the field keeps it,
    /// and there is no layer.
    #[test]
    fn the_router_takes_a_rule_of_one_class_as_its_nets_own_clearance() {
        use crate::route::{Cfg, Router};
        let all = ["Default", "QUIET", "SURGE", "LOUD"].iter().map(|c| format!(r#"{{"a": "QUIET", "b": "{}", "clearance": 0.5}}"#, c)).collect::<Vec<_>>().join(", ");
        let r = Router::new(scene("", THREE, &all, NETS), Cfg::default()).expect("a router");
        assert_eq!((r.net_clr(1), r.net_clr(2), r.net_clr(3), r.net_clr(4)), (0.5, 0.2, 0.2, 0.2));
        assert_eq!(r.f.pk, 0, "no layer");
        assert!((1..5).all(|n| r.foes(n).is_empty()));
    }

    /// The layers are counted with the field's nodes against the most the router takes
    /// (`Cfg::max_cells`), and one too many is said before any is made.
    #[test]
    fn layers_the_router_has_no_room_for_are_said() {
        use crate::route::{Cfg, Router};
        let pair = r#"{"a": "QUIET", "b": "LOUD", "clearance": 0.5}"#;
        let cells = Router::new(scene("", THREE, "", NETS), Cfg::default()).expect("a router").f.cells.len();
        let cfg = |n: usize| Cfg { max_cells: n, ..Cfg::default() };
        assert!(Router::new(scene("", THREE, "", NETS), cfg(2 * cells)).is_ok(), "the board alone fits");
        let said = Router::new(scene("", THREE, pair, NETS), cfg(2 * cells)).err().expect("two layers more do not fit");
        assert!(said.contains("2 more layers of the field"), "{}", said);
        assert!(Router::new(scene("", THREE, pair, NETS), cfg(3 * cells)).is_ok(), "with room for the two they do");
    }

    /// The exact index is asked after fixed copper as far from a piece of track as the widest rule
    /// reaches: 2 mm here, on a board whose field looks 0.63 mm.
    #[test]
    fn the_exact_index_finds_fixed_copper_as_far_off_as_a_rule_asks() {
        use crate::route::{Cfg, Router};
        let r = Router::new(scene("", THREE, r#"{"a": "QUIET", "b": "LOUD", "clearance": 2.0}"#, NETS), Cfg::default()).expect("a router");
        // QUIET's pad is 1 mm square at (2, 2), its edge at y 2.5; a piece of LOUD's, 0.2 mm wide, lies
        // level with that edge, its middle `off` from it
        let clear = |off: f64| r.statics.track_clear((1.5, 2.5 + off), (2.5, 2.5 + off), 0.1, 0.2, 1, 2);
        for i in 0..18 {
            let off = 0.35 + 0.1 * i as f64;
            assert!(!clear(off), "{:.2} mm from the pad", off);
        }
        assert!(clear(2.15));
    }

    /// A net with a clearance of its own stands that much wider in the field (`DynObj::r`); its layer
    /// holds its copper as it is, so what a rule asks of another net is measured from the copper.
    #[test]
    fn a_layer_holds_the_copper_of_a_net_with_a_clearance_of_its_own_as_it_is() {
        use crate::field::{DynObj, Kind, NO_JOB};
        use crate::route::{Cfg, Router};
        let mut sc = scene("", THREE, r#"{"a": "QUIET", "b": "LOUD", "clearance": 0.5}"#, NETS);
        sc.nets[1].clearance = 0.3;
        let mut r = Router::new(sc, Cfg::default()).expect("a router");
        let (q, l, d) = (1u16, 2u16, 3u16);
        assert!((r.more_clr(q) - 0.1).abs() < 1e-12);
        // a track of QUIET's along y = 10, 0.2 mm wide, as the router lays it: 0.1 mm wider each side
        r.f.add_obj(DynObj { kind: Kind::Track, net: q, job: NO_JOB, locked: false, layer: 0, ax: 5.0, ay: 10.0, bx: 15.0, by: 10.0, r: 0.1 + r.more_clr(q), alive: true });
        let (x, y) = r.f.node_near(10.0, 10.7);
        let off = (r.f.wy(y) - 10.0).abs();
        let ticks = |mm: f64| (mm / TICK).round() as i64;
        // LOUD has what is left to the copper, less the 0.3 mm the rule asks it beyond its own 0.2 mm
        let left = r.droom(r.f.idx(0, y, x), l) as i64;
        assert!((left - ticks(off - 0.1 - 0.3)).abs() <= 1, "{} ticks, {:.3} mm off the line", left, off);
        // a net of neither class reads the field, where QUIET's copper stands 0.1 mm wider
        let left = r.droom(r.f.idx(0, y, x), d) as i64;
        assert!((left - ticks(off - 0.2)).abs() <= 1, "{} ticks", left);
    }
}
