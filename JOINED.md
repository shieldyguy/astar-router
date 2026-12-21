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

## What the runs showed (21 Dec)

The bare board (`four-layer/router/b0`) through `pcb astar BOARD --closed In2.Cu --tracks ...`,
`$ASTAR` naming the binary; each run in a scratch copy of the design, the board, plan and log copied
to `interface/build/pcb/four-layer/joined/{main,new,lanes}`. `main` reproduces `router/fresh` exactly.

| | main 7dd8d43 | joined-pins ccad593 | joined-pins-lanes ea42036 |
|---|---|---|---|
| nets joined | 341 of 345 | 341 of 345 | 341 of 345 |
| nets open | DAC_RSTN, DAC_SDIN18, GND, LINEOUT_VCPFN | the same four | the same four |
| astar seconds | 24.3 (4.5 kept, 19.5 on boards not kept) | 11.2, routed once | 32.3 (10.0 kept, 22.0 not kept) |
| whole verb, wall | 83.6 s | 68.4 s | 93.1 s |
| style rules (exits, cross, pairs) | left out | kept | left out |
| track, vias (astar's count) | 8065.6 mm, 897 | 8011.0 mm, 878 | 8143.0 mm, 899 |
| KiCad unrouted | 7 | 7 | 7 |
| KiCad errors besides (34 via-in-paste, 10 via-in-pad) | 44 | 44 | 44 |
| KiCad warnings | 257 | 251 | 259 |
| pcb odd: wrong-way | 30 | 45 | 33 |
| curl | 7 | 16 | 18 |
| detour | 17 | 21 | 19 |
| jog | 94 | 132 | 95 |
| covers / bead / sharp | 7 / 4 / 5 | 7 / 5 / 6 | 7 / 4 / 6 |
| twice / loop / dead-end | 17 / 10 / 1 | 20 / 11 / 1 | 18 / 11 / 1 |

Read with care: the odd counts of joined-pins are higher than main's because it keeps the style rules,
and on this board the style rules make more odd copper, not less. Main's own first board (`--once`, the
rules on, 340 of 345): wrong-way 46, curl 16, detour 25, jog 136, twice 31. Against that, like for like,
joined-pins is 45 / 16 / 21 / 132 / 20.

What the fix does and does not do, by the pictures in `four-layer/joined/pics`:

- Done: the ground half. `main-u24.png` against `new-u24.png`: U24.24 no longer runs 4.8 mm down the
  exposed pad to a via beyond the far corner; it ends in the pad's corner after 0.2 mm. U26.30, a
  ground corner pin on the bottom side, had a stub out to a via of its own and now goes into the
  exposed pad's corner (`main-u26.png`, `new-u26.png`); U34 shows the same in its copper list
  (`main-u34.png`, `new-u34.png`, drawn, not studied).
- Not done: the +3V3 groups at U24's top left. On joined-pins they are wired as on main (37..39 a via
  at 37 and a track at 39; 31..34 two pieces). The pricing is in and is not enough.

Why the pricing is not enough (found after the first build, with evidence):

1. A rail group's own via stands in a shared mouth. Every fenced pin holds a lane and a mouth
   (`passes/fences.rs`), a ground pin that is tied to the exposed pad and never leaves included. The
   ground class's mouth is 0.756 mm, the pins 0.5 mm apart, so every via site in front of a rail group
   is also in a ground pin's mouth and costs `mouth_mm`, 6 mm. Verbose log: U24.41 costs 4360 on
   joined-pins (wired to its neighbour) and 2834 with the ground mouths gone.
2. With the mouths gone (the lanes branch) the groups are still wired to each other
   (`lanes-u24.png`, `lanes-once-u24.png`): one wide trunk down the left side with one via for three
   groups, and on round the corner to 31..34. In the tree model every track of the net is an end;
   at equal price the nearest end wins, and a neighbour's track is nearer than a site for a 0.81 mm
   via. A plane drop can end only on a pad or a via, never on a track: that is why the six-layer
   boards have a via a group (via at (61.6, 31.2), (61.6, 33.4), (61.6, 34.8) on `3-version-2`).
3. The lanes branch also shows what the ground mouths were doing for their neighbours: without them
   +3V3 takes the room in front of U48.19 and I2C_SCL is open for room on the first board.

What would finish it: a net with fill to go down into is routed conductor by conductor as the drops
are, each tied group one job that ends in the fill by a via of its own, or on a via or pad of the net
at the price of sharing, never on a track; what is not over its fill is then wired to those. That is
the drop model given to a region pour. It is written now: the section after this one.

Gate (as it stood after the first round; the next section has it as it stands now): `./gate.sh --light`
failed in two places, neither repaired then. `tests/style.rs`
`a_tapped_pin_a_near_pad_a_lone_pin_and_a_wide_net_on_thin_pins` asserts that a lone ground corner pin
gets a straight piece to a via of its own; it now runs an L of 1.3 mm inside the ring to the corner pin
beside it, which is down. `tests/same.sh`: g474's copper differs from the golden in six nets (+3V3, GND,
SAI_FS, SAI_MCLK, SAI_SDA, SAI_SDB), 41 of 41 joined and `astar check` clean; not reviewed, the golden
not recorded again. The full gate was not run.

## Conductor by conductor (21 Dec, second round)

A net that has fill to go down into (a rail pour on any layer, closed or not) is routed as the drops
of a plane are, conductor by conductor. In `route/net.rs::route_tree`, `search/mod.rs`, `passes/fences.rs`:

- A conductor of such a net ends in the fill by a via of its own, or on a pad or a via of the net at
  the price of sharing. It never ends on a track of the net: `Grown.stand` holds the nodes of the
  tree that are a pad's or a via's, and those and the fill are the only ends.
- A piece of the net's fill that the tree has not reached is joined to it when the next pad to route
  stands over that piece: one way from the piece's fill to the tree's fill, pads or vias. Before this
  such a piece was never a place to go down into: +3V3's region under U24 on In2.Cu was not, which is
  why its pads were wired by tracks. A piece that finds no way stays out and its pads are wired as
  pads without fill are.
- A via up out of the fill a way starts in costs what a via down into fill does; a via the net has
  already is shared at the price of sharing.
- A pad whose copper is in its net's plane already holds no lane and no mouth. This is the one piece
  of the lanes experiment the model needs: without it a rail group's own via stands in a ground pin's
  mouth and costs 6 mm.

Tried on the way and dropped: joining every piece of fill before any pad is routed. The 16 mm link
took room first; DAC_SDIN18 lost a second connection (8 unrouted), a signal via landed in SW4.7's
outline (45 errors) and the board was routed three times (24.4 s).

The bare board, the same command, the run in `four-layer/joined/conductor`:

| | main 7dd8d43 | conductor |
|---|---|---|
| nets joined | 341 of 345 | 341 of 345 |
| nets open | DAC_RSTN, DAC_SDIN18, GND, LINEOUT_VCPFN | the same four |
| astar seconds | 24.3 (4.5 kept, 19.5 on boards not kept) | 8.1, routed once |
| whole verb, wall | 83.6 s | 65.0 s |
| style rules (exits, cross, pairs) | left out | kept |
| track, vias (astar's count) | 8065.6 mm, 897 | 8082.3 mm, 914 |
| KiCad unrouted | 7 | 7 |
| KiCad errors besides (34 via-in-paste, 10 via-in-pad) | 44 | 44 |
| KiCad warnings | 257 | 252 |
| pcb odd: wrong-way | 30 | 54 |
| curl | 7 | 17 |
| detour | 17 | 27 |
| jog | 94 | 135 |
| covers / bead / sharp | 7 / 4 / 5 | 7 / 6 / 8 |
| twice / loop / dead-end | 17 / 10 / 1 | 30 / 10 / 1 |

The odd counts were not chased in this round. Like for like they stand against main's first board
(the style rules on, 340 of 345): wrong-way 46, curl 16, detour 25, jog 136, twice 31.

U24's +3V3 groups (`pics/conductor-u24.png`, the bottom side `conductor-u24-bottom.png`; main is
`main-u24.png`): each is one bar with one piece leaving it.

| group | main | conductor |
|---|---|---|
| 37 38 39 | a via at 37 and a track at 39 | from 37 to a via at the corner, (62.7, 30.5), 0.8 mm from the pin |
| 41 42 | a wide track off to the left, where 39's and 44's go too | from 41 to a via of its own, (61.2, 33.3), 1.4 mm |
| 44 45 | a track off to the left | from 44 to a via of its own, (61.2, 34.8), 1.4 mm |
| 21 22 23 | one piece from 23 to a via | from 23 to a via of its own, (70.8, 31.8), 1.4 mm |
| 31 32 33 34 | two pieces, a via each | one piece from 33, about 3 mm round 34 to 36, to the corner via of 37..39 |

31..34 has no via of its own. The +3V3 fill on In2.Cu ends at y = 30.3, the outer ends of the top
row's pads, so there is none in front of that row; the nearest is at the corner, and the via standing
there is shared at the price of sharing. That is the pour's outline on this board, not the model.
U24.16, a signal, runs past its pad's inner end on both boards (straight on main, a small hook here).

Board-wide, tied groups carrying more than one piece of copper (`allgroups.py`, a count of pieces that
touch a group's pads, not of exits): main 13, conductor 17. Main's three rail ones are U24's (ground,
37..39, 31..34) and are gone. Of the 17: 13 are on signal nets (8 diode pairs, 5 resistor networks;
10 on main, whose board is the one without the style rules); U26's and U34's exposed pads, where the
piece is the corner ground pin coming into the pad; U6's -5VA pair, one exit drawn as an L whose
corner is on the pad; U32's -5VA pair, its own exit from pin 9 and a second conductor of the net ending
on pin 4, which the model allows. The four were read from their copper lists, not from pictures.

Gate, `./gate.sh --light`:

- `tests/style.rs`, the lone ground corner pin (U.13 of `tie_rules.json`). The test said: one straight
  piece to a via of its own. Under the one-conductor model that is wrong: the pin is a conductor of one
  pad, ground that is down is a millimetre off (the corner pin of the row round the corner, tied to its
  neighbour and through it to the exposed pad and its four vias), and a conductor ends on a pad of its
  net that is down where that is nearer than a via of its own. It now leaves once, ends on that pad
  and gets no via. The test states that; the 12 style tests pass.
- `tests/same.sh`, g474: six nets differ from the golden, all from one change. U4's exposed-pad ground
  group (five pads) has one way down on both; main took it from the right-row pin (12.41, 20.45) by a
  1.44 mm stub to a via at (13.85, 20.46), in front of the SAI pins; the group's best exit is the
  top-row pin (11.25, 17.79), 1.23 mm straight up to a via. Net by net:
  GND better (0.21 mm less, the same 38 vias, the via out of the signals' way);
  +3V3 better (its piece along y = 19.95 is one straight segment, was five round that via);
  SAI_MCLK better (pin to via 1.24 mm straight, was 1.58 mm in three; 10.45 against 10.52 mm);
  SAI_SDA better (1.58 mm in three, was 1.91 in five; 17.82 against 17.84);
  SAI_SDB better (1.78 mm in three, was 2.01 in five; 21.26 against 21.32);
  SAI_FS worse: 26.99 against 26.77 mm. With SAI_SDB's via 0.2 mm nearer the part its B.Cu run fits
  along y = 22.86 and comes up beside its pin's line, at (10.75, 23.46), and the F.Cu piece from that
  via crosses its own pad, runs up it to 0.15 mm past the inner end and comes back to the centre:
  2.29 mm where main has 1.25 mm straight from a via on the pin's line. It is the search with the
  fences on (it is there with exits, cross, tight or arcs left out, and gone with fences left out);
  why the outer end of the pad is not taken was not found.
  The golden is not recorded again: one of the six is worse, and recording would hide it.
  (Third round, below: the cause was found and fixed, and the goldens were then recorded again.)

Not verified: one board; the full gate not run; U26, U34 and U48 not drawn on this build.

## Pad entry, the shape rules, tests (21 Dec, third round)

After the independent review (merge after named fixes). Commits 193cb6f, fed55f1, 846cfb7.

### A track meets a fenced pad at an end, on its axis (193cb6f)

The fault: the search reached a pad's inner access node by running through the pad, overshot and came
back. Main draws it too (U24.16, MCLK_ADC). Three causes, each fixed in the model:

1. The aim. `route_tree` aimed the search at the tree node nearest the start in a straight line. For
   a pin on the far side of its part that is the end of the fence toward the part, behind the pad; at
   twice the weight the search never opened the outer end (seen with a probe on SAI_FS: the outer node
   a target and never reached, the goal the inner node). The aim is now the stretch between the pad's
   access nodes (`src/route/net.rs`, where the Ask's box is built). Since f772646 only where the end
   toward the part is the nearer: the fourth round, below.
2. The pad's own copper. It cost a quarter a step and carried none of the long-pad rules (`exits`
   skipped a fenced pad), so the cheapest way to the inner end was through the pad. The copper of a pad
   that has fences, the pad's own and each fence's as far as its end node, is now stepped onto from a
   start or as an end and nothing runs through it (`Costs::fenced`, built in `passes/fences.rs`, kept
   in `search/mod.rs`).
3. U24.16 has no fence away from its part: its centre line in front of the pad is too near pin 17's
   bypass track, so its only access node was the inner end. A pad whose outward fence did not fit has
   its outer end stood on as a long pad's end is (first in `passes/exits.rs`; in `passes/fences.rs`
   since f772646). Only such pads: doing it for every pad with one fence lost a net on dock.

By router output, the copper lists of the two pins:

- U24.16 (pad centre 69.427, 35.25). Main: along y = 35.3 through the pad to (68.9, 35.3), (68.9,
  35.25) and back to the centre. 31c9030: the same with a 0.18 mm hook. Now: via (70.5, 35.5),
  (70.4, 35.4), (70.159, 35.3), (69.8, 35.3), (69.75, 35.25), the centre. Nothing past the inner end.
  Pictures `joined/pics/main-u24-16.png`, `conductor-u24-16.png`, `entry-u24-16.png`.
- g474, SAI_FS at U4.7 (pad centre 11.25, 22.607). 31c9030: via (10.75, 23.46), (11.35, 22.86), up
  through the pad to (11.35, 22.06), (11.25, 22.06), back to the centre. Now: via (10.95, 23.762),
  (11.1, 23.612), (11.25, 23.25), the centre; 25.58 mm against main's 26.77.

The limit this round left (with the exits pass out, a pad whose outward fence did not fit was met at
its inner end alone, the outer node being made in `passes/exits.rs`) is gone since f772646: the node
is made in `passes/fences.rs`.

### Goldens recorded again (fed55f1), each differing net against main 7dd8d43

Length plus 5 mm a via, bends where level. dock: MCU_USB_DM_C better (9.32 to 7.80 mm); the other 27
the same copper. g474, 20 nets differ: 12 better (DAC_R, I2C_SDA, LINK_RX, LINK_TX, Net-(J1-CC2),
Net-(U4-AUXOUT2), Net-(U4-LAUXIN), Net-(U4-RAUXIN), SAI_FS, SAI_SDA, SAI_SDB, GND), 1 the same
(VBUS), 7 worse (I2C_SCL 2.46 mm longer with 8 more bends, NRST 0.22, SAI_MCLK 0.18, SAI_SCK 0.08,
SWO 0.58, VCP_RX 0.43 mm longer; +3V3 7.1 mm shorter with two more vias). Whole boards, branch
against main: g474 827.2 mm and 95 vias against 829.4 mm and 103, 349071 nodes expanded against
349722; dock 435.1 mm against 436.6 mm, 55 vias both, 3650747 expanded against 3651160.

Wrong in that list: Net-(J1-CC2) was a regression, not better. The golden of fed55f1 held 14.96 mm
with no via and 12 bends, round R3 and the connector, against main's 8.14 mm with two vias; length
plus 5 mm a via called that better. The golden of ba15c6d replaces it: the fourth round, below.

### The shape rules the reviewer named (846cfb7)

- `drops.rs`, `!self.ringed(q)`: gone. A conductor's other pads are all places to leave from; a pad
  with no node where a track may stand gives no start (`pad_sources`), and a search from one shut in
  on its layer ends in its own copper. 113 more nodes expanded on the 345-net board, the same copper.
  `ringed` still decides two things the review did not name: the via in the pad for an exposed pad's
  own drop (`drops.rs`) and for one of a net with no plane (`net.rs`).
- `drops.rs`, `rim = 1.5 * pitch`: gone. A pad that holds a via is entered at the nodes where a track
  coming in first has its round end wholly inside the pad's copper (half the net's width deep, one
  step from a node that is not), which is where `enter_only` draws the track to. On the 345-net board
  two ground tracks differ: at U34.13 the track now runs straight in to (65, 23.5016), where it ended
  on the rim and a second crooked 0.1 mm piece went on; at (39.8, 34.5) the same copper is one track
  where it was two. Pictures `joined/pics/entry-gnd-65.png`, `shape-gnd-65.png`.
- `fences.rs`, the lane test: a pin of a net with a pour whose island of old copper lies in that fill
  holds no lane, as a pin of a plane net tied into its plane holds none. No pin of the three boards
  is in that case (the 345-net board prices the same 10857 lane nodes before and after), so no copper
  changed; a test shows the rule at work (below).
- `net.rs`, `lacks`: not done. Linking a piece only when that is cheaper than its pads going direct
  takes the link's cost, and for each pad over the piece its cost into the piece and its cost to the
  tree as it stands: searches that lay no copper. The pad search is the body of `route_tree`'s loop
  (its sources, marks, aim and Ask) and would have to be taken out of it so it can run without
  laying; the search's cost is in `Outcome::Found` and `solve` drops it. Two more searches for every
  pad over a cut-off piece, to be measured. On the 345-net board the rule decides one piece: +3V3's fill under U24, linked by a
  17 mm run at a cost of 38.8; eight conductors then go down into it for 2.2 to 9.6 each (C173.1,
  U24.21, C236.1, C237.1, U24.31, U24.37, U24.41, U24.44), 32 together, where each direct way would
  be about the link's own length. So the link is the cheaper there by the log's figures, and the
  rule would not change that board; that is read from the costs, not run. Dock and g474 link no piece.

### Tests

- `tests/pour.rs`, `pour_cut.json`: a pour cut in two by an area that bars fill. Each pad goes down
  into the piece under it by its own via, the pieces are joined by one track across the cut (1.4 mm on
  the back at y = 8), and astar's own check finds every net whole.
- `tests/style.rs`, the lone corner pin: its track is pinned by its shape, (15.4275, 14.75),
  (14.85, 14.75), (14.75, 14.85), (14.75, 15.4275), not only by its ends.
- `tests/style.rs`, a pin tied into fill: `tie_rules.json` with GND a pour drawn on In1.Cu in place
  of the plane has the same 410 lane nodes as with the plane; 779 with the rule switched off.

### The same bare board, five builds

| | main 7dd8d43 | main `--once` | 31c9030 | 193cb6f | 846cfb7 |
|---|---|---|---|---|---|
| nets joined | 341 of 345 | 340 | 341 | 341 | 341 |
| astar, s | 24.3 (two boards) | 6.5 | 8.1 | 6.6 | 6.6 |
| nodes expanded, M | | 24.7 | 33.1 | 25.3 | 25.3 |
| track mm, vias | 8065.6, 897 | 8092.4, 894 | 8082.3, 914 | 8013.7, 919 | 8013.7, 919 |
| KiCad unrouted, errors, warnings | 7, 44, 257 | | 7, 44, 252 | 7, 44, 254 | 7, 44, 254 |
| wrong-way (on nets with no zone) | 30 | 46 (42) | 54 (50) | 44 | 44 (41) |
| curl, detour, jog | 7, 17, 94 | 16, 25, 136 | 17, 27, 135 | 17, 22, 137 | 17, 22, 138 |
| twice, loop | 17, 10 | 31, | 30, 10 | 29, 7 | 31, 7 |

Main's kept board is the one routed without the style rules; `--once` is main with them on, the like
for like. Against it the pad-entry fix brings the search from 33.1 M nodes to 25.3 M (2.5 % over
24.7 M; route 5.5 s against 5.3 s here) and the wrong-way runs on nets with no zone from 50 to 41
(42 on main `--once`). The shape rules change neither. Jog 138: the one more is the ground track at
(39.8, 34.5), the same copper drawn as one track. Twice 31: the two more are on LINEOUT_VANEG and
PHONES_VANEG, where the two boards carry the same copper segment for segment: two runs of the net
drawn over each other for 1.4 mm into one pad ((33.1, 31.3) and (33.6, 31.3) to (35.0006, 31.3) on
B.Cu). `pcb odd` lists it on the one board and misses it on the other, and counts 31 again on a
second run of the same build. The doubled run itself is in both builds and was not looked into.

### One idea coded twice

A plane net goes down by `route_drop`, one job a conductor: the plane is reached by a via anywhere it
holds (`plane_goal`, `fill_cost`), old copper that is down by `down_nodes` marked as targets, pads and
vias of drops that stand by `own_pads` and `own_vias`. A pour net goes down inside `route_tree`, one
job a net: the fill by `fill_t` marked as targets, pads and vias by `Grown.stand` marked dear, the
price by `priced` and `best`. Unifying them would take: one statement of a net's down copper (what is
reached free, what at the price of sharing) built by one function for both; a pour's conductors as
jobs of their own with what leans on what, as drops have, so `route_tree` keeps only nets with no
fill; the fill of a pour kept per net and updated as vias land, where `route_tree` fills it again on
each call; a fill piece's link as a job the pads over it lean on; one rule for what a track may end
on (a drop may end on its net's own copper at a quarter, the tree never on a track). Every plane and
pour net would then be laid by other code: all goldens recorded again. Not tried; read from the two
paths as worked in here.

Not verified in this round: the full gate (the light gate passes on 846cfb7); `pcb odd` on main's
boards was not run again (figures from the earlier rounds); U26, U34 and U48 groups not drawn.

## The outer end in the fence rule, and the aim (21 Dec, fourth round)

After the second review (merge after two named fixes). Commits f772646 (code), ba15c6d (g474 golden).

### 1. The outer end of a fenced pad is opened by the fence pass

The review: with `--skip exits` the branch joined 340 of 345 on the bare board (AUD_LRCK open) where
main joins 341, and the board the fallback routes has exits out too.

Changed: a pad whose outward fence did not fit is stood on at its outer end in `passes/fences.rs`,
which also leaves the pad's copper level with that node and beyond out of `Costs::fenced`.
`passes/exits.rs` gives that node the direction a track lands in and does nothing else for a pad
with fences. With exits on, dock and g474 came out the same copper as before the change.

That alone did not bring the net back: still 340. U24.26 has both fences (end nodes (68.20, 29.90)
outward and (68.20, 31.10) inward) and was shut in by ADC_SD, the track into R261.1 and AUD_BCLK, in
a pocket with no room for a via. Switched off for one run each, in scratch builds: the closed-pad
rule off, still 340 (AUD_BCLK open); the aim as on main, 341. The cause was the aim (2, below). No pad
of this board has fences and no outer end to be met at (counted in a scratch build: none).

### 2. The aim is the outer end where that is the nearer

`route_tree` aims a search at the tree node nearest the start in a straight line, one point. 193cb6f
made that the stretch between the two ends of a pad with fences, because a search aimed at the inner
end never opened the outer one. The search is greedy (twice the weight, the first goal popped is
kept), so with no end preferred it finds other ways first.

g474 Net-(J1-CC2), R4 to J1.B5 (pad centre (34.75, 41.65), the connector's origin (33, 49), so the
outer end is the one at y 41.1):

| | copper | cost by the prices | nodes expanded |
|---|---|---|---|
| main 7dd8d43 | 8.14 mm, two vias, 4 bends, in from (34.75, 40.85), the outer end | 17229 | 3399 |
| fed55f1 to 2b3d4b5 | 14.96 mm, no via, 12 bends, round R3 and the connector, in from (34.75, 42.21), the inner end | 15735 | 3494 |
| f772646 | main's copper | 17229 | 3399 |

Both ends were legal ends on main. By the prices the way round is the cheaper: two vias at 5 mm
outweigh 6.8 mm of track. Main did not lay it because its search, aimed at the outer end, found the
two-via way first. With the stretch aim switched off the branch laid main's copper; with the
closed-pad rule switched off, still the way round.

Now the aim is the pad's outer end, one point, where that end is the nearest in a straight line, as
on main, and the stretch only where the end toward the part is the nearer (`Router::faces_out` in
`src/route/access.rs`, used in `src/route/net.rs`). The prices are untouched and a via is still 5.
The way round is still the cheaper by them: nothing in the model prices a run round a part, and the
aim keeps the search off it without forbidding it.

Tried and dropped, the outer end as the aim always: Net-(J1-CC2) main's copper and 341 with
`--skip exits` on the first board (9.9 s), but the normal run 11.15 s, 33.4 M expanded, 8165.3 mm
and 938 vias; dock 0.95 s against 0.49 s with other copper (435.3 mm, 57 vias); g474 833.7 mm and
104 vias.

### The numbers, one run each

| | main 7dd8d43 | 2b3d4b5 | f772646 |
|---|---|---|---|
| g474 | 42 of 42, 829.4 mm, 103 vias | 827.2 mm, 95 vias | 821.5 mm, 97 vias |
| g474, nodes expanded | 349722 | 349071 | 354713 |
| g474 `--skip exits` | 42 of 42, 829.8 mm, 104 vias | | 42 of 42, 820.5 mm, 97 vias |
| dock | 436.6 mm, 55 vias | 435.1 mm, 55 vias | the same copper as 2b3d4b5 |
| bare board, nets joined | 341 of 345 (`--once` 340) | 341 | 341 |
| bare board, astar s | 24.3, two boards (`--once` 6.5) | 6.6 | 8.9 and 9.4, two runs |
| bare board, nodes expanded, M | (`--once` 24.7) | 25.3 | 29.4 |
| bare board, track mm, vias | 8065.6, 897 | 8013.7, 919 | 8061.5, 926 |
| KiCad unrouted, errors, warnings | 7, 44, 257 | 7, 44, 254 | 7, 44, 253 |
| wrong-way, curl, detour, jog, loop | 30, 7, 17, 94, 10 (`--once` 46, 16, 25, 136, loop not counted) | 44, 17, 22, 138, 7 | 46, 19, 27, 139, 9 |
| bare board `--skip exits` | 341, 7.0 s, on the first board | 340, 16.0 s (AUD_LRCK open) | 341, 16.2 s, on the second board |

The bare board is 2.3 to 2.9 s slower than 2b3d4b5 and expands 16 % more; twice 31, covers 7, bead 7,
sharp 5 and dead-end 1 are the same on both.

`--skip exits` on f772646: the first board joins 340 (+5VA open: no way to U31.8, C216.1 among the
other nets; 8.5 s with `--once`); the board routed without exits, cross and pairs joins 341 and is
kept. With the closed-pad rule switched off for one run the first board joins 341 in 6.9 s
(7996.1 mm, 917 vias), so that rule still costs the fifth net on that board. Why was not found: it
is not a pad without an outer end. By the two plans: on the board that leaves it open EN_ANA (F.Cu)
and PG_ANA (B.Cu) run through the corner between U31.8 and C216.1; on the board routed with the rule
off neither is there, and C216.1 goes 1.2 mm to a via at (32.5, 30.9). The fifth net is at the
margin on this board in every build: main's own first board with exits on joins 340.

With exits out U24.16 is met at its outer end, on the first board and on the one kept: (70.159,
35.3), (69.8, 35.3), (69.75, 35.25), the centre, the same copper as with exits on.

g474 against main, 16 nets differ, each named in the message of ba15c6d: 9 better, 1 the same, 6
worse (I2C_SCL 27.23 to 29.69 mm with 18 bends against 10, NRST, SAI_MCLK, SWO, VCP_RX, +3V3).
Net-(J1-CC2), LINK_RX, LINK_TX and SAI_SCK are main's copper. SAI_FS meets U4.7 by a via on the
pin's line at (11.25, 23.86) and 1.25 mm straight in.

Not verified in this round: the full gate; a test of the outer-end opening with exits out (no scene
with a pad whose outward fence does not fit); the U24, U26, U34 and U48 groups were not drawn again;
every figure is one run. Not touched: I2C_SCL and SWO on g474, and `ringed` picking the via in the
pad (`src/route/net.rs`, `src/passes/drops.rs`).

## Two more things the owner saw

Overshoot. The work on it is two commits. 5ef2f47 (20 Dec, in main, `finish/tight.rs` and
`route/ends.rs::meet_drawn`): three pieces that two will do for become two where the outer lines cross.
cac497d (19 Dec, branch `jog`, worktree `~/astar-router-jog`): "two hops end to end are drawn as the
shortest run or elbow between their ends", the hook and the jog by name, 100 hooks to 74 on this board
then. It was never merged: only `jog` contains it, and it now conflicts with main in `tight.rs`. On the
fresh board `pcb odd --kind jog` counts 94 (136 with the style rules on). Three looked at
(MUTE_K F.Cu 66.2,-52.0; PG_ANA F.Cu 92.2,-31.8; CH2_OA F.Cu 42.7,-49.7): two parallel runs joined by a
piece of 0.4 to 0.6 mm, each corner rounded, the two arcs meeting in the middle of the short piece: an S.
5ef2f47 does not reach it, because the outer lines are parallel and never cross. Each of the three
steps aside from something: CH2_OA from a +5VA via, PG_ANA to pass between two EN_ANA vias 1 mm apart,
MUTE_K from OUT_MUTE's pad at (65.8, 51.3). The step is as long wherever it is taken along the run, so
the search has no reason to take it at the bend before; a finishing pass has to move it there, and the
one written to (cac497d) is the one not in main. How many of the 94 could go was not counted.

Sharp and curved. Counted on the fresh board against the board as pcb handed it to astar: 3764 piece
ends on an arc; 778 sharp corners. 84 of the sharp ones are in copper pcb laid in Python before the
route (the tap runs and the bypass capacitors' tracks: straight pieces, no arc), 45 where a routed
piece meets one of those, 649 in routed copper: 546 within 0.3 mm of a pad, 71 at a via, 77 in the open.
`finish/arcs.rs` says why: it rounds routed copper only, and leaves a corner alone at a pad, at a via,
where another track of the net joins, where the width changes, and where the legs are too short. So
one board carries three corner rules: pcb's Python runs (always sharp), astar's routed copper (an arc
unless one of five exceptions), and copper a reroute or a free keeps (as it was).
