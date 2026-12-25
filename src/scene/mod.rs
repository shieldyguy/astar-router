//! The scene: the board as the router is given it. Two formats are read: router-bench's 1.1 (its
//! CONTRACT.md) and astar's own scene 2 (docs/scene.md), which carries what 1.1 has no place for.
//! What scene 2 adds is carried here and not used until its track uses it (`Scene::carried_unused`).

mod check;
mod read;
mod read2;

use crate::geom::Shape;

#[derive(Clone)]
pub struct Rules {
    pub track: f64,
    pub clearance: f64,
    pub via: f64,
    pub drill: f64,
    pub edge: f64,
    pub hole_clearance: f64,
    /// (scene 2) hole edge to hole edge
    pub hole_to_hole: Option<f64>,
    /// (scene 2) the fewest spokes a thermal relief may be left with (KiCad's default: 2)
    pub min_spokes: Option<f64>,
    /// (scene 2) what the fab can make: nothing is drawn or narrowed below these
    pub floors: Floors,
    /// (scene 2) rules that hold on one layer only; they replace the class's there
    pub layer_rules: Vec<LayerRule>,
}

#[derive(Clone, Default)]
pub struct Floors {
    pub track: Option<f64>,
    pub clearance: Option<f64>,
    pub via: Option<f64>,
    pub drill: Option<f64>,
    pub annular: Option<f64>,
    pub hole_to_hole: Option<f64>,
    pub edge: Option<f64>,
}

#[derive(Clone)]
pub struct LayerRule {
    pub layer: usize,
    pub track: Option<f64>,
    pub clearance: Option<f64>,
}

/// (scene 2) A net class. classes[0] is the Default class.
#[derive(Clone)]
pub struct NetClass {
    pub name: String,
    pub track: Option<f64>,
    pub clearance: Option<f64>,
    pub via: Option<f64>,
    pub drill: Option<f64>,
    pub pair_width: Option<f64>,
    pub pair_gap: Option<f64>,
    pub impedance: Option<Impedance>,
    pub layer_rules: Vec<LayerRule>,
    /// The classes this one is made of: a net in several classes (KiCad 9 on) has a class made of
    /// them, and is in each of them as well. Empty for any other class.
    pub of: Vec<usize>,
}

/// (scene 2) The clearance between a net in class `a` and a net in class `b`: a net is in its class,
/// and in each class its class is made of (`NetClass::of`).
#[derive(Clone)]
pub struct ClassPair {
    pub a: usize,
    pub b: usize,
    pub clearance: f64,
    /// The layers on which the pair holds over the layer's own clearance (`Rules::layer_rules`): in the
    /// board's rules file the pair came after that rule, and of two rules that match the later holds.
    /// On a layer with a rule that is not listed here, the layer's rule holds over the pair.
    pub over: Vec<usize>,
}

#[derive(Clone)]
pub struct Impedance {
    pub ohms: f64,
    pub differential: bool,
    /// percent
    pub tolerance: Option<f64>,
    pub coplanar_gap: Option<f64>,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum StackKind {
    Copper,
    Core,
    Prepreg,
    Mask,
}

/// (scene 2) One layer of the stackup, top to bottom, copper and what lies between.
#[derive(Clone)]
pub struct StackLayer {
    pub name: String,
    pub kind: StackKind,
    pub thickness: f64,
    pub epsilon_r: Option<f64>,
    pub loss_tangent: Option<f64>,
    pub material: Option<String>,
}

#[derive(Clone)]
pub struct Pad {
    pub ref_: String,
    pub num: String,
    pub net: u16,
    pub x: f64,
    pub y: f64,
    /// the centre of the pad's footprint
    pub fx: f64,
    pub fy: f64,
    pub tht: bool,
    pub back: bool,
    pub shape: Shape,
    /// The pad's own clearance when it has one, else 0.
    pub clearance: f64,
    /// (scene 2) the pad's drill
    pub drill: Option<f64>,
    /// (scene 2) how a pour of its net joins the pad, when the pad says so itself, and its own relief gap
    pub pour: Option<ZonePads>,
    pub thermal_gap: Option<f64>,
    /// (scene 2) the angle its relief's spokes stand at in the pad's own frame, degrees
    pub spoke_angle: Option<f64>,
}

#[derive(PartialEq, Clone, Copy, Debug)]
pub enum Class {
    Signal,
    Ground,
}

#[derive(Clone)]
pub struct Net {
    pub name: String,
    /// what the net is for: signal or ground (1.1's `class`, scene 2's `role`)
    pub class: Class,
    /// Track width in mm (the Default class's unless the net has its own).
    pub width: f64,
    /// The net's own clearance when it has one, else 0.
    pub clearance: f64,
    pub pads: Vec<usize>,
    /// The copper layer this net owns a plane on.
    pub plane: Option<usize>,
    /// (scene 2) its net class, an index into `Scene::classes`
    pub netclass: usize,
    /// (scene 2) its own via size and drill
    pub via: Option<f64>,
    pub drill: Option<f64>,
    pub impedance: Option<Impedance>,
    /// (scene 2) false: the net is not to be routed
    pub in_scope: bool,
    /// the layers its tracks are kept to, as a mask over `Scene::layers`; 0: any layer. A pad of the net
    /// on another layer is left by a short stub to a via (`Cfg::stub_mm`).
    pub keep: u32,
}

impl Net {
    /// Whether the router is to join this net: it has pads to join, and it is asked for (`in_scope`).
    /// A net not asked for keeps its pads, its copper and its way out of its pins; it gets no copper.
    pub fn wanted(&self) -> bool {
        self.pads.len() >= 2 && self.in_scope
    }

    /// A net as scene 1.1 knows one.
    pub fn plain(name: String, class: Class, width: f64, clearance: f64) -> Net {
        Net { name, class, width, clearance, pads: vec![], plane: None, netclass: 0, via: None, drill: None, impedance: None, in_scope: true, keep: 0 }
    }
}

/// What a keep-out forbids. Scene 1.1's forbid tracks, vias and zones.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Forbid {
    pub tracks: bool,
    pub vias: bool,
    pub zones: bool,
    pub pads: bool,
    pub footprints: bool,
}

pub const FORBID_COPPER: Forbid = Forbid { tracks: true, vias: true, zones: true, pads: false, footprints: false };

#[derive(Clone)]
pub struct Keepout {
    pub layers: Vec<usize>,
    pub poly: Vec<(f64, f64)>,
    pub forbid: Forbid,
    pub name: String,
    /// (scene 2) the one net the area does not keep out (0: it keeps out every net)
    pub net: u16,
    /// (scene 2) the class whose nets alone the area keeps out (None: the nets of every class)
    pub class: Option<usize>,
    /// (scene 2) more nets the area does not keep out
    pub lets: Vec<u16>,
}

/// A piece of a path: a line (x0, y0, x1, y1) or an arc (start, a point on it, end).
#[derive(Clone, Copy, Debug)]
pub enum PathPiece {
    Line([f64; 4]),
    Arc([f64; 6]),
}

/// (scene 2) A track already on the board.
#[derive(Clone)]
pub struct OldTrack {
    pub net: u16,
    pub layer: usize,
    pub width: f64,
    pub path: Vec<PathPiece>,
    pub locked: bool,
    /// a footprint's drawing in copper, given the net of the pad it lies round: KiCad joins nothing
    /// through it, so it is no part of its net's tree (`route::old`), only in the other nets' way
    pub drawn: bool,
}

/// (scene 2) A via already on the board. `span`: its first and last copper layer when it is not through.
#[derive(Clone)]
pub struct OldVia {
    pub net: u16,
    pub x: f64,
    pub y: f64,
    pub size: f64,
    pub drill: f64,
    pub span: Option<(usize, usize)>,
    pub locked: bool,
}

#[derive(Clone)]
pub struct Island {
    pub outline: Vec<(f64, f64)>,
    pub holes: Vec<Vec<(f64, f64)>>,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum ZonePads {
    Solid,
    Thermal,
    ThermalTht,
    /// the zone joins no pad by itself
    None,
}

/// (scene 2) A zone already on the board, on one layer, with its fill as KiCad last made it.
#[derive(Clone)]
pub struct Zone {
    pub net: u16,
    pub layer: usize,
    pub outline: Vec<(f64, f64)>,
    pub holes: Vec<Vec<(f64, f64)>>,
    pub fill: Vec<Island>,
    pub priority: i32,
    pub clearance: Option<f64>,
    pub min_width: Option<f64>,
    pub pads: ZonePads,
    /// the gap a thermal relief leaves round a pad, and the width of its spokes
    pub thermal_gap: Option<f64>,
    pub spoke_width: Option<f64>,
    pub locked: bool,
}

#[derive(Clone, Default)]
pub struct Copper {
    pub tracks: Vec<OldTrack>,
    pub vias: Vec<OldVia>,
    pub zones: Vec<Zone>,
}

/// (scene 2) A part: its courtyard, its side, whether it may be touched.
#[derive(Clone)]
pub struct Part {
    pub ref_: String,
    pub courtyard: Vec<(f64, f64)>,
    pub back: bool,
    pub fixed: bool,
    pub in_scope: bool,
}

/// (scene 2) A differential pair.
#[derive(Clone)]
pub struct Pair {
    pub name: String,
    pub p: u16,
    pub n: u16,
    pub width: Option<f64>,
    pub gap: Option<f64>,
    pub impedance: Option<Impedance>,
    pub max_skew: Option<f64>,
    pub max_uncoupled: Option<f64>,
}

/// (scene 2) Nets to be made the same length (or the same delay) within `tolerance`.
#[derive(Clone)]
pub struct MatchGroup {
    pub name: String,
    pub nets: Vec<u16>,
    pub tolerance: f64,
    /// the length to reach, mm; None: the longest net's
    pub target: Option<f64>,
    pub by_time: bool,
}

/// (scene 2) Parts that belong together (a chip and its capacitors).
#[derive(Clone)]
pub struct Group {
    pub name: String,
    pub parts: Vec<usize>,
}

#[derive(Clone)]
pub struct Scene {
    /// the format it was read from: 1 or 2
    pub version: u32,
    pub layers: Vec<String>,
    pub rules: Rules,
    /// nets[0] is "no net"; a pad's `net` indexes this.
    pub nets: Vec<Net>,
    pub pads: Vec<Pad>,
    pub holes: Vec<(f64, f64, f64)>,
    /// Edge.Cuts as straight segments (arcs flattened).
    pub outline: Vec<(f64, f64, f64, f64)>,
    pub keepouts: Vec<Keepout>,
    /// (1.1) how many pieces of copper the scene's `copper` lists
    pub existing_copper: usize,
    /// (scene 2) from here on
    pub stackup: Vec<StackLayer>,
    pub classes: Vec<NetClass>,
    pub class_pairs: Vec<ClassPair>,
    pub copper: Copper,
    pub parts: Vec<Part>,
    pub pairs: Vec<Pair>,
    pub matches: Vec<MatchGroup>,
    pub groups: Vec<Group>,
    /// taps: (a pin, the pad its one run comes from), as indices into `pads`. The pin's only copper is
    /// that run (`route::tap`)
    pub taps: Vec<(usize, usize)>,
    /// near pairs: (a pad, the pad it is joined to), as indices into `pads`: the two are joined by a
    /// track on their own layer, with no via between (`route::net`)
    pub near: Vec<(usize, usize)>,
    /// copper the board came with that is not fixed: (net, its tracks, its vias). It is its net's job's
    /// own from the start, laid, and gives way like any routed copper (`route::warm`). Not in `copper`.
    /// Each is a net's (its net job's), or with a pad a plane net's copper from that pad down to its
    /// plane (the pad's drop's).
    pub warm: Vec<(u16, Option<usize>, Vec<OldTrack>, Vec<OldVia>)>,
    /// The nets a warm start is for: each is laid first, as on a board with nothing of the other nets
    /// routed, and what stands where it runs is lifted and routed again round it (`route::warm`).
    pub seeded: Vec<u16>,
    /// Pads whose own job's standing copper (`warm`) is lifted before the first round: laid again.
    pub again: Vec<usize>,
    /// Standing copper (`warm`) of a net that is one tree of tracks gives way only where a net is laid
    /// through it, and what is left standing is joined again by the net's own job (`route::tear`). Such
    /// a net's copper need not join its pads as it is given: what it does not join, the job does.
    pub tear: bool,
    /// Pads a move set down on the rim of copper of their own net: a via's edge, or a track's, lies on
    /// the pad and no track's middle line or via's middle comes onto it. KiCad reads the two as joined;
    /// here the overlap is no joint (`route::old`), and the pad's job lays its way from the pad's middle.
    pub rim: Vec<usize>,
    /// Nets a move has left standing that it could take up whole and lay again. Where the board
    /// leaves the two tracks of a pair no way and one of them has track or a via on the rim of what
    /// the tracks can reach (`Router::shut_by`), the routing ends there (`Router::halt`): the move
    /// routes again with the net up, and nothing laid after would be kept.
    pub lifts: Vec<u16>,
}

/// A pour drawn the house way (`Scene::draw_pour`): what it keeps from other nets, its least width,
/// and the relief round its pads, the gap and the spokes (the house's: 10 mil spokes over a 10 mil gap).
pub const POUR_CLEARANCE: f64 = 0.2;
pub const POUR_MIN_WIDTH: f64 = 0.2;
pub const POUR_GAP: f64 = 0.254;
pub const POUR_SPOKE: f64 = 0.254;

impl Scene {
    /// Is class `c` the class `k`, or made of classes of which `k` is one (`NetClass::of`). The
    /// router's reading (`route::pairs`); `astar check` has its own (`check::rules`).
    pub fn class_is(&self, c: usize, k: usize) -> bool {
        c == k || self.classes.get(c).map_or(false, |x| x.of.contains(&k))
    }

    /// A pour for a net over the whole board on one layer, as a designer would have drawn it: the box
    /// round the outline and a millimetre more (KiCad fills it up to the edge), thermal reliefs at its
    /// pads. The router leans on it like on any pour the board draws (`route::fill`).
    pub fn draw_pour(&mut self, net: usize, layer: usize) {
        let mut b = (f64::MAX, f64::MAX, f64::MIN, f64::MIN);
        for &(x0, y0, x1, y1) in &self.outline {
            b = (b.0.min(x0).min(x1), b.1.min(y0).min(y1), b.2.max(x0).max(x1), b.3.max(y0).max(y1));
        }
        if b.0 > b.2 {
            return;
        }
        let outline = vec![(b.0 - 1.0, b.1 - 1.0), (b.2 + 1.0, b.1 - 1.0), (b.2 + 1.0, b.3 + 1.0), (b.0 - 1.0, b.3 + 1.0)];
        self.copper.zones.push(Zone {
            net: net as u16,
            layer,
            outline,
            holes: Vec::new(),
            fill: Vec::new(),
            priority: 0,
            clearance: Some(POUR_CLEARANCE),
            min_width: Some(POUR_MIN_WIDTH),
            pads: ZonePads::Thermal,
            thermal_gap: Some(POUR_GAP),
            spoke_width: Some(POUR_SPOKE),
            locked: false,
        });
    }

    /// A net's via (size, drill): its own, else its class's, else the board's; never under the board's
    /// least via and hole, nor without the least ring.
    pub fn via_of(&self, net: usize) -> (f64, f64) {
        let n = &self.nets[net];
        let c = self.classes.get(n.netclass);
        let (size, drill) = (n.via.or(c.and_then(|c| c.via)), n.drill.or(c.and_then(|c| c.drill)));
        if size.is_none() && drill.is_none() {
            return (self.rules.via, self.rules.drill);
        }
        let f = &self.rules.floors;
        let drill = drill.unwrap_or(self.rules.drill).max(f.drill.unwrap_or(0.0));
        (size.unwrap_or(self.rules.via).max(f.via.unwrap_or(0.0)).max(drill + 2.0 * f.annular.unwrap_or(0.0)), drill)
    }

    /// What the scene carries that the router does not use yet, one line a thing. A track that starts
    /// using one takes its line out.
    pub fn carried_unused(&self) -> Vec<String> {
        let mut out = Vec::new();
        let mut say = |n: usize, what: &str| {
            if n > 0 {
                out.push(format!("{} {}", n, what));
            }
        };
        if self.version < 2 {
            say(self.existing_copper, "pieces of copper already on the board");
            return out;
        }
        say(self.rules.layer_rules.iter().chain(self.classes.iter().flat_map(|c| c.layer_rules.iter())).filter(|r| r.track.is_some()).count(), "track widths for one layer");
        let f = &self.rules.floors;
        // (the floors of track, via, drill and annular ring are used: a stub, the small via)
        say([f.clearance, f.hole_to_hole, f.edge].iter().filter(|v| v.is_some()).count(), "fab floors (of clearance, hole to hole and edge)");
        // (the stackup's thicknesses are used: what a bypass pair's track and the vias through the board
        // come to in nH, `route::stack_of`, `route::bypass`)
        say(self.nets.iter().filter(|n| n.impedance.is_some()).count() + self.classes.iter().filter(|c| c.impedance.is_some()).count() + self.pairs.iter().filter(|p| p.impedance.is_some()).count(), "impedance targets");
        say(self.pairs.iter().filter(|p| p.max_skew.is_some() || p.max_uncoupled.is_some()).count(), "limits of a pair (its skew, its length apart)");
        say(self.matches.len(), "match groups");
        say(self.groups.len(), "groups of parts");
        say(self.parts.iter().filter(|p| !p.in_scope).count(), "parts out of scope");
        out
    }
}
