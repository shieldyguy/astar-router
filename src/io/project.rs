//! The rules that live beside the board: the project file (`.kicad_pro`: the board's minimums, the net
//! classes and which nets are in them) and the custom rules (`.kicad_dru`). A board alone gets KiCad's
//! own defaults.

use super::sexpr::Doc;
use crate::json::{self, J};
use std::collections::HashMap;

#[derive(Clone, Default)]
pub struct Class {
    pub name: String,
    pub priority: f64,
    pub clearance: Option<f64>,
    pub track: Option<f64>,
    pub via: Option<f64>,
    pub drill: Option<f64>,
    pub pair_width: Option<f64>,
    pub pair_gap: Option<f64>,
    /// the classes a made-up class is made of (`class_of`), as indices into `Project::classes`; else empty
    pub of: Vec<usize>,
}

/// One custom rule that was read: a clearance or a width that holds on some layers, between two
/// classes, or everywhere.
pub struct Custom {
    pub name: String,
    /// `None`: every layer; else `inner`, `outer` or a layer's name
    pub layer: Option<String>,
    /// the classes the rule names (`A.NetClass == 'X'`), none, one or two
    pub classes: Vec<String>,
    pub clearance: Option<f64>,
    pub track: Option<f64>,
}

/// One custom rule that closes places of the board to the tracks and vias of a class
/// (`Project::closed_by`): the class kept out, where, and the nets it lets in.
pub struct Closed {
    pub name: String,
    pub class: String,
    pub place: Place,
    pub lets: Vec<String>,
}

/// Where a rule closes the board to a class (`Closed`).
#[derive(Clone, Debug, PartialEq)]
pub enum Place {
    /// the courtyards of parts, by reference, on the copper layer the rule names
    Yards { layer: String, parts: Vec<String> },
    /// the zones of these names, each on the copper layers it is drawn on
    Areas(Vec<String>),
}

/// What of a custom rule was not read: the constraints, each with its `min` when that is all it gives
/// (a least value can be held against what the router keeps anyway: `Unread::may_ask_more`).
#[derive(Clone)]
pub struct Unread {
    pub name: String,
    pub asks: Vec<(String, Option<f64>)>,
}

/// What the router keeps whatever the rules: the least clearance between nets, the narrowest track, the
/// smallest via, drill and annular ring.
pub struct Kept {
    pub clearance: f64,
    pub track: f64,
    pub via: f64,
    pub drill: f64,
    pub annular: f64,
}

impl Unread {
    /// Can KiCad hold the routed board to more than the router kept, by this rule? Not when all it
    /// gives is a least value the router keeps everywhere, or when it is about no copper a router lays.
    pub fn may_ask_more(&self, k: &Kept) -> bool {
        self.asks.iter().any(|(kind, min)| {
            let kept = match kind.as_str() {
                "clearance" => k.clearance,
                "track_width" => k.track,
                "via_diameter" => k.via,
                "hole_size" => k.drill,
                "annular_width" => k.annular,
                "silk_clearance" | "courtyard_clearance" | "text_height" | "text_thickness" | "assertion" => return false,
                _ => return true,
            };
            min.map_or(true, |m| m > kept + 1e-9)
        })
    }
    /// The rule and what it asks, for a note: `"name" (clearance 0.4)`.
    pub fn said(&self) -> String {
        let asks: Vec<String> = self.asks.iter().map(|(k, m)| m.map_or(k.clone(), |m| format!("{} {}", k, m))).collect();
        format!("\"{}\" ({})", self.name, asks.join(", "))
    }
}

pub struct Project {
    /// the board's minimums, mm: KiCad's defaults where the project does not say
    pub min_clearance: f64,
    pub min_track: f64,
    pub min_via: f64,
    pub min_drill: f64,
    pub min_annular: f64,
    pub edge: f64,
    pub hole_clearance: f64,
    pub hole_to_hole: f64,
    /// the fewest spokes a thermal relief may be left with
    pub min_spokes: f64,
    /// classes[0] is Default
    pub classes: Vec<Class>,
    patterns: Vec<(String, String)>,
    assigned: HashMap<String, Vec<String>>,
    /// from the custom rules: the most any rule asks from the edge, a hole, between holes
    pub dru_edge: f64,
    pub dru_hole: f64,
    pub dru_hole_to_hole: f64,
    /// the most a custom rule about pours alone asks between a pour and other nets (KiCad's filler keeps
    /// it; the pour model must fill no nearer)
    pub dru_zone: f64,
    pub custom: Vec<Custom>,
    /// the custom rules that close parts' courtyards or named areas to a class
    pub closed: Vec<Closed>,
    /// the custom rules, or the parts of them, that were not read
    pub unread: Vec<Unread>,
    pub found_pro: bool,
    pub found_dru: bool,
}

/// `*` and `?` against the whole name, as KiCad matches a net class pattern.
pub fn wild(pattern: &str, name: &str) -> bool {
    let (p, n): (Vec<char>, Vec<char>) = (pattern.chars().collect(), name.chars().collect());
    let (mut pi, mut ni, mut star, mut mark) = (0usize, 0usize, usize::MAX, 0usize);
    while ni < n.len() {
        if pi < p.len() && (p[pi] == '?' || p[pi] == n[ni]) {
            pi += 1;
            ni += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star = pi;
            mark = ni;
            pi += 1;
        } else if star != usize::MAX {
            pi = star + 1;
            mark += 1;
            ni = mark;
        } else {
            return false;
        }
    }
    p[pi..].iter().all(|c| *c == '*')
}

/// `0.2mm`, `8mil`, `0.01in` or a bare number (mm), in mm.
fn length(text: &str) -> Option<f64> {
    let t = text.trim();
    let (num, mul) = if let Some(v) = t.strip_suffix("mm") {
        (v, 1.0)
    } else if let Some(v) = t.strip_suffix("mil") {
        (v, 0.0254)
    } else if let Some(v) = t.strip_suffix("in") {
        (v, 25.4)
    } else if let Some(v) = t.strip_suffix("um") {
        (v, 0.001)
    } else {
        (t, 1.0)
    };
    num.trim().parse::<f64>().ok().filter(|v| v.is_finite()).map(|v| v * mul)
}

impl Project {
    /// KiCad's defaults for a board with no project.
    pub fn defaults() -> Project {
        Project {
            min_clearance: 0.0,
            min_track: 0.2, // KiCad's default when the project names none
            min_via: 0.5,
            min_drill: 0.3,
            min_annular: 0.1,
            edge: 0.5,
            hole_clearance: 0.25,
            hole_to_hole: 0.25,
            min_spokes: 2.0,
            classes: vec![Class { name: "Default".into(), priority: 2147483647.0, clearance: Some(0.2), track: Some(0.2), via: Some(0.6), drill: Some(0.3), pair_width: Some(0.2), pair_gap: Some(0.25), of: Vec::new() }],
            patterns: Vec::new(),
            assigned: HashMap::new(),
            dru_edge: 0.0,
            dru_hole: 0.0,
            dru_hole_to_hole: 0.0,
            dru_zone: 0.0,
            custom: Vec::new(),
            closed: Vec::new(),
            unread: Vec::new(),
            found_pro: false,
            found_dru: false,
        }
    }

    /// The project and the custom rules beside `board` (a path ending in `.kicad_pcb`), where they are.
    pub fn beside(board: &str) -> Result<Project, String> {
        let stem = board.strip_suffix(".kicad_pcb").unwrap_or(board);
        let mut p = Project::defaults();
        if let Ok(text) = std::fs::read_to_string(format!("{}.kicad_pro", stem)) {
            p.read_pro(&text).map_err(|e| format!("{}.kicad_pro: {}", stem, e))?;
        }
        if let Ok(text) = std::fs::read_to_string(format!("{}.kicad_dru", stem)) {
            p.read_dru(text).map_err(|e| format!("{}.kicad_dru: {}", stem, e))?;
        }
        Ok(p)
    }

    pub fn read_pro(&mut self, text: &str) -> Result<(), String> {
        let j = json::parse(text)?;
        self.found_pro = true;
        let r = j.get("board").get("design_settings").get("rules");
        let take = |k: &str, to: &mut f64| {
            if let Some(v) = r.get(k).f().filter(|v| v.is_finite() && *v >= 0.0) {
                *to = v;
            }
        };
        take("min_clearance", &mut self.min_clearance);
        take("min_track_width", &mut self.min_track);
        take("min_via_diameter", &mut self.min_via);
        take("min_through_hole_diameter", &mut self.min_drill);
        take("min_via_annular_width", &mut self.min_annular);
        take("min_copper_edge_clearance", &mut self.edge);
        take("min_hole_clearance", &mut self.hole_clearance);
        take("min_hole_to_hole", &mut self.hole_to_hole);
        take("min_resolved_spokes", &mut self.min_spokes);
        let ns = j.get("net_settings");
        let pos = |v: &J| v.f().filter(|v| v.is_finite() && *v > 0.0);
        for c in ns.get("classes").arr() {
            let name = c.get("name").s().unwrap_or("").to_string();
            if name.is_empty() {
                continue;
            }
            let class = Class {
                name: name.clone(),
                priority: c.get("priority").f_or(0.0),
                clearance: c.get("clearance").f().filter(|v| v.is_finite() && *v >= 0.0),
                track: pos(c.get("track_width")),
                via: pos(c.get("via_diameter")),
                drill: pos(c.get("via_drill")),
                pair_width: pos(c.get("diff_pair_width")),
                pair_gap: pos(c.get("diff_pair_gap")),
                of: Vec::new(),
            };
            if name == "Default" {
                // what the Default class does not say stays KiCad's default
                let d = &mut self.classes[0];
                d.clearance = class.clearance.or(d.clearance);
                d.track = class.track.or(d.track);
                d.via = class.via.or(d.via);
                d.drill = class.drill.or(d.drill);
                d.pair_width = class.pair_width.or(d.pair_width);
                d.pair_gap = class.pair_gap.or(d.pair_gap);
            } else if !self.classes.iter().any(|k| k.name == name) {
                self.classes.push(class);
            }
            // KiCad 6 lists a class's nets in the class itself
            if name != "Default" {
                for n in c.get("nets").arr() {
                    if let Some(net) = n.s() {
                        self.assigned.entry(net.to_string()).or_insert_with(Vec::new).push(name.clone());
                    }
                }
            }
        }
        for p in ns.get("netclass_patterns").arr() {
            if let (Some(c), Some(pat)) = (p.get("netclass").s(), p.get("pattern").s()) {
                self.patterns.push((pat.to_string(), c.to_string()));
            }
        }
        if let J::Obj(kv) = ns.get("netclass_assignments") {
            for (net, v) in kv {
                let names: Vec<String> = match v {
                    J::Str(c) => vec![c.clone()],
                    J::Arr(l) => l.iter().filter_map(|c| c.s().map(|c| c.to_string())).collect(),
                    _ => Vec::new(),
                };
                self.assigned.insert(net.clone(), names);
            }
        }
        Ok(())
    }

    pub fn read_dru(&mut self, text: String) -> Result<(), String> {
        let d = Doc::parse(text)?;
        self.found_dru = true;
        for &rule in d.tops() {
            if d.head(rule) != "rule" {
                continue;
            }
            let name = d.arg_str(rule, 0).unwrap_or_default().into_owned();
            let cond = d.str_of(rule, "condition").map(|c| c.into_owned());
            let layer = d.str_of(rule, "layer").map(|l| l.into_owned());
            // the classes a condition names, when it names nothing else, and each of the two things once:
            // a condition that names one of them twice (`A.NetClass == 'X' && A.NetClass == 'Y'`) is
            // KiCad's rule for a net in both classes, against anything, and no rule between two classes
            let mut classes = Vec::new();
            let mut sides: Vec<char> = Vec::new();
            let mut plain = true;
            if let Some(c) = &cond {
                for term in c.split("&&") {
                    let t: String = term.chars().filter(|ch| !ch.is_whitespace()).collect();
                    let side = if t.starts_with('A') { 'A' } else { 'B' };
                    match t.strip_prefix("A.NetClass=='").or_else(|| t.strip_prefix("B.NetClass=='")).and_then(|r| r.strip_suffix('\'')) {
                        Some(cl) if !cl.contains('\'') && !sides.contains(&side) => {
                            classes.push(cl.to_string());
                            sides.push(side);
                        }
                        _ => plain = false,
                    }
                }
            }
            // a rule about pours alone (every way to match it names a zone): KiCad's filler keeps it when
            // it fills, and no track can break it
            let zones_only = cond.as_ref().map_or(false, |c| c.split("||").all(|alt| { let t: String = alt.chars().filter(|ch| !ch.is_whitespace()).collect(); t.contains("A.Type=='Zone'") || t.contains("B.Type=='Zone'") }));
            // a rule that holds everywhere, with nothing but a least value: the board's own minimum
            let everywhere = cond.is_none() && layer.is_none();
            let mut asks: Vec<(String, Option<f64>)> = Vec::new();
            for c in d.all(rule, "constraint") {
                let kind = d.arg_str(c, 0).unwrap_or_default().into_owned();
                let val = |k: &str| d.str_of(c, k).and_then(|v| length(&v));
                let least = if val("max").is_none() && val("opt").is_none() { val("min") } else { None };
                match kind.as_str() {
                    // the most any rule asks, whatever it asks it of: the router keeps that from everything
                    "edge_clearance" => self.dru_edge = self.dru_edge.max(val("min").unwrap_or(0.0)),
                    "hole_clearance" => self.dru_hole = self.dru_hole.max(val("min").unwrap_or(0.0)),
                    "hole_to_hole" => self.dru_hole_to_hole = self.dru_hole_to_hole.max(val("min").unwrap_or(0.0)),
                    "clearance" if zones_only => self.dru_zone = self.dru_zone.max(val("min").unwrap_or(0.0)),
                    "track_width" if everywhere && least.is_some() => self.min_track = self.min_track.max(least.unwrap()),
                    "via_diameter" if everywhere && least.is_some() => self.min_via = self.min_via.max(least.unwrap()),
                    "hole_size" if everywhere && least.is_some() => self.min_drill = self.min_drill.max(least.unwrap()),
                    "annular_width" if everywhere && least.is_some() => self.min_annular = self.min_annular.max(least.unwrap()),
                    "clearance" | "track_width" if plain && classes.len() <= 2 => {
                        let (clearance, track) = if kind == "clearance" { (val("min"), None) } else { (None, val("opt").or(val("min"))) };
                        // a width for a class is the class's business, not a layer's
                        if (clearance.is_some() || track.is_some()) && (track.is_none() || classes.is_empty()) {
                            self.custom.push(Custom { name: name.clone(), layer: layer.clone(), classes: classes.clone(), clearance, track });
                        } else {
                            asks.push((kind, least));
                        }
                    }
                    // tracks and vias of a class kept out of parts' courtyards or of named areas, in
                    // the forms read
                    "disallow" => match cond.as_deref().filter(|_| layer.is_none() && Self::disallows(&d, c) == ["track", "via"]).and_then(|t| Self::closed_by(&name, t)) {
                        Some(r) => self.closed.push(r),
                        None => asks.push((kind, least)),
                    },
                    _ => asks.push((kind, least)),
                }
            }
            if !asks.is_empty() {
                self.unread.push(Unread { name, asks });
            }
        }
        Ok(())
    }

    /// What a `disallow` constraint names, sorted: `(constraint disallow track via)` is track, via.
    fn disallows(d: &Doc, c: super::sexpr::Id) -> Vec<String> {
        let mut out: Vec<String> = (1..).map_while(|k| d.arg_str(c, k)).map(|w| w.into_owned()).collect();
        out.sort();
        out
    }

    /// The condition of a rule that keeps a class out of parts' courtyards or out of named areas, in
    /// the two forms read:
    ///
    ///   A.NetClass == 'X' && A.existsOnLayer('L') && (A.intersectsFrontCourtyard('REF') || ...) && A.NetName != 'N' ...
    ///   A.NetClass == 'X' && (A.intersectsArea('NAME') || ...) && A.NetName != 'N' ...
    ///
    /// one class, one part or area or several joined by `||` in one bracket, and any number of nets
    /// let in; the terms in any order. With courtyards, one layer: a courtyard is on no copper layer,
    /// and the rule says which it closes. With areas, none: an area is closed on the layers its zone is
    /// drawn on (to KiCad a layer beside an area asks two things of a via, that it is on the layer and
    /// that it passes a layer of the area, which one area cannot say). A rule is of one kind.
    ///
    /// A reference is a plain one: KiCad's selector also takes a wildcard, a library id and
    /// `${Class:NAME}`, and a rule that uses one is not read. `intersectsFrontCourtyard` is the
    /// courtyard on the part's own side, whichever side that is (KiCad, pcbexpr_functions.cpp: the
    /// front in the part's own frame). An area's name is a zone's name as it is written: KiCad reads
    /// `A` and `B` there as the rule's own two items, 36 hex digits and dashes as a zone's uuid
    /// (`KIID::SniffTest`) and a name with `*` or `?` as a pattern (`searchAreas`), and a rule that
    /// uses one is not read.
    pub fn closed_by(name: &str, cond: &str) -> Option<Closed> {
        // (white space counts inside a quoted name only)
        let mut text = String::new();
        let mut quoted = false;
        for ch in cond.chars() {
            if ch == '\'' {
                quoted = !quoted;
            }
            if quoted || !ch.is_whitespace() {
                text.push(ch);
            }
        }
        // a name between quotes, the whole of what follows `head`
        let named = |t: &str, head: &str, tail: &str| -> Option<String> { t.strip_prefix(head)?.strip_suffix(tail).filter(|v| !v.is_empty() && !v.contains('\'')).map(|v| v.to_string()) };
        let part = |t: &str| named(t, "A.intersectsFrontCourtyard('", "')").filter(|r| !r.contains(['*', '?', ':', '$', '{']));
        let area = |t: &str| named(t, "A.intersectsArea('", "')").filter(|a| !a.contains(['*', '?']) && a != "A" && a != "B" && !(a.len() == 36 && a.chars().all(|c| c.is_ascii_hexdigit() || c == '-')));
        let (mut class, mut layer, mut parts, mut areas, mut lets): (Option<String>, Option<String>, Vec<String>, Vec<String>, Vec<String>) = (None, None, Vec::new(), Vec::new(), Vec::new());
        for t in text.split("&&") {
            if let Some(c) = named(t, "A.NetClass=='", "'").filter(|_| class.is_none()) {
                class = Some(c);
            } else if let Some(l) = named(t, "A.existsOnLayer('", "')").filter(|_| layer.is_none()) {
                layer = Some(l);
            } else if let Some(n) = named(t, "A.NetName!='", "'") {
                lets.push(n);
            } else if parts.is_empty() && areas.is_empty() {
                // (several places are read in one bracket alone: with none, KiCad's `||` binds less than
                // its `&&`, and the rule keeps every net out of the places after the first)
                let inner = match t.strip_prefix('(').and_then(|r| r.strip_suffix(')')) {
                    Some(inner) => inner,
                    None if !t.contains("||") => t,
                    None => return None,
                };
                for alt in inner.split("||") {
                    match part(alt) {
                        Some(r) => parts.push(r),
                        None => areas.push(area(alt)?),
                    }
                }
            } else {
                return None;
            }
        }
        let place = match (layer, parts.is_empty(), areas.is_empty()) {
            (Some(layer), false, true) => Place::Yards { layer, parts },
            (None, true, false) => Place::Areas(areas),
            _ => return None,
        };
        Some(Closed { name: name.to_string(), class: class?, place, lets })
    }

    /// The class a net is in. A net in several classes (KiCad 9 on) is in a class made of them: each
    /// value from the class of highest priority that gives it, and the classes it is made of kept
    /// (`Class::of`), since a rule that names one of them holds for the net (KiCad's `A.NetClass ==
    /// 'X'` is true of a net when X is any of its classes). Returns the class's index, adding the
    /// made-up class to `classes` when it is new.
    pub fn class_of(&mut self, net: &str) -> usize {
        let mut names: Vec<&str> = self.assigned.get(net).map_or(Vec::new(), |v| v.iter().map(|s| s.as_str()).collect());
        for (pat, class) in &self.patterns {
            if wild(pat, net) && !names.contains(&class.as_str()) {
                names.push(class);
            }
        }
        let mut ix: Vec<usize> = names.iter().filter_map(|n| self.classes.iter().position(|c| c.name == *n)).filter(|i| *i != 0).collect();
        ix.dedup();
        match ix.len() {
            0 => 0,
            1 => ix[0],
            _ => {
                ix.sort_by(|a, b| self.classes[*a].priority.partial_cmp(&self.classes[*b].priority).unwrap_or(std::cmp::Ordering::Equal).then(self.classes[*a].name.cmp(&self.classes[*b].name)));
                let name = ix.iter().map(|i| self.classes[*i].name.as_str()).collect::<Vec<_>>().join(",");
                if let Some(i) = self.classes.iter().position(|c| c.name == name) {
                    return i;
                }
                let mut m = Class { name, priority: self.classes[ix[0]].priority, of: ix.clone(), ..Class::default() };
                for &i in &ix {
                    let c = &self.classes[i];
                    m.clearance = m.clearance.or(c.clearance);
                    m.track = m.track.or(c.track);
                    m.via = m.via.or(c.via);
                    m.drill = m.drill.or(c.drill);
                    m.pair_width = m.pair_width.or(c.pair_width);
                    m.pair_gap = m.pair_gap.or(c.pair_gap);
                }
                self.classes.push(m);
                self.classes.len() - 1
            }
        }
    }

    /// The patterns that match none of these nets and look like regular expressions (KiCad tries a
    /// pattern both ways; astar reads wildcards only).
    pub fn odd_patterns(&self, nets: &[String]) -> Vec<String> {
        self.patterns.iter().filter(|(p, _)| p.contains(".*") || p.contains('[') || p.contains('|') || p.contains('\\')).filter(|(p, _)| !nets.iter().any(|n| wild(p, n))).map(|(p, _)| p.clone()).collect()
    }

    /// The Default class's value, else the board's.
    pub fn default_class(&self) -> &Class {
        &self.classes[0]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wildcards() {
        assert!(wild("+5V", "+5V") && !wild("+5V", "+5VA"));
        assert!(wild("V*", "VBUS") && wild("*clk", "sys_clk") && !wild("*clk", "clk2"));
        assert!(wild("/*USB_*", "/a/USB_DP") && wild("Net-(D2-Pad2)", "Net-(D2-Pad2)") && wild("D?", "D7"));
    }

    #[test]
    fn classes_and_rules() {
        let mut p = Project::defaults();
        p.read_pro(r#"{"board": {"design_settings": {"rules": {"min_clearance": 0.1, "min_copper_edge_clearance": 0.3}}},
            "net_settings": {"classes": [{"name": "Default", "clearance": 0.15, "track_width": 0.2, "priority": 2147483647},
              {"name": "Power", "track_width": 0.5, "priority": 1}, {"name": "HV", "clearance": 0.6, "priority": 0}],
            "netclass_patterns": [{"netclass": "Power", "pattern": "+*"}], "netclass_assignments": {"+48V": ["HV"]}}}"#)
            .unwrap();
        assert_eq!((p.min_clearance, p.edge, p.min_via), (0.1, 0.3, 0.5));
        assert_eq!(p.class_of("SIG"), 0);
        let power = p.class_of("+5V");
        assert_eq!(p.classes[power].name, "Power");
        let both = p.class_of("+48V");
        let c = p.classes[both].clone();
        assert_eq!((c.name.as_str(), c.clearance, c.track), ("HV,Power", Some(0.6), Some(0.5)));
        // (and it keeps which classes it is made of; a class by itself is made of none)
        assert_eq!(c.of.iter().map(|&i| p.classes[i].name.as_str()).collect::<Vec<_>>(), ["HV", "Power"]);
        assert!(p.classes[power].of.is_empty());
        p.read_dru("(version 1)\n(rule \"inner\" (layer inner) (constraint clearance (min 0.2mm)))\n(rule hv (condition \"A.NetClass == 'HV' && B.NetClass == 'Power'\") (constraint clearance (min 8mil)))\n(rule \"edge\" (condition \"A.Type == 'Track'\") (constraint edge_clearance (min 0.4mm)))\n(rule \"silk\" (constraint silk_clearance (min 0.1mm)))\n".into()).unwrap();
        assert_eq!(p.custom.len(), 2);
        assert_eq!(p.custom[1].classes, vec!["HV", "Power"]);
        assert!((p.custom[1].clearance.unwrap() - 0.2032).abs() < 1e-12);
        assert_eq!((p.dru_edge, p.unread.len(), p.unread[0].name.as_str()), (0.4, 1, "silk"));
        // what was not read and can matter: a least value above what is kept, and what gives no least value
        let kept = Kept { clearance: 0.15, track: 0.2, via: 0.5, drill: 0.3, annular: 0.1 };
        assert!(!p.unread[0].may_ask_more(&kept), "a rule about silk is no router's business");
        p.read_dru("(version 1)\n(rule u1 (condition \"A.memberOfFootprint('U1')\") (constraint clearance (min 0.127mm)))\n(rule hv (condition \"A.NetName == 'HV'\") (constraint clearance (min 0.4mm)))\n(rule len (condition \"A.NetName == 'CLK'\") (constraint length (min 40mm) (max 45mm)))\n(rule w (constraint track_width (min 0.25mm)))\n(rule v (constraint via_diameter (min 0.7mm)))\n(rule ww (condition \"A.NetName == 'D'\") (constraint track_width (min 0.3mm) (max 0.3mm)))\n".into()).unwrap();
        let asks: Vec<(&str, bool)> = p.unread[1..].iter().map(|u| (u.name.as_str(), u.may_ask_more(&kept))).collect();
        assert_eq!(asks, vec![("u1", false), ("hv", true), ("len", true), ("ww", true)]);
        assert_eq!((p.min_track, p.min_via), (0.25, 0.7), "a least value that holds everywhere is the board's minimum");
        let _ = both;
    }

    /// A `disallow` rule that closes parts' courtyards, or named areas, to the tracks and vias of a
    /// class is read, the terms of its condition in any order. In any other form it is not read, and
    /// stays a doubt: it may ask more than astar keeps.
    #[test]
    fn a_rule_that_closes_courtyards_or_named_areas_to_a_class_is_read_and_no_other_disallow() {
        let kept = Kept { clearance: 0.15, track: 0.2, via: 0.5, drill: 0.3, annular: 0.1 };
        let read = |rule: &str| -> (Vec<(String, String, Place, Vec<String>)>, Vec<(String, bool)>) {
            let mut p = Project::defaults();
            p.read_dru(format!("(version 1)\n{}\n", rule)).unwrap();
            (p.closed.iter().map(|c| (c.name.clone(), c.class.clone(), c.place.clone(), c.lets.clone())).collect(), p.unread.iter().map(|u| (u.name.clone(), u.may_ask_more(&kept))).collect())
        };
        let rule = |cond: &str, cons: &str| format!("(rule \"under\" (condition \"{}\") (constraint {}))", cond, cons);
        let v = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let one = |class: &str, layer: &str, parts: &[&str], lets: &[&str]| vec![("under".to_string(), class.to_string(), Place::Yards { layer: layer.to_string(), parts: v(parts) }, v(lets))];
        let named = |class: &str, areas: &[&str], lets: &[&str]| vec![("under".to_string(), class.to_string(), Place::Areas(v(areas)), v(lets))];
        // parts in one bracket; one part with nets let in; the terms in another order, with no spaces
        // but those of a name
        let ok = "A.NetClass == 'LOUD' && A.existsOnLayer('F.Cu') && A.intersectsFrontCourtyard('U1')";
        assert_eq!(read(&rule("A.NetClass == 'LOUD' && A.existsOnLayer('B.Cu') && (A.intersectsFrontCourtyard('C97') || A.intersectsFrontCourtyard('R12'))", "disallow track via")), (one("LOUD", "B.Cu", &["C97", "R12"], &[]), vec![]));
        assert_eq!(read(&rule(&format!("{} && A.NetName != 'LRCK' && A.NetName != 'SCLK'", ok), "disallow via track")), (one("LOUD", "F.Cu", &["U1"], &["LRCK", "SCLK"]), vec![]));
        assert_eq!(read(&rule("A.NetName!='N 1'&&(A.intersectsFrontCourtyard('U1'))&&A.existsOnLayer('In1.Cu')  &&  A.NetClass=='X Y'", "disallow track via")), (one("X Y", "In1.Cu", &["U1"], &["N 1"]), vec![]));
        // a named area, with no layer; several in one bracket; nets let in; a name with a space, and
        // names that are near what KiCad reads as something else and are plain names all the same
        assert_eq!(read(&rule("A.NetClass == 'QUIET' && A.intersectsArea('quiet-off-L2')", "disallow track via")), (named("QUIET", &["quiet-off-L2"], &[]), vec![]));
        assert_eq!(read(&rule("A.NetName != 'FB' && (A.intersectsArea('one') || A.intersectsArea('t w o')) && A.NetClass == 'QUIET'", "disallow via track")), (named("QUIET", &["one", "t w o"], &["FB"]), vec![]));
        for name in ["a", "AB", "A.", "00000000-0000-4000-8000-00000000001", "00000000-0000-4000-8000-0000000000123", "0000000g-0000-4000-8000-000000000012"] {
            assert_eq!(read(&rule(&format!("A.NetClass == 'QUIET' && A.intersectsArea('{}')", name), "disallow track via")), (named("QUIET", &[name], &[]), vec![]), "{}", name);
        }
        // what is not this form is not read
        let not = [
            (ok, "disallow track"),
            (ok, "disallow via"),
            (ok, "disallow track via pad"),
            (ok, "disallow track via zone"),
            ("A.NetClass == 'LOUD' && A.intersectsFrontCourtyard('U1')", "disallow track via"),
            ("A.existsOnLayer('F.Cu') && A.intersectsFrontCourtyard('U1')", "disallow track via"),
            ("A.NetClass == 'LOUD' && A.existsOnLayer('F.Cu')", "disallow track via"),
            ("A.NetClass == 'LOUD' && A.NetClass == 'X' && A.existsOnLayer('F.Cu') && A.intersectsFrontCourtyard('U1')", "disallow track via"),
            ("A.NetClass == 'LOUD' && A.existsOnLayer('F.Cu') && A.existsOnLayer('B.Cu') && A.intersectsFrontCourtyard('U1')", "disallow track via"),
            ("A.NetClass != 'LOUD' && A.existsOnLayer('F.Cu') && A.intersectsFrontCourtyard('U1')", "disallow track via"),
            ("A.NetClass == 'LOUD' && A.existsOnLayer('F.Cu') && A.intersectsBackCourtyard('U1')", "disallow track via"),
            ("A.NetClass == 'LOUD' && A.existsOnLayer('F.Cu') && A.intersectsCourtyard('U1')", "disallow track via"),
            ("A.NetClass == 'LOUD' && A.existsOnLayer('F.Cu') && A.intersectsFrontCourtyard('U*')", "disallow track via"),
            ("A.NetClass == 'LOUD' && A.existsOnLayer('F.Cu') && A.intersectsFrontCourtyard('${Class:X}')", "disallow track via"),
            ("A.NetClass == 'LOUD' && A.existsOnLayer('F.Cu') && A.intersectsFrontCourtyard('lib:part')", "disallow track via"),
            ("A.NetClass == 'LOUD' && A.existsOnLayer('F.Cu') && A.intersectsFrontCourtyard('U1') && B.NetClass == 'Q'", "disallow track via"),
            ("A.NetClass == 'LOUD' && A.existsOnLayer('F.Cu') && A.intersectsFrontCourtyard('U1') && A.intersectsFrontCourtyard('U2')", "disallow track via"),
            ("A.NetClass == 'LOUD' && A.existsOnLayer('F.Cu') && (A.intersectsFrontCourtyard('U1') || A.NetName != 'N')", "disallow track via"),
            // (with no bracket this is KiCad's "the class in U1, or anything in U2")
            ("A.NetClass == 'LOUD' && A.existsOnLayer('F.Cu') && A.intersectsFrontCourtyard('U1') || A.intersectsFrontCourtyard('U2')", "disallow track via"),
            ("A.NetClass == 'LOUD' || A.existsOnLayer('F.Cu') && A.intersectsFrontCourtyard('U1')", "disallow track via"),
            // an area: a layer with it, a courtyard with it (in the bracket or beside it), two terms of
            // areas, no class, another function of an area, an area of the other item
            ("A.NetClass == 'LOUD' && A.existsOnLayer('F.Cu') && A.intersectsArea('x')", "disallow track via"),
            ("A.NetClass == 'LOUD' && A.existsOnLayer('F.Cu') && (A.intersectsFrontCourtyard('U1') || A.intersectsArea('x'))", "disallow track via"),
            ("A.NetClass == 'LOUD' && (A.intersectsFrontCourtyard('U1') || A.intersectsArea('x'))", "disallow track via"),
            ("A.NetClass == 'LOUD' && A.existsOnLayer('F.Cu') && A.intersectsFrontCourtyard('U1') && A.intersectsArea('x')", "disallow track via"),
            ("A.NetClass == 'LOUD' && A.intersectsArea('x') && A.intersectsArea('y')", "disallow track via"),
            ("A.intersectsArea('x')", "disallow track via"),
            ("A.NetClass == 'LOUD' && A.intersectsArea('x') || A.intersectsArea('y')", "disallow track via"),
            ("A.NetClass == 'LOUD' && A.enclosedByArea('x')", "disallow track via"),
            ("A.NetClass == 'LOUD' && A.intersectsKeepout('x')", "disallow track via"),
            ("A.NetClass == 'LOUD' && B.intersectsArea('x')", "disallow track via"),
            ("A.NetClass == 'LOUD' && A.intersectsArea('x')", "disallow track"),
            // a name KiCad reads as something other than a zone's name: a pattern, the rule's own two
            // items, a uuid (36 hex digits and dashes, in either case), no name at all
            ("A.NetClass == 'LOUD' && A.intersectsArea('x*')", "disallow track via"),
            ("A.NetClass == 'LOUD' && A.intersectsArea('?')", "disallow track via"),
            ("A.NetClass == 'LOUD' && A.intersectsArea('A')", "disallow track via"),
            ("A.NetClass == 'LOUD' && A.intersectsArea('B')", "disallow track via"),
            ("A.NetClass == 'LOUD' && A.intersectsArea('00000000-0000-4000-8000-000000000012')", "disallow track via"),
            ("A.NetClass == 'LOUD' && A.intersectsArea('ABCDEFab-cdef-4000-8000-000000000012')", "disallow track via"),
            ("A.NetClass == 'LOUD' && A.intersectsArea('------------------------------------')", "disallow track via"),
            ("A.NetClass == 'LOUD' && A.intersectsArea('')", "disallow track via"),
            ("A.NetClass == 'LOUD' && (A.intersectsArea('x') || A.intersectsArea('A'))", "disallow track via"),
        ];
        for (cond, cons) in not {
            assert_eq!(read(&rule(cond, cons)), (vec![], vec![("under".to_string(), true)]), "{} / {}", cond, cons);
        }
        // nor one with a layer of its own, or with no condition
        assert_eq!(read(&format!("(rule \"under\" (layer \"F.Cu\") (condition \"{}\") (constraint disallow track via))", ok)), (vec![], vec![("under".to_string(), true)]));
        assert_eq!(read("(rule \"under\" (constraint disallow track via))"), (vec![], vec![("under".to_string(), true)]));
        // a rule that is read beside one that is not: each as it is
        assert_eq!(read(&format!("{}\n(rule \"other\" (condition \"A.Type == 'Via'\") (constraint disallow via))", rule(ok, "disallow track via"))), (one("LOUD", "F.Cu", &["U1"], &[]), vec![("other".to_string(), true)]));
    }

    /// A condition that names one of the two things twice is KiCad's rule for a net that is in both
    /// classes, against anything: it is no rule between the two classes. It is not read, and it is a
    /// doubt where it asks more than is kept. Named once each, in either order, the two are a pair.
    #[test]
    fn a_rule_that_names_one_side_twice_is_not_a_pair() {
        let kept = Kept { clearance: 0.15, track: 0.2, via: 0.5, drill: 0.3, annular: 0.1 };
        for (a, b, pair) in [("A", "B", true), ("B", "A", true), ("A", "A", false), ("B", "B", false)] {
            let mut p = Project::defaults();
            p.read_dru(format!("(version 1)\n(rule both (condition \"{}.NetClass == 'HV' && {}.NetClass == 'Power'\") (constraint clearance (min 0.5mm)))\n", a, b)).unwrap();
            let read: Vec<Vec<String>> = p.custom.iter().map(|c| c.classes.clone()).collect();
            let doubts: Vec<(&str, bool)> = p.unread.iter().map(|u| (u.name.as_str(), u.may_ask_more(&kept))).collect();
            if pair {
                assert_eq!((read, doubts), (vec![vec!["HV".to_string(), "Power".to_string()]], vec![]), "{} and {}", a, b);
            } else {
                assert_eq!((read, doubts), (vec![], vec![("both", true)]), "{} and {}", a, b);
            }
        }
    }
}
