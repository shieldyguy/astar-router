//! The last lay: when every net has its way and is drawn, each net's job is lifted and routed once more
//! on the board as it stands, touching nothing, and the new way is kept where it costs less.
//!
//! A net laid in a round was laid round copper that has since moved, and once the clashes are settled
//! nothing searches for it again: it keeps the vias and the side of things it took then. Here it is
//! asked on the finished board, by the search at weight 1 (whatever `--weight` is), and what it
//! lays is measured by its track's length and its vias, each via at `--via`.
//!
//! A job that takes a better way leaves copper behind, and that is room a job asked before it had
//! not. So the jobs are gone through twice: every one is asked, and then every one once more, but
//! for a job since whose asking no way has been kept: on the board as it stood when it was asked
//! the search lays what it laid then. Asked once more, a job keeps its new way only where the track
//! is also no longer: a via saved pays for longer track the first time a job is asked, and not the
//! second.

use super::Router;
use crate::passes::{Pass, Step};

pub const PASS: Pass = Pass {
    name: "last",
    about: "when every net is joined and drawn, each is lifted and routed once more on the board as it stands, touching nothing, the one furthest over its straight way first; its new way is kept where it costs less, and a job is asked once more where a way has been kept since it was asked, its new way then kept only where the track is also no longer",
    step: Step::Late(Router::lay_last),
};

impl Router {
    /// Is job j one the last lay asks? A net's own job with copper this route laid, every pad of it
    /// joined: not a pad's drop or leg, a stated bypass pair or a relief; not copper the board came
    /// with (`stood`, `rest`) nor a locked job; not a net of a pair (laid with its mate) nor a net
    /// with a guide (its way is the guide's: `tear` leaves such a net alone too); and none with a pad
    /// open, which is one the board walls in (`lay_last` asks nothing of a board with a net open for
    /// want of room).
    fn asked_last(&self, j: usize) -> bool {
        let job = &self.jobs[j];
        job.kind.name == super::net::NET.name
            && !job.locked
            && !job.stood
            && job.rest.is_none()
            && !job.objs.is_empty()
            && job.open.is_empty()
            && self.duo_of(job.net).is_none()
            && !self.guided.iter().any(|g| g.net == job.net)
    }

    /// What job j's copper costs (its track, and each via at `--via`) over the straight way between its
    /// net's pads: the shortest tree over the pad centres (`geom::tree`), each stretch of it as long as
    /// a track on 45-degree lines runs it.
    fn over_straight(&self, j: usize) -> f64 {
        let job = &self.jobs[j];
        let at: Vec<(f64, f64)> = self.sc.nets[job.net as usize].pads.iter().map(|&p| (self.sc.pads[p].x, self.sc.pads[p].y)).collect();
        let run = |a: (f64, f64), b: (f64, f64)| {
            let (dx, dy) = ((a.0 - b.0).abs(), (a.1 - b.1).abs());
            dx.max(dy) + (std::f64::consts::SQRT_2 - 1.0) * dx.min(dy)
        };
        job.tracks.iter().map(|t| t.length()).sum::<f64>() + self.cfg.via_mm * job.vias.len() as f64 - crate::geom::tree(&at).iter().map(|&(a, b)| run(at[a], at[b])).sum::<f64>()
    }

    /// The jobs that lean on fill which is gone (`pour_stale`), in the jobs' order. A net's pours are
    /// filled once and the fill answers for every job of the net (`stale_on`): on a board with copper
    /// that stands, each pad a pour joins has a job of its own.
    fn lean_on_gone(&self) -> Vec<usize> {
        let mut fills = std::collections::HashMap::new();
        (0..self.jobs.len())
            .filter(|&j| {
                let net = self.jobs[j].net;
                fills.entry(net).or_insert_with(|| self.pour(net)).as_ref().map_or(false, |pm| self.stale_on(j, pm))
            })
            .collect()
    }

    /// Has copper laid since the pass began parted a pour: does a job lean on fill that is gone, which
    /// did not then (`stale`)? A track across a fill does it, and so do two vias in a neck of one. (A
    /// via that alone would part a pour is no way to a search that touches nothing: `mark_cuts`.)
    fn parts_a_pour(&self, stale: &[usize]) -> bool {
        self.lean_on_gone().iter().any(|j| !stale.contains(j))
    }

    /// Job j lifted, with what leans on it, and all of it routed again touching nothing. The new copper
    /// is kept where the lot costs less, its track and each via at `--via`, and the board is as whole
    /// as it was: no more pads open, every job touched done as before with none open for want of room
    /// (`for_room`) and none in a clash, and no copper the board came with taken up; and, where the
    /// way is asked of the pours (`careful`: the jobs that leaned on fill gone before the pass), no
    /// pour parted (`parts_a_pour`). A job asked again (`again`: the second going of `ask_each`) keeps
    /// its new way only where the lot's track is also no longer: there a via saved does not pay for
    /// track. Then: Some of the track and the vias saved, and the jobs touched. Else everything
    /// touched goes back as it was.
    fn lay_again(&mut self, j: usize, careful: Option<&[usize]>, again: bool) -> Option<(f64, i64, Vec<usize>)> {
        let open = self.open_pads();
        let was = self.keep();
        let mut touched: Vec<usize> = Vec::new();
        self.routed = Some(Vec::new());
        let mut up = self.lift_noting(j, &mut touched);
        up.sort();
        for v in up {
            self.route_job(v);
        }
        self.note_routed(&was, &mut touched);
        let (mut mm, mut vias, mut whole) = (0.0f64, 0i64, self.open_pads() <= open);
        for &k in &touched {
            let (then, job) = (was.of(k), &self.jobs[k]);
            mm += then.0 - job.tracks.iter().map(|t| t.length()).sum::<f64>();
            vias += then.1 as i64 - job.vias.len() as i64;
            whole &= job.done == then.2 && !self.for_room(k) && !self.clashing(k) && !was.stands(k);
        }
        let better = whole && mm + self.cfg.via_mm * vias as f64 > 1e-6 && (!again || mm > -1e-6) && !careful.map_or(false, |stale| self.parts_a_pour(stale));
        if !better {
            self.put_back(was, &touched);
        }
        better.then_some((mm, vias, touched))
    }

    /// The last lay (`PASS`), on a board with no net open for want of room: such a board may be routed
    /// again (`drive::seen`) and is left as it is. Where a job took a better way, every job is then
    /// pulled tight and drawn once more (`redraw`): a track that stepped aside for copper which has
    /// just moved is drawn straight again.
    pub(crate) fn lay_last(&mut self) {
        if self.open_for_room() {
            return;
        }
        let kept = self.stats.last_kept;
        self.lay_each_again();
        if self.stats.last_kept > kept {
            self.redraw(true);
        }
    }

    /// Every job the last lay asks is laid again (`ask_each`), and then the pours are asked once
    /// (`parts_a_pour`). Where the ways kept have parted a pour that was whole, all of them go back
    /// (`was`: the board as the pass found it) and the jobs are asked a second time, each way now asked
    /// of the pours as it is laid: the way that parts one is not kept, and the others are. The search
    /// is at weight 1, with the free sides of the fine-pitch pads open to it (`open_sides`), and it
    /// takes no way through other copper: the clashes are settled when this is called
    /// (`Router::strict`).
    fn lay_each_again(&mut self) {
        debug_assert!(self.strict, "the last lay is called once the clashes are settled, and touches nothing");
        let weight = std::mem::replace(&mut self.cfg.weight, 1.0);
        self.open_sides(true);
        // (the jobs that lean on fill which is gone already: the step after the late passes lays them again)
        let stale: Vec<usize> = self.lean_on_gone();
        let (was, said) = (self.keep(), (self.stats.last_asked, self.stats.last_kept, self.stats.last_again, self.stats.last_again_kept, self.stats.last_mm, self.stats.last_vias));
        let touched = self.ask_each(None);
        if self.parts_a_pour(&stale) {
            self.put_back(was, &touched);
            (self.stats.last_asked, self.stats.last_kept, self.stats.last_again, self.stats.last_again_kept, self.stats.last_mm, self.stats.last_vias) = said;
            self.stats.last_twice = true;
            self.ask_each(Some(&stale));
        }
        self.open_sides(false);
        self.cfg.weight = weight;
    }

    /// The free sides of the pads with fences (`passes::fences`, the sides) are opened or shut. Open,
    /// each is one more node its pad's track may start from or end on, left and met straight across
    /// the side (`Costs::sides`, which the first opening fills: before it nothing knows of a side, and
    /// after it the drawing keeps a track laid across one square, `finish::tight`). They are open while
    /// this pass searches and at no other time: a way out by a pin's side runs where its neighbour's
    /// way out may have to, and only here is a way kept on no board but one as whole as it was.
    fn open_sides(&mut self, open: bool) {
        self.costs.sides_open = open;
        if open && self.costs.in_side.is_empty() {
            self.costs.in_side = vec![0; self.f.cells.len() / 64 + 1];
        }
        for i in 0..self.side_acc.len() {
            let (p, a, ci, out) = self.side_acc[i];
            if open {
                self.acc[p].push(a);
                self.costs.sides.insert(ci, out);
                self.costs.in_side[ci as usize >> 6] |= 1 << (ci & 63);
            } else {
                self.acc[p].retain(|n| (n.x, n.y) != (a.x, a.y));
            }
        }
    }

    /// The jobs the last lay asks (`asked_last`), each laid again on the board as it stands
    /// (`lay_again`), one at a time, the one whose copper costs most over its net's straight way first
    /// (`over_straight`): of two nets that want the same room, the one that has gone further round for
    /// want of it has it. Then they are gone through once more, in that order as it then stands: a job
    /// that takes a better way leaves copper behind, room a job asked before it did not have. A job
    /// since whose asking no way has been kept is not asked again: the board is as it was when it was
    /// asked, and the search would lay what it laid. Asked again, a job keeps its new way only where
    /// the lot's track is also no longer (`lay_again`). Once more and no further: a job that only a
    /// way kept in the second going could help is not asked a third time. A run out of time stops
    /// asking, with the board whole. Gives the jobs whose copper it changed.
    fn ask_each(&mut self, careful: Option<&[usize]>) -> Vec<usize> {
        let mut changed: std::collections::BTreeSet<usize> = std::collections::BTreeSet::new();
        // (the ways kept so far, and how many there were when each job was asked)
        let (mut kept, mut seen) = (0usize, vec![0usize; self.jobs.len()]);
        for again in [false, true] {
            // (to the micrometre: the order does not hang on the last bit of a sum)
            let mut order: Vec<(i64, usize)> = (0..self.jobs.len()).filter(|&j| self.asked_last(j)).map(|j| ((self.over_straight(j) * 1000.0).round() as i64, j)).collect();
            // (a sort that keeps the jobs' own order among equals)
            order.sort_by(|a, b| b.0.cmp(&a.0));
            for (_, j) in order {
                if self.out_of_time() {
                    break;
                }
                if again && seen[j] == kept {
                    continue;
                }
                let better = self.lay_again(j, careful, again);
                let (asked, took) = if again { (&mut self.stats.last_again, &mut self.stats.last_again_kept) } else { (&mut self.stats.last_asked, &mut self.stats.last_kept) };
                *asked += 1;
                if let Some((mm, vias, touched)) = better {
                    kept += 1;
                    *took += 1;
                    self.stats.last_mm += mm;
                    self.stats.last_vias += vias;
                    changed.extend(touched);
                }
                seen[j] = kept;
            }
        }
        changed.into_iter().collect()
    }
}

#[cfg(test)]
mod tests {
    use crate::route::{route, Cfg, Router};
    use crate::scene::Scene;

    fn pad(r: &str, net: &str, x: f64, y: f64) -> String {
        let h = 0.3;
        format!(
            r#"{{"ref": "{r}", "num": "1", "net": "{net}", "at": [{x}, {y}], "fp": [{x}, {y}], "size": [0.6, 0.6], "tht": false, "shape": {{"poly": [[{}, {}], [{}, {}], [{}, {}], [{}, {}]], "r": 0}}}}"#,
            x - h,
            y - h,
            x + h,
            y - h,
            x + h,
            y + h,
            x - h,
            y + h
        )
    }

    /// A board `w` by `h` mm with these nets (name, width), pads and walls: a wall is a strip of F.Cu no
    /// track may stand in (x0, y0, x1, y1). `back`: B.Cu takes tracks and vias too; else the board has
    /// the one layer. `zones`: its pours, as a scene file has them.
    fn scene(w: f64, h: f64, back: bool, nets: &[(&str, f64)], pads: &[String], walls: &[[f64; 4]], zones: &str) -> Scene {
        let nets: Vec<String> = nets.iter().map(|(n, t)| format!(r#"{{"name": "{n}", "width": {t}}}"#)).collect();
        let mut keep: Vec<String> = Vec::new();
        if !back {
            keep.push(format!(r#"{{"layers": ["B.Cu"], "poly": [[0, 0], [{w}, 0], [{w}, {h}], [0, {h}]], "forbid": ["tracks", "vias"]}}"#));
        }
        for [x0, y0, x1, y1] in walls {
            keep.push(format!(r#"{{"layers": ["F.Cu"], "poly": [[{x0}, {y0}], [{x1}, {y0}], [{x1}, {y1}], [{x0}, {y1}]], "forbid": ["tracks", "vias"]}}"#));
        }
        let text = format!(
            r#"{{"version": 2, "units": "mm", "stack": {{"copper": ["F.Cu", "B.Cu"]}},
 "outline": [{{"line": [0, 0, {w}, 0]}}, {{"line": [{w}, 0, {w}, {h}]}}, {{"line": [{w}, {h}, 0, {h}]}}, {{"line": [0, {h}, 0, 0]}}],
 "rules": {{"track": 0.2, "clearance": 0.2, "via": 0.6, "drill": 0.3, "edge": 0.3, "hole_clearance": 0.25}},
 "nets": [{}],
 "pads": [{}],
 "keepouts": [{}],
 "copper": {{"tracks": [], "vias": [], "zones": [{}]}}}}"#,
            nets.join(", "),
            pads.join(", "),
            keep.join(", "),
            zones
        );
        Scene::from_json(&crate::json::parse(&text).unwrap()).unwrap()
    }

    /// A board of one layer, no pour.
    fn board(w: f64, h: f64, nets: &[(&str, f64)], pads: &[String], walls: &[[f64; 4]]) -> Scene {
        scene(w, h, false, nets, pads, walls, "")
    }

    fn file(name: &str) -> Scene {
        let text = std::fs::read_to_string(format!("{}/tests/scenes/{}.json", env!("CARGO_MANIFEST_DIR"), name)).unwrap();
        Scene::from_json(&crate::json::parse(&text).unwrap()).unwrap()
    }

    fn job_of(r: &Router, name: &str) -> usize {
        (0..r.jobs.len()).find(|&j| r.sc.nets[r.jobs[j].net as usize].name == name && r.jobs[j].pad.is_none()).unwrap()
    }

    fn mm(r: &Router, name: &str) -> f64 {
        r.jobs.iter().filter(|j| r.sc.nets[j.net as usize].name == name).flat_map(|j| j.tracks.iter()).map(|t| t.length()).sum()
    }

    /// The copper and what the router keeps about it, to tell a board from itself.
    fn sum(r: &Router) -> impl PartialEq + std::fmt::Debug {
        let copper: Vec<(usize, usize, usize, usize, bool, bool)> = r.jobs.iter().map(|j| (j.objs.len(), j.tracks.len(), j.vias.len(), j.open.len(), j.done, j.stood)).collect();
        let lengths: Vec<i64> = r.jobs.iter().map(|j| (j.tracks.iter().map(|t| t.length()).sum::<f64>() * 1e6).round() as i64).collect();
        let alive = r.f.objs.iter().filter(|o| o.alive).count();
        let cells: u64 = r.f.cells.iter().map(|c| c.dd1 as u64 + c.dd2 as u64).sum();
        let mut owners: Vec<((u16, u16, u16), usize)> = r.via_owner.iter().map(|(k, v)| (*k, *v)).collect();
        owners.sort();
        let mut full: Vec<(u16, usize, usize)> = r.full_at.iter().copied().collect();
        full.sort();
        (copper, lengths, alive, cells, r.net_vias.clone(), r.deps.clone(), owners, full, r.pairs.clone())
    }

    /// 24 by 12 mm. S, the wider, from (12, 2) to (12, 8); W from (2, 6) to (22, 6), its straight way
    /// across S's track.
    fn crossed() -> Scene {
        board(24.0, 12.0, &[("S", 0.4), ("W", 0.2)], &[pad("S1", "S", 12.0, 2.0), pad("S2", "S", 12.0, 8.0), pad("W1", "W", 2.0, 6.0), pad("W2", "W", 22.0, 6.0)], &[])
    }

    /// 30 by 14 mm. A wall at x = 15 from the top edge to y = 11, with a gap at y = 7 that takes one
    /// track of 0.2 mm. S has a pad each side of the wall at the top, and N one each side near the gap.
    /// With them a third net, of this width, with a pad `dx` to each side of the wall at height `y`.
    fn gapped(name: &str, width: f64, dx: f64, y: f64) -> Scene {
        let pads = [pad("S1", "S", 14.4, 1.0), pad("S2", "S", 15.6, 1.0), pad("N1", "N", 13.0, 8.5), pad("N2", "N", 17.0, 8.5), pad("T1", name, 15.0 - dx, y), pad("T2", name, 15.0 + dx, y)];
        board(30.0, 14.0, &[("S", 0.2), ("N", 0.2), (name, width)], &pads, &[[14.8, 0.0, 15.2, 6.75], [14.8, 7.25, 15.2, 11.0]])
    }

    /// 24 by 12 mm, two layers. S from (12, 1.6) down to the bottom edge, and T's track, along the top
    /// edge over S's top pad, shut every way round S on the front: W, from (2, 6) to (22, 6), goes
    /// under S by two vias.
    fn hopped() -> Scene {
        let pads = [pad("S1", "S", 12.0, 1.6), pad("S2", "S", 12.0, 11.3), pad("T1", "T", 9.0, 0.7), pad("T2", "T", 15.0, 0.7), pad("W1", "W", 2.0, 6.0), pad("W2", "W", 22.0, 6.0)];
        scene(24.0, 12.0, true, &[("S", 0.4), ("T", 0.2), ("W", 0.2)], &pads, &[], "")
    }

    /// `crossed`, with a pour of G's on the front between G's two pads, one above W's straight way and
    /// one below it. The pour reaches from x0 to x1: W's second pad stands at x = 22. In a corner away
    /// from all that, a pour of H's joins H's three pads. `more`: in another corner, Y, the wider, from
    /// (6, 0.8) to (6, 3), and X from (3, 2) to (9, 2), its straight way across Y's track.
    fn poured(x0: f64, x1: f64, more: bool) -> Scene {
        let mut pads = vec![pad("S1", "S", 12.0, 2.0), pad("S2", "S", 12.0, 8.0), pad("W1", "W", 2.0, 6.0), pad("W2", "W", 22.0, 6.0), pad("G1", "G", 20.9, 4.6), pad("G2", "G", 20.9, 7.4)];
        pads.extend([pad("H1", "H", 3.5, 10.8), pad("H2", "H", 6.0, 10.8), pad("H3", "H", 8.5, 10.8)]);
        let mut nets = vec![("S", 0.4), ("W", 0.2), ("G", 0.2), ("H", 0.2)];
        if more {
            pads.extend([pad("Y1", "Y", 6.0, 0.8), pad("Y2", "Y", 6.0, 3.0), pad("X1", "X", 3.0, 2.0), pad("X2", "X", 9.0, 2.0)]);
            nets.extend([("Y", 0.4), ("X", 0.2)]);
        }
        let zones = format!(
            r#"{{"net": "G", "layer": "F.Cu", "outline": [[{x0}, 3.9], [{x1}, 3.9], [{x1}, 8.1], [{x0}, 8.1]], "pads": "solid", "min_width": 0.25}}, {{"net": "H", "layer": "F.Cu", "outline": [[2.9, 10.2], [9.1, 10.2], [9.1, 11.4], [2.9, 11.4]], "pads": "solid", "min_width": 0.25}}"#
        );
        scene(24.0, 12.0, false, &nets, &pads, &[], &zones)
    }

    fn cfg() -> Cfg {
        Cfg { radius_mm: 0.0, ..Cfg::default() }
    }

    /// A net laid round copper that has since gone is laid straight; a job with no copper is not asked,
    /// and stays as it was left.
    #[test]
    fn a_net_laid_round_copper_that_has_gone_takes_its_straight_way() {
        let mut r = route(crossed(), &cfg()).unwrap().router;
        let (s, w) = (job_of(&r, "S"), job_of(&r, "W"));
        assert!((mm(&r, "S") - 6.0).abs() < 0.01 && mm(&r, "W") > 21.0, "S is straight and W goes round its end: S {:.2} mm, W {:.2} mm", mm(&r, "S"), mm(&r, "W"));
        assert_eq!(r.lift(s), vec![s]);
        let (asked, kept, again, round, saved) = (r.stats.last_asked, r.stats.last_kept, r.stats.last_again, mm(&r, "W"), r.stats.last_mm);
        r.lay_each_again();
        assert!((mm(&r, "W") - 20.0).abs() < 0.05, "W is laid straight where S stood: {:.2} mm", mm(&r, "W"));
        assert!(r.jobs[w].done && r.jobs[w].open.is_empty() && !r.clashing(w));
        assert_eq!((r.stats.last_asked, r.stats.last_kept), (asked + 1, kept + 1), "W alone is asked, and takes its better way");
        assert_eq!(r.stats.last_again, again, "and W, since whose asking no way has been kept, is not asked again");
        assert!((r.stats.last_mm - saved - (round - mm(&r, "W"))).abs() < 1e-6, "and the track it saved is counted: {:.3} mm", r.stats.last_mm - saved);
        assert!(r.jobs[s].objs.is_empty() && !r.jobs[s].done, "S, lifted, is as it was left");
        assert_eq!(r.cfg.weight, Cfg::default().weight, "the search's weight is as it was");
    }

    /// Where no job has a better way, every job is asked and the board is as it was, to the cell: on
    /// one layer, and on two with vias standing.
    #[test]
    fn where_nothing_gains_the_board_is_as_it_was() {
        for (sc, jobs) in [(crossed(), 2), (hopped(), 3)] {
            let mut r = route(sc, &cfg()).unwrap().router;
            let (before, asked, kept, again) = (format!("{:?}", sum(&r)), r.stats.last_asked, r.stats.last_kept, r.stats.last_again);
            r.lay_last();
            assert_eq!(r.stats.last_asked, asked + jobs, "every net is asked");
            assert_eq!(r.stats.last_kept, kept, "none has a better way");
            assert_eq!(r.stats.last_again, again, "and none is asked again");
            assert_eq!(format!("{:?}", sum(&r)), before);
        }
    }

    /// A run that is out of time asks no job more.
    #[test]
    fn a_run_out_of_time_stops_asking() {
        let mut r = route(crossed(), &cfg()).unwrap().router;
        let s = job_of(&r, "S");
        assert_eq!(r.lift(s), vec![s]);
        let (round, asked) = (mm(&r, "W"), r.stats.last_asked);
        r.cfg.budget_s = 1e-9;
        r.lay_each_again();
        assert_eq!(r.stats.last_asked, asked, "no job is asked");
        assert!((mm(&r, "W") - round).abs() < 1e-9, "W is as it was: {:.2} mm", mm(&r, "W"));
    }

    /// A job that is less than whole when it has been laid again goes back as it was, though its
    /// copper costs less so. S is lifted, so that W has a straight way to take, and W's kind is given a
    /// laying that leaves it short: nothing laid at all; laid, with a pad left open that the board is
    /// said to wall in; laid, with a piece of the board's own copper left loose; laid, in a clash.
    #[test]
    fn a_job_that_comes_back_less_than_whole_goes_back_as_it_was() {
        fn nothing(_: &mut Router, _: usize) {}
        fn pad_open(r: &mut Router, j: usize) {
            Router::route_net(r, j);
            let p = *r.sc.nets[r.jobs[j].net as usize].pads.last().unwrap();
            r.jobs[j].open.push(p);
            r.jobs[j].walled.push(p);
        }
        fn piece_loose(r: &mut Router, j: usize) {
            Router::route_net(r, j);
            r.jobs[j].loose.push((1.0, 1.0));
        }
        fn clash(r: &mut Router, j: usize) {
            Router::route_net(r, j);
            r.pairs.push((j, j));
        }
        let ways: [(&str, fn(&mut Router, usize)); 4] = [("nothing laid", nothing), ("a pad open", pad_open), ("a piece loose", piece_loose), ("a clash", clash)];
        for (what, lay) in ways {
            let mut r = route(crossed(), &cfg()).unwrap().router;
            let (s, w) = (job_of(&r, "S"), job_of(&r, "W"));
            assert_eq!(r.lift(s), vec![s]);
            r.jobs[w].kind = crate::route::job::JobKind { route: lay, ..r.jobs[w].kind };
            let (before, kept) = (format!("{:?}", sum(&r)), r.stats.last_kept);
            r.lay_each_again();
            assert_eq!(r.stats.last_kept, kept, "{}: W is not kept so", what);
            assert!(r.jobs[w].done && !r.jobs[w].objs.is_empty(), "{}: W has its copper", what);
            assert_eq!(format!("{:?}", sum(&r)), before, "{}", what);
        }
    }

    /// The pass is one of the run's: a run that leaves it out (`--skip last`) asks no job.
    #[test]
    fn the_pass_is_left_out_by_name() {
        let with = route(crossed(), &cfg()).unwrap().router;
        let without = route(crossed(), &Cfg { skip: vec!["last".to_string()], ..cfg() }).unwrap().router;
        assert!(with.stats.last_asked > 0 && without.stats.last_asked == 0);
    }

    /// The pass's search is at weight 1, whatever the run's is. A wall stands across W's straight way at
    /// x = 12 from y = 5 to y = 10, and across its top end a wall runs from x = 5 to x = 19, a T: the
    /// way over the top is some 2.5 mm shorter than the way round the stem's end, and leaves the
    /// straight way near the pad it starts from. The run's search, which leans toward the far pad,
    /// lays W round the stem's end; the pass lays it over the top.
    #[test]
    fn the_search_is_at_weight_1_whatever_the_runs_is() {
        let hooked = || board(24.0, 12.0, &[("W", 0.2)], &[pad("W1", "W", 2.0, 6.0), pad("W2", "W", 22.0, 6.0)], &[[11.8, 5.0, 12.2, 10.0], [5.0, 4.8, 19.0, 5.2]]);
        let mut r = route(hooked(), &Cfg { skip: vec!["last".to_string()], ..cfg() }).unwrap().router;
        let round = mm(&r, "W");
        assert!(r.cfg.weight > 1.0 && round > 23.0, "the run lays W round the stem's end: {round:.2} mm");
        let kept = r.stats.last_kept;
        r.lay_each_again();
        assert!(mm(&r, "W") < 21.6 && r.stats.last_kept == kept + 1, "the pass lays it over the top: {:.2} mm for {round:.2}", mm(&r, "W"));
        assert_eq!(r.cfg.weight, Cfg::default().weight, "and the run's weight is as it was");
        let r = route(hooked(), &cfg()).unwrap().router;
        assert!(mm(&r, "W") < 21.6 && r.stats.last_kept == 1, "as a run with the pass in it does: {:.2} mm", mm(&r, "W"));
    }

    /// A board that keeps a net open for want of room may be routed again: the pass asks no job of it.
    /// Here two walls run from S's pads to the board's edges, and W's pads stand at the side edges
    /// with no room behind them: S's track and W's must cross.
    #[test]
    fn a_board_with_a_net_open_for_want_of_room_is_not_asked() {
        let pads = [pad("S1", "S", 12.0, 2.0), pad("S2", "S", 12.0, 8.0), pad("W1", "W", 0.8, 6.0), pad("W2", "W", 23.2, 6.0)];
        let sc = board(24.0, 12.0, &[("S", 0.4), ("W", 0.2)], &pads, &[[11.8, 0.0, 12.2, 1.6], [11.8, 8.4, 12.2, 12.0]]);
        let r = route(sc, &cfg()).unwrap().router;
        assert!(r.open_pads() > 0 && r.open_for_room(), "one of the two is open for want of room: {} pads", r.open_pads());
        assert!(r.jobs.iter().any(|j| j.done && !j.objs.is_empty()), "and the other is whole");
        assert_eq!(r.stats.last_asked, 0, "no job is asked");
    }

    /// `gapped` with O, where O has a third pad that the board walls in: the pass does not ask such a
    /// net. With S gone N takes the gap, and O, round the foot outside where N stood, is pulled tight
    /// to the foot: where a way is kept every job is drawn once more, asked or not.
    #[test]
    fn a_net_that_is_not_asked_is_pulled_tight_where_a_better_way_left_room() {
        let pads = [pad("S1", "S", 14.4, 1.0), pad("S2", "S", 15.6, 1.0), pad("N1", "N", 13.0, 8.5), pad("N2", "N", 17.0, 8.5), pad("T1", "O", 5.0, 6.0), pad("T2", "O", 25.0, 6.0), pad("T3", "O", 27.0, 2.0)];
        let walls = [[14.8, 0.0, 15.2, 6.75], [14.8, 7.25, 15.2, 11.0], [25.6, 0.6, 28.4, 1.0], [25.6, 3.0, 28.4, 3.4], [25.6, 0.6, 26.0, 3.4], [28.0, 0.6, 28.4, 3.4]];
        let mut r = route(board(30.0, 14.0, &[("S", 0.2), ("N", 0.2), ("O", 0.6)], &pads, &walls), &Cfg { slow: vec!["O".to_string()], ..cfg() }).unwrap().router;
        let (s, n, o) = (job_of(&r, "S"), job_of(&r, "N"), job_of(&r, "O"));
        let round = (mm(&r, "N"), mm(&r, "O"));
        assert!(mm(&r, "S") < 14.0 && round.0 > 6.5 && round.1 > 24.0, "S goes through the gap, N and O round the wall's foot: {:.2} mm, {:.2} mm, {:.2} mm", mm(&r, "S"), round.0, round.1);
        assert!(r.jobs[o].open.len() == 1 && !r.open_for_room() && !r.asked_last(o) && r.asked_last(n), "the board walls O's third pad in: O is not asked, and N is");
        assert_eq!(r.lift(s), vec![s]);
        let (kept, again) = (r.stats.last_kept, r.stats.last_again);
        r.lay_last();
        assert!(mm(&r, "N") < 6.0 && (r.stats.last_kept, r.stats.last_again) == (kept + 1, again), "N takes the gap, and no job is asked again: {:.2} mm", mm(&r, "N"));
        assert!(mm(&r, "O") < round.1 - 0.2 && mm(&r, "O") > 24.0, "O is drawn nearer the foot: {:.2} mm for {:.2}", mm(&r, "O"), round.1);
        assert!(r.jobs[n].done && !r.clashing(n) && !r.clashing(o));
    }

    /// S is laid through the gap; N, and F with a pad each side far above the gap, are named to give
    /// way and go round the wall's foot, F the long way. With S gone both have a shorter way through
    /// the gap: F, further over its straight way, is asked first and has it, though N's job stands
    /// before F's.
    #[test]
    fn of_two_nets_that_want_the_same_room_the_one_further_over_its_straight_way_has_it() {
        let mut r = route(gapped("F", 0.2, 3.0, 3.0), &Cfg { slow: vec!["N".to_string(), "F".to_string()], ..cfg() }).unwrap().router;
        let (s, n, f) = (job_of(&r, "S"), job_of(&r, "N"), job_of(&r, "F"));
        assert!(r.open_pads() == 0 && n < f, "all joined, and N's job stands before F's: {} {}", n, f);
        let round = (mm(&r, "N"), mm(&r, "F"));
        assert!(mm(&r, "S") < 14.0 && round.0 > 6.5 && round.1 > 18.0, "S goes through the gap, N and F round the wall's foot: {:.2} mm, {:.2} mm, {:.2} mm", mm(&r, "S"), round.0, round.1);
        assert_eq!(r.lift(s), vec![s]);
        r.lay_each_again();
        assert!(mm(&r, "F") < 12.0, "F goes through the gap: {:.2} mm", mm(&r, "F"));
        assert!(mm(&r, "N") > 6.5 && mm(&r, "N") < round.0 + 0.01, "N stays round the foot: {:.2} mm for {:.2}", mm(&r, "N"), round.0);
        assert!(r.jobs[n].done && r.jobs[f].done && !r.clashing(n) && !r.clashing(f));
    }

    /// What a job's copper costs over its straight way. The straight way is a track's: a net whose
    /// pads lie off the board's axes is no further over it for that (D runs from (3, 3) to (13, 7),
    /// 11.66 mm on 45-degree lines and 10.77 mm as the crow flies). W, round S's end, is over its own
    /// by what the going round costs; and under S by two vias, by what the two vias are priced at.
    #[test]
    fn what_a_jobs_copper_costs_over_its_straight_way() {
        let r = route(board(16.0, 10.0, &[("D", 0.2)], &[pad("D1", "D", 3.0, 3.0), pad("D2", "D", 13.0, 7.0)], &[]), &cfg()).unwrap().router;
        let d = job_of(&r, "D");
        assert!(r.over_straight(d).abs() < 0.3, "D, laid straight, is on its straight way: {:.2} mm over, of {:.2} mm", r.over_straight(d), mm(&r, "D"));
        let r = route(crossed(), &cfg()).unwrap().router;
        let w = job_of(&r, "W");
        assert!((r.over_straight(w) - (mm(&r, "W") - 20.0)).abs() < 1e-6 && r.over_straight(w) > 1.0, "W is over its straight way by its going round: {:.2} mm", r.over_straight(w));
        let r = route(hopped(), &cfg()).unwrap().router;
        let w = job_of(&r, "W");
        assert!(r.jobs[w].vias.len() == 2 && (r.over_straight(w) - 2.0 * r.cfg.via_mm).abs() < 0.3, "W, under S, is over its straight way by its two vias: {:.2} mm", r.over_straight(w));
    }

    /// A via saved counts as the track it is priced at (`--via`). With T gone W has a way round S's top
    /// on the front: longer than the way under S, and kept, for the two vias it saves.
    #[test]
    fn a_via_saved_counts_as_the_track_it_is_priced_at() {
        let mut r = route(hopped(), &cfg()).unwrap().router;
        let (t, w) = (job_of(&r, "T"), job_of(&r, "W"));
        let under = mm(&r, "W");
        assert!(r.open_pads() == 0 && r.jobs[w].vias.len() == 2 && under < 20.5, "W goes under S by two vias: {} vias, {:.2} mm", r.jobs[w].vias.len(), under);
        assert_eq!(r.lift(t), vec![t]);
        let (kept, vias) = (r.stats.last_kept, r.stats.last_vias);
        r.lay_each_again();
        assert!(r.jobs[w].vias.is_empty() && mm(&r, "W") > under + 1.0, "W goes round S's top on the front: {} vias, {:.2} mm for {:.2}", r.jobs[w].vias.len(), mm(&r, "W"), under);
        assert!(mm(&r, "W") - under < 2.0 * r.cfg.via_mm, "and that costs less than the two vias did");
        assert_eq!((r.stats.last_kept, r.stats.last_vias), (kept + 1, vias + 2));
        assert!(r.jobs[w].done && r.jobs[w].open.is_empty() && !r.clashing(w));
        let said = crate::report::plan::lines(&r, "", 0.0, 0.0, true);
        assert!(said.iter().any(|l| l.starts_with("astar: last: 1 of ") && l.ends_with(" mm of track more and 2 vias less")), "the run says the track is longer, and not that it asked twice: {:?}", said);
    }

    /// S is laid through the gap and N round the wall's foot; O, too wide for the gap and named to
    /// give way, goes round the foot outside N. With S gone O is asked first and has no better way;
    /// then N takes the gap. O, asked again, is laid tight to the foot where N stood.
    #[test]
    fn a_net_that_stepped_aside_for_one_that_took_a_better_way_is_pulled_tight() {
        let mut r = route(gapped("O", 0.6, 10.0, 6.0), &Cfg { slow: vec!["O".to_string()], ..cfg() }).unwrap().router;
        let (s, n, o) = (job_of(&r, "S"), job_of(&r, "N"), job_of(&r, "O"));
        let round = (mm(&r, "N"), mm(&r, "O"));
        assert!(r.open_pads() == 0 && mm(&r, "S") < 14.0 && round.0 > 6.5 && round.1 > 24.0, "S goes through the gap, N and O round the wall's foot: {:.2} mm, {:.2} mm, {:.2} mm", mm(&r, "S"), round.0, round.1);
        assert!(r.over_straight(o) > r.over_straight(n), "O is further over its straight way than N: {:.2} mm, {:.2} mm", r.over_straight(o), r.over_straight(n));
        assert_eq!(r.lift(s), vec![s]);
        let kept = r.stats.last_kept;
        r.lay_last();
        assert!(mm(&r, "N") < 6.0 && r.stats.last_kept == kept + 1, "of the two N alone takes a better way when first asked, through the gap: {:.2} mm", mm(&r, "N"));
        assert!(mm(&r, "O") < round.1 - 0.2 && mm(&r, "O") > 24.0, "O is drawn nearer the foot: {:.2} mm for {:.2}", mm(&r, "O"), round.1);
        assert!(r.jobs[n].done && r.jobs[o].done && !r.clashing(n) && !r.clashing(o));
    }

    /// The jobs the pass does not ask, each whole and with copper: the nets of a pair, laid side by
    /// side or not; a pad's drop to its net's pour; a net with a pad the board walls in; a locked job;
    /// a net with a guide; a net whose copper the board came with, whole or what is left of it. And a
    /// net with no copper to lift (the board's own joins its pads).
    #[test]
    fn the_jobs_that_are_not_asked() {
        let r = route(file("pair"), &Cfg::default()).unwrap().router;
        let (p, n) = (job_of(&r, "DP"), job_of(&r, "DM"));
        assert!(r.jobs[p].trunk.is_some() && !r.jobs[p].objs.is_empty() && !r.asked_last(p) && !r.asked_last(n), "a pair laid side by side");
        assert_eq!(r.stats.last_asked, 0);

        let r = route(file("every_field"), &Cfg::default()).unwrap().router;
        let (p, n) = (job_of(&r, "SIG_P"), job_of(&r, "SIG_N"));
        assert!(r.jobs[n].trunk.is_none() && !r.jobs[n].objs.is_empty() && !r.asked_last(p) && !r.asked_last(n), "a pair not laid side by side");
        let drops: Vec<usize> = (0..r.jobs.len()).filter(|&j| r.jobs[j].pad.is_some() && r.jobs[j].done && !r.jobs[j].objs.is_empty()).collect();
        assert!(!drops.is_empty() && drops.iter().all(|&j| !r.asked_last(j)), "the pads' drops: {:?}", drops);
        for name in ["VCC", "AUX", "SIG"] {
            assert!(r.asked_last(job_of(&r, name)), "{} is asked", name);
        }

        let r = route(file("old_touch"), &Cfg::default()).unwrap().router;
        let q = job_of(&r, "Q");
        assert!(r.jobs[q].done && r.jobs[q].open.is_empty() && r.jobs[q].objs.is_empty() && !r.asked_last(q), "a net the board's own copper joins");

        let pads = [pad("A1", "A", 3.0, 3.0), pad("A2", "A", 9.0, 3.0), pad("B1", "B", 3.0, 8.0), pad("B2", "B", 9.0, 8.0), pad("B3", "B", 18.0, 6.0)];
        let ring = [[16.6, 4.6, 19.4, 5.0], [16.6, 7.0, 19.4, 7.4], [16.6, 4.6, 17.0, 7.4], [19.0, 4.6, 19.4, 7.4]];
        let r = route(board(24.0, 12.0, &[("A", 0.2), ("B", 0.2)], &pads, &ring), &cfg()).unwrap().router;
        let (a, b) = (job_of(&r, "A"), job_of(&r, "B"));
        assert!(r.jobs[b].done && !r.jobs[b].objs.is_empty() && r.jobs[b].open.len() == 1 && !r.open_for_room(), "B joins two pads and the board walls the third in");
        assert!(!r.asked_last(b) && r.asked_last(a) && r.stats.last_asked == 1, "B is not asked and A is");

        let mut r = route(crossed(), &cfg()).unwrap().router;
        let w = job_of(&r, "W");
        assert!(r.asked_last(w));
        r.lock_job(w);
        assert!(!r.asked_last(w), "a locked job");

        let guide = crate::route::Guide { net: "W".into(), from: "W1.1".into(), to: "W2.1".into(), through: Vec::new() };
        let r = route(crossed(), &Cfg { guides: vec![guide], ..cfg() }).unwrap().router;
        let (s, w) = (job_of(&r, "S"), job_of(&r, "W"));
        assert!(r.guided.len() == 1 && r.guided[0].laid.is_some() && r.jobs[w].done && !r.jobs[w].objs.is_empty(), "W is laid by its guide");
        assert!(!r.asked_last(w) && r.asked_last(s) && r.stats.last_asked == 1, "a net with a guide is not asked, and S is");

        let mut r = route(stood(), &cfg()).unwrap().router;
        let (s, w) = (job_of(&r, "S"), job_of(&r, "W"));
        assert!(r.jobs[s].stood && !r.jobs[s].objs.is_empty() && !r.asked_last(s) && r.asked_last(w), "copper the board came with, whole");
        assert_eq!(r.stats.last_asked, 1, "W alone was asked");
        // (what is left of such copper, as a net that gave way in part has it: `tear`)
        r.jobs[s].stood = false;
        r.jobs[s].rest = Some(crate::route::tear::Rest { tracks: Vec::new(), vias: Vec::new(), loose: (Vec::new(), Vec::new()), objs: Vec::new(), cut: true });
        assert!(!r.asked_last(s), "what is left of copper the board came with");
    }

    /// 24 by 12 mm. S's two pads stand side by side at (12, 2) and (13.2, 2), and the board comes with
    /// S's track between them: a hairpin down to y = 10 and back, across the straight way of W, from
    /// (2, 6) to (22, 6).
    fn stood() -> Scene {
        use crate::scene::{OldTrack, PathPiece::Line};
        let mut sc = board(24.0, 12.0, &[("S", 0.4), ("W", 0.2)], &[pad("S1", "S", 12.0, 2.0), pad("S2", "S", 13.2, 2.0), pad("W1", "W", 2.0, 6.0), pad("W2", "W", 22.0, 6.0)], &[]);
        let net = sc.nets.iter().position(|n| n.name == "S").unwrap() as u16;
        let track = OldTrack { net, layer: 0, width: 0.4, path: vec![Line([12.0, 2.0, 12.0, 10.0]), Line([12.0, 10.0, 13.2, 10.0]), Line([13.2, 10.0, 13.2, 2.0])], locked: false, drawn: false };
        sc.warm.push((net, None, vec![track], vec![]));
        sc
    }

    /// Copper the board came with is not taken up for another job's better way, though the lot would
    /// cost less. S's hairpin is the board's own, and W goes round it. S is made to lean on W (`deps`),
    /// so that it comes up with W: laid again S is the short track between its pads, and W has its
    /// straight way. The two go back as they were.
    #[test]
    fn copper_the_board_came_with_is_not_taken_up() {
        let mut r = route(stood(), &cfg()).unwrap().router;
        let (s, w) = (job_of(&r, "S"), job_of(&r, "W"));
        let round = mm(&r, "W");
        assert!(r.jobs[s].stood && !r.jobs[s].objs.is_empty() && round > 23.0, "S stands as it came, and W goes round it: {:.2} mm", round);
        r.deps[w].push(s);
        let (before, kept) = (format!("{:?}", sum(&r)), r.stats.last_kept);
        r.lay_each_again();
        assert_eq!(r.stats.last_kept, kept, "the way that takes S up is not kept");
        assert!(r.jobs[s].stood && (mm(&r, "W") - round).abs() < 1e-9, "S stands and W goes round it: {:.2} mm", mm(&r, "W"));
        assert_eq!(format!("{:?}", sum(&r)), before);
        // (the way refused: both up and laid again, the lot costs less than W alone did)
        let up = r.lift(w);
        assert!(up.len() == 2 && up.contains(&s), "S comes up with W");
        r.route_job(s);
        r.route_job(w);
        assert!(r.open_pads() == 0 && mm(&r, "S") + mm(&r, "W") < round - 1.0, "S {:.2} mm and W {:.2} mm for {:.2}", mm(&r, "S"), mm(&r, "W"), round);
    }

    /// A way that parts another net's pour is no better way. G's pour, on the front, joins G's two
    /// pads, one above W's straight way and one below, and ends short of W's second pad: with S gone,
    /// W's straight way cuts the fill in two. It is kept, the pour is found parted, and it goes back;
    /// asked a second time, of the pour, it is not kept. G leans on its fill as before.
    #[test]
    fn a_way_that_parts_another_nets_pour_is_not_kept() {
        let mut r = route(poured(20.2, 21.6, false), &cfg()).unwrap().router;
        let (s, g) = (job_of(&r, "S"), job_of(&r, "G"));
        let round = mm(&r, "W");
        assert!(r.open_pads() == 0 && round > 21.0 && !r.jobs[g].pour_pads.is_empty() && r.jobs[g].tracks.is_empty(), "W goes round S's end, and the pour joins G's pads: W {:.2} mm, G {} tracks", round, r.jobs[g].tracks.len());
        assert!((0..r.jobs.len()).all(|j| !r.pour_stale(j)) && !r.stats.last_twice);
        assert_eq!(r.lift(s), vec![s]);
        let (before, asked, kept, saved) = (format!("{:?}", sum(&r)), r.stats.last_asked, r.stats.last_kept, r.stats.last_mm);
        r.lay_each_again();
        assert!(r.stats.last_twice, "the way kept first parted the pour, and the job was asked a second time");
        assert_eq!((r.stats.last_asked, r.stats.last_kept, r.stats.last_mm), (asked + 1, kept, saved), "W's straight way is not kept, and W is counted once");
        assert!((0..r.jobs.len()).all(|j| !r.pour_stale(j)), "no job leans on fill that is gone");
        assert_eq!(format!("{:?}", sum(&r)), before);
    }

    /// Where one way parts a pour the others are kept. The same board with X and Y in its corner, S
    /// and Y lifted: W's straight way parts G's pour and X's parts nothing. The ways kept first go
    /// back; asked of the pour, W's is not kept and X's is.
    #[test]
    fn where_a_way_parts_a_pour_the_other_ways_are_kept() {
        let mut r = route(poured(20.2, 21.6, true), &cfg()).unwrap().router;
        let (s, x, y) = (job_of(&r, "S"), job_of(&r, "X"), job_of(&r, "Y"));
        let (w_round, x_round) = (mm(&r, "W"), mm(&r, "X"));
        assert!(r.open_pads() == 0 && w_round > 21.0 && x_round > 7.0 && !r.stats.last_twice, "W goes round S's end and X round Y's: W {:.2} mm, X {:.2} mm", w_round, x_round);
        r.lift(s);
        r.lift(y);
        let (asked, kept) = (r.stats.last_asked, r.stats.last_kept);
        r.lay_each_again();
        assert!(r.stats.last_twice, "the ways kept first parted G's pour");
        let said = crate::report::plan::lines(&r, "", 0.0, 0.0, true);
        assert!(said.iter().any(|l| l.starts_with("astar: last: ") && l.ends_with(" (asked twice: the ways kept first parted a pour)")), "the run says it asked twice: {:?}", said);
        assert!((mm(&r, "X") - 6.0).abs() < 0.05 && (mm(&r, "W") - w_round).abs() < 1e-9, "X is laid straight and W goes round as before: X {:.2} mm, W {:.2} mm", mm(&r, "X"), mm(&r, "W"));
        assert_eq!((r.stats.last_asked, r.stats.last_kept), (asked + 2, kept + 1), "W and X are counted once each, and X's way alone is kept");
        assert!(r.jobs[x].done && (0..r.jobs.len()).all(|j| !r.pour_stale(j)), "and no job leans on fill that is gone");
    }

    /// A way across a pour that parts nothing is kept. The same board with the pour reaching round
    /// W's second pad: the fill joins G's pads behind that pad whatever W's track does.
    #[test]
    fn a_way_across_a_pour_that_parts_nothing_is_kept() {
        let mut r = route(poured(20.2, 23.6, false), &cfg()).unwrap().router;
        let (s, w, g, h) = (job_of(&r, "S"), job_of(&r, "W"), job_of(&r, "G"), job_of(&r, "H"));
        assert!(r.open_pads() == 0 && mm(&r, "W") > 21.0 && !r.jobs[g].pour_pads.is_empty() && r.jobs[g].tracks.is_empty(), "W goes round S's end, and the pour joins G's pads: W {:.2} mm", mm(&r, "W"));
        assert!(r.jobs[h].pour_pads.len() > r.jobs[g].pour_pads.len() && r.jobs[h].tracks.is_empty(), "and H's pour its three: each net's jobs are asked of its own fill");
        assert_eq!(r.lift(s), vec![s]);
        let kept = r.stats.last_kept;
        r.lay_each_again();
        assert!((mm(&r, "W") - 20.0).abs() < 0.05 && r.stats.last_kept == kept + 1 && !r.stats.last_twice, "W is laid straight, across the pour, and is asked once: {:.2} mm", mm(&r, "W"));
        assert!(r.jobs[w].tracks.iter().all(|t| t.layer == 0) && (0..r.jobs.len()).all(|j| !r.pour_stale(j)), "and G leans on its fill as before");
    }

    /// A job that leaned on fill which was gone when the pass began is not held against a better way:
    /// the step after the pass lays it again. W is laid straight across G's pour by hand, as a round
    /// lays a track, and G's pads are parted. Then Y is lifted: X, which went round Y's end, takes its
    /// straight way, on the pour's layer, though G still leans on fill that is gone.
    #[test]
    fn a_pour_parted_before_the_pass_is_not_held_against_a_better_way() {
        let mut r = route(poured(20.2, 21.6, true), &cfg()).unwrap().router;
        let (s, w, g, x, y) = (job_of(&r, "S"), job_of(&r, "W"), job_of(&r, "G"), job_of(&r, "X"), job_of(&r, "Y"));
        let round = mm(&r, "X");
        assert!(r.open_pads() == 0 && round > 7.0 && (mm(&r, "Y") - 2.2).abs() < 0.01, "Y is straight and X goes round its end: Y {:.2} mm, X {:.2} mm", mm(&r, "Y"), round);
        r.lift(s);
        r.lift(w);
        r.route_job(w);
        assert!((mm(&r, "W") - 20.0).abs() < 0.05 && r.pour_stale(g), "W goes straight across the pour, and G leans on fill that is gone: W {:.2} mm", mm(&r, "W"));
        assert!(r.parts_a_pour(&[]) && !r.parts_a_pour(&[g]), "a pour is parted, but for the jobs named as leaning on fill that is gone already");
        assert_eq!(r.lean_on_gone(), vec![g], "G alone leans on fill that is gone: H's pour joins H's three pads as before");
        assert_eq!(r.lean_on_gone(), (0..r.jobs.len()).filter(|&j| r.pour_stale(j)).collect::<Vec<_>>(), "one fill for a net says what a fill for each job says");
        assert_eq!(r.lift(y), vec![y]);
        let kept = r.stats.last_kept;
        r.lay_each_again();
        assert!((mm(&r, "X") - 6.0).abs() < 0.05 && r.stats.last_kept == kept + 1 && !r.stats.last_twice, "X is laid straight where Y stood, asked once: {:.2} mm for {:.2}", mm(&r, "X"), round);
        assert!(r.jobs[x].done && !r.clashing(x) && r.pour_stale(g), "and G is left for the step after the pass");
    }

    /// 30 by 16 mm. A wall at x = 15 from the top edge to y = 12.5, with three gaps: at y = 2.2 one that
    /// takes a track of 0.6 mm, and at y = 6 and y = 9 two that are too narrow for one. Four nets have
    /// a pad each side of the wall: V, 0.6 mm, at y = 1.4; W, 0.3 mm, at y = 5; X and S, 0.2 mm, at
    /// y = 8 and y = 9. Far from them, Z's two pads with a wall between them. Each is laid by hand, as
    /// a round lays a net, on the board the ones before it left: S through the gap at y = 9, X through
    /// the one at y = 6 for want of that, W through the one at y = 2.2 for want of that, and V round
    /// the wall's foot.
    fn chained() -> Router {
        let pads = [
            pad("V1", "V", 12.5, 1.4),
            pad("V2", "V", 17.5, 1.4),
            pad("W1", "W", 12.5, 5.0),
            pad("W2", "W", 17.5, 5.0),
            pad("X1", "X", 13.0, 8.0),
            pad("X2", "X", 17.0, 8.0),
            pad("S1", "S", 13.0, 9.0),
            pad("S2", "S", 17.0, 9.0),
            pad("Z1", "Z", 24.0, 3.0),
            pad("Z2", "Z", 28.0, 3.0),
        ];
        let walls = [[14.8, 0.0, 15.2, 1.75], [14.8, 2.65, 15.2, 5.725], [14.8, 6.275, 15.2, 8.75], [14.8, 9.25, 15.2, 12.5], [25.8, 0.0, 26.2, 5.0]];
        let mut r = route(board(30.0, 16.0, &[("S", 0.2), ("X", 0.2), ("W", 0.3), ("V", 0.6), ("Z", 0.2)], &pads, &walls), &cfg()).unwrap().router;
        let jobs = ["S", "X", "W", "V"].map(|n| job_of(&r, n));
        for j in jobs {
            r.lift(j);
        }
        for j in jobs {
            r.route_job(j);
        }
        assert!(r.open_pads() == 0 && (mm(&r, "S") - 4.0).abs() < 0.01, "all joined, S straight through its gap: {:.2} mm", mm(&r, "S"));
        assert!(mm(&r, "X") > 5.4 && mm(&r, "X") < 6.0 && mm(&r, "W") > 7.3 && mm(&r, "W") < 8.1 && mm(&r, "V") > 25.0, "X and W each through the next gap up, V round the foot: {:.2} mm, {:.2} mm, {:.2} mm", mm(&r, "X"), mm(&r, "W"), mm(&r, "V"));
        assert!(mm(&r, "Z") > 5.0, "and Z round its own wall: {:.2} mm", mm(&r, "Z"));
        r
    }

    /// A job asked again takes the way another has left, and no job is asked a third time. With S
    /// gone V, furthest over its straight way, is asked first, then W: each has no better way, for the
    /// gap it wants is taken. Then X takes the gap S left. Gone through once more, V is asked again
    /// and has no better way; W is asked again and takes the gap X left; X and Z are asked again and
    /// have none. V is not asked a third time, for the gap W has now left: a pass that began there
    /// would give it that.
    #[test]
    fn a_job_asked_again_takes_the_way_another_has_left() {
        let mut r = chained();
        let (s, x, w, v, z) = (job_of(&r, "S"), job_of(&r, "X"), job_of(&r, "W"), job_of(&r, "V"), job_of(&r, "Z"));
        let round = (mm(&r, "X"), mm(&r, "W"), mm(&r, "V"), mm(&r, "Z"));
        assert!(r.over_straight(v) > r.over_straight(w) && r.over_straight(w) > r.over_straight(x), "V is further over its straight way than W, and W than X: {:.2} mm, {:.2} mm, {:.2} mm", r.over_straight(v), r.over_straight(w), r.over_straight(x));
        assert_eq!(r.lift(s), vec![s]);
        let was = (r.stats.last_asked, r.stats.last_kept, r.stats.last_again, r.stats.last_again_kept);
        r.lay_each_again();
        assert!(mm(&r, "X") < 5.0, "X takes the gap S left: {:.2} mm for {:.2}", mm(&r, "X"), round.0);
        assert!(mm(&r, "W") < 6.0, "W, asked again, takes the gap X left: {:.2} mm for {:.2}", mm(&r, "W"), round.1);
        assert!((mm(&r, "V") - round.2).abs() < 1e-9 && (mm(&r, "Z") - round.3).abs() < 1e-9, "V and Z are as they were: {:.2} mm, {:.2} mm", mm(&r, "V"), mm(&r, "Z"));
        assert_eq!((r.stats.last_asked, r.stats.last_kept), (was.0 + 4, was.1 + 1), "each of the four is asked, and X takes a better way");
        assert_eq!((r.stats.last_again, r.stats.last_again_kept), (was.2 + 4, was.3 + 1), "each is asked again, and W takes a better way");
        assert!([x, w, v, z].iter().all(|&j| r.jobs[j].done && r.jobs[j].open.is_empty() && !r.clashing(j)));
        let said = crate::report::plan::lines(&r, "", 0.0, 0.0, true);
        assert!(said.iter().any(|l| l.starts_with("astar: last: ") && l.contains(" took a better way, and so did 1 of 4 asked again: ")), "the run says how many were asked again: {:?}", said);
        r.lay_each_again();
        assert!(mm(&r, "V") < 6.0, "a pass that begins here gives V the gap W left: {:.2} mm for {:.2}", mm(&r, "V"), round.2);
    }

    /// 30 by 12 mm, two layers. A wall at x = 15 on the front from edge to edge, with two gaps that
    /// each take one track, at y = 9 and at y = 6, and a wall from side to side below the lower gap.
    /// S has a pad each side of the gap at y = 9, T one each side a millimetre above them, and W one
    /// each side at height `y`. The three are laid one at a time, as a round lays a net, on the board
    /// the ones before left: S through the gap at y = 9, T through the one at y = 6 for want of that,
    /// and W, for want of both, under the wall by two vias.
    fn vaulted(y: f64) -> Router {
        let pads = [pad("W1", "W", 12.5, y), pad("W2", "W", 17.5, y), pad("T1", "T", 13.0, 8.0), pad("T2", "T", 17.0, 8.0), pad("S1", "S", 13.0, 9.0), pad("S2", "S", 17.0, 9.0)];
        let walls = [[14.8, 0.0, 15.2, 5.725], [14.8, 6.275, 15.2, 8.75], [14.8, 9.25, 15.2, 12.0], [0.0, 9.5, 14.8, 9.9], [15.2, 9.5, 30.0, 9.9]];
        let mut r = route(scene(30.0, 12.0, true, &[("S", 0.2), ("T", 0.2), ("W", 0.2)], &pads, &walls, ""), &cfg()).unwrap().router;
        let jobs = ["S", "T", "W"].map(|n| job_of(&r, n));
        for j in jobs {
            r.lift(j);
        }
        for j in jobs {
            r.route_job(j);
        }
        let w = job_of(&r, "W");
        assert!(r.open_pads() == 0 && (mm(&r, "S") - 4.0).abs() < 0.01 && r.jobs[job_of(&r, "T")].vias.is_empty() && mm(&r, "T") > 5.4 && mm(&r, "T") < 6.0, "all joined, S straight through its gap and T through the next one up: {:.2} mm, {:.2} mm", mm(&r, "S"), mm(&r, "T"));
        assert!(r.jobs[w].vias.len() == 2 && mm(&r, "W") < 5.5, "and W under the wall by two vias: {} vias, {:.2} mm", r.jobs[w].vias.len(), mm(&r, "W"));
        r
    }

    /// Asked again, a job keeps its new way only where the track is also no longer; the same way, found
    /// the first time the job is asked, is kept. With T gone W, asked first, has the gap T was in: a
    /// way longer than the one under the wall, and kept for the two vias it saves. With S gone instead
    /// W is asked first and has no better way, for the gap is still T's; then T takes the gap S left.
    /// W, asked again, has the gap T left, the same way as before, and it is not kept: W stays under
    /// the wall. T, since whose asking no way has been kept, is not asked again.
    #[test]
    fn a_job_asked_again_keeps_no_way_that_is_longer() {
        let mut r = vaulted(1.5);
        let (t, w) = (job_of(&r, "T"), job_of(&r, "W"));
        let under = mm(&r, "W");
        assert_eq!(r.lift(t), vec![t]);
        let was = (r.stats.last_kept, r.stats.last_again, r.stats.last_vias);
        r.lay_each_again();
        let through = mm(&r, "W");
        assert!(r.jobs[w].vias.is_empty() && through > under + 1.0 && through - under < 2.0 * r.cfg.via_mm, "asked the first time, W takes the gap T was in, longer and for less than its two vias: {} vias, {:.2} mm for {:.2}", r.jobs[w].vias.len(), through, under);
        assert_eq!((r.stats.last_kept, r.stats.last_again, r.stats.last_vias), (was.0 + 1, was.1, was.2 + 2), "that way is kept, and no job is asked again");

        let mut r = vaulted(1.5);
        let (s, t, w) = (job_of(&r, "S"), job_of(&r, "T"), job_of(&r, "W"));
        let (under, round) = (mm(&r, "W"), mm(&r, "T"));
        assert!(r.over_straight(w) > r.over_straight(t), "W is further over its straight way than T: {:.2} mm, {:.2} mm", r.over_straight(w), r.over_straight(t));
        assert_eq!(r.lift(s), vec![s]);
        let was = (r.stats.last_asked, r.stats.last_kept, r.stats.last_again, r.stats.last_again_kept, r.stats.last_vias);
        r.lay_each_again();
        assert!(mm(&r, "T") < 5.0, "T takes the gap S left: {:.2} mm for {:.2}", mm(&r, "T"), round);
        assert!(r.jobs[w].vias.len() == 2 && (mm(&r, "W") - under).abs() < 1e-9, "W, asked again, does not keep the way through the gap T left ({:.2} mm): {} vias, {:.2} mm for {:.2}", through, r.jobs[w].vias.len(), mm(&r, "W"), under);
        assert_eq!((r.stats.last_asked, r.stats.last_kept), (was.0 + 2, was.1 + 1), "W and T are asked, and T takes a better way");
        assert_eq!((r.stats.last_again, r.stats.last_again_kept, r.stats.last_vias), (was.2 + 1, was.3, was.4), "W alone is asked again, and keeps the way it had");
        assert!([t, w].iter().all(|&j| r.jobs[j].done && r.jobs[j].open.is_empty() && !r.clashing(j)) && r.open_pads() == 0);
        assert_eq!(r.lift(t), vec![t]);
        r.lay_each_again();
        assert!(r.jobs[w].vias.is_empty() && (mm(&r, "W") - through).abs() < 1e-6, "and a pass that begins with the gap free gives W that way: {} vias, {:.2} mm for {:.2}", r.jobs[w].vias.len(), mm(&r, "W"), through);
    }

    /// Asked again, a job keeps a way that saves vias where the track is no longer. W's pads stand on
    /// the line of the gap at y = 6, and W goes under the wall on that line by two vias, the gap being
    /// T's. With S gone W is asked first and has no way on the front; then T takes the gap S left. W,
    /// asked again, has the gap T left: the track it had, to the micrometre, and no via. It is kept.
    #[test]
    fn a_job_asked_again_keeps_a_way_that_is_no_longer_and_saves_vias() {
        let mut r = vaulted(6.0);
        let (s, t, w) = (job_of(&r, "S"), job_of(&r, "T"), job_of(&r, "W"));
        assert!((mm(&r, "W") - 5.0).abs() < 1e-6, "W's track under the wall is as long as its straight way: {:.4} mm", mm(&r, "W"));
        assert_eq!(r.lift(s), vec![s]);
        let was = (r.stats.last_asked, r.stats.last_kept, r.stats.last_again, r.stats.last_again_kept, r.stats.last_vias);
        r.lay_each_again();
        assert!(mm(&r, "T") < 5.0, "T takes the gap S left: {:.2} mm", mm(&r, "T"));
        assert!(r.jobs[w].vias.is_empty() && (mm(&r, "W") - 5.0).abs() < 1e-6, "W, asked again, takes the gap T left, its track no longer: {} vias, {:.4} mm", r.jobs[w].vias.len(), mm(&r, "W"));
        assert_eq!((r.stats.last_asked, r.stats.last_kept), (was.0 + 2, was.1 + 1), "W and T are asked, and T takes a better way");
        assert_eq!((r.stats.last_again, r.stats.last_again_kept, r.stats.last_vias), (was.2 + 2, was.3 + 1, was.4 + 2), "both are asked again, and W takes a better way");
        assert!([t, w].iter().all(|&j| r.jobs[j].done && r.jobs[j].open.is_empty() && !r.clashing(j)) && r.open_pads() == 0);
    }
}
