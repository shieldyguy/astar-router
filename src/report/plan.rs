//! The plan written: router-bench's plan JSON (its CONTRACT.md) and the run's own lines.

use crate::json::{num, quote};
use crate::route::{Job, Piece, Router};
use std::fmt::Write as _;

/// The plan as JSON. `read_s`, `total_s`: the seconds the caller spent reading the scene and in all.
pub fn plan_json(r: &Router, note: &str, read_s: f64, total_s: f64) -> String {
    let mut o = String::new();
    o.push_str("{\"version\": 1,\n \"nets\": [");
    let mut first = true;
    for (ni, n) in r.sc.nets.iter().enumerate() {
        let jobs: Vec<&Job> = r.jobs.iter().filter(|j| j.net as usize == ni && (!j.tracks.is_empty() || !j.vias.is_empty())).collect();
        // (the pieces between neighbouring pins, `passes::ties`, are the net's copper too)
        let ties: Vec<&crate::route::Track> = r.ties.iter().filter(|t| t.0 as usize == ni).map(|t| &t.1).collect();
        if jobs.is_empty() && ties.is_empty() {
            continue;
        }
        if !first {
            o.push(',');
        }
        first = false;
        let _ = write!(o, "\n  {{\"name\": {}, \"tracks\": [", quote(&n.name));
        let mut ft = true;
        for t in ties.into_iter().chain(jobs.iter().flat_map(|j| j.tracks.iter())) {
            {
                if !ft {
                    o.push(',');
                }
                ft = false;
                let _ = write!(o, "\n    {{\"layer\": {}, \"width\": {}, \"path\": [", quote(&r.sc.layers[t.layer as usize]), num(t.width));
                for (k, p) in t.pieces().iter().enumerate() {
                    if k > 0 {
                        o.push_str(", ");
                    }
                    let _ = match p {
                        Piece::Line(a, b) => write!(o, "{{\"line\": [{}, {}, {}, {}]}}", num(a.0), num(a.1), num(b.0), num(b.1)),
                        Piece::Arc(s, m, e) => write!(o, "{{\"arc\": [{}, {}, {}, {}, {}, {}]}}", num(s.0), num(s.1), num(m.0), num(m.1), num(e.0), num(e.1)),
                    };
                }
                o.push_str("]}");
            }
        }
        o.push_str("],\n   \"vias\": [");
        let mut fv = true;
        for j in &jobs {
            for &(x, y) in &j.vias {
                if !fv {
                    o.push_str(", ");
                }
                fv = false;
                // every via says its size: its net's via, or the smaller one where that was laid
                let (size, drill) = r.via_small.filter(|_| j.small.contains(&(x, y))).unwrap_or((r.kind(j.net).size, r.kind(j.net).drill));
                let _ = write!(o, "{{\"at\": [{}, {}], \"size\": {}, \"drill\": {}}}", num(r.f.wx(x as usize)), num(r.f.wy(y as usize)), num(size), num(drill));
            }
        }
        o.push_str("]}");
    }
    o.push_str("],\n \"planes\": [");
    // a net joined off this board: its pads' vias reach a pour that is its host's (no copper is laid for it)
    for (k, &n) in r.hosted.iter().enumerate() {
        if k > 0 {
            o.push_str(", ");
        }
        let l = r.sc.nets[n as usize].plane.unwrap_or(0);
        let _ = write!(o, "{{\"net\": {}, \"layer\": {}, \"host\": true}}", quote(&r.sc.nets[n as usize].name), quote(&r.sc.layers[l]));
    }
    o.push_str("],\n \"left_out\": [");
    for (k, &(n, got, all)) in r.open_nets().iter().enumerate() {
        if k > 0 {
            o.push(',');
        }
        let _ = write!(o, "\n  {{\"net\": {}, \"reason\": {}}}", quote(&r.sc.nets[n as usize].name), quote(&format!("{} of {} pads joined", got, all)));
    }
    // the nets that were not asked for: the check does not ask whether they are whole
    let left: Vec<String> = r.sc.nets.iter().skip(1).filter(|n| n.pads.len() >= 2 && !n.in_scope).map(|n| quote(&n.name)).collect();
    let _ = write!(o, "],\n \"not_asked\": [{}", left.join(", "));
    // the nets whose tracks are kept to layers, with the stub they were allowed: the check holds the
    // plan's copper to it
    let mut kept: Vec<u16> = r.keeps.keys().copied().collect();
    kept.sort();
    let kept: Vec<String> = kept
        .iter()
        .map(|&n| {
            let keep = r.sc.nets[n as usize].keep;
            let layers: Vec<String> = (0..r.sc.layers.len()).filter(|l| keep & (1 << l) != 0).map(|l| quote(&r.sc.layers[l])).collect();
            format!("\n  {{\"net\": {}, \"layers\": [{}], \"stub\": {}}}", quote(&r.sc.nets[n as usize].name), layers.join(", "), num(r.cfg.stub_mm))
        })
        .collect();
    let _ = write!(o, "],\n \"route_on\": [{}", kept.join(","));
    // how far from a pad's copper a net may be drawn narrower than it asks (a stub: the check holds the
    // plan's copper to it), and where a net left open cannot pass at its width
    let pinches: Vec<String> = r
        .pinches
        .iter()
        .map(|q| {
            let pad = &r.sc.pads[q.pad];
            let between: Vec<String> = q.between.iter().map(|b| quote(b)).collect();
            format!(
                "\n  {{\"net\": {}, \"pad\": {}, \"at\": [{}, {}], \"layer\": {}, \"asks\": {}, \"fits\": {}, \"missing\": {}, \"between\": [{}]}}",
                quote(&r.sc.nets[q.net as usize].name),
                quote(&format!("{}.{}", pad.ref_, pad.num)),
                num(q.at.0),
                num(q.at.1),
                quote(&r.sc.layers[q.layer]),
                num(q.asks),
                num(q.fits),
                num(q.missing()),
                between.join(", ")
            )
        })
        .collect();
    let _ = write!(o, "],\n \"stub\": {},\n \"pinches\": [{}", num(r.cfg.stub_mm), pinches.join(","));
    let (mm, vias, pops, searches) = r.totals();
    let passes: Vec<String> = r.clock.lines().iter().map(|(name, s)| format!("{}: {:.4}", quote(name), s)).collect();
    let notes: Vec<String> = r
        .notes
        .iter()
        .map(|n| {
            let at = n.at.map_or(String::new(), |(x, y)| format!(", \"at\": [{}, {}]", num(x), num(y)));
            let net = if n.net == 0 { String::new() } else { format!(", \"net\": {}", quote(&r.sc.nets[n.net as usize].name)) };
            format!("\n  {{\"kind\": {}{}{}, \"detail\": {}}}", quote(n.kind), net, at, quote(&n.detail))
        })
        .collect();
    let skipped: Vec<String> = r.cfg.skip.iter().map(|s| quote(s)).collect();
    let asked: Vec<String> = asked(r).iter().map(|s| quote(s)).collect();
    let opt = |v: Option<f64>| v.map_or("null".to_string(), |v| format!("{:.3}", v));
    let bypass: Vec<String> = pairs(r)
        .iter()
        .map(|x| {
            format!(
                "\n  {{\"cap\": {}, \"pin\": {}, \"net\": {}, \"pin_at\": [{}, {}], \"pin_layer\": {}, \"cap_at\": [{}, {}], \"cap_layer\": {}, \"laid\": {}, \"mm\": {}, \"nh\": {}, \"gap\": {}, \"reach\": {}, \"other\": {}, \"by\": {}, \"pour\": {}, \"gnd_nh\": {}, \"why\": {}}}",
                quote(&x.cap), quote(&x.pin), quote(&x.net), num(x.pin_at.0), num(x.pin_at.1), quote(&x.pin_layer), num(x.cap_at.0), num(x.cap_at.1), quote(&x.cap_layer),
                x.why.is_none(), opt(x.mm), opt(x.nh), opt(x.gap), opt(x.reach), quote(&x.other), x.via.as_ref().map_or("null".to_string(), |w| quote(w)), x.pour.map_or("null".to_string(), |b| b.to_string()), opt(x.gnd), x.why.as_ref().map_or("null".to_string(), |w| quote(w))
            )
        })
        .collect();
    // each net with a track and no pour: its length against the straight way, and what stands on that way
    let in_way: Vec<String> = super::inway::rows(r)
        .iter()
        .filter(|x| !x.way.is_empty())
        .map(|x| {
            let way: Vec<String> = x
                .way
                .iter()
                .map(|b| {
                    // (where a rule between classes is what holds the net off it: the rule's classes, and what it asks)
                    let rule = b.rule.as_ref().map_or(String::new(), |(c, d, mm)| format!(", \"rule\": {{\"classes\": [{}, {}], \"mm\": {}}}", quote(c), quote(d), num(*mm)));
                    format!("{{\"what\": {}, \"net\": {}, \"pad\": {}, \"at\": [{}, {}], \"mm\": {:.2}{}}}", quote(b.what), quote(&b.net), b.pad.as_ref().map_or("null".to_string(), |p| quote(p)), num(b.at.0), num(b.at.1), b.mm, rule)
                })
                .collect();
            format!("\n  {{\"net\": {}, \"mm\": {:.2}, \"straight\": {:.2}, \"round\": {:.2}, \"detours\": {}, \"way\": [{}]}}", quote(&x.net), x.mm, x.straight, x.round, x.detours(), way.join(", "))
        })
        .collect();
    let _ = write!(
        o,
        "],\n \"bypass\": [{}],\n \"in_the_way\": [{}],\n \"moves\": [],\n \"notes\": [{}],\n \"timing_s\": {{\"read\": {:.4}, \"build\": {:.4}, \"route\": {:.4}, \"round\": {:.4}, \"total\": {:.4},\n   \"passes\": {{{}}}}},\n \"summary\": {{\"router\": \"astar\", \"note\": {}, \"pitch\": {}, \"grid\": [{}, {}], \"track_mm\": {:.1}, \"vias\": {}, \"fences\": {}, \"corners\": {}, \"rounded\": {}, \"routings\": {}, \"rounds\": {}, \"rerouted\": {}, \"searches\": {}, \"expanded\": {}, \"skipped\": [{}], \"asked\": [{}]}}\n}}\n",
        bypass.join(","),
        in_way.join(","),
        notes.join(","),
        read_s,
        r.stats.build_s,
        r.stats.route_s,
        r.clock.secs("arcs"),
        total_s,
        passes.join(", "),
        quote(note),
        num(r.f.pitch),
        r.f.w,
        r.f.h,
        mm,
        vias,
        r.stats.fences,
        r.stats.corners,
        r.stats.rounded,
        r.stats.routings,
        r.stats.rounds,
        r.stats.rips,
        searches,
        pops,
        skipped.join(", "),
        asked.join(", ")
    );
    o
}

/// The passes this board was routed with because the run asked for them (`passes::ASKED`, `Cfg::with`),
/// each once: not one the board's routing left out (`passes::on`).
fn asked(r: &Router) -> Vec<&'static str> {
    crate::passes::ASKED.iter().copied().filter(|n| crate::passes::index(n).map_or(false, |i| crate::passes::on(&r.cfg, i))).collect()
}

/// A stated bypass pair as the run left it.
pub struct Pair {
    pub cap: String,
    pub pin: String,
    pub net: String,
    pub pin_at: (f64, f64),
    pub pin_layer: String,
    pub cap_at: (f64, f64),
    pub cap_layer: String,
    /// the track as laid, mm between the two pads' copper and that length's nH; the gap between the
    /// pads and the longest a track between them may be, mm; the other way that length was measured
    /// against (none of these for a pair that had no job)
    pub mm: Option<f64>,
    pub nh: Option<f64>,
    pub gap: Option<f64>,
    pub reach: Option<f64>,
    pub other: String,
    /// the nearer capacitor of the same pin its track goes to, where it does not go to the pin
    pub via: Option<String>,
    /// its net has a pour under both pads (none: unknown, the pair had no job)
    pub pour: Option<bool>,
    /// what the capacitor's ground pad adds to the loop, nH (`Router::ground_side`)
    pub gnd: Option<f64>,
    /// why it has no track of its own, where it has none
    pub why: Option<String>,
}

/// Every stated bypass pair (`Cfg::bypass`) whose two pads are on the board, in the order stated.
pub fn pairs(r: &Router) -> Vec<Pair> {
    let find = |name: &str| r.sc.pads.iter().position(|p| format!("{}.{}", p.ref_, p.num) == *name);
    let mut out = Vec::new();
    for (c, p) in &r.cfg.bypass {
        let (Some(cap), Some(pin)) = (find(c), find(p)) else { continue };
        let net = r.sc.pads[cap].net;
        let open = r.jobs.iter().any(|j| j.net == net && (j.open.contains(&cap) || j.open.contains(&pin)));
        let (a, b) = (&r.sc.pads[cap], &r.sc.pads[pin]);
        let across = a.back != b.back && !a.tht && !b.tht;
        // (not among the near pairs to join: the board came with the two joined on their layer)
        let came = !across && !r.old.near.iter().any(|x| x.0 == cap) && !r.old.tapped.contains(&cap);
        let wanted = r.sc.nets[net as usize].wanted();
        let why = if (r.bypass_ok.contains(&cap) || came) && !open && wanted {
            None
        } else if !wanted {
            Some("its net is not routed in this run".to_string())
        } else if across {
            Some("the two are on opposite sides of the board".to_string())
        } else if open {
            Some(format!("its net {} is open at one of the two", r.sc.nets[net as usize].name))
        } else {
            Some(r.bypass_why.get(&cap).cloned().unwrap_or_else(|| "its capacitor is a tapped pin's pad".to_string()))
        };
        let f = r.bypass_fig.get(&cap).filter(|_| !across);
        let side = |p: &crate::scene::Pad| r.sc.layers[if p.back { r.sc.layers.len() - 1 } else { 0 }].clone();
        out.push(Pair {
            cap: c.clone(),
            pin: p.clone(),
            net: r.sc.nets[net as usize].name.clone(),
            pin_at: (b.x, b.y),
            pin_layer: side(b),
            cap_at: (a.x, a.y),
            cap_layer: side(a),
            mm: f.and_then(|f| f.mm).filter(|_| why.is_none()),
            nh: if across { Some(r.across(cap, pin).1) } else { f.and_then(|f| f.nh).filter(|_| why.is_none()) },
            gap: if across { Some(r.across(cap, pin).0) } else { f.map(|f| f.gap) },
            gnd: r.ground_side(cap),
            reach: f.map(|f| f.reach).filter(|x| *x < f64::MAX),
            other: f.map_or(String::new(), |f| f.other.clone()),
            pour: f.map(|f| f.pour),
            via: f.and_then(|f| f.to).filter(|_| why.is_none()).map(|q| format!("{}.{}", r.sc.pads[q].ref_, r.sc.pads[q].num)),
            why,
        });
    }
    out
}

/// The run in one line, and with `verbose` what lies behind it.
pub fn lines(r: &Router, note: &str, read_s: f64, total_s: f64, verbose: bool) -> Vec<String> {
    let open = r.open_nets();
    let (mm, vias, pops, searches) = r.totals();
    let nets = r.sc.nets.iter().skip(1).filter(|n| n.wanted()).count();
    let left = r.sc.nets.iter().skip(1).filter(|n| n.pads.len() >= 2 && !n.in_scope).count();
    let mut out = vec![format!(
        "astar: {} of {} nets joined{}, {:.1} mm, {} vias; {:.3} s (read {:.3}, build {:.3}, route {:.3}{}); {} searches, {} expanded, {} rounds, {} routed again{}",
        nets - open.len(),
        nets,
        if left > 0 { format!(" ({} not asked for)", left) } else { String::new() },
        mm,
        vias,
        total_s,
        read_s,
        r.stats.build_s,
        r.stats.route_s,
        // the time that went on boards that were not kept (a run with the style rules on that left a
        // net open): said, so that the parts add up to the whole
        {
            let rest = total_s - read_s - r.stats.build_s.max(0.0) - r.stats.route_s;
            if rest > 0.2 && rest > total_s * 0.1 {
                format!(", {:.3} {}", rest, if r.cfg.once { "in the other passes" } else { "on boards not kept" })
            } else {
                String::new()
            }
        },
        searches,
        pops,
        r.stats.rounds,
        r.stats.rips,
        if note.is_empty() { String::new() } else { format!("; {}", note) }
    )];
    if !r.cfg.skip.is_empty() {
        out.push(format!("astar: passes left out: {}", r.cfg.skip.join(", ")));
    }
    if !asked(r).is_empty() {
        out.push(format!("astar: passes asked for: {}", asked(r).join(", ")));
    }
    if verbose && r.stats.last_asked > 0 {
        // (a better way may trade track for vias, or vias for track)
        let by = |less: bool| if less { "less" } else { "more" };
        out.push(format!(
            "astar: last: {} of {} jobs laid once more on the finished board took a better way{}: {:.1} mm of track {} and {} vias {}{}",
            r.stats.last_kept,
            r.stats.last_asked,
            if r.stats.last_again > 0 { format!(", and so did {} of {} asked again", r.stats.last_again_kept, r.stats.last_again) } else { String::new() },
            r.stats.last_mm.abs(),
            by(r.stats.last_mm >= 0.0),
            r.stats.last_vias.abs(),
            by(r.stats.last_vias >= 0),
            if r.stats.last_twice { " (asked twice: the ways kept first parted a pour)" } else { "" }
        ));
    }
    for n in r.notes.iter().filter(|n| n.kind == "unused") {
        out.push(format!("astar: note: {}", n.detail));
    }
    // a layer the run closed: no track on it, and the pads of the nets poured on it, joined or named
    for name in &r.cfg.closed {
        let Some(l) = r.sc.layers.iter().position(|x| x == name) else { continue };
        let mut nets: Vec<u16> = r.sc.copper.zones.iter().filter(|z| z.layer == l && z.net != 0 && z.outline.len() >= 3).map(|z| z.net).filter(|&n| r.sc.nets[n as usize].wanted() && r.sc.nets[n as usize].plane.is_none()).collect();
        nets.sort();
        nets.dedup();
        let pads: usize = nets.iter().map(|&n| r.sc.nets[n as usize].pads.len()).sum();
        let mut open: Vec<usize> = r.jobs.iter().filter(|j| nets.contains(&j.net)).flat_map(|j| j.open.iter().copied()).collect();
        open.sort();
        open.dedup();
        out.push(format!("astar: closed: {} takes no track; {} of {} pads of the {} nets poured on it are joined, each to its pour by a via or a pad in it, or by track on another layer", name, pads - open.len().min(pads), pads, nets.len()));
        for &p in &open {
            let pad = &r.sc.pads[p];
            out.push(format!("astar: closed: {}.{} ({}) at {:.2},{:.2} is not joined to its pour on {}", pad.ref_, pad.num, r.sc.nets[pad.net as usize].name, pad.x, pad.y, name));
        }
    }
    // the nets laid longer than their straight way by more than going round what stands in it accounts
    // for, the longest against its straight way first
    let mut way: Vec<super::inway::Row> = super::inway::rows(r).into_iter().filter(|x| x.detours()).collect();
    way.sort_by(|a, b| (b.mm / b.straight).partial_cmp(&(a.mm / a.straight)).unwrap());
    if !way.is_empty() {
        out.push(format!(
            "astar: in the way: {} net(s) are laid longer than the straight way between their pads by more than going round the copper on that way accounts for, {:.0} mm over in all; the worst, {}: {:.1} mm for {:.1}. The plan's \"in_the_way\" has each with what stands in its way{}",
            way.len(),
            way.iter().map(|x| x.over()).sum::<f64>(),
            way[0].net,
            way[0].mm,
            way[0].straight,
            if verbose { "" } else { "; -v says them" }
        ));
    }
    if verbose {
        for x in &way {
            out.push(x.line());
        }
    }
    // the stated bypass pairs: how many are joined, and each that is not, with why
    let rows = pairs(r);
    if !rows.is_empty() {
        let not: Vec<&Pair> = rows.iter().filter(|x| x.why.is_some()).collect();
        let n = rows.len();
        out.push(format!("astar: bypass: {} of {} stated pairs are joined pin to capacitor by a track of their own on their layer, the net going on from the capacitor{}", n - not.len(), n, if not.is_empty() { "" } else { "; in the others the pin is a pad like any, joined as its net is:" }));
        for x in not {
            out.push(format!("astar: bypass: {}={} ({}) has no track of its own from pin to capacitor: {}", x.cap, x.pin, x.net, x.why.as_ref().unwrap()));
        }
    }
    let stubs = r.notes.iter().filter(|n| n.kind == "stub").count();
    if stubs > 0 {
        out.push(format!("astar: note: {} {} narrower than asked at a pad, in a stub where the full width did not fit, and at full width everywhere else (the plan's notes say where; --strict exits 3 for it)", stubs, if stubs == 1 { "net is" } else { "nets are" }));
    }
    // the nets left open, and why (`close_report`): the first dozen, the plan's notes have them all
    let opens: Vec<&crate::report::Note> = r.notes.iter().filter(|n| n.kind == "open").collect();
    for n in opens.iter().take(12) {
        out.push(format!("astar: open: {}{}: {}", r.sc.nets[n.net as usize].name, if r.is_ground(n.net) { " (ground)" } else { "" }, n.detail));
    }
    if opens.len() > 12 {
        out.push(format!("astar: open: and {} more nets (the plan's notes say which, and why)", opens.len() - 12));
    }
    for n in r.notes.iter().filter(|n| n.kind == "guide") {
        out.push(format!("astar: guide: {}: {}", r.sc.nets[n.net as usize].name, n.detail));
    }
    // where a net cannot pass at its width: it is left open there, never narrowed to get through
    for n in r.notes.iter().filter(|n| n.kind == "pinch") {
        out.push(format!("astar: pinch: {}: {}", r.sc.nets[n.net as usize].name, n.detail));
    }
    for n in r.notes.iter().filter(|n| n.kind == "pair") {
        out.push(format!("astar: pair: {} and its mate: {}", r.sc.nets[n.net as usize].name, n.detail));
    }
    for n in r.notes.iter().filter(|n| n.kind == "thin") {
        out.push(format!("astar: thin: {}", n.detail));
    }
    // what KiCad will find and astar could not help
    for n in r.notes.iter().filter(|n| n.kind == "short") {
        let at = n.at.map_or(String::new(), |a| format!(" at ({:.2}, {:.2})", a.0, a.1));
        out.push(format!("astar: SHORT: {}{}: {}", r.sc.nets[n.net as usize].name, at, n.detail));
    }
    for n in r.notes.iter().filter(|n| n.kind == "inside") {
        out.push(format!("astar: IN AN AREA: {}", n.detail));
    }
    if verbose {
        out.push(format!("  passes, s: {}", r.clock.lines().iter().map(|(name, s)| format!("{} {:.3}", name, s)).collect::<Vec<_>>().join(", ")));
        if !r.costs.terms.is_empty() {
            out.push(format!("  cost terms: {}", r.costs.terms.iter().map(|t| format!("{} ({} nodes priced, {} via sites reserved)", t.name, t.nodes, t.via_sites)).collect::<Vec<_>>().join(", ")));
        }
        out.push(format!("  corners: {} of {} rounded, {:.3} s", r.stats.rounded, r.stats.corners, r.clock.secs("arcs")));
        out.push(format!(
            "  route: search {:.3} s, laying copper {:.3} s, lifting {:.3} s, vias asked whether they part a pour {:.3} s ({} ways looked for again), the rest {:.3} s",
            r.stats.search_s,
            r.stats.lay_s,
            r.stats.lift_s,
            r.stats.cut_s,
            r.stats.cuts,
            r.stats.route_s - r.stats.search_s - r.stats.lay_s - r.stats.lift_s - r.stats.cut_s
        ));
        for n in r.notes.iter().filter(|n| n.kind == "stub" || n.kind == "rule") {
            out.push(format!("  {}: {}{}", n.kind, if n.net == 0 { String::new() } else { format!("{}: ", r.sc.nets[n.net as usize].name) }, n.detail));
        }
    }
    out
}
