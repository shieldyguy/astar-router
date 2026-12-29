# astar: a fast grid A* board router

A library and one binary over it, Rust, no dependencies. A scene goes in, a plan comes out.

    ./install.sh                  (cargo build --release, then ~/.local/bin/astar; CLAUDE.md has the rest)
    target/release/astar route IN.kicad_pcb -o OUT.kicad_pcb     a board in, the routed board out
    target/release/astar route SCENE.json PLAN.json [-v] [--strict]
    target/release/astar scene IN.kicad_pcb [-o SCENE.json]      the board as a scene
    target/release/astar lay BOARD.kicad_pcb PLAN.json -o OUT.kicad_pcb      a plan laid on its board
    target/release/astar --passes          the passes of a run, in order (a route's --skip NAME leaves one out,
                                           its --with NAME asks for one that runs only where it is asked for)

It exits 0 when every net is joined, 1 when nets are open, 2 when the input could not be taken (and says
why), 3 when a net is narrower than it asks in a stub at a pad and `--strict` was given. A net is never
narrowed in the middle of its run: one that cannot pass at its width is left open (exit 1) and the place is
printed as a pinch. Every run checks the plan it wrote with
`astar check` before it reports: copper that breaks a rule, or a net called joined that is not, is
printed and the run exits 4 (a fault in astar, never in the board). It exits 5 when every net is joined
but KiCad will find fault that astar could not help: a custom rule it did not read that may ask more than
it kept, or a short the board came with (a pad lying on another net's copper); the lines say which. `astar SCENE.json PLAN.json` is the
old way to say the same and exits 0 whenever it wrote a plan the check finds no fault with. `docs/scene.md` is the scene, `docs/hooks.md` is how a
track adds a pass, a job kind, a cost term, a copper kind or a report entry.

astar reads a KiCad board itself (`src/io/`: KiCad 7 to the house 10.99, nets by number or by name) and
writes the plan back onto it: new copper in the file's own dialect, everything else byte for byte, the
`.kicad_pro`, `.kicad_dru` and `.kicad_prl` copied beside it unchanged. `docs/parity.md` says where its scene
differs from the house KiCad's export and why (`python3 parity/parity.py`); `python3 parity/formats.py` reads,
routes, writes and reopens a board of each file format.

`SCENE.json` and `PLAN.json` are router-bench's contract (its `CONTRACT.md`): pads, holes, outline, rules and
nets in; tracks, vias and poured planes per net out. `bench/astar.py` is the bench adapter (copy it to
`router-bench/routers/`).

## Where it stands

router-bench's five boards, judged by KiCad's DRC (`./gate.sh`, 2026-11-22). astar ran on a 2-core cloud
machine; the other two columns are the bench scoreboard's, recorded on the Mac. This repo carries dock and
g474 of the five; the other three are routed where a router-bench checkout is beside it. What astar does not
do yet is in CLAUDE.md; `corpus/SCOREBOARD.md` is the wider corpus at the same commit: 58 of 80 boards whole
with no new DRC error (the house's and the fork's own: 38 of 41; the rest are KRT's fixtures, KiCad's demos
and open boards, most of them BGA boards astar does not fan out).

| board | nets | astar | landed | new DRC | track mm | vias | krt_better | topo |
|-------|-----:|------:|-------:|--------:|---------:|-----:|-----------:|-----:|
| dock  |   28 | 2.0 s |  28/28 | 0 |  446 |  55 |  69.5 s, 443 mm |  0.1 s, 509 mm |
| g474  |   41 | 0.1 s |  41/41 | 0 |  739 | 113 |  19.4 s, 738 mm |  0.5 s, 927 mm |
| ccb   |   47 | 0.5 s |  47/47 | 0 | 1097 | 119 |  33.5 s, 1074 mm |  0.6 s, 1442 mm |
| tb150 |  118 | 1.1 s | 118/118 | 0 | 2755 | 238 |  46.5 s, 2542 mm |  1.6 s, 3524 mm |
| ub400 |  243 | 11.2 s | 243/243 | 0 | 9866 | 803 | 267.4 s, 9954 mm | 13.6 s, 12298 mm |

astar's seconds are its own (`astar route`), the judging apart. The same scene gives the same copper
every run.

## How it works

1. **Clearance field.** The board becomes a grid (0.1 mm by default). Each node of each layer holds its
   distance to the nearest copper and to the nearest copper of another net, so "may this net put a track of
   this width here" is two compares. Fixed copper (pads, holes, edge, keep-outs) and routed copper are kept
   apart, so lifting a route rebuilds only the blocks it touched.
   The grid is laid where the pads are (`route::grid_offset`): each way it is shifted, by less than a
   pitch, to where the pads' middle lines lie nearest its lines, a narrow pin counting for much more than
   a broad pad. A chip's pins then have their own grid line to run out on, and a via beside one stands
   in line with it.
2. **Fences** (topo's escapes). A pad too narrow for the grid gets an exact stub along its own centre line,
   checked against the true shapes, at its net's own width where that stands clear and else at the
   narrowest the net may be drawn. The lane in front of a fine-pitch row costs other nets a toll, and no
   foreign via may sit in its mouth.
   **A free side.** A pad with fences is left along its length because the next pin stands too near for
   a track off its centre line. The pin at a row's end has no next pin on its outer side, and what lies
   straight off that side is nearer across it than out by the pin's end and back round its corner. Such
   a pad has a node at that side too: the last node its copper has there, level with its centre, where
   the net's narrowest track is no wider than the pad and stands clear of what stays from the pad's
   centre to the second node outside the side: none between two pins of a fine row, one at the row's
   end, and nothing asks which pads stand beside. Nothing is laid or kept for a side, and no search of
   the rounds or the mending is given one: a way out by a pin's side runs where its neighbour's way out
   may have to. The last lay (below) searches with the sides open, since it keeps a way on no board
   but one as whole as it was. A track then leaves the node or meets it straight across the side, in
   line over those two nodes, and no other way: not along the pad's edge and not through the pad. The
   piece from the node to the pad's true centre is drawn with the track.
   **Ties** (`src/passes/ties.rs`), before the fences. Two pads of one part on one net that stand too
   near each other for anything to stand between are joined first, by one straight piece as wide as
   the net's track and no wider than the pin. A pin that points at a pad (a QFN's ground pin at its
   exposed pad, a pin at its tab), with less room between them than a via and its two clearances, or
   at any distance across its part when the pad is one that holds a via (an exposed pad, a tab): the
   piece runs from the pin's centre along the pin's own middle line and ends where its round end lies
   wholly inside the other pad, in its copper and not at its centre. Two pins side by side, level with
   each other, with less room between them than another net's narrowest track would need to pass: from
   centre to centre. A pin goes into the pad it points at before any pin is joined to its neighbour,
   and two pads that are one piece of copper already get no second piece: each of a row of ground pins
   beside an exposed pad goes straight in, and a corner pin, which points past the pad, is joined to
   the pin beside it. From then on the pads are one piece of copper, as pads joined by copper the board
   came with are (7): the net reaches them once and leaves them once, and on a net with a plane they
   go down by one via, the exposed pad's own where it has one. A piece that would not stand clear is
   not laid. `--skip ties` routes each pin as a pad of its own. `astar ties BOARD` prints the ties a
   board's pads ask for, one a line, and routes nothing.
   **Taps and near pads** are facts the scene gives (`taps`, `near`; `--taps PIN=PAD`, `--near
   PAD=TO`). A tapped pin's only copper is one run from its pad: it is in no tie, and where that run
   stands on the board the pin is done, with no via and no track of its own. A near pad is joined on
   its own layer, before the rest of its net, straight to the nearest copper that its pad `TO` stands
   on (a bypass capacitor into the tab its pin is tied to). A **bypass pair** (`--bypass CAP=PIN`) is a near
   pair whose pin, with what stands in its copper, goes on to the rest of its net from the capacitor's
   pad: the via to the net's pour stands at the capacitor.
   **In a pad** nothing is drawn past a track's entry: a track that runs into a pad of its net that
   holds a via ends where its round end lies wholly inside that pad's copper, and a piece wholly
   inside one is not drawn. **On a pin** narrower than its net's track, the track is no wider than
   the pin for as long as it stands on the pin.
3. **Exits** (`src/passes/exits.rs`), only where the run asks for it (`--with exits`). A run that does
   not ask leaves and reaches a pad as the search finds its way from where the pad is stood on: the
   nodes round its centre, or the ends of its fences (2). Asked for, a long pad is left, and reached,
   along its length and down its
   middle: toward the inside of its part or away from it. It is stood on in three places, its centre and
   the last node at each end of its middle line, and a track that starts or ends at an end runs on to the
   centre in the pad's own copper; a search is aimed at whichever of the three is nearest where it starts.
   A track comes in through an end along the middle, or onto an end at up to 45 degrees. It crosses the
   pad's side only straight, in line with the centre and already heading that way, and pays 0.3 mm of
   track for it: the end is taken where it is as good a way, and a net that lies straight off
   the side goes straight to it, between the part's pins too, not out of the pad's end and back. Inside
   the pad's copper a track runs down the middle or straight across, never slantwise or along an edge. Square pads,
   tabs that lie across their part and the two pads of a wide capacitor have no front to prefer. Style
   does not cost a net: a board that stays open with the style rules on (the price of crossing a pour
   in 10, a pair side by side, and this pass where it is asked for) is routed once more without them,
   and where this pass is on, first once more with a pad's side dear to cross (2 mm); each board is kept
   when fewer of its nets are open (the plan's note says so). Only where that can help: when a net is open for want of
   room among the others, and the run has time left. A board whose open pads are all shut in by the
   board itself (8, below) is routed once.
4. **Plane drops.** Every surface pad of a plane net gets a short track and a via of its own beside it.
   Ending on a via or a pad the net already has costs as much as a new via (`--share`, 1.5 mm of track),
   so a pad shares one only where that is nearer than the room for its own. An exposed pad (a big pad
   inside its part's ring of pins) takes its via inside itself, on a plane net and on any other.
5. **Pours.** A net's pour is a zone drawn on the board: on any layer, over the whole board or a
   region, several nets on one layer. `pcb pour BOARD --add NET LAYER [--rect X,Y,W,H]` draws one and
   `pcb via BOARD NET` drops a via to it beside each pad. astar reads the zones, routes into and
   across them (10) and wires nothing a pour joins. It draws no pour, gives no net a layer and holds
   no layer to one net; no width, class, pad count or name gives a net a pour. A net with no zone is
   wired as a net. A ground of three pads or more with no zone is refused before anything is routed
   (exit 2; the line names `pcb pour BOARD --add NET LAYER`); `--tracks NET` wires it as a net.
6. **Search.** Weighted A* over (layer, node): eight compass steps and a via, a price for turns, a bucket
   queue. One search per pad, from the pad to the net's tree.
   A net lays its class's via (its own, where the net says one; the board's, where neither does;
   never under the board's least via and hole). Where that does not fit, the smallest via the
   board's own rules allow is laid instead (never under 0.3 mm on a 0.15 mm hole), at a price; the
   plan gives every via its size. A net that keeps more than the board's clearance, or that a rule
   between net classes asks more of than its clearances keep, lays its own via only.
   A net keeps its width (`src/route/stub.rs`): its track is one width, the width asked, along its
   whole run, and is never narrowed in the middle of it. It may be narrower, down to the fab's
   narrowest track, only in a stub at a pad of its own:
   - where: in the pocket of the pad, the board that is too tight for the full width and is reached
     from the pad's own copper through such board alone (breaks of up to 0.3 mm bridged), no further
     than `--stub` (2.5 mm) from the pad. A pin between its neighbours and the way out of a pin field
     are pockets; a gap between two other parts is not, however near a pad it lies. A pad as wide as
     its net or wider, and a through-hole pad, has a pocket only where the full width has no way out
     of it from where its track starts: one the net can leave at its width, further than `--stub`, is
     left at its width, and the tight board beside it (behind a connector's peg, between it and its
     neighbours) is no pocket. A net that then finds no way has the pocket all the same;
   - how: the narrow stretch stands on the pad's copper at one end (or on a stub already there) and is
     one stretch: once at its width the net stays at it until it is in the pocket of the pad it ends on;
   - against what: the fixed board only (pads, holes, keep-outs, the edge, copper the board came with).
     A net is never narrowed to pass another net's routed copper; the nets negotiate at full width.
   A stub costs 4 mm of track to begin and four times the step along it, so a net takes one only where
   the way round is longer than that. It is as wide as there is room for: while the nets are finding
   their ways it is drawn at its narrowest, and once they have (9) it is widened to the most that is
   clear of what stands beside it, measured exactly, to a hundredth of a millimetre. Every stub is in
   the plan's notes (`stub`), and `astar check` holds the plan to the rule (`width`).
   A net that cannot pass at its width is not squeezed. It is left open, and where the board itself
   leaves no way to a pad the tightest place on the best way to it is named as a pinch, on stderr and
   in the plan's `pinches`: the net, the pad, the place, the layer, the width asked, the width that
   fits there, the room missing and the two things it lies between:
   `astar: pinch: SIG: its 0.3 mm track does not pass at (5.90, 4.00) on F.Cu, between pad W.1 and
   pad W.2, on the way to B.1: 0.2 mm fits there, 0.1 mm of room is missing`. That is a matter for the
   placement: move a part by the room missing, or give the net a width that fits.
7. **Negotiation.** The first pass may cross other nets at a price. Each round re-routes the nets that
   clash, with the price of a crossing and the wear of each contested node going up, until nothing clashes
   or the same nets have come up to route again for the seventh time (the same set every round, or two
   sets turn about: nets going round in a circle). A last strict pass takes off anything that still
   clashes.
   **Nets that give way** (`--slow NET[,NET]`, `Router::slow`). Which of two nets goes round is
   settled by what the way round costs each, and a net pays nothing for what it carries: an enable
   that is set once and stays stands in a clock's way as the clock stands in its. The nets named
   give way. Their own jobs stand after the other nets', so each is joined after them in the first
   pass and joined again after them in every round, round what the others have just laid; a way through the
   copper of a net that does not give way costs one of them `--yield` times the price (4; 1 to 100,
   checked whether or not a net is named), and a way through its copper costs the other that many
   times less. Between two nets that give way the price is as between two that do not, and where
   every net is named the route is as with none. The router reads no net's name: which nets they
   are is the design's to say. A net that gives way is owed its way all the same: where the routing
   leaves one open for want of room, and not every net gives way, the board is routed once more
   with the nets so left, and the other net of a pair one of them is in, giving way no longer
   (`Cfg::stand`, `route::drive`), before any style rule is left out. That board is kept when fewer
   of its nets are open, and the run's note then names the nets. Not under `--once`.
   What that is, exactly. The order is of the nets' own jobs (`make_net_jobs`), the ones that join
   a net's pads. What the first pass lays before those it lays as before, a named net's with the
   rest (`negotiate::run`): the stated bypass pairs (`--bypass`), then the pairs, then the stated
   near pairs (`--near`) of every other net, then the drops of the nets with a plane (`drops`). A
   round lays its jobs again in the order they were made (the drops, the bypass pairs, the nets);
   a job that comes up in a round with the job its track ended on (`lift`) is laid again at that
   round's end unless its turn is still to come, whichever net it is. A pair the route plans as a
   pair stands with the pairs, first of the nets, and keeps that place where the pair is given up
   in the run and its two nets are joined one by one (a pair with no room out of its pads is no
   pair from the start, `no_ports`, and its two nets stand as the nets they are); its two nets are
   named together or not at all, on every board and in every run (where they are laid as a pair
   their centre line gives way as they do). A net with a plane has no job of its own. The jobs
   that stand after every net's (a pour's drops, a warm pad's leg, the reliefs) stand after these
   too; in the rounds a leg is laid again at its own net's place. The price is asked node by node
   of the nearest routed copper there
   (`field::Cell::dn1`): where that is the net's own copper, and for a via by another net's hole or
   one that cuts another net's pour, it is `--rip`'s own. Neither price is over 4.0e6 before what
   the node has worn multiplies it (`solve::yield_prices`, `Router::wear`): in the rounds, where
   the price grows by `--pressure`, the dearer of the two stops there first (with the settings as
   they come, from about the twentieth round), and from there on the two draw together. What still
   clashes after the rounds is settled as before, the smaller net laid again whichever it is
   (`negotiate::run`), and so is the mending. In the first pass of a route begun from copper that
   stands, a pair's centre line and the nets the start is for (`laid_first`) pay nothing for any
   copper, named or not. The run's note (`gives way`) says which of the nets it was asked to route
   are named, by name in the board's order, how many they are, and the factor.
   **One tolerance** (`geom::SLACK`). KiCad's DRC lets a clearance be short by 0.5 um. astar lets its
   own be short by 0.4 um of that, the same in the grid's thresholds and in every exact check of a
   piece of track against what stands beside it, pads and routed copper alike (measured exactly, piece
   against shape). So a track as wide as its pad leaves a row of pads whose gap is the board's
   clearance exactly, which a fine-pitch part on a board at its fab's limits needs.
   **A step the grid is not sure of is measured** (`Router::t_low`, `route::exact::Tight`). The grid
   says how far the nearest copper is from a node, to a hundredth, and keeps an allowance for a step
   between two nodes that sags toward a corner. Beside a straight edge there is no sag: two tracks side
   by side at exactly the clearance are legal, and the grid alone would refuse them (it sent every other
   net of a 0.4 mm row round the back). So where a node is within that allowance of the limit, the
   search measures the step itself, piece against shape, against fixed and routed copper alike; clash
   noting and pull-tight ask the same question. Seven nets at 0.2 track and 0.2 clearance run side by
   side on a 0.4 pitch (`tests/scenes/lanes.json`).
   **True ends** (`src/route/ends.rs`). A path is drawn as it is laid, and its ends are drawn where the
   copper they join is, not at the grid node beside it: the end leg runs on the line through the pad's
   centre (out of a pin: on the pin's middle line), and the corner at its other end slides along the
   next leg to meet it, so both legs keep their headings. A leg that runs straight into a via or a track
   of its net ends in that copper, on its own line. Each piece moved off the grid is checked against the
   exact shapes; where it is not clear the end is laid as the grid found it, and the plan's notes count
   those.
   **Copper already there** (`src/route/old.rs`). The tracks and vias a board comes with stay where
   they are and are part of their nets. What they join is joined: pads and pieces that touch (as KiCad
   counts it: their copper overlaps on a layer both are on, so a track whose round end lies on a pad,
   a track that runs over one, two tracks that cross, and two pads that lie on each other with no track
   at all) are one island, and an island comes into its net's tree whole. Pads it joins get no track;
   the gate asks KiCad the same question of the same copper (`tests/touch_judge.py`). A new track may start anywhere on it and end anywhere
   on it, drawn to the old copper's own line. A piece no pad stands on is joined to its net like a pad
   (KiCad counts it open otherwise); one that cannot be is in the plan's notes (`loose`). On a plane
   net, a pad that old copper takes to a via in the plane needs no via, and pads joined by a track
   share one. So wiring laid first (the short runs of `pcb wire --near --easy`, a fanout, a stamped
   block) is kept and built on.
8. **Mending** (`src/route/mend.rs`). A net the rounds left open is laid through other nets' copper,
   what it went through is lifted and routed again round it, and one of those that then finds no way
   is laid the same way, two deep. The move is kept only when fewer pads are open after it; else the
   board is put back exactly as it was and the net is tried another way, up to three: the tries end
   with one that went through no net that was not kept off already, or when the time is out. First
   the straight way: the cheapest at the first day's price. A way through copper pays for every node
   of it, so this is a short way through what lies between the pads, and it leaves the most room to
   the nets still to be mended. Then the way a round would search: at the price the rounds ended on,
   which is higher the more rounds there were, so that it goes round more and through less; and
   where that finds no way, at the first day's price. Last, that way again, keeping off the nets it
   went through: the room a net needs is sometimes held by a net nobody has clashed with (a rail
   that ran along the front of a row of pads). Where the rounds ended on a price no higher than the
   first day's (no round after the first pass, or `--pressure` 1 or less) the second search would
   go round no more than the first: the first try's nets are kept off at once, and each try keeps
   off what the tries before it went through.
   A net left open says why (`src/route/solve.rs`). When the searches for a pad find no way, a flood
   from the pad over every node a track of the net may stand on as far as what stays goes (pads, edges,
   keep-outs, fences, copper the board came with) asks the board whether it leaves one at all. Where
   it leaves none, the pad is shut in by the board itself: it is not tried again, in the rounds or
   here, and the run says `the board itself leaves no way to U1.2`, which is a matter for the placement
   or the rules, and names what stopped the flood, nearest the pad first (`src/route/wall.rs`): `U1.2
   is shut in by pad U1.3 (SCK) and a keep-out`. Else it says no way was found among the other nets,
   and whose copper is in the way: last of all, each net still open is laid once more, free to run
   through other nets' copper, the nets it runs through are noted with the place, and the board is
   put back as it was (`Router::blame`): `the nearest way runs through NRST at (24.10, 18.30)`.
9. **Redrawing** (`src/route/redraw.rs`). How a path is drawn depends on what stood beside it when it
   was laid: a stub at its narrowest, an end laid as found, a whole path kept as the search found it because
   it ran through another net's copper (wiggles and all). That is often copper since lifted. So once
   the rounds are over, before the mending and again after it, every net drawn with such a concession
   is pulled tight and drawn again from its paths, against the board as it stands; the joints of its
   tree stay where they are. After the mending that is done for every net: a track that stepped aside
   for a neighbour which was then routed another way is drawn straight again. The new drawing is kept only when it is clear
   of what has been laid since; else the net keeps the drawing it had.

   **The last lay** (`src/route/last.rs`, the pass `last`). A net laid in a round was laid round copper
   that has since moved, and once the clashes are settled nothing searches for it again. So when every
   net has its way and is drawn, each net's job is lifted and routed once more on the board as it
   stands, by the search at weight 1 (whatever `--weight` is), touching nothing; the job whose
   copper costs most over its net's straight way is asked first (the shortest tree over its pads, each
   stretch as long as a track on 45-degree lines runs it). The new way is kept where it costs less,
   its track and each via at `--via`, and leaves the board as whole as it was; a way that takes up
   copper the board came with is not kept. Else the job goes back as it was. A job that takes a
   better way leaves copper behind, and that is room a job asked before it did not have. So when
   every job has been asked, the jobs are gone through once more, in that order as it then stands,
   and each is asked again, but for a job since whose asking no way has been kept: the board is as
   it was when it was asked, and the search would lay what it laid. Asked again, a job keeps its
   new way only where the track is also no longer: a via saved pays for longer track the first
   time a job is asked, and not the second. Once more and no further: a
   job that only a way kept in the second going could help is not asked a third time (`-v` says
   how many were asked again, and how many of those took a better way). When the jobs have
   been asked, the pours are: where the ways kept have parted a pour that was whole when the pass
   began, they all go back and the jobs are asked a second time, each way now asked of the pours
   as it is laid, so the way that parts one is not kept and the others are (`-v` says the jobs
   were asked twice). Where a job took a better way, every net is then pulled tight and drawn once
   more; that drawing is not asked of the pours, and a net it leaves leaning on fill that is gone
   is laid again in the step after. Asked are the nets' own jobs with copper this run laid and
   every pad joined: not a pad's drop, a stated bypass pair, a relief, copper the board came with,
   a locked job, a net of a pair or a net with a guide. A board with a net open for want of room
   is left as it is. Every job the pass routes, the job asked and what leans on it, is one more
   routing in the plan's `summary.routings` and in the line a move prints. A move runs the pass
   too, on the nets it laid again whole: copper that stands is not asked, and `--skip last`
   gives the move without it.
   The pass searches with the free sides of the pads with fences open (item 2, a free side), and
   no other search does: a pin at a row's end whose track went out by its end and back round its
   corner is laid straight across its side where the search finds that way and it costs less.
10. **Pours** (`src/route/fill.rs`). A net the board pours copper for leans on that copper: astar works out
   where KiCad will fill the pour round the copper that stands, which pads the fill joins (solid, or
   through the spokes of a thermal relief as KiCad builds them), and lays track only for what is left; a
   track may end anywhere in the fill. Where other nets later cut the fill, the net is routed again. A
   relief left with too few spokes gets a short track of its own from the pad into the fill, which is
   what KiCad's DRC asks for.
   A pour is copper to go down into, as a plane is: the net's tree starts in the pour's largest piece,
   so each pad reaches the pour the shortest way it can (a stub and a via when the pour is on the other
   side) and no pad is first wired to another across it.
   **Crossing** (`src/passes/cross.rs`). A pour is copper someone meant to be there: a ground under the
   signals, a wide path for a current. A step across another net's pour costs twice a step beside it
   (`--cross`), so a track cuts a pour where the way round is dearer and no further than it must. Where
   every layer is poured nothing is charged: there no layer is the better one to cross on.
   **The board is the declaration.** A zone drawn for a net is its pour; a zone over half an inner
   layer or more makes that layer the net's plane, closed to tracks, and every pad of the net goes a
   via down (a net has one plane: of two such layers, the one it shares with the fewest pours of
   other nets). A pour on an outer layer, or over a region of an inner one, leaves the layer open to
   tracks and the net leans on the fill. A plane meets its net's through-hole pins by its zone's
   reliefs: where other nets' pins or vias leave such a pin fewer than two spokes, it gets short
   tracks of its own on the plane's layer, as a pad in a pour does (9). `--tracks GND` wires a ground
   the board draws no pour for as any net is, and the notes say so (`ground`).

## What it does not do yet

The plan to close these, and the rest of the distance to KRT, is in `plan/` (start at `plan/README.md`).

- Vias are not shared by plan: every pad of a plane net gets a via of its own, though the ground's outer
  pours would let far fewer do (`--share` only prices a drop that ends on a via already there). A way
  to say which pads share one is not there.
- A two-layer board gets its ground poured on one side, not both. On both, a chip's ground pin beside
  its exposed pad is left one spoke (its spoke and the pad's meet head on, which astar's picture of
  the fill does not show), and KiCad faults it (`starved_thermal`).
- Other nets' tracks are not kept off a relief's spokes by any price; a relief left one spoke gets a
  track of its own only where a straight one from the pad reaches fill.
- Copper already on the board is never lifted: a net whose old copper is in another's way is not
  routed again. The fill a zone was last given is not read; astar works the fill out itself (10).
- A differential pair runs side by side on one layer only, and its halves are not length-matched; a
  match group and an impedance target are carried and not used.
- A clearance asked on one layer only is kept everywhere (a net keeps the most its class asks on any
  layer, the board the most any layer asks): legal, and more room than the rule asks. A clearance
  between two classes is kept between the nets of the two classes only, and on every layer: between
  two nets `astar route` keeps the largest of their own clearances and what the rule between their
  classes asks, the rule `astar check` holds between the two (`docs/scene.md`): its tracks and vias,
  the fill it works out for a pour, a pair laid side by side (its centre line from other nets'
  copper, and its two halves from each other, at their pads as along the run, where the rule is
  between the pair's own classes), and `astar move` when it lays a net again. Where the check
  follows KiCad to less (a rule between classes that asks less than a class does; a layer's own
  clearance, which takes the rule's place on that layer) the route keeps the larger, and `-v` says so
  for a rule that asks less than the nets of its classes keep (`rule:`). A track width for one layer
  is not used.
- A custom rule that closes the courtyards of parts, or named areas of the board, to the tracks and
  vias of one class (`(constraint disallow track via)`, in the two forms `docs/parity.md` gives) is
  kept: inside a named part's courtyard a run lays no track of the class's nets on the rule's layer
  and no via of theirs, but for the nets the rule lets in, and a move does not stand a net's copper
  there again: the net comes up and is laid outside. The area is the courtyard as drawn, and copper
  stays wholly out of it. It is where its part stands, after a move as before. A named part that is
  not on the board, or draws no courtyard on its own side, has nothing copper can be in, in KiCad as
  here: the run says so by the rule's name and the part (`astar: NOT HELD TO:`) and exits 5.
  A named area (`A.intersectsArea('NAME')`) is every zone of that name as it is drawn, on the copper
  layers it is drawn on: the board's zones and those a footprint carries, a rule area (one that by
  itself keeps nothing out, too) or a pour. A run lays no track of the class's nets in it on those
  layers and no via of theirs, since a via passes every layer. It is the board's: it stays where it
  is drawn when a part moves, and a zone a footprint carries goes with its part. A name is a zone's
  with regard to case, as KiCad matches it. A name that no zone on a copper layer has keeps nothing
  out, in KiCad as here: the run says so by the rule's name and the name (`astar: NOT HELD TO:`) and
  exits 5. A rule area that keeps out neither tracks, vias nor pours is not in the
  scene unless such a rule names it; the run says how many there are that none names.
  The rule is read once, into the scene, and
  `astar check` judges the plan's copper against the scene's areas by its own geometry, as against a
  keep-out. A pad of the class that lies in such an area, of a net the rule does not let in, is
  left open, and the run names the rule and the part or the zone.
  Copper the board came with that lies in such an area and that the run does not move stays, and is
  said: `astar: IN AN AREA: ...` with how many pieces (tracks and vias; a footprint's drawing in
  copper is neither; a track is in an area on a layer of the area, a via where it passes one), of
  which nets, in which areas (an area by its name: a courtyard drawn as two outlines is one, and so
  are two zones of one name), and the first piece's net, place, layer and area, and the run ends 5 with the
  board written (`astar route`, `astar move`, `astar scoot`, `astar free`). `astar free` says it of
  the board it writes whichever way that board came to be so, with nothing lifted too; where a pad
  stays open the line stands beside its 1, and of a board it does not write it says nothing. A
  route moves no copper the board came with. A move lays again a net whose copper
  it finds there where it can lay the net again whole and the run states no tap, near pair or bypass
  pair on it; a net with one of those, with a pour, a plane, locked copper or a via that is not
  through, and a net outside `--nets`, keeps its copper, but for the copper from one pad down to
  its net's plane or pour, which stands as that pad's own: lying in an area it is not stood again,
  and the pad is routed down outside. `astar move --again NET` lays a net again
  outside the areas, or says why it does not. On the 4x4's route input routed with no such rule, a
  route with the rules beside it says 48 pieces of 9 nets, where KiCad's DRC counts 48; a move by
  nothing leaves 5 pieces, of one net with a stated pair; `--again` on that net leaves none.
  `astar check` judges the plan's copper only, so it says nothing of that copper.
  A net an area keeps out takes no via smaller than its own anywhere on the board. A net whose
  clearance is above the board's keeps the difference from the area, as from any keep-out. On the
  4x4's route input the route held 1,391 MB at its most with the courtyards of 197 parts closed to a
  class, 1,042 MB with none. Any other `disallow` is not read, and the run says so.
- A board's custom rules (`.kicad_dru`) are not read as KiCad reads them in these cases. "The run
  says so" is a note, or exit 5 where the rule may ask more than is kept.
  - A condition that names `A` or `B` twice (`A.NetClass == 'X' && A.NetClass == 'Y'`) is not read,
    and the run says so. In KiCad it is a rule for a net in both classes, against anything.
  - Class names are compared exactly. KiCad compares them without case and takes wildcards. A rule
    that names a class by another case or by a wildcard is not read, and the run says so.
  - A net with a class is not counted as in `Default`. KiCad counts it there as well where its classes
    leave a value unset, so a rule that names `Default` holds for such a net in KiCad and not here.
  - A clearance between classes that names a layer (`(layer F.Cu)`, or `inner` or `outer`) is not
    read, and the run says so. KiCad holds it on those layers.
  - A layer named by a wildcard (`(layer "In?.Cu")`) is not read, in any rule, and the run says so.
    KiCad takes the wildcard.
  - `(severity ignore)` is not read: the rule is taken as one that holds, and nothing says so. In
    KiCad nothing is tested where an ignored rule is the last that matches.
  - A clearance for pours alone (every way to match the rule names a zone) is the most any such rule
    asks, whatever its place in the file. KiCad holds the last of them that matches.
  - A pad's own clearance is asked beside the rule, the larger of the two. In KiCad a pad's own
    clearance replaces the rule, larger or smaller (down to the board's minimum).
- A net is as wide as its class says. A net that is power by its name and no wider than a signal is
  named (`astar: thin: ...`); nothing widens it but a net class.
- The tuning is for the 0.1 mm grid, the only one judged by DRC. By its own count: at 0.05 mm dock lands
  27 of 28 and ub400 takes 14 s; at 0.2 mm ub400 takes 1.3 s but dock and ccb leave fine-pitch pins open.
- The same five boards on two layers with no planes (ground as track), by its own count: four land
  whole in under a second, ub400 lands 242 of 243 in 21 s.

## Files

    src/main.rs      the command line                    src/route/     the router: the run (drive), jobs,
    src/lib.rs       the library: astar::route(scene,                   negotiation, laying and lifting
                     &cfg), Scene, Cfg, Routed, Error                   copper, old copper, the exact index
    src/scene/       the scene: types, the readers of    src/passes/    the pass hook and one file a planning
                     1.1 and 2, the validator                           pass: fences, exits, cross, drops
    src/geom.rs      shapes and distances                src/finish/    pull tight; corners into arcs
    src/field/       the clearance field, copper kinds   src/report/    notes, counts, open nets, the plan
    src/search/      the A*, its queue, the cost hook    examples/      a scene routed through the library
    src/json.rs      a small JSON reader and writer      docs/          scene.md (scene 2), hooks.md (the five
    bench/           the bench adapter; a board writer                  hooks, errors and exit codes)
                     for machines without braid-field    tests/         same.sh and golden/ (the bench five's
                     (BENCH_FIELD_PY=bench/shim)                        copper), scene.rs, lib.rs, cli.rs,
                                                                        fuzz.rs, scenes/ (the fixtures)

## Licence

Apache-2.0 (`LICENSE`, `NOTICE`).
