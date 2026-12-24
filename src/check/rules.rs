//! What the scene's rules ask between two things: the check's own reading of docs/scene.md and of
//! router-bench's CONTRACT.md, sharing nothing with the router's.

use crate::scene::Scene;

pub struct Rules<'a> {
    sc: &'a Scene,
}

impl<'a> Rules<'a> {
    pub fn new(sc: &'a Scene) -> Rules<'a> {
        Rules { sc }
    }

    /// Has the net a clearance of its own (scene 1.1's and 2's `clearance` on a net).
    fn has_own(&self, net: u16) -> bool {
        net != 0 && self.sc.nets[net as usize].clearance > 0.0
    }

    /// The clearance one net asks for on one layer: its own, else its class's rule for that layer, else
    /// its class's, else the Default's.
    fn of_net(&self, net: u16, layer: usize) -> f64 {
        let n = &self.sc.nets[net as usize];
        if self.has_own(net) {
            return n.clearance;
        }
        if let Some(c) = self.sc.classes.get(n.netclass) {
            if let Some(v) = c.layer_rules.iter().find(|r| r.layer == layer).and_then(|r| r.clearance) {
                return v;
            }
            if let Some(v) = c.clearance {
                return v;
            }
        }
        self.sc.rules.clearance
    }

    /// Is the net in class `k`: its class is `k`, or is made of classes of which `k` is one (a net in
    /// several classes, docs/scene.md `of`).
    fn in_class(&self, net: u16, k: usize) -> bool {
        let c = self.sc.nets[net as usize].netclass;
        c == k || self.sc.classes.get(c).map_or(false, |x| x.of.contains(&k))
    }

    /// Does a keep-out keep a net's copper out: the net is of the area's class where the area names
    /// one (docs/scene.md `keepouts`: `class`), and is neither the net the area lets through (`net`)
    /// nor one of those it lets through besides (`lets`).
    pub fn kept_out(&self, k: &crate::scene::Keepout, net: u16) -> bool {
        k.class.map_or(true, |c| net != 0 && self.in_class(net, c)) && (k.net == 0 || k.net != net) && !k.lets.contains(&net)
    }

    /// Between two nets on one layer: the pair of `class_pairs` that holds there (`pair_on`); else the
    /// layer's own rule; else the larger of the two nets' own.
    ///
    /// This is KiCad's order (drc_engine.cpp, `EvalRules`): every rule that matches is applied in the
    /// file's order and replaces what stood, a class's clearance included, so the last one holds,
    /// larger or smaller. A scene made from a board gives a net its class's clearance as its own
    /// wherever that is more than the board's, so a pair holds over a net's own clearance too; and it
    /// says on which layers a pair came after the layer's rule (`ClassPair::over`).
    fn on_layer(&self, a: u16, b: u16, layer: usize) -> f64 {
        if let Some(p) = self.pair_on(a, b, layer) {
            return p.clearance;
        }
        if let Some(v) = self.sc.rules.layer_rules.iter().find(|r| r.layer == layer).and_then(|r| r.clearance) {
            return v;
        }
        self.of_net(a, layer).max(self.of_net(b, layer))
    }

    /// The pair of `class_pairs` that names a class of each of two nets, the last in the list where
    /// several do.
    fn pair(&self, a: u16, b: u16) -> Option<&'a crate::scene::ClassPair> {
        let both = |x: usize, y: usize| self.in_class(a, x) && self.in_class(b, y);
        self.sc.class_pairs.iter().rev().find(|p| both(p.a, p.b) || both(p.b, p.a))
    }

    /// The pair that holds between two nets on one layer: their pair, unless the layer has a clearance
    /// of its own and the pair does not say it holds over it. (Only the last pair that names the two
    /// is asked: where it stood before the layer's rule, so did every other that names them.)
    fn pair_on(&self, a: u16, b: u16, layer: usize) -> Option<&'a crate::scene::ClassPair> {
        let p = self.pair(a, b)?;
        let ruled = self.sc.rules.layer_rules.iter().any(|r| r.layer == layer && r.clearance.is_some());
        (!ruled || p.over.contains(&layer)).then_some(p)
    }

    /// Whose word `between` is, where it is a class pair's: the pair's two classes by name. None where
    /// a net's or a class's own clearance gives it, or a layer's rule.
    pub fn pair_named(&self, a: u16, b: u16, lmask: u32) -> Option<(&'a str, &'a str)> {
        let sc = self.sc;
        // (the pair of a layer where it holds: on another a layer's rule may have replaced it)
        let p = (0..sc.layers.len()).filter(|l| lmask & (1 << l) != 0).find_map(|l| self.pair_on(a, b, l))?;
        (p.clearance == self.between(a, b, lmask)).then(|| (sc.classes[p.a].name.as_str(), sc.classes[p.b].name.as_str()))
    }

    /// Between copper of two nets that share the layers of `lmask`: the most any of those layers asks.
    pub fn between(&self, a: u16, b: u16, lmask: u32) -> f64 {
        let mut most = 0.0f64;
        for l in 0..self.sc.layers.len() {
            if lmask & (1 << l) != 0 {
                most = most.max(self.on_layer(a, b, l));
            }
        }
        most
    }

    /// A via's size and drill when the plan does not say: the net's own, else its class's, else the rules'.
    pub fn via_of(&self, net: u16) -> (f64, f64) {
        let n = &self.sc.nets[net as usize];
        let c = self.sc.classes.get(n.netclass);
        (n.via.or(c.and_then(|c| c.via)).unwrap_or(self.sc.rules.via), n.drill.or(c.and_then(|c| c.drill)).unwrap_or(self.sc.rules.drill))
    }

    /// The farthest any rule reaches: no two things farther apart than this can break one.
    pub fn reach(&self) -> f64 {
        let sc = self.sc;
        let r = &sc.rules;
        let mut most = r.clearance.max(r.edge).max(r.hole_clearance).max(r.hole_to_hole.unwrap_or(0.0));
        for v in r.layer_rules.iter().filter_map(|x| x.clearance) {
            most = most.max(v);
        }
        for c in &sc.classes {
            most = most.max(c.clearance.unwrap_or(0.0));
            for v in c.layer_rules.iter().filter_map(|x| x.clearance) {
                most = most.max(v);
            }
        }
        for p in &sc.class_pairs {
            most = most.max(p.clearance);
        }
        for n in &sc.nets {
            most = most.max(n.clearance);
        }
        for p in &sc.pads {
            most = most.max(p.clearance);
        }
        most
    }
}
