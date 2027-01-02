//! The map: Palm City's roads seen from above, from Heat's road network
//! ([`frostbite::roads`]), with the player, tonight's or today's race starts, the
//! safehouses, the chasing cops and a waypoint. A minimap at the drive's bottom left,
//! turned with the car; the full map on M or a gamepad's North (Y, triangle), north up,
//! its cursor moved by the arrows, WASD, the d-pad or the left stick, a waypoint set on
//! Enter or South (on the race start, safehouse or road nearest the cursor), cleared on
//! Backspace or West, closed on M, Esc, East or Start. Nothing moves while it is open.
//!
//! nfsh's own drawing over the frame, not Heat's Rime map screens (decided by Claude: DECISIONS "The map from the road network").

use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap};
use std::ops::Range;
use std::sync::Arc;

use frostbite::roads::{LaneKind, Layer, Roads};
use nfsh_render::rime_layout::{Mark as Shown, SCREEN};
use nfsh_render::{Align, Label, Shape};

use crate::drive::Driving;

/// A point seen from above: metres east and north. Heat's east is +x and its north -z, as
/// its own map has them and its freeway signs say (FORMATS "The compass").
pub type Plan = [f32; 2];

pub fn plan(p: [f32; 3]) -> Plan {
    [p[0], -p[2]]
}

/// Metres between the points a road is drawn through.
const STEP: f32 = 12.0;
/// The side of the grid's cells the minimap looks its roads up in, metres.
const CELL: f32 = 256.0;
/// How far the full map's roads may stray from the road, metres: about a pixel.
const COARSE: f32 = 6.0;

/// The roads as lines in plan: every one, for the minimap, by grid cell; and fewer, for
/// the full map, straightened to within [`COARSE`].
pub struct Roadmap {
    lines: Vec<[Plan; 2]>,
    coarse: Vec<[Plan; 2]>,
    cells: HashMap<(i32, i32), Vec<u32>>,
    /// Each line's edge, and how far along its edge the line starts, metres in plan.
    owner: Vec<u32>,
    along: Vec<f32>,
    /// Each edge's lines and its length in plan.
    ways: Vec<(Range<u32>, f32)>,
    /// The roads as a route is found along them: a way is an edge driven one way
    /// (`edge * 2`, forward, or `edge * 2 + 1`, backward), there only where a road lane
    /// of a city road is driven that way; each with the ways its lanes lead on to.
    next: Vec<Option<Vec<u32>>>,
    /// The corners of what they cover, west south and east north.
    pub lo: Plan,
    pub hi: Plan,
}

fn cell(p: Plan) -> (i32, i32) {
    ((p[0] / CELL).floor() as i32, (p[1] / CELL).floor() as i32)
}

fn sub(a: Plan, b: Plan) -> Plan {
    [a[0] - b[0], a[1] - b[1]]
}

fn length(a: Plan) -> f32 {
    a[0].hypot(a[1])
}

/// The point of the line `a` to `b` nearest `p`.
fn nearest_on(p: Plan, [a, b]: [Plan; 2]) -> Plan {
    let ab = sub(b, a);
    let len2 = ab[0] * ab[0] + ab[1] * ab[1];
    let t = if len2 > 0.0 {
        (((p[0] - a[0]) * ab[0] + (p[1] - a[1]) * ab[1]) / len2).clamp(0.0, 1.0)
    } else {
        0.0
    };
    [a[0] + ab[0] * t, a[1] + ab[1] * t]
}

/// `points` kept only where the line through them strays more than `within` from them
/// (Douglas and Peucker's), the ends always.
fn straighten(points: &[Plan], within: f32) -> Vec<Plan> {
    if points.len() < 3 {
        return points.to_vec();
    }
    let mut keep = vec![false; points.len()];
    keep[0] = true;
    keep[points.len() - 1] = true;
    let mut spans = vec![(0, points.len() - 1)];
    while let Some((a, b)) = spans.pop() {
        let line = [points[a], points[b]];
        let far = (a + 1..b)
            .map(|i| (i, length(sub(points[i], nearest_on(points[i], line)))))
            .max_by(|x, y| x.1.total_cmp(&y.1));
        if let Some((i, gap)) = far
            && gap > within
        {
            keep[i] = true;
            spans.extend([(a, i), (i, b)]);
        }
    }
    (points.iter().zip(keep))
        .filter_map(|(p, k)| k.then_some(*p))
        .collect()
}

impl Roadmap {
    /// Each edge of `roads` along its segments' middles, a point every [`STEP`] at most.
    pub fn of(roads: &Roads) -> Self {
        let mut map = Roadmap::empty();
        for edge in &roads.edges {
            let mut points: Vec<Plan> = Vec::new();
            for s in &edge.segments {
                let curve = &s.middle;
                let n = (curve.length / STEP).ceil().clamp(1.0, 256.0) as usize;
                for i in 0..=n {
                    let p = plan(curve.point(curve.t_at(curve.length * i as f32 / n as f32)));
                    let new = (points.last()).is_none_or(|&q| length(sub(p, q)) > 0.01);
                    if p.iter().all(|v| v.is_finite()) && new {
                        points.push(p);
                    }
                }
            }
            map.add(&points);
        }
        map.next = vec![None; roads.edges.len() * 2];
        for (i, e) in roads.edges.iter().enumerate() {
            if e.layer != Layer::Roads {
                continue;
            }
            for (k, lane) in e.lanes.iter().enumerate() {
                if lane.kind != LaneKind::Road {
                    continue;
                }
                let on = (roads.onward(i, k))
                    .filter_map(|l| {
                        let to = &roads.edges[l.to_edge];
                        let lane = &to.lanes[l.to_lane];
                        let road = to.layer == Layer::Roads && lane.kind == LaneKind::Road;
                        road.then_some(l.to_edge as u32 * 2 + u32::from(!lane.forward))
                    })
                    .collect::<Vec<_>>();
                let way = map.next[i * 2 + usize::from(!lane.forward)].get_or_insert_default();
                way.extend(on);
                way.sort_unstable();
                way.dedup();
            }
        }
        // Only where every other way can be reached from, and reaches: the largest part of
        // the network so joined. The rest (stubs, roads whose lanes lead nowhere) would
        // start or end routes that can't be driven.
        let main = largest_joined(&map.next);
        for (w, &keep) in map.next.iter_mut().zip(&main) {
            match w {
                Some(on) if keep => on.retain(|&n| main.get(n as usize) == Some(&true)),
                _ => *w = None,
            }
        }
        map
    }

    fn empty() -> Self {
        Roadmap {
            lines: Vec::new(),
            coarse: Vec::new(),
            cells: HashMap::new(),
            owner: Vec::new(),
            along: Vec::new(),
            ways: Vec::new(),
            next: Vec::new(),
            lo: [f32::INFINITY; 2],
            hi: [f32::NEG_INFINITY; 2],
        }
    }

    /// The next edge's points.
    fn add(&mut self, points: &[Plan]) {
        let (edge, first) = (self.ways.len() as u32, self.lines.len() as u32);
        let mut along = 0.0;
        for w in points.windows(2) {
            let i = self.lines.len() as u32;
            self.lines.push([w[0], w[1]]);
            self.owner.push(edge);
            self.along.push(along);
            along += length(sub(w[1], w[0]));
            let (a, b) = (cell(w[0]), cell(w[1]));
            for x in a.0.min(b.0)..=a.0.max(b.0) {
                for y in a.1.min(b.1)..=a.1.max(b.1) {
                    self.cells.entry((x, y)).or_default().push(i);
                }
            }
        }
        for p in points {
            self.lo = [self.lo[0].min(p[0]), self.lo[1].min(p[1])];
            self.hi = [self.hi[0].max(p[0]), self.hi[1].max(p[1])];
        }
        self.ways.push((first..self.lines.len() as u32, along));
        let fewer = straighten(points, COARSE);
        self.coarse.extend(fewer.windows(2).map(|w| [w[0], w[1]]));
    }

    /// Whether a route may take some way along `edge`.
    fn routable(&self, edge: usize) -> bool {
        (self.next.get(edge * 2..edge * 2 + 2)).is_some_and(|n| n.iter().any(Option::is_some))
    }

    /// The point on a road a route may take nearest `at`, within `radius` metres: its
    /// edge, how far along it, and where.
    fn snap_way(&self, at: Plan, radius: f32) -> Option<(usize, f32, Plan)> {
        (self.near_ids(at, radius).into_iter())
            .map(|i| i as usize)
            .filter(|&i| self.routable(self.owner[i] as usize))
            .map(|i| {
                let p = nearest_on(at, self.lines[i]);
                let s = self.along[i] + length(sub(p, self.lines[i][0]));
                ((self.owner[i] as usize, s, p), length(sub(p, at)))
            })
            .filter(|&(_, d)| d <= radius)
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(w, _)| w)
    }

    /// The points of `edge` from `from` to `to` metres along it (`from` above `to` going
    /// backward), both ends included.
    fn piece(&self, edge: usize, from: f32, to: f32) -> Vec<Plan> {
        let (lines, len) = self.ways[edge].clone();
        if lines.is_empty() {
            return Vec::new();
        }
        let (lo, hi) = (from.min(to).clamp(0.0, len), from.max(to).clamp(0.0, len));
        let at = |i: u32| self.along[i as usize];
        let point = |s: f32| {
            let i = (lines.clone())
                .rfind(|&i| at(i) <= s)
                .unwrap_or(lines.start);
            let [a, b] = self.lines[i as usize];
            let seg = length(sub(b, a));
            let t = if seg > 0.0 {
                ((s - at(i)) / seg).clamp(0.0, 1.0)
            } else {
                0.0
            };
            [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t]
        };
        let mut out = vec![point(lo)];
        out.extend(
            (lines.clone())
                .filter(|&i| at(i) > lo && at(i) < hi)
                .map(|i| self.lines[i as usize][0]),
        );
        out.push(point(hi));
        if from > to {
            out.reverse();
        }
        out
    }

    /// The shortest way along the roads from `from` to `to` (each within [`ROUTE_SNAP`]
    /// of a road a route may take), driving each lane only the way Heat's network drives
    /// it and on only where its lanes lead (from any of an edge's lanes driven that way:
    /// a car changes lanes along an edge): the points to drive through, `to` last; none
    /// if either is off the roads or no way leads there.
    pub fn route(&self, from: Plan, to: Plan) -> Option<Vec<Plan>> {
        let (start, s0, p0) = self.snap_way(from, ROUTE_SNAP)?;
        let (goal, s1, p1) = self.snap_way(to, ROUTE_SNAP)?;
        let len = |e: usize| self.ways[e].1;
        let valid = |w: usize| self.next.get(w).is_some_and(Option::is_some);
        // Where each way is left, the metres driven by then, and the way before it
        // (`u32::MAX` for the start's).
        let mut cost = vec![f32::INFINITY; self.next.len()];
        let mut before = vec![u32::MAX; self.next.len()];
        let mut heap = BinaryHeap::new();
        // The best way to the end: its metres, and the way before the goal's edge
        // (none along the start's own edge).
        let mut best: Option<(f32, Option<(usize, usize)>)> = None;
        for back in [false, true] {
            let w = start * 2 + usize::from(back);
            if !valid(w) {
                continue;
            }
            cost[w] = if back { s0 } else { len(start) - s0 };
            heap.push(Reverse((Ordered(cost[w]), w)));
            let ahead = if back { s0 - s1 } else { s1 - s0 };
            if start == goal && ahead >= 0.0 && best.is_none_or(|b| ahead < b.0) {
                best = Some((ahead, None));
            }
        }
        while let Some(Reverse((Ordered(c), w))) = heap.pop() {
            if c > cost[w] {
                continue;
            }
            if best.is_some_and(|b| c >= b.0) {
                break;
            }
            for &n in self.next[w].iter().flatten() {
                let n = n as usize;
                if !valid(n) {
                    continue;
                }
                let e = n / 2;
                if e == goal {
                    let into = if n % 2 == 1 { len(e) - s1 } else { s1 };
                    if best.is_none_or(|b| c + into < b.0) {
                        best = Some((c + into, Some((w, n))));
                    }
                }
                let through = c + len(e);
                if through < cost[n] {
                    cost[n] = through;
                    before[n] = w as u32;
                    heap.push(Reverse((Ordered(through), n)));
                }
            }
        }
        let (_, end) = best?;
        let mut out = vec![p0];
        match end {
            None => out.extend(self.piece(start, s0, s1)),
            Some((last, into)) => {
                // The ways back to the start, then forward.
                let mut chain = vec![last];
                while let Some(&w) = chain.last()
                    && before[w] != u32::MAX
                {
                    chain.push(before[w] as usize);
                    if chain.len() > self.next.len() {
                        return None;
                    }
                }
                chain.reverse();
                if chain[0] / 2 != start {
                    return None;
                }
                let ends = |w: usize| {
                    if w % 2 == 1 {
                        (len(w / 2), 0.0)
                    } else {
                        (0.0, len(w / 2))
                    }
                };
                for (k, &w) in chain.iter().enumerate() {
                    let (a, b) = ends(w);
                    out.extend(self.piece(w / 2, if k == 0 { s0 } else { a }, b));
                }
                out.extend(self.piece(goal, ends(into).0, s1));
            }
        }
        out.push(p1);
        out.push(to);
        out.dedup_by(|a, b| length(sub(*a, *b)) < 0.01);
        Some(out)
    }

    /// The lines within `radius` metres of `at`, near enough: those in the cells the
    /// square round it touches, each once.
    pub fn near(&self, at: Plan, radius: f32) -> impl Iterator<Item = [Plan; 2]> + '_ {
        (self.near_ids(at, radius).into_iter()).map(|i| self.lines[i as usize])
    }

    fn near_ids(&self, at: Plan, radius: f32) -> Vec<u32> {
        let (a, b) = (
            cell([at[0] - radius, at[1] - radius]),
            cell([at[0] + radius, at[1] + radius]),
        );
        let mut ids: Vec<u32> = (a.0..=b.0)
            .flat_map(|x| (a.1..=b.1).map(move |y| (x, y)))
            .filter_map(|c| self.cells.get(&c))
            .flatten()
            .copied()
            .collect();
        ids.sort_unstable();
        ids.dedup();
        ids
    }

    /// The point on a road nearest `at`, if one is within `radius` metres.
    pub fn snap(&self, at: Plan, radius: f32) -> Option<Plan> {
        (self.near(at, radius))
            .map(|l| nearest_on(at, l))
            .map(|p| (p, length(sub(p, at))))
            .filter(|&(_, d)| d <= radius)
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(p, _)| p)
    }

    pub fn lines(&self) -> usize {
        self.lines.len()
    }
}

/// Which of the graph `next`'s nodes (`None` for none there) are in its largest strongly
/// connected part (Kosaraju's: an order by finishing on the graph, then reach on the
/// reversed one), without recursion.
fn largest_joined(next: &[Option<Vec<u32>>]) -> Vec<bool> {
    let n = next.len();
    let on = |w: usize| {
        next[w]
            .iter()
            .flatten()
            .map(|&v| v as usize)
            .filter(|&v| v < n && next[v].is_some())
    };
    let mut order = Vec::with_capacity(n);
    let mut seen = vec![false; n];
    for root in 0..n {
        if seen[root] || next[root].is_none() {
            continue;
        }
        seen[root] = true;
        let mut stack = vec![(root, on(root).collect::<Vec<_>>())];
        while let Some((w, rest)) = stack.last_mut() {
            if let Some(v) = rest.pop() {
                if !seen[v] {
                    seen[v] = true;
                    stack.push((v, on(v).collect()));
                }
            } else {
                order.push(*w);
                stack.pop();
            }
        }
    }
    let mut back = vec![Vec::new(); n];
    for w in 0..n {
        for v in on(w) {
            back[v].push(w);
        }
    }
    let mut part = vec![u32::MAX; n];
    let mut sizes = Vec::new();
    for &root in order.iter().rev() {
        if part[root] != u32::MAX {
            continue;
        }
        let id = sizes.len() as u32;
        let (mut size, mut todo) = (0, vec![root]);
        part[root] = id;
        while let Some(w) = todo.pop() {
            size += 1;
            for &v in &back[w] {
                if part[v] == u32::MAX {
                    part[v] = id;
                    todo.push(v);
                }
            }
        }
        sizes.push(size);
    }
    let largest = (0..sizes.len()).max_by_key(|&i| sizes[i]).map(|i| i as u32);
    part.iter().map(|&p| Some(p) == largest).collect()
}

/// How far from a road a route may start or end, metres.
const ROUTE_SNAP: f32 = 300.0;

/// A length the heap orders (never NaN: lengths in plan are finite).
#[derive(Debug, Clone, Copy, PartialEq)]
struct Ordered(f32);

impl Eq for Ordered {}

impl PartialOrd for Ordered {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Ordered {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.0.total_cmp(&other.0)
    }
}

/// How plan is drawn: the point at `centre` drawn at the screen's `at`, turned by
/// `turn` radians (counter-clockwise), `scale` pixels a metre; screen y runs down.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct View {
    pub centre: Plan,
    pub turn: f32,
    pub scale: f32,
    pub at: [f32; 2],
}

impl View {
    pub fn screen(&self, p: Plan) -> [f32; 2] {
        let d = sub(p, self.centre);
        let (s, c) = self.turn.sin_cos();
        let (u, v) = (d[0] * c - d[1] * s, d[0] * s + d[1] * c);
        [self.at[0] + u * self.scale, self.at[1] - v * self.scale]
    }

    /// The minimap's: centred on a car with `heading` (degrees, as
    /// [`crate::drive::Car::heading`]), its way ahead up.
    pub fn ahead(centre: Plan, heading: f32, scale: f32, at: [f32; 2]) -> Self {
        View {
            centre,
            // A heading of 0 faces +z, south.
            turn: std::f32::consts::PI - heading.to_radians(),
            scale,
            at,
        }
    }
}

/// What the map marks: a race's start, a safehouse, a chasing cop.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mark {
    Race,
    Safehouse,
    Cop,
}

impl Mark {
    fn colour(self) -> [f32; 4] {
        match self {
            Mark::Race => [0.25, 0.45, 1.0, 1.0],
            Mark::Safehouse => [0.2, 0.85, 0.3, 1.0],
            Mark::Cop => [1.0, 0.1, 0.1, 1.0],
        }
    }
}

/// A place marked: where, what, and its name (the race's, the safehouse's district).
#[derive(Debug, Clone, PartialEq)]
pub struct Place {
    pub at: Plan,
    pub mark: Mark,
    pub name: String,
}

/// The map's state in a drive: its roads, whether the full map is open and its cursor,
/// and the waypoint.
pub struct Map {
    pub roads: Arc<Roadmap>,
    pub open: bool,
    pub cursor: Plan,
    pub waypoint: Option<Plan>,
    /// The way along the roads to the waypoint, from about where the car is.
    pub route: Option<Vec<Plan>>,
    /// The waypoint it was found for, and the seconds since.
    routed: Option<(Plan, f32)>,
}

/// What the full map's keys and buttons do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Do {
    /// Opens it at the waypoint, else the player; closes it.
    Toggle,
    /// Sets the waypoint at the cursor.
    Set,
    Clear,
    Close,
}

/// How far the car may stray from its route before it is found again, metres, and how
/// often at most, seconds.
const OFF_ROUTE: f32 = 40.0;
const REROUTE_EVERY: f32 = 1.0;

/// The line of `route` nearest `p`: its first point's index, the nearest point on it,
/// and how far that is.
fn nearest_along(route: &[Plan], p: Plan) -> Option<(usize, Plan, f32)> {
    (route.windows(2).enumerate())
        .map(|(i, w)| {
            let q = nearest_on(p, [w[0], w[1]]);
            (i, q, length(sub(q, p)))
        })
        .min_by(|a, b| a.2.total_cmp(&b.2))
}

/// On the full map, how near the cursor a place or road is picked, pixels.
const PICK_PX: f32 = 18.0;
/// How fast the cursor goes, in screen heights a second.
const CURSOR_SPEED: f32 = 0.6;

impl Map {
    pub fn new(roads: Arc<Roadmap>) -> Self {
        Map {
            roads,
            open: false,
            cursor: [0.0; 2],
            waypoint: None,
            route: None,
            routed: None,
        }
    }

    /// Keeps the route to the waypoint with the car at `player`, `dt` seconds on: found
    /// again for a new waypoint, or when the car is over [`OFF_ROUTE`] from it (at most
    /// once every [`REROUTE_EVERY`]); else what is behind the car is dropped.
    pub fn follow(&mut self, player: Plan, dt: f32) {
        let Some(wp) = self.waypoint else {
            (self.route, self.routed) = (None, None);
            return;
        };
        let dt = if dt.is_finite() { dt.max(0.0) } else { 0.0 };
        let same = match &mut self.routed {
            Some((at, since)) if *at == wp => {
                *since += dt;
                Some(*since)
            }
            _ => None,
        };
        if let (Some(_), Some(route)) = (same, &mut self.route)
            && let Some((i, p, gap)) = nearest_along(route, player)
            && gap <= OFF_ROUTE
        {
            route.drain(..i);
            route[0] = p;
            return;
        }
        if same.is_some_and(|since| since < REROUTE_EVERY) {
            return;
        }
        self.route = self.roads.route(player, wp);
        self.routed = Some((wp, 0.0));
    }

    /// Metres to the waypoint: along the route when there is one, else straight.
    pub fn to_go(&self, player: Plan) -> Option<f32> {
        let wp = self.waypoint?;
        Some(match &self.route {
            Some(r) => {
                let along: f32 = r.windows(2).map(|w| length(sub(w[1], w[0]))).sum();
                along + length(sub(r[0], player))
            }
            None => length(sub(wp, player)),
        })
    }

    /// The full map over a frame `w` by `h`: north up, all the roads in it, the cursor
    /// at the middle.
    pub fn view(&self, w: f32, h: f32) -> View {
        let span = sub(self.roads.hi, self.roads.lo);
        let room = [w * 0.9, h * 0.8];
        let scale = (room[0] / span[0].max(1.0)).min(room[1] / span[1].max(1.0));
        let middle = [
            (self.roads.lo[0] + self.roads.hi[0]) / 2.0,
            (self.roads.lo[1] + self.roads.hi[1]) / 2.0,
        ];
        let scale = if scale.is_finite() && scale > 0.0 {
            scale
        } else {
            0.1
        };
        View {
            centre: middle,
            turn: 0.0,
            scale,
            at: [w / 2.0, h / 2.0],
        }
    }

    /// Does `what`, with the player at `player`, among `places`, over a frame `w` by `h`.
    pub fn act(&mut self, what: Do, player: Plan, places: &[Place], w: f32, h: f32) {
        match what {
            Do::Toggle if self.open => self.open = false,
            Do::Toggle => {
                self.open = true;
                self.cursor = self.waypoint.unwrap_or(player);
            }
            Do::Close => self.open = false,
            Do::Clear => self.waypoint = None,
            Do::Set => self.waypoint = Some(self.pick(places, w, h)),
        }
    }

    /// Where a waypoint set now goes: the place nearest the cursor within [`PICK_PX`],
    /// else the road, else the cursor itself.
    pub fn pick(&self, places: &[Place], w: f32, h: f32) -> Plan {
        let reach = PICK_PX / self.view(w, h).scale;
        let gap = |p: &Place| length(sub(p.at, self.cursor));
        (places.iter())
            .filter(|p| p.mark != Mark::Cop && gap(p) <= reach)
            .min_by(|a, b| gap(a).total_cmp(&gap(b)))
            .map(|p| p.at)
            .or_else(|| self.roads.snap(self.cursor, reach))
            .unwrap_or(self.cursor)
    }

    /// Moves the cursor along `way` (east, north; each -1 to 1) for `dt` seconds, over a
    /// frame `h` high, kept within the roads' bounds.
    pub fn steer(&mut self, way: [f32; 2], dt: f32, w: f32, h: f32) {
        let metres = CURSOR_SPEED * h / self.view(w, h).scale * dt.clamp(0.0, 0.1);
        for k in 0..2 {
            let step = way[k].clamp(-1.0, 1.0) * metres;
            if step.is_finite() {
                self.cursor[k] = (self.cursor[k] + step).clamp(self.roads.lo[k], self.roads.hi[k]);
            }
        }
    }
}

const ROAD: [f32; 4] = [0.75, 0.75, 0.78, 0.9];
const WAYPOINT: [f32; 4] = [1.0, 0.8, 0.1, 1.0];
const ROUTE: [f32; 4] = [1.0, 0.8, 0.1, 0.85];
const PLAYER: [f32; 4] = [1.0, 1.0, 1.0, 1.0];
const BACK: [f32; 4] = [0.0, 0.0, 0.0, 0.6];

/// A square mark `size` pixels wide at `at`, outlined in black, cut to `clip`.
fn dot(out: &mut Vec<Shape>, at: [f32; 2], size: f32, colour: [f32; 4], clip: Option<[f32; 4]>) {
    for (width, colour) in [(size + 2.0, [0.0, 0.0, 0.0, 0.9]), (size, colour)] {
        out.push(Shape {
            from: at,
            to: at,
            width,
            colour,
            clip,
        });
    }
}

/// The player as an arrow at `at` pointing along `ahead` (a unit screen direction).
fn arrow(out: &mut Vec<Shape>, at: [f32; 2], ahead: [f32; 2], size: f32, clip: Option<[f32; 4]>) {
    let across = [-ahead[1], ahead[0]];
    let tip = [at[0] + ahead[0] * size, at[1] + ahead[1] * size];
    let back = |side: f32| {
        [
            at[0] - ahead[0] * size * 0.6 + across[0] * side * size * 0.7,
            at[1] - ahead[1] * size * 0.6 + across[1] * side * size * 0.7,
        ]
    };
    for (width, colour) in [(size * 0.45, [0.0, 0.0, 0.0, 0.9]), (size * 0.3, PLAYER)] {
        for side in [-1.0, 1.0] {
            out.push(Shape {
                from: tip,
                to: back(side),
                width,
                colour,
                clip,
            });
        }
    }
}

/// `p` brought within `inner` (left top, right bottom) along the line from its middle.
fn inside(p: [f32; 2], inner: [f32; 4]) -> [f32; 2] {
    let c = [(inner[0] + inner[2]) / 2.0, (inner[1] + inner[3]) / 2.0];
    let half = [(inner[2] - inner[0]) / 2.0, (inner[3] - inner[1]) / 2.0];
    let d = sub(p, c);
    let over = (d[0].abs() / half[0].max(1e-3)).max(d[1].abs() / half[1].max(1e-3));
    if over <= 1.0 || !over.is_finite() {
        p
    } else {
        [c[0] + d[0] / over, c[1] + d[1] / over]
    }
}

impl Driving {
    /// The places the map marks: the races a free drive meets now (the night's by
    /// night), the safehouses and the chasing cops.
    pub fn places(&self) -> Vec<Place> {
        let mut out = Vec::new();
        if let Some(e) = &self.events {
            out.extend(e.starts().map(|r| Place {
                at: plan(r.start),
                mark: Mark::Race,
                name: r.title.clone(),
            }));
            out.extend(e.safehouses.iter().map(|s| Place {
                at: plan(s.at.trans),
                mark: Mark::Safehouse,
                name: s.district.clone(),
            }));
        }
        if let Some(c) = &self.cops {
            out.extend(c.cars.iter().take(c.chasing).map(|(_, d)| Place {
                at: plan(d.car.position),
                mark: Mark::Cop,
                name: "POLICE".into(),
            }));
        }
        out
    }

    /// Whether the full map is open: the drive is held under it.
    pub fn map_open(&self) -> bool {
        self.map.as_ref().is_some_and(|m| m.open)
    }

    /// Does `what` on the map, over a frame `w` by `h`; the map opens only on the road,
    /// not in a garage or a menu.
    pub fn map_act(&mut self, what: Do, w: f32, h: f32) {
        let free = self.garage.is_none() && self.menu.is_none();
        let places = self.places();
        let player = plan(self.car.position);
        if let Some(m) = &mut self.map
            && (free || m.open)
        {
            m.act(what, player, &places, w, h);
        }
    }

    /// The map's shapes and labels over a frame `w` by `h`: the full map's when open, else
    /// how far the waypoint is, over Heat's minimap; none without roads.
    pub fn map_overlay(&self, w: f32, h: f32) -> (Vec<Shape>, Vec<Label>) {
        let Some(m) = &self.map else {
            return (Vec::new(), Vec::new());
        };
        let player = plan(self.car.position);
        if m.open {
            return full(m, &self.places(), player, self.car.heading, w, h);
        }
        let to_go = m.to_go(player).map(|metres| to_go(metres, w, h));
        (Vec::new(), to_go.into_iter().collect())
    }

    /// What Heat's minimap shows of the drive, by `night` or by day.
    pub fn around(&self, night: bool) -> Around {
        let [x, _, z] = self.car.position;
        let world = |[x, y]: Plan| [x, -y];
        let map = self.map.as_ref();
        let route = map.and_then(|m| m.route.as_ref());
        let mut marks: Vec<Shown> = (self.places().iter())
            .flat_map(|p| spot(world(p.at), ICON, p.mark.colour(), false))
            .collect();
        if let Some(wp) = map.and_then(|m| m.waypoint) {
            marks.extend(spot(world(wp), ICON * 1.2, WAYPOINT, true));
        }
        marks.extend(arrowhead([x, z]));
        Around {
            at: [x, z],
            heading: self.car.heading,
            speed: self.car.speed.hypot(self.car.slide),
            night,
            route: route.map_or(Vec::new(), |r| {
                straighten(r, 1.0).into_iter().map(world).collect()
            }),
            marks,
        }
    }
}

/// What a minimap shows round the car, in the world's x and z.
#[derive(Debug, Clone, PartialEq)]
pub struct Around {
    pub at: [f32; 2],
    /// As [`crate::drive::Car::heading`].
    pub heading: f32,
    /// In m/s.
    pub speed: f32,
    pub night: bool,
    pub route: Vec<[f32; 2]>,
    pub marks: Vec<Shown>,
}

/// A mark's side on the minimap, as a share of it.
const ICON: f32 = 0.06;
/// How wide its black outline is.
const OUTLINE: f32 = 0.006;
const BLACK: [f32; 4] = [0.0, 0.0, 0.0, 0.9];

/// A square mark of side `size` at `at` on the minimap, outlined in black.
fn spot(at: [f32; 2], size: f32, color: [f32; 4], kept: bool) -> [Shown; 2] {
    [(size / 2.0 + OUTLINE, BLACK), (size / 2.0, color)].map(|(h, color)| Shown {
        at,
        corners: [[-h, -h], [h, -h], [h, h], [-h, h]],
        color,
        kept,
    })
}

/// The player at `at` on the minimap: an arrowhead up, outlined in black.
fn arrowhead(at: [f32; 2]) -> [Shown; 4] {
    let half = |side: f32, by: f32, color| {
        // Its tip, its tail's end, and the notch between its two halves.
        let [tip, tail, notch] = [
            [0.0, -ICON - by],
            [side * (0.045 + by), 0.04 + by],
            [0.0, 0.02],
        ];
        let inner = [0.0, notch[1] + by];
        let edge = [(tip[0] + tail[0]) / 2.0, (tip[1] + tail[1]) / 2.0];
        Shown {
            at,
            corners: [tip, edge, tail, inner],
            color,
            kept: true,
        }
    };
    [
        half(-1.0, OUTLINE, BLACK),
        half(1.0, OUTLINE, BLACK),
        half(-1.0, 0.0, PLAYER),
        half(1.0, 0.0, PLAYER),
    ]
}

/// How far the waypoint is, over the minimap on a frame `w` by `h`.
fn to_go(metres: f32, w: f32, h: f32) -> Label {
    // As Heat's screens are scaled, from the frame's middle.
    let scale = (w / SCREEN[0]).min(h / SCREEN[1]);
    let at = |[x, y]: [f32; 2]| {
        [
            w / 2.0 + (x - SCREEN[0] / 2.0) * scale,
            h / 2.0 + (y - SCREEN[1] / 2.0) * scale,
        ]
    };
    Label {
        text: distance(metres),
        at: at([96.0, 650.0]),
        size: 30.0 * scale,
        align: Align::Left,
    }
}

/// `metres` as Heat's HUD gives a distance: miles to a tenth, feet under a tenth.
fn distance(metres: f32) -> String {
    let miles = metres / 1609.344;
    if miles >= 0.1 {
        format!("{miles:.1} MI")
    } else {
        format!("{:.0} FT", (metres / 0.3048 / 10.0).round() * 10.0)
    }
}

fn full(
    m: &Map,
    places: &[Place],
    player: Plan,
    heading: f32,
    w: f32,
    h: f32,
) -> (Vec<Shape>, Vec<Label>) {
    let view = m.view(w, h);
    let mut out = vec![Shape {
        from: [0.0, 0.0],
        to: [w, h],
        width: 0.0,
        colour: [0.02, 0.03, 0.05, 1.0],
        clip: None,
    }];
    let width = (h * 0.002).max(1.0);
    out.extend(m.roads.coarse.iter().map(|&[a, b]| Shape {
        from: view.screen(a),
        to: view.screen(b),
        width,
        colour: ROAD,
        clip: None,
    }));
    if let Some(route) = &m.route {
        let fewer = straighten(route, COARSE);
        out.extend(fewer.windows(2).map(|w| Shape {
            from: view.screen(w[0]),
            to: view.screen(w[1]),
            width: width * 2.5,
            colour: ROUTE,
            clip: None,
        }));
    }
    let icon = h * 0.014;
    for p in places {
        dot(&mut out, view.screen(p.at), icon, p.mark.colour(), None);
    }
    if let Some(wp) = m.waypoint {
        dot(&mut out, view.screen(wp), icon * 1.3, WAYPOINT, None);
    }
    let (s, c) = heading.to_radians().sin_cos();
    // Forward is (sin, -cos) in plan; screen y runs down.
    arrow(&mut out, view.screen(player), [s, c], icon * 1.2, None);
    let cursor = view.screen(m.cursor);
    let arm = h * 0.02;
    for (from, to) in [
        ([cursor[0] - arm, cursor[1]], [cursor[0] + arm, cursor[1]]),
        ([cursor[0], cursor[1] - arm], [cursor[0], cursor[1] + arm]),
    ] {
        out.push(Shape {
            from,
            to,
            width: (h * 0.003).max(1.0),
            colour: PLAYER,
            clip: None,
        });
    }
    let size = h * 0.03;
    let mut labels = vec![
        Label {
            text: "MAP".into(),
            at: [h * 0.06, h * 0.08],
            size: h * 0.05,
            align: Align::Left,
        },
        Label {
            text: "ARROWS OR STICK: MOVE  ENTER OR (A): WAYPOINT  BACKSPACE OR (X): CLEAR  \
                   M OR (B): CLOSE"
                .into(),
            at: [h * 0.06, h * 0.96],
            size: size * 0.6,
            align: Align::Left,
        },
    ];
    let reach = PICK_PX / view.scale;
    let under = (places.iter())
        .filter(|p| length(sub(p.at, m.cursor)) <= reach)
        .min_by(|a, b| length(sub(a.at, m.cursor)).total_cmp(&length(sub(b.at, m.cursor))));
    if let Some(p) = under {
        labels.push(Label {
            text: p.name.to_uppercase(),
            at: [cursor[0] + arm * 1.2, cursor[1] - arm * 0.6],
            size,
            align: Align::Left,
        });
    }
    labels.push(Label {
        text: distance(length(sub(m.cursor, player))),
        at: [cursor[0] + arm * 1.2, cursor[1] + arm * 1.4],
        size: size * 0.7,
        align: Align::Left,
    });
    (out, labels)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: [f32; 2], b: [f32; 2]) -> bool {
        (a[0] - b[0]).abs() < 1e-3 && (a[1] - b[1]).abs() < 1e-3
    }

    /// A grid of straight roads: east-west at y 0 and 100, x 0 to 1000.
    fn roads() -> Roadmap {
        let mut m = Roadmap::empty();
        for y in [0.0, 100.0] {
            let points: Vec<Plan> = (0..=100).map(|i| [i as f32 * 10.0, y]).collect();
            m.add(&points);
        }
        m
    }

    #[test]
    fn plan_has_east_at_x_and_north_at_minus_z() {
        assert_eq!(plan([3.0, 9.0, 4.0]), [3.0, -4.0]);
    }

    #[test]
    fn the_minimap_turns_the_way_ahead_up_and_the_right_right() {
        // Heading 90: facing +x, east; the car's right is south.
        let v = View::ahead([0.0, 0.0], 90.0, 2.0, [100.0, 100.0]);
        assert!(close(v.screen([10.0, 0.0]), [100.0, 80.0]), "ahead is up");
        assert!(
            close(v.screen([0.0, -10.0]), [120.0, 100.0]),
            "right is right"
        );
        // Heading 0: facing +z, south.
        let v = View::ahead([5.0, 5.0], 0.0, 1.0, [0.0, 0.0]);
        assert!(close(v.screen([5.0, -5.0]), [0.0, -10.0]));
        assert!(close(v.screen([-5.0, 5.0]), [10.0, 0.0]), "west is right");
    }

    #[test]
    fn the_full_map_shows_every_road_north_up() {
        let m = map();
        let v = m.view(1280.0, 720.0);
        for corner in [[0.0, 0.0], [1000.0, 100.0], [0.0, 100.0]] {
            let [x, y] = v.screen(corner);
            assert!(
                (0.0..=1280.0).contains(&x) && (0.0..=720.0).contains(&y),
                "{corner:?}"
            );
        }
        let (south, north) = (v.screen([500.0, 0.0]), v.screen([500.0, 100.0]));
        assert!(north[1] < south[1] && (north[0] - south[0]).abs() < 1e-3);
    }

    #[test]
    fn straightening_keeps_the_ends_and_the_bends() {
        let line: Vec<Plan> = (0..=10).map(|i| [i as f32, 0.0]).collect();
        assert_eq!(straighten(&line, 1.0), vec![[0.0, 0.0], [10.0, 0.0]]);
        let bend = [[0.0, 0.0], [5.0, 0.1], [10.0, 0.0], [10.0, 10.0]];
        assert_eq!(
            straighten(&bend, 1.0),
            vec![[0.0, 0.0], [10.0, 0.0], [10.0, 10.0]]
        );
    }

    #[test]
    fn the_roads_near_a_point_and_the_nearest_on_them() {
        let m = roads();
        assert_eq!(m.lines(), 200);
        assert_eq!((m.lo, m.hi), ([0.0, 0.0], [1000.0, 100.0]));
        assert_eq!(m.coarse.len(), 2, "two straight roads, one line each");
        let near: Vec<_> = m.near([500.0, 0.0], 50.0).collect();
        assert!(near.iter().all(|[a, _]| a[0] >= 0.0 && a[0] < 1024.0));
        assert!(near.iter().any(|[a, _]| a[0] == 500.0 && a[1] == 0.0));
        assert_eq!(m.snap([503.0, 30.0], 40.0), Some([503.0, 0.0]));
        assert_eq!(m.snap([503.0, 70.0], 40.0), Some([503.0, 100.0]));
        assert_eq!(m.snap([503.0, 50.0], 40.0), None);
    }

    fn map() -> Map {
        Map::new(Arc::new(roads()))
    }

    #[test]
    fn a_waypoint_goes_on_the_place_or_road_near_the_cursor() {
        let mut m = map();
        let (w, h) = (1280.0, 720.0);
        let reach = PICK_PX / m.view(w, h).scale;
        let places = [
            Place {
                at: [300.0, 40.0],
                mark: Mark::Race,
                name: "A".into(),
            },
            Place {
                at: [600.0, 5.0],
                mark: Mark::Cop,
                name: "POLICE".into(),
            },
        ];
        m.act(Do::Toggle, [10.0, 0.0], &places, w, h);
        assert!(m.open && m.cursor == [10.0, 0.0], "opens on the player");
        m.cursor = [300.0 + reach * 0.5, 40.0];
        m.act(Do::Set, [10.0, 0.0], &places, w, h);
        assert_eq!(m.waypoint, Some([300.0, 40.0]), "the race");
        // A cop isn't picked: the road under it is.
        m.cursor = [600.0, 5.0];
        m.act(Do::Set, [10.0, 0.0], &places, w, h);
        assert_eq!(m.waypoint, Some([600.0, 0.0]));
        // Away from both roads, the cursor itself.
        assert!(reach < 50.0);
        m.cursor = [700.0, 50.0];
        m.act(Do::Set, [10.0, 0.0], &places, w, h);
        assert_eq!(m.waypoint, Some([700.0, 50.0]));
        m.act(Do::Clear, [10.0, 0.0], &places, w, h);
        assert_eq!(m.waypoint, None);
        m.act(Do::Toggle, [10.0, 0.0], &places, w, h);
        assert!(!m.open);
    }

    #[test]
    fn the_cursor_moves_within_the_roads() {
        let mut m = map();
        m.cursor = [500.0, 50.0];
        m.steer([1.0, 0.0], 0.05, 1280.0, 720.0);
        assert!(m.cursor[0] > 500.0 && m.cursor[1] == 50.0);
        for _ in 0..1000 {
            m.steer([-1.0, 1.0], 0.1, 1280.0, 720.0);
        }
        assert_eq!(m.cursor, [0.0, 100.0]);
        m.steer([f32::NAN, 0.0], 0.1, 1280.0, 720.0);
        assert_eq!(m.cursor, [0.0, 100.0]);
    }

    /// A network of straight edges between `nodes` (world x, z), each edge's lanes
    /// driven forward (`true`) or backward, every lane driven into a node leading on to
    /// every lane driven out of it (its own edge's too: a turn back).
    fn network(nodes: &[[f32; 2]], edges: &[(usize, usize, &[bool])]) -> Roads {
        use frostbite::level::Transform;
        use frostbite::roads::{Curve, Edge, Lane, Link, Node, Segment, Speed};
        let at = |n: usize| [nodes[n][0], 0.0, nodes[n][1]];
        let edges: Vec<Edge> = (edges.iter())
            .map(|&(a, b, lanes)| {
                let (p, q) = (at(a), at(b));
                let d = [q[0] - p[0], 0.0, q[2] - p[2]];
                let len = d[0].hypot(d[2]);
                let curve = Curve {
                    k: [p, d, [0.0; 3], [0.0; 3]],
                    length: len,
                    eighths: std::array::from_fn(|i| (i + 1) as f32 / 8.0),
                };
                Edge {
                    start: a,
                    end: b,
                    lanes: (lanes.iter())
                        .map(|&forward| Lane {
                            kind: LaneKind::Road,
                            forward,
                            start: [0.0; 2],
                            end: [0.0; 2],
                            length: len,
                        })
                        .collect(),
                    segments: vec![Segment {
                        middle: curve,
                        lanes: vec![curve; lanes.len()],
                    }],
                    open: [true, true],
                    layer: Layer::Roads,
                    speed: Speed::Medium,
                    density: 1.0,
                    length: len,
                }
            })
            .collect();
        let into = |e: &Edge, l: &Lane, n: usize| if l.forward { e.end == n } else { e.start == n };
        let nodes = (0..nodes.len())
            .map(|n| Node {
                transform: Transform {
                    trans: at(n),
                    ..Transform::IDENTITY
                },
                intersection: None,
                edges: (edges.iter().enumerate())
                    .filter(|(_, e)| e.start == n || e.end == n)
                    .map(|(i, e)| {
                        let mut links = Vec::new();
                        for (lane, l) in e.lanes.iter().enumerate() {
                            if !into(e, l, n) {
                                continue;
                            }
                            for (to_edge, t) in edges.iter().enumerate() {
                                for (to_lane, tl) in t.lanes.iter().enumerate() {
                                    let out = (t.start == n || t.end == n) && !into(t, tl, n);
                                    if out {
                                        links.push(Link {
                                            lane,
                                            to_edge,
                                            to_lane,
                                            continuous: true,
                                        });
                                    }
                                }
                            }
                        }
                        (i, links)
                    })
                    .collect(),
            })
            .collect();
        Roads {
            nodes,
            edges,
            intersections: Vec::new(),
        }
    }

    fn along(route: &[Plan]) -> f32 {
        route.windows(2).map(|w| length(sub(w[1], w[0]))).sum()
    }

    /// A square 100 m a side, its corners A B C D; D to A one way.
    fn square() -> Roadmap {
        let both: &[bool] = &[true, false];
        Roadmap::of(&network(
            &[[0.0, 0.0], [100.0, 0.0], [100.0, 100.0], [0.0, 100.0]],
            &[(0, 1, both), (1, 2, both), (2, 3, both), (3, 0, &[true])],
        ))
    }

    #[test]
    fn a_route_keeps_to_the_roads_and_their_one_way_lanes() {
        let m = square();
        let (a, d) = (plan([0.0, 0.0, 2.0]), plan([0.0, 0.0, 98.0]));
        // D to A is the one-way road: 96 m.
        let r = m.route(d, a).expect("a way");
        assert!((along(&r) - 96.0).abs() < 0.1, "{r:?}");
        // A to D goes round the other three sides.
        let r = m.route(a, d).expect("a way round");
        assert!((along(&r) - 304.0).abs() < 0.1, "{}: {r:?}", along(&r));
        assert!(
            r.iter().any(|&p| close(p, plan([100.0, 0.0, 100.0]))),
            "through C"
        );
        assert_eq!((r[0], r[r.len() - 1]), (a, d));
        // Along one road, either way it is driven.
        let r = m
            .route(plan([10.0, 0.0, 0.0]), plan([60.0, 0.0, 0.0]))
            .unwrap();
        assert!((along(&r) - 50.0).abs() < 0.1);
        let r = m
            .route(plan([60.0, 0.0, 0.0]), plan([10.0, 0.0, 0.0]))
            .unwrap();
        assert!((along(&r) - 50.0).abs() < 0.1);
        // Off the roads: none.
        assert_eq!(m.route(plan([5000.0, 0.0, 0.0]), a), None);
    }

    #[test]
    fn the_route_is_kept_found_again_off_it_and_dropped_with_the_waypoint() {
        let mut m = Map::new(Arc::new(square()));
        let (a, d) = (plan([0.0, 0.0, 2.0]), plan([0.0, 0.0, 98.0]));
        m.follow(a, 0.1);
        assert_eq!(m.route, None);
        m.waypoint = Some(d);
        m.follow(a, 0.1);
        assert!((m.to_go(a).unwrap() - 304.0).abs() < 0.1);
        // Along it, what is behind is dropped.
        let on = plan([50.0, 0.0, 0.0]);
        m.follow(on, 0.1);
        assert!((m.to_go(on).unwrap() - 252.0).abs() < 0.1);
        assert!(close(m.route.as_ref().unwrap()[0], on));
        // Off it (down the one-way road), found again within a second: to A first.
        let off = plan([0.0, 0.0, 40.0]);
        let before = m.route.clone();
        m.follow(off, 0.1);
        assert_eq!(m.route, before, "not yet");
        m.follow(off, 1.0);
        assert!((m.to_go(off).unwrap() - 342.0).abs() < 0.1);
        m.waypoint = None;
        m.follow(d, 0.1);
        assert_eq!((m.route.is_none(), m.to_go(d)), (true, None));
    }

    #[test]
    fn a_mark_off_the_minimap_is_kept_at_its_edge() {
        let inner = [0.0, 0.0, 100.0, 100.0];
        assert_eq!(inside([50.0, 20.0], inner), [50.0, 20.0]);
        assert_eq!(inside([250.0, 50.0], inner), [100.0, 50.0]);
        assert_eq!(inside([50.0, -150.0], inner), [50.0, 0.0]);
    }

    #[test]
    fn distances_read_in_miles_or_feet() {
        assert_eq!(distance(1609.344 * 2.34), "2.3 MI");
        assert_eq!(distance(50.0), "160 FT");
    }

    /// Heat's roads from the store `NFSH_STORE` points at: how many lines each map
    /// draws, and the city's extent.
    #[test]
    fn heats_roads_as_a_map() {
        let Some(dir) = std::env::var_os("NFSH_STORE") else {
            eprintln!("NFSH_STORE not set; skipped");
            return;
        };
        let store = frostbite::store::Store::open(std::path::Path::new(&dir)).unwrap();
        let roads = Roads::read(&store).unwrap();
        let m = Roadmap::of(&roads);
        eprintln!(
            "{} edges: {} lines, {} on the full map; {:?} to {:?}",
            roads.edges.len(),
            m.lines.len(),
            m.coarse.len(),
            m.lo,
            m.hi
        );
        let span = sub(m.hi, m.lo);
        assert!(
            span[0] > 3000.0 && span[1] > 3000.0,
            "Palm City is kilometres across"
        );
        assert!(m.coarse.len() < m.lines.len() / 2);
        let near = m.near(plan([0.0; 3]), MINI_RADIUS * 1.5).count();
        eprintln!("{near} lines near the middle");
        // A route across the city, between two roads far apart, along the roads.
        let (from, to) = (
            m.snap_way([m.lo[0] + span[0] * 0.25, m.lo[1] + span[1] * 0.25], 2000.0),
            m.snap_way([m.lo[0] + span[0] * 0.75, m.lo[1] + span[1] * 0.75], 2000.0),
        );
        let (from, to) = (from.unwrap().2, to.unwrap().2);
        let started = std::time::Instant::now();
        let ways = m.next.iter().filter(|n| n.is_some()).count();
        eprintln!("{ways} ways a route may take");
        let r = m.route(from, to).expect("a way across the city");
        let (straight, driven) = (length(sub(to, from)), along(&r));
        eprintln!(
            "route: {straight:.0} m straight, {driven:.0} m driven, {} points, {:?}",
            r.len(),
            started.elapsed()
        );
        assert!(straight > 2000.0 && driven >= straight && driven < straight * 2.5);
        // No step leaves the roads.
        assert!(
            r.windows(2)
                .all(|w| length(sub(w[1], w[0])) < STEP * 2.0 + 1.0)
        );
        // Against a one-way road: round it, never down it.
        let (mut one_way, mut checked) = (0, 0);
        for (e, edge) in roads.edges.iter().enumerate() {
            let road = |l: &&frostbite::roads::Lane| l.kind == LaneKind::Road;
            let ways: Vec<bool> = edge.lanes.iter().filter(road).map(|l| l.forward).collect();
            if edge.layer != Layer::Roads || ways.is_empty() || ways.iter().any(|f| *f != ways[0]) {
                continue;
            }
            one_way += 1;
            if checked == 20 || m.ways[e].1 < 50.0 {
                continue;
            }
            // From near its exit to near its entry, as it is driven.
            let (s, t) = if ways[0] {
                (m.ways[e].1 - 5.0, 5.0)
            } else {
                (5.0, m.ways[e].1 - 5.0)
            };
            let (a, b) = (m.piece(e, s, s)[0], m.piece(e, t, t)[0]);
            if m.snap_way(a, 1.0).is_none_or(|w| w.0 != e)
                || m.snap_way(b, 1.0).is_none_or(|w| w.0 != e)
            {
                continue;
            }
            checked += 1;
            if let Some(r) = m.route(a, b) {
                assert!(along(&r) > m.ways[e].1, "edge {e} driven the wrong way");
            }
        }
        eprintln!("{one_way} one-way roads, {checked} driven against");
        assert_eq!(checked, 20);
    }
}
