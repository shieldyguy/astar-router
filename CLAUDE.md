# astar: Chris's board router

A grid A* PCB router in Rust with no dependencies: a placed KiCad board in, the routed board out. It is
judged by the house KiCad's DRC (`shieldyguy/kicad`, 10.99), never by its own word alone. README.md is how
it works and where it stands; this page is how to use it and what not to trust it with.

## Install it

    ./install.sh                  # cargo build --release (about a minute), then ~/.local/bin/astar
    ./install.sh --dest DIR       # somewhere else; --which says what it would do; --help the rest

Without cargo it takes the newest release's binary (Linux x86_64, macOS arm64; needs `gh` logged in);
`./install.sh --release` takes it even where cargo is. A release is made only when
asked: `git push origin main:release` builds, tests and publishes `build-<sha12>` for both platforms.

## Use it

    astar route IN.kicad_pcb -o OUT.kicad_pcb --plan plan.json --scene scene.json

- It reads the board and the `.kicad_pro` beside it (classes, widths, clearances, minimums), routes every
  net that is not yet joined, keeps copper the board already has, and writes OUT with the project files
  copied beside it. A few seconds at most on the boards it is used for.
- Exit 0 every net joined, 1 nets open (`astar: open: NET: why` lines say which), 2 the input could not
  be read, 3 a stub at a pad narrower than its net asks, under `--strict`, 4 astar's own check found fault with its plan, 5 every net
  joined but KiCad will find fault astar could not help: a custom rule it did not read that may ask more
  than it kept (`astar: NOT HELD TO: ...`; the same line and exit for a part or an area that a rule
  closes to a class and the board does not have, where the rule keeps nothing out, in KiCad either), a short the board came with (`astar: SHORT: ...`), copper
  the board came with in an area that keeps its net out (`astar: IN AN AREA: ...`).
- A net is one width along its run, narrower only in a stub at a pad (README, how it works, 6). A net that
  cannot pass at its width is open, never narrowed: `astar: pinch: NET: ...` says where, on which layer,
  what width fits there and how much room is missing, and the plan's `pinches` carries the same. Move parts.
- The folder OUT goes in must exist already (exit 2 says so). Write OUT somewhere new, not over IN.
- `astar` with no arguments is the usage; `astar --passes` the passes in order.
- **Refill and judge before you believe it.** astar does not fill zones: a zone that came unfilled has
  no fill in OUT, and one that came filled keeps its old fill. Always:

      kicad-cli pcb drc --refill-zones --all-track-errors --severity-all --format json -o drc.json OUT.kicad_pcb

  and read `unconnected_items` and the errors. To save a filled board, refill through kipy
  (`board.refill_zones()`, `board.save_as(...)`). `tests/judge.py` is the full judgement against the
  bare board's own DRC.
- Rules are the board's: set track and clearance in the project's net classes and minimums, not by flags.
- Some nets only: `--nets 'SPI_*,CLK'` routes those, `--except 'CLK*'` routes all but those (`*` is any
  run of letters; a scene's `scope.nets` does the same). A net not routed gets no copper, is not counted as
  open, and the others keep clear of its pads, its copper and the way out of its pins.
- A bypass capacitor stated: `--bypass C12.1=U3.7` (CAP.PAD=REF.PIN, commas between). The pin is joined
  to its capacitor by a track on their layer, as `--near` lays it, and the net goes on from the
  capacitor's pad: the via to the net's pour stands at the capacitor and the pin is fed through it. It is
  the caller's to say; astar guesses no pair. A pair with no free way on its layer when its net is laid
  (the two on opposite sides, or far apart with other nets between) is not joined so and the pin is a pad
  like any. The run says how many pairs got their track and names each that did not, with why
  (`astar: bypass: C43.1=U9.19 (+3V3) has no track of its own from pin to capacitor: the way on F.Cu is
  held by GND`; the two on opposite sides; its net open). A pad is named REF.NUM as the board has it. A pair the
  board came with joined by a track is steered the same: the net goes on from the capacitor's pad. A via
  the board came with stays where it is. A stated pair (`--near`, `--bypass`) is laid its track only
  where no copper that stands joins its two pads already: one island of the board's own copper, each
  pad's own way down that stands, or the tracks of the net's pairs laid before it. A net's copper is a
  tree. A pair's track that runs through a pad of its net is laid as the tracks that end in that pad,
  and it ends in the first such pad that is joined to a mate on the layer already, by the board's own
  copper or by the pairs' tracks laid before it: what is past it would be a second way.
  On a
  345-net board with 52 pairs stated: 44 with a track of their own, the via nearer the capacitor at 44
  of 47, in 15 s, no net lost.
- Copper the board already has is joined as KiCad counts it: whatever copper of a net overlaps is one,
  pads lying on pads included. Lay the nets you want by hand first; astar builds on them.
- The layers a net is routed on: `--route-on 'CLK*=B.Cu'` (several: `'CLK*=B.Cu,SPI_*=F.Cu+In2.Cu'`). Its
  tracks run only there; its vias go through every layer as always. A pad of it on another layer is left
  by a stub to a via, at most 2.5 mm from the pad (`--stub MM`). A rule that cannot be kept leaves the net
  open and says so; it can also cost a neighbour its way on a tight board, which the run reports like any
  open net. The plan's notes say how much runs where, and astar's check holds the plan to the rule.
  KiCad's DRC knows nothing of this rule.
- A board with a net left open for want of room is routed again whole, and the better board kept:
  first, where a net named to give way (`--slow`) is among those left open and not every net gives
  way, with those nets giving way no longer; where `--with exits` is given, with every long pad left
  by its end; then without the style rules the run goes through. The run line's seconds "on boards
  not kept". `--once` routes it the once, and so does a run that leaves every style pass out
  (`--skip cross --skip pairs`) and has no such net open; `astar free --pin ...` then frees what is
  open.
  On a 345-net board that was the same copper in 6 s of astar where the tries took 29; on a small
  tight board (dock) the tries join a net that free does not. The tries stay the default.
- A layer no track may run on: `--closed In2.Cu` (several: `--closed In1.Cu,In2.Cu`). Nothing is laid
  on it; every pour on it is fill all the same, whichever nets' (ground under rail pours), and a pad
  of a poured net goes down to its pour by a via, as to a plane. `astar: closed: ...` says how many
  pads of those nets are joined and names each that is not. It is the caller's to say: astar closes
  only a net's plane by itself. `astar free` and `astar scoot` take it as `astar route` does; say it
  again there, or their new copper may use the layer. astar's check does not hold a plan to it.
- One net by hand, through checkpoints (a prototype, on its branch):

      astar guide IN.kicad_pcb -o OUT.kicad_pcb --net NET --from REF.NUM --to REF.NUM --through X,Y[@LAYER] [X,Y ...]

  The net is laid from the one pad to the other through the checkpoints in order (mm), as one track with
  the router's own exits, widths, clearances and arcs; the rest of the net is joined to it and no other net
  gets copper. A checkpoint is a place to pass, not a point: the track passes within `--within` of it (0.5).
  One no track can come to is moved to the nearest place one can, at most `--reach` away (2), and the run
  says so. A leg with no way is named with what stands in it, nothing of the guide is laid and the net is
  not routed another way: exit 1. `astar: guide: NET: ...` says what became of it. Nothing is lifted for a
  guide.
- A part, or a stretch of one track, moved aside with the copper on it kept joined (a prototype, on its branch):

      astar scoot IN.kicad_pcb -o OUT.kicad_pcb --part REF --by DX,DY
      astar scoot IN.kicad_pcb -o OUT.kicad_pcb --net NET --at X,Y[@LAYER] --by DX,DY [--over MM]

  What moves moves as it is: the part with its pads, or `--over` mm (2) of the track of NET about X,Y.
  Copper held by nothing else moves with it (a track between two of the part's pads, a via in a pad, a
  pad's drop to a pour). A track held somewhere that stays is cut a lead back from what moved (twice the
  step, 1 mm at least; `--lead MM`; longer where that leaves no way) and laid again by the router from
  what moved to the cut. Nothing else on the board changes. Where a track has no way, or what moved
  stands too near what stays, `astar: scoot: ...` and `astar: guide: ...` say what and where. A part is
  then moved all the same and the copper round its pads, where they were and where they are, lifted and
  laid again (`astar free --move`, below); the run says which of the two it did. Where that leaves a pad
  open or the part stands on another part's pads, and always for a stretch of track, OUT is
  not written and the exit is 1: scoot that neighbour first (a line names its net and the place as
  `X,Y@LAYER`, which is what `--net` and `--at` take). Taps and near runs are not known to it: one
  it cuts comes back as a plain track. Refill and judge the board it writes, as after a route.
- Parts moved on a routed board, the copper round them laid again (a prototype, on its branch):

      astar move IN.kicad_pcb -o OUT.kicad_pcb --part REF[,REF ...] --to X,Y[,ROT]
      astar move IN.kicad_pcb -o OUT.kicad_pcb --part REF[,REF ...] [--by DX,DY] [--turn DEG] [--about X,Y]

  Several parts are one move. `--to` puts the first part at X,Y (at ROT degrees, KiCad's angle) and the
  others keep their places against it; `--by` slides them and `--turn` turns them together about
  `--about` (the middle of their places). A part's place is read from `(at X Y DEG)` or from the
  house KiCad's `(transform (translate X Y) (rotate DEG) (scale SX SY))` and written back in the form
  it came in; a rule area the part carries goes with it in either (under `transform` its points are
  the footprint's own and are not written again). A via in a pad goes with its pad, and a moved pad's own way
  down to its net's plane or pour (a track and a via beside the pad, below) comes up whole, via and
  all, and is laid again where the pad now is.
  What comes up is the least that closes, of three lifts, and the move says where it needed more.
  The least is the copper at the moved pads and no more. Of a moved pad's own net, whether it can be
  laid again whole or its copper is fixed (a plane, a pour, a tap, a near pair the board itself
  carries, a locked piece, a via that is not through, or fewer than two pads): the track
  that stood on the pad where it stood, by its middle line in the pad's own shape (a via there stays),
  and the track the pad now stands on or touches, as far as the clearance from the pad: left, it would
  join the pad off its middle or by its rim, and the pad's way is laid from its middle. A via of its
  own net beside the pad, where it stood or where it stands, is not in its way: it stays, and the
  pad is joined to the net's copper as that lies. A pad set down on the rim of such a via (the via's
  copper on the pad, its middle off it) is joined to its net's copper by a track from the pad's
  middle, to that via or to other copper of the net: KiCad
  reads the overlap as a joint, the route does not (`Scene::rim`, `route/old.rs`). Where that track
  cannot be laid the board is routed as KiCad reads it, and the move says the pad is joined by the
  rim alone. Of
  any other net: its copper in a circle about the pad's place, the farthest corner of the pad's box
  from its place and the most the copper there asks of the pad in radius (the pair's, as astar's check
  asks it, which takes a class, a class pair or a layer rule that asks less than the project's minimum
  at its word: a track of a class that asks more than the board's clearance widens the circle; never
  less than the board's clearance), a track and a via each by its own copper (a track is cut where its
  edge leaves the circle, its middle line half its own width further out), on the pad's own layers (a
  track on the far side of the board from a pad on one side stays). What stands too near a moved pad
  by that measure comes up and is laid again; the move saying after the route that what moved stands
  too near what stayed is a fault. What a cut leaves on no pad comes
  up with it. Every net then stands as it lies, its copper its own job's (`route/warm.rs`), and each
  net cut is joined again by its job from what stands of it: the standing ends are the ends of what
  is laid, so the net keeps its order. A net that stands gives way only where a net is laid through
  it, and only by that stretch (`route/tear.rs`): its copper nearer the new copper than the two nets
  keep of each other (their clearance, or what a rule between their classes asks where that is more)
  comes up, a straight piece cut there, an arc or a via whole, and its job joins it again;
  left a pad open for want of room, it is lifted whole the next time. A net the run states a tap, a
  near pair or a bypass pair on, and a pair, are cut at the pads like the rest and joined again, and
  give way to nothing. A join is the copper between the two things it joins: drawn, it starts where
  it last leaves the standing copper it starts on and ends where it first comes onto the standing
  copper it ends on (`route/old.rs`, `between`; a net with a pour ends on pads and vias, and its
  joins are left whole). When the route is done, what ends on nothing is taken back to its last joint
  (`io/scoot.rs`, `trim_moved`: `trim_tails`, by KiCad's own count of a dangling end, and what
  dangled as the board came stays). The trim knows what stood through the lifts. Track the route
  laid along track of its own net, middle line on middle line, is not written, nor a piece a second
  time. An end the cut left on nothing is held by what joins it (a track that ends there, a track's
  middle line, a pad's copper, a via where the track is nearest its middle), not by copper that only
  comes within its reach: a stub the cut left beside the new track goes, and a cut end that goes on
  past a via's middle goes back to it. A net goes the long way with a moved pad on its straight
  way where the pad stood on the straight way between its pads and its track is longer than going
  round what stands on that way accounts for (`report::inway`): with more than the least lifted it
  is laid again, one of the nets the move is for. Of those a net went round the pad where its own
  copper or its pair mate's passes the place the pad stood, on the pad's layers, with no room between
  the two for a track of its own (its width and two clearances). Such a net is not laid again by the
  least: a line names it and the pad, with its length on the board written, and
  `astar move --again NET` on that board lays it again.
  Where the least leaves a pad open the move is routed again with more lifted, and a line says so.
  The route then starts from
  the board as it lies (`route/warm.rs`): every net with no pour, plane, tap or pair keeps its copper as
  its own job's, laid. Routed in the first round, whole, are the nets the move unsettles: the moved pads' own,
  those whose copper the pads now stand on or nearer than the clearance, those that went the long way
  round a moved pad (`in the way`), and any the board came with open. From there the rounds are the
  route's own: a net laid again may go through a standing net's copper where that is much the shorter
  way, and that net is then lifted whole and routed again. A net nothing presses is not touched: its
  copper is written back to the byte, and a move by nothing writes the board back as it was read, but
  for a net whose copper lies in an area that keeps the net out (a rule that closes courtyards to a
  class, newer than the copper): that net comes up and is laid again outside.
  Of a net with a plane or a pour, the copper from one pad down to it (a track and a through via
  outside the pad, on that pad alone; a bypass capacitor's via stub is such) stands as that pad's own
  job and gives way the same, a pad at a time: lifted, the pad is routed down again alone.
  Of a standing net with no pour and three pads or more, each pad's leg stands as that pad's own job
  (`io/free.rs`, `net_legs`): the copper from the pad that the rest of the net does without, to the
  first branch or the next pad. A net laid through a leg lifts that one connection: the pad is routed
  again to whatever of its net stands, in its net's place in the round, and the rest of the net is
  written back to the byte. A leg that finds no free way gives way as its net: the net's own job is
  lifted and the net laid whole. Lifting the rest of a net lifts the legs that end on it.
  A move that does not close with legs is routed again with every net whole, and a line says so: a
  move that closes with whole nets closes. `tests/moves.py BOARD MOVES.txt OUTDIR` runs a set of
  moves on one routed board (`tests/moves/4x4.txt`), one line a move, and reads each board written
  back by a move by nothing: run it after a change to the move's engine.
  `tests/corpus_moves.py OUTDIR` moves parts on every corpus board, routed as the gate routes it: the
  move by nothing, then a part of two pads, one of more, one on the other side and one with a
  through-hole pad, picked by the board's order, each by 0.3 mm and the first also turned a quarter;
  the routed board is routed again too. Each board written is read back by a move by nothing and
  judged by KiCad's DRC against the routed board. It exits 1 for a fault of the move (a panic, an
  exit that is no answer, a board written that is not whole or has an error KiCad did not find
  before, or what moved standing too near what stayed after the route); a place astar refuses before
  the route and a courtyard it names are the step's own.
  A pair laid again is laid first, as in a route from nothing: what stands in its line is lifted at
  once and routed again round it. With `--laid-first` so are the nets the move is for (the moved pads' own, and those
  that go the long way with a moved pad on their straight way): each is searched through standing copper at no price, and what
  it runs through is lifted and routed again round it. That board is kept where it closes with no
  stated pair lost and no more track than the board had before the move; else the move is routed
  again with nothing laid first, and the board with less track is kept. The move says which.
  `--again NET|REF.NUM[,...]` names connections to lay again, with a move or with no `--part` at all
  (nothing moves, the rest stands; a place or a turn with no `--part` is refused, and a part named
  twice is one part). A net of two pads or more with no pour, plane, tap, near pair the board
  itself carries, locked copper or via that is not through is routed in
  the first round, and one half of a differential pair takes its mate with it. A pad is laid again
  alone: its leg, or its way down to its net's plane, lifted before the first round; its way down into
  a pour lifted off the board and laid by its net's job. A pad with no leg of its own takes its net
  whole; one on fixed copper that other pads share has that copper cut at the pad as under a moved
  pad. The per-net lines say what each cost.
  In a poured net's own job a pad with a way down of its own is joined by the piece of fill that way
  ends in: a pour cut in two between such pads is linked again.
  A stated pair the board came without a track for is looked for a way only where the move is: at the
  moved pads, where they stood and where they stand, at a pad named to be laid again, and where copper
  is lifted before the first round. One whose pads stand joined is laid none there either. The tracks
  found are laid before any net is joined again (`net::near_first`: every route lays its near pairs'
  tracks after the bypass pairs' and the differential pairs, each on its net's job, and that job
  takes them as laid in its turn): a net the move cut is joined round them, not across the lane
  between a pair's two pads. A pair the
  move gives room is said, not laid (`a gain to be had`):
  `astar move --again NET` on the board written lays that net again, the pair's track with it.
  What the copper that changed has that a tree has not, and the board came without, is said the same
  way, a line a net, and the board is written all the same (`io/loops.rs`, read off tracks, vias and
  pads; a pour or a plane joins nothing there): more loops than the net came with (a second way between
  two places of it, through a via to another layer or with board inside it that the net's copper does
  not cover, where a circle as wide as the fab's floor of clearance fits, the board's clearance where
  it states no floor: a narrower hole is none on the board as made); track laid on track of its own
  (two tracks along each other with their copper overlapping, or a way round with no such board inside
  it); a via with no track and no pad of its net on it. A way round no longer than pi times its
  track's width is how tracks meet, and nothing is said of it. `astar free` says the same of its board.
  A moved part's courtyard left further into another's than the board came with is said too, a line a
  pair, with how far (the least move of one that parts them) and how far it was. Courtyards are read
  as KiCad's check reads them (`num::ground`, `num::into`): the ground inside what a footprint draws
  on a courtyard layer, by the lines' middles, a stepped outline as it is drawn and not its hull or
  its box; front against front and back against back; 0.01 mm into each other passes, since the
  check draws each in by 0.005 mm before it compares two. `astar free --move` says the same.
  A stated pair (near, bypass, tap) of a moved pad left worse than it came is said, a line a pair
  (`pair_lies`): its two pads joined through more vias than before (none where tracks of the net on
  the pads' layer join them), or another net's track or via on the straight line between the two
  pads on that layer where there was none. A near pair a way was looked for for and none laid is
  said in that line, once, with why (`Router::near_not`): `no track of its own is laid: ...`, where
  the move is about the pair: one with a moved pad, one of a net named with `--again`, or one the
  board came with joined on its layer with no via between. The line is said of the board as
  written: the net's own job may lay a track between the two pads through the copper that held the
  pair's way, and the rounds move that copper off; where tracks of the net join the two pads on
  their layer with no via between, none is said to be unlaid. Another pair looked at because copper
  changed beside it is as the board came, and nothing is said of it; a
  route from nothing says nothing of any. A differential pair's line (`astar: pair: ...`) is a move's
  only for a pair it opened, one with a net among those it laid again.
  A pair the board carries laid side by side (`route::carried`: straight track of its two nets on
  one layer, their middle lines the pair's width and gap apart, for as long as the two lie beside
  each other) is one thing to a move. Where the cut takes from what the board carries of it,
  which it does with the least lifted alone (with more, the cut takes fixed copper and no track
  of a net `--again` lays again whole), both halves come up whole, where both are nets `--again`
  lays again whole, and the pair is laid again side by side, first as any pair laid again is. A cut that takes none of that (a
  half's own way from the pair's run to a pad) leaves the pair as it lies: with the least lifted
  that half is joined again as a net alone, and the pair's line is `the board carries track of it
  already: no pair is laid, and what is open of it is routed as two nets`. `astar move --again
  HALF` lifts both halves, where both are nets `--again` lays again whole, and lays the pair side
  by side where its two tracks have a way between copper that stays.
  Where what stays on the board leaves the two tracks of a pair laid again no way at its last try, by a move or
  by `--again HALF`, the pair's line names the nets with track or a via on the rim of what the
  tracks can reach (`Router::shut_by`, below), and those of them `--again` lays again whole come
  up with the pair: the lift is routed again, its cut as it was made, and a line says so, `astar:
  move: HALF and its mate, laid again as a pair: what stays on the board leaves the two tracks no
  way, with track or a via of NET, NET on the rim of what they can reach: routed again with those
  nets laid again whole too` (move 1 of `tests/moves/4x4.txt`: the USB pair, with MCU_SAI_FS_A and
  MCU_SAI_SD_A, two nets the run states near pairs on, whose track stays else). The line names the
  nets that come up; one on that rim that is not laid again whole stays, and is named apart (`...
  on the rim of what they can reach, and of NET, not laid again whole: routed again with NET, NET
  laid again whole too`). Of a net named this much is known and no more: it has track or a via on
  that rim, which may as well stand inside what the tracks reach, or on its far side, as between
  the pair and its pads. The routing that finds such a pair, with a net on its rim that can come
  up, ends at that pair (`Scene::lifts`, `Router::halt`). A net that came up for a pair comes up
  at a later lift of the move where that pair is in that lift's first round, and stands as it lies
  where it is not. Where the pair has no way as a pair and no net can come up for it, a pair that
  came up only because the cut took from it is left to its nets, `astar: move: HALF and its mate
  are not laid again as a pair (WHY): routed again with the pair cut at the moved pads and joined
  as its two nets`, with `; NET, NET, that came up for it, stand again` where any did: the lift is
  routed once more without the pair, and what came up for it and for no other pair stands again.
  A pair that is routed first anyway (a half named with `--again`, open as the board came, or come
  up for another pair) and has no way is two nets as the route left them, and its line says why.
  Fixed, and only cut where a moved pad stood or now stands: the rest of such a net's copper (what
  joins two pads: a bypass pair's track, a tie), the copper of a net with a tap, and of a pair or a
  net with no pour that the run states a near or bypass pair on unless the move unsettles it (then, with more than the least lifted, it
  is routed whole in the first round with its pairs' jobs, a pair as a pair with its mate), the cut
  takes from a pair's track side by side (above, with the least lifted), or it has track or a via on
  the rim of a pair laid again that the board leaves no way (above, at any lift). `--reach MM` sets
  the circle about
  a pad that the cut takes: where the pad is, of every net alike, its own with the others; where it
  was, in place of the pad's own shape, and there of the pad's own net alone, as without it. With it
  the circle where the pad stands is MM whatever the copper there asks, so a track of another net
  past MM stays even where it stands too near the pad, and the move then says so after the route and
  writes nothing. The route's flags are
  `astar route`'s, and `--plan` writes the patch's plan, its `bypass` rows for the pairs of the nets it
  laid. A pad left open, a part on another part's pads, or one too near what stays: the lines say
  which, OUT is not written, exit 1. Each is held to the board as it came: a pad that was open as
  the board came and is open still is named (`PAD at X,Y was open as the board came and is open
  still`, and counted in the last line) and keeps no move back, and a pad no nearer another net's
  copper or pads than it stood as the board came is not said. A gap is short where astar's own check
  finds it short: the route lays to within less of a clearance than the check lets pass. What astar's
  own check finds in the copper a move laid is said
  beside the pads left open, counted by kind (`0 pad(s) open, and its own check finds 1 clearance`),
  in the move's last line and in the line of a level that does not close. A level that does not
  close, and is not the last the move tries, says its line and the move goes on to the next; the
  exit is that of the level the move ends on, 4 where its own check finds a fault in the copper
  laid or the board as it would be written is not whole (`the board as it would be written has NET
  in pieces: ...`, or `... is not whole at NET: ...`). A locked part is refused. `astar: move: for NET: ...` comes first, for the nets the move is for: track and vias against the straight way between its pads, before and after. `astar: move: NET: ...` says of each other net laid again its track and vias before and
  after and which of its stated pairs kept, lost or gained a track, then the sum. A net cut and
  joined again that comes back with more vias, or one cut at the moved pads that comes back longer
  by more than those pads account for, ends its line with
  `astar move --again NET on that board lays the net again`: what a pad accounts for is the way
  round it where it is set down on the net's copper or nearer than its clearance (half the outline
  of the pad's box grown by that clearance and half the net's track), and for a pad of the net's own
  the track from where it stood to where it stands (`geom::run`); a net no longer than that and a
  step aside and back on the grid is the same track drawn again. A moved pad
  that stands on none of the place it stood has its net joined from the copper that stood there:
  one line names those nets with the same command, less those a line above names, those whose
  copper is fixed and those no longer than their straight way as track runs it (`inway::Row::run`:
  the legs of the tree over the net's pads that is shortest in straight lines, each along the board
  and at 45 degrees; between two pads no track is shorter, among three or more a track can be, by a
  branch off another track or by joining the pads in another order). A last
  line counts the pieces of track and the vias the board came with that the board written has not,
  and says what was cut at the pads, what gave way, what was laid again whole (with the least
  lifted) or routed first (with more) and why, each net under the first of these it is (with
  more than the least, the moved pads' own, those the pads now stand on, those that go the long
  way with a moved pad on their straight way; those named to be laid again; the halves of a pair
  the cut took track of; those with track or a via on the rim of a pair laid again that the board
  left no way; those the board came with open, and the mates of pairs' halves), and what the
  rounds lifted, each only where it names a net, then the rounds and the time;
  `-v` says where it went. On a
  345-net board: about 4 s for a move by nothing, 5.3 to 6.9 s for one that closes with the least,
  7.5 to 8.3 s where its lift is routed again for a pair, 9.3 to 10.6 s for one that closes with
  more lifted, and 12 to 17 s for one that does not close. Most of a move that closes with the
  least is the route's three goes at the whole board: as it came, read (about 1.2 s); as lifted,
  routed (1.5 s and up); as written, read (about 1.2 s). Refill and judge as
  after a route.
- Pads the route left shut in, freed (a prototype, on its branch):

      astar free IN.kicad_pcb -o OUT.kicad_pcb [--pin REF.NUM[,REF.NUM ...]] [--reach MM]
      astar free IN.kicad_pcb -o OUT.kicad_pcb --move REF --by DX,DY [--pin ...]

  The board is routed as `astar route` routes it. Round each pad still open, the copper within 2 mm is
  lifted, any net's, old or new, and those nets are routed again together with the pad's; a pad still
  open gets 1 mm more, to `--reach` (3). Tracks are cut where their copper leaves the reach, the tails the new
  copper did not come back to are taken off, and the rest of the board is not touched. `--pin` frees
  the pads named on the board as it is, with no route first. `--move` moves the part first, where
  `astar scoot --part` would refuse for want of room, and frees its pads where they were and where they
  are, with the pads `--pin` names: the way to give a shut-in pin room. With `--pin` or `--move` only
  the nets that lost copper are laid; one astar counts as not joined on the board as it came (a pour
  KiCad fills can join what astar's model of the fill does not) keeps its copper and is named, since
  laid again it would be wired across the board.
  `astar: free: ...` says what was lifted round each pad and what became of it; a pad still open at the
  full reach wants room, not order: move a part there. Exit 0 all joined, 1 some open, 5 all joined
  with copper of the board it wrote in an area that keeps its net out (below). `--nets` and
  `--except` say whose open pads are freed; a net that loses copper to the lift is laid again whichever
  it is. About 35 s on a 345-net board with 16 pads shut in; 6 s with `--pin` or `--move`; `-v` says
  where the time went. Refill and judge as after a route.
- Every `X,Y` and `DX,DY` (`--through`, `--at`, `--by`) is in mm in KiCad's own frame, as the board
  file has it: X to the right, Y down. `--by 0,1` moves down.
- **A link weighs the way clear of other copper against the way through it, where the whole board
  is laid.** A search has two phases over one score table: the first may not touch another net's
  routed copper, and the steps that would are set aside with their price in (`--rip`, 8 mm of track
  for each 0.5 mm, at the round's price). An end the first phase finds is the way, however long,
  except in the three asks that are priced (`Ask::priced`, `search::Query::priced`; `route/net.rs`):
  a net's link from a pad to its tree, the link that joins a piece of a net's fill to its tree, and
  a near pair's way. There an end the first phase finds on the target is only the bound: where a
  step set aside can still lead to a cheaper end, the second phase looks for it over the nodes a
  cheaper way can stand on, for the first phase's budget more at most, and where none turns up the
  first end is the way, to the node. A link's way through lifts the other net, which is laid again
  in the round; a near way found through is not laid, and the pad is a pad of the net like any. `-v`
  says `(may clash: the way clear of other nets' copper costs N)` on such a search. Only an end on
  the target is weighed: the net's tree, and for a net with a pour the fill its tree has, come on
  on the fill's own layer. An end on copper such a net has already (a tap) and a via down into its
  fill have their own prices and are taken as they come. `mend` lays a net left open by the same
  links, and they are priced there too.
  No net is put on a round's list for its pour's sake: a net that leans on its pour's fill where
  other nets' copper has since cut that fill is laid again after the rounds, touching nothing, so no
  other net moves (`negotiate::run`), and a via that would cut a pour is priced in the search
  (pours, below).
  When every net is joined and drawn, each net's job is lifted and routed once more on the board as it
  stands, touching nothing, by the search at weight 1 (whatever `--weight` is), the job whose
  copper costs most over its net's straight way first (the straight way as a track on 45-degree lines
  runs it); the new way is kept where it costs less, its track and each via at `--via`, and where one
  is kept every net is pulled tight and drawn once more (the pass `last`, `src/route/last.rs`;
  `--skip last` leaves it out; `-v` says how many took a better way). Then the jobs are gone
  through once more, in that order as it then stands: a job that takes a better way leaves copper
  behind, room a job asked before it did not have. A job since whose asking no way has been kept
  is not asked again (the board is as it was, and the search would lay what it laid). Asked again,
  a job keeps its new way only where the track is also no longer (`lay_again`): a via saved pays
  for longer track the first time a job is asked, and not the second. Once more
  and no further: a job that only a way kept in the second going could help is not asked a third
  time (`-v` says how many were asked again, and how many of those took a better way). A way that
  takes up copper the
  board came with is not kept. The pours are asked once, after the jobs, each net's pours filled
  once for all its jobs (`lean_on_gone`; `stale_on` in `route/fill.rs`): where the ways kept have
  parted a pour that was whole when the pass began, they all go back and the jobs are asked a second
  time, each way asked of the pours as it is laid (`Stats::last_twice`; `-v` says "asked twice").
  The drawing after the pass is not asked of the pours: the step after lays a net again that leans
  on fill which is gone. It asks a net's own job with copper this run laid and every pad joined: no
  pad's drop, bypass pair or relief, no copper the board came with, no locked job, no net of a pair
  and no net with a guide; and it leaves a board with a net open for want of room as it is. Every
  job it routes, the job asked and what leans on it, is one more routing (`summary.routings` in the
  plan, the line a move prints). A move runs it too, on the nets it laid again whole (`--skip last`:
  the move without it); a move's `-v` does not print the pass's line.
  The pass searches with the free sides of the pads with fences open (`last::open_sides`: the nodes
  `passes/fences.rs` found, `Router::side_acc`, are among their pads' access nodes and
  `Costs::sides_open` is set while it searches, and at no other time): a track leaves such a node
  or meets it straight across the side.
  A route begun from standing copper (`Router::whole` is false: a move, nets laid again) keeps the
  first phase's end as the way, and its rounds' price: what stands is gone through only where no way
  is clear of it, and the change stays where it is. Bypass pairs, guides, differential pairs and
  plane drops search as before.
- A net laid the long way round says what stands on its straight way: `astar: in the way: ...` counts the
  nets with a track and no pour that are longer than the shortest tree over their pad centres by more
  than going round the other nets' copper on that tree accounts for; `-v` gives a line a net (its
  length, the straight way, each track, via or pad of another net on it and where), the longest against
  its straight way first. The plan's `in_the_way` has every such net and its blockers, `detours` true
  for the ones counted. Copper that a rule between the two nets' classes holds the net further off
  than their own clearances do stands that much wider in its way and is named with the rule (`..., kept
  0.50 mm off by the rule between the classes QUIET and LOUD`; in the plan the blocker's `rule`:
  `{"classes": [A, B], "mm": N}`). Nothing is done about them.
- A net left open says what is in its way: `astar: open: NET: ...` names the pad or keep-out that shuts
  a pad in, or the nets whose copper the nearest way runs through, with the place.
- **Pours are drawn on the board before the route.** A net's pour is a zone on the board: any layer, the
  whole board or a region, several nets on one layer.

      pcb pour BOARD --add GND In1.Cu                      a plane
      pcb pour BOARD --add +5V In2.Cu --rect X,Y,W,H       a region
      pcb via BOARD GND +5V                                a via to its pour beside each pad

  astar reads the zones, routes into and across them, and wires nothing a pour joins. It draws no
  pour and gives no net a layer. A zone over half an inner layer or more is a plane: the layer is
  closed to tracks and every pad of the net gets a via of its own beside it (`--share MM`: what
  sharing another pad's via costs; 0 shares freely); a through-hole pin of a plane left with fewer
  than two spokes gets a short track on the plane's layer. A net has one plane: with such a zone on
  two inner layers, the layer it shares with the fewest pours of other nets is the plane, and the
  other stays open to tracks, its zones pours like any (ground under rail pours: the rails' layer
  is the open one). Pours of one net that lap over each other are one copper. A net with no zone is wired as a net. A
  ground of three pads or more with no zone is refused, exit 2:
  `astar: GND has no pour on this board, and astar draws none: pcb pour BOARD --add GND LAYER draws it ...`.
  `--tracks GND` wires it as a net.
  A via of another net takes a hole out of a pour's fill (the via, the clearance, half the pour's
  least width), and one thing is asked of the pour: that all it joined is joined still, its net's
  pads on it and over it and the ends of its net's tracks in it. A way found for a connection is
  asked that of each of its vias before it is laid (`Router::mark_cuts`, `route/fill.rs`: first
  whether the hole takes the fill an end of a track stands in, or leaves fill on two sides that each
  go on or hold something the pour joins; then the pour's fill worked out with the via and without,
  read as `pour_stale` reads a net, except that an end counts only where it stands with the via
  laid, `end_stands`: routed copper of the pour's net is on its node, and the via is clear of that
  copper). A record can outlive its copper: a net's own job takes as its ends those of each pad's
  way down it leans on, and has them still when the way down has been laid elsewhere; and a link
  keeps its last node whatever copper is there, another job's too. Such a node is bare, and a via
  that stands in an end's copper is a clash already, settled as one. `pour_stale` reads every
  record, so a via the question passes can leave a job stale by such an end: the job is laid again
  after the rounds. The via asked about is the net's own for a link that lays no smaller
  (`Ask::full`), else the one the copper round the site allows (`via_is_small`). Where the pour
  would not join all it joins, the via sites round that one where a hole does as much cost what a
  via too near another net's hole costs (`--rip`, `search::Query::cut`) and the way is looked for
  again. A marked site is another net's copper to the search. A search sets it aside while it looks
  for a way clear of other nets' copper, and takes it where that look ends without one: past its
  count of nodes (`Ask::hard`; a guide's leg has only `Ask::cap`), or with no ground left (a stated
  bypass pair's way has no count at all). A search that weighs the two ways (`Ask::priced`: a net's
  link, a pad's leg or way down into a pour among them, and a near pair's way, in a route of the
  whole board) takes it also where the clear way costs more; a bypass pair's way, a pair's run, a
  guide's leg, a drop to a plane and every search of a move weigh nothing. A net laid first
  (`laid_first`: in the first round of a route begun from standing copper, a pair's line or a net
  the start is for, `--laid-first`) goes through it as through other copper, at no price. A search
  that touches nothing never takes one (`Router::strict`: after the rounds, the clashes settled, the
  redraws, the last lay, the nets laid again for their pour's sake); a try of `mend` is not strict and may. The
  pour's net is laid again where it leans on fill that is gone, after the rounds, touching nothing
  (`pour_stale`). The marks last one connection. `-v` names each (`a via at (x, y) would leave P's
  pour on LAYER in two: N via sites there cost a clash, and the way is looked for again`; for an
  end, `... on LAYER with no fill under the end of a track of its net: ...`) and says what the
  question took. A hole that parts no fill and takes a pad's spokes is not asked about; that pad's
  net is laid again for its fill. Nor is a drop laid in its own pad (`drop_in_pad`), which no search
  finds.
- A block laid out alone whose ground is its host's pour: `--drops GND` (vias only, no pour drawn).

## What it does not do yet (an outside review, 2026-11-19)

Read its notes on stderr: it says what it ignored, but the exit code does not change for these.

- **Width is the board's to say.** A net is as wide as its class and nothing more: give a net that carries current a
  net class with a track width. A net wired by `--tracks` at signal width is named (`astar: thin: ...`),
  not widened. A net lays its class's via (size and drill), the board's where its class says none. An
  exposed pad gets one via in itself, with no paste window over it.
- **A differential pair runs side by side on its pads' layer** between the two parts both nets have a
  pad on, at the pair's width and gap. One that cannot be laid so, or that the board carries track
  of already, is routed as two plain nets and named with why (`astar: pair: ...`); `--skip pairs`
  does that for all. Where what stays on the board leaves its two tracks no way, whichever of the
  two is on the left as they leave their pads, the why names the other nets with track or a via the
  board came with on the rim of what the tracks can reach, the net with the most of the rim first:
  `...: what stays on the board leaves them none, with track or a via of NET, NET on the rim of
  what they can reach` (`Router::shut_by`; a rim of pads, edges, keep-outs and pours alone names
  none, and none is named where the tracks had ground to their pads one way round and found no
  way in their search; this is of the pair's last try, a second one where the first found a middle
  line its two tracks could not be drawn beside, begun then in front of the middle of its two pads
  alone). That is all that is known of a net named: its copper is on the rim, inside
  what the tracks reach or on its far side as well as between the pair and its pads. A pair that is laid stays a pair: a pad of its nets that then finds no way is
  left open and said, and the run is not given up to join it. No length matching, no impedance.
- **Of custom rules (`.kicad_dru`) with a condition, four kinds are read:** a clearance between net
  classes (`A.NetClass == 'X'`, `B.NetClass == 'Y'`, or both; each name a class as written, neither
  `A` nor `B` named twice, the rule naming no layer), a clearance that every way of matching gives to
  a pour, the most any rule asks from the edge, from a hole, or between holes, and a `disallow` of
  tracks and vias that closes places of the board to one class, but for the nets it names, in two
  forms: the courtyards of named parts on one layer (`A.NetClass == 'X' && A.existsOnLayer('L') &&
  (A.intersectsFrontCourtyard('REF') || ...) && A.NetName != 'N'`), or the zones of a name on the
  layers they are drawn on (`A.NetClass == 'X' && (A.intersectsArea('NAME') || ...) && A.NetName !=
  'N'`, no layer: every zone of the name, the board's and a footprint's, a rule area or a pour, the
  name with regard to case). No other `disallow`, and a rule is of one form. Each such courtyard or
  zone is a keep-out of the scene with a `class` and `lets` (`docs/scene.md`), made by `io/scene.rs`
  from the rule (`io/project.rs` `closed_by`, `Place`) and the part's courtyards (`Feet::yards`) or
  the board's named zones (`Rest::named`); a rule area that by itself keeps nothing out is in the
  scene only as such a rule's. The rule is read once, into the scene: a run lays none of the
  class's tracks and vias in the area, a move finds it where its part or its zone stands and lays again a net
  whose copper it finds there, `astar check` judges the plan's copper against the scene's areas by its
  own geometry, and a pad of the class that lies in one, of a net the rule does not let in, is left
  open and said. Copper the board came with in one that the run does not move (a route moves none; a
  move leaves a net it does not lay again whole in its rounds: one with a stated tap, near pair or
  bypass pair, a pour, a plane, locked copper or a via that is not through, and nets outside `--nets`;
  of a net with a plane or a pour the copper from one pad down to it, that pad's own job, is not
  stood again there, and the pad is routed down outside)
  stays and is said, by `astar route`, `astar move`, `astar scoot` and `astar free`:
  `astar: IN AN AREA: N pieces ..., of NETS, in AREAS; the first ... at (X, Y)`, exit 5, the board
  written; tracks and vias are counted, a footprint's drawing in copper is not, a via is in an area
  where it passes a layer of it (`route/warm.rs` `passes`), and an area goes by
  its name (a courtyard drawn as two outlines is one). `astar free` says it of the board it writes
  whichever way that board came to be so (with nothing lifted the board is read for the line,
  `io/free.rs` `stands_shut`), beside its 1 where a pad stays open, and of a board it does not
  write it says nothing. `astar move --again NET`
  lays a net again outside the areas, or says why it does not. A net an area keeps out takes no via
  smaller than its own anywhere, and one whose clearance is above the board's keeps the difference
  from the area, as from any keep-out. Without a
  condition, clearance and the least track, via, hole and ring are (`docs/parity.md`). Of a layer's
  clearance and a rule between classes, and of two rules between classes, `astar check` and
  `astar move` hold the later in the file, as KiCad does; between two nets `astar route` keeps the
  largest of their own clearances and what the rule the check holds between their classes asks, on
  every layer (`docs/scene.md`). A rule not read that asks no more
  than is kept anyway is a note; one that may ask more makes the run exit 5.
- **Nothing is lifted.** It keeps the copper a board has and never moves it, so old copper stays where
  a part has since moved.
- **A small fault KiCad calls an error**: a thermal relief can be left with one spoke.
- There is no default time limit (`--seconds S` sets one).

## Working on it

- `./gate.sh --light` (seconds, no KiCad) and `./gate.sh` (the judge too: needs `kicad-cli` from the house
  KiCad on PATH) before a change is kept. `tests/same.sh --record` only when copper is meant to change.
- The same scene gives the same copper every run; a change that breaks that is a fault.
- A change is measured on boards and judged by KiCad before it is kept. What was tried and did not earn
  its place does not go into the repo, its docs or its comments.
- Boards: the repo carries dock, g474 and the house, fixture and QA boards (`corpus/boards`). ccb, tb150,
  ub400, KiCad's demos and KRT's fixtures are not in it and must not be added (corpus/README.md);
  `corpus/prepare.py` makes them locally where their sources are, and the gate uses them when it finds them.
- History before 2026-11-21 is on `shieldyguy/krt-better`, branch `claude/astar-router`, folder
  `astar-router/`.
