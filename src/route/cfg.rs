//! What the router may be told: the grid, the prices, the limits.

#[derive(Clone)]
pub struct Cfg {
    /// grid pitch, mm
    pub pitch: f64,
    /// the heuristic's weight: 1 is exact A*, more is faster and a little less tidy
    pub weight: f64,
    /// the weight once the search may cross other nets' copper
    pub weight_soft: f64,
    /// what a via costs, in mm of track
    pub via_mm: f64,
    /// what the via of a plane drop costs, in mm of track (a second pad shares a via nearer than this)
    pub plane_via_mm: f64,
    /// what it costs a plane drop to end on a via or a pad its net already has, in mm of track. As much
    /// as a via of its own (`plane_via_mm`): a pad of a plane net gets its own via beside it, and shares
    /// another's only where that one is nearer than the room for its own
    pub share_mm: f64,
    /// what a 45 degree bend costs, in mm of track
    pub turn_mm: f64,
    /// how much dearer a track is on an inner layer
    pub inner_mul: f64,
    /// what starting a stub (a net narrower than it asks, at its pad: `stub`) costs, in mm of track, and
    /// how much dearer each step of it is: a pad is left at the net's full width where that way is not
    /// dearer than this
    pub narrow_mm: f64,
    pub narrow_mul: u32,
    /// what leaving a long pad by its side costs, in mm of track (`passes::exits`): a preference for the
    /// end, less than any way round
    pub exit_mm: f64,
    /// and what it costs on a board that stayed open, routed once more to keep the room beside its parts
    pub exit_firm_mm: f64,
    /// what a step across another net's pour costs, in steps on top of its own (`passes::cross`); 0: nothing
    pub cross_mul: f64,
    /// nets wired as nets though the board draws them no pour (`--tracks`): the ground, where the board
    /// has no pour of it
    pub tracks: Vec<String>,
    /// nets that are joined off this board: each of their pads gets a via and nothing else (`--drops`)
    pub drops: Vec<String>,
    /// the nets to route, by name, `*` for any run of letters (`--nets`); empty: every net the scene asks for
    pub nets: Vec<String>,
    /// nets to leave as they are (`--except`), over `nets`
    pub except: Vec<String>,
    /// the nets that give way (`--slow`): lines that are set and stay, which may be any length
    pub slow: Vec<String>,
    /// nets that give way no longer though `slow` names them, each by its whole name: a run sets it
    /// for the nets its routing left open while they gave way, and routes the board once more
    /// (`drive::board`)
    pub stand: Vec<String>,
    /// how many times more a net that gives way pays to stand in the copper of one that does not, and
    /// how many times less the other pays to stand in its copper (`--yield`): 1, where their place in
    /// the order is all that is left, to 100
    pub yield_mul: f64,
    /// nets whose tracks are kept to layers (`--route-on 'CLK*=B.Cu'`): a name with `*`, and the layers its
    /// tracks may run on. Vias are not part of it: a through via goes through every layer as always.
    pub route_on: Vec<(String, Vec<String>)>,
    /// copper layers no track is laid on (`--closed In2.Cu`): the pours on such a layer are fill all the
    /// same, and a pad of a poured net goes down to its pour there by a via
    pub closed: Vec<String>,
    /// taps (`--taps PIN=PAD`): a pin, REF.NUM, whose only copper is one run from PAD, over the scene's own
    pub taps: Vec<(String, String)>,
    /// near pairs (`--near PAD=TO`): PAD is joined to the copper TO stands in by a track on their own
    /// layer, over the scene's own
    pub near: Vec<(String, String)>,
    /// bypass pairs (`--bypass CAP=PIN`): a near pair, CAP to PIN, whose pin goes on to the rest of its
    /// net from CAP: the via to the net's pour stands at the capacitor, and the pin is fed through it
    pub bypass: Vec<(String, String)>,
    /// guides (`astar guide`, `route::guide`): a net taken from one pad to another through checkpoints
    pub guides: Vec<super::guide::Guide>,
    /// how near a checkpoint the track passes, mm: the checkpoint is the round of this radius. The path is
    /// found and pulled tight within half of it, and an arc that cuts its corner there stays within all of it
    pub guide_mm: f64,
    /// how far a checkpoint no track can come to may be moved to a place one can, mm
    pub guide_reach_mm: f64,
    /// how far a stub reaches from the copper of the pad it stands on: a net kept to layers may run that
    /// far on another layer, to reach a via, and a net may be drawn narrower than it asks that far, where
    /// its full width does not fit (`stub`)
    pub stub_mm: f64,
    /// what crossing another net's copper (which is then lifted and re-routed) costs, in mm of track
    pub rip_mm: f64,
    /// the same for a plane drop looking for its via
    pub rip_drop_mm: f64,
    /// how far a fence runs out of a narrow pad past its end, mm
    pub fence_mm: f64,
    /// how far the fan lane in front of a fence reaches, mm, and what another net pays per mm inside it
    pub lane_mm: f64,
    pub lane_toll: f64,
    /// what a via costs more, in mm of track, where its own lane's mouth overlaps a neighbour's
    pub mouth_mm: f64,
    /// a pad at least this big both ways may take a via of its own net when it cannot get out otherwise, mm
    pub vip_mm: f64,
    /// how many rounds of routing clashing nets again, and how much dearer a clash gets each round
    pub rounds: u32,
    pub pressure: f64,
    /// stop starting new work after this many seconds (0: never)
    pub budget_s: f64,
    /// the radius of the arcs the corners are turned into at the end, mm (0: corners stay sharp)
    pub radius_mm: f64,
    /// passes left out, by name (`passes::PASSES`)
    pub skip: Vec<String>,
    /// passes that run only where they are asked for (`passes::ASKED`) and that this run asks for, by
    /// name; one that is also left out is left out
    pub with: Vec<String>,
    /// a board that stays open is routed the once, not again with the style rules eased (`drive::board`):
    /// for a caller that has its own next move for an open net (`io::free` lifts more)
    pub once: bool,
    /// where a way is looked for for a stated pair's own track that the board came without (its pads
    /// are joined as their net is): everywhere (`None`: a route of a board), or only where the bounds of
    /// the pair's pads, taken together, reach into one of these boxes (x0, y0, x1, y1), the places
    /// where copper changed: a pair gains room only where a neighbour's copper moved off its lane.
    /// A pair whose pads copper that stands joins already (`Router::joined`) is laid no track by any
    /// route; with boxes given it is looked at there, and one with a way now that a route would keep is
    /// noted (`Router::room`).
    /// `io::free` gives them: to a read of a board (its read-back, which asks whether the board is
    /// whole) the bounds of the copper that differs from the board as it came, and none for that board
    /// itself; to a move's route the moved pads, where they stood and where they stand, and each piece
    /// of copper lifted before the first round.
    pub pairs_at: Option<Vec<(f64, f64, f64, f64)>>,
    /// the largest grid the router will build: nodes times layers (12 bytes each, and as much again for the search)
    pub max_cells: usize,
    pub verbose: bool,
}

impl Default for Cfg {
    fn default() -> Cfg {
        Cfg {
            pitch: 0.1,
            weight: 2.0,
            weight_soft: 4.0,
            via_mm: 5.0,
            plane_via_mm: 1.5,
            share_mm: 1.5,
            turn_mm: 0.2,
            inner_mul: 2.0,
            narrow_mm: 4.0,
            narrow_mul: 4,
            exit_mm: 0.3,
            exit_firm_mm: 2.0,
            cross_mul: 2.0,
            tracks: Vec::new(),
            drops: Vec::new(),
            nets: Vec::new(),
            except: Vec::new(),
            slow: Vec::new(),
            stand: Vec::new(),
            yield_mul: 4.0,
            route_on: Vec::new(),
            closed: Vec::new(),
            taps: Vec::new(),
            near: Vec::new(),
            bypass: Vec::new(),
            guides: Vec::new(),
            guide_mm: 0.5,
            guide_reach_mm: 2.0,
            stub_mm: 2.5,
            rip_mm: 8.0,
            rip_drop_mm: 3.0,
            fence_mm: 0.35,
            lane_mm: 1.2,
            lane_toll: 15.0,
            mouth_mm: 6.0,
            vip_mm: 1.5,
            rounds: 40,
            pressure: 1.4,
            budget_s: 0.0,
            radius_mm: 1.0,
            skip: Vec::new(),
            with: Vec::new(),
            once: false,
            pairs_at: None,
            max_cells: 120_000_000,
            verbose: false,
        }
    }
}

impl Cfg {
    /// Does the run name this net as one that gives way (`slow`), and not as one that gives way no
    /// longer (`stand`)?
    pub(crate) fn gives_way(&self, name: &str) -> bool {
        self.slow.iter().any(|p| super::like(p, name)) && !self.stand.iter().any(|s| s == name)
    }

    /// Are these settings the router can run with? The first thing wrong is the error.
    pub fn check(&self) -> Result<(), String> {
        if !(0.01..=1.0).contains(&self.pitch) {
            return Err(format!("the pitch is {} mm: it must be 0.01 to 1", self.pitch));
        }
        // a price is at most ten metres of track: past that the search's sums no longer hold
        for (name, v) in [
            ("--weight", self.weight),
            ("--weight-soft", self.weight_soft),
            ("--via", self.via_mm),
            ("--plane-via", self.plane_via_mm),
            ("--share", self.share_mm),
            ("--turn", self.turn_mm),
            ("the stub price", self.narrow_mm),
            ("the exit price", self.exit_mm),
            ("--cross", self.cross_mul),
            ("--inner", self.inner_mul),
            ("--rip", self.rip_mm),
            ("--rip-drop", self.rip_drop_mm),
            ("--fence", self.fence_mm),
            ("--lane", self.lane_mm),
            ("--toll", self.lane_toll),
            ("the mouth price", self.mouth_mm),
            ("the via-in-pad size", self.vip_mm),
            ("--pressure", self.pressure),
            ("--radius", self.radius_mm),
            ("--seconds", self.budget_s),
            ("--within", self.guide_mm),
            ("--reach", self.guide_reach_mm),
        ] {
            let top = match name {
                "--weight" | "--weight-soft" | "--inner" | "--pressure" | "--radius" | "--lane" | "--fence" | "--within" | "--reach" => 100.0,
                "--seconds" => 1e9,
                _ => 10_000.0,
            };
            if !(0.0..=top).contains(&v) {
                return Err(format!("{} is {}: it must be 0 to {}", name, v, top));
            }
        }
        if self.inner_mul <= 0.0 || self.pressure <= 0.0 {
            return Err("--inner and --pressure must be more than 0".into());
        }
        // (under 1 the two prices would change places: the nets named would be the ones given way to)
        if !(1.0..=100.0).contains(&self.yield_mul) {
            return Err(format!("--yield is {}: it must be 1 to 100", self.yield_mul));
        }
        if let Some(s) = self.skip.iter().find(|s| crate::passes::index(s).is_none()) {
            return Err(format!("no pass is called {}: the passes are {}", s, crate::passes::PASSES.iter().map(|p| p.name).collect::<Vec<_>>().join(", ")));
        }
        if let Some(s) = self.with.iter().find(|s| !crate::passes::ASKED.contains(&s.as_str())) {
            return Err(format!("{} is not a pass that runs only where it is asked for: those are {}", s, crate::passes::ASKED.join(", ")));
        }
        Ok(())
    }
}
