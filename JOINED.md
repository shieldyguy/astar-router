# Joined pins: what the router takes a net's terminals to be

Branch `joined-pins` (worktree `~/astar-joined`), from main 7dd8d43. Written 2026-12-21.
Board: the 4x4 interface, four-layer, `interface/build/pcb/four-layer` (v10 the board looked at,
`router/b0` bare, `router/fresh` today's route of it). Runs and pictures of this work:
`interface/build/pcb/four-layer/joined/`.

## The picture, and which pins it is

The picture is U24's top left corner in KiCad's frame: pins 37, 38, 39 (+3V3, mode pins strapped
high), with 35 and 36 (GND) round the corner. "Pins 1 to 3" in the brief are these, counted from the
corner. On v10:

    U24.37 -> via (61.847, 31.250)     0.203 wide, 0.73 mm
    U24.38 -> the same via             0.203 wide, 0.88 mm, slantwise from the pad
    U24.38 - U24.39                    the tie, 0.28 wide
    U24.39 -> via (61.247, 32.250)     0.203 wide, 1.33 mm
    U24.41, 42, 44, 45, 21, 22: a stub and a via each, tied in twos as well
    U24.1, 12, 35, 36 (GND, tied into the exposed pad, which has four vias): a stub and a via each

Every tied group of U24 on v10 has two exits or more (5 of 5 +3V3 groups; the ground group 4).

## Where that copper came from: three models of a terminal, none of them the conductor

1. **pcb's own via step (tools, Python), a via a pad.** The stubs at 0.203 mm to vias at 61.847 and
   61.247 are not the router's. They were laid by `pcb astar`'s old order on 20 Dec
   (`four-layer/r2/interface.astar-3.kicad_pcb`, 12:40, is the first board that has them;
   `interface.astar-via.log` names U24's pads one at a time: `REFUSED U24.31: no room for a +3V3
   via`). That step is `pcb via`: "a via to its pour beside each surface pad that no copper serves
   yet". It ran before astar, so before any tie, and its unit is the pad. astar then tied what was
   still apart (38-39; 37 and 38 were one island already, through the shared via) and kept the rest
   as copper the board came with. Since tools b628c75b / 41d7c36c (21 Dec) the step runs only under
   `--lay-first`; by default astar lays every via to a pour. So this exact copper is not what
   today's default order draws, but the step is still in the tool, a pad at a time.

2. **The router's plane drops: a job a pad, and old copper that is down is not the plane.**
   `passes/drops.rs::plan` makes one DROP job a surface pad of a plane net. A tied group is known
   (`route/old.rs`: ties are laid as old copper, `passes/ties.rs` l.151-162, and `Old::isles`
   holds the islands), but only as a filter on jobs: a pad whose island reaches the plane's layer
   gets no job (`old_reaches_plane`), and a pad whose island mate's drop stands is done with it
   (`route_drop` l.62-74). What is missing is the other half: for every other pad of the net that
   island is not somewhere to end. A drop's goals are a new via, a via laid in this run
   (`net_vias`), a through-hole pad (`net_tht`) and a surface pad that had a drop job of its own
   in this run (`own_pads`, l.96-112). An exposed pad with its thermal vias, the pins tied into it,
   a via the board came with: none of these is in any of the three lists. And a group leaves from
   the pad whose job comes first, not from the best place on it (`sources`, l.81-86: that pad's
   nodes and the tie's, not its mates').
   On `router/fresh` that is U24.24, a ground corner pin that points past the exposed pad: its drop
   enters the exposed pad at its corner, runs 4.8 mm down the pad's own copper along x = 68.3,
   leaves at the far corner and ends on a via at (70.3, 37.5) that another pad's drop laid, 8 mm of
   track for a pin 0.2 mm from copper that is in the plane by four vias.

3. **The router's pour nets (the rails on the closed layer): a tree of pads, a via at 5 mm.**
   With `--closed In2.Cu` the rails poured on In2 are not plane nets. They are routed by
   `route/net.rs::route_tree`: the tree starts as the fill, and each pad (with its island: `take`,
   l.399-480) is joined to "the tree", which is the fill and every pad, track and via joined so
   far. Ending on any of that costs nothing; a via down into the fill costs `via_mm`, 5 mm of
   track. So a group whose neighbour is nearer than about 5 mm of track is wired to the neighbour,
   and the neighbour gets a second exit. On `router/fresh`: U24.44/45 -> a T on the track of
   41/42 -> round U24.40's end into U24.39; 37/38/39 has its via at 37 and that track at 39;
   31..34 is entered at 34 from B.Cu and left at 31 to B.Cu on to 21/22/23. The command's text
   says "a pad of a poured net goes down to its pour by a via, as to a plane"; the plane's prices
   (`plane_via_mm` 1.5, `share_mm` 1.5: its own via unless another's is nearer) are not the ones
   used.

Common to the three: the unit that gets copper is a pad (1, 2) or whatever is cheapest to reach
(3). A conductor, pads joined by ties, by copper the board came with or by lying on each other, is
one terminal: it leaves once, from the best place on it; when it is down every pad of it is down;
and from then on it is the plane, or the pour, for the rest of its net.

## What the meta-analysis versions do

Their boards do not show it, and the owner's belief is right as far as the boards go: on all eleven
routed boards in `meta/attempts/*/boards` every +3V3 group of U24 has one exit, a straight stub of
0.7 to 1.0 mm out of the first pin to one via (37 -> via at (61.6..61.7, 31.25), and so on), and
the ground group none or one.

But it is not their code. The same is true of their baselines, the boards routed by the router as
it was (5015918) with the tools as they were: `attempts/3/boards/interface-routed-by-main.zip` and
`attempts/4/boards/interface.today.kicad_pcb` have one exit a group too. None of the four changed
how a terminal is modelled: attempt 1 touches `drops.rs` and `old.rs` for ports and legs only
(`isle_sources`), attempt 3 adds a corner tie to `ties.rs` (two pins round a corner within 0.8 mm
joined by an L) and one neck, attempt 2's "ties first, then one via a group" is the base's rule.
What differs is the board: theirs is the six-layer one, where +3V3 has a plane, so its pads are
plane drops (model 2 with the tie rule: one via a group, a share at 1.5 mm). Ours is the four-layer
one with the rails as region pours on a layer closed by `--closed`, which is model 3, and v10's
copper at U24 predates even that (model 1). So this is a regression against the meta results on
the board, caused by the move to four layers and the closed layer meeting a model that was only
right for planes; the reference versions would draw the same on this board.

## The fix (this branch)

In the router's model, in three places, one idea: the terminal is the conductor.

- A drop leaves from the best place on its conductor: every pad of the island is a source.
- A conductor that is down is the plane for the rest of its net: its pads' copper and the vias the
  board came with are places a drop may end, at the price of sharing. An exposed pad is entered
  anywhere on its rim, not at its centre.
- A net poured on a layer its pads must go down to by a via is priced as a plane is: the via into
  its fill costs what a plane drop's does, and ending on other copper of the net costs what
  sharing does.

Numbers and pictures: see the end of this file once the runs are in.
