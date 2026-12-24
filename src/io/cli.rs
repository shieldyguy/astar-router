//! The commands of board I/O: `astar scene`, `astar lay`, and the board form of `astar route`.

use super::{copy_siblings, read, write};
use crate::{exit, Cfg, Error};
use std::time::Instant;

fn fail(what: &str) -> i32 {
    eprintln!("astar: {}", what);
    exit::BAD_INPUT
}

/// The value after a flag.
fn value<'a>(args: &'a [String], i: &mut usize) -> Option<&'a str> {
    *i += 1;
    args.get(*i).map(|s| s.as_str())
}

/// `astar scene IN.kicad_pcb [-o SCENE.json]`: the board as a scene 2, to the file or to stdout.
pub fn scene_command(args: &[String]) -> i32 {
    let (mut files, mut out) = (Vec::new(), None);
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "-o" | "--out" => out = value(args, &mut i),
            a if a.starts_with('-') => return fail("usage: astar scene IN.kicad_pcb [-o SCENE.json]"),
            a => files.push(a),
        }
        i += 1;
    }
    let [board] = files.as_slice() else { return fail("usage: astar scene IN.kicad_pcb [-o SCENE.json]") };
    let rd = match read(board) {
        Ok(rd) => rd,
        Err(e) => return fail(&e.to_string()),
    };
    for n in &rd.notes {
        eprintln!("astar: board: {}", n);
    }
    // a scene the router would not take is still written: the reason says what to look at
    let checked = rd.to_scene();
    let text = rd.scene_json();
    let written = match out {
        Some(p) => std::fs::write(p, text + "\n").map_err(|e| format!("cannot write {}: {}", p, e)),
        None => {
            println!("{}", text);
            Ok(())
        }
    };
    match (written, checked) {
        (Err(e), _) => fail(&e),
        (_, Err(e)) => fail(&format!("{}: the scene is not one the router takes: {}", board, e)),
        _ => exit::WHOLE,
    }
}

/// `astar lay BOARD.kicad_pcb PLAN.json -o OUT.kicad_pcb [--seed N]`: a plan onto the board it was
/// made for.
pub fn lay_command(args: &[String]) -> i32 {
    const USAGE: &str = "usage: astar lay BOARD.kicad_pcb PLAN.json -o OUT.kicad_pcb [--seed N]";
    let (mut files, mut out, mut seed) = (Vec::new(), None, 0u64);
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "-o" | "--out" => out = value(args, &mut i),
            "--seed" => match value(args, &mut i).and_then(|s| s.parse().ok()) {
                Some(s) => seed = s,
                None => return fail(USAGE),
            },
            a if a.starts_with('-') => return fail(USAGE),
            a => files.push(a),
        }
        i += 1;
    }
    let ([board, plan], Some(out)) = (files.as_slice(), out) else { return fail(USAGE) };
    let done = read(board).and_then(|rd| {
        let text = std::fs::read_to_string(plan).map_err(|e| crate::Error::BadInput(format!("{}: cannot read: {}", plan, e)))?;
        let laid = write(&rd, &text, out, seed)?;
        copy_siblings(board, out).map_err(crate::Error::BadInput)?;
        Ok(laid)
    });
    match done {
        Ok(laid) => {
            for n in &laid.notes {
                eprintln!("astar: note: {}", n);
            }
            eprintln!("astar: {}: {} tracks, {} arcs, {} vias, {} zones laid{}", out, laid.tracks, laid.arcs, laid.vias, laid.zones, if laid.lifted > 0 { format!(", {} lifted", laid.lifted) } else { String::new() });
            exit::WHOLE
        }
        Err(e) => fail(&e.to_string()),
    }
}

/// `astar ties IN.kicad_pcb [--taps PIN=PAD[,...]]`: the ties the board's pads ask for (`passes::ties`),
/// found as on the board with none of its tracks: one line a tie, `REF.NUM REF.NUM NET into|beside`,
/// the pin first that goes into the pad it points at. What lifts copper at those pads to lay it again
/// (pcb reroute --ties) asks here which pads they are.
pub fn ties_command(args: &[String]) -> i32 {
    let mut cfg = Cfg::default();
    let mut board = None;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--taps" => {
                i += 1;
                let Some(spec) = args.get(i) else { return fail("astar ties IN.kicad_pcb [--taps PIN=PAD[,...]]") };
                for one in spec.split(',').filter(|s| !s.is_empty()) {
                    match one.split_once('=') {
                        Some((pin, pad)) => cfg.taps.push((pin.to_string(), pad.to_string())),
                        None => return fail("--taps takes PIN=PAD, each REF.NUM, with commas between"),
                    }
                }
            }
            a if a.starts_with('-') || board.is_some() => return fail("astar ties IN.kicad_pcb [--taps PIN=PAD[,...]]"),
            a => board = Some(a),
        }
        i += 1;
    }
    let Some(board) = board else { return fail("astar ties IN.kicad_pcb [--taps PIN=PAD[,...]]") };
    let made = read(board).and_then(|rd| rd.to_scene()).and_then(|mut sc| {
        crate::route::check(&sc, &cfg).map_err(Error::BadInput)?;
        crate::route::ask(&mut sc, &cfg);
        // (the board's own tracks and vias are not in a tie's way: it is asked what the pads want)
        sc.copper.tracks.retain(|t| t.locked || t.drawn);
        sc.copper.vias.retain(|v| v.locked);
        let mut r = crate::route::Router::new(sc, cfg.clone()).map_err(Error::BadInput)?;
        r.ties_bare = true;
        r.build_ties();
        Ok(r)
    });
    match made {
        Ok(r) => {
            for &(a, b, into) in &r.tie_pads {
                let (pa, pb) = (&r.sc.pads[a], &r.sc.pads[b]);
                println!("{}.{} {}.{} {} {}", pa.ref_, pa.num, pb.ref_, pb.num, r.sc.nets[pa.net as usize].name, if into { "into" } else { "beside" });
            }
            exit::WHOLE
        }
        Err(e) => fail(&e.to_string()),
    }
}

/// Where the board form of `astar route` puts things.
pub struct BoardRun<'a> {
    pub board: &'a str,
    pub out: &'a str,
    /// the plan and the scene are written too when asked
    pub plan: Option<&'a str>,
    pub scene: Option<&'a str>,
    pub seed: u64,
    pub strict: bool,
}

/// `astar route IN.kicad_pcb -o OUT.kicad_pcb`: the board read, routed, written, its sibling files
/// copied. The exit code is the scene form's.
pub fn route_board(run: &BoardRun, cfg: &Cfg) -> i32 {
    let t0 = Instant::now();
    let rd = match read(run.board) {
        Ok(rd) => rd,
        Err(e) => return fail(&e.to_string()),
    };
    for n in &rd.notes {
        eprintln!("astar: board: {}", n);
    }
    if let Some(p) = run.scene {
        if let Err(e) = std::fs::write(p, rd.scene_json() + "\n") {
            return fail(&format!("cannot write {}: {}", p, e));
        }
    }
    let sc = match rd.to_scene() {
        Ok(sc) => sc,
        Err(e) => return fail(&format!("{}: {}", run.board, e)),
    };
    let asked = sc.clone();
    let read_s = t0.elapsed().as_secs_f64();
    let mut routed = match crate::route(sc, cfg) {
        Ok(r) => r,
        Err(e) => return fail(&format!("{}: {}", run.board, e)),
    };
    routed.read_s = read_s;
    routed.seconds = t0.elapsed().as_secs_f64() - read_s;
    let plan = routed.plan();
    if let Some(p) = run.plan {
        if let Err(e) = std::fs::write(p, &plan) {
            return fail(&format!("cannot write {}: {}", p, e));
        }
    }
    let laid = match write(&rd, &plan, run.out, run.seed).and_then(|l| copy_siblings(run.board, run.out).map(|_| l).map_err(crate::Error::BadInput)) {
        Ok(l) => l,
        Err(e) => return fail(&e.to_string()),
    };
    for line in routed.lines(cfg.verbose) {
        eprintln!("{}", line);
    }
    for n in &laid.notes {
        eprintln!("astar: note: {}", n);
    }
    // astar fills no zone: what the written board holds as fill is not what KiCad will make of it
    let pours = asked.copper.zones.iter().filter(|z| z.net != 0 && z.outline.len() >= 3).count();
    if pours + laid.zones > 0 {
        let new = if laid.zones > 0 { format!(" ({} of them drawn by astar, with no fill at all)", laid.zones) } else { String::new() };
        eprintln!("astar: REFILL: {} has {} pours{}, and astar fills none: their fill is as the board came, not round the new copper. Refill before the board is judged or made: kicad-cli pcb drc --refill-zones judges it refilled", run.out, pours + laid.zones, new);
    }
    // the run's word is checked before it is given: the plan against the scene, by the exact check
    let (said, faults) = crate::check::of_run(&rd.scene, &asked, &plan);
    for line in &said {
        eprintln!("{}", line);
    }
    for d in &rd.doubts {
        eprintln!("astar: NOT HELD TO: {}. KiCad's DRC will hold the board to it.", d);
    }
    if faults > 0 {
        return crate::exit::FAULT;
    }
    match routed.exit_code(run.strict) {
        crate::exit::WHOLE if !rd.doubts.is_empty() => crate::exit::UNSURE,
        code => code,
    }
}

/// Where copper that moved as it is stands too near what stays, one line a place.
fn rigid_stand(r: &crate::route::Router, rigid: &[super::scoot::Rigid]) -> Vec<String> {
    let mut out = Vec::new();
    for c in rigid {
        let Some(net) = r.sc.nets.iter().position(|n| n.name == c.net) else { continue };
        let layers: Vec<usize> = match c.layer {
            Some(l) => vec![l],
            None => (0..r.sc.layers.len()).collect(),
        };
        for l in layers {
            if !r.piece_clear(c.a, c.b, c.half - 1e-4, net as u16, l) {
                let mid = ((c.a.0 + c.b.0) / 2.0, (c.a.1 + c.b.1) / 2.0);
                let by = r.fixed_near(mid, l, net as u16, 2);
                out.push(format!("copper of {} that moved with it stands too near {} at {:.2},{:.2}@{}", c.net, if by.is_empty() { "other copper".to_string() } else { by.join(" and ") }, mid.0, mid.1, r.sc.layers[l]));
            }
        }
    }
    out.sort();
    out.dedup();
    out
}

/// `astar scoot`: a part, or a stretch of a track, moved aside with the copper on it kept joined
/// (`scoot`). The tracks it cuts are laid again by the router; where a short cut leaves no way a
/// longer one is tried, and where none does nothing is written: exit 1.
/// `astar scoot`: a part is moved as it is where that can be done, which changes the least copper
/// (`scoot_strict`). Where it cannot, the part is moved all the same and the copper round its pads,
/// where they were and where they are, is lifted and laid again (`io::free`). The board is written
/// whole or not at all. A stretch of a track is only ever moved as it is.
pub fn scoot_command(args: &[String]) -> i32 {
    let code = scoot_strict(args);
    let flag = |name: &str| args.iter().position(|a| a == name).and_then(|i| args.get(i + 1));
    let (Some(part), Some(by), Some(out)) = (flag("--part"), flag("--by").and_then(|v| crate::route::guide::place_of(v)), flag("-o").or(flag("--out"))) else { return code };
    // (the flags that take a value, to find the board among the rest)
    let takes = ["-o", "--out", "--plan", "--part", "--by", "--lead", "--seed", "--over", "--net", "--at", "--closed"];
    let board = (0..args.len()).find(|&i| !args[i].starts_with('-') && (i == 0 || !takes.contains(&args[i - 1].as_str())));
    let Some(board) = board.map(|i| args[i].as_str()) else { return code };
    if code != exit::OPEN {
        return code;
    }
    eprintln!("astar: scoot: {} could not move as it is (the lines above say what stood in the way): it is moved all the same and the copper round its pads lifted and laid again", part);
    let seed = flag("--seed").and_then(|s| s.parse::<u64>().ok()).unwrap_or(0);
    let run = BoardRun { board, out, plan: None, scene: None, seed, strict: false };
    let ask = super::free::Ask { moved: Some((part.clone(), (by.0, by.1))), whole_or_nothing: true, ..Default::default() };
    let mut cfg = Cfg::default();
    cfg.verbose = args.iter().any(|a| a == "-v" || a == "--verbose");
    cfg.closed = flag("--closed").map_or(Vec::new(), |v| v.split(',').filter(|n| !n.is_empty()).map(str::to_string).collect());
    let freed = super::free::free_board(&run, &cfg, &ask);
    match freed {
        exit::WHOLE | exit::UNSURE => eprintln!("astar: scoot: {} moved {}, {} mm, with the copper round it laid again", part, by.0, by.1),
        _ => eprintln!("astar: scoot: {} cannot be moved {}, {} mm (the astar: free lines above say why); {} is not written", part, by.0, by.1, out),
    }
    freed
}

/// A part or a stretch of track moved as it is, or refused (exit 1, nothing written).
fn scoot_strict(args: &[String]) -> i32 {
    const USAGE: &str = "usage: astar scoot IN.kicad_pcb -o OUT.kicad_pcb --part REF --by DX,DY [--lead MM]
       astar scoot IN.kicad_pcb -o OUT.kicad_pcb --net NET --at X,Y[@LAYER] --by DX,DY [--over MM] [--lead MM]
       [--plan PLAN.json] [--seed N] [--closed LAYER[,LAYER]] [-v]";
    let (mut files, mut out, mut plan_out, mut seed, mut verbose) = (Vec::new(), None, None, 0u64, false);
    let mut closed: Vec<String> = Vec::new();
    let (mut part, mut net, mut at, mut by, mut over, mut lead): (Option<&str>, Option<&str>, Option<(f64, f64, Option<String>)>, Option<(f64, f64)>, f64, Option<f64>) = (None, None, None, None, 2.0, None);
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "-o" | "--out" => out = value(args, &mut i),
            "--plan" => plan_out = value(args, &mut i),
            "--part" => part = value(args, &mut i),
            "--net" => net = value(args, &mut i),
            "--closed" => match value(args, &mut i) {
                Some(v) => closed = v.split(',').filter(|n| !n.is_empty()).map(str::to_string).collect(),
                None => return fail(USAGE),
            },
            "--at" => match value(args, &mut i).and_then(crate::route::guide::place_of) {
                Some(p) => at = Some(p),
                None => return fail(USAGE),
            },
            "--by" => match value(args, &mut i).and_then(crate::route::guide::place_of) {
                Some((x, y, None)) => by = Some((x, y)),
                _ => return fail(USAGE),
            },
            a @ ("--over" | "--lead" | "--seed") => match value(args, &mut i).and_then(|s| s.parse::<f64>().ok()).filter(|v| *v >= 0.0) {
                Some(v) if a == "--over" => over = v,
                Some(v) if a == "--lead" => lead = Some(v),
                Some(v) => seed = v as u64,
                None => return fail(USAGE),
            },
            "-v" | "--verbose" => verbose = true,
            a if a.starts_with('-') => return fail(USAGE),
            a => files.push(a),
        }
        i += 1;
    }
    let ([board], Some(out), Some(by)) = (files.as_slice(), out, by) else { return fail(USAGE) };
    let what = match (part, net, at) {
        (Some(p), None, None) => super::scoot::What::Part(p.to_string()),
        (None, Some(n), Some((x, y, layer))) => super::scoot::What::Stretch { net: n.to_string(), at: (x, y), layer, over },
        _ => return fail(USAGE),
    };
    let step = (by.0 * by.0 + by.1 * by.1).sqrt();
    if step < 1e-9 {
        return fail("astar scoot: --by is no step at all");
    }
    let rd = match read(board) {
        Ok(rd) => rd,
        Err(e) => return fail(&e.to_string()),
    };
    let sc = match rd.to_scene() {
        Ok(sc) => sc,
        Err(e) => return fail(&format!("{}: {}", board, e)),
    };
    let file = std::path::Path::new(board).file_name().map_or(String::new(), |f| f.to_string_lossy().into_owned());
    // a track is cut far enough back to turn aside by the step and come back: twice the step, a
    // millimetre at least; twice as far each time that leaves no way
    let base = lead.unwrap_or((2.0 * step).max(1.0));
    let mut lead = base;
    let mut why: Vec<String> = Vec::new();
    for _ in 0..5 {
        let sco = match super::scoot::edit(&rd, &sc, &what, by, lead) {
            Ok(s) => s,
            // (a longer cut than the track has room for: what stood in the shorter one's way is the answer)
            Err(_) if !why.is_empty() => break,
            Err(e) => return fail(&format!("scoot: {}", e)),
        };
        let rd2 = match super::project::Project::beside(board).and_then(|pro| super::scene::from_text(sco.text.clone(), pro, &file)) {
            Ok(r) => r,
            Err(e) => return fail(&format!("scoot: the board as moved: {}", e)),
        };
        let sc2 = match rd2.to_scene() {
            Ok(s) => s,
            Err(e) => return fail(&format!("scoot: the board as moved: {}", e)),
        };
        let mut cfg = Cfg::default();
        cfg.verbose = verbose;
        cfg.closed = closed.clone();
        cfg.nets = sco.nets.clone();
        cfg.guides = sco.guides.clone();
        let mut faults: Vec<String> = match &what {
            super::scoot::What::Part(p) => super::scoot::pads_stand(&sc2, p),
            _ => Vec::new(),
        };
        let said = |cut: f64| match &what {
            super::scoot::What::Part(p) => format!("astar: scoot: {} moved {}, {} mm: {} tracks cut {:.2} mm back and laid again, {} pieces of copper moved with it", p, by.0, by.1, sco.cut, cut, sco.moved),
            super::scoot::What::Stretch { net, at, .. } => format!("astar: scoot: {} at ({}, {}): a stretch of its track moved {}, {} mm ({} pieces), cut {:.2} mm back at {} and laid again", net, at.0, at.1, by.0, by.1, sco.moved, cut, if sco.cut == 1 { "its one held end".to_string() } else { format!("{} ends", sco.cut) }),
        };
        if sco.guides.is_empty() {
            // nothing to lay: the board as moved is the board, when what moved stands clear
            let mut s = sc2.clone();
            let built = crate::route::check(&s, &cfg).map_err(Error::BadInput).and_then(|_| {
                crate::route::ask(&mut s, &cfg);
                crate::route::Router::new(s, cfg.clone()).map_err(Error::BadInput)
            });
            match &built {
                Ok(r) => faults.extend(rigid_stand(r, &sco.rigid)),
                Err(e) => return fail(&format!("scoot: the board as moved: {}", e)),
            }
            if faults.is_empty() {
                if let Err(e) = std::fs::write(out, &sco.text).map_err(|e| e.to_string()).and_then(|_| copy_siblings(board, out).map(|_| ())) {
                    return fail(&format!("cannot write {}: {}", out, e));
                }
                eprintln!("{}", said(lead));
                // (copper that lies in an area that keeps its net out, where it moved to or as the
                // board came: said, as a route says it)
                return match built.as_ref().ok().and_then(|r| r.stands_shut()) {
                    Some((_, _, text)) => {
                        eprintln!("astar: IN AN AREA: {}", text);
                        exit::UNSURE
                    }
                    None => exit::WHOLE,
                };
            }
            why = faults;
            if sco.whole {
                break;
            }
            lead *= 2.0;
            continue;
        }
        let routed = match crate::route(sc2.clone(), &cfg) {
            Ok(r) => r,
            Err(e) => return fail(&format!("scoot: the board as moved: {}", e)),
        };
        let plan = routed.plan();
        faults.extend(rigid_stand(&routed.router, &sco.rigid));
        let lines = routed.lines(verbose);
        let (checked, found) = crate::check::of_run(&rd2.scene, &sc2, &plan);
        let laid = routed.router.guided.iter().all(|g| g.laid.is_some());
        if laid && faults.is_empty() && found == 0 {
            if let Some(p) = plan_out {
                if let Err(e) = std::fs::write(p, &plan) {
                    return fail(&format!("cannot write {}: {}", p, e));
                }
            }
            if let Err(e) = write(&rd2, &plan, out, seed).and_then(|l| copy_siblings(board, out).map(|_| l).map_err(Error::BadInput)) {
                return fail(&e.to_string());
            }
            for l in lines.iter().chain(checked.iter()) {
                eprintln!("{}", l);
            }
            eprintln!("{}", said(lead));
            if sc2.copper.zones.iter().any(|z| z.net != 0 && z.outline.len() >= 3) {
                eprintln!("astar: REFILL: {} has pours, and astar fills none: their fill is as the board came, not round what moved. Refill before the board is judged or made", out);
            }
            return routed.exit_code(false);
        }
        why = lines.into_iter().filter(|l| l.starts_with("astar: guide:") && l.contains("not laid")).chain(faults).chain(if found > 0 { checked } else { Vec::new() }).collect();
        if sco.whole {
            break;
        }
        lead *= 2.0;
    }
    for l in &why {
        eprintln!("{}", if l.starts_with("astar:") { l.clone() } else { format!("astar: scoot: {}", l) });
    }
    eprintln!("astar: scoot: not done: {} is not written", out);
    exit::OPEN
}
