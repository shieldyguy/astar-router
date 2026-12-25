//! Free: a pad the route leaves shut in gets the copper round it lifted and laid again.
//!
//! ```text
//! astar free IN.kicad_pcb -o OUT.kicad_pcb [--pin REF.NUM[,REF.NUM]] [--reach MM] [astar route's flags]
//! ```
//!
//! 1. The board is routed as it stands, the once (`Cfg::once`), and what that joins is kept. The pads it leaves unjoined are the
//!    pads to free (`--pin` names them instead, and nothing is routed first).
//! 2. Round each such pad the copper within a reach is lifted, whichever net's it is and whoever laid
//!    it (`scoot::lift_window`: a track is cut where it crosses the reach and its stump stays; a tap's
//!    run in its keep-out stays).
//! 3. That patch is routed again: the nets that lost copper and the pads' own nets find their ways
//!    together, by the route's own negotiation. No other net gets copper, and nothing outside the reach
//!    has changed.
//! 4. The first reach is 2 mm. A pad still open gets a millimetre more, up to `--reach` (3). A pad open
//!    that was not freed: where its net lost copper to a pad that was, that one reaches further (the net
//!    is open there, not at the far pad the route names); a pad the new copper shut in starts at 2. The board with the fewest pads open is the one written; when lifting joined no
//!    more than the board as routed, that board is.
//!    Where the pads are named (`--pin`, `--move`) the board is taken as it is: a net the route would
//!    count as apart on the board as it came (a pour KiCad fills can join what the route's model of the
//!    fill does not) keeps its copper and is not laid again, since laid again it is wired whole, across
//!    the board; a freed pad's own net is laid all the same, and the run says so. No net that lost no
//!    copper gets any.
//! 5. A pad still open with 3 mm lifted round it wants room, not a route: its place is printed for
//!    `astar scoot`.

use super::cli::BoardRun;
use super::scene::Read;
use super::{copy_siblings, read};
use crate::{exit, Cfg, Routed, Scene};
use std::collections::BTreeMap;

/// What `astar free` is asked beside the route's own flags.
#[derive(Default)]
pub struct Ask {
    /// pads to free, `REF.NUM`; none: the pads the route leaves open
    pub pins: Vec<String>,
    /// the longest reach, mm
    pub reach: Option<f64>,
    /// a part moved first, by (dx, dy) mm: its pads are freed where they were and where they are
    pub moved: Option<(String, (f64, f64))>,
    /// nothing is written where a pad is left open (a scoot's way: the board whole, or as it was)
    pub whole_or_nothing: bool,
    /// `astar move`: these parts moved as one, and the copper round their pads laid again, the once
    pub shift: Option<(Vec<String>, super::scoot::Shift)>,
    /// `astar move --laid-first`: the nets the move is for are laid first, through standing copper
    pub laid_first: bool,
    /// `astar move --again`: nets (by name) and pads (REF.NUM) laid again in the first round, the rest standing
    pub again: Vec<String>,
}

fn pad_name(sc: &Scene, p: usize) -> String {
    format!("{}.{}", sc.pads[p].ref_, sc.pads[p].num)
}

/// The pads a routed board leaves unjoined. A net with nothing joined gives all its pads: the one
/// counted as joined is as likely the one shut in.
fn open_pads(routed: &Routed) -> Vec<usize> {
    let r = &routed.router;
    let mut out = Vec::new();
    for j in &r.jobs {
        let all = &r.sc.nets[j.net as usize].pads;
        if !j.done {
            match j.pad {
                Some(p) => out.push(p),
                None => out.extend(all.iter().copied()),
            }
        } else if !j.open.is_empty() {
            if j.pad.is_none() && j.open.len() + 1 >= all.len() {
                out.extend(all.iter().copied());
            } else {
                out.extend(j.open.iter().copied());
            }
        }
    }
    out.sort();
    out.dedup();
    out
}

fn fail(what: &str) -> i32 {
    eprintln!("astar: {}", what);
    exit::BAD_INPUT
}

/// Where parts stand too near what is not their own (`scoot::stands_near`) on a board, and nearer than
/// they stood as the board came (`sc_in`: the same pads in the same order): a pad no nearer to the
/// same copper (the same pad or via, or a track that lies on one the board came with, `Near::same_copper`)
/// than the board came with is the board's own, as a courtyard no further into another's is (`shared`), and is not said. A
/// pad that came short of one thing is held to its clearance against every other. `pads`: only where
/// it is another part's pad.
fn nearer(sc_in: &Scene, sc: &Scene, parts: &[String], pads: bool) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for part in parts {
        let before: Vec<super::scoot::Near> = super::scoot::stands_near(sc_in, part).into_iter().filter(|b| !pads || b.to_pad).collect();
        for n in super::scoot::stands_near(sc, part).into_iter().filter(|n| !pads || n.to_pad) {
            let was = before.iter().filter(|b| n.same_copper(b)).map(|b| b.gap).fold(f64::INFINITY, f64::min);
            if n.gap < was - crate::check::EPS {
                out.push(n.line);
            }
        }
    }
    out.sort();
    out.dedup();
    out
}

/// A board's text read as the board beside `path` is.
fn reread(text: String, path: &str) -> Result<(Read, Scene), String> {
    let file = std::path::Path::new(path).file_name().map_or(String::new(), |f| f.to_string_lossy().into_owned());
    let rd = super::project::Project::beside(path).and_then(|pro| super::scene::from_text(text, pro, &file))?;
    let sc = rd.to_scene().map_err(|e| e.to_string())?;
    Ok((rd, sc))
}

/// A routed board as text: the plan laid on the board it was made for.
fn laid(rd: &Read, routed: &Routed, seed: u64) -> Result<String, String> {
    let plan = crate::json::parse(&routed.plan()).map_err(|e| format!("the plan: {}", e))?;
    super::lay(rd, &plan, seed).map(|(text, _)| text)
}

/// What of a board's copper lies in an area that keeps its net out, in the line a route of the board
/// says it by (`Router::stands_shut`), with nothing routed: for a board that is written as it stands.
/// (The router is built as a route builds it, from the scene as the settings ask it; the settings are
/// ones a route of this run has taken already.)
fn stands_shut(sc: &Scene, cfg: &Cfg) -> Result<Option<String>, String> {
    let mut sc = sc.clone();
    crate::route::ask(&mut sc, cfg);
    Ok(crate::route::Router::new(sc, cfg.clone())?.stands_shut().map(|(_, _, text)| format!("astar: IN AN AREA: {}", text)))
}

/// The nets a read of a board lays copper on (`once`: a route that lays nothing on a board that is
/// joined). `pairs` false: those not joined as the board lies. `pairs` true: those where a stated pair
/// has room for its track now: one whose pads copper that stands joins already, looked at and laid
/// none (`Router::room`), or a bypass pair's own job given its track. No net is parted by that want.
fn lays(r: &crate::Routed, pairs: bool) -> Vec<String> {
    let ro = &r.router;
    let laid = |j: &&crate::route::Job| (!j.tracks.is_empty() || !j.vias.is_empty()) && pairs == (j.kind.name == "bypass");
    let mut v: Vec<String> = ro.jobs.iter().filter(laid).map(|j| j.net).chain(ro.room.iter().filter(|_| pairs).map(|x| ro.sc.pads[x.0].net)).map(|n| ro.sc.nets[n as usize].name.clone()).collect();
    v.sort();
    v.dedup();
    v
}

/// What a board came with, by the route's own read of it: its open nets, the pads that read leaves
/// open (`open_pads`, each by its place among the scene's pads and its name: a move changes neither),
/// its check's finding lines, and the nets a read lays copper on (not joined; a stated pair with room).
struct Came {
    open: Vec<String>,
    pads: Vec<(usize, String)>,
    faults: Vec<String>,
    laid: (Vec<String>, Vec<String>),
}

fn came_of(rd: &Read, sc: &Scene, r: &crate::Routed) -> Came {
    Came { open: r.open_nets().iter().map(|n| n.0.to_string()).collect(), pads: open_pads(r).into_iter().map(|p| (p, pad_name(&r.router.sc, p))).collect(), faults: crate::check::of_run(&rd.scene, sc, &r.plan()).0, laid: (lays(r, false), lays(r, true)) }
}

/// What is written is what is checked: the board as it will be written, read once more by the route
/// (`once`). The lines of what it has that the board did not come with (a net in pieces, a net a
/// route of it lays copper to join, a finding of its own check): with any, nothing is written. And the
/// gains to be had: a stated pair that had no room for its track and has it now, looked for among the
/// pairs that reach into the bounds of the copper that differs from the board as it came (`sc_in`);
/// with them, said the same way, what that copper has that a tree has not (`extras`).
fn read_back(verb: &str, rd3: &Read, sc3: &Scene, once: &Cfg, came: &Came, sc_in: &Scene) -> Result<(Vec<String>, Vec<String>), String> {
    // (a read looks for no pair's way, but within the bounds of the copper that changed: there a pair
    // may have gained room)
    let mut once = once.clone();
    let differs = changed_of(sc_in, sc3);
    once.pairs_at = Some(bounds(&differs.iter().map(|c| c.1).collect::<Vec<_>>()).into_iter().collect());
    let r = crate::route(sc3.clone(), &once).map_err(|e| e.to_string())?;
    let (mut laid, mut gains) = (lays(&r, false), lays(&r, true));
    laid.retain(|n| !came.laid.0.contains(n));
    if !laid.is_empty() || !gains.is_empty() {
        // (was it so as the board came? That board read with the same pairs looked for says: what it
        // lays there too is nothing the change brought)
        let before = crate::route(sc_in.clone(), &once).map_err(|e| e.to_string())?;
        let (b0, b1) = (lays(&before, false), lays(&before, true));
        laid.retain(|n| !b0.contains(n));
        gains.retain(|n| !b1.contains(n));
    }
    let parted = r.open_nets().iter().filter(|n| !came.open.iter().any(|c| c == n.0)).map(|n| format!("astar: {}: the board as it would be written has {} in pieces: {} of its {} pads joined", verb, n.0, n.1, n.2))
        .chain(laid.into_iter().map(|n| format!("astar: {}: the board as it would be written is not whole at {}: a route of it lays copper there", verb, n)))
        .chain(crate::check::of_run(&rd3.scene, sc3, &r.plan()).0.into_iter().filter(|l| l.starts_with("astar:   ") && !came.faults.contains(l)).map(|l| format!("astar: {}: the board as it would be written: {}", verb, l.trim_start_matches("astar:").trim())))
        .collect();
    // (and how it is had: no move lays a pair's track away from where it is, so the net is named to
    // be laid again, where it can be laid again whole)
    let again = whole_again(sc3, &once);
    let mut gains: Vec<String> = gains
        .into_iter()
        .map(|n| {
            let how = if sc3.nets.iter().position(|m| m.name == n).map_or(false, |k| again[k]) { format!(": astar move --again {} on that board does, the net laid again", n) } else { String::new() };
            format!("astar: {}: a gain to be had: a stated pair of {} has room for its track on the board as written, which it had not before; the {} does not lay it{}", verb, n, verb, how)
        })
        .collect();
    // (and what the copper that changed has that a tree has not, where the board came without it)
    let mut nets: Vec<String> = differs.into_iter().map(|c| c.0).collect();
    nets.sort();
    nets.dedup();
    gains.extend(extras(verb, sc_in, sc3, &nets, &again));
    Ok((parted, gains))
}

/// By net: can it be routed again whole (a move's first round, `--again NET`)? One of two pads or more
/// with no pour and no plane, no tap, no near pair the board itself carries, nothing locked and no via
/// that is not through.
fn whole_again(sc: &Scene, cfg: &Cfg) -> Vec<bool> {
    let pad_of = |name: &str| sc.pads.iter().position(|p| format!("{}.{}", p.ref_, p.num) == name);
    let tapped: Vec<u16> = cfg.taps.iter().flat_map(|(a, b)| [a, b]).filter_map(|n| pad_of(n)).map(|p| sc.pads[p].net).collect();
    (0..sc.nets.len())
        .map(|k| {
            sc.nets[k].plane.is_none()
                && !tapped.contains(&(k as u16))
                && !sc.taps.iter().any(|t| sc.pads[t.0].net as usize == k)
                && !sc.near.iter().any(|t| sc.pads[t.0].net as usize == k)
                && !sc.copper.tracks.iter().any(|t| t.net as usize == k && t.locked)
                && !sc.copper.vias.iter().any(|v| v.net as usize == k && (v.locked || v.span.is_some()))
                && sc.nets[k].pads.len() >= 2
                && !sc.copper.zones.iter().any(|z| z.net as usize == k)
        })
        .collect()
}

/// What joins a pad to copper of its own net by the rim alone, on the pad's own layers: a via whose
/// copper lies on the pad with its middle off it (where it stands), or else a track whose copper lies
/// on the pad with its middle line off it (its width, and how far off). `None` where a track's middle
/// line comes onto the pad or a via's middle is in it, and where nothing of the net touches the pad.
enum Rim {
    Via(f64, f64),
    Track(f64, f64),
}

fn rim_of(sc: &Scene, p: usize) -> Option<Rim> {
    let pad = &sc.pads[p];
    if pad.net == 0 {
        return None;
    }
    let (nl, on) = (sc.layers.len(), super::scoot::pad_mask(sc, p));
    let reach = |t: &crate::scene::OldTrack| track_lines(t).iter().map(|s| pad.shape.dist_seg(s.0, s.1)).fold(f64::MAX, f64::min);
    let tracks: Vec<&crate::scene::OldTrack> = sc.copper.tracks.iter().filter(|t| t.net == pad.net && !t.drawn && on >> t.layer & 1 == 1).collect();
    let vias: Vec<&crate::scene::OldVia> = sc.copper.vias.iter().filter(|v| v.net == pad.net && (v.span.map_or(0, |s| s.0)..=v.span.map_or(nl - 1, |s| s.1)).any(|l| on >> l & 1 == 1)).collect();
    if tracks.iter().any(|t| reach(t) <= 0.0) || vias.iter().any(|v| pad.shape.dist(v.x, v.y) <= 0.0) {
        return None;
    }
    if let Some(v) = vias.iter().find(|v| pad.shape.dist(v.x, v.y) <= v.size / 2.0 - crate::check::TOUCH) {
        return Some(Rim::Via(v.x, v.y));
    }
    tracks.iter().find(|t| reach(t) <= t.width / 2.0 - crate::check::TOUCH).map(|t| Rim::Track(t.width, reach(t)))
}

/// How near a net's copper passes a shape that stands on the layers `on` (a bit a layer), edge to
/// edge: its tracks on those layers and its vias through them. `f64::MAX` where it has none there.
fn passes(sc: &Scene, net: u16, shape: &crate::geom::Shape, on: u32) -> f64 {
    let nl = sc.layers.len();
    let tracks = sc.copper.tracks.iter().filter(|t| t.net == net && !t.drawn && on >> t.layer & 1 == 1).map(|t| track_lines(t).iter().map(|s| shape.dist_seg(s.0, s.1)).fold(f64::MAX, f64::min) - t.width / 2.0);
    let vias = sc.copper.vias.iter().filter(|v| v.net == net && (v.span.map_or(0, |s| s.0)..=v.span.map_or(nl - 1, |s| s.1)).any(|l| on >> l & 1 == 1)).map(|v| shape.dist(v.x, v.y) - v.size / 2.0);
    tracks.chain(vias).fold(f64::MAX, f64::min)
}

/// The room a track of a net takes between two coppers: its width and its clearance either side.
fn lane(sc: &Scene, net: u16) -> f64 {
    sc.nets[net as usize].width + 2.0 * sc.rules.clearance.max(sc.nets[net as usize].clearance)
}

/// The pieces of track and the vias on board `a` that are not on board `b` (as `changed_of` tells two
/// pieces apart).
fn gone(a: &Scene, b: &Scene) -> (usize, usize) {
    use crate::scene::PathPiece;
    use std::collections::HashSet;
    let q = |v: f64| (v * 1e4).round() as i64;
    let tracks = |sc: &Scene| -> HashSet<(String, usize, Vec<i64>)> {
        sc.copper.tracks.iter().filter(|t| !t.drawn).flat_map(|t| t.path.iter().map(move |p| (t, p))).map(|(t, p)| (sc.nets[t.net as usize].name.clone(), t.layer, match p {
            PathPiece::Line(v) => v.iter().map(|&x| q(x)).collect(),
            PathPiece::Arc(v) => v.iter().map(|&x| q(x)).collect(),
        })).collect()
    };
    let vias = |sc: &Scene| -> HashSet<(String, i64, i64)> { sc.copper.vias.iter().map(|v| (sc.nets[v.net as usize].name.clone(), q(v.x), q(v.y))).collect() };
    (tracks(a).difference(&tracks(b)).count(), vias(a).difference(&vias(b)).count())
}

/// The copper that differs between two reads of a board (lifted or laid), a box (x0, y0, x1, y1) each
/// piece of track and each via: the bounds of its points.
fn changed(a: &Scene, b: &Scene) -> Vec<(f64, f64, f64, f64)> {
    changed_of(a, b).into_iter().map(|c| c.1).collect()
}

/// `changed`, each box with its net's name.
fn changed_of(a: &Scene, b: &Scene) -> Vec<(String, (f64, f64, f64, f64))> {
    use crate::scene::PathPiece;
    use std::collections::HashSet;
    let q = |v: f64| (v * 1e4).round() as i64;
    let tkey = |sc: &Scene, t: &crate::scene::OldTrack| -> Vec<(String, usize, Vec<i64>)> {
        t.path.iter().map(|p| (sc.nets[t.net as usize].name.clone(), t.layer, match p {
            PathPiece::Line(v) => v.iter().map(|&x| q(x)).collect(),
            PathPiece::Arc(v) => v.iter().map(|&x| q(x)).collect(),
        })).collect()
    };
    let set = |sc: &Scene| -> HashSet<(String, usize, Vec<i64>)> {
        sc.copper.tracks.iter().filter(|t| !t.drawn).flat_map(|t| tkey(sc, t)).chain(sc.copper.vias.iter().map(|v| (sc.nets[v.net as usize].name.clone(), usize::MAX, vec![q(v.x), q(v.y)]))).collect()
    };
    let (sa, sb) = (set(a), set(b));
    sa.symmetric_difference(&sb).map(|k| (k.0.clone(), k.2.chunks(2).map(|c| (c[0] as f64 / 1e4, c[1] as f64 / 1e4)).fold((f64::MAX, f64::MAX, f64::MIN, f64::MIN), |r, (x, y)| (r.0.min(x), r.1.min(y), r.2.max(x), r.3.max(y))))).collect()
}

/// What the copper that changed has that a tree has not and the board came without (`loops`): more
/// loops than it came with, track laid on track of its own net, a via with no track and no pad of its
/// net on it. A line each, said and nothing refused for it; a net that can be laid again whole
/// (`again`) is named as that.
fn extras(verb: &str, sc_in: &Scene, sc3: &Scene, nets: &[String], again: &[bool]) -> Vec<String> {
    let none = std::collections::HashMap::new();
    let mut out = Vec::new();
    for n in nets {
        let Some(k) = sc3.nets.iter().position(|m| m.name == *n) else { continue };
        let was = sc_in.nets.iter().position(|m| m.name == *n).map(|k0| super::loops::of_net(sc_in, k0 as u16, &none));
        let is = super::loops::of_net(sc3, k as u16, was.as_ref().map_or(&none, |w| &w.keys));
        let how = if again[k] { format!(": astar move --again {} on that board lays the net again", n) } else { String::new() };
        let same = |a: (f64, f64), b: (f64, f64)| (a.0 - b.0).hypot(a.1 - b.1) <= 1e-3;
        // (a loop more than the board came with: those closed by track it came without are named. Where
        // none is, that is what is known and said. What made one more of track the board came with is
        // not looked for: a pad or a via that joins such track where none did, or a pad gone from the
        // inside of a way round that was no loop while it stood there)
        let had = was.as_ref().map_or(0, |w| w.loops.len());
        if is.loops.len() > had {
            let list: Vec<String> = is.loops.iter().filter(|l| l.fresh).map(|l| format!("{:.1} mm round within {:.2},{:.2} and {:.2},{:.2}, closed at {:.2},{:.2}@{}", l.len, l.bbox.0, l.bbox.1, l.bbox.2, l.bbox.3, l.at.0, l.at.1, sc3.layers[l.layer])).collect();
            let by = if list.is_empty() { "none closed by track the board came without".to_string() } else { format!("closed by track the board came without: {}", list.join("; ")) };
            out.push(format!("astar: {}: {} has {} loop(s) where the board came with {}; {}{}", verb, n, is.loops.len(), had, by, how));
        }
        // (a stretch of a piece the board came with was there; one of a piece it came without is said,
        // but where the board came with track on track at that place: the same stretch, or one this
        // lies within, as what a cut leaves of two tracks the board came with one on the other does)
        let off = |c: (f64, f64), o: &super::loops::On| crate::geom::seg_seg_dist2(c, c, o.a, o.b).sqrt();
        let within = |t: &super::loops::On, o: &super::loops::On| t.place.0 >= o.place.0 - 1e-3 && t.place.1 >= o.place.1 - 1e-3 && t.place.2 <= o.place.2 + 1e-3 && t.place.3 <= o.place.3 + 1e-3 && off(t.a, o).max(off(t.b, o)) < o.w.max(t.w);
        let came = |t: &super::loops::On| was.as_ref().map_or(false, |w| w.twice.iter().any(|o| o.layer == t.layer && ((same((o.place.0, o.place.1), (t.place.0, t.place.1)) && same((o.place.2, o.place.3), (t.place.2, t.place.3))) || within(t, o))));
        let on: Vec<&super::loops::On> = is.twice.iter().filter(|t| t.fresh && !came(t)).collect();
        if let Some(most) = on.iter().max_by(|a, b| a.len.partial_cmp(&b.len).unwrap()) {
            let stretch = format!("from {:.2},{:.2} to {:.2},{:.2}@{}", most.a.0, most.a.1, most.b.0, most.b.1, sc3.layers[most.layer]);
            let r#where = if on.len() == 1 {
                stretch
            } else {
                let b = bounds(&on.iter().map(|t| t.place).collect::<Vec<_>>()).unwrap_or(most.place);
                format!("in {} stretches within {:.2},{:.2} and {:.2},{:.2}; the longest {:.2} mm {}", on.len(), b.0, b.1, b.2, b.3, most.len, stretch)
            };
            out.push(format!("astar: {}: {} has {:.2} mm of track laid on track of its own that the board came without, {}{}", verb, n, on.iter().map(|t| t.len).sum::<f64>(), r#where, how));
        }
        for v in is.bare.iter().filter(|v| !was.as_ref().map_or(false, |w| w.bare.iter().any(|o| same(*o, **v)))) {
            out.push(format!("astar: {}: {} has a via with no track and no pad of its net on it, which the board came without, at {:.2},{:.2}{}", verb, n, v.0, v.1, how));
        }
    }
    out
}

/// The bounds of boxes taken together: none of none.
/// Where a move leaves a moved part's courtyard further into another's than the board came with, a
/// line a pair, by KiCad's own reading: courtyards on the same side of the board, and one into
/// another by no more than 0.01 mm passes (its check draws each in by 0.005 mm before it compares two).
fn shared(verb: &str, was: &[(String, bool, Vec<Vec<(f64, f64)>>)], is: &[(String, bool, Vec<Vec<(f64, f64)>>)], moved: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    for (k, (name, back, g)) in is.iter().enumerate().filter(|(_, y)| moved.contains(&y.0)) {
        for (j, (other, _, h)) in is.iter().enumerate().filter(|(_, y)| y.1 == *back && y.0 != *name) {
            // (two moved parts are asked the once)
            if moved.contains(other) && j < k {
                continue;
            }
            // (a nanometre is KiCad's least: no more than that over what passes is not over it)
            let d = super::num::into(g, h);
            if d <= 0.01 + 1e-6 {
                continue;
            }
            let of = |n: &String| was.iter().find(|y| y.0 == *n && y.1 == *back).map(|y| &y.2);
            let before = of(name).zip(of(other)).map_or(0.0, |(g0, h0)| super::num::into(g0, h0));
            if d <= before + 1e-6 {
                continue;
            }
            let then = if before <= 0.01 + 1e-6 { "which it was not before the move".to_string() } else { format!("{:.3} mm before the move", before) };
            out.push(format!("astar: {}: {}'s courtyard is {:.3} mm into {}'s, {}", verb, name, d, other, then));
        }
    }
    out
}

fn bounds(v: &[(f64, f64, f64, f64)]) -> Option<(f64, f64, f64, f64)> {
    v.iter().copied().reduce(|r, c| (r.0.min(c.0), r.1.min(c.1), r.2.max(c.2), r.3.max(c.3)))
}

/// `astar move`: parts moved as one body, and the route begun again from the board as it lies.
///
/// The parts go where they are told (`scoot::move_parts`), with the vias in their pads. What comes up
/// is the least that closes, of three lifts (`move_as`), and a line says where more was needed.
///
/// The least: only the copper at the moved pads. Of a moved pad's own net, the track that stood on
/// the pad where it stood (its middle line in the pad's own shape; a via stays). Of every other net,
/// what lies in the pad's circle where it stands (`at_new` in `move_as`). Each net cut is joined again by its own
/// job from what stands of it, so it keeps its order; every net stands as it lies, its copper its
/// job's own (`route::warm`), and one a net is laid through gives way by that stretch alone
/// (`route::tear`). What the routing leaves ending on nothing is trimmed, with what it laid on track
/// of its own net (`scoot::trim_moved`).
///
/// Where that leaves a pad open, the nets the move unsettles are lifted whole and routed in the first
/// round: the moved pads' own, those with copper in the pads' circles where they stand,
/// those that go the long way with a moved pad on their straight way (`report::inway`), those the board came with open.
/// Every other net with no pour, plane, tap or pair stands as it lies and is lifted and routed again
/// only where the rounds lay a net through it: first each standing pad's leg as its own job
/// (`net_legs`), then with no legs. Fixed copper (a net with a pour, a plane, a tap or a pair; one
/// with a stated near or bypass pair that the move does not unsettle) is cut only where a moved pad
/// stood or stands. A net never lifted is written back to the byte.
/// Nothing is written where a moved pad stands on another part's pad, a pad is left open, what moved
/// stands too near what stayed, or astar's check finds fault: exit 1 (4 for the check), and the lines
/// say which. `--plan` gets the route's plan, the stated pairs' rows in it.
pub fn move_board(run: &BoardRun, cfg: &Cfg, parts: &[String], how: &super::scoot::Shift, reach: Option<f64>, laid_first: bool, again: &[String]) -> i32 {
    // (a part named twice is one part)
    let mut once: Vec<String> = Vec::new();
    for p in parts {
        if !once.contains(p) {
            once.push(p.clone());
        }
    }
    let parts = &once[..];
    let begun = match begin(run, cfg, parts, how) {
        Ok(b) => b,
        Err(code) => return code,
    };
    // What comes up, the least first: the copper at the moved pads and no more; then the nets the move
    // unsettles whole, each standing pad's leg its own job; then those nets with no legs. A move that
    // does not close with the less is routed again with the more, and the line says so. (`--laid-first`
    // asks for the nets whole; with no part moved there is nothing at a pad to cut.)
    let said = ["with only the copper at the moved pads lifted the move does not close ({}); routed again with the nets it unsettles lifted whole", "with each pad's leg its own job the move does not close ({}); routed again with every net whole"];
    // A lift is routed again where a pair it lays again asks more of it (`Also`): where the board
    // leaves the pair no way, the nets with track or a via on the rim of what its tracks can reach
    // come up with it; a pair the move itself took up that has no way as a pair is cut and joined as
    // its nets are, and what came up for it stands again. What is asked is kept from lift to lift: a
    // net that came up for a pair comes up at a later lift where that pair is in its first round.
    let mut also = Also::default();
    // (a lift routed again is cut as it was: the cut is the lift's, and asks nothing of what comes up)
    let mut cut: Option<(usize, Cut)> = None;
    let mut at = |lift: usize, mut shut: Option<&mut Option<String>>| -> i32 {
        loop {
            let mut wants = Also::default();
            let code = move_as(run, cfg, &begun, parts, reach, laid_first, again, lift, &also, &mut wants, &mut cut, shut.as_mut().map(|s| &mut **s));
            if wants.up.is_empty() && wants.apart.is_empty() {
                return code;
            }
            let mut pairs: Vec<&String> = wants.up.iter().map(|x| &x.0).collect();
            pairs.dedup();
            for pair in pairs {
                let nets: Vec<&str> = wants.up.iter().filter(|x| x.0 == *pair).map(|x| x.1.as_str()).collect();
                // (the nets on that rim that are not laid again whole stay, and are said: those that
                // come up are not all that is there)
                let stay: Vec<&str> = wants.stay.iter().filter(|x| x.0 == *pair).map(|x| x.1.as_str()).collect();
                let (those, too) = if stay.is_empty() {
                    (if nets.len() == 1 { "that net".to_string() } else { "those nets".to_string() }, String::new())
                } else {
                    (nets.join(", "), format!(", and of {}, not laid again whole", stay.join(", ")))
                };
                eprintln!("astar: move: {} and its mate, laid again as a pair: what stays on the board leaves the two tracks no way, with track or a via of {} on the rim of what they can reach{}: routed again with {} laid again whole too", pair, nets.join(", "), too, those);
            }
            for (pair, why) in &wants.apart {
                // (what came up for this pair, and for no other, stands again)
                let mut back: Vec<&str> = also.up.iter().filter(|x| x.0 == *pair && !also.up.iter().any(|y| y.0 != *pair && y.1 == x.1)).map(|x| x.1.as_str()).collect();
                back.sort();
                back.dedup();
                let stand = if back.is_empty() { String::new() } else { format!("; {}, that came up for it, {} again", back.join(", "), if back.len() == 1 { "stands" } else { "stand" }) };
                eprintln!("astar: move: {} and its mate are not laid again as a pair ({}): routed again with the pair cut at the moved pads and joined as its two nets{}", pair, why, stand);
                also.up.retain(|x| x.0 != *pair);
            }
            also.up.extend(wants.up);
            also.apart.extend(wants.apart);
        }
    };
    for lift in if laid_first || parts.is_empty() { 1 } else { 0 }..2 {
        let mut shut: Option<String> = None;
        let code = at(lift, Some(&mut shut));
        match shut {
            None => return code,
            Some(why) => eprintln!("astar: move: {}", said[lift].replace("{}", &why)),
        }
    }
    at(2, None)
}

/// What a lift of a move cuts off the board before it routes: where the moved pads stood, where they
/// stand, what they stand on now, and with the least what lies in their reach.
type Cut = (super::scoot::Lifted, super::scoot::Lifted, super::scoot::Lifted, Option<super::scoot::Lifted>);

/// What a routing of a move asks more of for the pairs it lays again, and the move is routed again
/// with (`move_board`).
#[derive(Default)]
struct Also {
    /// a pair, by its first net, that the board left no way; a net with track or a via that stays on
    /// the rim of what its two tracks can reach (`Router::shut_by`); and the lift that asked. The net
    /// comes up whole with the pair: at that lift, and at a later one where the pair is in its first
    /// round
    up: Vec<(String, String, usize)>,
    /// a pair, and a net on that rim that is not laid again whole: it stays, and the move's line
    /// says so (said the once, not kept)
    stay: Vec<(String, String)>,
    /// a pair the board carries side by side that the move took up and found no way for as a pair, by
    /// its first net, with what its line said: it is cut at the moved pads and joined as its nets are
    apart: Vec<(String, String)>,
}

/// What every lift of a move begins from: the board as it came, the board with the parts moved, and
/// what the route's own read of the board as it came says of it.
struct Begun {
    t0: std::time::Instant,
    names: String,
    rd_in: Read,
    sc_in: Scene,
    /// (REF.NUM, where it was, where it is)
    pads: Vec<(String, (f64, f64), (f64, f64))>,
    /// which pad of the scene each of those is (`scoot::Moved::idx`)
    idx: Vec<usize>,
    rd0: Read,
    sc0: Scene,
    /// the courtyards the move puts further into another's
    yards: Vec<String>,
    /// the route's flags for a read of a whole board (`Cfg::once`, no pair looked for)
    whole_board: Cfg,
    /// the stated pairs with a track, as the board came
    had: BTreeMap<String, Vec<String>>,
    /// the nets that went the long way round, as the board came
    detours: Vec<crate::report::inway::Row>,
    came: Came,
    /// the pairs the board carries side by side as it came, each by its two nets, with how far
    /// (`route::carried`, mm)
    carried: Vec<(String, String, f64)>,
}

/// The parts moved (`scoot::move_parts`) and the board as it came read by the route. Err: the exit,
/// its lines said (a moved pad on another part's pad; a board that cannot be read).
fn begin(run: &BoardRun, cfg: &Cfg, parts: &[String], how: &super::scoot::Shift) -> Result<Begun, i32> {
    let t0 = std::time::Instant::now();
    let tick = |what: &str| {
        if cfg.verbose {
            eprintln!("astar: move: {:7.2} s: {}", t0.elapsed().as_secs_f64(), what);
        }
    };
    let names = if parts.is_empty() { "nothing".to_string() } else { parts.join(" ") };
    let rd_in = read(run.board).map_err(|e| fail(&e.to_string()))?;
    let sc_in = rd_in.to_scene().map_err(|e| fail(&format!("{}: {}", run.board, e)))?;
    tick("the board read");
    let moved = super::scoot::move_parts(&rd_in, &sc_in, parts, how).map_err(|e| fail(&format!("move: {}", e)))?;
    let (rd0, sc0) = reread(moved.text, run.board).map_err(|e| fail(&format!("move: the board with {} moved: {}", names, e)))?;
    let yards = shared("move", &rd_in.yards, &rd0.yards, parts);
    // (against the board as it came: a pad that stood as near another part's pad before is not kept back)
    let on_pads = nearer(&sc_in, &sc0, parts, true);
    if !on_pads.is_empty() {
        for l in on_pads.iter().chain(&yards) {
            eprintln!("{}", l);
        }
        eprintln!("astar: move: {} would stand on another part's pads there: {} is not written", names, run.out);
        return Err(exit::OPEN);
    }
    tick("the parts moved and the board read again");
    // The board as it came, read by the route itself (it lays nothing on a board that is joined): which
    // stated pairs have their track, which nets go the long way round what (`report::inway`), and which
    // were open.
    let mut whole_board = cfg.clone();
    whole_board.once = true;
    whole_board.pairs_at = Some(Vec::new());
    let (had, detours, came) = match crate::route(sc_in.clone(), &whole_board) {
        Ok(r) => (pair_tracks(&r.plan()), crate::report::inway::rows(&r.router), came_of(&rd_in, &sc_in, &r)),
        Err(e) => return Err(fail(&format!("move: the board as it came: {}", e))),
    };
    tick("the board as it came read by the route");
    // (said first: what the move then lays on these nets is the board's own want, not the move's)
    if !came.open.is_empty() || !came.laid.0.is_empty() {
        let mut v: Vec<String> = came.open.iter().map(|n| format!("{} (open)", n)).chain(came.laid.0.iter().filter(|n| !came.open.contains(n)).map(|n| format!("{} (a pad without its way to the rest)", n))).collect();
        v.sort();
        eprintln!("astar: move: the board as it came was not whole: {}", v.join(", "));
    }
    let carried = (0..sc_in.pairs.len()).map(|i| (i, crate::route::carried(&sc_in, i))).filter(|x| x.1 > 0.0).map(|(i, mm)| (sc_in.nets[sc_in.pairs[i].p as usize].name.clone(), sc_in.nets[sc_in.pairs[i].n as usize].name.clone(), mm)).collect();
    Ok(Begun { t0, names, rd_in, sc_in, pads: moved.pads, idx: moved.idx, rd0, sc0, yards, whole_board, had, detours, came, carried })
}

/// `move_board` at one of its three lifts: 0 the least, the copper at the moved pads; 1 the nets the
/// move unsettles whole with the standing nets' legs as their pads' own jobs; 2 those nets with no
/// legs. Where the move does not close and there is more to lift, `shut` gets why, and its lines are
/// not said.
fn move_as(run: &BoardRun, cfg: &Cfg, begun: &Begun, parts: &[String], reach: Option<f64>, laid_first: bool, again: &[String], lift: usize, also: &Also, wants: &mut Also, kept_cut: &mut Option<(usize, Cut)>, shut: Option<&mut Option<String>>) -> i32 {
    let (least, with_legs, with_more) = (lift == 0, lift == 1, shut.is_some());
    let (t0, names, rd_in, sc_in, rd0, sc0) = (begun.t0, &begun.names, &begun.rd_in, &begun.sc_in, &begun.rd0, &begun.sc0);
    let (moved_pads, yards, whole_board, had, detours, came) = (&begun.pads, &begun.yards, &begun.whole_board, &begun.had, &begun.detours, &begun.came);
    let tick = |what: &str| {
        if cfg.verbose {
            eprintln!("astar: move: {:7.2} s: {}", t0.elapsed().as_secs_f64(), what);
        }
    };
    let came_open = &came.open;
    // (how far a pad's copper reaches from its place, whichever way the part is turned: the farthest
    // corner of its box from its place, which a pad hung off its anchor, a tab, is not centred on)
    let corner = |p: &crate::scene::Pad| {
        let b = p.shape.bbox();
        [(b.0, b.1), (b.2, b.1), (b.0, b.3), (b.2, b.3)].iter().map(|q| (q.0 - p.x).hypot(q.1 - p.y)).fold(0.0, f64::max)
    };
    let pad_of = |sc: &Scene, name: &str| sc.pads.iter().position(|p| format!("{}.{}", p.ref_, p.num) == name);
    let net_at = |name: &str| sc0.nets.iter().position(|m| m.name == name);
    // A net that can be routed again whole: one with no pour and no plane, no tap, nothing
    // locked and no via that is not through. Every other net's copper is fixed. Of these, a net the run
    // states no tap, near pair or bypass pair on can stand as its job's own copper (`route::warm`) and
    // give way in the rounds; one with a stated pair is routed again only in the first round, with its
    // pairs' jobs, and is fixed copper otherwise.
    // (the nets the run states a tap, a near pair or a bypass pair on: their copper is other jobs' too)
    let stated: Vec<u16> = cfg.taps.iter().chain(cfg.near.iter()).chain(cfg.bypass.iter()).flat_map(|(a, b)| [a, b]).filter_map(|n| pad_of(&sc0, n)).map(|p| sc0.pads[p].net).chain(sc0.pairs.iter().flat_map(|p| [p.p, p.n])).collect();
    let poured = |k: usize| sc0.copper.zones.iter().any(|z| z.net as usize == k);
    let free_at = whole_again(&sc0, cfg);
    let free = |name: &str| net_at(name).map_or(false, |k| free_at[k]);
    // the pads that did move, their nets, and the circles about them
    let rows: Vec<usize> = (0..moved_pads.len()).filter(|&k| (moved_pads[k].1 .0 - moved_pads[k].2 .0).hypot(moved_pads[k].1 .1 - moved_pads[k].2 .1) > 1e-9).collect();
    let went: Vec<&(String, (f64, f64), (f64, f64))> = rows.iter().map(|&k| &moved_pads[k]).collect();
    // (which pad each is: the pad of that place among the scene's, not the first of its name. A
    // footprint may have several pads of one name, a tab numbered as its pin, a shell's four. The
    // board read again has its pads in the same order)
    let moved_pad = |sc: &Scene, k: usize| -> Option<usize> {
        let name = &went[k].0;
        begun.idx.get(rows[k]).copied().filter(|&p| sc.pads.get(p).map_or(false, |q| format!("{}.{}", q.ref_, q.num) == *name)).or_else(|| pad_of(sc, name))
    };
    let mut own: Vec<String> = (0..went.len()).filter_map(|k| moved_pad(&sc_in, k)).filter(|&p| sc_in.pads[p].net != 0).map(|p| sc_in.nets[sc_in.pads[p].net as usize].name.clone()).collect();
    own.sort();
    own.dedup();
    let is_moved = |pad: &str| went.iter().any(|(name, _, _)| name == pad);
    // (the least: a pad is in the way of copper on its own layers only, and a track on the other side
    // of the board from a pad on one side stays as it lies. Where more is lifted the reach is through
    // the board: what is under a pad comes up with what is on its side)
    let mask = |sc: &Scene, p: usize| if least { super::scoot::pad_mask(sc, p) } else { u32::MAX };
    // Copper of a moved pad's own net is not in the pad's way, whether the net is one that can be laid
    // again whole or its copper is fixed. Where the pad stood, the track that stood on it comes up (by
    // its middle line in the pad's own shape) and no via: a via there is the pad's alone, and then it
    // comes up with what else the pad's going leaves on no pad (`lone_of`, below), or other copper of
    // the net ends on it, or it is that copper's way into the net's fill, and it stays for the pad to
    // be joined to again. Where the pad stands, nothing of its own net comes up for standing near it.
    // (`--reach` cuts every net alike where the pad stands; where it stood the cut is of the pad's own
    // net, as without it: `not_own_fixed`, `not_own`.)
    let at_old: Vec<super::scoot::Window> = went.iter().enumerate().filter_map(|(k, (_, old, _))| moved_pad(&sc_in, k).map(|p| match reach {
        Some(r) => (*old, r, mask(sc_in, p), None, None),
        None => (*old, 0.0, mask(sc_in, p), None, Some(sc_in.pads[p].shape.clone())),
    })).collect();
    let own_of = |p: usize| (reach.is_none() && sc_in.pads[p].net != 0).then(|| sc_in.nets[sc_in.pads[p].net as usize].name.clone());
    // (where a pad stands the cut is a circle about its middle, the pad's half diagonal and the most
    // that the copper about it asks of it, at least the board's clearance (`scoot::asks_round`),
    // reached by a track's own copper and a via's, `scoot::Window`: what stands too near the pad by
    // the check's measure comes up and is laid again)
    let at_new: Vec<super::scoot::Window> = went.iter().enumerate().filter_map(|(k, (_, _, new))| moved_pad(&sc_in, k).map(|p| {
        let c = corner(&sc_in.pads[p]);
        (*new, reach.unwrap_or_else(|| c + super::scoot::asks_round(&sc_in, p, *new, c)), mask(sc_in, p), own_of(p), None)
    })).collect();
    // The least: of a net that can be laid again whole, only what a moved pad itself forces comes up
    // before the route: any such net's copper in the pad's circle where it stands, as of fixed copper.
    // The rest stands as it lies, and gives way only where the rounds lay a net through it.
    // Of a moved pad's own net, where the pad stands, only the track it stands on or touches comes up
    // (below): its job joins the pad, from its middle, to the net's copper as that lies, by the nearest
    // way, and what then ends on nothing is trimmed.
    let gives = |n: &str| reach.is_none() && free(n);
    let (went_old, went_new): (Vec<super::scoot::Window>, Vec<super::scoot::Window>) = if least { (at_old.clone(), at_new.clone()) } else { (Vec::new(), Vec::new()) };
    let all_names: Vec<String> = sc0.nets.iter().map(|n| n.name.clone()).collect();
    // (a pad named to be laid again, `--again`, on a net whose copper is fixed, with no way down of its
    // own, its copper being other pads' too: that copper comes up at the pad as under a moved one, and
    // the net is routed there again)
    let again_fixed: Vec<usize> = {
        let ps: Vec<usize> = again.iter().filter(|a| net_at(a).is_none()).filter_map(|a| pad_of(&sc0, a)).filter(|&p| sc0.pads[p].net != 0 && !free(&sc0.nets[sc0.pads[p].net as usize].name)).collect();
        if ps.is_empty() {
            ps
        } else {
            let named0: Vec<usize> = cfg.taps.iter().flat_map(|(a, b)| [a, b]).filter_map(|n| pad_of(&sc0, n)).chain(sc0.taps.iter().map(|t| t.0)).collect();
            let d0 = plane_drops(&sc0, &named0);
            ps.into_iter().filter(|p| !d0.iter().any(|d| d.1 == *p)).collect()
        }
    };
    let mut at_old = at_old;
    at_old.extend(again_fixed.iter().map(|&p| ((sc0.pads[p].x, sc0.pads[p].y), reach.unwrap_or(corner(&sc0.pads[p])), mask(sc0, p), None, None)));
    // A moved pad's own way down to its net's plane or pour, as the board came (`plane_drops`), comes up
    // whole with the pad, via and all: cut at the reach, its via would be left standing in the plane
    // with nothing on it.
    let old_drops: Vec<super::scoot::Named> = if went.is_empty() {
        Vec::new()
    } else {
        let named_in: Vec<usize> = cfg.taps.iter().flat_map(|(a, b)| [a, b]).filter_map(|n| pad_of(&sc_in, n)).chain(sc_in.taps.iter().map(|t| t.0)).collect();
        plane_drops(&sc_in, &named_in).into_iter().filter(|d| is_moved(&pad_name(&sc_in, d.1))).map(|d| (sc_in.nets[d.0 as usize].name.clone(), d.2.iter().flat_map(|&i| track_ends(&sc_in.copper.tracks[i])).collect(), d.3.iter().map(|&i| (sc_in.copper.vias[i].x, sc_in.copper.vias[i].y)).collect())).collect()
    };
    // (and each track on a pad named to be laid again comes up whole, as far as its next joint: a via, a
    // pad, a branch. Cut at the pad's edge it would be left as a stub the net's new copper has to come
    // back to)
    let again_runs: Vec<super::scoot::Named> = again_fixed.iter().map(|&p| (sc0.nets[sc0.pads[p].net as usize].name.clone(), runs_from(&sc0, p).iter().flat_map(|&i| track_ends(&sc0.copper.tracks[i])).collect(), Vec::new())).filter(|n: &super::scoot::Named| !n.1.is_empty()).chain(old_drops).collect();
    let run_cut = if again_runs.is_empty() {
        None
    } else {
        match super::scoot::lift_named(&rd0, &sc0, &again_runs).and_then(|l| reread(l.text, run.board)) {
            Ok(x) => Some(x),
            Err(e) => return fail(&format!("move: {}", e)),
        }
    };
    let (rd_c, sc_c) = run_cut.as_ref().map_or((rd0, sc0), |x| (&x.0, &x.1));
    let own_cut: Vec<String> = own.iter().cloned().chain(again_fixed.iter().map(|&p| sc0.nets[sc0.pads[p].net as usize].name.clone())).collect();
    // Fixed copper first: of the parts' own fixed nets the track that stood on the pads where they stood
    // comes up, with what that leaves on no pad, and of any other fixed net what lies in the pads'
    // circles where they stand (`at_new`). (A free net is not cut here.)
    let not_own_fixed: Vec<String> = all_names.iter().filter(|n| !own_cut.contains(n) || free(n)).cloned().collect();
    let frees: Vec<String> = all_names.iter().filter(|n| free(n)).cloned().collect();
    // (a board is read again only where a lift took something off it)
    let took = |l: &super::scoot::Lifted| l.tracks + l.vias > 0;
    // (what hangs on no pad of a net, `padless`: its tracks, each by its pieces' ends, and its vias)
    let hung = |sc: &Scene, n: &String| -> (Vec<Vec<((f64, f64), (f64, f64))>>, Vec<(f64, f64)>) {
        let (ts, vs) = sc.nets.iter().position(|m| m.name == *n).map_or((Vec::new(), Vec::new()), |k| padless(sc, k));
        (ts.iter().map(|&i| track_ends(&sc.copper.tracks[i])).collect(), vs.iter().map(|&i| (sc.copper.vias[i].x, sc.copper.vias[i].y)).collect())
    };
    // (of these nets, what hangs on no pad on a board and did not as the board came: what hung on no
    // pad then is the board's own)
    let lone_of = |sc: &Scene, nets: &[String]| -> Vec<super::scoot::Named> {
        nets.iter()
            .map(|n| {
                let ((t0, v0), (t1, v1)) = (hung(sc_in, n), hung(sc, n));
                (n.clone(), t1.into_iter().filter(|t| !t0.contains(t)).flatten().collect(), v1.into_iter().filter(|v| !v0.contains(v)).collect())
            })
            .filter(|n: &super::scoot::Named| !n.1.is_empty() || !n.2.is_empty())
            .collect()
    };
    let own_fixed: Vec<String> = own.iter().filter(|n| reach.is_none() && !free(n)).cloned().collect();
    // The track of its own net that a moved pad now stands on, or touches, comes up as far as the
    // clearance from the pad, by the track's edge: left, it joins the pad off the pad's middle, or by
    // its rim alone, and the net reads as joined. Cut, the net's job lays the pad's way to its middle.
    // (A via stays, and a tap's run.) Of the nets `of` takes, on the pad's own layers: the board's
    // text after it, the pieces taken and the board read again, or `None` where no pad stands on any.
    let off_middle = |rd0: &Read, sc0: &Scene, of: &dyn Fn(&str) -> bool| -> Result<Option<(String, usize, (Read, Scene))>, String> {
        let mut cur: Option<(String, usize, (Read, Scene))> = None;
        for (k, (_, _, new)) in went.iter().enumerate() {
            let (rd, sc) = cur.as_ref().map_or((rd0, sc0), |x| (&x.2 .0, &x.2 .1));
            let Some(p) = moved_pad(sc, k).filter(|&p| sc.pads[p].net != 0 && of(&sc.nets[sc.pads[p].net as usize].name)) else { continue };
            let (pad, m) = (&sc.pads[p], super::scoot::pad_mask(sc, p));
            let on: Vec<&crate::scene::OldTrack> = sc.copper.tracks.iter().filter(|t| t.net == pad.net && !t.drawn && m >> t.layer & 1 == 1 && track_lines(t).iter().any(|s| pad.shape.dist_seg(s.0, s.1) <= t.width / 2.0 - crate::check::TOUCH)).collect();
            if on.is_empty() {
                continue;
            }
            let half = on.iter().map(|t| t.width / 2.0).fold(0.0, f64::max);
            let named = [(sc.nets[pad.net as usize].name.clone(), on.iter().flat_map(|t| track_ends(t)).collect::<Vec<_>>(), Vec::new())];
            let l = super::scoot::lift_at_named(rd, sc, &[(*new, half + sc.rules.clearance, m, None, Some(pad.shape.clone()))], &named)?;
            if took(&l) {
                let n = cur.as_ref().map_or(0, |x| x.1) + l.tracks;
                let again = reread(l.text.clone(), run.board)?;
                cur = Some((l.text, n, again));
            }
        }
        Ok(cur)
    };
    let cut = || super::scoot::lift_at(rd_c, sc_c, &at_old, &not_own_fixed).and_then(|mut a| {
        let mut r1 = if took(&a) { Some(reread(a.text.clone(), run.board)?) } else { None };
        // (of a moved pad's own fixed net, what the pad's going leaves on no pad comes up with it: the
        // rest of a track that stood on it as far as its first joint, a via that was the pad's alone)
        let lone = lone_of(r1.as_ref().map_or(sc_c, |x| &x.1), &own_fixed);
        if !lone.is_empty() {
            let (rd1, sc1) = r1.as_ref().map_or((rd_c, sc_c), |x| (&x.0, &x.1));
            let l = super::scoot::lift_named(rd1, sc1, &lone)?;
            a.tracks += l.tracks;
            a.vias += l.vias;
            a.nets.extend(l.nets.into_iter().filter(|n| !a.nets.contains(n)).collect::<Vec<_>>());
            a.text = l.text;
            r1 = Some(reread(a.text.clone(), run.board)?);
        }
        let (rd1, sc1) = r1.as_ref().map_or((rd_c, sc_c), |x| (&x.0, &x.1));
        let mut b = super::scoot::lift_at(rd1, sc1, &at_new, &frees)?;
        // (the free nets the pads now stand on: found by a lift that is not kept)
        let c = super::scoot::lift_at(rd1, sc1, &at_new, &[])?;
        // (the least: the free nets' copper the pads now stand on, and their own where they stood)
        let d = if went_new.is_empty() {
            // (above the least a pad's own net that can be laid again comes up whole; of one whose
            // copper is fixed the track the pad now stands on or touches comes up, as in the least)
            if !own_fixed.is_empty() {
                let r2 = if took(&b) { Some(reread(b.text.clone(), run.board)?) } else { None };
                let (rd2, sc2) = r2.as_ref().map_or((rd1, sc1), |x| (&x.0, &x.1));
                if let Some((text, n, _)) = off_middle(rd2, sc2, &|n| own_fixed.iter().any(|m| m == n))? {
                    b.tracks += n;
                    b.text = text;
                }
            }
            None
        } else {
            let r2 = if took(&b) { Some(reread(b.text.clone(), run.board)?) } else { None };
            let (rd2, sc2) = r2.as_ref().map_or((rd1, sc1), |x| (&x.0, &x.1));
            let held: Vec<String> = all_names.iter().filter(|n| !free(n)).cloned().collect();
            let mut d = super::scoot::lift_at(rd2, sc2, &went_new, &held)?;
            let not_own: Vec<String> = all_names.iter().filter(|n| !(free(n) && own.contains(n))).cloned().collect();
            let r2o = if took(&d) { Some(reread(d.text.clone(), run.board)?) } else { None };
            let (rd2o, sc2o) = r2o.as_ref().map_or((rd2, sc2), |x| (&x.0, &x.1));
            let o = super::scoot::lift_at(rd2o, sc2o, &went_old, &not_own)?;
            let o_took = took(&o);
            d.text = o.text;
            d.tracks += o.tracks;
            d.vias += o.vias;
            d.nets.extend(o.nets);
            d.nets.sort();
            d.nets.dedup();
            // (the track of its own net that a moved pad now stands on, or touches: `off_middle`)
            let mut r3 = if o_took { Some(reread(d.text.clone(), run.board)?) } else { None };
            let lifted = {
                let (rd3, sc3) = r3.as_ref().map_or((rd2o, sc2o), |x| (&x.0, &x.1));
                off_middle(rd3, sc3, &|_| true)?
            };
            if let Some((text, n, again)) = lifted {
                d.tracks += n;
                d.text = text;
                r3 = Some(again);
            }
            // What the cut leaves joined to no pad comes up with it (the stretch of a track between two
            // moved pads): left standing it is copper its net's job has to come back to, and the net's
            // new track runs along it. (What hung on no pad as the board came is the board's own.)
            let (rd3, sc3) = r3.as_ref().map_or((rd2o, sc2o), |x| (&x.0, &x.1));
            // (and of a moved pad's own net that was not cut, what the pad's going leaves on no pad)
            let mut left: Vec<String> = d.nets.iter().cloned().chain(own.iter().filter(|n| gives(n)).cloned()).collect();
            left.sort();
            left.dedup();
            let lone = lone_of(sc3, &left);
            if !lone.is_empty() {
                let l = super::scoot::lift_named(rd3, sc3, &lone)?;
                d.text = l.text;
                d.tracks += l.tracks;
                d.vias += l.vias;
            }
            Some(d)
        };
        Ok((a, b, c, d))
    });
    // (this lift's cut, made once: `move_board`)
    let cut: Result<Cut, String> = match kept_cut.take().filter(|c| c.0 == lift) {
        Some(c) => Ok(c.1),
        None => cut(),
    };
    let (cut_old, cut_new, on_pads_now, cut_reach) = match cut {
        Ok(x) => x,
        Err(e) => return fail(&format!("move: {}", e)),
    };
    *kept_cut = Some((lift, (cut_old.clone(), cut_new.clone(), on_pads_now.clone(), cut_reach.clone())));
    let cut_text = cut_reach.as_ref().map_or(&cut_new.text, |d| &d.text).clone();
    // The nets the least holds as they lie, cut within the reach: those that lost copper there, and the
    // moved pads' own (a pad that moved off its net's copper is joined to what stands of it). Their
    // copper is fixed for this routing, and each net's job joins what the cut parted.
    let mut least_cut: Vec<String> = cut_reach.as_ref().map_or(Vec::new(), |d| d.nets.clone());
    least_cut.extend(own.iter().filter(|n| least && free(n)).cloned());
    least_cut.sort();
    least_cut.dedup();
    let mut fixed_cut: Vec<String> = cut_old.nets.iter().chain(cut_new.nets.iter()).cloned().chain(again_runs.iter().map(|n| n.0.clone())).chain(own.iter().filter(|n| !free(n)).cloned()).collect();
    fixed_cut.sort();
    fixed_cut.dedup();
    // What the move unsettles, of the free nets: the moved pads' own, those the pads now stand on, those
    // that go the long way with a moved pad on their straight way, and those the board came with open. They are routed in
    // the first round; every other free net stands as it lies and is routed only if the rounds lift it.
    let stood_on: Vec<String> = on_pads_now.nets.iter().filter(|n| free(n) && !own.contains(n)).cloned().collect();
    let went_round: Vec<String> = detours.iter().filter(|x| x.detours() && free(&x.net) && !own.contains(&x.net) && x.way.iter().any(|b| b.pad.as_deref().map_or(false, is_moved))).map(|x| x.net.clone()).collect();
    // (of those, a net is said to have gone round a moved pad, `round_pad`, where its copper, or its
    // mate's where it is half of a pair, passes the place the pad stood on the pad's own layers with
    // no room between the two for a track of its own, `lane`: nothing else is what it went round
    // there. The others have the pad on their straight way and their detour elsewhere: they are laid
    // again with more than the least lifted, as the nets the move is for, and no line names them)
    let hugs = |n: &str, pad: &str| -> bool {
        let Some(k) = sc_in.nets.iter().position(|m| m.name == n) else { return false };
        let with: Vec<u16> = std::iter::once(k as u16).chain(sc_in.pairs.iter().filter_map(|p| if p.p as usize == k { Some(p.n) } else if p.n as usize == k { Some(p.p) } else { None })).collect();
        (0..went.len()).filter(|&i| went[i].0 == pad).filter_map(|i| moved_pad(&sc_in, i)).any(|p| with.iter().any(|&m| passes(sc_in, m, &sc_in.pads[p].shape, super::scoot::pad_mask(sc_in, p)) < lane(sc_in, k as u16)))
    };
    let round_pad = |x: &crate::report::inway::Row| x.way.iter().filter_map(|b| b.pad.as_deref()).find(|p| is_moved(p) && hugs(&x.net, p)).map(str::to_string);
    // (with the least, only those the board came with open: the others are joined where they were cut)
    let mut first: Vec<String> = own.iter().filter(|n| free(n)).chain(stood_on.iter()).chain(went_round.iter()).filter(|_| !least).cloned().chain(came_open.iter().filter(|n| free(n)).cloned()).collect();
    // Named to be laid again (`--again`): a net is routed in the first round; a pad's own copper (its
    // leg, or its way down to its net's plane or pour) is lifted before it and that pad laid again, the
    // rest of its net standing. A pad with no copper of its own is laid again with its whole net.
    let mut again_pads: Vec<usize> = Vec::new();
    let mut again_nets: Vec<String> = Vec::new();
    for a in again {
        match (net_at(a), pad_of(&sc0, a)) {
            (Some(_), _) if free(a) => again_nets.push(a.clone()),
            (Some(_), _) => return fail(&format!("move: --again {}: the net has fewer than two pads, a pour, a plane, a tap, a near pair the board itself carries, locked copper or a via that is not through, and is not laid again whole: name its pads (REF.NUM)", a)),
            (None, Some(p)) => again_pads.push(p),
            _ => return fail(&format!("move: --again {}: the board has no such net or pad", a)),
        }
    }
    first.extend(again_nets.iter().cloned());
    // (a pair is one job: where one half is routed its mate is too, a half named to be laid again as
    // any: laid alone beside its standing mate it is no pair, and at pads as close as a pair's it may
    // find no way at all)
    let mates: Vec<String> = sc0.pairs.iter().flat_map(|p| [(p.p, p.n), (p.n, p.p)]).map(|(a, b)| (sc0.nets[a as usize].name.clone(), sc0.nets[b as usize].name.clone())).filter(|(a, b)| first.contains(a) && free(b)).map(|(_, b)| b).collect();
    first.extend(mates);
    first.sort();
    first.dedup();
    tick("the fixed copper cut, the first round chosen");
    if cfg.verbose {
        let fixed: Vec<&String> = all_names.iter().filter(|n| !n.is_empty() && !free(n) && net_at(n).map_or(false, |k| sc0.nets[k].pads.len() >= 2)).collect();
        eprintln!("astar: move: nets whose copper is fixed: {}", fixed.iter().map(|n| format!("{}{}", n, if net_at(n).map_or(false, |k| sc0.nets[k].plane.is_some()) { " (a plane: each pad's way down stands as a job)" } else if net_at(n).map_or(false, |k| stated.contains(&(k as u16))) { " (stated pairs)" } else if net_at(n).map_or(false, poured) { " (a pour)" } else { "" })).collect::<Vec<_>>().join(", "));
    }
    let (rd, sc) = match reread(cut_text, run.board) {
        Ok(x) => x,
        Err(e) => return fail(&format!("move: the board as cut: {}", e)),
    };
    // A pair the board carries side by side (`route::carried`) is one thing to a move too: where the
    // cut takes from what the board carries of it, both its nets come up whole and it is laid again
    // as a pair, first. Joined again as a net alone, the half that was cut leaves the pair torn
    // there. (A cut that takes only a half's way from the pair to a pad leaves the pair as it lies.
    // And not a pair this move has found no way for as a pair, `Also::apart`.)
    let torn: Vec<(String, String)> = begun.carried.iter().filter(|(p, n, mm)| {
        let cut = sc.pairs.iter().position(|q| sc.nets[q.p as usize].name == *p).map_or(0.0, |i| crate::route::carried(&sc, i));
        free(p) && free(n) && !also.apart.iter().any(|a| a.0 == *p) && cut + crate::geom::SLACK < *mm
    }).map(|(p, n, _)| (p.clone(), n.clone())).collect();
    // (what is in the first round whatever the cut took of a pair)
    let mut first_anyway = first.clone();
    first.extend(torn.iter().flat_map(|(p, n)| [p.clone(), n.clone()]));
    // The nets that came up for a pair the board left no way (`Also::up`) come up where that pair is
    // laid again: at the lift that asked, and at a later one where the pair is in its first round.
    // Not there, the pair stands as it lies and nothing is laid again for it. (A pair is one job: such
    // a net's mate comes with it, and what came up for that pair with the two.)
    let mut ups: Vec<String> = Vec::new();
    while let Some(k) = also.up.iter().find(|x| (x.2 == lift || first.contains(&x.0)) && free(&x.1) && !first.contains(&x.1)).map(|x| x.1.clone()) {
        let mate: Vec<String> = sc0.pairs.iter().flat_map(|p| [(p.p, p.n), (p.n, p.p)]).map(|(a, b)| (sc0.nets[a as usize].name.clone(), sc0.nets[b as usize].name.clone())).filter(|(a, b)| *a == k && free(b) && !first.contains(b)).map(|(_, b)| b).collect();
        for n in mate.into_iter().chain([k.clone()]) {
            first_anyway.push(n.clone());
            first.push(n);
        }
        ups.push(k);
    }
    first.sort();
    first.dedup();
    // the scene the route gets: the free nets' copper out of the fixed copper, and that of the nets not
    // in the first round warm
    let mut warm_sc = sc.clone();
    // (copper from one pad down to its net's plane or pour stands as that pad's own job: `plane_drops`)
    let named_pads: Vec<usize> = cfg.taps.iter().flat_map(|(a, b)| [a, b]).filter_map(|n| pad_of(&sc, n)).chain(sc.taps.iter().map(|t| t.0)).collect();
    let drops = plane_drops(&sc, &named_pads);
    // (and of a free net that stands, each pad's own leg: `net_legs`)
    let legs: Vec<(u16, usize, Vec<usize>, Vec<usize>)> = frees.iter().filter(|n| with_legs && !first.contains(n) && !least_cut.contains(n)).filter_map(|n| sc.nets.iter().position(|m| m.name == *n)).filter(|&k| !stated.contains(&(k as u16))).flat_map(|k| net_legs(&sc, k)).collect();
    // (a pad named to be laid again that has no copper of its own: its net, whole, where that is free)
    let pad_ids: Vec<usize> = again_pads.iter().filter_map(|&p| pad_of(&sc, &pad_name(&sc0, p))).collect();
    let mut first = first;
    for &p in &pad_ids {
        let n = sc.nets[sc.pads[p].net as usize].name.clone();
        if !drops.iter().chain(legs.iter()).any(|d| d.1 == p) && !first.contains(&n) {
            if fixed_cut.contains(&n) && again_fixed.iter().any(|&q| pad_name(&sc0, q) == pad_name(&sc, p)) {
                eprintln!("astar: move: --again {}: the pad's way down is other pads' too; the copper of {} at the pad comes up and is laid again", pad_name(&sc, p), n);
                continue;
            }
            if !free(&n) || stated.contains(&sc.pads[p].net) {
                return fail(&format!("move: --again {}: the pad has no copper of its own to lay again (its way down is in the pad, in a tap's keep-out or locked), and its net {} is not laid again whole", pad_name(&sc, p), n));
            }
            eprintln!("astar: move: --again {}: the pad has no leg of its own; its net {} is laid again whole", pad_name(&sc, p), n);
            again_nets.push(n.clone());
            first.push(n);
        }
    }
    first.sort();
    let least_cut: Vec<String> = least_cut.into_iter().filter(|n| !first.contains(n)).collect();
    let legs: Vec<(u16, usize, Vec<usize>, Vec<usize>)> = legs.into_iter().filter(|d| !first.contains(&sc.nets[d.0 as usize].name)).collect();
    let legged: Vec<u16> = legs.iter().map(|d| d.0).collect();
    // (a named pad's own way down into its net's pour is the net's job's to lay again: the pads a
    // track joins to it go down by it too, so it is lifted off the board and not stood)
    let (bare, drops): (Vec<_>, Vec<_>) = drops.into_iter().partition(|d| pad_ids.contains(&d.1) && sc.nets[d.0 as usize].plane.is_none());
    let n_drops = drops.len();
    let drops: Vec<(u16, usize, Vec<usize>, Vec<usize>)> = drops.into_iter().chain(legs).collect();
    let (gone_t, gone_v): (Vec<usize>, Vec<usize>) = (drops.iter().chain(bare.iter()).flat_map(|d| d.2.iter().copied()).collect(), drops.iter().chain(bare.iter()).flat_map(|d| d.3.iter().copied()).collect());
    let mut warm_ids: Vec<(u16, Option<usize>)> = Vec::new();
    for (k, p, ts, vs) in &drops {
        warm_sc.warm.push((*k, Some(*p), ts.iter().map(|&i| sc.copper.tracks[i].clone()).collect(), vs.iter().map(|&i| sc.copper.vias[i].clone()).collect()));
        warm_ids.push((*k, Some(*p)));
    }
    let mut i = 0;
    warm_sc.copper.tracks.retain(|_| { i += 1; !gone_t.contains(&(i - 1)) });
    let mut i = 0;
    warm_sc.copper.vias.retain(|_| { i += 1; !gone_v.contains(&(i - 1)) });
    if cfg.verbose {
        let mut per: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for d in &drops[..n_drops] {
            per.entry(sc.nets[d.0 as usize].name.clone()).or_default().push(pad_name(&sc, d.1));
        }
        for (n, pads) in &per {
            eprintln!("astar: move: {}: the way down of {} pad(s) stands as each pad's own job: {}", n, pads.len(), pads.join(" "));
        }
        let mut per: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for d in &drops[n_drops..] {
            per.entry(sc.nets[d.0 as usize].name.clone()).or_default().push(pad_name(&sc, d.1));
        }
        for (n, pads) in &per {
            eprintln!("astar: move: {}: the leg of {} pad(s) stands as each pad's own job: {}", n, pads.len(), pads.join(" "));
        }
    }
    let mut drop_nets: Vec<String> = drops[..n_drops].iter().chain(bare.iter()).map(|d| sc.nets[d.0 as usize].name.clone()).collect();
    drop_nets.sort();
    drop_nets.dedup();
    // (the rest of a net with legs, as it stands: lifted by its pieces, the legs that stand kept)
    let mut trunks: BTreeMap<u16, (Vec<crate::scene::OldTrack>, Vec<(f64, f64)>)> = BTreeMap::new();
    let free_ids: Vec<u16> = frees.iter().filter_map(|n| sc.nets.iter().position(|m| m.name == *n)).map(|k| k as u16).collect();
    for &k in &free_ids {
        let (mine, rest): (Vec<_>, Vec<_>) = std::mem::take(&mut warm_sc.copper.tracks).into_iter().partition(|t| t.net == k && !t.drawn);
        warm_sc.copper.tracks = rest;
        let (vias, rest): (Vec<_>, Vec<_>) = std::mem::take(&mut warm_sc.copper.vias).into_iter().partition(|v| v.net == k);
        warm_sc.copper.vias = rest;
        if first.contains(&sc.nets[k as usize].name) {
            continue;
        }
        if stated.contains(&k) {
            warm_sc.copper.tracks.extend(mine);
            warm_sc.copper.vias.extend(vias);
        } else if !(mine.is_empty() && vias.is_empty()) {
            if legged.contains(&k) {
                trunks.insert(k, (mine.clone(), vias.iter().map(|v| (v.x, v.y)).collect()));
            }
            warm_sc.warm.push((k, None, mine, vias));
            warm_ids.push((k, None));
        }
    }
    let mut patch = cfg.clone();
    patch.nets = frees.iter().cloned().chain(fixed_cut.iter().cloned()).chain(drop_nets.iter().cloned()).collect();
    patch.except = Vec::new();
    // (routed the once: a board that does not close is said, and no other style is tried)
    patch.once = true;
    // A stated pair the board came without a track for is looked for a way only where the move is
    // (`Cfg::pairs_at`): at the moved pads, where they stood and where they stand, at a pad named to be
    // laid again, and at each piece of copper lifted before the first round (what the board came with
    // that stands neither as fixed copper nor as a job's own). One whose pads stand joined is laid no
    // track (`Router::joined`). A pair the move gives room is the read-back's to find.
    let mut stand = warm_sc.clone();
    for w in &warm_sc.warm {
        stand.copper.tracks.extend(w.2.iter().cloned());
        stand.copper.vias.extend(w.3.iter().cloned());
    }
    let mut at_move = changed(&sc_in, &stand);
    at_move.extend((0..went.len()).flat_map(|k| [moved_pad(&sc_in, k).map(|p| sc_in.pads[p].shape.bbox()), moved_pad(&sc0, k).map(|p| sc0.pads[p].shape.bbox())]).flatten());
    at_move.extend(pad_ids.iter().map(|&p| sc.pads[p].shape.bbox()));
    patch.pairs_at = Some(at_move);
    // With `--laid-first` the nets the move is for, the moved pads' own and those that go the long way with a moved pad on their straight way, are
    // seeds: each is laid in the first round as on a board with nothing of the other nets routed, and
    // what stands where it runs is lifted and routed again round it. That board is kept where it closes
    // with no stated pair lost and no more track on it than before the move; else the move is routed
    // again without seeds, and the one with less track is kept.
    let again_of: Vec<String> = pad_ids.iter().map(|&p| sc.nets[sc.pads[p].net as usize].name.clone()).collect();
    let was_for = |n: &String| own.contains(n) || went_round.contains(n) || again_nets.contains(n) || again_of.contains(n);
    warm_sc.again = pad_ids.iter().copied().filter(|p| drops.iter().any(|d| d.1 == *p)).collect();
    // (the least: a net that stands gives way only where a net is laid through it, `route::tear`, and
    // one cut at a moved pad is joined again by its own job)
    warm_sc.tear = least;
    // (what could come up for a pair that is shut in: the routing ends where it finds one, `Scene::lifts`)
    warm_sc.lifts = frees.iter().filter(|n| !first.contains(n)).filter_map(|n| sc.nets.iter().position(|m| m.name == *n)).map(|k| k as u16).collect();
    let seeds: Vec<u16> = first.iter().filter(|n| laid_first && was_for(n)).filter_map(|n| sc.nets.iter().position(|m| m.name == *n)).map(|k| k as u16).collect();
    let whole = |b: &Scene| -> f64 { all_names.iter().map(|n| copper_of(b, n).0).sum() };
    let before_mm = whole(&sc_in);
    let (rd_cut, sc_cut) = (rd, sc);
    // one routing of the move: Err is a failure of the tool; a Try not `ok` did not close
    struct Try {
        ok: bool,
        code: i32,
        lines: Vec<String>,
        text: String,
        plan: String,
        mm: f64,
        lost: usize,
        refill: bool,
        what: String,
        /// the pads the route left open
        open: Vec<usize>,
        /// what the routing asks more of for a pair it laid again: nothing else of it is read
        want: Also,
    }
    // A pad set down on the rim of copper of its own net (`rim_of`, on the board as it stands before the
    // route): to the route the overlap is no joint (`Scene::rim`), and the pad's job lays its way from
    // the pad's middle. Where the board does not close so, it is routed as KiCad reads it, the pad
    // joined by the overlap, and the move says so.
    let rim_pads: Vec<usize> = (0..went.len()).filter_map(|k| moved_pad(&stand, k)).filter(|&p| rim_of(&stand, p).is_some()).collect();
    let attempt = |seeded: &[u16], rim: bool| -> Result<Try, i32> {
    let (rd, sc) = (&rd_cut, &sc_cut);
    let mut lines: Vec<String> = Vec::new();
    let mut warm_sc = warm_sc.clone();
    warm_sc.seeded = seeded.to_vec();
    warm_sc.rim = if rim { rim_pads.clone() } else { Vec::new() };
    let routed = match crate::route(warm_sc, &patch) {
        Ok(r) => r,
        Err(e) => return Err(fail(&format!("move: the board as lifted: {}", e))),
    };
    tick("routed");
    // A pair the routing laid whose two tracks do not stand side by side (`Router::pairs_left`).
    // Where the board itself left them no way, the nets with track or a via on the rim of what they
    // can reach come up with the pair, those that can be laid again whole: what `Scene::lifts` named
    // to the routing, so one that ended at such a pair (`Router::halt`) is always routed again. Where
    // there is none to come up, a pair that is in the first round only because the cut took from it
    // (`torn`) is cut at the moved pads and joined as its nets are; one that is there anyway (a half
    // named to be laid again, open as the board came, or come up for another pair) is two nets as
    // the route left it. (A routing that ended at a pair says nothing of the pairs after it: they
    // were not come to.)
    let mut want = Also::default();
    let left = routed.router.pairs_left();
    let ended = routed.router.halt;
    for pr in sc.pairs.iter() {
        let (p, n) = (sc.nets[pr.p as usize].name.clone(), sc.nets[pr.n as usize].name.clone());
        let found = left.iter().find(|x| (x.0, x.1) == (pr.p, pr.n));
        if found.map_or(false, |x| x.2) {
            continue;
        }
        let on_rim: Vec<String> = found.map_or(Vec::new(), |x| x.3.iter().map(|&k| sc.nets[k as usize].name.clone()).collect());
        let up: Vec<String> = on_rim.iter().filter(|k| free(k) && !first.contains(k)).cloned().collect();
        if !up.is_empty() {
            want.stay.extend(on_rim.iter().filter(|k| !up.contains(k)).map(|k| (p.clone(), k.clone())));
            want.up.extend(up.into_iter().map(|k| (p.clone(), k, lift)));
        } else if !ended && torn.iter().any(|t| t.0 == p) && !(first_anyway.contains(&p) && first_anyway.contains(&n)) {
            let head = format!("astar: pair: {} and its mate: ", p);
            let why = routed.lines(true).iter().find_map(|l| l.strip_prefix(head.as_str()).map(|w| w.trim_start_matches("routed as two nets, not as a pair: ").to_string())).unwrap_or_default();
            want.apart.push((p.clone(), why));
        }
    }
    if !want.up.is_empty() || !want.apart.is_empty() {
        return Ok(Try { ok: false, code: exit::OPEN, lines, text: String::new(), plan: String::new(), mm: 0.0, lost: 0, refill: false, what: String::new(), open: Vec::new(), want });
    }
    // the free nets that gave way in part (`route::tear`), each with what stands of it
    let stands: Vec<super::scoot::Stands> = routed.router.torn().iter().map(|(k, r)| {
        let lines = r.tracks.iter().filter_map(|t| match t.path[0] {
            crate::scene::PathPiece::Line(v) => Some((t.layer, t.width, (v[0], v[1]), (v[2], v[3]))),
            _ => None,
        }).collect();
        let arcs = r.tracks.iter().filter_map(|t| match t.path[0] {
            crate::scene::PathPiece::Arc(v) => Some(((v[0], v[1]), (v[4], v[5]))),
            _ => None,
        }).collect();
        super::scoot::Stands { net: sc.nets[*k as usize].name.clone(), lines, arcs, vias: r.vias.iter().map(|v| (v.x, v.y)).collect() }
    }).collect();
    let gave: Vec<String> = routed.router.torn().iter().filter(|(_, r)| r.cut).map(|(k, _)| sc.nets[*k as usize].name.clone()).collect();
    // the free nets the rounds lifted whole: pressed by a net laid again
    let lifted: Vec<(u16, Option<usize>)> = routed.router.relaid(&warm_ids).into_iter().filter(|x| x.1.is_some() || !stands.iter().any(|s| s.net == sc.nets[x.0 as usize].name)).collect();
    let pressed: Vec<String> = lifted.iter().filter(|x| x.1.is_none()).map(|x| sc.nets[x.0 as usize].name.clone()).collect();
    // (and the drops they lifted: each pad's old copper down to its plane, by name)
    let pressed_drops: Vec<&(u16, usize, Vec<usize>, Vec<usize>)> = drops.iter().filter(|d| lifted.contains(&(d.0, Some(d.1)))).collect();
    let ends = |t: &crate::scene::OldTrack| -> Vec<((f64, f64), (f64, f64))> {
        t.path.iter().map(|p| match p {
            crate::scene::PathPiece::Line(v) => ((v[0], v[1]), (v[2], v[3])),
            crate::scene::PathPiece::Arc(v) => ((v[0], v[1]), (v[4], v[5])),
        }).collect()
    };
    let mut named: Vec<super::scoot::Named> = pressed_drops.iter().map(|d| (sc.nets[d.0 as usize].name.clone(), d.2.iter().flat_map(|&i| ends(&sc.copper.tracks[i])).collect(), d.3.iter().map(|&i| (sc.copper.vias[i].x, sc.copper.vias[i].y)).collect())).collect();
    // (a net with legs is lifted by its pieces: the rest of it where that was lifted, each leg that was)
    named.extend(lifted.iter().filter(|x| x.1.is_none()).filter_map(|x| trunks.get(&x.0).map(|(ts, vs)| (sc.nets[x.0 as usize].name.clone(), ts.iter().flat_map(|t| ends(t)).collect(), vs.clone()))));
    let is_leg = |d: &(u16, usize, Vec<usize>, Vec<usize>)| legged.contains(&d.0);
    let drops_said: Vec<String> = pressed_drops.iter().filter(|d| !is_leg(d)).map(|d| format!("{} {}", sc.nets[d.0 as usize].name, pad_name(&sc, d.1))).collect();
    let legs_said: Vec<String> = pressed_drops.iter().filter(|d| is_leg(d) && !pressed.contains(&sc.nets[d.0 as usize].name)).map(|d| format!("{} {}", sc.nets[d.0 as usize].name, pad_name(&sc, d.1))).collect();
    let mut relaid: Vec<String> = first.iter().cloned().chain(pressed.iter().filter(|n| !legged.iter().any(|&k| sc.nets[k as usize].name == **n)).cloned()).collect();
    relaid.sort();
    let keep: Vec<String> = all_names.iter().filter(|n| !relaid.contains(n)).cloned().collect();
    let mut nets: Vec<String> = relaid.iter().cloned().chain(fixed_cut.iter().cloned()).chain(least_cut.iter().cloned()).chain(stands.iter().map(|s| s.net.clone())).chain(named.iter().map(|n| n.0.clone())).collect();
    nets.sort();
    nets.dedup();
    // The pads the routing leaves open, and of them those the board did not come with open: a pad that
    // was open as the board came and is open still is the board's own, named and no reason to keep the
    // move back; the move is held to the pads that were joined.
    let all_open = open_pads(&routed);
    let open: Vec<usize> = all_open.iter().copied().filter(|&p| !came.pads.contains(&(p, pad_name(sc, p)))).collect();
    let plan = routed.plan();
    // (the least that leaves a pad open is not written, and more is lifted: nothing more is asked of it)
    if least && !open.is_empty() && with_more {
        return Ok(Try { ok: false, code: exit::OPEN, lines, text: String::new(), plan, mm: 0.0, lost: 0, refill: false, what: format!("{} moved; {}: {} is not written", names, unwritten(open.len(), false, ""), run.out), open, want: Also::default() });
    }
    // the board the new copper is written on: the copper of the nets laid again taken off it
    // (read again only where something was taken off it)
    let base = (|| -> Result<Option<(Read, Scene)>, String> {
        let mut cur: Option<(Read, Scene)> = None;
        let l = super::scoot::lift_window_sparing(rd, sc, &[((0.0, 0.0), 1e9)], &keep)?;
        if l.tracks + l.vias > 0 {
            cur = Some(reread(l.text, run.board)?);
        }
        if !named.is_empty() {
            let (r, s) = cur.as_ref().map_or((rd, sc), |x| (&x.0, &x.1));
            let l = super::scoot::lift_named(r, s, &named)?;
            if l.tracks + l.vias > 0 {
                cur = Some(reread(l.text, run.board)?);
            }
        }
        // (of a net that gave way in part, what gave way)
        if !stands.is_empty() {
            let (r, s) = cur.as_ref().map_or((rd, sc), |x| (&x.0, &x.1));
            let l = super::scoot::lift_but(r, s, &stands)?;
            if l.tracks + l.vias > 0 {
                cur = Some(reread(l.text, run.board)?);
            }
        }
        Ok(cur)
    })();
    let based = match base {
        Ok(x) => x,
        Err(e) => return Err(fail(&format!("move: {}", e))),
    };
    let (rd, sc) = based.as_ref().map_or((rd, sc), |x| (&x.0, &x.1));
    tick("the copper laid again taken off the board");
    let (said, faults, found) = crate::check::of_run_by_kind(&rd.scene, sc, &plan);
    tick("checked");
    // (what hung loose on the board as it came, of the nets the trim looks at, is the board's own, and
    // no trim takes it)
    let spare = super::scoot::loose_ends(rd_in, sc_in, &nets);
    // (and what stood through the lifts: `scoot::trim_moved`)
    let came_with = super::scoot::came(rd, sc, &nets);
    let done = laid(&rd, &routed, run.seed).and_then(|t| reread(t, run.board)).and_then(|(rd2, sc2)| super::scoot::trim_moved(&rd2, &sc2, &nets, &spare, &came_with)).and_then(|t| reread(t.text.clone(), run.board).map(|(rd3, sc3)| (t.text, rd3, sc3)));
    let (text, rd3, sc3) = match done {
        Ok(x) => x,
        Err(e) => return Err(fail(&format!("move: {}", e))),
    };
    tick("laid, trimmed");
    // What is written is what is checked: the board as it will be written, read once more by the route
    // (which lays nothing on a board that is joined). A net in pieces that was whole as the board came,
    // or a fault its own check finds that the board did not come with, and nothing is written.
    // (a board written back as it came is the board that was read at the start)
    let (parted, gains): (Vec<String>, Vec<String>) = if text == rd_in.board.doc.text() {
        (Vec::new(), Vec::new())
    } else {
        match read_back("move", &rd3, &sc3, &whole_board, &came, &sc_in) {
            Ok(x) => x,
            Err(e) => return Err(fail(&format!("move: the board as it would be written: {}", e))),
        }
    };
    tick("the board as written read by the route");
    lines.extend(routed.lines(cfg.verbose).iter().filter(|l| l.contains("nets joined") || l.starts_with("astar: open:") || l.starts_with("astar: bypass:") || l.starts_with("astar: IN AN AREA:")).chain(said.iter()).chain(gains.iter()).cloned());
    // (what moved against what stayed, held to the board as it came: no nearer than it stood is not refused)
    let near = nearer(sc_in, &sc3, parts, false);
    // (what came up, read off the two boards: the track and the vias of the board with the parts moved
    // that are not on the board as it would be written)
    let (tracks, vias) = gone(sc0, &sc3);
    let st = &routed.router.stats;
    // (each clause where it has a name to say)
    let list = |what: &str, names: String| (!names.is_empty()).then(|| format!("{} ({})", what, names));
    let of = |what: &str, v: Vec<Option<String>>| {
        let v: Vec<String> = v.into_iter().flatten().collect();
        (!v.is_empty()).then(|| format!("{}{}", what, v.join(", ")))
    };
    let by_rounds = |legs: Option<String>| of("lifted by the rounds: ", vec![list("whole", pressed.join(" ")), legs, list("the way down to its plane or pour of", drops_said.join(", "))]);
    // What is routed in the first round, each net under the first of these it is. The nets the move
    // unsettles are there for that with more than the least lifted; with the least they are joined
    // where they were cut, and one of them is laid again whole only for another of these.
    let for_move = |n: &String| !least && (own.contains(n) || stood_on.contains(n) || went_round.contains(n));
    let named: Vec<&String> = first.iter().filter(|n| !for_move(n) && (again_nets.contains(n) || again_of.contains(n))).collect();
    let rest: Vec<&String> = first.iter().filter(|n| !for_move(n) && !named.contains(n)).collect();
    // (and of the rest: a pair the cut took track of, which it does with the least alone, and what
    // came up for a pair the board left no way, `ups`)
    let of_torn: Vec<&String> = rest.iter().copied().filter(|n| torn.iter().any(|t| t.0 == **n || t.1 == **n)).collect();
    let on_rim: Vec<&String> = rest.iter().copied().filter(|n| !of_torn.contains(n) && ups.contains(n)).collect();
    let rest: Vec<&String> = rest.into_iter().filter(|n| !of_torn.contains(n) && !on_rim.contains(n)).collect();
    let spaced = |v: &[&String]| v.iter().map(|n| n.as_str()).collect::<Vec<_>>().join(" ");
    let in_first = |head: &str| of(head, vec![
        list("the moved pads' own", spaced(&first.iter().filter(|n| for_move(n) && own.contains(n)).collect::<Vec<_>>())),
        list("those the pads now stand on", spaced(&stood_on.iter().filter(|n| for_move(n)).collect::<Vec<_>>())),
        list("those that go the long way with a moved pad on their straight way", spaced(&went_round.iter().filter(|n| for_move(n)).collect::<Vec<_>>())),
        list("those named to be laid again", spaced(&named)),
        list("the halves of a pair the cut took track of", spaced(&of_torn)),
        list("those with track or a via on the rim of a pair laid again that the board left no way", spaced(&on_rim)),
        list("those the board came with open, and the mates of pairs' halves", spaced(&rest)),
    ]);
    let clauses: Vec<Option<String>> = if least {
        vec![
            list("cut at the moved pads, where they stood and where they stand, and joined again", least_cut.join(" ")),
            list("given way where a net was laid through them, and joined again", gave.join(" ")),
            in_first("laid again whole: "),
            by_rounds(None),
            list("fixed copper cut at the pads", fixed_cut.join(" ")),
        ]
    } else {
        vec![
            in_first("routed first: "),
            by_rounds(list("one pad's leg alone of", legs_said.join(", "))),
            list("fixed copper cut at the pads", fixed_cut.join(" ")),
        ]
    };
    let mut said_of = clauses.into_iter().flatten().collect::<Vec<_>>().join("; ");
    if let Some(c) = said_of.chars().next() {
        said_of = format!(". {}{}", c.to_uppercase(), &said_of[c.len_utf8()..]);
    }
    let what = format!("{} moved: {} pieces of track and {} vias of {} nets lifted and laid again in {} round(s), {} routing(s){}", names, tracks, vias, nets.len(), st.rounds, st.routings, said_of);
    let faults = faults + parted.len();
    if !open.is_empty() || !near.is_empty() || faults > 0 {
        lines.extend(near.iter().cloned());
        lines.extend(parted.iter().cloned());
        for &p in &open {
            lines.push(format!("astar: move: {} at {:.2},{:.2} is left open", pad_name(&sc, p), sc.pads[p].x, sc.pads[p].y));
        }
        let what = format!("{}; {}: {} is not written", what, unwritten(open.len(), !near.is_empty(), &found), run.out);
        return Ok(Try { ok: false, code: if faults > 0 { exit::FAULT } else { exit::OPEN }, lines, text: String::new(), plan, mm: 0.0, lost: 0, refill: false, what, open, want: Also::default() });
    }
    // each net laid again, as it was and as it is: the caller's evidence of what the move did
    let has = pair_tracks(&plan);
    let none: Vec<String> = Vec::new();
    let (mut all0, mut all1) = ((0.0, 0), (0.0, 0));
    // (the nets the move was for first: the moved pads' own and those that go the long way with a moved pad on their straight way,
    // each against the straight way between its pads as they stood and as they stand)
    let mut lost_pairs = 0;
    let after = crate::report::inway::rows(&routed.router);
    let straight = |rows: &[crate::report::inway::Row], n: &str| rows.iter().find(|r| r.net == n).map(|r| r.straight);
    let mut nets = nets;
    nets.sort_by_key(|n| !was_for(n));
    // What a net cut at the moved pads may come back longer by: for each moved pad of another net that
    // stands on its copper or nearer than its clearance, the way round that pad (half the outline of
    // the pad's box grown by that clearance and half the net's track); for a moved pad of its own, the
    // track from where the pad stood to where it stands (`geom::run`).
    let allowed = |n: &str| -> f64 {
        let Some(k) = sc0.nets.iter().position(|m| m.name == n) else { return 0.0 };
        let (clr, w) = (sc0.rules.clearance.max(sc0.nets[k].clearance), sc0.nets[k].width);
        (0..went.len())
            .filter_map(|i| moved_pad(&sc0, i).map(|p| (i, p)))
            .map(|(i, p)| {
                if sc0.pads[p].net as usize == k {
                    crate::geom::run(went[i].1 .0 - went[i].2 .0, went[i].1 .1 - went[i].2 .1)
                } else if passes(sc0, k as u16, &sc0.pads[p].shape, super::scoot::pad_mask(sc0, p)) < clr {
                    let b = sc0.pads[p].shape.bbox();
                    (b.2 - b.0) + (b.3 - b.1) + 4.0 * (clr + w / 2.0)
                } else {
                    0.0
                }
            })
            .sum()
    };
    // (the least a track on the grid is longer by where it goes another way: a step aside and back,
    // two diagonals in place of two straight steps)
    let jog = 2.0 * (std::f64::consts::SQRT_2 - 1.0) * routed.router.f.pitch;
    // (the nets a line of their own names to be laid again, below)
    let round_said: Vec<&String> = detours.iter().filter(|x| least && went_round.contains(&x.net) && !first.contains(&x.net) && round_pad(x).is_some()).map(|x| &x.net).collect();
    let mut again_said: Vec<String> = Vec::new();
    for n in &nets {
        let ((mm0, v0), (mm1, v1)) = (copper_of(&sc_in, n), copper_of(&sc3, n));
        all0 = (all0.0 + mm0, all0.1 + v0);
        all1 = (all1.0 + mm1, all1.1 + v1);
        let (p0, p1) = (had.get(n).unwrap_or(&none), has.get(n).unwrap_or(&none));
        let lost: Vec<&String> = p0.iter().filter(|x| !p1.contains(x)).collect();
        lost_pairs += lost.len();
        let won: Vec<&String> = p1.iter().filter(|x| !p0.contains(x)).collect();
        let pairs = if p0.is_empty() && p1.is_empty() {
            String::new()
        } else {
            format!("; {} of its stated pairs with a track, {} before{}{}", p1.len(), p0.len(), if lost.is_empty() { String::new() } else { format!(", lost: {}", lost.iter().map(|x| x.as_str()).collect::<Vec<_>>().join(" ")) }, if won.is_empty() { String::new() } else { format!(", new: {}", won.iter().map(|x| x.as_str()).collect::<Vec<_>>().join(" ")) })
        };
        // A net cut and joined again (not laid again whole) that comes back with more vias is named to
        // be laid again, where it can be. So is one cut at the moved pads that comes back longer by
        // more than those pads account for (`allowed`): a net that only gave way to another is as much
        // longer as that net's track makes it, which no pad accounts for. (Longer by no more than
        // `jog` it is the same track drawn again, not a longer way.)
        let at_pads = least_cut.contains(n) || own.contains(n);
        let more = free(n) && !relaid.contains(n) && !round_said.contains(&n) && (v1 > v0 || (at_pads && mm1 - mm0 > allowed(n) + jog));
        let how = if more { format!(": astar move --again {} on that board lays the net again", n) } else { String::new() };
        if more {
            again_said.push(n.clone());
        }
        match (was_for(n), straight(&detours, n), straight(&after, n)) {
            (true, Some(s0), Some(s1)) => lines.push(format!("astar: move: for {}: {:.1} mm and {} via(s) for {:.1} mm straight before, {:.1} mm and {} for {:.1} mm straight after{}{}", n, mm0, v0, s0, mm1, v1, s1, pairs, how)),
            _ => lines.push(format!("astar: move: {}: {:.1} mm and {} via(s) before, {:.1} mm and {} after{}{}", n, mm0, v0, mm1, v1, pairs, how)),
        }
    }
    lines.push(format!("astar: move: these {} nets together: {:.1} mm and {} via(s) before, {:.1} mm and {} after", nets.len(), all0.0, all0.1, all1.0, all1.1));
    // (with the least a net that went round a moved pad, `round_pad`, is not laid again: it is said)
    // (its length and its straight way are the moved board's)
    for x in detours.iter().filter(|x| round_said.contains(&&x.net)) {
        let pad = round_pad(x).unwrap_or_default();
        lines.push(format!("astar: move: {} went round {} where it stood, {:.1} mm for {:.1} mm straight: astar move --again {} on that board lays the net again", x.net, pad, copper_of(&sc3, &x.net).0, straight(&after, &x.net).unwrap_or(x.straight), x.net));
    }
    // A moved pad that stands on none of the place it stood: its net is joined from the copper that
    // stood there, and laid again whole it need not go by that place. One line names those nets, the
    // ones a line above names already left out, those that cannot be laid again whole, and those no
    // longer than their straight way as track runs it (`Row::run`): of two pads such a net laid again
    // comes no shorter, of more only by a branch off a track or by joining its pads in another order.
    if least {
        let mut clear: Vec<String> = (0..went.len())
            .filter_map(|k| moved_pad(&sc_in, k).zip(moved_pad(&sc0, k)))
            .filter(|&(p, q)| sc_in.pads[p].net != 0 && sc_in.pads[p].shape.gap(&sc0.pads[q].shape) > 0.0)
            .map(|(p, _)| sc_in.nets[sc_in.pads[p].net as usize].name.clone())
            .filter(|n| free(n) && !relaid.contains(n) && !again_said.contains(n))
            .filter(|n| after.iter().find(|r| &r.net == n).map_or(false, |r| copper_of(&sc3, n).0 > r.run + 1e-6))
            .collect();
        clear.sort();
        clear.dedup();
        if !clear.is_empty() {
            lines.push(format!("astar: move: a moved pad of {} stands on none of the place it stood, and its net is joined from the copper that stood there: astar move --again {} on that board lays {} again", clear.join(", "), clear.join(","), if clear.len() == 1 { "the net" } else { "those nets" }));
        }
    }

    // (a moved pad that copper of its own net only overlaps, `rim_of`: its job found no way from its
    // middle, the board was routed as KiCad reads it, and the pad is joined by the overlap alone)
    for (k, (name, _, _)) in went.iter().enumerate() {
        let Some(p) = moved_pad(&sc3, k) else { continue };
        let net = &sc3.nets[sc3.pads[p].net as usize].name;
        match rim_of(&sc3, p) {
            Some(Rim::Via(x, y)) => lines.push(format!("astar: move: {} stands on the rim of a via of its net ({}, the via at {:.2},{:.2}) and is joined by that alone: no track comes onto the pad", name, net, x, y)),
            Some(Rim::Track(width, off)) => lines.push(format!("astar: move: {} is joined by a track of its net that only touches it ({}, {:.3} mm wide, its middle line {:.3} mm off the pad): no track comes onto the pad", name, net, width, off)),
            None => {}
        }
    }
    // (a stated pair of a moved pad left worse than it came: through vias, or with another net between;
    // and a stated near pair a way was looked for for, where the move changed copper, and none laid,
    // `Router::near_not`: the once, with why)
    let not: Vec<(String, String, String, String)> = {
        let r = &routed.router;
        r.near_not.iter().map(|(b, t, why)| (pad_name(&r.sc, *b), pad_name(&r.sc, *t), r.sc.nets[r.sc.pads[*b].net as usize].name.clone(), why.clone())).collect()
    };
    lines.extend(pair_lines(&sc_in, &sc3, cfg, &|p: &str| is_moved(p), &|n: &str| again_nets.iter().chain(again_of.iter()).any(|a| a == n), &not));
    // (a pair's line is said of a pair the move opened: one a net of which it lifted)
    let opened: Vec<String> = sc.pairs.iter().filter(|p| [p.p, p.n].iter().any(|&k| nets.contains(&sc.nets[k as usize].name))).flat_map(|p| [p.p, p.n]).map(|k| format!("astar: pair: {} and its mate:", sc.nets[k as usize].name)).collect();
    lines.extend(routed.lines(true).iter().filter(|l| opened.iter().any(|o| l.starts_with(o.as_str()))).cloned());
    let refill = sc.copper.zones.iter().any(|z| z.net != 0 && z.outline.len() >= 3);
    // (the pads that were open as the board came and are open still, each named: the board is written)
    for &p in &all_open {
        lines.push(format!("astar: move: {} at {:.2},{:.2} was open as the board came and is open still", pad_name(&sc3, p), sc3.pads[p].x, sc3.pads[p].y));
    }
    let what = if all_open.is_empty() { what } else { format!("{}; {} pad(s) that were open as the board came are open still", what, all_open.len()) };
    // (copper the move did not lift that lies in an area that keeps its net out, `Router::stands_shut`:
    // the board is written and the move ends as a route with a doubt does)
    let code = if lines.iter().any(|l| l.starts_with("astar: IN AN AREA:")) { exit::UNSURE } else { exit::WHOLE };
    Ok(Try { ok: true, code, lines, text, plan, mm: whole(&sc3), lost: lost_pairs, refill, what, open: Vec::new(), want: Also::default() })
    };
    let good = |t: &Try| t.ok && t.lost == 0;
    // (a routing that asks more for a pair it laid again is no result of the lift: the move is routed
    // again with what it asks, `move_board`, whichever of the lift's routings it is)
    let asks = |t: &Try| !t.want.up.is_empty() || !t.want.apart.is_empty();
    // (the board is routed again as KiCad reads it only where a pad on a rim is what was left open)
    let attempt = |seeded: &[u16]| -> Result<Try, i32> {
        let t = attempt(seeded, true)?;
        if t.ok || !t.open.iter().any(|p| rim_pads.contains(p)) {
            return Ok(t);
        }
        let plain = attempt(seeded, false)?;
        Ok(if plain.ok || asks(&plain) { plain } else { t })
    };
    let mut kept = match attempt(&seeds) {
        Ok(t) => t,
        Err(c) => return c,
    };
    if asks(&kept) {
        *wants = std::mem::take(&mut kept.want);
        return kept.code;
    }
    if !seeds.is_empty() {
        let names_of = seeds.iter().map(|&k| sc_cut.nets[k as usize].name.clone()).collect::<Vec<_>>().join(" ");
        if good(&kept) && kept.mm <= before_mm + 1e-6 {
            eprintln!("astar: move: laid first, through what stood in their way: {}. Kept: the board closes with {:.1} mm of track, {:.1} before the move", names_of, kept.mm, before_mm);
        } else {
            let mut plain = match attempt(&[]) {
                Ok(t) => t,
                Err(c) => return c,
            };
            // (routed as it stood, the board is no more a result where a pair asks more)
            if asks(&plain) {
                *wants = std::mem::take(&mut plain.want);
                return plain.code;
            }
            let said = |t: &Try| if !t.ok { "does not close".to_string() } else if t.lost > 0 { format!("loses {} stated pair(s)", t.lost) } else { format!("closes with {:.1} mm of track", t.mm) };
            if cfg.verbose {
                for l in &kept.lines {
                    eprintln!("astar: move: laid first: {}", l.trim_start_matches("astar: "));
                }
            }
            let seeded_wins = good(&kept) && !(good(&plain) && plain.mm < kept.mm);
            eprintln!("astar: move: laid first, through what stood in their way ({}), the board {}; routed as it stood it {}; {:.1} mm before the move. Kept: {}", names_of, said(&kept), said(&plain), before_mm, if seeded_wins { "laid first" } else { "as it stood" });
            if !seeded_wins {
                kept = plain;
            }
        }
    }
    if let (false, true, Some(shut)) = (kept.ok, least || !legged.is_empty(), shut) {
        *shut = Some(level_why(&kept.lines, &kept.what));
        return kept.code;
    }
    for l in kept.lines.iter().chain(yards.iter()) {
        eprintln!("{}", l);
    }
    if !kept.ok {
        eprintln!("astar: move: {}; {:.2} s", kept.what, t0.elapsed().as_secs_f64());
        return kept.code;
    }
    let (plan, text, what, code) = (kept.plan, kept.text, kept.what, kept.code);
    if let Some(p) = run.plan {
        if let Err(e) = std::fs::write(p, &plan) {
            return fail(&format!("cannot write {}: {}", p, e));
        }
    }
    if let Err(e) = std::fs::write(run.out, text).map_err(|e| format!("cannot write {}: {}", run.out, e)).and_then(|_| copy_siblings(run.board, run.out).map(|_| ())) {
        return fail(&e);
    }
    if kept.refill {
        eprintln!("astar: REFILL: {} has pours, and astar fills none: their fill is as the board came. Refill before the board is judged or made", run.out);
    }
    eprintln!("astar: move: {}; {:.2} s", what, t0.elapsed().as_secs_f64());
    code
}

/// Why a move's board is not written, as the move's last line says it: the pads left open, counted;
/// what moved standing too near what stayed; and what the move's own check finds, counted by kind
/// (`check::of_run_by_kind`).
fn unwritten(open: usize, near: bool, found: &str) -> String {
    let near = if near { ", and what moved stands too near what stayed" } else { "" };
    let found = if found.is_empty() { String::new() } else { format!(", and its own check finds {}", found) };
    format!("{} pad(s) open{}{}", open, near, found)
}

/// What the line of a level that does not close gives as why: the lines of the board as it would be
/// written where the level said any, else why its board is not written (`unwritten`), off its last
/// line.
fn level_why(lines: &[String], what: &str) -> String {
    let written: Vec<&str> = lines.iter().filter(|l| l.contains("the board as it would be written")).map(|l| l.trim_start_matches("astar: move: ")).collect();
    if written.is_empty() {
        what.rsplit("; ").next().unwrap_or("").split(": ").next().unwrap_or("").trim().to_string()
    } else {
        written.join("; ")
    }
}

/// A net's copper on a board: mm of track and its vias.
fn copper_of(sc: &Scene, name: &str) -> (f64, usize) {
    let Some(k) = sc.nets.iter().position(|n| n.name == name) else { return (0.0, 0) };
    let piece = |p: &crate::scene::PathPiece| match p {
        crate::scene::PathPiece::Line(a) => (a[2] - a[0]).hypot(a[3] - a[1]),
        // (start, middle, end: the arc as its two chords' arcs on the circle through the three)
        crate::scene::PathPiece::Arc(a) => {
            let d = 2.0 * (a[0] * (a[3] - a[5]) + a[2] * (a[5] - a[1]) + a[4] * (a[1] - a[3]));
            if d.abs() < 1e-12 {
                return (a[4] - a[0]).hypot(a[5] - a[1]);
            }
            let sq = |i: usize| a[i] * a[i] + a[i + 1] * a[i + 1];
            let (ux, uy) = ((sq(0) * (a[3] - a[5]) + sq(2) * (a[5] - a[1]) + sq(4) * (a[1] - a[3])) / d, (sq(0) * (a[4] - a[2]) + sq(2) * (a[0] - a[4]) + sq(4) * (a[2] - a[0])) / d);
            let r = (a[0] - ux).hypot(a[1] - uy);
            let half = |c: f64| (c / 2.0 / r).min(1.0).asin();
            2.0 * r * (half((a[2] - a[0]).hypot(a[3] - a[1])) + half((a[4] - a[2]).hypot(a[5] - a[3])))
        }
    };
    // (a sum of nothing is -0.0, and would be printed so)
    (sc.copper.tracks.iter().filter(|t| t.net as usize == k && !t.drawn).map(|t| t.path.iter().map(piece).sum::<f64>()).sum::<f64>() + 0.0, sc.copper.vias.iter().filter(|v| v.net as usize == k).count())
}

/// How a stated pair lies on a board: its net, the pads' layer, the vias in the copper that joins the
/// two pads (none where tracks of the net on that layer join them), and another net's track or via on
/// the straight line between the two pads on that layer (whose, which, where). None for a pair that
/// is not two pads of one net on one layer, or that the board leaves open.
fn pair_lies(sc: &Scene, a: &str, b: &str) -> Option<(usize, usize, usize, Option<(u16, &'static str, (f64, f64))>)> {
    use crate::geom::seg_seg_dist2;
    let pad_of = |name: &str| sc.pads.iter().position(|p| format!("{}.{}", p.ref_, p.num) == name);
    let nl = sc.layers.len();
    let on = |p: &crate::scene::Pad, l: usize| p.tht || l == if p.back { nl - 1 } else { 0 };
    let (pa, pb) = (pad_of(a)?, pad_of(b)?);
    let (qa, qb) = (&sc.pads[pa], &sc.pads[pb]);
    let k = qa.net as usize;
    let l = (0..nl).find(|&l| on(qa, l) && on(qb, l)).filter(|_| k != 0 && qb.net as usize == k)?;
    // the net's copper as it lies: from the one pad to the other by tracks on the layer alone, else
    // by the fewest pieces, and the vias among those
    let Lies { ts, adj, .. } = lies(sc, k);
    let pads = &sc.nets[k].pads;
    let n = adj.len() - pads.len();
    let (va, vb) = (pads.iter().position(|&p| p == pa)?, pads.iter().position(|&p| p == pb)?);
    let way = |flat: bool| -> Option<usize> {
        let ok = |v: usize| !flat || if v >= n { on(&sc.pads[pads[v - n]], l) } else { v < ts.len() && sc.copper.tracks[ts[v]].layer == l };
        let mut from: Vec<Option<usize>> = vec![None; adj.len()];
        let mut todo = std::collections::VecDeque::from([n + va]);
        from[n + va] = Some(n + va);
        while let Some(u) = todo.pop_front() {
            if u == n + vb {
                let (mut vias, mut at) = (0, u);
                while at != n + va {
                    vias += (at < n && at >= ts.len()) as usize;
                    at = from[at].unwrap();
                }
                return Some(vias);
            }
            for &v in adj[u].iter().filter(|&&v| ok(v)) {
                if from[v].is_none() {
                    from[v] = Some(u);
                    todo.push_back(v);
                }
            }
        }
        None
    };
    let vias = match way(true) {
        Some(_) => 0,
        None => way(false)?,
    };
    let (ca, cb) = ((qa.x, qa.y), (qb.x, qb.y));
    // (said where the track is nearest the middle of the line between the two pads)
    let mid = ((ca.0 + cb.0) / 2.0, (ca.1 + cb.1) / 2.0);
    let nearest = |s: &((f64, f64), (f64, f64))| {
        let (dx, dy) = (s.1 .0 - s.0 .0, s.1 .1 - s.0 .1);
        let u = (((mid.0 - s.0 .0) * dx + (mid.1 - s.0 .1) * dy) / (dx * dx + dy * dy).max(1e-18)).clamp(0.0, 1.0);
        (s.0 .0 + dx * u, s.0 .1 + dy * u)
    };
    let track = sc.copper.tracks.iter().filter(|t| t.net as usize != k && !t.drawn && t.layer == l).find_map(|t| track_lines(t).into_iter().find(|s| seg_seg_dist2(ca, cb, s.0, s.1).sqrt() <= t.width / 2.0).map(|s| (t.net, "track", nearest(&s))));
    let via = sc.copper.vias.iter().filter(|v| v.net as usize != k && v.span.map_or(true, |(x, z)| x.min(z) <= l && l <= x.max(z))).find(|v| seg_seg_dist2(ca, cb, (v.x, v.y), (v.x, v.y)).sqrt() <= v.size / 2.0).map(|v| (v.net, "via", (v.x, v.y)));
    Some((k, l, vias, track.or(via)))
}

/// What a move leaves a stated pair of a moved pad as, a line a pair, where that is worse than the pair
/// came: joined through more vias, or with another net's copper between its two pads where there was
/// none (`pair_lies`; `sc0` the board as it came). And the stated near pairs a way was looked for for
/// and none laid (`not`: the pad, its mate, their net, why), in the pair's one line, where the call
/// is about the pair: one with a moved pad, one of a net named to be laid again (`again`), or one the
/// board came with joined on its layer with no via between. A pair of none of these is looked at
/// because copper changed beside it, and is as the board came: the call says nothing of it.
///
/// A pair is said of the board as written (`sc`). `not` is what a way looked for found when it was
/// looked for; the net's own job may lay a track between the two pads all the same, through the
/// copper that held the way, and the rounds then move that copper off. Where tracks of the net join
/// the two pads on their layer with no via between, none is said to be unlaid.
fn pair_lines(sc0: &Scene, sc: &Scene, cfg: &Cfg, moved: &dyn Fn(&str) -> bool, again: &dyn Fn(&str) -> bool, not: &[(String, String, String, String)]) -> Vec<String> {
    let mut out = Vec::new();
    let mut seen: Vec<(&str, &str)> = Vec::new();
    let not: Vec<&(String, String, String, String)> = not.iter().filter(|x| pair_lies(sc, &x.0, &x.1).map_or(true, |p| p.2 > 0)).collect();
    let same = |x: &(String, String, String, String), a: &str, b: &str| (x.0 == a && x.1 == b) || (x.0 == b && x.1 == a);
    let unlaid = |x: &(String, String, String, String)| format!("no track of its own is laid: {}", x.3);
    let mut used: Vec<usize> = Vec::new();
    for (a, b) in cfg.near.iter().chain(cfg.bypass.iter()).chain(cfg.taps.iter()) {
        if (!moved(a) && !moved(b)) || seen.iter().any(|x| (x.0 == a && x.1 == b) || (x.0 == b && x.1 == a)) {
            continue;
        }
        seen.push((a.as_str(), b.as_str()));
        let Some((k, l, vias, between)) = pair_lies(sc, a, b) else { continue };
        let (vias0, between0) = pair_lies(sc0, a, b).map_or((0, false), |x| (x.2, x.3.is_some()));
        let at = not.iter().position(|x| same(x, a, b));
        used.extend(at);
        let mut said: Vec<String> = at.iter().map(|&i| unlaid(not[i])).collect();
        if vias > vias0 {
            // (said once: the reason no track is laid stands before it where one was looked for)
            let none = if at.is_some() { String::new() } else { format!(": no track of its own joins the two on {}", sc.layers[l]) };
            said.push(format!("joined through {} via(s), {} before the move{}", vias, vias0, none));
        }
        if let Some((net, what, at)) = between.filter(|_| !between0) {
            said.push(format!("{}'s {} between its two pads, near {:.2},{:.2}@{}, none before the move", sc.nets[net as usize].name, what, at.0, at.1, sc.layers[l]));
        }
        if !said.is_empty() {
            out.push(format!("astar: move: the stated pair {}={} ({}): {}", a, b, sc.nets[k].name, said.join("; ")));
        }
    }
    // (and those the lines above did not say, where the call is about the pair: a moved pad's that the
    // board leaves open, one of a net named to be laid again, one that came with a track of its own)
    for (_, x) in not.iter().enumerate().filter(|(i, _)| !used.contains(i)) {
        let came = || pair_lies(sc0, &x.0, &x.1).map_or(false, |p| p.2 == 0);
        if moved(&x.0) || moved(&x.1) || again(&x.2) || came() {
            out.push(format!("astar: move: the stated pair {}={} ({}): {}", x.0, x.1, x.2, unlaid(x)));
        }
    }
    out
}

/// The stated pairs of a plan that have their track, by net: "CAP=PIN".
fn pair_tracks(plan: &str) -> std::collections::BTreeMap<String, Vec<String>> {
    let mut out: std::collections::BTreeMap<String, Vec<String>> = Default::default();
    if let Ok(j) = crate::json::parse(plan) {
        for r in j.get("bypass").arr().iter().filter(|r| r.get("laid").b()) {
            if let (Some(n), Some(c), Some(p)) = (r.get("net").s(), r.get("cap").s(), r.get("pin").s()) {
                out.entry(n.to_string()).or_default().push(format!("{}={}", c, p));
            }
        }
    }
    out
}

/// `astar free`: see the module's words. Exit 0 every pad joined, 1 pads still open, 2 the input could
/// not be taken, 4 astar's own check found fault with what it wrote, 5 every pad joined and copper of
/// the board it wrote lies in an area that keeps its net out (`astar: IN AN AREA:`, said of the board
/// that is written whichever way it came to be so: beside the 1 too, and of no board that is not written).
pub fn free_board(run: &BoardRun, cfg: &Cfg, ask: &Ask) -> i32 {
    if let Some((parts, how)) = &ask.shift {
        return move_board(run, cfg, parts, how, ask.reach, ask.laid_first, &ask.again);
    }
    let far = ask.reach.unwrap_or(3.0).max(1.0);
    // (the first lift is 2 mm: on the audio board 1 mm freed no pad, and a round that frees none is the dear one)
    let near = far.min(2.0);
    let t0 = std::time::Instant::now();
    let tick = |what: &str| {
        if cfg.verbose {
            eprintln!("astar: free: {:7.2} s: {}", t0.elapsed().as_secs_f64(), what);
        }
    };
    let rd_in = match read(run.board) {
        Ok(rd) => rd,
        Err(e) => return fail(&e.to_string()),
    };
    let sc_in = match rd_in.to_scene() {
        Ok(sc) => sc,
        Err(e) => return fail(&format!("{}: {}", run.board, e)),
    };

    // what hung loose on the board as it came is the board's own, and no trim takes it
    let all_nets: Vec<String> = sc_in.nets.iter().map(|n| n.name.clone()).collect();
    tick("the board read");
    let spare = super::scoot::loose_ends(&rd_in, &sc_in, &all_nets);
    tick("its loose ends taken");
    // (the board before any part moved: what was joined on it as it came is asked of this one)
    let sc_came = sc_in.clone();
    // a part moved first: tracks stay where they were, and its pads are freed at both places
    let mut pins = ask.pins.clone();
    let mut was: Vec<(String, (f64, f64))> = Vec::new();
    let (rd_in, sc_in) = match &ask.moved {
        None => (rd_in, sc_in),
        Some((name, by)) => {
            let moved = match super::scoot::move_part(&rd_in, &sc_in, name, *by) {
                Ok(m) => m,
                Err(e) => return fail(&format!("free: {}", e)),
            };
            eprintln!("astar: free: {} moved by {},{} with {} via(s) in its pads; its {} pad(s) are freed where they were and where they are", name, by.0, by.1, moved.vias, moved.pads.len());
            for (pad, old, _) in &moved.pads {
                pins.push(pad.clone());
                was.push((pad.clone(), *old));
            }
            match reread(moved.text, run.board) {
                // (another part's pad cannot be lifted out of the way: said now, before anything is routed)
                Ok((_, sc)) if super::scoot::pads_stand(&sc, name).iter().any(|l| l.contains(" mm of pad ")) => {
                    for l in super::scoot::pads_stand(&sc, name).iter().filter(|l| l.contains(" mm of pad ")) {
                        eprintln!("{}", l);
                    }
                    eprintln!("astar: free: {} moved by {},{} stands on another part's pads: {} is not written", name, by.0, by.1, run.out);
                    return exit::OPEN;
                }
                Ok(x) => {
                    for l in shared("free", &rd_in.yards, &x.0.yards, std::slice::from_ref(name)) {
                        eprintln!("{}", l);
                    }
                    x
                }
                Err(e) => return fail(&format!("free: the board with {} moved: {}", name, e)),
            }
        }
    };
    pins.sort();
    pins.dedup();

    // the base: the board as routed (what that joins is kept), or as it came when the pads are named
    let mut reach: BTreeMap<usize, f64> = BTreeMap::new();
    let (base_text, was_open): (String, usize) = if pins.is_empty() {
        // (routed the once: what it leaves open is lifted round, and the board is routed whole at the end)
        let mut first = cfg.clone();
        first.once = true;
        let routed = match crate::route(sc_in.clone(), &first) {
            Ok(r) => r,
            Err(e) => return fail(&format!("{}: {}", run.board, e)),
        };
        tick("the board routed");
        let open = open_pads(&routed);
        eprintln!("astar: free: the board as routed leaves {} pad(s) open{}", open.len(), if open.is_empty() { String::new() } else { format!(": {}", open.iter().map(|&p| pad_name(&sc_in, p)).collect::<Vec<_>>().join(" ")) });
        reach.extend(open.iter().map(|&p| (p, near)));
        match laid(&rd_in, &routed, run.seed) {
            Ok(t) => (t, open.len()),
            Err(e) => return fail(&format!("free: {}", e)),
        }
    } else {
        for name in &pins {
            match (0..sc_in.pads.len()).find(|&p| pad_name(&sc_in, p) == *name) {
                Some(p) => {
                    reach.insert(p, near);
                }
                None => return fail(&format!("free: the board has no pad {}", name)),
            }
        }
        (rd_in.board.doc.text().to_string(), reach.len())
    };
    // (pads are the board's, and no round changes them: a pad's number is the same in every round)
    let (rd0, sc0) = match reread(base_text.clone(), run.board) {
        Ok(x) => x,
        Err(e) => return fail(&format!("free: the board as routed: {}", e)),
    };
    tick("the base laid and read");
    let at = |p: usize| (sc0.pads[p].x, sc0.pads[p].y);
    let was: Vec<(usize, (f64, f64))> = was.iter().filter_map(|(n, old)| (0..sc0.pads.len()).find(|&p| pad_name(&sc0, p) == *n).map(|p| (p, *old))).collect();

    struct Round {
        rd: Read,
        sc: Scene,
        routed: Routed,
        nets: Vec<String>,
        open: Vec<usize>,
        reach: BTreeMap<usize, f64>,
        left: Vec<String>,
        whole: Vec<String>,
    }
    // per net, when the pads are named: was it apart on the board as it came, by the route's own count
    // (a route of it would lay copper)? A pour KiCad fills can join what the route's model of the fill
    // does not, and such a net laid again is wired whole, across the board
    let mut apart: BTreeMap<String, bool> = BTreeMap::new();
    // the places a pad is freed at: where it is, and where it was when its part moved
    let places = |p: usize, r: f64| -> Vec<((f64, f64), f64)> { std::iter::once((at(p), r)).chain(was.iter().filter(|(q, _)| *q == p).map(|(_, old)| (*old, r))).collect() };
    let mut best: Option<Round> = None;
    let mut tried: BTreeMap<usize, f64> = BTreeMap::new();
    // (a round whose pads can reach further is routed the once: what stays open is lifted wider, which
    // is this command's own answer to it; at the full reach the route tries all it knows)
    let mut all = false;
    for _ in 0..12 {
        if reach.is_empty() {
            break;
        }
        let windows: Vec<((f64, f64), f64)> = reach.iter().flat_map(|(&p, &r)| places(p, r)).collect();
        let mut lifted = match super::scoot::lift_window(&rd0, &sc0, &windows) {
            Ok(l) => l,
            Err(e) => return fail(&format!("free: {}", e)),
        };
        let own: Vec<String> = reach.keys().map(|&p| sc0.nets[sc0.pads[p].net as usize].name.clone()).collect();
        let (mut left, mut whole): (Vec<String>, Vec<String>) = (Vec::new(), Vec::new());
        if !pins.is_empty() {
            let mut ask_of: Vec<String> = lifted.nets.iter().chain(own.iter()).filter(|n| !apart.contains_key(*n)).cloned().collect();
            ask_of.sort();
            ask_of.dedup();
            if !ask_of.is_empty() {
                let mut probe = cfg.clone();
                probe.nets = ask_of.clone();
                probe.except = Vec::new();
                probe.once = true;
                let came = match crate::route(sc_came.clone(), &probe) {
                    Ok(r) => r,
                    Err(e) => return fail(&format!("{}: {}", run.board, e)),
                };
                let r = &came.router;
                for n in ask_of {
                    let a = r.jobs.iter().any(|j| r.sc.nets[j.net as usize].name == n && !(j.done && j.open.is_empty() && j.tracks.is_empty() && j.vias.is_empty()));
                    apart.insert(n, a);
                }
            }
            // a net that was apart keeps its copper, and is not laid again; a freed pad's own net must be
            left = lifted.nets.iter().filter(|n| apart[*n] && !own.contains(n)).cloned().collect();
            // (said of a moved part's pad; a pad named by --pin is one the run was asked to join)
            let named: Vec<&String> = reach.keys().filter(|&&p| ask.pins.contains(&pad_name(&sc0, p))).map(|&p| &sc0.nets[sc0.pads[p].net as usize].name).collect();
            whole = own.iter().filter(|n| apart[*n] && !named.contains(n)).cloned().collect();
            whole.sort();
            whole.dedup();
            if !left.is_empty() {
                lifted = match super::scoot::lift_window_sparing(&rd0, &sc0, &windows, &left) {
                    Ok(l) => l,
                    Err(e) => return fail(&format!("free: {}", e)),
                };
            }
        }
        tick("lifted");
        let (rd, sc) = match reread(lifted.text, run.board) {
            Ok(x) => x,
            Err(e) => return fail(&format!("free: the board as lifted: {}", e)),
        };
        tick("the lifted board read");
        // only the patch is routed: the nets that lost copper and the nets of the pads to free
        // (whatever nets the run was asked for: a net that lost copper is laid again)
        let mut patch = cfg.clone();
        let mut names: Vec<String> = lifted.nets.iter().cloned().chain(own.iter().cloned()).collect();
        names.sort();
        names.dedup();
        patch.nets = names;
        patch.except = Vec::new();
        patch.once = !all;
        let routed = match crate::route(sc.clone(), &patch) {
            Ok(r) => r,
            Err(e) => return fail(&format!("free: the board as lifted: {}", e)),
        };
        tick("the patch routed");
        for (&p, &r) in &reach {
            let t = tried.entry(p).or_insert(0.0);
            *t = t.max(r);
        }
        let open = open_pads(&routed);
        eprintln!("astar: free: {} pad(s) freed, {:.0} mm at most: {} pieces of track and {} vias of {} nets lifted and laid again: {} pad(s) open", reach.len(), reach.values().cloned().fold(0.0, f64::max), lifted.tracks, lifted.vias, lifted.nets.len(), open.len());
        // a pad still open reaches further. A pad open that was not freed: where its net lost copper
        // to a pad that was, the net is open there and not at this pad, and that one reaches further;
        // a pad the new copper shut in starts
        let mut next = reach.clone();
        for &p in &open {
            if let Some(r) = next.get_mut(&p) {
                *r = (reach[&p] + 1.0).min(far);
                continue;
            }
            let net = &sc0.nets[sc0.pads[p].net as usize].name;
            let mut lost = false;
            if lifted.nets.contains(net) {
                for (&q, &r) in &reach {
                    if super::scoot::lift_window_sparing(&rd0, &sc0, &places(q, r), &left).map_or(false, |l| l.nets.contains(net)) {
                        lost = true;
                        *next.get_mut(&q).unwrap() = (r + 1.0).min(far);
                    }
                }
            }
            if !lost {
                next.insert(p, near);
            }
        }
        let grew = next != reach;
        if best.as_ref().map_or(open.len() < was_open, |b| open.len() < b.open.len()) {
            best = Some(Round { rd, sc, routed, nets: patch.nets.clone(), open: open.clone(), reach: reach.clone(), left, whole });
        }
        if open.is_empty() {
            break;
        }
        if !grew {
            if all {
                break;
            }
            all = true;
            continue;
        }
        reach = next;
    }
    // the round kept is checked, laid and trimmed: what the route did not come back to is a tail by
    // KiCad's count, and goes; what hung loose on the board as it came stays
    struct Kept {
        text: String,
        open: Vec<usize>,
        reach: BTreeMap<usize, f64>,
        lines: Vec<String>,
        faults: usize,
        pours: bool,
        nets: Vec<String>,
        left: Vec<String>,
        whole: Vec<String>,
    }
    let best: Option<Kept> = match best {
        None => None,
        Some(b) => {
            let (said, faults) = crate::check::of_run(&b.rd.scene, &b.sc, &b.routed.plan());
            let text = laid(&b.rd, &b.routed, run.seed).and_then(|t| reread(t, run.board)).and_then(|(rd2, sc2)| super::scoot::trim_tails(&rd2, &sc2, &b.nets, &spare));
            let (text, trimmed) = match text {
                Ok(t) => (t.text, (t.tracks, t.vias)),
                Err(e) => return fail(&format!("free: {}", e)),
            };
            tick("checked, laid, trimmed");
            let mut lines = b.routed.lines(cfg.verbose);
            lines.extend(said);
            if trimmed.0 + trimmed.1 > 0 {
                lines.push(format!("astar: free: {} pieces of track and {} vias the new copper did not come back to are taken off", trimmed.0, trimmed.1));
            }
            Some(Kept { text, open: b.open, reach: b.reach, lines, faults, pours: b.sc.copper.zones.iter().any(|z| z.net != 0 && z.outline.len() >= 3), nets: b.nets, left: b.left, whole: b.whole })
        }
    };

    let (text, open, faults) = match &best {
        Some(b) => {
            for l in b.lines.iter().filter(|l| l.starts_with("astar: free:")) {
                eprintln!("{}", l);
            }
            // what was done, a line a pad
            for (&p, &r) in &b.reach {
                let one = super::scoot::lift_window_sparing(&rd0, &sc0, &[(at(p), r)], &b.left).ok();
                let (n, v, nets) = one.map_or((0, 0, String::new()), |l| (l.tracks, l.vias, l.nets.join(" ")));
                eprintln!(
                    "astar: free: {} ({}) at {:.2},{:.2}: within {:.0} mm, {} pieces of track and {} vias{}: {}",
                    pad_name(&sc0, p),
                    sc0.nets[sc0.pads[p].net as usize].name,
                    at(p).0,
                    at(p).1,
                    r,
                    n,
                    v,
                    if nets.is_empty() { String::new() } else { format!(" ({})", nets) },
                    if b.open.contains(&p) { "still open" } else { "joined" }
                );
            }
            for n in &b.left {
                eprintln!("astar: free: {} is left where it lies, in the way or not: by astar's count it was not all joined on the board as it came (a pour KiCad fills may join it), and laid again it would be wired whole, across the board", n);
            }
            for n in &b.whole {
                eprintln!("astar: free: {} is a freed pad's net and was not all joined on the board as it came, by astar's count (a pour KiCad fills may join it): it is wired whole, and may have copper far from the pad that it did not need", n);
            }
            if b.pours {
                eprintln!("astar: REFILL: {} has pours, and astar fills none: their fill is as the board came. Refill before the board is judged or made", run.out);
            }
            (b.text.clone(), b.open.clone(), b.faults)
        }
        None => {
            if was_open > 0 {
                eprintln!("astar: free: lifting joined no more than the board as {0}: it is written as {0}, nothing lifted", if pins.is_empty() { "routed" } else if ask.moved.is_some() { "moved" } else { "it came" });
            }
            (base_text, reach.keys().copied().collect(), 0)
        }
    };
    tick("the pads' lines said");
    // the whole board routed once more as it now stands: a patch is routed with the other nets left out,
    // and what the board as a whole still wants (a piece left apart, a drop to a plane) is laid here
    // (copper left where it lies in an area that keeps its net out, `Router::stands_shut`: the line for
    // the board that will be written, whichever way it came to be so. It is said once the board is
    // written, and with no pad open the run then ends as a route with a doubt does. Where copper was
    // lifted the routing of the whole board has the line)
    let inside: Option<String>;
    let (text, open, faults) = if best.is_some() {
        let done = reread(text, run.board).and_then(|(rd, sc)| {
            // (a run asked for some nets only still answers for the nets it lifted; one whose pads were
            // named took the board as it is, and lays nothing for a net it did not lift)
            let mut whole = cfg.clone();
            let lifted = best.as_ref().map_or(Vec::new(), |b| b.nets.clone());
            if !pins.is_empty() {
                whole.nets = lifted;
                whole.except.clear();
            } else if !whole.nets.is_empty() {
                whole.nets.extend(lifted);
            }
            let routed = crate::route(sc.clone(), &whole).map_err(|e| e.to_string())?;
            let (said, found) = crate::check::of_run(&rd.scene, &sc, &routed.plan());
            let text = laid(&rd, &routed, run.seed)?;
            Ok((text, open_pads(&routed), found, routed.lines(false), said))
        });
        match done {
            Ok((text, open2, found, lines, said)) => {
                for l in lines.iter().filter(|l| l.contains("nets joined") || l.starts_with("astar: open:")).chain(said.iter()) {
                    eprintln!("{}", l);
                }
                inside = lines.into_iter().find(|l| l.starts_with("astar: IN AN AREA:"));
                (text, open2, faults + found)
            }
            Err(e) => return fail(&format!("free: the board as freed: {}", e)),
        }
    } else {
        // (nothing was lifted: the board will be written as it was routed, as it came or as it was moved,
        // and no routing of it as it stands is at hand, so it is read for the line)
        inside = match stands_shut(&sc0, cfg) {
            Ok(l) => l,
            Err(e) => return fail(&format!("free: the board with nothing lifted: {}", e)),
        };
        tick("the board with nothing lifted read for copper in an area");
        (text, open, faults)
    };
    tick("the whole board routed once more");
    // What is written is what is checked, as in a move: the board as it will be written read once more
    // by the route, against its read of the board as it came. (A pad still open is said below, and its
    // net is not held against the board twice.)
    if best.is_some() {
        let mut once = cfg.clone();
        once.once = true;
        once.pairs_at = Some(Vec::new());
        let back = read(run.board).map_err(|e| e.to_string()).and_then(|rd_c| {
            let r = crate::route(sc_came.clone(), &once).map_err(|e| e.to_string())?;
            let mut came = came_of(&rd_c, &sc_came, &r);
            for &p in &open {
                let n = sc0.nets[sc0.pads[p].net as usize].name.clone();
                came.open.push(n.clone());
                came.laid.0.push(n);
            }
            let (rd3, sc3) = reread(text.clone(), run.board)?;
            read_back("free", &rd3, &sc3, &once, &came, &sc_came)
        });
        match back {
            Ok((parted, gains)) => {
                for l in parted.iter().chain(gains.iter()) {
                    eprintln!("{}", l);
                }
                if !parted.is_empty() {
                    eprintln!("astar: free: the board as it would be written is not whole where the board as it came was: {} is not written", run.out);
                    return exit::FAULT;
                }
            }
            Err(e) => return fail(&format!("free: the board as it would be written: {}", e)),
        }
        tick("the board as written read by the route");
    }
    // a part that moved must stand clear of what could not be lifted: another part's pad, copper kept
    if let Some((name, _)) = &ask.moved {
        let near = match reread(text.clone(), run.board) {
            Ok((_, sc)) => super::scoot::pads_stand(&sc, name),
            Err(e) => return fail(&format!("free: the board as freed: {}", e)),
        };
        if !near.is_empty() {
            for l in &near {
                eprintln!("{}", l);
            }
            eprintln!("astar: free: {} stands too near what stays where it was moved to: {} is not written", name, run.out);
            return exit::OPEN;
        }
    }
    if ask.whole_or_nothing && (!open.is_empty() || faults > 0) {
        for &p in &open {
            eprintln!("astar: free: {} at {:.2},{:.2} is still open with the copper up to {:.0} mm round it lifted", pad_name(&sc0, p), at(p).0, at(p).1, tried.get(&p).copied().unwrap_or(far));
        }
        return if faults > 0 { exit::FAULT } else { exit::OPEN };
    }
    if let Err(e) = std::fs::write(run.out, text).map_err(|e| format!("cannot write {}: {}", run.out, e)).and_then(|_| copy_siblings(run.board, run.out).map(|_| ())) {
        return fail(&e);
    }
    if let Some(l) = &inside {
        eprintln!("{}", l);
    }
    for &p in &open {
        eprintln!("astar: free: {} at {:.2},{:.2} is still open with the copper up to {:.0} mm round it lifted: more room is wanted there (a part or a track moved: astar scoot)", pad_name(&sc0, p), at(p).0, at(p).1, tried.get(&p).copied().unwrap_or(far));
    }
    eprintln!("astar: free: {} pad(s) were open, {} are", was_open, open.len());
    if faults > 0 {
        exit::FAULT
    } else if !open.is_empty() {
        exit::OPEN
    } else if inside.is_some() {
        exit::UNSURE
    } else {
        exit::WHOLE
    }
}

/// A track by its middle line: each straight piece, and each arc as short chords.
fn track_lines(t: &crate::scene::OldTrack) -> Vec<((f64, f64), (f64, f64))> {
    use crate::scene::PathPiece;
    t.path.iter().flat_map(|p| {
        let pts = match p {
            PathPiece::Line(v) => vec![(v[0], v[1]), (v[2], v[3])],
            PathPiece::Arc(v) => crate::geom::arc_points((v[0], v[1]), (v[2], v[3]), (v[4], v[5]), 0.005),
        };
        pts.windows(2).map(|w| (w[0], w[1])).collect::<Vec<_>>()
    }).collect()
}

/// A track by its pieces' ends, as a lift names it (`scoot::Named`).
fn track_ends(t: &crate::scene::OldTrack) -> Vec<((f64, f64), (f64, f64))> {
    t.path.iter().map(|p| match p {
        crate::scene::PathPiece::Line(v) => ((v[0], v[1]), (v[2], v[3])),
        crate::scene::PathPiece::Arc(v) => ((v[0], v[1]), (v[4], v[5])),
    }).collect()
}

/// The tracks of a pad's net that run from the pad, each followed to its next joint: a via, another pad
/// of the net, or where more than one other track meets it (a via is reached at its middle: a short
/// piece from a via's edge in to its middle is part of the run). Indices into the scene's tracks. Locked
/// copper and a footprint's drawing are never among them, and a run ends at either.
fn runs_from(sc: &Scene, p: usize) -> Vec<usize> {
    use crate::geom::{arc_points, seg_seg_dist2};
    use crate::scene::PathPiece;
    const TOUCH: f64 = 1e-6;
    let pad = &sc.pads[p];
    let k = pad.net;
    let nl = sc.layers.len();
    let on_layer = |q: &crate::scene::Pad, l: usize| q.tht || l == if q.back { nl - 1 } else { 0 };
    let segs = |t: &crate::scene::OldTrack| -> Vec<((f64, f64), (f64, f64))> {
        t.path.iter().flat_map(|p| {
            let pts = match p {
                PathPiece::Line(v) => vec![(v[0], v[1]), (v[2], v[3])],
                PathPiece::Arc(v) => arc_points((v[0], v[1]), (v[2], v[3]), (v[4], v[5]), 0.005),
            };
            pts.windows(2).map(|w| (w[0], w[1])).collect::<Vec<_>>()
        }).collect()
    };
    let ts: Vec<(usize, Vec<((f64, f64), (f64, f64))>)> = (0..sc.copper.tracks.len()).filter(|&i| sc.copper.tracks[i].net == k && !sc.copper.tracks[i].drawn).map(|i| (i, segs(&sc.copper.tracks[i]))).filter(|x| !x.1.is_empty()).collect();
    let half = |x: usize| sc.copper.tracks[ts[x].0].width / 2.0;
    let layer = |x: usize| sc.copper.tracks[ts[x].0].layer;
    let on_pad = |q: &crate::scene::Pad, x: usize| on_layer(q, layer(x)) && ts[x].1.iter().any(|s| q.shape.dist_seg(s.0, s.1) <= half(x) - TOUCH);
    let covers = |x: usize, e: (f64, f64)| ts[x].1.iter().any(|s| seg_seg_dist2(e, e, s.0, s.1).sqrt() <= half(x) + TOUCH);
    let ends = |x: usize| [ts[x].1[0].0, ts[x].1[ts[x].1.len() - 1].1];
    let mut got: Vec<usize> = (0..ts.len()).filter(|&x| !sc.copper.tracks[ts[x].0].locked && on_pad(pad, x)).collect();
    let mut i = 0;
    while i < got.len() {
        let x = got[i];
        i += 1;
        for e in ends(x) {
            let l = layer(x);
            if sc.nets[k as usize].pads.iter().any(|&q| on_layer(&sc.pads[q], l) && sc.pads[q].shape.dist(e.0, e.1) <= half(x)) || sc.copper.vias.iter().any(|v| v.net == k && (v.x - e.0).hypot(v.y - e.1) <= 1e-4) {
                continue;
            }
            // (what meets the run at this end: a track that ends on it, or one that passes it. One whose
            // rounded end only reaches it ends at a joint of its own, and meets nothing here)
            let end_at = |y: usize| ends(y).iter().map(|f| (f.0 - e.0).hypot(f.1 - e.1)).fold(f64::MAX, f64::min);
            let next: Vec<usize> = (0..ts.len()).filter(|&y| y != x && layer(y) == l && (end_at(y) <= 1e-4 || (covers(y, e) && end_at(y) > half(y) + TOUCH))).collect();
            if let [y] = next[..] {
                if !got.contains(&y) && !sc.copper.tracks[ts[y].0].locked && end_at(y) <= 1e-4 {
                    got.push(y);
                }
            }
        }
    }
    got.into_iter().map(|x| ts[x].0).collect()
}

/// A net's copper as it lies, as a graph: its tracks (none drawn) and then its vias are the pieces
/// 0..n, its pads the vertices n.. in the net's own order. Two pieces that touch are joined, unless
/// they meet on a pad: then the pad joins them. `stays`: the pieces that stay on the board whatever
/// is lifted (locked, in a tap's keep-out, a via in a pad).
struct Lies {
    ts: Vec<usize>,
    vs: Vec<usize>,
    stays: Vec<bool>,
    adj: Vec<Vec<usize>>,
}

fn lies(sc: &Scene, k: usize) -> Lies {
    use crate::geom::{arc_points, seg_seg_dist2};
    use crate::scene::PathPiece;
    const TOUCH: f64 = 1e-6;
    let pads = &sc.nets[k].pads;
    let np = pads.len();
    let nl = sc.layers.len();
    let taps = super::scoot::tap_boxes(sc);
    let name = &sc.nets[k].name;
    let ts: Vec<usize> = (0..sc.copper.tracks.len()).filter(|&i| sc.copper.tracks[i].net as usize == k && !sc.copper.tracks[i].drawn).collect();
    let vs: Vec<usize> = (0..sc.copper.vias.len()).filter(|&i| sc.copper.vias[i].net as usize == k).collect();
    // every piece: its layers, its straight stretches, its half width; and whether it stays on the board
    // whatever is lifted
    let mut pcs: Vec<(u32, Vec<((f64, f64), (f64, f64))>, f64)> = Vec::new();
    let mut stays: Vec<bool> = Vec::new();
    for &i in &ts {
        let t = &sc.copper.tracks[i];
        let mut segs = Vec::new();
        for p in &t.path {
            let pts = match p {
                PathPiece::Line(v) => vec![(v[0], v[1]), (v[2], v[3])],
                PathPiece::Arc(v) => arc_points((v[0], v[1]), (v[2], v[3]), (v[4], v[5]), 0.005),
            };
            segs.extend(pts.windows(2).map(|w| (w[0], w[1])));
        }
        stays.push(t.locked || segs.iter().any(|s| super::scoot::in_tap(&taps, s.0, name) || super::scoot::in_tap(&taps, s.1, name)));
        pcs.push((1 << t.layer, segs, t.width / 2.0));
    }
    for &i in &vs {
        let v = &sc.copper.vias[i];
        let mask = v.span.map_or((1u32 << nl) - 1, |(a, z)| (a.min(z)..=a.max(z)).fold(0, |m, l| m | 1 << l));
        stays.push(v.locked || v.span.is_some() || pads.iter().any(|&q| sc.pads[q].shape.dist(v.x, v.y) <= 0.0) || super::scoot::in_tap(&taps, (v.x, v.y), name));
        pcs.push((mask, vec![((v.x, v.y), (v.x, v.y))], v.size / 2.0));
    }
    let n = pcs.len();
    // the graph: pieces 0..n, pads n..n+np. Two pieces that touch are joined, unless they meet on a pad:
    // then the pad joins them
    let on: Vec<Vec<usize>> = (0..n).map(|a| (0..np).filter(|&qi| {
        let pad = &sc.pads[pads[qi]];
        let mask = if pad.tht { (1u32 << nl) - 1 } else if pad.back { 1 << (nl - 1) } else { 1 };
        pcs[a].0 & mask != 0 && pcs[a].1.iter().any(|s| pad.shape.dist_seg(s.0, s.1) <= pcs[a].2 - TOUCH)
    }).collect()).collect();
    let mut adj: Vec<Vec<usize>> = vec![Vec::new(); n + np];
    for a in 0..n {
        for &qi in &on[a] {
            adj[a].push(n + qi);
            adj[n + qi].push(a);
        }
        for b in a + 1..n {
            if pcs[a].0 & pcs[b].0 == 0 || on[a].iter().any(|q| on[b].contains(q)) {
                continue;
            }
            // (joined as the board file's own count has it, and as the trim after the route does: an end
            // of the one, or a via's middle, within the other's copper. Copper that only overlaps at
            // its edges is no joint: a piece taken for spare by that would leave an end loose)
            let ends = |x: usize| [pcs[x].1[0].0, pcs[x].1[pcs[x].1.len() - 1].1];
            let on_it = |x: usize, y: usize| ends(x).iter().any(|&e| pcs[y].1.iter().any(|t| seg_seg_dist2(e, e, t.0, t.1).sqrt() <= pcs[y].2 + TOUCH));
            if on_it(a, b) || on_it(b, a) {
                adj[a].push(b);
                adj[b].push(a);
            }
        }
    }
    Lies { ts, vs, stays, adj }
}

/// The pieces of a net's copper that are joined to no pad of it and may be lifted: (tracks, vias), by
/// their place in the scene's lists.
fn padless(sc: &Scene, k: usize) -> (Vec<usize>, Vec<usize>) {
    let Lies { ts, vs, stays, adj } = lies(sc, k);
    let n = ts.len() + vs.len();
    let mut seen = vec![false; adj.len()];
    let mut todo: Vec<usize> = (n..adj.len()).collect();
    while let Some(u) = todo.pop() {
        if !seen[u] {
            seen[u] = true;
            todo.extend(adj[u].iter().copied().filter(|&v| !seen[v]));
        }
    }
    let lone: Vec<usize> = (0..n).filter(|&x| !seen[x] && !stays[x]).collect();
    (lone.iter().filter(|&&x| x < ts.len()).map(|&x| ts[x]).collect(), lone.iter().filter(|&&x| x >= ts.len()).map(|&x| vs[x - ts.len()]).collect())
}

/// The legs of a net with no pour and no plane, three pads or more, whose copper stands: for a pad, the
/// copper the rest of the net does without. A piece is the pad's when lifting it parts no two other pads
/// of the net; the leg is such pieces reached from the pad through such pieces (to the first branch, or
/// to the next pad), and with the whole leg gone every other pad is still joined to every other. Each:
/// (net, pad, its tracks, its vias), as indices into the scene's copper. A leg stands as its pad's own
/// job (`route::warm`), so a net laid through it lifts that one connection and not the net. A via in a
/// pad and copper in a tap's keep-out are never lifted off the board, so they are in no leg. A net of
/// two pads is one connection and has none.
fn net_legs(sc: &Scene, k: usize) -> Vec<(u16, usize, Vec<usize>, Vec<usize>)> {
    let pads = &sc.nets[k].pads;
    let np = pads.len();
    if np < 3 {
        return Vec::new();
    }
    let Lies { ts, vs, stays, adj } = lies(sc, k);
    let n = ts.len() + vs.len();
    // the pads' pieces of the graph with some vertices out: per pad, which piece of it the pad is in
    let parts = |out: &dyn Fn(usize) -> bool| -> Vec<usize> {
        let mut comp = vec![usize::MAX; n + np];
        let mut c = 0;
        for s in n..n + np {
            if comp[s] != usize::MAX || out(s) {
                continue;
            }
            let mut todo = vec![s];
            comp[s] = c;
            while let Some(u) = todo.pop() {
                for &v in &adj[u] {
                    if comp[v] == usize::MAX && !out(v) {
                        comp[v] = c;
                        todo.push(v);
                    }
                }
            }
            c += 1;
        }
        comp[n..].to_vec()
    };
    // (a net that is not one piece as it stands has no legs: it is not joined, and the route says so)
    if parts(&|_| false).iter().any(|&c| c != 0) {
        return Vec::new();
    }
    // per piece: the pad that alone is parted from the rest when the piece is lifted (Some), no pad
    // (None, and `spare`: the net does without it), or more than that (it is the net's)
    let mut only_of: Vec<Option<usize>> = vec![None; n];
    let mut spare = vec![false; n];
    for x in 0..n {
        if stays[x] {
            continue;
        }
        let comp = parts(&|v| v == x);
        let sizes: Vec<usize> = (0..=*comp.iter().max().unwrap()).map(|c| comp.iter().filter(|&&d| d == c).count()).collect();
        match sizes[..] {
            [_] => spare[x] = true,
            [a, b] if a == 1 || b == 1 => only_of[x] = comp.iter().position(|&c| sizes[c] == 1),
            _ => {}
        }
    }
    let mut out = Vec::new();
    let mut used = vec![false; n];
    for qi in 0..np {
        // from the pad through the pieces that are its own or spare, through no other pad
        let mut leg: Vec<usize> = Vec::new();
        let mut todo: Vec<usize> = adj[n + qi].clone();
        while let Some(x) = todo.pop() {
            if x >= n || leg.contains(&x) || !(spare[x] || only_of[x] == Some(qi)) {
                continue;
            }
            leg.push(x);
            todo.extend(adj[x].iter().copied());
        }
        if !leg.iter().any(|&x| x < ts.len()) || leg.iter().any(|&x| used[x]) {
            continue;
        }
        // (with the whole leg gone the other pads are one still)
        let comp = parts(&|v| v == n + qi || leg.contains(&v));
        if comp.iter().enumerate().any(|(i, &c)| i != qi && c != 0) {
            continue;
        }
        for &x in &leg {
            used[x] = true;
        }
        leg.sort();
        out.push((k as u16, pads[qi], leg.iter().filter(|&&x| x < ts.len()).map(|&x| ts[x]).collect(), leg.iter().filter(|&&x| x >= ts.len()).map(|&x| vs[x - ts.len()]).collect()));
    }
    out
}

/// The copper of the nets with a plane or a pour that is one pad's way down and nothing else: tracks
/// and vias that touch each other and that one pad, a surface pad off its plane's layer, with a through
/// via outside the pad. Each: (net, pad, its tracks, its vias), as indices into the scene's copper. Such
/// copper can stand as the pad's own job (`route::warm`). Two pieces that meet only on a pad are two
/// things: a bypass pair's track and the capacitor's via stub both start at the capacitor's middle, and
/// the stub is the capacitor's way down. And a piece off the pad is one with a piece on it only where an
/// end of one lies in the other's copper: the way down's stretch beside the pad overlaps the end of
/// every track that comes to the pad, and goes on from one of them. Off a pad, copper that touches is
/// one, as KiCad has it. And a way down is the pad's own only where the copper left fixed joins without
/// it all it joins with it, by the route's own reading of that copper (`own_by_route`). What joins two
/// pads, what is locked, a via in its pad or one
/// that is not through, and the copper of a pad in `named` (a tapped pin: its run is its only copper)
/// is not among them: it is fixed.
fn plane_drops(sc: &Scene, named: &[usize]) -> Vec<(u16, usize, Vec<usize>, Vec<usize>)> {
    use crate::geom::{arc_points, seg_seg_dist2};
    use crate::scene::PathPiece;
    const TOUCH: f64 = 1e-6;
    let mut out = Vec::new();
    let nl = sc.layers.len();
    // (copper in a tap's keep-out is never lifted off the board, so it is no pad's job)
    let taps = super::scoot::tap_boxes(sc);
    for k in 1..sc.nets.len() {
        let pl = sc.nets[k].plane;
        if pl.is_none() && !sc.copper.zones.iter().any(|z| z.net as usize == k) {
            continue;
        }
        let ts: Vec<usize> = (0..sc.copper.tracks.len()).filter(|&i| sc.copper.tracks[i].net as usize == k && !sc.copper.tracks[i].drawn).collect();
        let vs: Vec<usize> = (0..sc.copper.vias.len()).filter(|&i| sc.copper.vias[i].net as usize == k).collect();
        let pads = &sc.nets[k].pads;
        // every piece: its layers, its straight stretches, its half width
        let mut pcs: Vec<(u32, Vec<((f64, f64), (f64, f64))>, f64)> = Vec::new();
        for &i in &ts {
            let t = &sc.copper.tracks[i];
            let mut segs = Vec::new();
            for p in &t.path {
                let pts = match p {
                    PathPiece::Line(v) => vec![(v[0], v[1]), (v[2], v[3])],
                    PathPiece::Arc(v) => arc_points((v[0], v[1]), (v[2], v[3]), (v[4], v[5]), 0.005),
                };
                segs.extend(pts.windows(2).map(|w| (w[0], w[1])));
            }
            pcs.push((1 << t.layer, segs, t.width / 2.0));
        }
        for &i in &vs {
            let v = &sc.copper.vias[i];
            let mask = v.span.map_or((1u32 << nl) - 1, |(a, z)| (a.min(z)..=a.max(z)).fold(0, |m, l| m | 1 << l));
            pcs.push((mask, vec![((v.x, v.y), (v.x, v.y))], v.size / 2.0));
        }
        let n = pcs.len();
        // (the pads each piece lies on: two pieces that meet on a pad are joined by the pad, and are not
        // one piece of copper)
        let on: Vec<Vec<usize>> = (0..n).map(|a| pads.iter().copied().filter(|&q| {
            let pad = &sc.pads[q];
            let mask = if pad.tht { (1u32 << nl) - 1 } else if pad.back { 1 << (nl - 1) } else { 1 };
            pcs[a].0 & mask != 0 && pcs[a].1.iter().any(|s| pad.shape.dist_seg(s.0, s.1) <= pcs[a].2 - TOUCH)
        }).collect()).collect();
        let mut up: Vec<usize> = (0..n).collect();
        fn find(up: &mut [usize], mut a: usize) -> usize {
            while up[a] != a {
                up[a] = up[up[a]];
                a = up[a];
            }
            a
        }
        // (does an end of piece a lie in piece b's copper: a goes on from b, or ends on it)
        let ends_in = |a: usize, b: usize| {
            let ends = [pcs[a].1.first().map(|s| s.0), pcs[a].1.last().map(|s| s.1)];
            ends.iter().flatten().any(|&p| pcs[b].1.iter().any(|t| seg_seg_dist2(p, p, t.0, t.1).sqrt() <= pcs[b].2 - TOUCH))
        };
        for a in 0..n {
            for b in a + 1..n {
                if pcs[a].0 & pcs[b].0 == 0 || on[a].iter().any(|q| on[b].contains(q)) {
                    continue;
                }
                let reach = pcs[a].2 + pcs[b].2 - TOUCH;
                if !pcs[a].1.iter().any(|s| pcs[b].1.iter().any(|t| seg_seg_dist2(s.0, s.1, t.0, t.1).sqrt() <= reach)) {
                    continue;
                }
                // (tracks come together at a pad, and a piece that has just left the pad overlaps them all:
                // a piece on a pad and a piece off it are one only where one goes on from the other)
                if on[a].is_empty() != on[b].is_empty() && !ends_in(a, b) && !ends_in(b, a) {
                    continue;
                }
                let (x, y) = (find(&mut up, a), find(&mut up, b));
                up[x] = y;
            }
        }
        // the pads each island touches
        let first = out.len();
        let mut of: std::collections::BTreeMap<usize, Vec<usize>> = std::collections::BTreeMap::new();
        for &q in pads {
            for a in 0..n {
                if on[a].contains(&q) {
                    let r = find(&mut up, a);
                    let e = of.entry(r).or_default();
                    if !e.contains(&q) {
                        e.push(q);
                    }
                }
            }
        }
        for (r, on) in of {
            let [q] = on[..] else { continue };
            let pad = &sc.pads[q];
            if pad.tht || named.contains(&q) || pl == Some(if pad.back { nl - 1 } else { 0 }) {
                continue;
            }
            let mine: Vec<usize> = (0..n).filter(|&a| find(&mut up, a) == r).collect();
            let (mt, mv): (Vec<usize>, Vec<usize>) = (mine.iter().filter(|&&a| a < ts.len()).map(|&a| ts[a]).collect(), mine.iter().filter(|&&a| a >= ts.len()).map(|&a| vs[a - ts.len()]).collect());
            let fixed = mt.iter().any(|&i| sc.copper.tracks[i].locked) || mv.iter().any(|&i| {
                let v = &sc.copper.vias[i];
                v.locked || v.span.is_some() || pad.shape.dist(v.x, v.y) <= 0.0 || super::scoot::in_tap(&taps, (v.x, v.y), &sc.nets[k].name)
            }) || mine.iter().filter(|&&a| a < ts.len()).any(|&a| pcs[a].1.iter().any(|s| super::scoot::in_tap(&taps, s.0, &sc.nets[k].name) || super::scoot::in_tap(&taps, s.1, &sc.nets[k].name)));
            if mt.is_empty() || mv.is_empty() || fixed {
                continue;
            }
            out.push((k as u16, q, mt, mv));
        }
        // (of those, the ones the route's own reading of the net's copper lets stand)
        if out.len() > first {
            let found = out.split_off(first);
            out.extend(own_by_route(sc, k as u16, &ts, &vs, found));
        }
    }
    out
}

/// Of the ways down found for one net (`plane_drops`: its tracks `ts`, its vias `vs`), those that may
/// stand as their pad's own. A way down is a pad's own only where the copper left fixed joins without
/// it all it joins with it, by the route's own reading of the board's copper (`route::joints`): the
/// route is given that copper as the board's, and what it reads as joined to nothing it joins again. A
/// track that comes to the pad in an arc whose width lies on the pad and whose line does not, or one
/// that crosses the way down beside the pad, reaches the pad through the way down alone: that way down
/// is fixed. They are asked in turn, each with those before it gone.
fn own_by_route(sc: &Scene, net: u16, ts: &[usize], vs: &[usize], found: Vec<(u16, usize, Vec<usize>, Vec<usize>)>) -> Vec<(u16, usize, Vec<usize>, Vec<usize>)> {
    use crate::route::{joints, pieces_of, Src};
    fn find(up: &mut [usize], mut a: usize) -> usize {
        while up[a] != a {
            up[a] = up[up[a]];
            a = up[a];
        }
        a
    }
    let (pieces, srcs): (Vec<_>, Vec<Src>) = pieces_of(ts.iter().map(|&i| &sc.copper.tracks[i]), vs.iter().map(|&i| &sc.copper.vias[i]), sc.layers.len()).into_iter().unzip();
    let ks: Vec<usize> = (0..pieces.len()).collect();
    let m = pieces.len() + sc.nets[net as usize].pads.len();
    let ties = joints(sc, net, &pieces, &ks);
    let mut up: Vec<usize> = (0..m).collect();
    for &(a, b) in &ties {
        let (x, y) = (find(&mut up, a), find(&mut up, b));
        up[x] = y;
    }
    // each island of the whole: its things (pieces, then pads) and its joints
    let isle: Vec<usize> = (0..m).map(|x| find(&mut up, x)).collect();
    let mut things: Vec<Vec<usize>> = vec![Vec::new(); m];
    let mut tied: Vec<Vec<(usize, usize)>> = vec![Vec::new(); m];
    for x in 0..m {
        things[isle[x]].push(x);
    }
    for &(a, b) in &ties {
        tied[isle[a]].push((a, b));
    }
    // the pieces of each track, the piece of each via
    let mut of_track: Vec<Vec<usize>> = vec![Vec::new(); ts.len()];
    let mut of_via: Vec<usize> = vec![0; vs.len()];
    for (x, s) in srcs.iter().enumerate() {
        match *s {
            Src::Track(t, _) => of_track[t].push(x),
            Src::Via(v) => of_via[v] = x,
        }
    }
    let mut gone = vec![false; m];
    let mut out = Vec::new();
    for (k, q, mt, mv) in found {
        let mine: Vec<usize> = mt.iter().flat_map(|i| of_track[ts.binary_search(i).unwrap()].iter().copied()).chain(mv.iter().map(|i| of_via[vs.binary_search(i).unwrap()])).collect();
        for &x in &mine {
            gone[x] = true;
        }
        let mut isles: Vec<usize> = mine.iter().map(|&x| isle[x]).collect();
        isles.sort_unstable();
        isles.dedup();
        // what is left of each island the way down was in is one still
        let whole = isles.iter().all(|&r| {
            for &x in &things[r] {
                up[x] = x;
            }
            for &(a, b) in &tied[r] {
                if !gone[a] && !gone[b] {
                    let (x, y) = (find(&mut up, a), find(&mut up, b));
                    up[x] = y;
                }
            }
            let mut left = things[r].iter().copied().filter(|&x| !gone[x]);
            let Some(x0) = left.next() else { return true };
            let r0 = find(&mut up, x0);
            left.all(|x| find(&mut up, x) == r0)
        });
        if whole {
            out.push((k, q, mt, mv));
        } else {
            for &x in &mine {
                gone[x] = false;
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::{extras, level_why, nearer, net_legs, pair_lines, plane_drops, runs_from, shared, unwritten};
    use crate::scene::{Keepout, OldTrack, OldVia, PathPiece, Scene, FORBID_COPPER};

    /// A pad of a poured net with a track to a through via beside it: its way down to the pour.
    fn way_down() -> Scene {
        let text = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/scenes/pour_bottom.json")).unwrap();
        let mut sc = Scene::from_json(&crate::json::parse(&text).unwrap()).unwrap();
        let gnd = sc.nets.iter().position(|n| n.name == "GND").unwrap() as u16;
        sc.copper.tracks.push(OldTrack { net: gnd, layer: 0, width: 0.2, path: vec![PathPiece::Line([2.0, 2.0, 3.0, 2.0])], locked: false, drawn: false });
        sc.copper.vias.push(OldVia { net: gnd, x: 3.0, y: 2.0, size: 0.45, drill: 0.2, span: None, locked: false });
        sc
    }

    #[test]
    fn a_way_down_in_a_taps_keep_out_is_no_pads_own_job() {
        let mut sc = way_down();
        let drops = plane_drops(&sc, &[]);
        assert_eq!(drops.len(), 1, "the pad's way down stands as its own job");
        assert_eq!((sc.pads[drops[0].1].ref_.as_str(), sc.pads[drops[0].1].num.as_str()), ("G", "1"));
        // the keep-out of a tap on another pin of the same net, over the via: a lift leaves what is in it
        // on the board, so the route may not take it for copper it can lift
        sc.keepouts.push(Keepout { layers: vec![0], poly: vec![(2.6, 1.6), (3.4, 1.6), (3.4, 2.4), (2.6, 2.4)], forbid: FORBID_COPPER, name: "tap G.2 run".into(), net: 0, class: None, lets: Vec::new() });
        assert!(plane_drops(&sc, &[]).is_empty(), "copper in a tap's keep-out stays fixed");
    }

    /// A track from another pad ends on the pad, and the pad's way down leaves over the same last stretch:
    /// its piece beside the pad overlaps the other track's end by width and goes on from neither of its
    /// stretches. The way down is its own stretches and its via; the other track's are not in it.
    #[test]
    fn a_way_down_beside_a_track_that_ends_on_its_pad_takes_none_of_that_track() {
        let text = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/scenes/pour_bottom.json")).unwrap();
        let mut sc = Scene::from_json(&crate::json::parse(&text).unwrap()).unwrap();
        let gnd = sc.nets.iter().position(|n| n.name == "GND").unwrap() as u16;
        let first = sc.copper.tracks.len();
        let mut lay = |a: (f64, f64), b: (f64, f64)| sc.copper.tracks.push(OldTrack { net: gnd, layer: 0, width: 0.5, path: vec![PathPiece::Line([a.0, a.1, b.0, b.1])], locked: false, drawn: false });
        // the track from G.4 to G.1 (pads 0.6 square at (18, 2) and (2, 2)): its long stretch ends 0.24 mm
        // short of G.1's edge, and two short ones bring it to the pad's middle
        lay((18.0, 2.0), (17.8, 1.8));
        lay((17.8, 1.8), (2.54, 1.8));
        lay((2.54, 1.8), (2.45, 2.0));
        lay((2.45, 2.0), (2.0, 2.0));
        // G.1's way down: out over the same last stretch, then off the pad to a via
        lay((2.0, 2.0), (2.45, 2.0));
        lay((2.45, 2.0), (2.787, 2.337));
        lay((2.787, 2.337), (2.85, 2.489));
        lay((2.85, 2.489), (2.85, 3.2));
        sc.copper.vias.push(OldVia { net: gnd, x: 2.85, y: 3.2, size: 0.45, drill: 0.2, span: None, locked: false });
        let drops = plane_drops(&sc, &[]);
        assert_eq!(drops.len(), 1, "one pad's way down");
        assert_eq!((sc.pads[drops[0].1].ref_.as_str(), sc.pads[drops[0].1].num.as_str()), ("G", "1"));
        // (the stretch that leaves the pad, the two after it, the via: the third of them stands 0.477 mm
        // from the end of the other track's last stretch, two half widths being 0.5)
        assert_eq!(drops[0].2, vec![first + 5, first + 6, first + 7], "the way down's own stretches");
        assert_eq!(drops[0].3.len(), 1);
    }

    /// A track from another pad comes to the pad in an arc whose width lies on the pad and whose line does
    /// not, and the pad's way down runs past the arc's end, their copper one off the pad. By the route's
    /// reading the arc is on no pad: the way down is all that joins that track to the pad, so it is not
    /// the pad's own. With a straight stretch for the arc the track is on the pad, and the way down is.
    #[test]
    fn a_way_down_that_is_all_that_joins_another_track_to_its_pad_is_not_the_pads_own() {
        let text = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/scenes/pour_bottom.json")).unwrap();
        let mut sc = Scene::from_json(&crate::json::parse(&text).unwrap()).unwrap();
        let gnd = sc.nets.iter().position(|n| n.name == "GND").unwrap() as u16;
        let first = sc.copper.tracks.len();
        let mut lay = |path: Vec<PathPiece>| sc.copper.tracks.push(OldTrack { net: gnd, layer: 0, width: 0.5, path, locked: false, drawn: false });
        // the track from G.4 (18, 2): straight to (3.4, 2), then an arc that ends 0.2 mm off the edge of
        // G.1 (0.6 square at (2, 2)), its half width being 0.25
        lay(vec![PathPiece::Line([18.0, 2.0, 3.4, 2.0]), PathPiece::Arc([3.4, 2.0, 2.93908, 2.050605, 2.5, 2.2])]);
        // G.1's way down: off the pad's lower edge, along it 0.26 mm away and 0.36 mm from the arc's end,
        // on to a via
        lay(vec![PathPiece::Line([2.0, 2.0, 2.0, 2.56])]);
        lay(vec![PathPiece::Line([2.0, 2.56, 3.0, 2.56])]);
        lay(vec![PathPiece::Line([3.0, 2.56, 3.0, 3.2])]);
        sc.copper.vias.push(OldVia { net: gnd, x: 3.0, y: 3.2, size: 0.45, drill: 0.2, span: None, locked: false });
        assert!(plane_drops(&sc, &[]).is_empty(), "the way down is all that joins the arc's track to the pad: it is fixed");
        sc.copper.tracks[first].path = vec![PathPiece::Line([18.0, 2.0, 3.4, 2.0]), PathPiece::Line([3.4, 2.0, 2.5, 2.2])];
        let drops = plane_drops(&sc, &[]);
        assert_eq!(drops.len(), 1, "a straight stretch is on the pad by its width: the way down is the pad's own");
        assert_eq!((sc.pads[drops[0].1].ref_.as_str(), sc.pads[drops[0].1].num.as_str()), ("G", "1"));
        assert_eq!(drops[0].2, vec![first + 1, first + 2, first + 3]);
    }

    /// Courtyards left on each other are said of a moved part and a part on its side of the board, where
    /// the move takes the one further into the other than it came, past what KiCad's check lets pass.
    #[test]
    fn a_moved_parts_courtyard_further_into_anothers_is_said() {
        let yard = |n: &str, back: bool, x: f64| (n.to_string(), back, vec![vec![(x, 0.0), (x + 1.0, 0.0), (x + 1.0, 1.0), (x, 1.0)]]);
        let a = ["A".to_string()];
        // A and B side by side, C under A on the other side of the board; A slid 0.2 mm onto B
        let was = [yard("A", false, 0.0), yard("B", false, 1.0), yard("C", true, 0.5)];
        let is = [yard("A", false, 0.2), yard("B", false, 1.0), yard("C", true, 0.5)];
        assert_eq!(shared("move", &was, &is, &a), vec!["astar: move: A's courtyard is 0.200 mm into B's, which it was not before the move"]);
        // further in from there, and how far it was is said; no further in, or out again, and nothing is
        let more = [yard("A", false, 0.5), yard("B", false, 1.0), yard("C", true, 0.5)];
        assert_eq!(shared("move", &is, &more, &a), vec!["astar: move: A's courtyard is 0.500 mm into B's, 0.200 mm before the move"]);
        assert!(shared("move", &more, &is, &a).is_empty() && shared("move", &is, &is, &a).is_empty() && shared("move", &is, &was, &a).is_empty());
        // 0.01 mm in passes, as it passes KiCad's check
        assert!(shared("move", &was, &[yard("A", false, 0.01), yard("B", false, 1.0)], &a).is_empty());
        // a part that did not move says nothing; two that moved are said the once
        assert!(shared("move", &was, &is, &["C".to_string()]).is_empty());
        assert_eq!(shared("move", &was, &is, &["B".to_string(), "A".to_string()]).len(), 1);
    }

    /// What a tree has not is said of the copper a board came without, and not of what it came with.
    #[test]
    fn a_loop_track_on_track_and_a_bare_via_are_said_where_the_board_came_without_them() {
        let text = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/scenes/pour_bottom.json")).unwrap();
        let mut came = Scene::from_json(&crate::json::parse(&text).unwrap()).unwrap();
        let sig = came.nets.iter().position(|m| m.name == "SIG").unwrap() as u16;
        let line = |sc: &mut Scene, pts: &[(f64, f64)]| {
            for w in pts.windows(2) {
                sc.copper.tracks.push(OldTrack { net: sig, layer: 0, width: 0.2, path: vec![PathPiece::Line([w[0].0, w[0].1, w[1].0, w[1].1])], locked: false, drawn: false });
            }
        };
        // A.1 to B.1 on one track
        line(&mut came, &[(3.0, 5.0), (17.0, 5.0)]);
        let nets = ["SIG".to_string()];
        let said = |a: &Scene, b: &Scene, again: bool| extras("move", a, b, &nets, &vec![again; b.nets.len()]);
        assert!(said(&came, &came, false).is_empty());
        // a second way round off the track and back to it
        let mut sc = came.clone();
        line(&mut sc, &[(5.0, 5.0), (5.0, 6.5), (9.0, 6.5), (9.0, 5.0)]);
        assert_eq!(said(&came, &sc, false), ["astar: move: SIG has 1 loop(s) where the board came with 0; closed by track the board came without: 11.0 mm round within 5.00,5.00 and 9.00,6.50, closed at 9.00,5.75@F.Cu"]);
        assert!(said(&sc, &sc, false).is_empty(), "the board came with its loop");
        // a loop of track the board came with, closed by a via it came without: a track on the back
        // under the track, on one via as the board came and on two after. No track is named for it
        let mut under = came.clone();
        under.copper.tracks.push(OldTrack { net: sig, layer: 1, width: 0.2, path: vec![PathPiece::Line([5.0, 5.0, 9.0, 5.0])], locked: false, drawn: false });
        under.copper.vias.push(OldVia { net: sig, x: 5.0, y: 5.0, size: 0.45, drill: 0.2, span: None, locked: false });
        let mut sc = under.clone();
        sc.copper.vias.push(OldVia { net: sig, x: 9.0, y: 5.0, size: 0.45, drill: 0.2, span: None, locked: false });
        assert_eq!(said(&under, &sc, false), ["astar: move: SIG has 1 loop(s) where the board came with 0; none closed by track the board came without"]);
        // track on the track, at one place and at two; the net named where it can be laid again
        let mut sc = came.clone();
        line(&mut sc, &[(11.0, 5.0), (13.0, 5.0)]);
        assert_eq!(said(&came, &sc, true), ["astar: move: SIG has 2.00 mm of track laid on track of its own that the board came without, from 11.00,5.00 to 13.00,5.00@F.Cu: astar move --again SIG on that board lays the net again"]);
        let once = sc.clone();
        line(&mut sc, &[(14.0, 5.0), (14.5, 5.0)]);
        assert_eq!(said(&came, &sc, false), ["astar: move: SIG has 2.50 mm of track laid on track of its own that the board came without, in 2 stretches within 11.00,5.00 and 14.50,5.00; the longest 2.00 mm from 11.00,5.00 to 13.00,5.00@F.Cu"]);
        assert_eq!(said(&once, &sc, false), ["astar: move: SIG has 0.50 mm of track laid on track of its own that the board came without, from 14.00,5.00 to 14.50,5.00@F.Cu"]);
        // the board's own piece written a second time, end for end the same: the second is said, and
        // a board that came with the two says nothing
        let mut sc = came.clone();
        line(&mut sc, &[(3.0, 5.0), (17.0, 5.0)]);
        assert_eq!(said(&came, &sc, false), ["astar: move: SIG has 14.00 mm of track laid on track of its own that the board came without, from 3.00,5.00 to 17.00,5.00@F.Cu"]);
        assert!(said(&sc, &sc, false).is_empty(), "the board came with its piece twice");
        // a via on nothing of its net
        let mut sc = came.clone();
        sc.copper.vias.push(OldVia { net: sig, x: 14.0, y: 7.0, size: 0.45, drill: 0.2, span: None, locked: false });
        assert_eq!(said(&came, &sc, false), ["astar: move: SIG has a via with no track and no pad of its net on it, which the board came without, at 14.00,7.00"]);
        assert!(said(&sc, &sc, false).is_empty(), "the board came with its via");
    }

    /// A near pair looked for and laid no track is the call's to say only where the call is about the
    /// pair: a pad of it moved, its net named to be laid again, or a track of its own that the board
    /// came with and has not now. Any other pair is as the board came, and nothing is said of it.
    #[test]
    fn a_near_pair_laid_no_track_is_said_only_where_the_call_is_about_it() {
        let text = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/scenes/pour_bottom.json")).unwrap();
        let came = Scene::from_json(&crate::json::parse(&text).unwrap()).unwrap();
        let sig = came.nets.iter().position(|m| m.name == "SIG").unwrap() as u16;
        let cfg = crate::Cfg { near: vec![("A.1".to_string(), "B.1".to_string())], ..crate::Cfg::default() };
        // a way was looked for for A.1's own track to B.1, where copper changed beside it, and none laid
        let not = [("A.1".to_string(), "B.1".to_string(), "SIG".to_string(), "the way on F.Cu is held by X".to_string())];
        let line = "astar: move: the stated pair A.1=B.1 (SIG): no track of its own is laid: the way on F.Cu is held by X";
        let said = |sc0: &Scene, moved: bool, again: bool| pair_lines(sc0, &came, &cfg, &|_| moved, &|_| again, &not);
        // neither pad moved, its net not named, and the board came without a track of the pair's own:
        // it is as it came, and the call says nothing of it
        assert!(said(&came, false, false).is_empty(), "{:?}", said(&came, false, false));
        // a moved pad's pair, and one of a net named to be laid again
        assert_eq!(said(&came, true, false), [line]);
        assert_eq!(said(&came, false, true), [line]);
        // and one the board came with joined on its layer by a track, which it has not now
        let mut had = came.clone();
        had.copper.tracks.push(OldTrack { net: sig, layer: 0, width: 0.2, path: vec![PathPiece::Line([3.0, 5.0, 17.0, 5.0])], locked: false, drawn: false });
        assert_eq!(said(&had, false, false), [line]);
        // a pair is said of the board as written: where a track of the net joins the two pads there
        // on their layer, none is said to be unlaid, whatever the way looked for found and whatever
        // the call is about
        let written = |moved: bool, again: bool| pair_lines(&had, &had, &cfg, &|_| moved, &|_| again, &not);
        for (moved, again) in [(true, false), (false, true), (false, false)] {
            assert!(written(moved, again).is_empty(), "{:?}", written(moved, again));
        }
        // (and one the board as written joins through vias alone is said still)
        let mut round = came.clone();
        for x in [3.0, 17.0] {
            round.copper.vias.push(OldVia { net: sig, x, y: 5.0, size: 0.45, drill: 0.2, span: None, locked: false });
        }
        round.copper.tracks.push(OldTrack { net: sig, layer: 1, width: 0.2, path: vec![PathPiece::Line([3.0, 5.0, 17.0, 5.0])], locked: false, drawn: false });
        assert_eq!(pair_lines(&had, &round, &cfg, &|_| false, &|_| false, &not), [line]);
    }

    /// The board's own shortfall is excused for the same copper, cut or not: P1.1 came 0.25 mm from a
    /// track and a via of w, whose class asks 0.4. Moved 0.5 mm along the track, no nearer either, and
    /// the track cut short of its far end: nothing said. With a track that runs past where the board's
    /// ended, and a via that is another, each at the same gap: each said.
    #[test]
    fn a_pad_no_nearer_the_copper_it_came_short_of_is_excused_where_that_copper_was_cut() {
        let at = |x: f64, track: (f64, f64), via: (f64, f64)| {
            let text = format!(
                r#"{{"version": 2, "stack": {{"copper": ["F.Cu", "B.Cu"]}}, "rules": {{"track": 0.2, "clearance": 0.2, "via": 0.6, "drill": 0.3, "edge": 0.1, "hole_clearance": 0.1}},
                  "classes": [{{"name": "Wide", "clearance": 0.4}}], "outline": [{{"line": [0, 0, 12, 0]}}, {{"line": [12, 0, 12, 10]}}, {{"line": [12, 10, 0, 10]}}, {{"line": [0, 10, 0, 0]}}],
                  "nets": [{{"name": "a"}}, {{"name": "w", "class": "Wide"}}],
                  "pads": [{{"ref": "P1", "num": "1", "net": "a", "at": [{x}, 5], "shape": {{"poly": [[{l}, 4.7], [{r}, 4.7], [{r}, 5.3], [{l}, 5.3]]}}}}],
                  "copper": {{"tracks": [{{"net": "w", "layer": "F.Cu", "width": 0.2, "path": [{{"line": [{a}, 4.35, {b}, 4.35]}}]}}], "vias": [{{"net": "w", "at": [{vx}, {vy}], "size": 0.4, "drill": 0.2}}]}}}}"#,
                x = x, l = x - 0.3, r = x + 0.3, a = track.0, b = track.1, vx = via.0, vy = via.1
            );
            Scene::parse(&text).unwrap()
        };
        let parts = ["P1".to_string()];
        let came = at(5.0, (2.0, 9.0), (5.0, 5.75));
        assert_eq!(super::super::scoot::pads_stand(&came, "P1").len(), 2);
        assert!(nearer(&came, &at(5.5, (2.0, 7.0), (5.0, 5.75)), &parts, false).is_empty());
        let other = nearer(&came, &at(5.5, (2.0, 9.5), (5.5, 5.75)), &parts, false);
        assert_eq!(other, ["P1.1 stands within 0.4 mm of a track of w at 5.50,4.35@F.Cu", "P1.1 stands within 0.4 mm of a via of w at 5.50,5.75"]);
    }

    /// A level that leaves no pad open and fails its own check says the check's count beside the open
    /// pads', in its last line and so in the line of the level routed after it.
    #[test]
    fn a_level_its_own_check_fails_says_the_checks_count() {
        assert_eq!(unwritten(1, false, ""), "1 pad(s) open");
        assert_eq!(unwritten(2, true, ""), "2 pad(s) open, and what moved stands too near what stayed");
        let why = unwritten(0, false, "1 clearance, 2 short");
        assert_eq!(why, "0 pad(s) open, and its own check finds 1 clearance, 2 short");
        let last = format!("R1 moved: 3 pieces of track and 1 vias of 2 nets lifted and laid again in 1 round(s), 4 routing(s). Laid again whole (A B); fixed copper cut at the pads (V); {}: out.kicad_pcb is not written", why);
        assert_eq!(level_why(&[], &last), why);
        // (a net in pieces on the board as it would be written is the level's own line, and comes first)
        let pieces = "astar: move: the board as it would be written has V in pieces: 2 of its 3 pads joined".to_string();
        assert_eq!(level_why(&[pieces], &last), "the board as it would be written has V in pieces: 2 of its 3 pads joined");
    }

    /// Four pads on an H of track: each pad's two pieces to the bar are its leg, the bar is the net's.
    /// A net of two pads has no leg.
    #[test]
    fn a_pads_leg_is_the_copper_the_rest_of_its_net_does_without() {
        let text = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/scenes/pour_bottom.json")).unwrap();
        let mut sc = Scene::from_json(&crate::json::parse(&text).unwrap()).unwrap();
        let net = |sc: &Scene, n: &str| sc.nets.iter().position(|m| m.name == n).unwrap();
        let (gnd, sig) = (net(&sc, "GND"), net(&sc, "SIG"));
        let line = |sc: &mut Scene, k: usize, a: (f64, f64), b: (f64, f64)| sc.copper.tracks.push(OldTrack { net: k as u16, layer: 0, width: 0.2, path: vec![PathPiece::Line([a.0, a.1, b.0, b.1])], locked: false, drawn: false });
        // G.1 and G.3 on the left upright, G.4 and G.2 on the right, the bar between
        for (a, b) in [((2.0, 2.0), (5.0, 2.0)), ((5.0, 2.0), (5.0, 5.0)), ((2.0, 8.0), (5.0, 8.0)), ((5.0, 8.0), (5.0, 5.0)), ((5.0, 5.0), (15.0, 5.0)), ((15.0, 5.0), (15.0, 2.0)), ((15.0, 2.0), (18.0, 2.0)), ((15.0, 5.0), (15.0, 8.0)), ((15.0, 8.0), (18.0, 8.0))] {
            line(&mut sc, gnd, a, b);
        }
        let bar = sc.copper.tracks.len() - 5;
        line(&mut sc, sig, (3.0, 5.0), (17.0, 5.0));
        let legs = net_legs(&sc, gnd);
        assert_eq!(legs.len(), 4, "each pad has its leg");
        for l in &legs {
            assert_eq!((l.2.len(), l.3.len()), (2, 0), "{}.{}: its two pieces", sc.pads[l.1].ref_, sc.pads[l.1].num);
            assert!(!l.2.contains(&bar), "the bar joins the two sides: it is the net's");
        }
        assert!(net_legs(&sc, sig).is_empty(), "two pads are one connection");
    }

    /// A run whose last piece into a via is short, the piece before it grazing the via's edge: copper
    /// that overlaps is no joint, so the short piece is what joins the run to the via, and it is the
    /// net's. Taken for spare it went into the leg beyond the via, and the run was left on a loose end.
    #[test]
    fn a_piece_that_only_grazes_a_via_does_not_make_the_piece_into_it_spare() {
        let text = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/scenes/pour_bottom.json")).unwrap();
        let mut sc = Scene::from_json(&crate::json::parse(&text).unwrap()).unwrap();
        let gnd = sc.nets.iter().position(|m| m.name == "GND").unwrap();
        let line = |sc: &mut Scene, a: (f64, f64), b: (f64, f64)| {
            sc.copper.tracks.push(OldTrack { net: gnd as u16, layer: 0, width: 0.2, path: vec![PathPiece::Line([a.0, a.1, b.0, b.1])], locked: false, drawn: false });
            sc.copper.tracks.len() - 1
        };
        // the left pads joined at (5,5); the run from there to a via at (10,5); the legs of the two
        // right pads beyond it
        for (a, b) in [((2.0, 2.0), (5.0, 2.0)), ((5.0, 2.0), (5.0, 5.0)), ((2.0, 8.0), (5.0, 8.0)), ((5.0, 8.0), (5.0, 5.0)), ((10.0, 5.0), (10.0, 9.5)), ((10.0, 9.5), (18.0, 9.5)), ((18.0, 9.5), (18.0, 8.0))] {
            line(&mut sc, a, b);
        }
        line(&mut sc, (5.0, 5.0), (9.8, 5.2));
        let short = line(&mut sc, (9.8, 5.2), (10.0, 5.0));
        let beyond = line(&mut sc, (10.0, 5.0), (15.0, 5.0));
        line(&mut sc, (15.0, 5.0), (15.0, 2.0));
        line(&mut sc, (15.0, 2.0), (18.0, 2.0));
        sc.copper.vias.push(OldVia { net: gnd as u16, x: 10.0, y: 5.0, size: 0.45, drill: 0.2, span: None, locked: false });
        let legs = net_legs(&sc, gnd);
        // (the via is spare to both legs beyond it, and goes with the first)
        let _ = beyond;
        assert!(legs.iter().any(|l| !l.3.is_empty()), "a pad beyond the via has its leg, the via in it");
        assert!(legs.iter().all(|l| !l.2.contains(&short)), "the piece into the via joins the run to it: it is the net's");
    }

    /// A pad named to be laid again on copper it shares: each track on the pad comes up as far as its
    /// next joint and no farther. Cut at the pad's edge the rest stood as a stub, and the net's new way
    /// down was joined back to it: a track between two vias.
    #[test]
    fn a_run_from_a_pad_ends_at_a_via_and_at_a_branch() {
        let text = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/scenes/pour_bottom.json")).unwrap();
        let mut sc = Scene::from_json(&crate::json::parse(&text).unwrap()).unwrap();
        let gnd = sc.nets.iter().position(|m| m.name == "GND").unwrap();
        let line = |sc: &mut Scene, a: (f64, f64), b: (f64, f64)| {
            sc.copper.tracks.push(OldTrack { net: gnd as u16, layer: 0, width: 0.2, path: vec![PathPiece::Line([a.0, a.1, b.0, b.1])], locked: false, drawn: false });
            sc.copper.tracks.len() - 1
        };
        let pad = sc.nets[gnd].pads.iter().copied().find(|&q| (sc.pads[q].x - 2.0).abs() < 1e-9 && (sc.pads[q].y - 2.0).abs() < 1e-9).unwrap();
        // to a via at (5,5) in two pieces, the last short and from the via's edge; and on beyond it
        let a = line(&mut sc, (2.0, 2.0), (5.0, 2.0));
        let b = line(&mut sc, (5.0, 2.0), (5.0, 4.9));
        let c = line(&mut sc, (5.0, 4.9), (5.0, 5.0));
        let beyond = line(&mut sc, (5.0, 5.0), (9.0, 5.0));
        sc.copper.vias.push(OldVia { net: gnd as u16, x: 5.0, y: 5.0, size: 0.45, drill: 0.2, span: None, locked: false });
        // and to a branch at (2,4.5)
        let d = line(&mut sc, (2.0, 2.0), (2.0, 4.5));
        let e = line(&mut sc, (2.0, 4.5), (1.0, 5.5));
        let f = line(&mut sc, (2.0, 4.5), (3.0, 5.5));
        let mut got = runs_from(&sc, pad);
        got.sort();
        assert_eq!(got, vec![a, b, c, d], "the run to the via whole and the run to the branch, and nothing past either ({} {} {})", beyond, e, f);
    }
}
