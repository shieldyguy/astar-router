# The five hooks

A track adds behaviour to astar through these and does not edit another track's files. They are frozen
at G0: after that a hook changes only through the lead.

| hook | what it is | where it is defined |
|---|---|---|
| Pass | a named step of a run, in a fixed order, timed, switchable | `src/passes/mod.rs` |
| Job kind | what the negotiation routes | `src/route/job.rs` |
| Cost term | a named layer of prices the search adds to a step | `src/search/cost.rs` |
| Copper kind | what every object in the field is, whose, laid by which job, locked or not | `src/field/mod.rs` |
| Report entry | `note(kind, net, at, detail)`: what the run has to say | `src/report/mod.rs` |

The library is `astar` (`src/lib.rs`): `astar::route(scene, &cfg) -> Result<Routed, Error>` is the whole
run, `examples/route.rs` is a program that uses it, and the command (`src/main.rs`: `astar route`,
`astar check`, `astar egress`; `explain` is not built) is a command line round it and nothing more. A
track's command is a function in the library and one arm in `main.rs`.

How a run goes (`route::drive`): the field, the exact index and the pads' access
nodes (`Router::new`); the plan passes; where a via may stand (`Router::find_via_sites`); the route
passes, which call the path passes for every path and, when every net has its way and is drawn, the late
passes; the finish passes on the board that is kept.

## 1. Pass

    pub struct Pass { pub name: &'static str, pub about: &'static str, pub step: Step }

    pub enum Step {
        Plan(fn(&mut Router)),
        Route(fn(&mut Router)),
        Path(fn(&Router, u16, &[Node]) -> Vec<Node>),
        Late(fn(&mut Router)),
        Finish(fn(&mut Router)),
    }

    pub const PASSES: &[Pass] = &[ties::PASS, fences::PASS, exits::PASS, cross::PASS, drops::PASS, pairs::PASS, route::PASS, last::PASS, tight::PASS, arcs::PASS];

A pass is one file with a `pub const PASS: Pass` and one entry in `PASSES` (`src/passes/mod.rs`, kept by
T0: ask for your line). The stage is the kind of `Step`; a run goes through the stages in the order
above, and within a stage in the order of `PASSES`.

- No pass draws on the board: it is routed with the pours it has. (A net joined off the board,
  `--drops`, is in the plan's `planes`, with `"host": true`: the writer draws no zone for it.)
- **Plan**: the field stands, nothing is routed. Add fixed copper (`Router::statics.add` and
  `Field::stamp_static`, both), cost terms, jobs (`Router::add_job`). `ties`, `fences`, `exits`, `cross`,
  `drops`, `pairs`.
- **Route**: lays and lifts copper. `route` makes one job a net and runs the negotiation.
- **Path**: called with every path the route found, before it is laid: `(router, net, path)` gives the
  path to lay, same ends, same vias. A path through another net's copper is laid as found. `tight`.
- **Late**: called by the route when every net has its way and is drawn, before the pours' reliefs are
  laid: lays and lifts copper, and leaves the board whole. `last`.
- **Finish**: the copper stands; redraw it (`Job::tracks`). Runs once, on the board that is kept. `arcs`.

`astar --passes` lists them. A pass of `passes::ASKED` (`exits`) runs only where the run asks for it:
`--with NAME` (`Cfg::with`); `passes::on` is the one place that says whether a run goes through a pass.
The plan's `summary.asked` and a line on stderr name the asked-for passes the board that is kept went
through; a board kept from the routing without the style rules (`route::drive`) names them in
`summary.skipped` instead. `--skip NAME` (`Cfg::skip`) leaves one out; the plan's `summary.skipped`
and a line on stderr say so, and a pad whose pass was left out counts as not joined.

**Seconds.** `Router::clock` holds seconds per pass (`Clock::enter(i)`, `leave()`; `passes::index(name)`
gives `i`). The driver times every pass it calls. Work done for a pass inside another (a drop routed by
the negotiation, a path pulled tight) is on its own pass's clock, and the outer clock stops meanwhile:
the seconds add up to the run's. They are in the plan's `timing_s.passes` and, with `-v`, on stderr.
`field` is the entry for what no pass owns.

**One board.** The board is routed with the pours it draws (README 5): no pass draws one.

## 2. Job kind

    pub struct JobKind {
        pub name: &'static str,
        pub pass: &'static str,                 // the pass on whose clock its routing runs
        pub route: fn(&mut Router, usize),      // route job j from nothing
    }

    Job::new(kind: JobKind, net: u16, pad: Option<usize>) -> Job
    Router::add_job(&mut self, job: Job) -> usize

A job is what the negotiation routes, lifts and routes again. Its kind says how. Today: `NET`
(`src/route/net.rs`: a net's pads joined one at a time into a tree), `DROP` (`src/passes/drops.rs`:
one surface pad into its net's plane) and `RELIEF` (`src/route/fill.rs`: the short tracks a plane's pin
gets where its relief has too few spokes) and `PAIR` (`src/route/bypass.rs`: a stated bypass pair's
track from pin to capacitor, routed before every other job, the nearest pairs first; laid and locked
where a way is found that touches nothing and is no longer, between the two pads' copper, than the
length at which the track's inductance is that of the way through the board (`pair_reach`; the track
is measured as its job lays it, `lay_pair`, before its corners are rounded and an end into a fine pin
is drawn again, so the copper as written differs by that shaping; a longer one comes up again), as the
tracks that end in each pad of
its net it runs through (`near_pieces`), none where copper that stands joins
the two pads already (`Router::joined`), and lifted when a net is laid
through it, to look again for another way that touches nothing (`yield_pairs`); the net's `NET` job, tied to it by `deps`, starts with the track in its
tree). A tap is a new `const JobKind` in its own file and a plan
pass that adds jobs of it. A differential pair is no kind of its own: it is its two nets' `NET` jobs,
tied (`deps`), with a track each laid first that the net's tree starts from (`Job::trunk`,
`src/route/duo.rs`).

`route(r, j)` finds the job's connections and lays them:

- ask the search: fill a `route::Ask` (sources, target, prices, limits) and call `r.solve(&ask)`, which
  gives the path and whether it may run through other nets' copper;
- when it may: `r.note_clashes(j, &path)` before laying, so the negotiation knows whom it clashes with;
- when it did not clash: `let path = r.shape(net, path)` (the path passes);
- lay it: `r.commit(j, &path, from_pad, to_pad)`, which writes tracks and vias to the field and to
  `r.jobs[j]`;
- say how it ended: `r.jobs[j].open` (pads not joined), `r.jobs[j].done = true`.

`Job::pad` is the one pad a job is about, when it is about one. A job whose track ends on another job's
copper says so with `r.deps[other].push(j)`: lifting `other` then lifts `j` too.

## 3. Cost term

    costs.term(name: &'static str) -> TermId                     // made the first time it is asked for
    costs.charge(&mut field, term, ci: usize, owner: u16, price: Price)
    costs.reserve_via(term, vi: usize, owner: u16)
    costs.terms[term.0 as usize].via_shared = PRICE

    Price::flat(v)         // v for every net
    Price::per_width(v)    // v for every default track width the paying net is wide

`costs` is `Router::costs` (`search::Costs`); `ci` is a cell's field index (`Field::idx(l, y, x)`), `vi` a
node's (`y * w + x`). Prices are the search's units: 1000 for a millimetre of track on an outer layer.

A cost term is a named layer of per-node prices. A plan pass makes one and writes it; the search adds
it. Nobody but T11 edits the search's inner loop.

- **`charge`**: every net but `owner` pays `price` more for a step onto that cell (`owner` 0: every net
  pays). Prices add up: two terms on one cell, or one term twice, are both paid, and a net is spared
  exactly what it owns there. A term that wants "the first claim wins" keeps its own record of what it
  has claimed, as the lanes do.
- **`reserve_via`**: the via site is reserved for `owner`: no other net may put a via there. A site
  reserved for several nets is open to each of them at `via_shared`, the price the term names, once for
  every term under which another net shares it; to every other net it stays closed.
- `-v` lists the terms with how many nodes each priced and how many via sites it reserved.

Today's terms: `lane` (the way out in front of a fine-pitch pin costs another net `--toll` a millimetre,
by the width) and `mouth` (no foreign via in a lane's mouth; where two mouths overlap, a via of either
net costs `mouth_mm` more), both written by the `fences` pass; and `pour` (a step inside another net's
pour costs `--cross` steps more), written by the `cross` pass.

Not a term, a bar: the **front** of a fine-pitch pad (`search::Front`, written by the `fences` pass,
read at the search's step test). A track of a net wider than a fine-pitch pad never stands in front of
that pad's end, in the pad's own width carried straight out as far as a via of the pad's net needs there
(clearance, via, clearance), unless it starts or ends on that pad; the pad's own net included, a stub
included. A node in the copper of a pad of the track's own net is that pad and no track in a front: a
capacitor that stands in front of a chip's pins is reached and left across its own copper. Where the board then leaves a net no way at all, the search is run once more with a stub no
wider than the pin let through (`Router::solve`, `Query::front_neck`).

How it is kept (T11's to change, not the calls above): all terms are summed as they are written into one
byte of the field's cell, `Cell::toll`, a price class, with the spared net in `Cell::toll_net`; a cell
that owes to more than one owner is marked `SEVERAL` and kept in a side table. So the search reads what
it read before: ub400's route took 2.825 s before the hook and 2.825 s with it.

What a term cannot say yet: a price that only some nets pay (a corridor: "net N pays outside it"), and
a via site that others may use at a price. Both need an addition to the hook: ask the lead.

## 4. Copper kind

    pub enum Kind { Edge, Hole, Keepout, Pad, Fence, Track, Via, Zone, Existing }     // field::Kind

    pub struct DynObj    { kind, net, job, locked, layer, ax, ay, bx, by, r, alive }   // routed copper
    pub struct StaticObj { kind, shape, lmask, net, extra, job, locked }              // fixed copper
    pub const NO_JOB: u32 = u32::MAX;

Every object says what it is (`kind`), whose it is (`net`, 0 for none), which job laid it (`job`, or
`NO_JOB`) and whether it is locked. There are two stores:

- **The field's routed copper**, `Field::objs` (`DynObj`): what jobs lay and the negotiation may lift.
  `Router::commit` lays tracks (`Track`) and vias (`Via`, on `ALL_LAYERS`) with the job's number.
  Lay your own with `Field::add_obj`; keep the id in `Job::objs` so that lifting the job lifts it.
- **The exact index**, `Router::statics.objs` (`StaticObj`): the fixed copper as shapes, for what the
  grid cannot answer. The board's own (`Edge`, `Hole`, `Keepout`, `Pad`) and the fences (`Fence`), made
  with `StaticObj::fixed(kind, shape, lmask, net, extra)`: no job, locked. Fixed copper is added to both
  the index and the field: `statics.add(obj)` and `f.stamp_static(&shape, lmask, net, extra, kind)`.

`Existing` is the copper the board came with (tracks, vias, a zone's outline); nothing makes `Zone` yet.

**Ask the router, not the cell, whether a node is clear for a net:** `Router::sroom(ci, net)` for
fixed copper and `Router::droom(ci, net)` for routed copper, in ticks. A cell holds one distance for
every net. On a board with a rule between net classes, the copper such a rule is about is held a
second time, each kind of net in a layer of the field of its own (`Field::pcells`), and a net the
rule asks more of reads that layer beside the cell (`route::pairs`). For every other net, and on a
board with no such rule, the two calls give the cell's own distances. What measures copper against
copper asks `Router::asked(a, b)`, what the rule between two nets' classes asks, 0 where none does.

**Locked copper is never lifted.** `Field::remove_objs(ids)` leaves locked objects where they are and
returns how many it refused. `Router::lock_job(j)` locks a job and all its copper; `Router::lift(j)`
then refuses it: the job is not lifted, nothing is lifted on its account, and the negotiation never
routes it again. The job that clashes with a locked job is the one that moves. Lifting another job
still lifts what leans on it (`Router::deps`), except what is locked.

## 5. Report entry

    Router::note(&mut self, kind: &'static str, net: u16, at: Option<(f64, f64)>, detail: String)

    pub struct Note { pub kind: &'static str, pub net: u16, pub at: Option<(f64, f64)>, pub detail: String }

A note says something about a net (0: none) or a place (mm). Notes are `Router::notes`, in the order they
were made; they go to the plan's `notes` (`{"kind", "net"?, "at"?, "detail"}`) and, with `-v`, to stderr.

Kinds today, all written at the end of a run by `route::route` (`Router::close_report`):

| kind | what | who reads it |
|---|---|---|
| `open` | a net with a pad not joined, at an open pad: `2 of 5 pads joined`, then why, pad by pad: `the board itself leaves no way to U1.2: U1.2 is shut in by pad U1.3 (SCK) and a keep-out` (what stays round the pad shuts it in, named: a matter for the placement or the rules) or `no way was found to U1.2 among the other nets: the nearest way runs through NRST at (24.10, 18.30)` (whose copper is in the way, and where) | exit 1; the plan's `left_out`; stdout, always (the first dozen) |
| `rule` | a rule between net classes that asks less than the nets of its two classes keep of every net: how many such rules, and for the first its classes, what it asks and what is kept; the route keeps the larger, where KiCad asks what the rule does | stderr with `-v` (`  rule:`) |
| `stub` | a net narrower than it asks in stubs at its pads (`route::stub`; the rest of the net is at its width): how many, how long, down to what | exit 3 under `--strict`; stderr counts the nets |
| `pinch` | where a net left open cannot pass at its width, at the place: `its 0.3 mm track does not pass at (5.90, 4.00) on F.Cu, between pad W.1 and pad W.2, on the way to B.1: 0.2 mm fits there, 0.1 mm of room is missing`. Made for a pad the fixed board walls in at the net's width (the `open` note carries the same words) | stderr, always (`astar: pinch:`); the plan's `pinches` (`{net, pad, at, layer, asks, fits, missing, between}`) |
| `ends` | track ends at pads laid as the grid found them, a step beside the pad's own line, where that line was not clear: how many of how many | nobody yet |
| `kept` | the tracks and vias the board came with: how many, how many pads of how many nets stand on them | nobody yet |
| `touching` | pads that lie on another pad of their net, with no track between: how many, in how many places; they are joined as they are | nobody yet |
| `route on` | a net whose tracks are kept to layers (`--route-on`, the net's `route_on`): how much of it runs there, and how much on other layers from its pads to their vias | the plan's `route_on`, which `astar check` holds the copper to |
| `not asked` | the nets the run was not asked to route (`--nets`, `--except`, the scene's `scope`): how many, the first eight by name | the plan's `not_asked`; the summary line |
| `gives way` | the nets named as ones that give way (`--slow`), of those the run was asked to route, less the ones that give way no longer on the board kept (the `choice` note names them): the first eight by name in the board's order, how many in all, and the factor (`--yield`) | nobody yet |
| `loose` | a piece of old copper no pad stands on that could not be joined to the rest of its net, with where | the net counts as open: exit 1 |
| `ground` | a ground of three pads or more joined by track, as `--tracks` says: the board has no pour for it | nobody yet |
| `drops` | a net joined off this board (`--drops`): how many pads go down by how many vias, which nothing joins here | nobody yet |
| `pair` | a differential pair: `laid as a pair on F.Cu: 8.8 mm side by side, 0.2 mm wide and 0.18 mm apart, from U1 to U3; USB_DM is 0.60 mm the longer there`, or `routed as two nets: ...` with why | stderr, always (`astar: pair:`) |
| `choice` | what the run changed to join more nets, where it kept a board routed again (`drive::board`): the nets named to give way that give way no longer, the style rules left out, every long pad left by an end | the plan's `summary.note` |
| `unused` | something the scene carries that the router does not use yet | stderr, always |
| `short` | a pad that lies on copper of another net as the board came: the pad and that net, at the pad. astar moves nothing the board came with | exit 5; stderr, always (`astar: SHORT:`) |
| `inside` | copper the board came with that lies in an area that keeps its net out (`Router::stands_shut`; tracks and vias, not a footprint's drawing in copper): how many pieces, of which nets, in which areas (an area by its name), and the first piece's net, place, layer and area | exit 5; stderr, always (`astar: IN AN AREA:`) |

A track adds its own kinds (a finding, a rule it could not keep). Three rules:

- **Nothing is narrowed in silence.** Whatever a pass gives up or bends (a width, a clearance, a pair's
  gap, a length it could not match) is a note. `stub` is the kind that `--strict` turns into exit 3.
- **A note is the same for the same input.** No seconds, no thread, nothing of the machine: two runs of
  one input give the same plan, byte for byte, but for `timing_s`. Seconds go on the clock (hook 1).
- **A note about copper is written when the copper stands.** The negotiation lifts and re-routes jobs: a
  note made while routing a job describes copper that may be gone. Write it in a finish pass, or look at
  the jobs at the end as `close_report` does.

## Errors, and what the command exits with

| exit | when | `astar::exit` |
|---|---|---|
| 0 | every net joined | `WHOLE` |
| 1 | a plan was written and nets are open | `OPEN` |
| 2 | the input could not be taken (the file, the JSON, the scene, a flag, the grid): no plan, the reason on stderr | `BAD_INPUT` |
| 3 | every net joined, a net is narrower than it asks in a stub at a pad, and `--strict` was given | `NARROWED` |
| 4 | a plan was written and astar's own check (`astar check`) finds fault with it: copper that breaks a rule, or a net the plan calls joined that is not. A fault in astar; the findings are on stderr | `FAULT` |
| 5 | every net joined and the board written, and KiCad will find fault astar could not help: a custom rule it did not read that may ask more than it kept (`astar: NOT HELD TO:`), or, what KiCad will not find either, a part or an area that a rule closes to a class and the board does not have (the same line: the rule keeps nothing out there), a short the board came with (`astar: SHORT:`), copper the board came with in an area that keeps its net out (`astar: IN AN AREA:`) | `UNSURE` |
| 101 | a panic: a bug in astar, with a backtrace. Never the input's fault | |

`astar route SCENE PLAN` exits with these. The old form `astar SCENE PLAN` is the same run but exits 0
where the new one exits 1 (router-bench's adapter reads any other exit as "no plan").

- Whatever an input can cause is an `Err`, not a panic: `Scene::from_json` and `Scene::check` (the
  scene), `Cfg::check` (the settings), `route::check(&scene, &cfg)` (the two together: the grid is at
  most 65,000 nodes across and `Cfg::max_cells` cells in all, 120 million unless told otherwise; one
  copper layer at least is no net's plane). `route::route` runs them all and returns
  `Err(astar::Error::BadInput(reason))`.
- Past those checks code may `expect` what the checks made sure of. A pass that finds its own way to be
  given nonsense adds its check to `route::check`, or returns nothing and writes a note.
- `tests/fuzz.rs` holds every pass to it (the full gate runs it): 10,000 bent scenes and every value of two fixtures changed
  alone go through the whole router; a panic fails the test and prints what made it.
