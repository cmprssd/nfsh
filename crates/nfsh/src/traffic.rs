//! `view --drive`: Heat's traffic on its road lanes ([`frostbite::roads`]): a pool of
//! cars around the driven one, each following its lane's curve and the links onward and
//! keeping its distance to what is ahead; one left behind comes back on another lane, out
//! of the player's view (`docs/DECISIONS.md`, "The first traffic car" and "Traffic
//! around the player").

use std::collections::HashMap;
use std::sync::Arc;

use frostbite::carshaders;
use frostbite::mesh::Meshes;
use frostbite::parked;
use frostbite::roads::{LaneKind, Layer, Link, Roads, Speed};
use frostbite::store::Store;
use frostbite::vehicle;
use nfsh_render::cull::Bounds;
use nfsh_render::scene::{Instance, Scene};

use crate::drive::{Body, Car, Driving, Meeting, PARKED_DEPTH, Surface, TICK, drawn};
use crate::pursuit::distance;

/// How many traffic cars there are at most: the scene is fixed once drawn, so each is
/// placed up front and used again.
pub const POOL: usize = 24;
/// How near the driven car and how far, metres, a traffic car joins the road.
pub const JOINS: [f32; 2] = [25.0, 230.0];
/// How far, metres, one may join in plain view: a few pixels high there.
const UNNOTICED: [f32; 2] = [300.0, 380.0];
/// Past the first of these, metres, a car leaves the road if it is out of the player's
/// view, and past the second even in it.
const LEAVES: [f32; 2] = [250.0, 420.0];
/// The lane, metres, each car has to itself where Heat's density is 1 (decided by
/// Claude, pending review: Heat's data give the roads' shares, not a count).
const LANE_EACH: f32 = 80.0;
/// The nearest to another car, metres, one joins.
const SPACING: f32 = 25.0;
/// Seconds between two looks at who leaves and who joins.
const LOOK: f32 = 0.25;
/// How many places are tried at each look for one out of view.
const TRIES: usize = 8;
/// Half the angle, degrees, the player is taken to see ahead of the camera: a little
/// over half a 21:9 picture's.
const SIGHT: f32 = 60.0;
/// How far apart, metres, the places looked at along a lane for a start are.
const LOOK_EVERY: f32 = 10.0;
/// How hard it pulls away and brakes, m/s² (decided by Claude, pending review: an
/// unhurried road car's; Heat's traffic speeds aren't in its data).
const PULL: f32 = 2.0;
const BRAKE: f32 = 5.0;
/// The room it leaves, metres, to a car it stops behind.
const ROOM: f32 = 3.0;
/// The time, seconds, it stays behind the car ahead besides.
const HEADWAY: f32 = 1.0;
/// How far apart, metres, the points looked at along its way ahead are.
const STEP: f32 = 4.0;
/// How slow, m/s, a car is held up, and how many seconds so before it stops giving way
/// to the cars crossing its way, so two can't wait on each other for good.
const HELD_UP: f32 = 3.0;
const PATIENCE: f32 = 5.0;
/// Seconds held up after which it leaves the road once out of the player's view, so a
/// queue behind a car left in the road doesn't take up the pool.
const STUCK: f32 = 15.0;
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

/// A place a traffic car may join the road at.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Place {
    pub on: OnLane,
    /// Where it is and the direction driven.
    pub at: [f32; 3],
    pub way: [f32; 3],
    /// Its edge's share of the usual traffic.
    pub density: f32,
}

/// The places traffic may join at, [`LOOK_EVERY`] metres apart along the lanes it drives
/// that lead on, where Heat sends any.
pub fn places(roads: &Roads) -> Vec<Place> {
    let mut out = Vec::new();
    for (edge, e) in roads.edges.iter().enumerate() {
        if e.density.is_nan() || e.density <= 0.0 {
            continue;
        }
        let leads = |&l: &usize| drivable(roads, edge, l) && !ways_on(roads, edge, l).is_empty();
        for lane in (0..e.lanes.len()).filter(leads) {
            for segment in 0..e.segments.len() {
                let mut on = OnLane {
                    edge,
                    lane,
                    segment,
                    along: 0.0,
                };
                while let Some((c, _)) = on.curve(roads)
                    && on.along < c.length
                    && let Some((at, way)) = on.pose(roads)
                {
                    out.push(Place {
                        on,
                        at,
                        way,
                        density: e.density,
                    });
                    on.along += LOOK_EVERY;
                }
            }
        }
    }
    out
}

/// How many cars the roads around `player` hold, of a pool of `most`: one per
/// [`LANE_EACH`] metres of lane, by its density.
fn wanted(places: &[Place], player: [f32; 3], most: usize) -> usize {
    let dense: f32 = (places.iter())
        .filter(|p| distance(p.at, player) <= JOINS[1])
        .map(|p| p.density)
        .sum();
    ((dense * LOOK_EVERY / LANE_EACH).round() as usize).min(most)
}

/// What the player sees from: the chase camera's eye and the way it looks, degrees.
struct View {
    eye: [f32; 3],
    yaw: f32,
}

impl View {
    /// The camera behind `car` swung `orbit` round it.
    fn of(car: &Car, orbit: f32) -> Self {
        let mut camera = nfsh_render::Camera::new([0.0; 3], 0.0, 0.0, 1, 1);
        car.chase(&mut camera, orbit);
        Self {
            eye: camera.origin,
            yaw: camera.yaw,
        }
    }

    /// Whether a car at `at` may be seen: ahead of the camera, with no wall before one
    /// of its ends.
    fn sees(&self, surface: &Surface, at: [f32; 3]) -> bool {
        let to = [at[0] - self.eye[0], at[2] - self.eye[2]];
        let gap = to[0].hypot(to[1]);
        // Its own length nearer than the cone's edge counts as in it.
        if gap > 6.0 {
            let off = to[0].atan2(to[1]).to_degrees() - self.yaw;
            if ((off + 180.0).rem_euclid(360.0) - 180.0).abs() > SIGHT {
                return false;
            }
        }
        [[0.0, 0.0], [3.0, 0.0], [-3.0, 0.0], [0.0, 3.0], [0.0, -3.0]]
            .iter()
            .any(|e| surface.sees(self.eye, [at[0] + e[0], at[1] + 1.0, at[2] + e[1]]))
    }
}

/// A car another may have to keep its distance to.
struct Other {
    car: Car,
    body: Body,
    /// Its place in the pool; none for the driven car.
    k: Option<usize>,
}

/// The fastest a car going `speed` may go, m/s, to stay behind `other` seen from a point
/// `s` metres on along its way, at `p` going `way`; none when it isn't in the way there.
/// `crossing`: whether one crossing its way counts.
fn keeping(
    (body, speed): (&Body, f32),
    s: f32,
    (p, way): ([f32; 3], [f32; 3]),
    other: &Other,
    crossing: bool,
) -> Option<f32> {
    let (f, r) = other.car.axes();
    let along = |v: [f32; 3]| v[0] * way[0] + v[2] * way[2];
    let across = |v: [f32; 3]| (v[0] * way[2] - v[2] * way[0]).abs();
    let d = [0, 1, 2].map(|k| other.car.position[k] - p[k]);
    let [w, l] = other.body.half;
    let (reach, side) = (along(f).abs() * l + along(r).abs() * w, {
        across(f) * l + across(r) * w
    });
    if d[1].abs() > 3.0
        || !(0.0..=reach + STEP).contains(&along(d))
        || across(d) > body.half[0] + side
        || (along(f) < 0.5 && !crossing)
    {
        return None;
    }
    let gap = s + along(d) - reach - body.half[1] - ROOM - HEADWAY * speed;
    let theirs = (along(f) * other.car.speed).max(0.0);
    Some((2.0 * BRAKE * gap.max(0.0) + theirs * theirs).sqrt())
}

/// One traffic car.
struct Vehicle {
    d: Driving,
    /// Where it is on the lanes; none while it is off the road, out of sight.
    on: Option<OnLane>,
    /// Its way has ended: it stands there until nobody sees it go.
    ended: bool,
    /// How many nodes it has come through: each one's way on is rolled anew.
    turns: u8,
    /// Seconds it has been held up.
    waited: f32,
    id: [u8; 16],
}

/// Which of `ways` ways on the car `id` takes after `turns` nodes, counting this one.
fn pick(id: &[u8; 16], turns: &mut u8, ways: usize) -> usize {
    *turns = turns.wrapping_add(1);
    (parked::roll(id, turns.wrapping_add(2)) * ways as f32) as usize
}

impl Vehicle {
    /// The fastest it may go, m/s, to keep its distance to each of `others` (it is the
    /// pool's `me`th) on the way it is going to take; none with nothing ahead.
    fn most(&self, me: usize, roads: &Roads, others: &[Other]) -> Option<f32> {
        let (car, body) = (&self.d.car, &self.d.body);
        let far = car.speed * car.speed / (2.0 * BRAKE)
            + HEADWAY * car.speed
            + body.half[1]
            + ROOM
            + 2.0 * STEP;
        let mut near: Vec<&Other> = (others.iter())
            .filter(|o| o.k != Some(me))
            .filter(|o| distance(o.car.position, car.position) < far + o.body.half[1])
            .collect();
        let (mut on, mut turns) = (self.on?, self.turns);
        let (mut s, mut most) = (0.0, None::<f32>);
        while s <= far && !near.is_empty() {
            let Some(pose) = on.pose(roads) else { break };
            near.retain(|o| {
                // Of two traffic cars crossing, the later in the pool gives way.
                let crossing = o.k.is_none_or(|k| k < me && self.waited < PATIENCE);
                let keep = keeping((body, car.speed), s, pose, o, crossing);
                if let Some(v) = keep {
                    most = Some(most.map_or(v, |m| m.min(v)));
                }
                keep.is_none()
            });
            if !on.advance(roads, STEP, |ways| pick(&self.id, &mut turns, ways)) {
                break;
            }
            s += STEP;
        }
        most
    }

    /// One [`TICK`]: up to the edge's speed, down for what is ahead of it, along its
    /// lane, riding its springs; standing where its lane ends or the ground loaded does.
    fn tick(&mut self, me: usize, roads: &Roads, surface: &Surface, others: &[Other]) {
        let Some(mut on) = self.on else { return };
        let most = self.most(me, roads, others);
        let car = &mut self.d.car;
        let want = roads.edges.get(on.edge).map_or(0.0, |e| cruise(e.speed));
        let want = most.map_or(want, |most| most.min(want));
        let change = (want - car.speed).clamp(-BRAKE * TICK, PULL * TICK);
        car.speed += change;
        self.waited = if most.is_some() && car.speed < HELD_UP {
            self.waited + TICK
        } else {
            0.0
        };
        let went = !self.ended && {
            let (id, turns) = (&self.id, &mut self.turns);
            on.advance(roads, car.speed * TICK, |ways| pick(id, turns, ways))
        };
        let pose = on.pose(roads).filter(|_| went);
        let here = pose.filter(|(p, _)| surface.height(p[0], p[2], p[1] + 2.0).is_some());
        let Some((p, way)) = here else {
            self.ended = true;
            car.speed = 0.0;
            return;
        };
        self.on = Some(on);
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

    /// Joins the road at `place`, the pool's `me`th, at its edge's speed or as fast as
    /// what is ahead lets it.
    fn join(&mut self, me: usize, place: &Place, roads: &Roads, others: &[Other]) {
        let [x, y, z] = place.at;
        let heading = place.way[0].atan2(place.way[2]).to_degrees();
        self.d.put([x, y + 2.0, z], heading);
        (self.on, self.ended, self.waited) = (Some(place.on), false, 0.0);
        let speed = (roads.edges.get(place.on.edge)).map_or(0.0, |e| cruise(e.speed));
        self.d.car.speed = speed;
        if let Some(most) = self.most(me, roads, others) {
            self.d.car.speed = speed.min(most);
        }
    }

    /// Whether it leaves the road, the driven car at `player` seeing `view`.
    fn leaves(&self, surface: &Surface, player: [f32; 3], view: &View) -> bool {
        let at = self.d.car.position;
        let gap = distance(at, player);
        let done = self.ended || self.waited > STUCK || gap > LEAVES[0];
        gap > LEAVES[1] || (done && !view.sees(surface, at))
    }
}

/// Where the next car joins around `player`: one of `places` in reach and clear of
/// `others`, rolled by `roll` (0 to 1, given the try), the denser roads, the nearer and
/// those `player` drives towards the likelier; out of `view`, or too far to notice.
/// With no view (nothing drawn yet) any in [`JOINS`] will do. None when no try finds one.
fn joins<'a>(
    places: &'a [Place],
    player: &Car,
    others: &[Other],
    view: Option<(&View, &Surface)>,
    roll: impl Fn(usize) -> f32,
) -> Option<&'a Place> {
    let (f, _) = player.axes();
    let mut total = 0.0;
    let mut open: Vec<(f32, &Place)> = Vec::new();
    for p in places {
        let gap = distance(p.at, player.position);
        let near = (JOINS[0]..=JOINS[1]).contains(&gap);
        let far = view.is_some() && (UNNOTICED[0]..=UNNOTICED[1]).contains(&gap);
        let clear = || (others.iter()).all(|o| distance(o.car.position, p.at) >= SPACING);
        if !(near || far) || !clear() {
            continue;
        }
        let towards = (0..3).map(|k| f[k] * (p.at[k] - player.position[k]));
        let towards = (towards.sum::<f32>() / gap).max(0.0) * player.speed.max(0.0) / 10.0;
        total += p.density * (1.0 + towards) / gap.max(50.0).powi(2);
        open.push((total, p));
    }
    (0..TRIES).find_map(|t| {
        let at = roll(t) * total;
        let (_, p) = open.get(open.partition_point(|(sum, _)| *sum <= at))?;
        let Some((view, surface)) = view else {
            return Some(*p);
        };
        // A far one that isn't seen would leave again at once.
        let near = distance(p.at, player.position) <= JOINS[1];
        (view.sees(surface, p.at) != near).then_some(*p)
    })
}

/// The traffic of a drive.
pub struct Traffic {
    roads: Roads,
    /// The places cars join at with ground loaded under them.
    places: Vec<Place>,
    cars: Vec<Vehicle>,
    /// Seconds to the next look at who leaves and who joins.
    look: f32,
    /// How many looks for a place there were: each rolls anew.
    looks: u64,
}

impl Traffic {
    /// Places the pool in `scene`, cars of Heat's ten in their palettes' colours, as many
    /// as the roads around `player` hold on the lanes there and the rest out of sight;
    /// `Err` when no lane has ground under it in `surface` or no car can be read.
    pub fn place(
        store: &Store,
        scene: &mut Scene,
        roads: Roads,
        surface: &Arc<Surface>,
        player: (&Car, &Body),
    ) -> Result<Self, String> {
        let started = std::time::Instant::now();
        let mut places = places(&roads);
        places.retain(|p| surface.height(p.at[0], p.at[2], p.at[1] + 2.0).is_some());
        if places.is_empty() {
            return Err("no lane on the ground loaded".into());
        }
        let mut meshes = Meshes::new(store).map_err(|e| e.to_string())?;
        let mut shaders = carshaders::Shaders::read(store)
            .inspect_err(|e| eprintln!("  traffic: no car shaders ({e})"))
            .ok();
        let names = vehicle::TRAFFIC_CARS;
        let mut models: HashMap<&str, Option<(vehicle::Car, Vec<parked::Paint>)>> = HashMap::new();
        let mut cars = Vec::new();
        for k in 0..POOL {
            let id = (k as u128 + 1).to_le_bytes();
            let name = names[k % names.len()];
            let model = models.entry(name).or_insert_with(|| {
                let car = vehicle::read(store, name)
                    .inspect_err(|e| eprintln!("  traffic: {name} not drawn ({e})"))
                    .ok()?;
                let palette = parked::palette(store, name).unwrap_or_else(|e| {
                    eprintln!("  traffic: {name} keeps its own paint ({e})");
                    Vec::new()
                });
                Some((car, palette))
            });
            let Some((car, palette)) = model else {
                continue;
            };
            let mut car = car.clone();
            car.paint = parked::paint_of(&id, palette).or(car.paint);
            let d = Driving::placed_with(
                &mut meshes,
                shaders.as_mut(),
                scene,
                &car,
                surface.clone(),
                player.0.position,
                0.0,
            );
            match d {
                Ok(d) => cars.push(Vehicle {
                    d,
                    on: None,
                    ended: false,
                    turns: 0,
                    waited: 0.0,
                    id,
                }),
                Err(e) => eprintln!("  traffic: {name} not drawn ({e})"),
            }
        }
        if cars.is_empty() {
            return Err("no traffic car can be read".into());
        }
        let mut t = Self {
            roads,
            places,
            cars,
            look: LOOK,
            looks: 0,
        };
        for _ in 0..wanted(&t.places, player.0.position, t.cars.len()) {
            let others = t.others(player);
            t.join(player.0, &others, None);
        }
        t.settle();
        // Drawn as they stand from the first frame, those off the road out of sight.
        for (i, instance, _) in t.instances() {
            if let Some(at) = scene.instances.get_mut(i) {
                *at = instance;
            }
        }
        eprintln!(
            "  traffic: {} of {} cars on the road, {} places to join, placed in {:.2} s",
            t.cars.iter().filter(|v| v.on.is_some()).count(),
            t.cars.len(),
            t.places.len(),
            started.elapsed().as_secs_f64()
        );
        Ok(t)
    }

    /// The driven car and the traffic on the road, as they are now.
    fn others(&self, (car, body): (&Car, &Body)) -> Vec<Other> {
        let on = (self.cars.iter().enumerate()).filter(|(_, v)| v.on.is_some());
        let traffic = on.map(|(k, v)| Other {
            car: v.d.car,
            body: v.d.body,
            k: Some(k),
        });
        let player = Other {
            car: *car,
            body: *body,
            k: None,
        };
        std::iter::once(player).chain(traffic).collect()
    }

    /// The first car off the road joins it where [`joins`] says, if it finds a place.
    fn join(&mut self, player: &Car, others: &[Other], view: Option<(&View, &Surface)>) {
        let Some(k) = self.cars.iter().position(|v| v.on.is_none()) else {
            return;
        };
        self.looks += 1;
        let id = u128::from(self.looks).to_le_bytes();
        let roll = |t: usize| parked::roll(&id, t as u8);
        if let Some(place) = joins(&self.places, player, others, view, roll) {
            self.cars[k].join(k, place, &self.roads, others);
        }
    }

    /// One [`TICK`]: each car drives on, and `player`, the driven car, is kept out of
    /// it, the traffic car holding its way. Every [`LOOK`], those left behind leave the
    /// road, out of the view of the camera swung `orbit` round the driven car, and one
    /// joins it if it holds more.
    pub fn tick(&mut self, surface: &Surface, mut player: Meeting, orbit: f32) {
        let others = self.others((player.car, player.body));
        for (k, v) in self.cars.iter_mut().enumerate() {
            v.tick(k, &self.roads, surface, &others);
            if v.on.is_some() {
                crate::parked::meet_held(&mut player, &mut v.d.car, &v.d.body);
            }
        }
        self.look -= TICK;
        if self.look > 0.0 {
            return;
        }
        self.look = LOOK;
        let view = View::of(player.car, orbit);
        let at = player.car.position;
        for v in self.cars.iter_mut().filter(|v| v.on.is_some()) {
            if v.leaves(surface, at, &view) {
                v.on = None;
            }
        }
        let others = self.others((player.car, player.body));
        if others.len() - 1 < wanted(&self.places, at, self.cars.len()) {
            self.join(player.car, &others, Some((&view, surface)));
        }
    }

    /// The cars' places drawn caught up with where they drove.
    pub fn settle(&mut self) {
        for v in &mut self.cars {
            v.d.world = drawn(&v.d.car, v.d.ride);
        }
    }

    /// Each car's instances where it is now, one off the road out of sight.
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

    /// The road of [`corner`], its second edge leading back to the first.
    fn round() -> Roads {
        let mut roads = corner();
        let back = Link {
            lane: 0,
            to_edge: 0,
            to_lane: 0,
            continuous: true,
        };
        roads.nodes[2].edges = vec![(1, vec![back])];
        roads
    }

    #[test]
    fn traffic_joins_only_lanes_that_lead_on_where_heat_sends_any() {
        // The first edge leads to the second, a dead end.
        let at = places(&corner());
        assert!(at.iter().all(|p| p.on.edge == 0), "{at:?}");
        let mut roads = round();
        let at: Vec<[f32; 3]> = places(&roads).iter().map(|p| p.at).collect();
        let first = [[0.0; 3], [0.0, 0.0, 10.0], [0.0, 0.0, 20.0]];
        assert_eq!(at[..3], first);
        assert_eq!(at[3..], [[0.0, 0.0, 30.0], [10.0, 0.0, 30.0]]);
        roads.edges[1].density = 0.0;
        assert_eq!(places(&roads).len(), 3);
    }

    fn place(x: f32, z: f32, density: f32) -> Place {
        Place {
            on: START,
            at: [x, 0.0, z],
            way: [0.0, 0.0, 1.0],
            density,
        }
    }

    #[test]
    fn denser_roads_hold_more_cars() {
        // 40 places 10 m apart: 400 m of lane, 80 m a car; those past 230 m don't count.
        let road = |density| -> Vec<Place> {
            let near = (0..40).map(|k| place(0.0, 5.0 * k as f32, density));
            near.chain([place(0.0, 231.0, density)]).collect()
        };
        assert_eq!(wanted(&road(1.0), [0.0; 3], 24), 5);
        assert_eq!(wanted(&road(0.4), [0.0; 3], 24), 2);
        assert_eq!(wanted(&road(1.0), [0.0; 3], 3), 3, "no more than the pool");
        assert_eq!(wanted(&[], [0.0; 3], 24), 0);
    }

    fn other(at: [f32; 3], heading: f32, speed: f32, k: Option<usize>) -> Other {
        let mut car = Car::new(at, heading);
        car.speed = speed;
        Other { car, body: BODY, k }
    }

    const BODY: Body = Body {
        centre: [0.0, 0.0],
        half: [1.0, 2.0],
        bottom: 0.2,
        top: 1.5,
    };

    #[test]
    fn a_car_comes_back_out_of_the_players_view() {
        use crate::drive::tests::{ground, quads};
        use nfsh_render::scene::Shading;
        // The player at the origin facing +z, a wall across the road 40 m ahead.
        let wall = [
            [-30.0, 0.0, 40.0],
            [30.0, 0.0, 40.0],
            [30.0, 5.0, 40.0],
            [-30.0, 5.0, 40.0],
        ];
        let surface = Surface::new(
            &quads(&[ground(), (wall, Shading::Colour)]),
            [0.0; 2],
            400.0,
        );
        let player = Car::new([0.0; 3], 0.0);
        let view = View::of(&player, 0.0);
        let come = |at: &[Place], others: &[Other]| {
            joins(at, &player, others, Some((&view, &surface)), |_| 0.5).map(|p| p.at)
        };
        let one = |x, z| come(&[place(x, z, 1.0)], &[]);
        assert_eq!(one(0.0, 35.0), None, "ahead, in plain view");
        assert!(one(0.0, 80.0).is_some(), "behind the wall");
        assert!(one(0.0, -60.0).is_some(), "behind the camera");
        assert_eq!(one(0.0, -20.0), None, "too near");
        assert_eq!(one(0.0, -260.0), None, "too far behind");
        assert!(one(200.0, 250.0).is_some(), "in view, too far to notice");
        // Another car 20 m from the place.
        let near = other([0.0, 0.0, -80.0], 0.0, 0.0, Some(0));
        assert_eq!(come(&[place(0.0, -60.0, 1.0)], &[near]), None);
        // Nothing drawn yet: in plain view will do.
        let at = [place(0.0, 35.0, 1.0)];
        assert!(joins(&at, &player, &[], None, |_| 0.5).is_some());
    }

    #[test]
    fn denser_roads_and_those_ahead_are_likelier() {
        let at = [place(0.0, 100.0, 3.0), place(0.0, -100.0, 1.0)];
        let share = |speed: f32| {
            let mut player = Car::new([0.0; 3], 0.0);
            player.speed = speed;
            let picked = |k: usize| {
                joins(&at, &player, &[], None, |_| (k as f32 + 0.5) / 100.0).map(|p| p.at[2] > 0.0)
            };
            (0..100).filter(|&k| picked(k) == Some(true)).count()
        };
        assert_eq!(share(0.0), 75);
        // At 20 m/s a place ahead counts three times: 9 to 1.
        assert_eq!(share(20.0), 90);
    }

    /// A car at `on`, going `speed`.
    fn vehicle(roads: &Roads, on: OnLane, speed: f32) -> Vehicle {
        let mut d = crate::drive::tests::still();
        let (at, way) = on.pose(roads).unwrap();
        d.car = Car::new(at, way[0].atan2(way[2]).to_degrees());
        d.car.speed = speed;
        d.body = BODY;
        Vehicle {
            d,
            on: Some(on),
            ended: false,
            turns: 0,
            waited: 0.0,
            id: [0; 16],
        }
    }

    #[test]
    fn a_car_leaves_only_unseen_or_far_away() {
        let surface = Surface::new(&Scene::default(), [0.0; 2], 10.0);
        let mut v = vehicle(&corner(), START, 0.0);
        // The player facing the car, then away from it, `gap` metres off.
        let leaves = |v: &Vehicle, gap: f32, away: bool| {
            let player = Car::new([0.0, 0.0, -gap], if away { 180.0 } else { 0.0 });
            v.leaves(&surface, player.position, &View::of(&player, 0.0))
        };
        assert!(!leaves(&v, 240.0, true), "near enough");
        assert!(leaves(&v, 260.0, true));
        assert!(!leaves(&v, 260.0, false), "in view");
        assert!(leaves(&v, 430.0, false), "too far to notice");
        v.waited = STUCK + 1.0;
        assert!(leaves(&v, 50.0, true), "stuck in a queue");
        assert!(!leaves(&v, 50.0, false), "stuck, in view");
        (v.waited, v.ended) = (0.0, true);
        assert!(leaves(&v, 50.0, true));
        assert!(!leaves(&v, 50.0, false), "its way ended in view");
    }

    #[test]
    fn a_traffic_car_drives_its_lane_its_wheels_rolling_until_the_road_ends() {
        use crate::drive::tests::{ground, quads, still};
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
            ..vehicle(&roads, START, 0.0)
        };
        let drive = |v: &mut Vehicle, seconds: f32| {
            for _ in 0..(seconds / TICK).round() as usize {
                v.tick(0, &roads, &surface, &[]);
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
        assert!(v.ended && v.d.car.speed == 0.0, "stands at the road's end");
        assert!((v.d.car.position[0] - 20.0).abs() < 0.2);
    }

    #[test]
    fn it_keeps_its_distance_to_what_is_on_its_way_only() {
        let roads = round();
        let v = vehicle(&roads, START, 0.0);
        let most = |o: Other| v.most(1, &roads, &[o]);
        let player = |at| other(at, 0.0, 0.0, None);
        // 1 m clear past the two half lengths and its room: v² = 2 · 5 · 1.
        let near = most(player([0.0, 0.0, 8.0])).unwrap();
        assert!((near - 10f32.sqrt()).abs() < 1e-3, "{near}");
        assert_eq!(most(player([0.0, 0.0, 6.0])), Some(0.0));
        // One driving on may be followed at its speed.
        let led = most(other([0.0, 0.0, 6.0], 0.0, 9.0, Some(0)));
        assert_eq!(led, Some(9.0));
        assert_eq!(most(player([0.0, 0.0, -5.0])), None, "behind");
        assert_eq!(most(player([3.0, 0.0, 8.0])), None, "in the next lane");
        assert_eq!(most(player([0.0, 8.0, 8.0])), None, "on a bridge over it");
        // Round the corner at 30 m, where its way turns to +x; not straight on.
        let on = OnLane {
            segment: 1,
            along: 12.0,
            ..START
        };
        let v = vehicle(&roads, on, 6.0);
        let most = |at| v.most(1, &roads, &[other(at, 90.0, 0.0, Some(0))]);
        assert!(most([8.0, 0.0, 30.0]).is_some());
        assert_eq!(most([0.0, 0.0, 38.0]), None);
    }

    #[test]
    fn of_two_cars_crossing_one_gives_way_and_not_for_good() {
        let roads = round();
        let mut v = vehicle(&roads, START, 0.0);
        let most = |v: &Vehicle, me, k| v.most(me, &roads, &[other([0.0, 0.0, 7.0], 90.0, 0.0, k)]);
        assert!(most(&v, 1, Some(0)).is_some());
        assert_eq!(most(&v, 0, Some(1)), None, "the other gives way");
        assert!(most(&v, 0, None).is_some(), "always for the driven car");
        v.waited = PATIENCE;
        assert_eq!(most(&v, 1, Some(0)), None);
        assert!(most(&v, 1, None).is_some());
    }

    #[test]
    fn a_queue_stops_behind_the_player_and_never_touches() {
        use crate::drive::tests::{ground, quads};
        // 90 m of straight road, the player standing across it 80 m on.
        let mut roads = corner();
        roads.edges[0] = edge([0, 1], &[[0.0, 0.0, -50.0], [0.0, 0.0, 40.0]], true);
        let surface = Surface::new(&quads(&[ground()]), [0.0; 2], 200.0);
        let at = |along| OnLane { along, ..START };
        let mut cars = [
            vehicle(&roads, at(30.0), 11.0),
            vehicle(&roads, at(5.0), 11.0),
        ];
        for _ in 0..(30.0 / TICK) as usize {
            let all: Vec<Other> = (cars.iter().enumerate())
                .map(|(k, v)| Other {
                    car: v.d.car,
                    body: BODY,
                    k: Some(k),
                })
                .chain([other([0.0, 0.0, 30.0], 90.0, 0.0, None)])
                .collect();
            for (k, v) in cars.iter_mut().enumerate() {
                v.tick(k, &roads, &surface, &all);
            }
            let gap = cars[0].d.car.position[2] - cars[1].d.car.position[2];
            assert!(gap > 2.0 * BODY.half[1] + 2.5, "{gap}");
        }
        // The player's side is 1 m nearer, then 3 m of room and half a car.
        let z = cars.each_ref().map(|v| v.d.car.position[2]);
        assert!((z[0] - 24.0).abs() < 0.3, "{z:?}");
        assert!((z[1] - 17.0).abs() < 0.5, "{z:?}");
        assert!(cars.iter().all(|v| v.d.car.speed < 0.1));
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
