//! astar, the command: the library (src/lib.rs) with a command line round it.
//!
//!     astar route SCENE.json PLAN.json [flags]     route a scene; exit 0 whole, 1 nets open, 2 bad input,
//!                                                  3 a stub narrower than asked under --strict, 4 its own check
//!                                                  found fault with the plan
//!     astar SCENE.json PLAN.json [flags]           the same, the old way: exit 0 whenever a plan was written
//!     astar guide ... --net N --from PAD --to PAD --through X,Y ...   one net through checkpoints (`route::guide`)
//!     astar scoot ... --part REF | --net N --at X,Y  --by DX,DY       a part or a stretch of track moved aside (`io::scoot`)
//!     astar egress SCENE.json [flags]              the egress plan of a scene, before any copper is laid
//!     astar check SCENE.json PLAN.json             astar's own exact check of a plan: exit 0 clean, 1 findings
//!     astar explain                                not built yet: it says whose it is
//!     astar --passes                               the passes, in the order they run

use astar::passes::PASSES;
use astar::{exit, route, Cfg, Scene};
use std::time::Instant;

const USAGE: &str = "usage: astar route IN.kicad_pcb -o OUT.kicad_pcb [--plan PLAN.json] [--scene SCENE.json] [--seed N] [flags as below]
                                          a board in, the routed board out, its .kicad_pro, .kicad_dru and .kicad_prl copied beside it.
                                          Of the .kicad_dru's rules with a condition, those docs/parity.md lists are kept, among them a
                                          clearance between net classes and a disallow of tracks and vias that closes named parts'
                                          courtyards, or named areas of the board, to a class; any other is named, with exit 5 where it
                                          may ask more than was kept, and so is a part or an area such a rule names that the board
                                          does not have
       astar scene IN.kicad_pcb [-o SCENE.json]                the board as a scene (docs/scene.md)
       astar lay BOARD.kicad_pcb PLAN.json -o OUT.kicad_pcb    a plan laid on the board it was made for
       astar guide IN.kicad_pcb -o OUT.kicad_pcb --net NET --from REF.NUM --to REF.NUM --through X,Y[@LAYER] [X,Y ...]
             [--within MM] [--reach MM] [flags as astar route]
                                                               one net laid from one pad to the other through checkpoints, in order
                                                               (mm), as one track; the rest of the net is joined to it, and no other
                                                               net gets copper. A checkpoint is a place to pass, not a point: the
                                                               track passes within --within of it (0.5). One no track can come to is
                                                               moved to the nearest place one can, at most --reach away (2), and the
                                                               run says so. A leg with no way is named with what stands in it, and
                                                               nothing is laid: exit 1 (astar: guide: ... lines). SCENE.json PLAN.json
                                                               in place of the board, as astar route
       astar scoot IN.kicad_pcb -o OUT.kicad_pcb --part REF --by DX,DY [--lead MM]
       astar scoot IN.kicad_pcb -o OUT.kicad_pcb --net NET --at X,Y[@LAYER] --by DX,DY [--over MM] [--lead MM]
             [--closed LAYER[,LAYER]]
                                                               a part, or --over mm (2) of the track of NET at X,Y, moved aside by
                                                               DX,DY mm with the copper on it kept joined. What moves moves as it
                                                               is, and copper held by nothing else moves with it; a track held
                                                               elsewhere is cut --lead mm back (twice the step, 1 at least; longer
                                                               where that leaves no way) and laid again from what moved to the
                                                               cut. Nothing else changes. No way, or what moved stands too near
                                                               what stays: the lines say what, and OUT is not written: exit 1
       astar move IN.kicad_pcb -o OUT.kicad_pcb --part REF[,REF ...] (--to X,Y[,ROT] | [--by DX,DY] [--turn DEG] [--about X,Y])
             [--reach MM] [--laid-first] [--again NET|REF.NUM[,...]] [--plan PLAN.json] [astar route's flags]
       astar move IN.kicad_pcb -o OUT.kicad_pcb --again NET|REF.NUM[,...] [astar route's flags]
                                                               parts moved on a routed board, several as one: the first to X,Y at
                                                               ROT with the others keeping their places against it, or all slid by
                                                               DX,DY and turned DEG about X,Y (the middle of their places). What
                                                               comes up is the least that closes. First only the copper at the
                                                               moved pads: of a pad's own net the track that stood on the pad and
                                                               the track it now stands on or touches, of any other net what the
                                                               pad now stands on or nearer than the clearance. Each net cut is
                                                               joined again where it was cut, a moved pad from its middle, and a net
                                                               that stands gives way only along the stretch a net is laid through.
                                                               The stated pairs' tracks are laid first, and a net joined round them.
                                                               Where that leaves a pad open, the nets the move unsettles come up
                                                               whole, and the move says so. --reach MM cuts a circle of that
                                                               radius about each moved pad, where it was and where it is, in place
                                                               of the pad's own shape. The rest of the board is not touched. A pad
                                                               left open or standing too near: OUT is not written,
                                                               exit 1. Said, and OUT written all the same: a net with more loops
                                                               than it came with, track laid on track of its own net, a via with
                                                               no track and no pad of its net on it, a moved part's courtyard
                                                               further into another's than it came (as KiCad's check reads them),
                                                               a stated pair of a moved pad joined through more vias than it came
                                                               with, or with another net's copper between its two pads
       astar free IN.kicad_pcb -o OUT.kicad_pcb [--pin REF.NUM[,...]] [--move REF --by DX,DY] [--reach MM] [astar route's flags]
                                                               the pads the route leaves shut in, freed: the copper within 2 mm of
                                                               each (then 3) lifted, whichever net's, and that patch routed
                                                               again with the pad's net in it; what was lifted is said, a line a pad
                                                               (every X,Y and DX,DY above is in mm in KiCad's own frame, as the
                                                               board file has it: X to the right, Y down, so --by 0,1 moves down)
       astar ties IN.kicad_pcb [--taps PIN=PAD[,...]]          the ties of the board (astar --passes), one a line: PAD PAD NET into|beside,
                                                               whatever copper the board has
       astar route SCENE.json PLAN.json [--pitch MM] [--weight W] [--weight-soft W] [--via MM] [--plane-via MM]
             [--share MM] [--turn MM] [--inner X] [--rip MM] [--rip-drop MM] [--fence MM] [--lane MM] [--toll X]
             [--rounds N] [--pressure X] [--radius MM] [--seconds S] [--skip PASS] [--with PASS] [--once] [--strict] [-v]
             [--cross X] [--drops NET[,NET]] [--nets NET[,NET]] [--except NET[,NET]] [--slow NET[,NET]] [--yield X]
             [--route-on NET=LAYER[+LAYER][,...]] [--closed LAYER[,LAYER]] [--stub MM] [--tracks NET[,NET]] [--taps PIN=PAD[,...]] [--near PAD=TO[,...]] [--bypass CAP=PIN[,...]]
         pours:       a net's pour is a zone drawn on the board, on any layer, over the board or a region,
                      several nets on one layer: pcb pour BOARD --add NET LAYER [--rect X,Y,W,H] draws
                      one, pcb via BOARD NET drops a via to it beside each pad. astar reads the zones,
                      routes into and across them, wires nothing a pour joins, and draws no pour. A zone
                      over half an inner layer or more is a plane: the layer is closed to tracks and
                      every pad of the net gets a via. A ground with no pour is refused (exit 2).
                      A via of another net takes a hole out of a pour's fill (the via, the clearance, half
                      the pour's least width), and one thing is asked of the pour: that all it joined is
                      joined still, the pads of its net on it and over it and the ends of its net's tracks
                      in it. Where it would not be, the via goes through that net's copper: it costs what a
                      via too near another net's hole costs (--rip). A search sets it aside while it looks
                      for a way clear of other nets' copper, and takes it where that look ends without one:
                      past its count of nodes, or with no ground left (a bypass pair's way has no count).
                      A net's link and a near pair's way, in a route of the whole board, take it also
                      where the clear way costs more. A net laid first in a route begun from standing
                      copper (a pair's line, a move's nets with --laid-first) goes through it as through
                      other copper. After the rounds the clashes are settled with none taken; a net still
                      open then is laid through what stands in its way and may take one
         --tracks NET: the net is wired as a net though the board draws no pour of it (a ground)
         --once: a board that stays open is not routed again whole (with the nets --slow names that it
                      left open giving way no longer; with --with exits, with the pad-exit rules firmer;
                      then without the style rules: the seconds on boards not kept): what is open is
                      astar free's
         --with PASS: a pass that runs only where it is asked for (astar --passes lists each as with --with).
                      exits: a long pad is left and reached along its length, by an end, or straight across
                      its side in line with its centre
         --rip MM:    what a way through another net's copper costs, in mm of track for each 0.5 mm of it (8; a via
                      three times that a layer), --pressure X times more each round (1.4), and once more for each
                      round nets have met at the place. In a route of the whole board a net's link takes the way
                      through where that costs less than the way clear of other copper, and the net that stood
                      there is laid again: of two nets on one straight way, the one whose way round costs less
                      goes round. A move, and any route begun from copper that stands, goes through what stands
                      only where no way is clear of it
         --closed LAYER: no track is laid on the layer (--closed In2.Cu); the pours on it are fill all the same,
                      and a pad of a poured net goes down to its pour by a via. The run says how many such pads
                      are joined and names the others (astar: closed: ...)
         --route-on NET=LAYER: the net's tracks run on these layers only (--route-on 'CLK*=B.Cu'); its vias go
                      through every layer as always. A pad of it on another layer is left by a stub to a
                      via, no longer than --stub
         --stub MM:   how far from a pad a stub reaches (2.5). A net is one width along its run; it is narrower
                      than it asks only in a stub at a pad of its own, where the full width does not fit. A
                      net that cannot pass at its width is left open and the place is printed
                      (astar: pinch: NET: where, the layer, the width that fits, the room missing; the
                      plan's pinches)
         --nets NET:  only these nets are routed (* stands for any run of letters: --nets 'SPI_*,CLK');
         --except NET: these are not. A net not routed gets no copper: its pads, its copper and the way
                      out of its pins are kept clear of, and it is not counted as open
         --slow NET:  these nets give way to the others (* as in --nets): lines that are set and then stay,
                      whose copper may be any length. They stand after the others in the order the nets
                      are joined in, in the first pass and in every round (what is laid before the nets
                      is laid as ever, theirs with the rest: the stated pairs of --bypass, the pairs,
                      the stated pairs of --near; the two nets of a pair are named together, and a pair
                      keeps the pairs' place, first of the nets). A way through the copper of a net
                      that does not give way costs one of them --yield X times what --rip says, and a
                      way through its copper costs the other that many times less (X: 4; from 1, where
                      their place in the order is all that is left, to 100); between two that give way
                      the price is --rip's own. astar reads no net's name: the nets are the ones named
                      here. Where the routing leaves one of them open for want of room and not every
                      net gives way, the board is routed once more with it, and the other net of a
                      pair it is in, giving way no longer; that board is kept when fewer nets are
                      open, and the run then says which nets (not with --once)
         --taps PIN=PAD: PIN's only copper is one run from PAD, a pad of its net (a sense pin at its
                      capacitor), each REF.NUM. No tie is laid on PIN, and where the run stands on the board
                      PIN gets no via of its own and nothing else of its net starts or ends on PIN or the run
         --near PAD=TO: PAD is joined to the copper TO stands in (TO, and the pads a track or a tie joins to
                      it on that layer) by a track on their own layer with no via: a bypass capacitor at
                      its pin. It goes to the pad of that copper whose edge is nearest its own, and where
                      it runs through a pad of its net it is laid as the tracks that end in that pad, as
                      far as the first such pad that is joined to TO on the layer already. Where copper
                      that stands joins the two already (the board's own, each pad's own way down to the
                      net's pour, the tracks of the net's pairs laid before it), no track is laid: a net's
                      copper is a tree. astar move looks at such a pair where copper changed and names
                      one that has room now (a gain to be had)
         --bypass CAP=PIN: a near pair, CAP to PIN, that is the pin's way to the rest of its net: the track
                      from the pin to its capacitor is laid as --near lays it, and the net goes on from the
                      capacitor's pad, so the via to the net's pour stands at the capacitor and the pin is
                      fed through it. Where the two cannot be joined on their layer, PIN is a pad like any;
                      astar: bypass: lines say how many pairs got their track and name the others, with why
         --drops NET: the net is joined off this board (a block laid out alone, its ground the host's pour):
                      its pads go down by vias (a pad may share one) and nothing joins the vias here
         exit: 0 every net joined, 1 nets open, 2 the input could not be taken, 3 a stub at a pad narrower than its net asks (with --strict),
               4 astar's own check found fault with the plan it wrote (a fault in astar: the findings are printed)
               5 every net joined, but KiCad will find fault astar could not help: a custom rule not read that
                 may ask more than was kept, a short the board came with (the lines say which)
       astar SCENE.json PLAN.json [...]   the same; exit 0 whenever a plan was written
       astar check SCENE.json PLAN.json   astar's own exact check of a plan against its scene: exit 0 clean, 1 findings
       astar explain ...                  why a pad or a net could not be joined (not built yet: T12)
       astar egress SCENE.json [--pitch MM] [--skip PASS] [--with PASS] [--part REF] [-v]
                                          the egress plan of a scene, before any copper; exit 1 on a deficit
       astar --passes                     the passes, in the order they run; --skip PASS leaves one out, and one
                                          listed as with --with PASS runs only where the run asks for it";

fn usage() -> ! {
    eprintln!("{}", USAGE);
    std::process::exit(exit::BAD_INPUT);
}

/// The input could not be taken: say why, exit 2.
fn refuse(what: &str) -> ! {
    eprintln!("astar: {}", what);
    std::process::exit(exit::BAD_INPUT);
}

fn main() {
    // a panic is a bug in astar, never the input's fault: say so, with where it came from
    std::panic::set_hook(Box::new(|info| {
        eprintln!("astar: BUG: {}\nThis is a fault in astar, not in the scene. The scene and this trace are what a fix needs:\n{}", info, std::backtrace::Backtrace::force_capture());
    }));
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(|a| a.as_str()) {
        Some("route") => {
            args.remove(0);
            route_command(&args, false, Cfg::default(), None)
        }
        Some("guide") => {
            args.remove(0);
            let (cfg, rest) = guide_flags(&args);
            route_command(&rest, false, cfg, None)
        }
        Some("free") => {
            args.remove(0);
            let (ask, rest) = free_flags(&args);
            route_command(&rest, false, Cfg::default(), Some(ask))
        }
        Some("move") => {
            args.remove(0);
            let (ask, rest) = move_flags(&args);
            route_command(&rest, false, Cfg::default(), Some(ask))
        }
        Some("scoot") => std::process::exit(astar::io::cli::scoot_command(&args[1..])),
        Some("scene") => std::process::exit(astar::io::cli::scene_command(&args[1..])),
        Some("ties") => std::process::exit(astar::io::cli::ties_command(&args[1..])),
        Some("lay") => std::process::exit(astar::io::cli::lay_command(&args[1..])),
        Some("check") => std::process::exit(astar::check::command(&args[1..])),
        Some("explain") => refuse("explain is not built yet. It is T12's: why a pad or a net could not be joined."),
        Some("egress") => std::process::exit(astar::passes::egress::command(&args[1..])),
        // the old form has no command and never exits 1
        _ => route_command(&args, true, Cfg::default(), None),
    }
}

/// `astar guide`: its own flags into a `Cfg` that routes the one net through its checkpoints; what is
/// left is `astar route`'s (the board or the scene, where the result goes, the router's own flags).
fn guide_flags(args: &[String]) -> (Cfg, Vec<String>) {
    const HOW: &str = "astar guide takes --net NET --from REF.NUM --to REF.NUM --through X,Y[@LAYER] [X,Y[@LAYER] ...] (mm, in order from the first pad), and --within MM, --reach MM";
    let mut cfg = Cfg::default();
    let (mut net, mut from, mut to): (Option<String>, Option<String>, Option<String>) = (None, None, None);
    let mut through: Vec<(f64, f64, Option<String>)> = Vec::new();
    let mut rest: Vec<String> = Vec::new();
    // a checkpoint: X,Y or X,Y@LAYER
    let point = |s: &str| -> Option<(f64, f64, Option<String>)> {
        let (at, layer) = match s.split_once('@') {
            Some((at, l)) if !l.is_empty() => (at, Some(l.to_string())),
            Some(_) => return None,
            None => (s, None),
        };
        let (x, y) = at.split_once(',')?;
        Some((x.trim().parse().ok()?, y.trim().parse().ok()?, layer))
    };
    let mut i = 0;
    while i < args.len() {
        let a = args[i].as_str();
        match a {
            "--net" | "--from" | "--to" => {
                i += 1;
                match args.get(i) {
                    Some(v) if !v.starts_with("--") => *(if a == "--net" { &mut net } else if a == "--from" { &mut from } else { &mut to }) = Some(v.clone()),
                    _ => refuse(HOW),
                }
            }
            "--through" => {
                let before = through.len();
                while let Some(p) = args.get(i + 1).and_then(|s| point(s)) {
                    through.push(p);
                    i += 1;
                }
                if through.len() == before {
                    refuse(HOW);
                }
            }
            "--within" | "--reach" => {
                i += 1;
                match args.get(i).and_then(|s| s.parse::<f64>().ok()) {
                    Some(v) => *(if a == "--within" { &mut cfg.guide_mm } else { &mut cfg.guide_reach_mm }) = v,
                    None => refuse(HOW),
                }
            }
            _ => rest.push(args[i].clone()),
        }
        i += 1;
    }
    let (Some(net), Some(from), Some(to)) = (net, from, to) else { refuse(HOW) };
    // (the one net is routed, and nothing else: copper the board has stays, and no other net gets any)
    cfg.nets.push(net.clone());
    cfg.guides.push(astar::route::Guide { net, from, to, through });
    (cfg, rest)
}

/// `astar free`: its own flags; what is left is `astar route`'s.
fn free_flags(args: &[String]) -> (astar::io::free::Ask, Vec<String>) {
    const HOW: &str = "astar free takes --pin REF.NUM[,REF.NUM] (the pads to free; none: the pads the route leaves open) --reach MM (the longest reach, 3) and --move REF --by DX,DY (a part moved first, its pads freed)";
    let mut ask = astar::io::free::Ask::default();
    let mut rest: Vec<String> = Vec::new();
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--pin" => {
                i += 1;
                match args.get(i) {
                    Some(v) if !v.starts_with("--") => ask.pins.extend(v.split(',').filter(|s| !s.is_empty()).map(str::to_string)),
                    _ => refuse(HOW),
                }
            }
            "--move" => {
                i += 1;
                match args.get(i) {
                    Some(v) if !v.starts_with("--") => ask.moved = Some((v.clone(), ask.moved.take().map_or((0.0, 0.0), |m| m.1))),
                    _ => refuse(HOW),
                }
            }
            "--by" => {
                i += 1;
                let v: Vec<f64> = args.get(i).map_or(Vec::new(), |s| s.split(',').filter_map(|t| t.parse::<f64>().ok()).collect());
                match v[..] {
                    [dx, dy] => ask.moved = Some((ask.moved.take().map_or(String::new(), |m| m.0), (dx, dy))),
                    _ => refuse(HOW),
                }
            }
            "--reach" => {
                i += 1;
                match args.get(i).and_then(|s| s.parse::<f64>().ok()) {
                    Some(v) if v > 0.0 => ask.reach = Some(v),
                    _ => refuse(HOW),
                }
            }
            _ => rest.push(args[i].clone()),
        }
        i += 1;
    }
    if ask.moved.as_ref().is_some_and(|(name, by)| name.is_empty() || *by == (0.0, 0.0)) {
        refuse(HOW);
    }
    (ask, rest)
}

/// `astar move`: its own flags; what is left is `astar route`'s.
fn move_flags(args: &[String]) -> (astar::io::free::Ask, Vec<String>) {
    const HOW: &str = "astar move takes --part REF[,REF ...] and --to X,Y[,ROT] (the first part there, at that angle; the others keep their places against it) or --by DX,DY and --turn DEG [--about X,Y] (slid, and turned about that point or the middle of the parts), --reach MM (a circle of that radius about each moved pad, where it was and where it is, cut in place of the pad's own shape), and --laid-first (the nets the move is for laid first through standing copper, kept only where the board is no worse), and --again NET|REF.NUM[,...] (connections laid again with the rest standing: a net whole, one half of a differential pair with its mate, or one pad's own copper; with no --part nothing moves); mm and degrees as the board file has them";
    let nums = |v: Option<&String>| -> Vec<f64> { v.map_or(Vec::new(), |s| s.split(',').map(|t| t.parse::<f64>().unwrap_or(f64::NAN)).collect()) };
    let mut ask = astar::io::free::Ask::default();
    let mut rest: Vec<String> = Vec::new();
    let (mut parts, mut to, mut by, mut turn, mut about): (Vec<String>, Option<((f64, f64), Option<f64>)>, Option<(f64, f64)>, f64, Option<(f64, f64)>) = (Vec::new(), None, None, 0.0, None);
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--part" => {
                i += 1;
                match args.get(i) {
                    Some(v) if !v.starts_with("--") => parts.extend(v.split(',').filter(|s| !s.is_empty()).map(str::to_string)),
                    _ => refuse(HOW),
                }
            }
            "--to" => {
                i += 1;
                match nums(args.get(i))[..] {
                    [x, y] if x.is_finite() && y.is_finite() => to = Some(((x, y), None)),
                    [x, y, r] if x.is_finite() && y.is_finite() && r.is_finite() => to = Some(((x, y), Some(r))),
                    _ => refuse(HOW),
                }
            }
            a @ ("--by" | "--about") => {
                i += 1;
                match nums(args.get(i))[..] {
                    [x, y] if x.is_finite() && y.is_finite() => *(if a == "--by" { &mut by } else { &mut about }) = Some((x, y)),
                    _ => refuse(HOW),
                }
            }
            a @ ("--turn" | "--reach") => {
                i += 1;
                match args.get(i).and_then(|s| s.parse::<f64>().ok()).filter(|v| v.is_finite()) {
                    Some(v) if a == "--turn" => turn = v,
                    Some(v) if v > 0.0 => ask.reach = Some(v),
                    _ => refuse(HOW),
                }
            }
            "--laid-first" => ask.laid_first = true,
            "--again" => {
                i += 1;
                match args.get(i) {
                    Some(v) if !v.starts_with("--") => ask.again.extend(v.split(',').filter(|s| !s.is_empty()).map(str::to_string)),
                    _ => refuse(HOW),
                }
            }
            _ => rest.push(args[i].clone()),
        }
        i += 1;
    }
    let how = match (to, by) {
        // (nothing moved: what is named is laid again on the board as it lies)
        (None, None) if parts.is_empty() && !ask.again.is_empty() && turn == 0.0 => astar::io::scoot::Shift::By { by: (0.0, 0.0), turn: 0.0, about: None },
        (Some((at, rot)), None) if turn == 0.0 && about.is_none() => astar::io::scoot::Shift::To { at, rot },
        (None, by) if by.is_some() || turn != 0.0 => astar::io::scoot::Shift::By { by: by.unwrap_or((0.0, 0.0)), turn, about },
        _ => refuse(HOW),
    };
    if parts.is_empty() && ask.again.is_empty() {
        refuse(HOW);
    }
    // (a place with no part to go there: nothing would move, and the place would be dropped unsaid)
    if parts.is_empty() && (to.is_some() || by.is_some() || turn != 0.0 || about.is_some()) {
        refuse("astar move: --to, --by, --turn and --about say where the parts named by --part go, and no part is named");
    }
    ask.shift = Some((parts, how));
    (ask, rest)
}

/// `astar route`: flags into a `Cfg`, the scene read, routed, the plan written.
fn route_command(args: &[String], old_form: bool, cfg: Cfg, free: Option<astar::io::free::Ask>) -> ! {
    let t0 = Instant::now();
    let mut cfg = cfg;
    let mut files: Vec<String> = Vec::new();
    let mut strict = false;
    // the board form: IN.kicad_pcb -o OUT.kicad_pcb, the plan and the scene written too when asked
    let (mut out_board, mut plan_out, mut scene_out, mut seed): (Option<String>, Option<String>, Option<String>, u64) = (None, None, None, 0);
    let mut i = 0;
    while i < args.len() {
        let a = args[i].as_str();
        let val = |i: &mut usize| -> f64 {
            *i += 1;
            match args.get(*i).and_then(|s| s.parse::<f64>().ok()) {
                Some(v) => v,
                None => usage(),
            }
        };
        match a {
            "--pitch" => cfg.pitch = val(&mut i),
            "--weight" => cfg.weight = val(&mut i),
            "--weight-soft" => cfg.weight_soft = val(&mut i),
            "--once" => cfg.once = true,
            "--fence" => cfg.fence_mm = val(&mut i),
            "--lane" => cfg.lane_mm = val(&mut i),
            "--toll" => cfg.lane_toll = val(&mut i),
            "--drops" | "--tracks" | "--closed" => {
                let flag = a.to_string();
                i += 1;
                match args.get(i) {
                    Some(names) if !names.starts_with("--") => (match flag.as_str() {
                        "--drops" => &mut cfg.drops,
                        "--tracks" => &mut cfg.tracks,
                        _ => &mut cfg.closed,
                    })
                    .extend(names.split(',').filter(|n| !n.is_empty()).map(str::to_string)),
                    _ => refuse(&format!("{} takes the name of a {} (or several, with commas between)", flag, if flag == "--closed" { "copper layer" } else { "net" })),
                }
            }
            "--nets" | "--except" | "--slow" => {
                let flag = a.to_string();
                i += 1;
                match args.get(i) {
                    Some(names) if !names.starts_with("--") => {
                        let into = if flag == "--nets" { &mut cfg.nets } else if flag == "--slow" { &mut cfg.slow } else { &mut cfg.except };
                        into.extend(names.split(',').filter(|n| !n.is_empty()).map(str::to_string));
                    }
                    _ => refuse(&format!("{} takes the names of nets, with commas between (* for any run of letters)", flag)),
                }
            }
            "--route-on" => {
                i += 1;
                let bad = || refuse("--route-on takes NET=LAYER, with + between layers and commas between nets: --route-on 'CLK*=B.Cu,SPI_*=F.Cu+In2.Cu'");
                match args.get(i) {
                    Some(spec) if !spec.starts_with("--") => {
                        for one in spec.split(',').filter(|s| !s.is_empty()) {
                            match one.rsplit_once('=') {
                                Some((net, layers)) if !net.is_empty() && !layers.is_empty() => cfg.route_on.push((net.to_string(), layers.split('+').map(str::to_string).collect())),
                                _ => bad(),
                            }
                        }
                    }
                    _ => bad(),
                }
            }
            "--taps" | "--near" | "--bypass" => {
                let flag = a.to_string();
                i += 1;
                let bad = || refuse(&format!("{} takes PAD=PAD, each REF.NUM, with commas between: {} U3.1=C9.2,U5.9=C27.1", flag, flag));
                match args.get(i) {
                    Some(spec) if !spec.starts_with("--") => {
                        for one in spec.split(',').filter(|s| !s.is_empty()) {
                            match one.split_once('=') {
                                Some((pin, pad)) if !pin.is_empty() && !pad.is_empty() => {
                                    if flag == "--bypass" {
                                        cfg.bypass.push((pin.to_string(), pad.to_string()));
                                    }
                                    (if flag == "--taps" { &mut cfg.taps } else { &mut cfg.near }).push((pin.to_string(), pad.to_string()))
                                }
                                _ => bad(),
                            }
                        }
                    }
                    _ => bad(),
                }
            }
            "--stub" => cfg.stub_mm = val(&mut i),
            "--cross" => cfg.cross_mul = val(&mut i),
            "--rounds" => cfg.rounds = val(&mut i) as u32,
            "--pressure" => cfg.pressure = val(&mut i),
            "--via" => cfg.via_mm = val(&mut i),
            "--plane-via" => cfg.plane_via_mm = val(&mut i),
            "--share" => cfg.share_mm = val(&mut i),
            "--turn" => cfg.turn_mm = val(&mut i),
            "--inner" => cfg.inner_mul = val(&mut i),
            "--rip" => cfg.rip_mm = val(&mut i),
            "--yield" => cfg.yield_mul = val(&mut i),
            "--rip-drop" => cfg.rip_drop_mm = val(&mut i),
            "--radius" => cfg.radius_mm = val(&mut i),
            "--seconds" => cfg.budget_s = val(&mut i),
            "--skip" => {
                i += 1;
                match args.get(i) {
                    Some(name) if PASSES.iter().any(|p| p.name == name) => cfg.skip.push(name.clone()),
                    _ => refuse(&format!("--skip takes the name of a pass: {}", PASSES.iter().map(|p| p.name).collect::<Vec<_>>().join(", "))),
                }
            }
            "--with" => {
                i += 1;
                match args.get(i) {
                    Some(name) if astar::passes::ASKED.contains(&name.as_str()) => cfg.with.push(name.clone()),
                    _ => refuse(&format!("--with takes the name of a pass that runs only where it is asked for: {}", astar::passes::ASKED.join(", "))),
                }
            }
            "--passes" => {
                for p in PASSES {
                    let asked = if astar::passes::ASKED.contains(&p.name) { format!("with --with {}: ", p.name) } else { String::new() };
                    println!("{:<7} {:<7} {}{}", p.name, p.step.stage(), asked, p.about);
                }
                std::process::exit(exit::WHOLE);
            }
            "-o" | "--out" | "--plan" | "--scene" => {
                i += 1;
                let Some(v) = args.get(i) else { usage() };
                match a {
                    "--plan" => plan_out = Some(v.clone()),
                    "--scene" => scene_out = Some(v.clone()),
                    _ => out_board = Some(v.clone()),
                }
            }
            "--seed" => seed = val(&mut i) as u64,
            "--strict" => strict = true,
            "-v" | "--verbose" => cfg.verbose = true,
            "-h" | "--help" => usage(),
            _ if a.starts_with('-') => usage(),
            _ => files.push(a.to_string()),
        }
        i += 1;
    }
    if let ([board], Some(out)) = (files.as_slice(), &out_board) {
        let run = astar::io::cli::BoardRun { board, out, plan: plan_out.as_deref(), scene: scene_out.as_deref(), seed, strict };
        std::process::exit(match &free {
            Some(ask) => astar::io::free::free_board(&run, &cfg, ask),
            None => astar::io::cli::route_board(&run, &cfg),
        });
    }
    if free.is_some() {
        refuse("astar free takes a board: astar free IN.kicad_pcb -o OUT.kicad_pcb");
    }
    if files.len() != 2 || out_board.is_some() || plan_out.is_some() || scene_out.is_some() {
        usage();
    }
    let sc = Scene::load(&files[0]).unwrap_or_else(|e| refuse(&e.to_string()));
    let read_s = t0.elapsed().as_secs_f64();
    let asked = sc.clone();
    let mut out = route(sc, &cfg).unwrap_or_else(|e| refuse(&format!("{}: {}", files[0], e)));
    out.read_s = read_s;
    out.seconds = t0.elapsed().as_secs_f64() - read_s;
    let plan = out.plan();
    if let Err(e) = std::fs::write(&files[1], &plan) {
        refuse(&format!("cannot write {}: {}", files[1], e));
    }
    for line in out.lines(cfg.verbose) {
        eprintln!("{}", line);
    }
    // the run's word is checked before it is given: the plan against the scene, by the exact check
    let scene_json = std::fs::read_to_string(&files[0]).ok().and_then(|t| astar::json::parse(&t).ok()).unwrap_or(astar::json::J::Null);
    let (said, faults) = astar::check::of_run(&scene_json, &asked, &plan);
    for line in &said {
        eprintln!("{}", line);
    }
    let code = if faults > 0 { exit::FAULT } else { out.exit_code(strict) };
    std::process::exit(if old_form && code == exit::OPEN { exit::WHOLE } else { code });
}
