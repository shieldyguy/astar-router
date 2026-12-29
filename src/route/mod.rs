//! The router: builds the field from the scene, routes every net, lifts and re-routes what is in the way.

pub(crate) mod access;
mod bypass;
mod cfg;
mod copper;
mod drive;
mod duo;
mod ends;
pub(crate) mod exact;
pub(crate) mod fill;
pub mod guide;
pub(crate) mod job;
mod warm;
pub(crate) mod last;
mod lay;
mod mend;
mod negotiate;
pub(crate) mod net;
mod old;
pub(crate) mod pairs;
mod probe;
mod redraw;
pub(crate) mod solve;
pub mod stub;
pub(crate) mod tear;
mod wall;

pub use access::Access;
pub use cfg::Cfg;
pub use guide::{End, Guide, Guided};
pub use drive::{route, unpoured, Routed};
pub use job::{Job, JobKind, Piece, Track};
pub use negotiate::PASS;
pub use net::NET;
pub use exact::{StaticIndex, StaticObj};
pub(crate) use solve::Ask;
pub(crate) use duo::carried;
pub(crate) use old::{joints, pieces_of, Src};

use crate::estimate::Stackup;
use crate::field::{Dist, Field, Kind, TICK};
use crate::geom::Shape;
use crate::passes::Clock;
use crate::report::Stats;
use crate::scene::Scene;
use crate::search::{Costs, Search};
use std::collections::HashMap;
use std::time::Instant;

/// A node of the grid: (layer, y, x).
pub type Node = (u8, u16, u16);

/// One via the nets here lay: the board's, or a net class's.
pub(crate) struct ViaKind {
    pub size: f64,
    pub drill: f64,
    /// the radius round its middle that other nets keep their clearance from
    pub r: f64,
    /// its threshold at the board's clearance
    pub t: Dist,
    /// where it may stand as far as what stays goes
    pub ok: Vec<u64>,
    /// per node, a bit: its hole here would stand too near another hole (the hole-to-hole rule)
    pub hole_near: Vec<u64>,
    /// how near two of one net may stand, in nodes, squared
    pub gap2: i64,
    /// is the board's least via smaller than this one
    pub small: bool,
}

/// A stated bypass pair as its track was measured (`bypass`): the gap between the two pads on their
/// layer, how long a track may be before the other way is the shorter (`reach`, and `other` says that
/// way), and the track as its job laid it (`bypass::lay_pair`, before its corners are rounded and its
/// ends drawn again): its length between the two pads' copper in mm, as the reach is measured
/// (`bypass::off_pads`), and that length's inductance in nH.
#[derive(Clone)]
pub struct PairFig {
    pub gap: f64,
    pub reach: f64,
    pub other: String,
    pub mm: Option<f64>,
    pub nh: Option<f64>,
    /// the nearer capacitor's pad it is joined to, where it is not joined to the pin itself (`bypass::chain`)
    pub to: Option<usize>,
    /// the other way goes into a pour of the net under both pads; without one it is two vias and a track
    pub pour: bool,
}

pub struct Router {
    pub sc: Scene,
    pub f: Field,
    pub cfg: Cfg,
    pub(crate) search: Search,
    pub(crate) costs: Costs,
    pub jobs: Vec<Job>,
    /// per node: how often nets have clashed there (it makes the place dearer for every net)
    pub(crate) wear: Vec<u8>,
    /// how dear a clash is now, as a multiple of its first price
    pub(crate) pressure: f64,
    /// the first round of a route begun from standing copper (`warm`): a pair laid now takes its line
    /// as the first thing on the board, as it is in a route from nothing, and what stands in it gives way
    pub(crate) pair_first: bool,
    /// The jobs whose copper the path last noted ran through (`note_clashes_as`).
    pub(crate) hit_jobs: Vec<usize>,
    /// While a job of a net with legs is routed or drawn: where the copper of the net's other jobs lies,
    /// at the nodes it lies off (`Router::kin`, `Router::copper_at`).
    pub(crate) kin_at: HashMap<Node, (f64, f64)>,
    /// the rounds are running (`negotiate::run`): not the first laying, the strict pass or the mending
    pub(crate) in_rounds: bool,
    /// the route lays the whole board: no copper of a net stood when it began (`negotiate::run`). In
    /// such a route a link weighs the way clear of other nets against the way through them
    /// (`solve::Ask::priced`); in one begun from standing copper, a move or a net laid again, copper that
    /// stands is gone through only where there is no way clear of it, and the change stays where it is
    pub(crate) whole: bool,
    /// the routing is ended where it stands, as one out of its time is: the board leaves a pair no
    /// way, with track or a via on the rim of what it can reach of a net the move that asked for the
    /// routing can take up (`Scene::lifts`, `route_duo`)
    pub(crate) halt: bool,
    /// the last pass: no clash may be made
    pub(crate) strict: bool,
    /// per net: every via it has, as nodes (x, y)
    pub(crate) net_vias: Vec<Vec<(u16, u16)>>,
    /// per net with a plane: the centre nodes of its through-hole pads (already in the plane)
    pub(crate) net_tht: Vec<Vec<(u16, u16)>>,
    /// the vias the nets here ask for, the board's own first, and per net which of them is its
    pub(crate) kinds: Vec<ViaKind>,
    pub(crate) kind_of: Vec<u8>,
    /// the smaller via the board allows (size, drill), laid where a net's own does not fit; and the
    /// same radius, threshold and sites for it (None, 0 and empty when the board allows none smaller)
    pub via_small: Option<(f64, f64)>,
    pub(crate) via_r_s: f64,
    pub(crate) t_via_s: Dist,
    pub(crate) via_ok_s: Vec<u64>,
    /// the nodes where a net lays only its own via (`Ask::full`): (net, x, y)
    pub(crate) full_at: std::collections::HashSet<(u16, usize, usize)>,
    pub(crate) plane_sites_s: HashMap<u16, Vec<u64>>,
    /// per net with a plane that a zone of the board draws: the sites of its via that stand inside that
    /// zone. A drop outside it would reach the plane's layer and no copper.
    pub(crate) plane_sites: HashMap<u16, Vec<u64>>,
    /// where each plane net's plane is, for a via that stands in a pad of its own (`access::PlaneArea`)
    pub(crate) plane_areas: HashMap<u16, access::PlaneArea>,
    /// what never changes about each net's pours (`fill`), for the nets that have one
    pub(crate) pours: HashMap<u16, fill::PourBase>,
    /// what never changes about the fill of each plane a zone draws (`fill`, `Router::relieve`)
    pub(crate) plane_bases: HashMap<u16, fill::PourBase>,
    /// per pad: the nodes a track may start from: round its centre, or the ends of its fences
    pub(crate) acc: Vec<Vec<Access>>,
    /// the node each pad with fences has on a free side (`passes::fences`, the sides): the pad, the
    /// node as an access node of it, the node's index in the field and the heading out across the
    /// side. They are not among `acc` and the search is told of none: the last lay alone gives them to
    /// the pads and to the search, while it searches (`last::open_sides`)
    pub(crate) side_acc: Vec<(usize, Access, u32, u8)>,
    /// the fixed copper as shapes (the exact index)
    pub statics: StaticIndex,
    /// (net, x, y) of a via -> the job that laid it
    pub(crate) via_owner: HashMap<(u16, u16, u16), usize>,
    /// per plane net, once asked for: the nodes on its copper that is down already by what the board
    /// came with, and the pad each is on (`passes::drops`, `Router::down_nodes`)
    pub(crate) down: HashMap<u16, std::rc::Rc<HashMap<Node, usize>>>,
    /// pad -> its plane drop job
    /// the board is routed with the style rules left out, because with them this many nets stayed open (`drive`)
    pub(crate) sides: Option<usize>,
    /// Some(n): this board was routed with a pad's side dear to cross (`Cfg::exit_firm_mm`), after n
    /// nets stayed open with it cheap (`drive::board`)
    pub(crate) by_ends: Option<usize>,
    /// Some(n): this board was routed with the nets of `Cfg::stand` giving way no longer, after n nets
    /// stayed open while they gave way (`drive::board`)
    pub(crate) stood: Option<usize>,
    /// the tracks and vias the board came with, in islands (`old`)
    pub(crate) old: old::Old,
    /// the pieces laid between neighbouring pins of one part on one net (`passes::ties`): the net, the piece
    pub ties: Vec<(u16, Track)>,
    /// the capacitors' pads of the stated bypass pairs (`Cfg::bypass`) whose track to their pin is laid
    pub bypass_ok: Vec<usize>,
    /// and of those that are not, why
    pub bypass_why: HashMap<usize, String>,
    /// what each of those pairs' capacitors was last joined to: its pin, or the nearer capacitor of the
    /// same pin (`bypass::chain`)
    pub(crate) bypass_to: HashMap<usize, Vec<usize>>,
    /// what each of those pairs' tracks was measured against, by the capacitor's pad (`PairFig`)
    pub bypass_fig: HashMap<usize, PairFig>,
    /// the stated pairs that have a job of their own (`bypass::PAIR`), by their place in `Old::near`: the
    /// job, and once its track is laid the pad it came to and the path
    pub(crate) bypass_job: std::collections::BTreeMap<usize, (usize, Option<(usize, Vec<Node>)>)>,
    /// The near pairs' tracks laid before any net was joined (`net::near_first`), by pair (`Old::near`):
    /// the job, the mate its way aimed at, the layer, the tracks it was laid as (each the pad it leaves,
    /// the pad it comes to and its nodes: `bypass::near_pieces`, cut short where the way came to a pad
    /// joined to a mate already, `lay_near`), and whether the last of them ends on that mate's pad. The
    /// job's own turn takes them as they are and lays nothing again; gone when the job is lifted.
    pub(crate) near_early: HashMap<usize, (usize, usize, usize, Vec<(usize, usize, Vec<Node>)>, bool)>,
    /// the stated pairs (the pad, the mate it is stated to stand by) that are laid no track because
    /// copper that stands joins them to their mates already (`bypass::joined`), and that have a way
    /// for one now that a route would keep (a bypass pair's no longer, laid, than its reach): looked
    /// for only where the caller says copper changed (`Cfg::pairs_at`). By the pair: a pad may stand
    /// in two
    pub room: Vec<(usize, usize)>,
    /// the near pairs a way was looked for for and none laid (`net::lay_near`): the pad, the mate it
    /// would go to, and why (`near_fault`). By the pair, as `room` is. (A bypass pair's reason is in
    /// `bypass_why`.)
    pub near_not: Vec<(usize, usize, String)>,
    /// how many of them take a pin into the pad it points at
    pub faced: usize,
    /// the guides: a net taken from one pad to another through checkpoints (`guide`)
    pub guided: Vec<Guided>,
    /// the pads each tie joins, and whether it is a pin into the pad it points at
    pub tie_pads: Vec<(usize, usize, bool)>,
    /// the ties are found as on a board with no copper yet: two pads the board's copper joins are tied
    /// all the same (`astar ties`)
    pub ties_bare: bool,
    /// the nets joined off this board (`Cfg::drops`): their pads go down by vias, and no plane of theirs here
    pub(crate) hosted: Vec<u16>,
    pub(crate) drop_of: HashMap<usize, usize>,
    /// per job: the jobs whose track ends on its copper
    pub(crate) deps: Vec<Vec<usize>>,
    /// clashes standing now: (the job laid through, the job whose copper was there)
    pub(crate) pairs: Vec<(usize, usize)>,
    /// the differential pairs routed side by side (`duo`), and what the plan says of those that are not
    pub(crate) duos: Vec<duo::Duo>,
    pub(crate) duo_notes: Vec<(u16, String)>,
    /// copper layers that carry tracks
    pub(crate) routable: Vec<usize>,
    pub(crate) via_steps: u8,
    /// the path passes that are on: (clock entry, the pass's function)
    pub(crate) shapers: Vec<(usize, fn(&Router, u16, &[Node]) -> Vec<Node>)>,
    /// the late passes that are on: (clock entry, the pass's function)
    pub(crate) late: Vec<(usize, fn(&mut Router))>,
    /// seconds per pass
    pub clock: Clock,
    /// the report's entries (`Router::note`)
    pub notes: Vec<crate::report::Note>,
    /// per net: the clearance it keeps and how much more than the board's that is (`Tight`)
    pub(crate) clr_tab: Vec<f64>,
    pub(crate) more_tab: Vec<f64>,
    /// what the rules between net classes ask between two nets, and which nets read which layer of
    /// the field for it (`pairs`); None on a board with no such rule
    pub(crate) pair_tab: Option<std::sync::Arc<pairs::PairTab>>,
    /// the nets whose copper the net being mended went through, this try, and those the next try keeps
    /// off (`mend`)
    /// the nets kept to layers, and where each may run (`search::Keep`)
    pub(crate) keeps: HashMap<u16, crate::search::Keep>,
    pub(crate) tried: Vec<u16>,
    pub(crate) shun: Vec<u16>,
    /// per net: it gives way (`Cfg::slow`): a line that is set and stays, which may be any length. It
    /// pays `Cfg::yield_mul` times more to stand in the copper of a net that does not give way, such a
    /// net pays as many times less to stand in its copper, and its own job stands after the other
    /// nets' (`make_net_jobs`). A pair's centre line (`duo`) gives way where its two nets do. Empty
    /// where no net is named
    pub(crate) slow: Vec<bool>,
    /// while a try of `mend` is on: every job routed in it (`route_job`; both nets of a pair,
    /// `route_duo`) and every job lifted in it (`lift`), whoever routes or lifts it (`touch`): what
    /// the try touched, to put back
    pub(crate) routed: Option<Vec<usize>>,
    /// the nets a try of the mending joined, in the order they were joined (`mend`)
    pub(crate) mended: Vec<u16>,
    /// while a way is looked for again round a locked track (`solve`): how far that track is at every
    /// cell, and the cells written; empty otherwise
    pub(crate) shut: Vec<crate::field::Dist>,
    pub(crate) shut_cells: Vec<u32>,
    pub(crate) shut_on: bool,
    /// while one connection is looked for (`solve`): one bit per via site, set where a via of its net
    /// would leave another net's pour in two (`mark_cuts`), and the sites set; empty otherwise
    pub(crate) cut: Vec<u64>,
    pub(crate) cut_sites: Vec<u32>,
    /// the rounds and the mending are over: the nets have their ways, and what is drawn now is drawn for good
    pub(crate) settled: bool,
    /// the stackup as the estimate reads it (`stack_of`)
    pub(crate) stack: Stackup,
    /// the last connection asked and not found (`solve`): the board itself leaves it no way
    pub(crate) no_way: bool,
    /// the last connection asked and not found: its search, free to go through other nets' copper,
    /// tried every node it could stand on (it did not stop at its limit). That is said of the search
    /// and not of the board (`no_way`): what it kept off may be what shut it in (`shun`)
    pub(crate) ran_dry: bool,
    /// the search under way may lay a stub in a pin's front (`solve`)
    pub(crate) front_neck: bool,
    /// while a bypass pair's track is looked for: how long it may be and from where (`search::Query::reach`)
    pub(crate) reach: Option<((i32, i32, i32, i32), u64)>,
    /// while a found path is pulled tight (`finish::tight`): the fronts that path stands in. The redrawn
    /// path stands in no other
    pub(crate) front_path: std::cell::RefCell<Option<Vec<u32>>>,
    /// per net: the nodes of its stub pockets, sorted (`stub`); empty for a net that is never narrowed
    pub(crate) stubs: Vec<Vec<u32>>,
    /// per net: the pockets kept back at pads the full width leaves, each pad's sorted, until a search
    /// asks for them (`stub::give_back`); and every node that was in one, sorted, for the floods
    pub(crate) stubs_back: Vec<Vec<Vec<u32>>>,
    pub(crate) stubs_back_any: Vec<Vec<u32>>,
    /// where nets left open cannot pass at their width (`stub::Pinch`), for the report
    pub pinches: Vec<stub::Pinch>,
    pub stats: Stats,
    pub(crate) t0: Instant,
}

/// The outline's box.
fn extent(sc: &Scene) -> (f64, f64, f64, f64) {
    let (mut minx, mut miny, mut maxx, mut maxy) = (f64::MAX, f64::MAX, f64::MIN, f64::MIN);
    for &(ax, ay, bx, by) in &sc.outline {
        minx = minx.min(ax).min(bx);
        miny = miny.min(ay).min(by);
        maxx = maxx.max(ax).max(bx);
        maxy = maxy.max(ay).max(by);
    }
    (minx, miny, maxx, maxy)
}

/// Where the grid stands: it is laid so that the pads are on it. Pads do not sit on multiples of the
/// pitch (a chip's pin rows are where its body puts them), and a track that leaves a pad from the node
/// beside the pad's middle has to step over to it. So each way the grid is shifted, by less than a
/// pitch, to where the pads' middle lines lie nearest its lines: a long pad counts by the coordinate
/// across its length (the line its track runs out on), any other pad a little by both, and a narrow pad
/// for much more than a broad one. What is still off the grid after that is drawn on its true line by
/// `ends`. (0, 0): the grid on multiples of the pitch.
pub(crate) fn grid_offset(sc: &Scene, pitch: f64) -> (f64, f64) {
    use crate::geom::hypot;
    // per axis: (the coordinate within a pitch, in hundredths of a micron; its weight)
    let mut want: [Vec<(i64, f64)>; 2] = [Vec::new(), Vec::new()];
    let q = (pitch * 1e5).round() as i64;
    for pad in sc.pads.iter().filter(|p| p.net != 0 && sc.nets[p.net as usize].pads.len() >= 2) {
        // the pad's long axis, when it has one, and how wide the pad is across it
        let (long, across) = match &pad.shape {
            Shape::Poly { pts, r } if pts.len() == 4 => {
                let (e0, e1) = ((pts[1].0 - pts[0].0, pts[1].1 - pts[0].1), (pts[2].0 - pts[1].0, pts[2].1 - pts[1].1));
                let (l0, l1) = (hypot(e0.0, e0.1) + 2.0 * r, hypot(e1.0, e1.1) + 2.0 * r);
                if l0 >= 1.3 * l1 {
                    (Some(e0), l1)
                } else if l1 >= 1.3 * l0 {
                    (Some(e1), l0)
                } else {
                    (None, l0.min(l1))
                }
            }
            Shape::Capsule { ax, ay, bx, by, r } if hypot(bx - ax, by - ay) >= 0.6 * r => (Some((bx - ax, by - ay)), 2.0 * r),
            Shape::Capsule { r, .. } | Shape::Circle { r, .. } => (None, 2.0 * r),
            _ => continue,
        };
        // the narrower the pad, the more its line matters: a track half a pitch off the middle of a
        // 0.2 mm pin is in the next pin's clearance, off the middle of a 2 mm pad it is nothing
        let need = (0.5 / across.max(0.1)).powi(2);
        let w = match long {
            Some(d) if d.1.abs() < 1e-6 * d.0.abs() => [0.0, need],
            Some(d) if d.0.abs() < 1e-6 * d.1.abs() => [need, 0.0],
            Some(_) => [0.0, 0.0],
            None => [0.25 * need, 0.25 * need],
        };
        for (a, v) in [pad.x, pad.y].into_iter().enumerate() {
            if w[a] > 0.0 {
                want[a].push((((v * 1e5).round() as i64).rem_euclid(q), w[a]));
            }
        }
    }
    let best = |want: &Vec<(i64, f64)>| -> f64 {
        // the same coordinates together, the heaviest first; the best shift is one of them
        let mut at: std::collections::BTreeMap<i64, f64> = std::collections::BTreeMap::new();
        for &(v, w) in want {
            *at.entry(v).or_insert(0.0) += w;
        }
        let cost = |o: i64| at.iter().map(|(&v, &w)| w * ((v - o + q / 2).rem_euclid(q) - q / 2).abs() as f64).sum::<f64>();
        let mut tries: Vec<(i64, f64)> = at.iter().map(|(&v, &w)| (v, w)).collect();
        tries.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap().then(a.0.cmp(&b.0)));
        let (mut o, mut least) = (0, cost(0));
        for &(v, _) in tries.iter().take(200) {
            let c = cost(v);
            if c < least - 1e-6 {
                (o, least) = (v, c);
            }
        }
        o as f64 / 1e5
    };
    (best(&want[0]), best(&want[1]))
}

/// Whether `name` is what `pattern` asks for: the same letters, with `*` standing for any run of them.
pub fn like(pattern: &str, name: &str) -> bool {
    let (p, n): (Vec<char>, Vec<char>) = (pattern.chars().collect(), name.chars().collect());
    // (star: where the last `*` stood and how much of the name it has taken so far)
    let (mut i, mut k, mut star): (usize, usize, Option<(usize, usize)>) = (0, 0, None);
    while k < n.len() {
        if i < p.len() && p[i] == '*' {
            star = Some((i, k));
            i += 1;
        } else if i < p.len() && p[i] == n[k] {
            i += 1;
            k += 1;
        } else if let Some((si, sk)) = star {
            star = Some((si, sk + 1));
            i = si + 1;
            k = sk + 1;
        } else {
            return false;
        }
    }
    p[i..].iter().all(|&c| c == '*')
}

/// The neck: where a track at its net's width `width` would lie on a pad of its net narrower than it,
/// it is no wider than that pad. A point nearer such a pad's copper than this is in the neck: half the
/// width, where the full-width track's copper is clear of the pad. What `Router::commit` draws by and
/// `check` holds a narrow track to.
pub fn neck(width: f64) -> f64 {
    width / 2.0
}

/// How far from such a pad's copper the narrow track may reach: it ends on the first node of the grid
/// past the neck, a diagonal step further at most.
pub fn neck_end(width: f64, pitch: f64) -> f64 {
    neck(width) + pitch * std::f64::consts::SQRT_2
}

/// The scene's stackup as the estimate reads it (`estimate`): each copper layer's thickness and what
/// lies between each two. A scene that carries no stackup of its own layers is taken as the plain
/// board of that many layers (`Stackup::plain`).
pub(crate) fn stack_of(sc: &Scene) -> Stackup {
    use crate::scene::StackKind;
    let mut copper = Vec::new();
    let mut dielectric: Vec<f64> = Vec::new();
    for l in &sc.stackup {
        match l.kind {
            StackKind::Copper => {
                copper.push(l.thickness);
                dielectric.push(0.0);
            }
            StackKind::Core | StackKind::Prepreg => {
                if let Some(d) = dielectric.last_mut() {
                    *d += l.thickness;
                }
            }
            StackKind::Mask => {}
        }
    }
    dielectric.pop();
    let plain = Stackup::plain(sc.layers.len());
    if copper.len() < 2 || copper.len() != sc.layers.len() || copper.iter().chain(dielectric.iter()).any(|&t| !(t > 0.0)) {
        return plain;
    }
    Stackup { copper, dielectric, ..plain }
}

/// What the settings ask of the nets: which are routed (`--nets`, `--except`, within what the scene asks
/// for itself), and which are kept to layers (`--route-on`, over the scene's own).
pub fn ask(sc: &mut Scene, cfg: &Cfg) {
    let layers = sc.layers.clone();
    for n in sc.nets.iter_mut().skip(1) {
        if (!cfg.nets.is_empty() && !cfg.nets.iter().any(|p| like(p, &n.name))) || cfg.except.iter().any(|p| like(p, &n.name)) {
            n.in_scope = false;
        }
        for (_, names) in cfg.route_on.iter().filter(|(p, _)| like(p, &n.name)) {
            n.keep = names.iter().filter_map(|l| layers.iter().position(|x| x == l)).fold(0, |m, l| m | (1 << l));
        }
    }
    for (pad, to) in &cfg.near {
        let find = |name: &str| sc.pads.iter().position(|p| format!("{}.{}", p.ref_, p.num) == *name);
        if let (Some(a), Some(b)) = (find(pad), find(to)) {
            if !sc.near.contains(&(a, b)) {
                sc.near.push((a, b));
            }
        }
    }
    for (pin, pad) in &cfg.taps {
        let find = |name: &str| sc.pads.iter().position(|p| p.ref_.len() + 1 + p.num.len() == name.len() && name.starts_with(p.ref_.as_str()) && name.ends_with(p.num.as_str()) && name.as_bytes()[p.ref_.len()] == b'.');
        if let (Some(a), Some(b)) = (find(pin), find(pad)) {
            if !sc.taps.contains(&(a, b)) {
                sc.taps.push((a, b));
            }
        }
    }
}

/// A node's place on the grid is kept in 16 bits.
pub const MAX_NODES_ACROSS: usize = 65_000;

/// Can this scene be routed with these settings? The scene's own check, the settings', and what the two
/// make together: the grid. The first thing wrong is the error.
pub fn check(sc: &Scene, cfg: &Cfg) -> Result<(), String> {
    sc.check()?;
    cfg.check()?;
    for (flag, names) in [("--drops", &cfg.drops), ("--tracks", &cfg.tracks)] {
        for name in names {
            if !sc.nets.iter().skip(1).any(|n| n.name == *name) {
                return Err(format!("{} {}: the board has no net of that name", flag, name));
            }
        }
    }
    for (flag, names) in [("--nets", &cfg.nets), ("--except", &cfg.except), ("--slow", &cfg.slow)] {
        for name in names {
            if !sc.nets.iter().skip(1).any(|n| like(name, &n.name)) {
                return Err(format!("{} {}: the board has no net of that name", flag, name));
            }
        }
    }
    // (a pair is one thing: its two nets give way together or not at all, on every board and in every
    // run, whether or not this run lays them as a pair)
    let gives = |i: u16| cfg.gives_way(&sc.nets[i as usize].name);
    for pair in &sc.pairs {
        if gives(pair.p) != gives(pair.n) {
            let (one, other) = if gives(pair.p) { (pair.p, pair.n) } else { (pair.n, pair.p) };
            let (one, other) = (&sc.nets[one as usize].name, &sc.nets[other as usize].name);
            // (the two are named, and one of them alone gives way no longer: `Cfg::stand`)
            if cfg.slow.iter().any(|p| like(p, other)) {
                return Err(format!("{} gives way no longer and {}, the other net of the pair {}, still gives way: the two together, or neither", other, one, pair.name));
            }
            return Err(format!("--slow names {}, one net of the pair {}, and not {}: name the two, or neither", one, pair.name, other));
        }
    }
    for (pad, to) in &cfg.near {
        let find = |name: &str| sc.pads.iter().find(|p| format!("{}.{}", p.ref_, p.num) == *name);
        match (find(pad), find(to)) {
            (Some(a), Some(b)) if a.net != 0 && a.net == b.net && pad != to => {}
            (Some(_), Some(_)) => return Err(format!("--near {}={}: a near pair is two pads of one net", pad, to)),
            (None, _) => return Err(format!("--near {}={}: the board has no pad {} (REF.NUM)", pad, to, pad)),
            _ => return Err(format!("--near {}={}: the board has no pad {} (REF.NUM)", pad, to, to)),
        }
    }
    for (pin, pad) in &cfg.taps {
        let find = |name: &str| sc.pads.iter().find(|p| format!("{}.{}", p.ref_, p.num) == *name);
        match (find(pin), find(pad)) {
            (Some(a), Some(b)) if a.net != 0 && a.net == b.net && pin != pad => {}
            (Some(_), Some(_)) => return Err(format!("--taps {}={}: a tap's pin and its pad are two pads of one net", pin, pad)),
            (None, _) => return Err(format!("--taps {}={}: the board has no pad {} (REF.NUM)", pin, pad, pin)),
            _ => return Err(format!("--taps {}={}: the board has no pad {} (REF.NUM)", pin, pad, pad)),
        }
    }
    let (minx, miny, maxx, maxy) = extent(sc);
    for g in &cfg.guides {
        let said = format!("guide {} {} to {}", g.net, g.from, g.to);
        let find = |name: &str| sc.pads.iter().find(|p| format!("{}.{}", p.ref_, p.num) == *name);
        let Some(net) = sc.nets.iter().skip(1).position(|n| n.name == g.net) else { return Err(format!("{}: the board has no net of that name", said)) };
        for pad in [&g.from, &g.to] {
            // (a place on the net's own copper, X,Y[@LAYER], in place of a pad)
            if let Some((x, y, layer)) = guide::place_of(pad) {
                if !(x >= minx && x <= maxx && y >= miny && y <= maxy) {
                    return Err(format!("{}: ({}, {}) is not on the board", said, x, y));
                }
                if let Some(l) = layer.as_ref().filter(|l| !sc.layers.contains(l)) {
                    return Err(format!("{}: the board has no copper layer {} (it has {})", said, l, sc.layers.join(", ")));
                }
                continue;
            }
            match find(pad) {
                Some(p) if p.net as usize == net + 1 => {}
                Some(_) => return Err(format!("{}: {} is not a pad of {}", said, pad, g.net)),
                None => return Err(format!("{}: the board has no pad {} (REF.NUM)", said, pad)),
            }
        }
        if g.from == g.to {
            return Err(format!("{}: a guide runs between two ends", said));
        }
        if sc.nets[net + 1].plane.is_some() {
            return Err(format!("{}: {} has a plane, and its pads go down to it: no track of it is guided", said, g.net));
        }
        for (x, y, layer) in &g.through {
            if !(*x >= minx && *x <= maxx && *y >= miny && *y <= maxy) {
                return Err(format!("{}: the checkpoint ({}, {}) is not on the board, which is {} to {} across and {} to {} down", said, x, y, minx, maxx, miny, maxy));
            }
            if let Some(l) = layer.as_ref().filter(|l| !sc.layers.contains(l)) {
                return Err(format!("{}: the board has no copper layer {} (it has {})", said, l, sc.layers.join(", ")));
            }
        }
    }
    for (name, layers) in &cfg.route_on {
        if !sc.nets.iter().skip(1).any(|n| like(name, &n.name)) {
            return Err(format!("--route-on {}: the board has no net of that name", name));
        }
        for l in layers {
            if !sc.layers.contains(l) {
                return Err(format!("--route-on {}={}: the board has no copper layer {} (it has {})", name, layers.join("+"), l, sc.layers.join(", ")));
            }
        }
    }
    // a net kept to layers needs one of them to run on
    let mut asked = sc.clone();
    ask(&mut asked, cfg);
    let planes: u32 = asked.nets.iter().filter_map(|n| n.plane).fold(0, |m, l| m | (1 << l));
    for n in asked.nets.iter().skip(1).filter(|n| n.keep != 0 && n.plane.is_none() && n.keep & !planes == 0) {
        return Err(format!("{} is kept to layers that are all another net's plane: it has nowhere to run", n.name));
    }
    let (_, _, w, h) = Field::grid(minx, miny, maxx, maxy, cfg.pitch, (0.0, 0.0));
    let cells = w.saturating_mul(h).saturating_mul(sc.layers.len());
    if w > MAX_NODES_ACROSS || h > MAX_NODES_ACROSS || cells > cfg.max_cells {
        return Err(format!(
            "the board is {:.1} by {:.1} mm: at a pitch of {} mm that is a grid of {} by {} nodes on {} layers; the router takes {} nodes across and {} million in all (a coarser --pitch makes it smaller)",
            maxx - minx,
            maxy - miny,
            cfg.pitch,
            w,
            h,
            sc.layers.len(),
            MAX_NODES_ACROSS,
            cfg.max_cells / 1_000_000
        ));
    }
    for l in &cfg.closed {
        if !sc.layers.contains(l) {
            return Err(format!("--closed {}: the board has no copper layer {} (it has {})", l, l, sc.layers.join(", ")));
        }
    }
    if (0..sc.layers.len()).all(|l| cfg.closed.contains(&sc.layers[l]) || sc.nets.iter().any(|n| n.plane == Some(l))) {
        return Err("every copper layer is a net's plane or closed: there is no layer left for tracks".into());
    }
    Ok(())
}

impl Router {
    /// The threshold, in ticks, a node must read for a track of this half-width to be legal between it
    /// and a neighbour node: the clearance plus the sag of the straight piece between two nodes.
    pub(crate) fn thr(pitch: f64, half: f64, clr: f64, sag: bool) -> Dist {
        let t = half + clr;
        let tt = if sag { (t * t + pitch * pitch / 2.0).sqrt() } else { t };
        // (short by `SLACK` at most, as everywhere: what lets a track on the grid pass a fine-pitch pin's
        // neighbour at all)
        (((tt - crate::geom::SLACK) / TICK) - 1e-9).ceil().min(65534.0) as Dist
    }

    pub(crate) fn net_clr(&self, net: u16) -> f64 {
        self.sc.rules.clearance.max(self.sc.nets[net as usize].clearance)
    }
    /// The narrowest a net's track is drawn, which is what a stub at its pad may be (`stub`; every stub is
    /// reported): its own width or the board's, whichever is less, and down to the fab's floor where the
    /// scene names one. Everywhere else a net is drawn at its own width.
    pub(crate) fn w_min(&self, net: u16) -> f64 {
        let w = self.sc.nets[net as usize].width.min(self.sc.rules.track);
        match self.sc.rules.floors.track {
            Some(f) if f > 0.0 && f < w => f,
            _ => w,
        }
    }
    /// The via a net lays: its class's, the board's where the class says none.
    pub(crate) fn kind(&self, net: u16) -> &ViaKind {
        &self.kinds[self.kind_of[net as usize] as usize]
    }
    /// The via threshold of a net: its via's, or wider when the net asks more clearance than the board.
    pub(crate) fn t_via_of(&self, net: u16) -> Dist {
        let k = self.kind(net);
        if self.net_clr(net) > self.sc.rules.clearance {
            Self::thr(self.cfg.pitch, k.r, self.net_clr(net), false)
        } else {
            k.t
        }
    }
    /// May the net lay the board's small via where its own does not fit. Not a net that keeps more than
    /// the board's clearance, nor one a rule between classes asks more of than its clearances keep
    /// (`foes(net)` is not empty): the small via's sites are the board's, found with its clearance
    /// alone. (The search: `Query::t_via_fixed`.)
    pub(crate) fn small_via(&self, net: u16) -> bool {
        self.t_via_s != 0 && self.kind(net).small && self.t_via_of(net) == self.kind(net).t && self.foes(net).is_empty()
    }
    /// Is the via net lays at node (x, y) the small one: the full one where it stands clear of routed
    /// copper, else the small one where that does; when neither does, the largest the fixed copper allows
    /// (the search prices a via the same way).
    pub(crate) fn via_is_small(&self, net: u16, x: usize, y: usize) -> bool {
        let i = y * self.f.w + x;
        let bit = |m: &[u64]| m.get(i >> 6).map_or(false, |w| w & (1 << (i & 63)) != 0);
        let k = self.kind(net);
        let sm = self.small_via(net) && bit(&self.via_ok_s) && !self.full_at.contains(&(net, x, y));
        if !sm {
            return false;
        }
        let big = bit(&k.ok);
        let free = |t: Dist| (0..self.f.nl).all(|l| crate::field::ddist(&self.f.cells[self.f.idx(l, y, x)], net) >= t);
        if big && free(k.t) {
            false
        } else if free(self.t_via_s) {
            true
        } else {
            !big
        }
    }

    /// How much further than the board's clearance other nets keep from this net's copper.
    pub(crate) fn more_clr(&self, net: u16) -> f64 {
        (self.net_clr(net) - self.sc.rules.clearance).max(0.0)
    }
    /// Below this a node is surely too near other copper for the net's narrowest track. From here up to
    /// `t_min` the grid cannot tell: `t_min` keeps an allowance for a step between two nodes that sags
    /// toward a corner, and a tick of rounding; beside a straight edge (a pad's side, a track that runs
    /// alongside) there is no sag, and a track that fits exactly is in that band. There the step is
    /// measured, piece against shape (`Tight`).
    pub(crate) fn t_low(&self, net: u16) -> Dist {
        (((self.w_min(net) / 2.0 + self.net_clr(net) - crate::geom::SLACK) / TICK).floor().max(0.0) as Dist).min(self.t_min(net))
    }
    pub(crate) fn tight(&self) -> exact::Tight<'_> {
        exact::Tight { statics: &self.statics, clr: &self.clr_tab, more: &self.more_tab, pairs: self.pair_tab.as_deref() }
    }
    /// The layers a net reads beside the field, each with what it is asked more of the copper there, in
    /// ticks (`pairs`): none on a board with no rule between net classes, and for most nets of one.
    pub(crate) fn foes(&self, net: u16) -> &[(u16, Dist, u16)] {
        self.pair_tab.as_ref().map_or(&[], |t| t.foes(net))
    }
    /// What the rule that holds between two nets' classes asks between them, mm; 0 where none does
    /// (`pairs`).
    pub(crate) fn asked(&self, a: u16, b: u16) -> f64 {
        self.pair_tab.as_ref().map_or(0.0, |t| t.ask(a, b))
    }
    /// What two nets keep between them, mm: the larger of their own clearances, or what the rule
    /// between their classes asks where that is more (`pairs::keep`).
    pub(crate) fn keeps(&self, a: u16, b: u16) -> f64 {
        pairs::keep(&self.clr_tab, self.pair_tab.as_deref(), a, b)
    }
    /// What a pour of net `p` keeps from a thing of net `of`, mm, where but for a rule between their
    /// classes the two keep `own` (the pour's clearance, or what the thing asks of every net where
    /// that is more): that, or what the rule asks where it is more.
    pub(crate) fn pour_keep(&self, own: f64, p: u16, of: u16) -> f64 {
        own.max(self.asked(p, of))
    }
    /// The most a rule between classes asks between a net and any other, mm; 0 where none names it.
    pub(crate) fn most_asked(&self, net: u16) -> f64 {
        self.pair_tab.as_ref().map_or(0.0, |t| t.most(net))
    }
    /// How much further off routed copper of net `of` a net keeps than the field holds it, mm: what
    /// the rule between their classes asks beyond the two nets' own clearances (`PairTab::beyond`).
    pub(crate) fn beyond(&self, net: u16, of: u16) -> f64 {
        self.pair_tab.as_ref().map_or(0.0, |t| t.beyond(net, of))
    }
    /// The clearance fixed copper leaves a net at a node, in ticks: the field's, and its layers'.
    pub(crate) fn sroom(&self, ci: usize, net: u16) -> Dist {
        self.f.pair_s(ci, self.foes(net), crate::field::sdist(&self.f.cells[ci], net))
    }
    /// The clearance routed copper leaves a net at a node, in ticks: the field's, and its layers'.
    pub(crate) fn droom(&self, ci: usize, net: u16) -> Dist {
        self.f.pair_d(ci, self.foes(net), crate::field::ddist(&self.f.cells[ci], net))
    }
    /// The live routed copper of other nets too near a node on layer l for a net: within `reach` mm as
    /// the field holds it, or further by what a rule between the two nets' classes asks more: (job, net).
    pub(crate) fn foreign_near(&self, l: usize, y: usize, x: usize, net: u16, reach: f64, out: &mut Vec<(u32, u16)>) {
        match &self.pair_tab {
            Some(t) => self.f.foreign_near_by(l, y, x, net, reach, |of| t.beyond(net, of), out),
            None => self.f.foreign_near(l, y, x, net, reach, out),
        }
    }
    pub(crate) fn t_min(&self, net: u16) -> Dist {
        let w = self.w_min(net);
        Self::thr(self.cfg.pitch, w / 2.0, self.net_clr(net), true)
    }
    pub(crate) fn t_nom(&self, net: u16) -> Dist {
        Self::thr(self.cfg.pitch, self.sc.nets[net as usize].width / 2.0, self.net_clr(net), true)
    }

    /// The field, the exact index and the pads' access nodes of a board; no fence, no job, no copper yet.
    pub fn new(sc: Scene, cfg: Cfg) -> Result<Router, String> {
        let est = stack_of(&sc);
        check(&sc, &cfg)?;
        let t0 = Instant::now();
        let mut sc = sc;
        let copper_pads = copper::copper_pads(&mut sc);
        let pitch = cfg.pitch;
        let nl = sc.layers.len();
        // a net joined off this board (`Cfg::drops`): the pour that joins it is its host's, on the bottom.
        // Here it is a net with a plane there, so each of its pads gets a via (`passes::drops`), but the
        // layer stays open to every other net's tracks
        let mut hosted: Vec<u16> = Vec::new();
        for name in &cfg.drops {
            if let Some(i) = sc.nets.iter().position(|n| n.name == *name) {
                if i != 0 && sc.nets[i].plane.is_none() {
                    sc.nets[i].plane = Some(nl - 1);
                    hosted.push(i as u16);
                }
            }
        }
        // A clearance that holds on one layer only is kept everywhere: the field knows one clearance a
        // net. The board's is the most any layer asks, a net's the most its class asks on any layer.
        // What the rules between classes ask of a class against every class there is, is its nets' own
        // too (`pairs::least`); what they ask between two classes only is kept between the two, by the
        // layers of the field and by the exact tests (`pairs::PairTab`).
        sc.rules.clearance = sc.rules.layer_rules.iter().filter_map(|r| r.clearance).fold(sc.rules.clearance, f64::max);
        let least = pairs::least(&sc);
        for i in 1..sc.nets.len() {
            let c = sc.nets[i].netclass;
            let mut most = sc.nets[i].clearance;
            for v in sc.classes.get(c).iter().flat_map(|k| k.layer_rules.iter().filter_map(|r| r.clearance)) {
                most = most.max(v);
            }
            if let Some(v) = least.get(c) {
                most = most.max(*v);
            }
            sc.nets[i].clearance = most;
        }
        // the pairs that run side by side, each with a net of its own for its centre line (`duo`)
        let (duos, duo_notes) = duo::plan(&mut sc, !crate::passes::index("pairs").map_or(false, |i| crate::passes::on(&cfg, i)));
        let clr = sc.rules.clearance;
        let (minx, miny, maxx, maxy) = extent(&sc);
        // how far an object's distance must be known: the widest track's half-width plus its clearance, and
        // a via's plus the largest clearance a net asks
        // what other nets keep their clearance from round a via: its copper, or more where the board asks
        // more room round a hole than the via's ring and the clearance give
        let via_r = |size: f64, drill: f64| (size / 2.0).max(drill / 2.0 + sc.rules.hole_clearance - clr);
        // the vias: the board's first, then each other one a net here asks for
        let mut sizes: Vec<(f64, f64)> = vec![(sc.rules.via, sc.rules.drill)];
        let mut kind_of = vec![0u8; sc.nets.len()];
        for i in 1..sc.nets.len() {
            if sc.nets[i].pads.len() < 2 {
                continue;
            }
            let v = sc.via_of(i);
            let k = sizes.iter().position(|s| (s.0 - v.0).abs() < 1e-9 && (s.1 - v.1).abs() < 1e-9).unwrap_or_else(|| {
                sizes.push(v);
                sizes.len() - 1
            });
            kind_of[i] = k.min(255) as u8;
        }
        let mut reach: f64 = via_r(sizes[0].0, sizes[0].1) + clr;
        // (per net that has a pad: how far from its own track or via the field knows copper for it)
        let mut own_reach = vec![0.0f64; sc.nets.len()];
        for (i, n) in sc.nets.iter().enumerate() {
            if !n.pads.is_empty() {
                let v = sizes[kind_of[i] as usize];
                own_reach[i] = (n.width / 2.0 + clr.max(n.clearance)).max(via_r(v.0, v.1) + clr.max(n.clearance));
            }
            if n.pads.len() >= 2 {
                reach = reach.max(own_reach[i]);
            }
        }
        for d in &duos {
            own_reach[d.centre as usize] = d.width / 2.0 + sc.nets[d.centre as usize].clearance;
            reach = reach.max(own_reach[d.centre as usize]);
        }
        let rmax = reach + pitch + crate::field::REACH_ROUND;
        // what the rules between classes ask between two nets, and the layers of the field that hold it
        let centres: Vec<(u16, u16, u16)> = duos.iter().map(|d| (d.centre, d.p, d.n)).collect();
        let pair_tab = pairs::PairTab::new(&sc, &centres, &own_reach, pitch).map(std::sync::Arc::new);
        let mut f = Field::new(minx, miny, maxx, maxy, pitch, nl, rmax, grid_offset(&sc, pitch));
        if let Some(t) = &pair_tab {
            if f.cells.len().saturating_mul(1 + t.layers()) > cfg.max_cells {
                return Err(format!(
                    "{} for {} more layers of the field over a grid of {} by {} nodes on {} copper layers: more than the {} million nodes the router takes (a coarser --pitch makes it smaller)",
                    if t.of_areas.contains(&true) { "the rules between net classes and the areas that keep out some nets only ask" } else { "the rules between net classes ask" },
                    t.layers(),
                    f.w,
                    f.h,
                    nl,
                    cfg.max_cells / 1_000_000
                ));
            }
            f.set_pairs(t.layer_of.clone(), t.reach.clone(), sc.nets.iter().map(|n| (n.clearance - clr).max(0.0)).collect(), t.of_areas.clone());
        }
        // the narrowest track any net of the board is drawn at, by half (`exact::stamped`)
        let low_half = sc.nets.iter().map(|n| n.width).fold(sc.rules.track, f64::min).min(sc.rules.floors.track.filter(|f| *f > 0.0).unwrap_or(f64::MAX)) / 2.0;
        let all: u32 = (1u32 << nl) - 1;

        // the fixed copper, as shapes: the board edge, holes, keep-outs, pads
        let mut statics = StaticIndex::new(minx, miny, maxx, maxy, pair_tab.as_ref().map_or(rmax, |t| t.reach.iter().fold(rmax, |a, b| a.max(*b))), pair_tab.clone());
        for &(ax, ay, bx, by) in &sc.outline {
            statics.add(StaticObj::fixed(Kind::Edge, Shape::Capsule { ax, ay, bx, by, r: 0.0 }, all, 0, sc.rules.edge - clr));
        }
        let n_edge = statics.objs.len();
        for &(x, y, d) in &sc.holes {
            statics.add(StaticObj::fixed(Kind::Hole, Shape::Circle { x, y, r: d / 2.0 }, all, 0, sc.rules.hole_clearance - clr));
        }
        for (ki, k) in sc.keepouts.iter().enumerate() {
            // only an area that forbids tracks is in a track's way; one that forbids vias alone closes
            // via sites, one that forbids pours alone bounds the planes (`find_via_sites`)
            if !k.forbid.tracks {
                continue;
            }
            let mut m = 0u32;
            for &l in &k.layers {
                m |= 1 << l;
            }
            // (an area that lets one net through is that net's own to the field; one that keeps out some
            // nets only is no net's, and is held in the layers those nets read: `PairTab`.) A track keeps
            // no clearance from it, but its copper stays wholly outside: KiCad allows a keep-out no slack,
            // so the track's edge stands a micron off, which is the slack everything else is measured to
            // and as much again
            let area = pair_tab.as_ref().and_then(|t| t.area_of(ki));
            let mut o = StaticObj::fixed(Kind::Keepout, Shape::Poly { pts: k.poly.clone(), r: 0.0 }, m, if area.is_some() { 0 } else { k.net }, -clr + 0.001);
            o.area = area.map_or(0, |a| a as u16 + 1);
            statics.add(o);
        }
        // copper the board came with and nobody may move: what the board and its footprints draw in
        // copper (an antenna, a tab, a logo, text), and tracks and vias already there. It is in the way
        // of every other net like a pad is, and part of its own net's tree (`old`).
        let more = |net: u16| (sc.nets[net as usize].clearance - clr).max(0.0);
        for t in &sc.copper.tracks {
            for piece in &t.path {
                // an arc stands as chords, each as much wider as a chord may stand inside the arc: new
                // copper outside the bend keeps its clearance from the arc itself
                const CHORD: f64 = 0.001;
                let (pts, wider): (Vec<(f64, f64)>, f64) = match piece {
                    crate::scene::PathPiece::Line(v) => (vec![(v[0], v[1]), (v[2], v[3])], 0.0),
                    crate::scene::PathPiece::Arc(v) => (crate::geom::arc_points((v[0], v[1]), (v[2], v[3]), (v[4], v[5]), CHORD), CHORD),
                };
                for w in pts.windows(2) {
                    statics.add(StaticObj::fixed(Kind::Existing, Shape::Capsule { ax: w[0].0, ay: w[0].1, bx: w[1].0, by: w[1].1, r: t.width / 2.0 + wider }, 1 << t.layer, t.net, more(t.net)));
                }
            }
        }
        for v in &sc.copper.vias {
            statics.add(StaticObj::fixed(Kind::Existing, Shape::Circle { x: v.x, y: v.y, r: (v.size / 2.0).max(v.drill / 2.0 + sc.rules.hole_clearance - clr) }, all, v.net, more(v.net)));
        }
        for z in &sc.copper.zones {
            // a drawn shape, not a pour: a pour refills round new tracks, a drawing does not
            if z.locked && z.min_width == Some(0.0) && z.outline.len() >= 3 {
                statics.add(StaticObj::fixed(Kind::Existing, Shape::Poly { pts: z.outline.clone(), r: 0.0 }, 1 << z.layer, z.net, more(z.net)));
            }
        }
        for p in &sc.pads {
            let m = if p.tht { all } else if p.back { 1 << (nl - 1) } else { 1 };
            let own = p.clearance.max(sc.nets[p.net as usize].clearance);
            statics.add(StaticObj::fixed(Kind::Pad, p.shape.clone(), m, p.net, (own - clr).max(0.0)));
            // a pad's hole asks the board's room round a hole of every other net, like any hole: said on
            // its own where the pad's copper and clearance do not keep them that far already
            if let Some(d) = p.drill.filter(|d| *d > 0.0) {
                if d / 2.0 + sc.rules.hole_clearance > p.shape.depth(p.x, p.y) + own.max(clr) + 1e-6 {
                    statics.add(StaticObj::fixed(Kind::Hole, Shape::Circle { x: p.x, y: p.y, r: d / 2.0 }, all, p.net, sc.rules.hole_clearance - clr));
                }
            }
        }

        // the board edge into the field, then everything outside it closed off
        for o in &statics.objs[..n_edge] {
            f.stamp_static(&o.shape, o.lmask, o.net, exact::stamped(o.extra, cfg.pitch, low_half), o.kind);
        }
        let t_edge = Self::thr(pitch, sc.rules.track.min(0.1) / 2.0, clr, true);
        let mut seen = vec![false; f.w * f.h];
        let mut stack: Vec<(usize, usize)> = Vec::new();
        for p in &sc.pads {
            let (x, y) = f.node_near(p.x, p.y);
            if !seen[y * f.w + x] && f.cells[f.idx(0, y, x)].sd1 >= t_edge {
                seen[y * f.w + x] = true;
                stack.push((x, y));
            }
        }
        while let Some((x, y)) = stack.pop() {
            for (dx, dy) in [(1i32, 0i32), (-1, 0), (0, 1), (0, -1)] {
                let nx = x as i32 + dx;
                let ny = y as i32 + dy;
                if nx < 0 || ny < 0 || nx >= f.w as i32 || ny >= f.h as i32 {
                    continue;
                }
                let (nx, ny) = (nx as usize, ny as usize);
                if !seen[ny * f.w + nx] && f.cells[f.idx(0, ny, nx)].sd1 >= t_edge {
                    seen[ny * f.w + nx] = true;
                    stack.push((nx, ny));
                }
            }
        }
        for l in 0..nl {
            for y in 0..f.h {
                for x in 0..f.w {
                    // (the outermost nodes are closed whatever the outline says: the search relies on it)
                    if !seen[y * f.w + x] || x == 0 || y == 0 || x == f.w - 1 || y == f.h - 1 {
                        let i = f.idx(l, y, x);
                        f.cells[i].sd1 = 0;
                        f.cells[i].sn1 = 0;
                    }
                }
            }
        }
        drop(seen);
        for o in &statics.objs[n_edge..] {
            let extra = exact::stamped(o.extra, cfg.pitch, low_half);
            match (o.area, &pair_tab) {
                (a, Some(t)) if a != 0 => {
                    for &(k, owner) in t.area_layers(a as usize - 1) {
                        f.stamp_area(&o.shape, o.lmask, k as usize, owner, extra);
                    }
                }
                _ => f.stamp_static(&o.shape, o.lmask, o.net, extra, o.kind),
            }
        }

        // the smaller via: the board's least, never under what a fab drills (0.3 mm on a 0.15 mm hole)
        // and never without its ring; for the nets whose own via is larger than it
        let fl = &sc.rules.floors;
        let drill_s = fl.drill.unwrap_or(sc.rules.drill).min(sc.rules.drill).max(0.15);
        let size_s = fl.via.unwrap_or(sc.rules.via).max(drill_s + 2.0 * fl.annular.unwrap_or(0.1)).max(0.3);
        let smaller = |v: &(f64, f64)| size_s < v.0 - 1e-9 && drill_s <= v.1 + 1e-9;
        let via_small = if sizes.iter().any(smaller) { Some((size_s, drill_s)) } else { None };
        let via_r_s = via_small.map_or(0.0, |(s, d)| via_r(s, d));
        let t_via_s = if via_small.is_some() { Self::thr(pitch, via_r_s, clr, false) } else { 0 };
        let plane_layers: Vec<usize> = sc.nets.iter().enumerate().filter(|(i, _)| !hosted.contains(&(*i as u16))).filter_map(|(_, n)| n.plane).collect();
        // (a layer the run closes carries no track either: its pours are fill, gone down to by a via)
        let routable: Vec<usize> = (0..nl).filter(|l| !plane_layers.contains(l) && !cfg.closed.contains(&sc.layers[*l])).collect();

        let orth = (1000.0 * pitch).round().max(1.0);
        let diag = (1414.2 * pitch).round().max(1.0);
        let mut step = vec![[0u32; 2]; nl];
        for &l in &routable {
            let m = if l == 0 || l == nl - 1 { 1.0 } else { cfg.inner_mul };
            step[l] = [(orth * m).round() as u32, (diag * m).round() as u32];
        }
        let t45 = (cfg.turn_mm * 1000.0).round() as u32;
        let mut costs = Costs::new(step, [0, t45, t45 * 4, t45 * 40], cfg.narrow_mul.max(1), orth as u64, diag as u64, f.w * f.h);
        costs.narrow_in = (cfg.narrow_mm * 1000.0) as u32;
        costs.exit_price = (cfg.exit_mm * 1000.0) as u32;
        let bshift = ((orth / 2.0).log2().floor().max(0.0)) as u32;
        let search = Search::new(&f, bshift);
        let nn = sc.nets.len();
        // two vias' holes keep the board's hole to hole distance, whatever their nets: by the widest hole
        // a via may have here (`Field::holes`, kept as vias are laid and lifted)
        let widest = sizes.iter().map(|v| v.1).fold(via_small.map_or(0.0, |v| v.1), f64::max);
        let hole_reach = sc.rules.hole_to_hole.map_or(0.0, |h2h| widest + h2h + 0.005);
        let mut f = f;
        f.hole_reach = hole_reach;
        // (two of one net: a via's width and a little more apart, and no nearer than their holes may be)
        // (two of one net: a via's width and a little more apart, and no nearer than their holes may be)
        let via_gap = sizes.iter().map(|v| (v.0 + 0.1).max(hole_reach) / pitch).fold(0.0, f64::max);
        let kinds: Vec<ViaKind> = sizes
            .iter()
            .map(|v| {
                let gap = (v.0 + 0.1).max(hole_reach) / pitch;
                ViaKind { size: v.0, drill: v.1, r: via_r(v.0, v.1), t: Self::thr(pitch, via_r(v.0, v.1), clr, false), ok: Vec::new(), hole_near: Vec::new(), gap2: (gap * gap).ceil() as i64, small: smaller(v) }
            })
            .collect();
        // (net 0 is no net: it is never one of them. A pair's centre line is no net of the board's: it
        // gives way where the pair's two nets do, whatever a name with a star says of it, and `check`
        // has seen that the two are named together)
        let slow: Vec<bool> = if cfg.slow.is_empty() {
            Vec::new()
        } else {
            let mut v: Vec<bool> = sc.nets.iter().enumerate().map(|(i, n)| i != 0 && cfg.gives_way(&n.name)).collect();
            for d in &duos {
                v[d.centre as usize] = v[d.p as usize] && v[d.n as usize];
            }
            v
        };
        let mut r = Router {
            sc,
            f,
            cfg,
            search,
            costs,
            jobs: Vec::new(),
            wear: Vec::new(),
            pressure: 1.0,
            pair_first: false,
            hit_jobs: Vec::new(),
            kin_at: HashMap::new(),
            in_rounds: false,
            whole: false,
            halt: false,
            strict: false,
            net_vias: vec![Vec::new(); nn],
            net_tht: vec![Vec::new(); nn],
            kinds,
            kind_of,
            via_small,
            via_r_s,
            t_via_s,
            via_ok_s: Vec::new(),
            full_at: Default::default(),
            plane_sites_s: HashMap::new(),
            plane_sites: HashMap::new(),
            plane_areas: HashMap::new(),
            pours: HashMap::new(),
            plane_bases: HashMap::new(),
            acc: Vec::new(),
            side_acc: Vec::new(),
            statics,
            via_owner: HashMap::new(),
            down: HashMap::new(),
            drop_of: HashMap::new(),
            sides: None,
            by_ends: None,
            stood: None,
            old: old::Old::default(),
            ties: Vec::new(),
            bypass_ok: Vec::new(),
            bypass_why: HashMap::new(),
            bypass_fig: HashMap::new(),
            bypass_to: HashMap::new(),
            bypass_job: std::collections::BTreeMap::new(),
            near_early: HashMap::new(),
            room: Vec::new(),
            near_not: Vec::new(),
            faced: 0,
            guided: Vec::new(),
            tie_pads: Vec::new(),
            ties_bare: false,
            hosted,
            deps: Vec::new(),
            pairs: Vec::new(),
            duos,
            duo_notes,
            routable,
            via_steps: (via_gap.ceil() as u8).saturating_add(2),
            shapers: Vec::new(),
            late: Vec::new(),
            clock: Clock::new(),
            notes: Vec::new(),
            clr_tab: Vec::new(),
            more_tab: Vec::new(),
            pair_tab,
            keeps: HashMap::new(),
            tried: Vec::new(),
            shun: Vec::new(),
            slow,
            routed: None,
            shut: Vec::new(),
            shut_cells: Vec::new(),
            shut_on: false,
            cut: Vec::new(),
            cut_sites: Vec::new(),
            settled: false,
            stack: est,
            no_way: false,
            ran_dry: false,
            mended: Vec::new(),
            front_neck: false,
            reach: None,
            front_path: std::cell::RefCell::new(None),
            stubs: Vec::new(),
            stubs_back: Vec::new(),
            stubs_back_any: Vec::new(),
            pinches: Vec::new(),
            stats: Stats { build_s: 0.0, route_s: 0.0, routings: 0, rips: 0, rounds: 0, fences: 0, corners: 0, rounded: 0, search_s: 0.0, lay_s: 0.0, lift_s: 0.0, cut_s: 0.0, cuts: 0, last_asked: 0, last_kept: 0, last_again: 0, last_again_kept: 0, last_mm: 0.0, last_vias: 0, last_twice: false },
            t0,
        };
        if copper_pads > 0 {
            r.note("copper", 0, None, format!("{} shapes the board draws in copper with a net are joined to their nets like pads", copper_pads));
        }
        r.clr_tab = (0..r.sc.nets.len()).map(|n| r.net_clr(n as u16)).collect();
        r.more_tab = (0..r.sc.nets.len()).map(|n| r.more_clr(n as u16)).collect();
        r.find_pad_nodes();
        r.find_old();
        // the nets kept to layers: each with its pads, which it may leave on their own layer
        let all: u32 = (1u32 << nl) - 1;
        for ni in (1..r.sc.nets.len()).filter(|&i| r.sc.nets[i].keep != 0 && r.sc.nets[i].plane.is_none()) {
            let pads = r.sc.nets[ni].pads.iter().map(|&p| (if r.sc.pads[p].tht { all } else if r.sc.pads[p].back { 1 << (nl - 1) } else { 1 }, r.sc.pads[p].shape.clone())).collect();
            r.keeps.insert(ni as u16, crate::search::Keep { layers: r.sc.nets[ni].keep, pads, reach: r.cfg.stub_mm });
        }
        r.wear = vec![0u8; r.f.cells.len()];
        r.find_guides();
        Ok(r)
    }
}
