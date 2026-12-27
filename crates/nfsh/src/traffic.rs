//! `view --drive`: Heat's traffic on its road lanes ([`frostbite::roads`]): a pool of
//! cars around the driven one, each following its lane's curve and the links onward and
//! keeping its distance to what is ahead, slowing for bends and giving way at
//! intersections; one that is hit is shoved off its lane and comes back to it
//! ([`knocked`]); one left behind comes back on another lane, out
//! of the player's view (`docs/DECISIONS.md`, "The first traffic car", "Traffic
//! around the player", "Traffic slows for bends and gives way" and "Traffic is shoved
//! and recovers").

use std::sync::Arc;

use frostbite::parked;
use frostbite::roads::{LaneKind, Layer, Link, Roads, Speed};
use frostbite::vehicle;
use nfsh_render::cull::Bounds;
use nfsh_render::scene::{Instance, Scene};

use crate::drive::{
    Body, Car, Contact, Driving, Meeting, PARKED_DEPTH, Surface, TICK, collide_cars, drawn,
};
use crate::fleet::Fleet;
use crate::parked::Parked;
use crate::pursuit::distance;

mod knocked;
use knocked::Knocked;
pub(crate) use knocked::TURNS;

/// How many traffic cars there are at most: the scene is fixed once drawn, so each is
/// placed up front and used again.
pub const POOL: usize = 24;
/// How near the driven car and how far, metres, a traffic car joins the road.
pub const JOINS: [f32; 2] = [25.0, 230.0];
/// How far, metres, one may join in plain view: a few pixels high there.
pub(crate) const UNNOTICED: [f32; 2] = [300.0, 380.0];
/// Past the first of these, metres, a car leaves the road if it is out of the player's
/// view, and past the second even in it.
const LEAVES: [f32; 2] = [250.0, 420.0];
/// The lane, metres, each car has to itself where Heat's density is 1 (decided by
/// Claude: Heat's data give the roads' shares, not a count).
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
/// How far round the player the places to join at are kept, in metres, once the ground
/// streams: past [`UNNOTICED`], so they last a while.
const KEPT: f32 = 800.0;
/// How hard it pulls away and brakes, m/s² (decided by Claude: an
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
/// How hard it slows, m/s², for what it sees coming: a bend, a slower road, its turn at an
/// intersection; and how hard it lets a bend push it sideways (both decided by Claude: an unhurried driver's).
const EASE: f32 = 3.0;
const SIDEWAYS: f32 = 3.0;
/// Seconds at its speed, past the way it needs to stop in, from which a car counts as
/// coming to an intersection.
const COMING: f32 = 2.0;
/// How far, metres, before an intersection its nose waits.
const LINE: f32 = 1.0;
/// The room, metres, kept beside a car between two ways across an intersection.
const BESIDE: f32 = 0.3;
/// The longest way across intersections, metres, looked at.
const WIDEST: usize = 300;
/// The metres a car back on its lane drives while what it stood beside it falls to a third.
const DRAWN_IN: f32 = 5.0;
/// The most lane ends passed in one step: more means the lanes go nowhere.
const MOST_ENDS: usize = 16;

/// How fast traffic drives an edge, m/s (decided by Claude: 25, 40 and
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

    /// Metres driven along the edge.
    fn driven(&self, roads: &Roads) -> f32 {
        let before = |segment| OnLane { segment, ..*self }.curve(roads);
        let behind = (0..self.segment).filter_map(before);
        behind.map(|(c, _)| c.length).sum::<f32>() + self.along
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
        // Nor in the middle of an intersection, where it would have nobody's leave to be.
        if e.density.is_nan() || e.density <= 0.0 || roads.across(edge).is_some() {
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
pub(crate) struct View {
    eye: [f32; 3],
    yaw: f32,
}

impl View {
    /// The camera behind `car` swung `orbit` round it.
    pub(crate) fn of(car: &Car, orbit: f32) -> Self {
        let mut camera = nfsh_render::Camera::new([0.0; 3], 0.0, 0.0, 1, 1);
        car.chase(&mut camera, orbit);
        Self {
            eye: camera.origin,
            yaw: camera.yaw,
        }
    }

    /// Whether a car at `at` may be seen: ahead of the camera, with no wall before one
    /// of its ends.
    pub(crate) fn sees(&self, surface: &Surface, at: [f32; 3]) -> bool {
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
    /// Its place in the pool; none for one driven freely: the player's, a cop's, a rival's.
    k: Option<usize>,
    /// Whether it keeps to no lane or turn: a car knocked off its lane, or one stuck on an
    /// intersection. Nobody drives through it.
    loose: bool,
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

/// The fastest a car may go, m/s, to be down to `then` in `metres`.
fn slowing(then: f32, metres: f32) -> f32 {
    (then * then + 2.0 * EASE * metres.max(0.0)).sqrt()
}

/// How fast a car takes a bend that turns it from `from` to `to` in `metres`.
fn bend(from: [f32; 3], to: [f32; 3], metres: f32) -> f32 {
    let turned = (from[0] * to[2] - from[2] * to[0])
        .atan2(from[0] * to[0] + from[2] * to[2])
        .abs();
    (SIDEWAYS * (metres / turned.max(1e-3)).max(TIGHTEST)).sqrt()
}

/// How far `b` points to the left of `a`, both unit directions: 1 for square to it.
fn leftward(a: [f32; 3], b: [f32; 3]) -> f32 {
    b[0] * a[2] - b[2] * a[0]
}

/// A car's way across an intersection, or across several with no room to wait between.
#[derive(Debug, Clone)]
struct Crossing {
    /// Metres on to its start; negative once past it.
    ahead: f32,
    /// The way across from there, a point a metre.
    path: Vec<[f32; 3]>,
    /// The corners (x, z) of the square round its path.
    bounds: [[f32; 2]; 2],
    /// The directions it is driven in and out.
    ways: [[f32; 3]; 2],
    /// The edge and lane it comes from, and that road's speed.
    lane: (usize, usize),
    from: Speed,
    to_the_left: bool,
    /// Whether the car has the right of way: it keeps it until it is across.
    granted: bool,
}

impl Crossing {
    /// The one starting at `on`, `ahead` metres on, a car `length` long on it picking its
    /// ways on by `pick`.
    fn at(
        roads: &Roads,
        mut on: OnLane,
        (ahead, lane, length): (f32, (usize, usize), f32),
        mut pick: impl FnMut(usize) -> usize,
    ) -> Option<Self> {
        let rule = roads.intersections.get(roads.across(on.edge)?)?;
        let (mut path, mut ways, mut across) = (Vec::new(), None, 0);
        while let Some((at, way)) = on.pose(roads) {
            path.push(at);
            if roads.across(on.edge).is_some() {
                across = path.len();
                ways = Some([ways.map_or(way, |w: [[f32; 3]; 2]| w[0]), way]);
            } else if (path.len() - across) as f32 > length + ROOM + LINE {
                break;
            }
            if path.len() >= WIDEST || !on.advance(roads, 1.0, &mut pick) {
                break;
            }
        }
        path.truncate(across);
        let bounds = (path.iter()).fold(
            [[f32::INFINITY; 2], [f32::NEG_INFINITY; 2]],
            |[lo, hi], p| {
                [
                    [lo[0].min(p[0]), lo[1].min(p[2])],
                    [hi[0].max(p[0]), hi[1].max(p[2])],
                ]
            },
        );
        Some(Self {
            ahead,
            path,
            bounds,
            ways: ways?,
            lane,
            from: roads.edges.get(lane.0)?.speed,
            to_the_left: rule.yield_to_the_left,
            granted: false,
        })
    }

    /// Metres on to its end.
    fn end(&self) -> f32 {
        self.ahead + self.path.len() as f32
    }

    /// Whether a car of `body` yet to go this way could touch one of `theirs` on `other`,
    /// on the part of it not yet behind that one. Two from one lane follow each other.
    fn meets(&self, body: &Body, other: &Self, theirs: &Body) -> bool {
        if self.lane == other.lane {
            return false;
        }
        // Where two lanes run into one, it follows once the other is in it.
        if let (Some(&a), Some(&b)) = (self.path.first(), other.path.first())
            && distance(a, b) < 1.0
        {
            return other.ahead + theirs.half[1] > 0.0;
        }
        let left =
            |c: &Self, b: &Body| ((-c.ahead - b.half[1]).max(0.0) as usize).min(c.path.len());
        let apart = body.half[0] + theirs.half[0] + BESIDE;
        // A point of its path is near the other's only inside the other's square, grown:
        // two paths across one intersection, ~300 points each, are ~90,000 pairs (a tick
        // of the traffic took up to 16 ms in them).
        let by = |p: &[f32; 3], [lo, hi]: [[f32; 2]; 2]| {
            (lo[0] - apart..=hi[0] + apart).contains(&p[0])
                && (lo[1] - apart..=hi[1] + apart).contains(&p[2])
        };
        let (mine, others) = (
            &self.path[left(self, body)..],
            &other.path[left(other, theirs)..],
        );
        mine.iter().filter(|a| by(a, other.bounds)).any(|a| {
            (others.iter())
                .any(|b| (a[1] - b[1]).abs() < 3.0 && (a[0] - b[0]).hypot(a[2] - b[2]) < apart)
        })
    }
}

/// Whether the first of two cars meeting at an intersection goes first, each its
/// [`Crossing`], how long it has waited and its place in the pool: the one kept waiting
/// too long, then the one on the faster road, then the one from the side Heat has the
/// other yield to (the right, or the left where it says so), then the one not turning
/// left across the other.
fn goes_first(a: (&Crossing, f32, usize), b: (&Crossing, f32, usize)) -> bool {
    if a.1.max(b.1) > PATIENCE {
        // The rules below can go round in a circle (one at each arm); this can't.
        return (a.1, b.2) > (b.1, a.2);
    }
    if a.0.from != b.0.from {
        return a.0.from > b.0.from;
    }
    // One from the right drives to the left.
    let from_right = leftward(b.0.ways[0], a.0.ways[0]);
    if from_right.abs() > 0.5 {
        return (from_right > 0.0) != (a.0.to_the_left || b.0.to_the_left);
    }
    let [left, theirs] = [a.0, b.0].map(|c| leftward(c.ways[0], c.ways[1]));
    if (left - theirs).abs() > 0.5 {
        return left < theirs;
    }
    a.2 < b.2
}

/// Gives the right of way across the intersections ahead to the cars whose turn it is: one
/// at a time among those whose ways meet, first come where nobody else is coming.
fn give_way(cars: &mut [Vehicle]) {
    for v in cars.iter_mut() {
        let (nose, blocked, stuck) = (v.d.body.half[1], v.blocked, v.stuck_across());
        // One that can't get there leaves it to the others, and so does one stuck on it.
        for c in v.crossings.iter_mut().filter(|c| stuck || c.ahead > nose) {
            c.granted &= !blocked;
        }
    }
    for k in 0..cars.len() {
        let Some(c) = cars[k].next().filter(|_| cars[k].comes(0.0)) else {
            continue;
        };
        let v = &cars[k];
        let held_back = (cars.iter().enumerate())
            .filter(|(i, _)| *i != k)
            .any(|(i, o)| {
                let meets = |q: &Crossing| c.meets(&v.d.body, q, &o.d.body);
                if o.crossings.iter().any(|q| q.granted && meets(q)) {
                    return true;
                }
                let Some(q) = o.next() else { return false };
                if q.lane == c.lane {
                    return q.ahead < c.ahead;
                }
                o.comes(COMING) && goes_first((q, o.waited, i), (c, v.waited, k)) && meets(q)
            });
        if !held_back && let Some(c) = cars[k].crossings.iter_mut().find(|c| !c.granted) {
            c.granted = true;
        }
    }
}

/// Whether `other`, driving `car`'s way behind it, is too near to slow down to its speed.
fn runs_into(other: &Other, car: &Car, body: &Body) -> bool {
    let ((f, _), (way, _)) = (other.car.axes(), car.axes());
    let d = [0, 1, 2].map(|k| car.position[k] - other.car.position[k]);
    let along = |v: [f32; 3]| v[0] * f[0] + v[2] * f[2];
    let speed = other.car.speed;
    let slowing = (speed * speed - car.speed * car.speed).max(0.0) / (2.0 * EASE);
    let room = slowing + HEADWAY * speed.max(0.0) + other.body.half[1] + body.half[1] + ROOM;
    along(d) > 0.0 && along(way) > 0.0 && distance(car.position, other.car.position) < room
}

/// One traffic car.
struct Vehicle {
    d: Driving,
    /// Where it is on the lanes (where it left them, knocked off); none while it is off the
    /// road, out of sight.
    on: Option<OnLane>,
    /// What it does off its lane since it was hit; none on its lane.
    knocked: Option<Knocked>,
    /// How far it is from its lane's line, metres in x and z, just back on it.
    aside: [f32; 2],
    /// Its way has ended: it stands there until nobody sees it go.
    ended: bool,
    /// How many nodes it has come through: each one's way on is rolled anew.
    turns: u8,
    /// Seconds it has been held up.
    waited: f32,
    /// Whether something stands right ahead of it, or crawls.
    blocked: bool,
    /// The intersections it is on and comes to, the nearest first.
    crossings: Vec<Crossing>,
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
                let crossing = o.loose || o.k.is_none_or(|k| k < me && self.waited < PATIENCE);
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

    /// Whether it has stood on an intersection too long behind something in its way.
    fn stuck_across(&self) -> bool {
        let on = |c: &Crossing| c.ahead <= self.d.body.half[1];
        self.blocked && self.waited > STUCK && self.crossings.first().is_some_and(on)
    }

    /// The next intersection it hasn't the right of way across.
    fn next(&self) -> Option<&Crossing> {
        self.crossings.iter().find(|c| !c.granted)
    }

    /// How far on, metres, its nose waits for its turn across `c`.
    fn line(&self, c: &Crossing) -> f32 {
        c.ahead - self.d.body.half[1] - LINE
    }

    /// Whether it comes to its next intersection with nothing in the way: as near as it
    /// needs to stop there, `seconds` at its speed more or less.
    fn comes(&self, seconds: f32) -> bool {
        let speed = self.d.car.speed;
        let near = speed * speed / (2.0 * EASE) + seconds * speed + STEP;
        !self.blocked && self.next().is_some_and(|c| self.line(c) <= near)
    }

    /// The fastest the road lets it go, m/s: its speed here, slowing in time for the
    /// slower ones and the bends on the way it is going to take. Notes the intersections
    /// it comes to.
    fn road(&mut self, roads: &Roads) -> f32 {
        let speed = self.d.car.speed;
        let length = 2.0 * self.d.body.half[1];
        let far = speed * speed / (2.0 * EASE) + COMING * speed + length + LINE + 2.0 * STEP;
        let Some(mut on) = self.on else { return 0.0 };
        let (mut turns, mut s, mut most) = (self.turns, 0.0, f32::INFINITY);
        // The step before.
        let mut last = (on, turns);
        // The directions two steps and one step back.
        let mut back = [None; 2];
        while s <= far
            && let Some((_, way)) = on.pose(roads)
            && let Some(edge) = roads.edges.get(on.edge)
        {
            most = most.min(slowing(cruise(edge.speed), s));
            if let Some(before) = back[0] {
                most = most.min(slowing(bend(before, way, 2.0 * STEP), s - 2.0 * STEP));
            }
            back = [back[1], Some(way)];
            if roads.across(on.edge).is_some() {
                let start = s - on.driven(roads);
                let known = self
                    .crossings
                    .last()
                    .map_or(f32::NEG_INFINITY, Crossing::end);
                if start > known - 0.5 {
                    let first = OnLane {
                        segment: 0,
                        along: 0.0,
                        ..on
                    };
                    let id = &self.id;
                    let (mut lane, mut came) = last;
                    let short = (start - (s - STEP) - 0.05).max(0.0);
                    lane.advance(roads, short, |ways| pick(id, &mut came, ways));
                    let about = (start, (lane.edge, lane.lane), length);
                    let mut turns = turns;
                    let new = Crossing::at(roads, first, about, |ways| pick(id, &mut turns, ways));
                    self.crossings.extend(new);
                }
            }
            last = (on, turns);
            if !on.advance(roads, STEP, |ways| pick(&self.id, &mut turns, ways)) {
                break;
            }
            s += STEP;
        }
        most
    }

    /// The fastest it may go, m/s, to stop where it waits for its turn at the next
    /// intersection; none with the right of way.
    fn turn(&self) -> Option<f32> {
        self.next().map(|c| slowing(0.0, self.line(c)))
    }

    /// One [`TICK`]: up to what the road lets it go, down for what is ahead of it, along its
    /// lane, riding its springs; standing where its lane ends or the ground loaded does.
    fn tick(&mut self, me: usize, roads: &Roads, surface: &Surface, others: &[Other]) {
        let road = self.road(roads);
        let Some(mut on) = self.on else { return };
        let most = self.most(me, roads, others);
        self.blocked = most.is_some_and(|most| most < HELD_UP);
        let most = [most, self.turn()].into_iter().flatten().reduce(f32::min);
        let car = &mut self.d.car;
        let want = most.map_or(road, |most| most.min(road));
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
        for c in &mut self.crossings {
            c.ahead -= car.speed * TICK;
        }
        let tail = self.d.body.half[1];
        self.crossings.retain(|c| c.end() + tail > 0.0);
        let pose = on.pose(roads).filter(|_| went);
        // Ground under its lane: whether its cell holds any is enough, and quick (a
        // height looked up for each car each tick took up to a third of the traffic's time).
        let here = pose.filter(|(p, _)| surface.covers(p[0], p[2]));
        let Some((p, way)) = here else {
            self.ended = true;
            self.crossings.clear();
            car.speed = 0.0;
            return;
        };
        self.on = Some(on);
        let left = (1.0 - car.speed * TICK / DRAWN_IN).max(0.0);
        self.aside = self.aside.map(|v| v * left);
        let [x, z] = self.aside;
        (car.position[0], car.position[2]) = (p[0] + x, p[2] + z);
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
    /// what is ahead lets it; not where one coming up behind couldn't slow for it.
    fn join(&mut self, me: usize, place: &Place, roads: &Roads, others: &[Other]) {
        let [x, y, z] = place.at;
        let heading = place.way[0].atan2(place.way[2]).to_degrees();
        self.d.put([x, y + 2.0, z], heading);
        (self.on, self.ended, self.waited) = (Some(place.on), false, 0.0);
        (self.blocked, self.crossings) = (false, Vec::new());
        (self.knocked, self.aside) = (None, [0.0; 2]);
        // Looked at as far on as it needs at the edge's speed.
        let speed = (roads.edges.get(place.on.edge)).map_or(0.0, |e| cruise(e.speed));
        self.d.car.speed = speed;
        let road = self.road(roads);
        let most = [self.most(me, roads, others), self.turn()];
        self.d.car.speed = most.into_iter().flatten().fold(road, f32::min);
        if others
            .iter()
            .any(|o| runs_into(o, &self.d.car, &self.d.body))
        {
            self.on = None;
            self.crossings.clear();
        }
    }

    /// Takes it off the road, out of sight.
    fn leave(&mut self) {
        (self.on, self.knocked) = (None, None);
        self.crossings.clear();
    }

    /// Whether it leaves the road, the driven car at `player` seeing `view`.
    fn leaves(&self, surface: &Surface, player: [f32; 3], view: &View) -> bool {
        let at = self.d.car.position;
        let gap = distance(at, player);
        let done = self.ended || self.waited > STUCK || gap > LEAVES[0];
        gap > LEAVES[1] || (done && !view.sees(surface, at))
    }
}

/// Two cars meeting as [`collide_cars`] has them, only those near enough to touch tried.
pub(crate) fn meet(a: Meeting, b: Meeting) -> Option<Contact> {
    let reach = a.body.half[1] + b.body.half[1] + 2.0;
    let near = distance(a.car.position, b.car.position) <= reach;
    near.then(|| collide_cars(a, b)).flatten()
}

/// The cars driven freely (`free`) and the traffic on the road, as they are now.
fn others<'a>(cars: &[Vehicle], free: impl IntoIterator<Item = (&'a Car, &'a Body)>) -> Vec<Other> {
    let on = (cars.iter().enumerate()).filter(|(_, v)| v.on.is_some());
    let traffic = on.map(|(k, v)| Other {
        car: v.d.car,
        body: v.d.body,
        k: Some(k),
        loose: v.knocked.is_some() || v.stuck_across(),
    });
    let free = free.into_iter().map(|(car, body)| Other {
        car: *car,
        body: *body,
        k: None,
        loose: false,
    });
    free.chain(traffic).collect()
}

/// What traffic sees of the cars driven `free`ly.
fn seen<'a>(free: &'a [Meeting]) -> impl Iterator<Item = (&'a Car, &'a Body)> {
    free.iter().map(|m| (&*m.car, m.body))
}

/// One [`TICK`] of the `cars` on the road: each drives on along its lane or slides off it;
/// those driven `free`ly (the player, the cops, the rivals) and those off their lanes shove
/// the ones they touch, each by its mass.
fn drive(
    cars: &mut [Vehicle],
    (roads, places): (&Roads, &[Place]),
    surface: &Surface,
    free: &mut [Meeting],
    mut parked: Option<&mut Parked>,
) {
    let shoved = parked.iter().flat_map(|p| p.shoved());
    let others = others(cars, seen(free).chain(shoved));
    give_way(cars);
    for (k, v) in cars.iter_mut().enumerate().filter(|(_, v)| v.on.is_some()) {
        if v.knocked.is_some() {
            v.slide(k, (roads, places), surface, &others, parked.as_deref_mut());
        } else {
            v.tick(k, roads, surface, &others);
            // Those still parked stand clear of the lanes.
            let parked = parked.as_deref_mut();
            if let Some(closing) = parked.and_then(|p| p.meet_shoved(&mut v.d.meeting())) {
                v.knock(closing);
            }
        }
        for m in free.iter_mut() {
            if let Some(hit) = meet(m.again(), v.d.meeting()) {
                v.knock(hit.closing);
            }
        }
    }
    // Two on their lanes keep their distance; only one off it runs into others.
    for k in 1..cars.len() {
        let (before, rest) = cars.split_at_mut(k);
        let Some(a) = rest.first_mut().filter(|v| v.on.is_some()) else {
            continue;
        };
        for b in before.iter_mut().filter(|v| v.on.is_some()) {
            if a.knocked.is_none() && b.knocked.is_none() {
                continue;
            }
            if let Some(hit) = meet(a.d.meeting(), b.d.meeting()) {
                a.knock(hit.closing);
                b.knock(hit.closing);
            }
        }
    }
}

/// Where the next car joins around `player`: one of `places` in reach and clear of
/// `others`, rolled by `roll` (0 to 1, given the try), the denser roads, the nearer and
/// those `player` drives towards the likelier; on ground and out of `view`, or too far to notice.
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
        (grounded(p, surface) && view.sees(surface, p.at) != near).then_some(*p)
    })
}

/// The numbers of a list of places in rows [`KEPT`] metres deep along z, along x in each:
/// those within [`KEPT`] of a point are in three rows' stretches, found without reading
/// the rest (a whole city's places, 75,000 in Palm City: read after a race's load had
/// pushed them out of memory, they took up to 35 ms to come back).
struct Rows(Vec<(i32, f32, u32)>);

impl Rows {
    fn row(z: f32) -> i32 {
        (z / KEPT).floor() as i32
    }

    /// Of `places`; those not at a finite point are never near one, and left out.
    fn of(places: &[Place]) -> Self {
        let mut rows: Vec<(i32, f32, u32)> = (places.iter().zip(0..))
            .filter(|(p, _)| p.at.iter().all(|v| v.is_finite()))
            .map(|(p, i)| (Self::row(p.at[2]), p.at[0], i))
            .collect();
        rows.sort_unstable_by(|a, b| a.0.cmp(&b.0).then(a.1.total_cmp(&b.1)));
        Self(rows)
    }

    /// The numbers of those that may be within [`KEPT`] of `at` (x and z), in their order.
    fn near(&self, at: [f32; 3]) -> impl Iterator<Item = usize> + use<> {
        let (x, row) = (at[0], Self::row(at[2]));
        let mut found: Vec<usize> = Vec::new();
        for r in row.saturating_sub(1)..=row.saturating_add(1) {
            let from = (self.0).partition_point(|e| e.0 < r || (e.0 == r && e.1 < x - KEPT));
            let to = (self.0).partition_point(|e| e.0 < r || (e.0 == r && e.1 <= x + KEPT));
            found.extend(self.0[from..to.max(from)].iter().map(|e| e.2 as usize));
        }
        found.sort_unstable();
        found.into_iter()
    }
}

/// The traffic of a drive.
pub struct Traffic {
    roads: Roads,
    /// The places cars join at.
    all: Vec<Place>,
    /// `all` by [`Rows`], so that [`Traffic::keep`] reads those near the player only.
    rows: Rows,
    /// Those with ground loaded under them; once the ground streams, of those within
    /// [`KEPT`] of where the player was then.
    places: Vec<Place>,
    /// Where that was; none while the ground is as first gathered.
    kept_at: Option<[f32; 3]>,
    cars: Vec<Vehicle>,
    /// Seconds to the next look at who leaves and who joins.
    look: f32,
    /// How many looks for a place there were: each rolls anew.
    looks: u64,
}

/// Whether `p` has ground under it in `surface`.
fn grounded(p: &Place, surface: &Surface) -> bool {
    (surface.height(p.at[0], p.at[2], p.at[1] + 2.0)).is_some()
}

impl Traffic {
    /// Places the pool in `scene`, cars of Heat's ten in their palettes' colours, as many
    /// as the roads around `player` hold on the lanes there, clear of it and the `free` cars
    /// (the cops, the rivals), and the rest out of sight;
    /// `Err` when no lane has ground under it in `surface` or no car can be read.
    pub fn place(
        fleet: &mut Fleet,
        scene: &mut Scene,
        roads: Roads,
        surface: &Arc<Surface>,
        player: (&Car, &Body),
        free: &[(&Car, &Body)],
    ) -> Result<Self, String> {
        let started = std::time::Instant::now();
        let all = places(&roads);
        let places: Vec<Place> = (all.iter().copied())
            .filter(|p| grounded(p, surface))
            .collect();
        if places.is_empty() {
            return Err("no lane on the ground loaded".into());
        }
        let names = vehicle::TRAFFIC_CARS;
        let mut cars = Vec::new();
        for k in 0..POOL {
            let id = (k as u128 + 1).to_le_bytes();
            let name = names[k % names.len()];
            let at = player.0.position;
            cars.extend(
                (fleet.add(scene, name, &id, surface, at, 0.0)).map(|d| Vehicle {
                    d,
                    on: None,
                    knocked: None,
                    aside: [0.0; 2],
                    ended: false,
                    turns: 0,
                    waited: 0.0,
                    blocked: false,
                    crossings: Vec::new(),
                    id,
                }),
            );
        }
        if cars.is_empty() {
            return Err("no traffic car can be read".into());
        }
        let mut t = Self {
            roads,
            rows: Rows::of(&all),
            all,
            places,
            kept_at: None,
            cars,
            look: LOOK,
            looks: 0,
        };
        // A place may turn out too near before a faster car: others are tried.
        let wanted = wanted(&t.places, player.0.position, t.cars.len());
        for _ in 0..wanted * TRIES {
            if t.on_the_road() >= wanted {
                break;
            }
            let free = std::iter::once(player).chain(free.iter().copied());
            let others = others(&t.cars, free);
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
            t.on_the_road(),
            t.cars.len(),
            t.places.len(),
            started.elapsed().as_secs_f64()
        );
        Ok(t)
    }

    /// The ground under the cars, the player at `player`, is now `surface`'s: they join
    /// where it has some.
    pub fn stand_on(&mut self, surface: &Arc<Surface>, player: [f32; 3]) {
        self.keep(surface, player);
        for v in &mut self.cars {
            v.d.surface = surface.clone();
        }
    }

    /// Takes those within `reach` metres of any of `at` off the road: a race's grid.
    pub fn clear(&mut self, at: &[[f32; 3]], reach: f32) {
        for v in &mut self.cars {
            let here = v.d.car.position;
            if at.iter().any(|&p| distance(p, here) < reach) {
                v.leave();
            }
        }
    }

    /// Where the cars on the road are.
    pub fn positions(&self) -> impl Iterator<Item = [f32; 3]> {
        (self.cars.iter())
            .filter(|v| v.on.is_some())
            .map(|v| v.d.car.position)
    }

    /// How many of the cars on the road are within `reach` metres of `at`.
    #[cfg(test)]
    pub(crate) fn near(&self, at: [f32; 3], reach: f32) -> usize {
        self.positions()
            .filter(|p| crate::pursuit::distance(*p, at) <= reach)
            .count()
    }

    /// Keeps the places round `player` over ground in `surface`: between two frames, so
    /// only whether there is any; a car joining looks closer ([`joins`]).
    fn keep(&mut self, surface: &Surface, player: [f32; 3]) {
        self.kept_at = Some(player);
        self.places.clear();
        self.places.extend(
            (self.rows.near(player).map(|i| &self.all[i]))
                .filter(|p| distance(p.at, player) <= KEPT)
                .filter(|p| surface.covers(p.at[0], p.at[2])),
        );
    }

    /// How many of the cars are on the road.
    fn on_the_road(&self) -> usize {
        self.cars.iter().filter(|v| v.on.is_some()).count()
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

    /// One [`TICK`] of the cars on the road ([`drive`]), `free` the driven car, then the cops
    /// and rivals, and `parked` what stands beside the roads. Every [`LOOK`], those left behind
    /// leave the road, out of the view of the camera swung `orbit` round the driven car, and one
    /// joins it if it holds more.
    pub fn tick(
        &mut self,
        surface: &Surface,
        free: &mut [Meeting],
        mut parked: Option<&mut Parked>,
        orbit: f32,
    ) {
        let ways = (&self.roads, &self.places[..]);
        drive(&mut self.cars, ways, surface, free, parked.as_deref_mut());
        self.look -= TICK;
        if self.look > 0.0 {
            return;
        }
        self.look = LOOK;
        let Some(player) = free.first().map(|m| *m.car) else {
            return;
        };
        let view = View::of(&player, orbit);
        let at = player.position;
        if (self.kept_at).is_some_and(|k| distance(k, at) > KEPT - UNNOTICED[1]) {
            self.keep(surface, at);
        }
        for v in self.cars.iter_mut().filter(|v| v.on.is_some()) {
            if v.leaves(surface, at, &view) {
                v.leave();
            }
        }
        if self.on_the_road() < wanted(&self.places, at, self.cars.len()) {
            let shoved = parked.iter().flat_map(|p| p.shoved());
            let others = others(&self.cars, seen(free).chain(shoved));
            self.join(&player, &others, Some((&view, surface)));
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
    use frostbite::store::Store;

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
    pub(super) fn edge(nodes: [usize; 2], points: &[[f32; 3]], forward: bool) -> Edge {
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
    pub(super) fn corner() -> Roads {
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

    pub(super) const START: OnLane = OnLane {
        edge: 0,
        lane: 0,
        segment: 0,
        along: 0.0,
    };

    #[test]
    fn the_rows_find_every_place_within_reach_in_order() {
        let mut seed = 3u32;
        let mut r = || {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            seed as f32 / u32::MAX as f32
        };
        let mut places: Vec<Place> = (0..20_000)
            .map(|_| Place {
                on: START,
                at: [r() * 8000.0 - 4000.0, 0.0, r() * 8000.0 - 4000.0],
                way: [0.0, 0.0, 1.0],
                density: 1.0,
            })
            .collect();
        places[7].at = [f32::NAN, 0.0, 0.0];
        places[9].at[2] = KEPT * 2.0;
        let rows = Rows::of(&places);
        for at in [
            [0.0, 0.0, 0.0],
            [3999.0, 5.0, -3999.0],
            [17.0, 0.0, KEPT * 2.0 - 1.0],
            [9e9; 3],
        ] {
            let near: Vec<usize> = (rows.near(at))
                .filter(|&i| distance(places[i].at, at) <= KEPT)
                .collect();
            let all: Vec<usize> = (0..places.len())
                .filter(|&i| distance(places[i].at, at) <= KEPT)
                .collect();
            assert_eq!(near, all, "at {at:?}");
        }
        assert!(rows.near([0.0; 3]).count() < places.len() / 4);
        assert_eq!(rows.near([f32::NAN; 3]).count(), 0);
    }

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
        Other {
            car,
            body: BODY,
            k,
            loose: false,
        }
    }

    pub(super) const BODY: Body = Body {
        centre: [0.0, 0.0],
        half: [1.0, 2.0],
        bottom: 0.2,
        top: 1.5,
    };

    #[test]
    fn a_car_comes_back_out_of_the_players_view() {
        use crate::drive::tests::quads;
        use nfsh_render::scene::Shading;
        // The player at the origin facing +z, a wall across the road 40 m ahead; the
        // ground ends 100 m behind.
        let ground = [
            [-300.0, 0.0, -100.0],
            [300.0, 0.0, -100.0],
            [300.0, 0.0, 300.0],
            [-300.0, 0.0, 300.0],
        ];
        let wall = [
            [-30.0, 0.0, 40.0],
            [30.0, 0.0, 40.0],
            [30.0, 5.0, 40.0],
            [-30.0, 5.0, 40.0],
        ];
        let surface = Surface::new(
            &quads(&[(ground, Shading::Ground), (wall, Shading::Colour)]),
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
        assert_eq!(one(0.0, -150.0), None, "no ground there");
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
    pub(super) fn vehicle(roads: &Roads, on: OnLane, speed: f32) -> Vehicle {
        let mut d = crate::drive::tests::still();
        let (at, way) = on.pose(roads).unwrap();
        d.car = Car::new(at, way[0].atan2(way[2]).to_degrees());
        d.car.speed = speed;
        d.body = BODY;
        Vehicle {
            d,
            on: Some(on),
            knocked: None,
            aside: [0.0; 2],
            ended: false,
            turns: 0,
            waited: 0.0,
            blocked: false,
            crossings: Vec::new(),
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
        // Round the corner to its left (+x, facing +z), slowly, and facing along it.
        drive(&mut v, 6.5);
        assert_eq!(v.on.map(|o| o.edge), Some(1));
        assert!((v.d.car.heading - 90.0).abs() < 1.0, "{}", v.d.car.heading);
        assert!((v.d.car.position[2] - 30.0).abs() < 0.1);
        drive(&mut v, 5.0);
        assert!(v.ended && v.d.car.speed == 0.0, "stands at the road's end");
        assert!((v.d.car.position[0] - 20.0).abs() < 0.2);
    }

    /// Flat ground all round.
    pub(super) fn flat() -> Surface {
        use crate::drive::tests::{ground, quads};
        Surface::new(&quads(&[ground()]), [0.0; 2], 200.0)
    }

    /// 90° to the left at 30 m, round 20 m: 31.4 m of bend, then 60 m straight.
    fn curved() -> Roads {
        let round = |k: usize| {
            let a = (k as f32 * 7.5).to_radians();
            [20.0 - 20.0 * a.cos(), 0.0, 30.0 + 20.0 * a.sin()]
        };
        let mut points = vec![[0.0; 3]];
        points.extend((0..=12).map(round));
        points.push([80.0, 0.0, 50.0]);
        let mut roads = corner();
        roads.edges[0] = edge([0, 1], &points, true);
        roads.edges[1] = edge([1, 2], &[[80.0, 0.0, 50.0], [90.0, 0.0, 50.0]], true);
        roads
    }

    #[test]
    fn it_brakes_ahead_of_a_bend_and_pulls_away_after_it() {
        let (roads, surface) = (curved(), flat());
        let mut v = vehicle(&roads, START, 11.0);
        // On 20 m of radius, 3 m/s² sideways is 7.75 m/s.
        let (mut before, mut fastest, mut slowest) = (0.0, 0.0f32, f32::MAX);
        let mut after = 0.0f32;
        for _ in 0..(14.0 / TICK) as usize {
            v.tick(0, &roads, &surface, &[]);
            let ([x, _, z], speed) = (v.d.car.position, v.d.car.speed);
            if z < 10.0 {
                before = speed;
            } else if z > 30.0 && x < 12.0 {
                // Short of its last 8 m, where it sees the straight and pulls away.
                fastest = fastest.max(speed);
                slowest = slowest.min(speed);
            } else if (18.0..60.0).contains(&x) {
                after = after.max(speed);
            }
        }
        assert!(
            (before - 11.0).abs() < 0.2,
            "full speed until it must: {before}"
        );
        assert!((7.0..8.5).contains(&fastest), "{fastest}");
        assert!(slowest > 7.0, "no slower than it need: {slowest}");
        assert!(after > 10.5, "{after}");
    }

    #[test]
    fn it_slows_before_a_slower_road() {
        let mut roads = corner();
        roads.edges[0] = edge([0, 1], &[[0.0; 3], [0.0, 0.0, 90.0]], true);
        roads.edges[0].speed = Speed::Medium;
        roads.edges[1] = edge([1, 2], &[[0.0, 0.0, 90.0], [0.0, 0.0, 190.0]], true);
        let on = OnLane {
            along: 30.0,
            ..START
        };
        let mut v = vehicle(&roads, on, 18.0);
        // 60 m ahead is far enough; 10 m ahead, √(11² + 2 · 3 · 10).
        assert_eq!(v.road(&roads), 18.0);
        let mut near = vehicle(&roads, OnLane { along: 80.0, ..on }, 18.0);
        let most = near.road(&roads);
        assert!((most - 14.0).abs() < 1.0, "{most}");
        v.on = None;
        assert_eq!(v.road(&roads), 0.0);
    }

    /// A crossroads of one lane each way at the origin, its four nodes 15 m out: roads
    /// 100 m long come in to it and go out, on the right. Arms 0 to 3 lie to the south
    /// (-z), west (+x, left of north), north and east; arm `k`'s way in is edge `k`, its
    /// way out `4 + k`, and the ways across follow.
    pub(super) fn crossroads(speeds: [Speed; 4], to_the_left: bool) -> Roads {
        let out = [[0.0, -1.0], [1.0, 0.0], [0.0, 1.0], [-1.0, 0.0f32]];
        // `far` metres out along arm `k`, 2 m to the right of who drives in or out.
        let at = |k: usize, far: f32, inward: bool| {
            let [x, z] = out[k];
            let right = if inward { [z, -x] } else { [-z, x] };
            [x * far + 2.0 * right[0], 0.0, z * far + 2.0 * right[1]]
        };
        let to = |to_edge| Link {
            lane: 0,
            to_edge,
            to_lane: 0,
            continuous: true,
        };
        let mut edges = Vec::new();
        for inward in [true, false] {
            for (k, &speed) in speeds.iter().enumerate() {
                let ends = [at(k, 100.0, inward), at(k, 15.0, inward)];
                edges.push(if inward {
                    edge([4 + k, k], &ends, true)
                } else {
                    edge([k, 4 + k], &[ends[1], ends[0]], true)
                });
                edges[4 * usize::from(!inward) + k].speed = speed;
            }
        }
        // Each arm's links: its way in to the ways across, those to its way out; at its
        // far end out leads back in, so nobody runs out of road.
        let mut links: Vec<Vec<(usize, Vec<Link>)>> = (0..8).map(|_| Vec::new()).collect();
        for k in 0..4 {
            links[k].push((k, Vec::new()));
            links[4 + k].push((4 + k, vec![to(k)]));
        }
        for a in 0..4 {
            for b in (0..4).filter(|&b| b != a) {
                let n = edges.len();
                let (p, q) = (at(a, 15.0, true), at(b, 15.0, false));
                // A bend through the middle of the straight lines in and out.
                let mid = if (a + 2) % 4 == b {
                    [(p[0] + q[0]) / 2.0, 0.0, (p[2] + q[2]) / 2.0]
                } else if out[a][0] == 0.0 {
                    [p[0], 0.0, q[2]]
                } else {
                    [q[0], 0.0, p[2]]
                };
                let bent = |k: usize| {
                    let t = k as f32 / 8.0;
                    [0, 1, 2].map(|i| {
                        (1.0 - t).powi(2) * p[i] + 2.0 * t * (1.0 - t) * mid[i] + t * t * q[i]
                    })
                };
                edges.push(edge([a, b], &(0..=8).map(bent).collect::<Vec<_>>(), true));
                links[a][0].1.push(to(n));
                links[b].push((n, vec![to(4 + b)]));
            }
        }
        Roads {
            edges,
            nodes: (links.into_iter().enumerate())
                .map(|(k, edges)| Node {
                    transform: Transform::IDENTITY,
                    intersection: (k < 4).then_some(0),
                    edges,
                })
                .collect(),
            intersections: vec![frostbite::roads::Intersection {
                transform: Transform::IDENTITY,
                nodes: vec![0, 1, 2, 3],
                yield_to_the_left: to_the_left,
            }],
        }
    }

    /// A car on arm `arm`'s way in, `before` metres before the intersection, that goes
    /// on across to arm `out`.
    pub(super) fn coming(
        roads: &Roads,
        arm: usize,
        out: usize,
        before: f32,
        speed: f32,
    ) -> Vehicle {
        let along = 85.0 - before;
        let on = OnLane {
            edge: arm,
            along,
            ..START
        };
        let mut v = vehicle(roads, on, speed);
        let nth = (0..4).filter(|&b| b != arm).position(|b| b == out).unwrap();
        v.id = (0..u128::MAX)
            .map(u128::to_le_bytes)
            .find(|id| pick(id, &mut 0, 3) == nth)
            .unwrap();
        v
    }

    /// Ticks `cars` together for `seconds`; the nearest any two's middles came.
    fn together(cars: &mut [Vehicle], roads: &Roads, surface: &Surface, seconds: f32) -> f32 {
        let mut nearest = f32::MAX;
        for _ in 0..(seconds / TICK) as usize {
            let all: Vec<Other> = (cars.iter().enumerate())
                .map(|(k, v)| Other {
                    car: v.d.car,
                    body: v.d.body,
                    k: Some(k),
                    loose: v.knocked.is_some(),
                })
                .collect();
            give_way(cars);
            for (k, v) in cars.iter_mut().enumerate() {
                v.tick(k, roads, surface, &all);
            }
            for (k, a) in cars.iter().enumerate() {
                for b in &cars[k + 1..] {
                    nearest = nearest.min(distance(a.d.car.position, b.d.car.position));
                }
            }
        }
        nearest
    }

    /// Which of two cars coming to a crossroads together is across first, the first from
    /// the south: each an arm to come from and one to leave by.
    fn first(roads: &Roads, a: [usize; 2], b: [usize; 2]) -> usize {
        let surface = flat();
        // Either way round in the pool.
        let run = |swap: bool| {
            let mut cars = [a, b].map(|[arm, out]| coming(roads, arm, out, 50.0, 11.0));
            if swap {
                cars.reverse();
            }
            for _ in 0..200 {
                let nearest = together(&mut cars, roads, &surface, 0.1);
                assert!(nearest > 2.0 * BODY.half[0], "they touch: {nearest}");
                let across = |v: &Vehicle| (4..8).contains(&v.on.unwrap().edge);
                if let Some(k) = cars.iter().position(across) {
                    return k ^ usize::from(swap);
                }
            }
            panic!("neither got across");
        };
        let who = run(false);
        assert_eq!(who, run(true), "whatever their places in the pool");
        who
    }

    #[test]
    fn a_car_never_joins_right_before_a_faster_one() {
        let mut roads = round();
        roads.edges[0] = edge([0, 1], &[[0.0, 0.0, -100.0], [0.0, 0.0, 30.0]], true);
        let mut v = vehicle(&roads, START, 0.0);
        let mut joins = |speed, heading| {
            let on = OnLane {
                along: 60.0,
                ..START
            };
            let (at, way) = on.pose(&roads).unwrap();
            let place = Place {
                on,
                at,
                way,
                density: 1.0,
            };
            // 30 m behind; it joins at the slow road's 11 m/s.
            let behind = other([0.0, 0.0, -70.0], heading, speed, Some(0));
            v.join(1, &place, &roads, &[behind]);
            v.on.is_some()
        };
        assert!(joins(11.0, 0.0));
        assert!(!joins(27.0, 0.0), "101 m to slow down in");
        assert!(joins(27.0, 180.0), "driving away");
    }

    #[test]
    fn who_goes_first_at_an_intersection() {
        use Speed::{Medium, Slow};
        let plain = crossroads([Slow; 4], false);
        // Straight on from the south; arm 3 is on its right, arm 1 on its left.
        assert_eq!(first(&plain, [0, 2], [3, 1]), 1, "the one from the right");
        assert_eq!(first(&plain, [0, 2], [1, 3]), 0);
        let left = crossroads([Slow; 4], true);
        assert_eq!(first(&left, [0, 2], [3, 1]), 0, "yielding to the left");
        assert_eq!(first(&left, [0, 2], [1, 3]), 1);
        let main = crossroads([Medium, Slow, Medium, Slow], false);
        assert_eq!(first(&main, [0, 2], [3, 1]), 0, "the faster road");
        // The one turning left lets the oncoming one by.
        assert_eq!(first(&plain, [0, 1], [2, 0]), 1);
    }

    #[test]
    fn where_two_lanes_run_into_one_they_take_turns() {
        // Arm 1's way in comes to arm 0's line from beside it.
        let mut roads = crossroads([Speed::Slow; 4], false);
        let line = roads.edges[0].segments[0].lanes[0].point(1.0);
        roads.edges[1] = edge([5, 0], &[[-40.0, 0.0, -80.0], line], true);
        let links = roads.nodes[0].edges[0].1.clone();
        roads.nodes[0].edges.push((1, links));
        let surface = flat();
        let mut cars = [0, 1].map(|arm| {
            let mut v = coming(&roads, 0, 2, 30.0, 11.0);
            let length = roads.edges[arm].length;
            v.on = v.on.map(|on| OnLane {
                edge: arm,
                along: length - 30.0,
                ..on
            });
            let (at, way) = v.on.unwrap().pose(&roads).unwrap();
            v.d.car = Car::new(at, way[0].atan2(way[2]).to_degrees());
            v.d.car.speed = 11.0;
            v
        });
        let nearest = together(&mut cars, &roads, &surface, 10.0);
        assert!(nearest > 2.0 * BODY.half[1], "{nearest}");
        assert!(cars.iter().all(|v| v.turns >= 2), "both across");
    }

    #[test]
    fn cars_whose_ways_dont_meet_dont_wait() {
        let (roads, surface) = (crossroads([Speed::Slow; 4], false), flat());
        // Oncoming, both straight on.
        let mut cars = [
            coming(&roads, 0, 2, 50.0, 11.0),
            coming(&roads, 2, 0, 50.0, 11.0),
        ];
        for _ in 0..50 {
            together(&mut cars, &roads, &surface, 0.1);
            assert!(cars.iter().all(|v| v.d.car.speed > 10.9));
        }
    }

    #[test]
    fn a_car_waits_only_while_others_come_and_never_for_good() {
        let (roads, surface) = (crossroads([Speed::Slow; 4], false), flat());
        // One at each arm, straight on: each has one on its right.
        let mut cars: Vec<Vehicle> = (0..4)
            .map(|k| coming(&roads, k, (k + 2) % 4, 40.0, 11.0))
            .collect();
        let nearest = together(&mut cars, &roads, &surface, 30.0);
        assert!(nearest > 2.0 * BODY.half[0], "{nearest}");
        assert!(cars.iter().all(|v| v.turns >= 2), "all across");
        // One held up by what stands in its way leaves the others to go.
        let mut stuck = coming(&roads, 3, 1, 5.0, 0.0);
        stuck.road(&roads);
        stuck.crossings[0].granted = true;
        stuck.blocked = true;
        let mut v = coming(&roads, 0, 2, 5.0, 0.0);
        v.road(&roads);
        let mut cars = [stuck, v];
        give_way(&mut cars);
        assert_eq!(cars.map(|v| v.crossings[0].granted), [false, true]);
    }

    #[test]
    fn a_busy_crossroads_keeps_moving_and_nobody_touches() {
        let (roads, surface) = (crossroads([Speed::Slow; 4], false), flat());
        let mut cars: Vec<Vehicle> = (0..12)
            .map(|k| {
                let mut v = coming(
                    &roads,
                    k % 4,
                    (k + 1) % 4,
                    20.0 + 25.0 * (k / 4) as f32,
                    0.0,
                );
                v.id = (k as u128 + 1).to_le_bytes();
                v
            })
            .collect();
        for minute in 0..5 {
            let before: Vec<u8> = cars.iter().map(|v| v.turns).collect();
            let nearest = together(&mut cars, &roads, &surface, 60.0);
            assert!(nearest > 2.0 * BODY.half[0], "minute {minute}: {nearest}");
            for (k, (v, before)) in cars.iter().zip(before).enumerate() {
                assert!(
                    v.turns.wrapping_sub(before) > 1,
                    "car {k} stands, minute {minute}"
                );
            }
        }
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
                    loose: v.knocked.is_some(),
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
