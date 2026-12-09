//! `view --drive`: Heat's traffic on its road lanes ([`frostbite::roads`]): one car so
//! far, which follows its lane's curve and the links onward, stopping behind the driven
//! car (`docs/DECISIONS.md`, "The first traffic car").

use std::sync::Arc;

use frostbite::parked;
use frostbite::roads::{LaneKind, Layer, Link, Roads, Speed};
use frostbite::store::Store;
use frostbite::vehicle;
use nfsh_render::cull::Bounds;
use nfsh_render::scene::{Instance, Scene};

use crate::drive::{Body, Car, Driving, Meeting, PARKED_DEPTH, Surface, TICK, drawn};

/// How near the driven car's start and how far, metres, the traffic car starts.
pub const STARTS: [f32; 2] = [25.0, 400.0];
/// How far apart, metres, the places looked at along a lane for a start are.
const LOOK_EVERY: f32 = 10.0;
/// How hard it pulls away and brakes, m/s² (decided by Claude, pending review: an
/// unhurried road car's; Heat's traffic speeds aren't in its data).
const PULL: f32 = 2.0;
const BRAKE: f32 = 5.0;
/// The room it leaves, metres, to a car it stops behind.
const ROOM: f32 = 3.0;
/// The tightest it turns, metres of radius: a few lanes' curves kink sharper (edge
/// 1506's, 147° within 0.2 m), which no car could follow.
const TIGHTEST: f32 = 4.0;
/// The most lane ends passed in one step: more means the lanes go nowhere.
const MOST_ENDS: usize = 16;

/// How fast traffic drives an edge, m/s (decided by Claude, pending review: 25, 40 and
/// 60 mph; Heat's edges say only slow, medium or fast).
pub fn cruise(speed: Speed) -> f32 {
    match speed {
        Speed::Slow => 11.0,
        Speed::Medium => 18.0,
        Speed::Fast => 27.0,
    }
}

/// Whether traffic drives `lane` of `edge`: a road's lane, open the way it is driven.
fn drivable(roads: &Roads, edge: usize, lane: usize) -> bool {
    roads.edges.get(edge).is_some_and(|e| {
        e.layer == Layer::Roads
            && (e.lanes.get(lane))
                .is_some_and(|l| l.kind == LaneKind::Road && e.open[usize::from(!l.forward)])
    })
}

/// The lanes traffic at the end of `lane` of `edge` may drive on along: those leading on
/// themselves if any do, so it stays off the stubs that end at a dirt track's mouth.
fn ways_on(roads: &Roads, edge: usize, lane: usize) -> Vec<&Link> {
    let on =
        |edge, lane| (roads.onward(edge, lane)).filter(|l| drivable(roads, l.to_edge, l.to_lane));
    let mut ways: Vec<&Link> = on(edge, lane).collect();
    let leads = |l: &&Link| on(l.to_edge, l.to_lane).next().is_some();
    if ways.iter().any(leads) {
        ways.retain(leads);
    }
    ways
}

/// A place on a lane.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct OnLane {
    /// Index into [`Roads::edges`], and the lane of it.
    pub edge: usize,
    pub lane: usize,
    /// How many of the edge's segments are behind, the way the lane is driven.
    pub segment: usize,
    /// Metres driven into the segment.
    pub along: f32,
}

impl OnLane {
    /// The lane's curve here, and whether it is driven from its start to its end.
    fn curve<'a>(&self, roads: &'a Roads) -> Option<(&'a frostbite::roads::Curve, bool)> {
        let e = roads.edges.get(self.edge)?;
        let forward = e.lanes.get(self.lane)?.forward;
        let k = if forward {
            self.segment
        } else {
            e.segments.len().checked_sub(self.segment + 1)?
        };
        Some((e.segments.get(k)?.lanes.get(self.lane)?, forward))
    }

    /// The point here and the unit direction driven.
    pub fn pose(&self, roads: &Roads) -> Option<([f32; 3], [f32; 3])> {
        let (c, forward) = self.curve(roads)?;
        let (at, way) = if forward {
            (self.along, 1.0)
        } else {
            (c.length - self.along, -1.0)
        };
        let t = c.t_at(at);
        Some((c.point(t), c.direction(t).map(|v| v * way)))
    }

    /// Drives `metres` on, through the segments and over the nodes, `pick` choosing
    /// among the ways on at each (an index, given how many). `false` once there is no
    /// way on.
    pub fn advance(
        &mut self,
        roads: &Roads,
        metres: f32,
        mut pick: impl FnMut(usize) -> usize,
    ) -> bool {
        self.along += metres;
        let mut ends = 0;
        while ends < MOST_ENDS {
            if let Some((c, _)) = self.curve(roads) {
                if self.along < c.length {
                    return true;
                }
                self.along -= c.length.max(0.0);
                self.segment += 1;
                continue;
            }
            // Past the edge's last segment.
            let ways = ways_on(roads, self.edge, self.lane);
            let Some(way) = ways.get(pick(ways.len())) else {
                return false;
            };
            (self.edge, self.lane, self.segment) = (way.to_edge, way.to_lane, 0);
            ends += 1;
        }
        false
    }
}

/// The places traffic may start within [`STARTS`] of `start` (in plan), nearest first:
/// on the lanes it drives that lead on, where Heat sends any.
pub fn starts(roads: &Roads, start: [f32; 3]) -> Vec<OnLane> {
    let mut out = Vec::new();
    for (edge, e) in roads.edges.iter().enumerate() {
        if e.density <= 0.0 {
            continue;
        }
        let leads = |&l: &usize| drivable(roads, edge, l) && !ways_on(roads, edge, l).is_empty();
        for lane in (0..e.lanes.len()).filter(leads) {
            for segment in 0..e.segments.len() {
                let mut at = OnLane {
                    edge,
                    lane,
                    segment,
                    along: 0.0,
                };
                while let Some((c, _)) = at.curve(roads)
                    && at.along < c.length
                    && let Some((p, _)) = at.pose(roads)
                {
                    let gap = crate::pursuit::distance(p, start);
                    if (STARTS[0]..=STARTS[1]).contains(&gap) {
                        out.push((gap, at));
                    }
                    at.along += LOOK_EVERY;
                }
            }
        }
    }
    out.sort_by(|a, b| a.0.total_cmp(&b.0));
    out.into_iter().map(|(_, at)| at).collect()
}

/// The fastest `car` may go, m/s, to stop [`ROOM`] short of `other` in its way ahead;
/// none when it isn't in the way.
fn stopping(car: &Car, body: &Body, other: &Car, theirs: &Body) -> Option<f32> {
    if (other.position[1] - car.position[1]).abs() > 3.0 {
        return None;
    }
    let (f, r) = car.axes();
    let d = [0, 1, 2].map(|k| other.position[k] - car.position[k]);
    let (ahead, across) = (d[0] * f[0] + d[2] * f[2], d[0] * r[0] + d[2] * r[2]);
    // Whichever way the other car faces, its length is what it may reach.
    if ahead <= 0.0 || across.abs() > body.half[0] + theirs.half[1] {
        return None;
    }
    let gap = (ahead - body.half[1] - theirs.half[1] - ROOM).max(0.0);
    Some((2.0 * BRAKE * gap).sqrt())
}

/// One traffic car.
struct Vehicle {
    d: Driving,
    /// Where it is on the lanes; none once its way ended, drawn out of sight.
    on: Option<OnLane>,
    /// How many nodes it has come through: each one's way on is rolled anew.
    turns: u8,
    id: [u8; 16],
}

impl Vehicle {
    /// One [`TICK`]: up to the edge's speed, down for the driven car ahead, along its
    /// lane, riding its springs; gone where its lane ends or the ground loaded does.
    fn tick(&mut self, roads: &Roads, surface: &Surface, player: &Meeting) {
        let Some(on) = &mut self.on else { return };
        let car = &mut self.d.car;
        let want = roads.edges.get(on.edge).map_or(0.0, |e| cruise(e.speed));
        let want = stopping(car, &self.d.body, player.car, player.body)
            .map_or(want, |most| most.min(want));
        let change = (want - car.speed).clamp(-BRAKE * TICK, PULL * TICK);
        car.speed += change;
        let (id, turns) = (&self.id, &mut self.turns);
        let went = on.advance(roads, car.speed * TICK, |ways| {
            *turns = turns.wrapping_add(1);
            (parked::roll(id, turns.wrapping_add(2)) * ways as f32) as usize
        });
        let pose = on.pose(roads).filter(|_| went);
        let here = pose.filter(|(p, _)| surface.height(p[0], p[2], p[1] + 2.0).is_some());
        let Some((p, way)) = here else {
            self.on = None;
            return;
        };
        (car.position[0], car.position[2]) = (p[0], p[2]);
        // A curve standing still (no direction) keeps the heading.
        if way[0] != 0.0 || way[2] != 0.0 {
            let heading = way[0].atan2(way[2]).to_degrees();
            let metres = car.speed * TICK;
            let most = (metres / TIGHTEST).to_degrees();
            let turned = (heading - car.heading + 180.0).rem_euclid(360.0) - 180.0;
            let turned = turned.clamp(-most, most);
            car.heading += turned;
            car.yaw_rate = turned / TICK;
            // The front wheels' turn for this bend (the heading falls turning right).
            if metres > 1e-3 {
                let lock = self.d.handling.max_steer;
                let bend = -turned.to_radians() / metres;
                let steer = (bend * self.d.handling.wheelbase).atan().to_degrees();
                car.steer += (steer.clamp(-lock, lock) - car.steer) * (TICK / 0.1);
            }
        }
        car.accel = [change / TICK, 0.0];
        car.suspend(surface, &self.d.handling, self.d.ride, TICK);
        self.d.roll_wheels();
    }
}

/// The traffic of a drive.
pub struct Traffic {
    roads: Roads,
    cars: Vec<Vehicle>,
}

impl Traffic {
    /// Places the traffic car on the lane nearest `start` with ground under it in
    /// `surface`, one of Heat's ten picked by the lane; `Err` when there is no such
    /// lane or the car can't be read.
    pub fn place(
        store: &Store,
        scene: &mut Scene,
        roads: Roads,
        surface: &Arc<Surface>,
        start: [f32; 3],
    ) -> Result<Self, String> {
        let grounded = |at: &OnLane| {
            let (p, way) = at.pose(&roads)?;
            surface.height(p[0], p[2], p[1] + 2.0)?;
            Some((*at, p, way))
        };
        let (on, p, way) = (starts(&roads, start).iter())
            .find_map(grounded)
            .ok_or("no lane near the start")?;
        let mut id = [0u8; 16];
        id[..8].copy_from_slice(&(on.edge as u64).to_le_bytes());
        id[8..].copy_from_slice(&(on.lane as u64).to_le_bytes());
        let cars = vehicle::TRAFFIC_CARS;
        let k = (parked::roll(&id, 0) * cars.len() as f32) as usize;
        let name = cars[k.min(cars.len() - 1)];
        let mut car = vehicle::read(store, name).map_err(|e| e.to_string())?;
        match parked::palette(store, name) {
            Ok(palette) => car.paint = parked::paint_of(&id, &palette).or(car.paint),
            Err(e) => eprintln!("  traffic: {name} keeps its own paint ({e})"),
        }
        let heading = way[0].atan2(way[2]).to_degrees();
        let above = [p[0], p[1] + 2.0, p[2]];
        let d = Driving::placed(store, scene, &car, Some(surface.clone()), above, heading)?;
        eprintln!(
            "  traffic: {name} on lane {} of edge {}, {:.0} m off",
            on.lane,
            on.edge,
            crate::pursuit::distance(p, start)
        );
        let on = Some(on);
        let cars = vec![Vehicle {
            d,
            on,
            turns: 0,
            id,
        }];
        Ok(Self { roads, cars })
    }

    /// One [`TICK`]: each car drives on, and `player`, the driven car, is kept out of
    /// it, the traffic car holding its way.
    pub fn tick(&mut self, surface: &Surface, mut player: Meeting) {
        for v in &mut self.cars {
            v.tick(&self.roads, surface, &player);
            if v.on.is_some() {
                crate::parked::meet_held(&mut player, &mut v.d.car, &v.d.body);
            }
        }
    }

    /// The cars' places drawn caught up with where they drove.
    pub fn settle(&mut self) {
        for v in &mut self.cars {
            v.d.world = drawn(&v.d.car, v.d.ride);
        }
    }

    /// Each car's instances where it is now, one whose way has ended out of sight.
    pub fn instances(&self) -> Vec<(usize, Instance, Bounds)> {
        let mut out = Vec::new();
        for v in &self.cars {
            let mut own = v.d.instances();
            if v.on.is_none() {
                for (_, instance, _) in &mut own {
                    // The translation's y.
                    instance[7] -= PARKED_DEPTH;
                }
            }
            out.extend(own);
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use frostbite::level::Transform;
    use frostbite::roads::{Curve, Edge, Lane, Node, Segment};

    fn straight(from: [f32; 3], to: [f32; 3]) -> Curve {
        let d = [0, 1, 2].map(|k| to[k] - from[k]);
        Curve {
            k: [from, d, [0.0; 3], [0.0; 3]],
            length: d.iter().map(|v| v * v).sum::<f32>().sqrt(),
            eighths: std::array::from_fn(|i| (i + 1) as f32 / 8.0),
        }
    }

    /// An edge of one lane through `points`, driven from the first to the last or, not
    /// `forward`, back.
    fn edge(nodes: [usize; 2], points: &[[f32; 3]], forward: bool) -> Edge {
        let curves: Vec<Curve> = points.windows(2).map(|w| straight(w[0], w[1])).collect();
        let length = curves.iter().map(|c| c.length).sum();
        Edge {
            start: nodes[0],
            end: nodes[1],
            lanes: vec![Lane {
                kind: LaneKind::Road,
                forward,
                start: [0.0, 3.0],
                end: [0.0, 3.0],
                length,
            }],
            segments: (curves.into_iter())
                .map(|c| Segment {
                    middle: c,
                    lanes: vec![c],
                })
                .collect(),
            open: [true; 2],
            layer: Layer::Roads,
            speed: Speed::Slow,
            density: 1.0,
            length,
        }
    }

    /// Up +z for 30 m in two segments, then +x for 20 m on an edge whose curve runs the
    /// other way; nothing after.
    fn corner() -> Roads {
        let link = Link {
            lane: 0,
            to_edge: 1,
            to_lane: 0,
            continuous: true,
        };
        let node = |edges| Node {
            transform: Transform::IDENTITY,
            intersection: None,
            edges,
        };
        Roads {
            edges: vec![
                edge(
                    [0, 1],
                    &[[0.0; 3], [0.0, 0.0, 10.0], [0.0, 0.0, 30.0]],
                    true,
                ),
                edge([2, 1], &[[20.0, 0.0, 30.0], [0.0, 0.0, 30.0]], false),
            ],
            nodes: vec![
                node(vec![(0, Vec::new())]),
                node(vec![(0, vec![link]), (1, Vec::new())]),
                node(vec![(1, Vec::new())]),
            ],
            intersections: Vec::new(),
        }
    }

    const START: OnLane = OnLane {
        edge: 0,
        lane: 0,
        segment: 0,
        along: 0.0,
    };

    #[test]
    fn a_car_follows_its_lane_through_the_segments_and_the_node() {
        let roads = corner();
        let mut at = START;
        assert!(at.advance(&roads, 4.0, |_| 0));
        assert_eq!(
            at.pose(&roads),
            Some(([0.0, 0.0, 4.0], [0.0, 0.0, 1.0])),
            "along the first segment"
        );
        assert!(at.advance(&roads, 11.0, |_| 0));
        assert_eq!((at.segment, at.along), (1, 5.0));
        assert_eq!(at.pose(&roads).unwrap().0, [0.0, 0.0, 15.0]);
        // Over the node, onto a lane driven against its curve.
        let mut asked = Vec::new();
        assert!(at.advance(&roads, 20.0, |ways| {
            asked.push(ways);
            0
        }));
        assert_eq!(asked, [1]);
        assert_eq!(at.edge, 1);
        assert_eq!(at.pose(&roads), Some(([5.0, 0.0, 30.0], [1.0, 0.0, 0.0])));
        // The road ends.
        assert!(!at.advance(&roads, 100.0, |_| 0));
    }

    #[test]
    fn a_car_never_turns_onto_a_lane_closed_to_it() {
        let mut roads = corner();
        roads.edges[1].open = [true, false];
        assert!(!START.clone().advance(&roads, 40.0, |_| 0));
        roads.edges[1].open = [true; 2];
        roads.edges[1].lanes[0].kind = LaneKind::Shoulder;
        assert!(!START.clone().advance(&roads, 40.0, |_| 0));
    }

    #[test]
    fn a_car_takes_a_way_that_leads_on_before_a_dead_end() {
        let mut roads = corner();
        // The corner's node also leads to edge 2, which comes back to the first edge.
        roads
            .edges
            .push(edge([1, 0], &[[0.0, 0.0, 30.0], [0.0; 3]], true));
        let to = |to_edge| Link {
            lane: 0,
            to_edge,
            to_lane: 0,
            continuous: true,
        };
        roads.nodes[1].edges = vec![(0, vec![to(1), to(2)])];
        roads.nodes[0].edges = vec![(2, vec![to(0)])];
        let ways =
            |r: &Roads| -> Vec<usize> { ways_on(r, 0, 0).iter().map(|l| l.to_edge).collect() };
        assert_eq!(ways(&roads), [2]);
        // With nothing leading on, a dead end is still driven to.
        roads.nodes[0].edges.clear();
        assert_eq!(ways(&roads), [1, 2]);
    }

    #[test]
    fn lanes_of_no_length_end_the_way_instead_of_looping() {
        let mut roads = corner();
        roads.edges[0] = edge([0, 0], &[[0.0; 3], [0.0; 3]], true);
        let back = Link {
            lane: 0,
            to_edge: 0,
            to_lane: 0,
            continuous: true,
        };
        roads.nodes[0].edges = vec![(0, vec![back])];
        assert!(!START.clone().advance(&roads, 1.0, |_| 0));
    }

    #[test]
    fn traffic_starts_near_but_not_on_the_car_and_only_where_heat_sends_any() {
        let mut roads = corner();
        // The first edge leads to the second, a dead end, which then leads back to it.
        assert!(starts(&roads, [6.0, 0.0, 0.0]).is_empty());
        let back = Link {
            lane: 0,
            to_edge: 0,
            to_lane: 0,
            continuous: true,
        };
        roads.nodes[2].edges = vec![(1, vec![back])];
        // The first edge's places are all nearer than 25 m, the second's two 30 m off.
        let at = starts(&roads, [6.0, 0.0, 0.0]);
        let first = at[0].pose(&roads).unwrap().0;
        assert_eq!(first, [10.0, 0.0, 30.0]);
        assert!(at.iter().all(|a| a.edge == 1), "{at:?}");
        roads.edges[1].density = 0.0;
        assert!(starts(&roads, [6.0, 0.0, 0.0]).is_empty());
    }

    #[test]
    fn a_traffic_car_drives_its_lane_its_wheels_rolling_until_the_road_ends() {
        use crate::drive::tests::{ground, gtr, quads, still};
        let roads = corner();
        let surface = Surface::new(&quads(&[ground()]), [0.0; 2], 200.0);
        let mut d = still();
        let wheel = |front| vehicle::Wheel {
            centre: [0.7, 0.3, 1.3],
            front,
            radius: 0.5,
            rim: 0.0,
        };
        d.wheels = vec![wheel(true)];
        d.spin = vec![0.0];
        let mut v = Vehicle {
            d,
            on: Some(START),
            turns: 0,
            id: [0; 16],
        };
        let (mut far, body, handling) = (Car::new([500.0, 0.0, 0.0], 0.0), still().body, gtr());
        let mut drive = |v: &mut Vehicle, seconds: f32| {
            for _ in 0..(seconds / TICK).round() as usize {
                let player = Meeting {
                    car: &mut far,
                    body: &body,
                    handling: &handling,
                };
                v.tick(&roads, &surface, &player);
            }
        };
        // Pulling away at 2 m/s²: 4 m/s and 4 m on after 2 s, its 0.5 m wheel 8 rad round.
        drive(&mut v, 2.0);
        let car = v.d.car;
        assert!((car.speed - 4.0).abs() < 0.05, "{}", car.speed);
        assert!((car.position[2] - 4.0).abs() < 0.1, "{:?}", car.position);
        let round = 8.0 - std::f32::consts::TAU;
        assert!((v.d.spin[0] - round).abs() < 0.2, "{}", v.d.spin[0]);
        // Round the corner to its left (+x, facing +z) and facing along it.
        drive(&mut v, 5.0);
        assert_eq!(v.on.map(|o| o.edge), Some(1));
        assert!((v.d.car.heading - 90.0).abs() < 1.0, "{}", v.d.car.heading);
        assert!((v.d.car.position[2] - 30.0).abs() < 0.1);
        drive(&mut v, 5.0);
        assert_eq!(v.on, None, "gone at the road's end");
    }

    #[test]
    fn it_brakes_for_the_driven_car_ahead_only() {
        let body = Body {
            centre: [0.0, 0.0],
            half: [1.0, 2.0],
            bottom: 0.2,
            top: 1.5,
        };
        let car = Car::new([0.0; 3], 0.0);
        let most = |at| stopping(&car, &body, &Car::new(at, 0.0), &body);
        // 10 m clear past its room: v² = 2 · 5 · 10.
        assert_eq!(most([0.0, 0.0, 17.0]), Some(10.0));
        assert_eq!(most([0.0, 0.0, 6.0]), Some(0.0));
        assert_eq!(most([0.0, 0.0, -10.0]), None, "behind");
        assert_eq!(most([6.0, 0.0, 17.0]), None, "beside its lane");
        assert_eq!(most([0.0, 8.0, 17.0]), None, "on a bridge over it");
    }

    /// The store `NFSH_STORE` points at: 200 cars spread over Heat's lanes each drive
    /// 600 m with no jump, turning smoothly (but for a few kinked lanes) and hardly
    /// ever running out of road.
    #[test]
    fn cars_drive_heats_lanes_without_a_jump() {
        let Some(dir) = std::env::var_os("NFSH_STORE") else {
            eprintln!("NFSH_STORE not set; skipped");
            return;
        };
        let store = Store::open(std::path::Path::new(&dir)).expect("store");
        let roads = Roads::read(&store).expect("roads");
        let lanes: Vec<(usize, usize)> = (0..roads.edges.len())
            .flat_map(|e| (0..roads.edges[e].lanes.len()).map(move |l| (e, l)))
            .filter(|&(e, l)| drivable(&roads, e, l) && roads.edges[e].density > 0.0)
            .filter(|&(e, l)| !ways_on(&roads, e, l).is_empty())
            .collect();
        let (mut ended, mut turns, mut kinked) = (0, 0usize, Vec::new());
        for (k, &(edge, lane)) in lanes.iter().step_by(lanes.len() / 200).enumerate() {
            let mut at = OnLane {
                edge,
                lane,
                ..START
            };
            let (mut p, mut way) = at.pose(&roads).expect("a pose");
            for _ in 0..3000 {
                let on = at.advance(&roads, 0.2, |ways| {
                    turns += 1;
                    (turns + k) % ways.max(1)
                });
                if !on {
                    ended += 1;
                    break;
                }
                let (q, to) = at.pose(&roads).expect("a pose");
                let moved = (0..3).map(|i| (q[i] - p[i]).powi(2)).sum::<f32>().sqrt();
                // Between a curve's eighths `t` runs a little unevenly.
                assert!(moved < 1.0, "{at:?}: {moved} m in one step of 0.2 m");
                let cos: f32 = (0..3).map(|i| way[i] * to[i]).sum();
                if cos < 20f32.to_radians().cos() && !kinked.contains(&at.edge) {
                    kinked.push(at.edge);
                }
                (p, way) = (q, to);
            }
        }
        eprintln!("{turns} nodes, {ended} ways ended, lanes kinked on {kinked:?}");
        assert!(turns > 1000 && ended < 20, "{turns} nodes, {ended} ended");
        assert!(kinked.len() <= 3, "over 20° in 0.2 m on edges {kinked:?}");
    }
}
