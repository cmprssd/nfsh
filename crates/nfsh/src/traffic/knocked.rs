//! A traffic car knocked off its lane: it slides to rest as the driven car would, by its
//! own mass, tyres and body, then drives back to a lane or is left standing
//! (`docs/DECISIONS.md`, "Traffic is shoved and recovers").

use frostbite::roads::Roads;

use super::{HELD_UP, OnLane, Other, PATIENCE, Place, STEP, Vehicle, keeping, pick, runs_into};
use crate::drive::{Car, Input, STOPPED, Surface, TICK};
use crate::parked::Parked;
use crate::pursuit::{distance, toward};

/// Seconds after a blow before its driver brakes.
const STUNNED: f32 = 0.4;
/// How fast it still turns, degrees a second, when taken to be at rest.
pub(crate) const TURNS: f32 = 5.0;
/// Seconds it stands at rest before it drives back.
const GATHERS: f32 = 1.5;
/// How far, metres, it looks for a lane to drive back to.
const REACH: f32 = 40.0;
/// How much farther, metres, a lane driven the other way or a place behind it counts.
const ROUND: f32 = 15.0;
/// How fast it drives back, m/s, and how far ahead on the lane, metres, it steers for.
const RETURNS: f32 = 5.0;
const AIM: f32 = 6.0;
/// How near its lane, metres, and its way, degrees, it is back on it.
const BACK: f32 = 1.0;
const STRAIGHT: f32 = 15.0;
/// Seconds it gets nowhere before it backs up, how long it does, and how fast, m/s.
const STALLED: f32 = 2.0;
const BACKS: f32 = 1.5;
const BACKING: f32 = 3.0;
/// Seconds of driving after which it gives up and stands, and how long until it tries again
/// (what was in its way may have gone).
const GIVES_UP: f32 = 20.0;
const AGAIN: f32 = 15.0;
/// The least closing speed, m/s, that knocks a car already off its lane anew: two resting
/// against each other don't.
const BLOW: f32 = 0.5;

/// What a car off its lane is doing.
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct Knocked {
    /// Seconds since the blow, and at rest since.
    since: f32,
    still: f32,
    /// Where on the lane it drives back to it is; none until it has come to rest.
    to: Option<OnLane>,
    /// Seconds spent driving back, getting nowhere, and left to back up.
    tried: f32,
    stalled: f32,
    backing: f32,
}

/// The place `car` drives back to: the nearest of `places` in [`REACH`] with no wall
/// between, those going its way and ahead of it counted nearer.
fn way_back<'a>(places: &'a [Place], car: &Car, surface: &Surface) -> Option<&'a Place> {
    let (f, _) = car.axes();
    let up = |[x, y, z]: [f32; 3]| [x, y + 1.0, z];
    let mut near: Vec<(f32, &Place)> = (places.iter())
        .filter(|p| (p.at[1] - car.position[1]).abs() < 3.0)
        .map(|p| (distance(p.at, car.position), p))
        .filter(|(gap, _)| *gap <= REACH)
        .map(|(gap, p)| {
            let along = |v: [f32; 3]| v[0] * f[0] + v[2] * f[2];
            let ahead = along([0, 1, 2].map(|k| p.at[k] - car.position[k]));
            let behind = if ahead < 0.0 { ROUND } else { 0.0 };
            (gap + ROUND * (1.0 - along(p.way)) + behind, p)
        })
        .collect();
    near.sort_by(|a, b| a.0.total_cmp(&b.0));
    (near.into_iter().map(|(_, p)| p)).find(|p| surface.sees(up(car.position), up(p.at)))
}

impl Vehicle {
    /// Knocks it off its lane by a blow that closed at `closing` m/s.
    pub(super) fn knock(&mut self, closing: f32) {
        if self.knocked.is_none() {
            // As fast as it goes, so the engine doesn't hold it back as first gear would.
            self.d.car.gear = self.d.handling.powertrain.forward.min(127) as i8;
        } else if closing < BLOW {
            return;
        }
        self.knocked = Some(Knocked::default());
        (self.ended, self.blocked, self.waited) = (false, false, 0.0);
        self.crossings.clear();
    }

    /// One [`TICK`] off its lane: what it holds, then its tyres, the walls, the `parked`
    /// cars and its springs.
    pub(super) fn slide(
        &mut self,
        me: usize,
        (roads, places): (&Roads, &[Place]),
        surface: &Surface,
        others: &[Other],
        parked: Option<&mut Parked>,
    ) {
        let input = self.hold(me, (roads, places), surface, others);
        // Back on its lane: it drives on from the next tick.
        if self.knocked.is_none() {
            return;
        }
        let d = &mut self.d;
        d.car.step(&d.handling, input, TICK);
        d.car.collide(surface, &d.body, &d.handling);
        if let Some(parked) = parked {
            parked.meet(&mut d.meeting());
        }
        d.car.suspend(surface, &d.handling, d.ride, TICK);
        d.roll_wheels();
    }

    /// What its driver holds this tick: the brake until it is at rest, then what brings it
    /// back to a lane, if one is in reach.
    fn hold(
        &mut self,
        me: usize,
        (roads, places): (&Roads, &[Place]),
        surface: &Surface,
        others: &[Other],
    ) -> Input {
        let Some(mut k) = self.knocked else {
            return Input::default();
        };
        k.since += TICK;
        let car = self.d.car;
        let input = if let Some(to) = k.to.filter(|_| !self.ended) {
            self.drive_back(&mut k, to, me, roads, others)
        } else {
            let moves = car.speed.abs() >= STOPPED;
            if moves || car.slide.abs() >= STOPPED || car.yaw_rate.abs() >= TURNS {
                k.still = 0.0;
            } else {
                k.still += TICK;
            }
            if k.still > if self.ended { AGAIN } else { GATHERS } {
                k.to = way_back(places, &car, surface).map(|p| p.on);
                self.ended = k.to.is_none();
                (k.still, k.tried, k.stalled, k.backing) = (0.0, 0.0, 0.0, 0.0);
            }
            Input {
                // Held at a stop, the brake would put it in reverse.
                brake: f32::from(u8::from(moves && k.since > STUNNED)),
                ..Input::default()
            }
        };
        // Unless that brought it back to its lane.
        if self.knocked.is_some() {
            self.knocked = Some(k);
        }
        input
    }

    /// Drives back to the lane at `to`, keeping its distance and backing up where it gets
    /// nowhere; back on the lane once on its line and its way.
    fn drive_back(
        &mut self,
        k: &mut Knocked,
        mut to: OnLane,
        me: usize,
        roads: &Roads,
        others: &[Other],
    ) -> Input {
        let car = self.d.car;
        // The point of the lane beside it, or the one it first comes to.
        let (id, turns) = (self.id, &mut self.turns);
        let beside = loop {
            let Some((p, way)) = to.pose(roads) else {
                break None;
            };
            let past = (car.position[0] - p[0]) * way[0] + (car.position[2] - p[2]) * way[2];
            if past <= 0.0 {
                break Some((p, way, past));
            }
            if !to.advance(roads, past.max(0.1), |ways| pick(&id, turns, ways)) {
                break None;
            }
        };
        let Some((p, way, past)) = beside.filter(|_| k.tried < GIVES_UP) else {
            self.ended = true;
            return Input::default();
        };
        k.to = Some(to);
        let (f, _) = car.axes();
        let off = [car.position[0] - p[0], car.position[2] - p[2]];
        let straight = f[0] * way[0] + f[2] * way[2] > STRAIGHT.to_radians().cos();
        if past > -BACK && off[0].hypot(off[1]) < BACK && straight && car.speed >= 0.0 {
            (self.on, self.aside, self.knocked) = (Some(to), off, None);
            self.waited = 0.0;
            (self.d.car.slide, self.d.car.yaw_rate) = (0.0, 0.0);
            return Input::default();
        }

        let wanted = self.clear(me, f, others).min(RETURNS);
        // At rest it lets those coming up behind it by first, for a while.
        let lets_by = car.speed.abs() < STOPPED
            && self.waited < PATIENCE
            && (others.iter())
                .filter(|o| o.k != Some(me) && !o.loose && o.car.speed > HELD_UP)
                .any(|o| runs_into(o, &car, &self.d.body));
        let held = lets_by || wanted < STOPPED;
        self.waited = if held { self.waited + TICK } else { 0.0 };
        if !held || k.backing > 0.0 {
            k.tried += TICK;
        }
        let aim = {
            let (mut on, mut turns) = (to, self.turns);
            let on_it = on.advance(roads, AIM, |ways| pick(&id, &mut turns, ways));
            on.pose(roads).filter(|_| on_it).map_or(p, |(p, _)| p)
        };
        if k.backing > 0.0 {
            k.backing -= TICK;
            let room = self.clear(me, f.map(|v| -v), others) > STOPPED;
            return Input {
                brake: if room && car.speed > -BACKING {
                    0.5
                } else {
                    0.0
                },
                // Its nose comes round to where it is going.
                steer: -toward(&car, &self.d.handling, aim, 0.0).steer,
                ..Input::default()
            };
        }
        let gets_on = car.speed.abs() >= STOPPED || lets_by;
        k.stalled = if gets_on { 0.0 } else { k.stalled + TICK };
        if k.stalled > STALLED {
            (k.stalled, k.backing) = (0.0, BACKS);
        }
        let wanted = if lets_by { 0.0 } else { wanted };
        toward(&car, &self.d.handling, aim, wanted)
    }

    /// The fastest it may go straight along `way`, m/s, to stop short of each of `others`.
    fn clear(&self, me: usize, way: [f32; 3], others: &[Other]) -> f32 {
        let (car, body) = (&self.d.car, &self.d.body);
        let mut most = f32::INFINITY;
        for o in others.iter().filter(|o| o.k != Some(me)) {
            let steps = (0..4).map(|n| n as f32 * STEP);
            let keep = steps.filter_map(|s| {
                let p = [0, 1, 2].map(|k| car.position[k] + way[k] * s);
                keeping((body, car.speed.abs()), s, (p, way), o, true)
            });
            most = keep.fold(most, f32::min);
        }
        most
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::{BODY, START, coming, corner, crossroads, edge, flat, vehicle};
    use super::super::{Traffic, drive, places};
    use super::*;
    use crate::drive::tests::{chased_by, ground, gtr, quads, still};
    use crate::drive::{Driving, Meeting};
    use frostbite::roads::Speed;
    use nfsh_render::scene::Shading;

    /// 90 m of road up +z from -50, going on to a stub so cars join it.
    fn road() -> Roads {
        let mut roads = corner();
        roads.edges[0] = edge([0, 1], &[[0.0, 0.0, -50.0], [0.0, 0.0, 40.0]], true);
        roads.edges[1] = edge([1, 2], &[[0.0, 0.0, 40.0], [0.0, 0.0, 95.0]], true);
        roads
    }

    fn at(along: f32) -> OnLane {
        OnLane { along, ..START }
    }

    /// Ticks `cars` for `seconds`, `player` far off, calling `seen` after each tick.
    fn run(
        cars: &mut [Vehicle],
        (roads, places): (&Roads, &[Place]),
        surface: &Surface,
        seconds: f32,
        mut seen: impl FnMut(&[Vehicle]),
    ) {
        let handling = gtr();
        let mut far = Car::new([0.0, 500.0, 0.0], 0.0);
        for _ in 0..(seconds / TICK) as usize {
            let player = Meeting {
                car: &mut far,
                body: &BODY,
                handling: &handling,
            };
            drive(cars, (roads, places), surface, &mut [player], None);
            seen(cars);
        }
    }

    #[test]
    fn a_hit_shares_the_momentum_by_mass() {
        let (roads, surface, handling) = (road(), flat(), gtr());
        let mut cars = [vehicle(&roads, at(50.0), 0.0)];
        cars[0].d.handling.mass = handling.mass / 2.0;
        // Nose to tail, 1 cm into it, at 15 m/s.
        let mut car = Car::new([0.0, 0.0, -3.99], 0.0);
        car.speed = 15.0;
        let player = Meeting {
            car: &mut car,
            body: &BODY,
            handling: &handling,
        };
        drive(&mut cars, (&roads, &[]), &surface, &mut [player], None);
        // Twice its mass: (15 · 2 ∓ 0.125 · 15 · (1, 2)) / 3.
        let hit = cars[0].d.car.speed;
        assert!((car.speed - 9.375).abs() < 0.1, "{}", car.speed);
        assert!((hit - 11.25).abs() < 0.1, "{hit}");
        assert!(cars[0].knocked.is_some());
    }

    /// The player 60 m up the road, a traffic car of `mass` kg standing on it.
    fn ahead_of_traffic(mass: f32) -> Driving {
        let roads = road();
        let mut v = vehicle(&roads, at(50.0), 0.0);
        v.d.handling.mass = mass;
        let mut d = still();
        d.surface = flat().into();
        d.car = Car::new([0.0, 0.0, 60.0], 0.0);
        d.traffic = Some(Traffic {
            all: Vec::new(),
            kept_at: None,
            places: Vec::new(),
            roads,
            cars: vec![v],
            look: f32::MAX,
            looks: 0,
        });
        d
    }

    /// One coming up behind that traffic car at 15 m/s.
    fn rammer() -> Driving {
        let mut d = still();
        d.surface = flat().into();
        d.car = Car::new([0.0, 0.0, -6.0], 0.0);
        d.car.speed = 15.0;
        d
    }

    /// The speeds of the rammer (`whose`) and the traffic car, right before they touch and
    /// right after.
    fn rammed(mut d: Driving, whose: impl Fn(&Driving) -> f32) -> [[f32; 2]; 2] {
        let speeds = |d: &Driving| [whose(d), d.traffic.as_ref().unwrap().cars[0].d.car.speed];
        for _ in 0..(1.0 / TICK) as usize {
            let before = speeds(&d);
            d.step(Input::default(), TICK);
            if d.traffic.as_ref().unwrap().cars[0].knocked.is_some() {
                return [before, speeds(&d)];
            }
        }
        panic!("they never touched");
    }

    #[test]
    fn a_chasing_cop_shoves_it_and_is_slowed_by_its_mass() {
        let hit = |mass| {
            let mut d = ahead_of_traffic(mass);
            d.cops = Some(Box::new(chased_by(rammer())));
            rammed(d, |d| d.cops.as_ref().unwrap().cars[0].1.car.speed)
        };
        shoved_by_mass(hit(1490.0), hit(3000.0));
    }

    #[test]
    fn a_rival_shoves_it_and_is_slowed_by_its_mass() {
        let hit = |mass| {
            let mut d = ahead_of_traffic(mass);
            let race = crate::race::tests::sprint();
            d.rivals.push(crate::race::Rival {
                d: rammer(),
                follow: crate::race::Follower::new(&race),
                run: crate::race::Run::new(race),
                unstick: Default::default(),
                recover: Default::default(),
            });
            rammed(d, |d| d.rivals[0].d.car.speed)
        };
        shoved_by_mass(hit(1490.0), hit(3000.0));
    }

    /// A GT-R's 1,740 kg into a car of 1,490 kg and a van of 3,000: each blow keeps the
    /// momentum and gives an eighth of the closing speed back, so the van slows it more.
    fn shoved_by_mass(car: [[f32; 2]; 2], van: [[f32; 2]; 2]) {
        for ([[a, b], after], mass) in [(car, 1490.0), (van, 3000.0)] {
            let (both, closing) = (1740.0 + mass, a - b);
            assert!(closing > 14.0, "{closing}");
            let together = (1740.0 * a + mass * b) / both;
            let expected = [
                together - closing / 8.0 * mass / both,
                together + closing / 8.0 * 1740.0 / both,
            ];
            for k in 0..2 {
                assert!(
                    (after[k] - expected[k]).abs() < 0.2,
                    "{after:?}, {expected:?}"
                );
            }
        }
        assert!(van[1][0] < car[1][0] - 2.0, "{van:?}, {car:?}");
    }

    #[test]
    fn it_stops_behind_a_cop_or_rival_standing_in_its_lane() {
        let (roads, surface, handling) = (road(), flat(), gtr());
        let mut cars = [vehicle(&roads, at(10.0), 11.0)];
        // The player far off, the other standing 50 m on.
        let mut far = Car::new([0.0, 500.0, 0.0], 0.0);
        let mut other = Car::new([0.0, 0.0, 10.0], 0.0);
        for _ in 0..(15.0 / TICK) as usize {
            let mut free = [&mut far, &mut other].map(|car| Meeting {
                car,
                body: &BODY,
                handling: &handling,
            });
            drive(&mut cars, (&roads, &[]), &surface, &mut free, None);
        }
        // Two half cars and 3 m of room short of it.
        let z = cars[0].d.car.position[2];
        assert!(cars[0].knocked.is_none() && (z - 3.0).abs() < 0.5, "{z}");
        assert_eq!(other.position, [0.0, 0.0, 10.0]);
    }

    #[test]
    fn it_shoves_a_parked_car_and_stops_behind_one_left_on_its_lane() {
        use crate::parked::tests::{parked, z};
        let (roads, surface) = (road(), std::sync::Arc::new(flat()));
        let mut far = Driving {
            car: Car::new([0.0, 500.0, 0.0], 0.0),
            ..still()
        };
        let mut ticks = |cars: &mut [Vehicle], p: &mut Parked| {
            for _ in 0..(15.0 / TICK) as usize {
                let free = &mut [far.meeting()];
                p.tick(&surface, []);
                drive(cars, (&roads, &[]), &surface, free, Some(&mut *p));
            }
        };
        // One never shoved stands beside the lane: traffic doesn't look at it.
        let mut p = parked(&surface, 1490.0, &[10.0]);
        let mut cars = [vehicle(&roads, at(10.0), 11.0)];
        ticks(&mut cars, &mut p);
        assert!(cars[0].knocked.is_none() && z(&p, 0) == 10.0);
        // Knocked into it, the traffic car shoves it.
        let mut cars = [vehicle(&roads, at(50.0), 15.0)];
        cars[0].knock(15.0);
        ticks(&mut cars, &mut p);
        let left = z(&p, 0);
        assert!(left > 11.0, "{left}");
        // The next one up the lane waits behind it, 3 m short of it.
        let mut cars = [vehicle(&roads, at(10.0), 11.0)];
        ticks(&mut cars, &mut p);
        let at = cars[0].d.car.position[2];
        assert!(cars[0].knocked.is_none(), "{at}");
        assert!((at - (left - 7.0)).abs() < 0.5, "{at}, {left}");
        assert_eq!(z(&p, 0), left);
    }

    #[test]
    fn it_slides_to_rest_and_drives_back_to_its_lane() {
        let (roads, surface) = (road(), flat());
        let mut cars = [vehicle(&roads, at(10.0), 8.0)];
        cars[0].knock(8.0);
        (cars[0].d.car.slide, cars[0].d.car.yaw_rate) = (9.0, 60.0);
        let (mut rested, mut off, mut back) = (false, 0.0f32, None);
        let (mut last, mut t) = (cars[0].d.car.position, 0.0);
        run(
            &mut cars,
            (&roads, &places(&roads)),
            &surface,
            14.0,
            |cars| {
                let v = &cars[0];
                t += TICK;
                let p = v.d.car.position;
                assert!(distance(p, last) < 0.15, "a jump from {last:?} to {p:?}");
                last = p;
                off = off.max(p[0].abs());
                rested |= v.knocked.is_some_and(|k| k.still > 1.0);
                if v.knocked.is_none() && back.is_none() {
                    back = Some(t);
                }
            },
        );
        let v = &cars[0];
        assert!(rested && off > 1.5, "{rested}, {off} m off");
        assert!(back.is_some(), "still off: {:?}, {:?}", v.d.car, v.knocked);
        assert!(v.d.car.position[0].abs() < 0.3, "{:?}", v.d.car.position);
        assert!(!v.ended && v.d.car.speed > 5.0, "{}", v.d.car.speed);
    }

    #[test]
    fn it_turns_round_to_a_lane_behind_it() {
        let (roads, surface) = (road(), flat());
        let mut v = vehicle(&roads, at(20.0), 0.0);
        v.d.car = Car::new([4.0, 0.0, -25.0], 180.0);
        v.knock(5.0);
        let mut cars = [v];
        run(&mut cars, (&roads, &places(&roads)), &surface, 16.0, |_| ());
        let v = &cars[0];
        assert!(v.knocked.is_none() && !v.ended, "{:?}", v.d.car);
    }

    #[test]
    fn a_wall_stops_it_and_it_backs_off() {
        // A wall along the road, 5 m to the side it is shoved to, facing it.
        let wall = [
            [-5.0, 0.0, -90.0],
            [-5.0, 0.0, 90.0],
            [-5.0, 3.0, 90.0],
            [-5.0, 3.0, -90.0],
        ];
        let scene = quads(&[ground(), (wall, Shading::Colour)]);
        let (roads, surface) = (road(), Surface::new(&scene, [0.0; 2], 200.0));
        let mut v = vehicle(&roads, at(20.0), 0.0);
        v.d.car = Car::new(v.d.car.position, -90.0);
        v.d.car.speed = 14.0;
        v.knock(14.0);
        let mut cars = [v];
        let (mut nearest, mut back) = (f32::MAX, false);
        run(
            &mut cars,
            (&roads, &places(&roads)),
            &surface,
            20.0,
            |cars| {
                nearest = nearest.min(cars[0].d.car.position[0] + 5.0);
                back |= cars[0].knocked.is_none();
            },
        );
        // Nose on, half its length off the wall.
        assert!((1.0..2.3).contains(&nearest), "{nearest}");
        assert!(back, "{:?}", cars[0].d.car);
    }

    #[test]
    fn with_no_lane_in_reach_it_stands() {
        let (roads, surface) = (road(), flat());
        let mut v = vehicle(&roads, at(10.0), 0.0);
        v.d.car = Car::new([80.0, 0.0, 0.0], 0.0);
        v.knock(5.0);
        let mut cars = [v];
        run(&mut cars, (&roads, &places(&roads)), &surface, 10.0, |_| ());
        let v = &cars[0];
        assert!(v.ended && v.knocked.is_some());
        assert!(distance(v.d.car.position, [80.0, 0.0, 0.0]) < 0.1);
        // Leaning on it isn't a blow; another blow has it look for a lane again.
        let mut v = cars;
        v[0].knock(0.1);
        assert!(v[0].ended);
        v[0].knock(3.0);
        assert!(!v[0].ended);
    }

    #[test]
    fn given_up_it_tries_again() {
        let (roads, surface) = (road(), flat());
        let mut v = vehicle(&roads, at(10.0), 0.0);
        v.knock(5.0);
        v.ended = true;
        let mut cars = [v];
        run(
            &mut cars,
            (&roads, &places(&roads)),
            &surface,
            14.0,
            |cars| {
                assert!(cars[0].ended);
            },
        );
        run(&mut cars, (&roads, &places(&roads)), &surface, 4.0, |_| ());
        assert!(cars[0].knocked.is_none() && !cars[0].ended);
    }

    #[test]
    fn it_shoves_the_car_it_slides_into() {
        let (roads, surface) = (road(), flat());
        let mut cars = [
            vehicle(&roads, at(30.0), 0.0),
            vehicle(&roads, at(24.0), 0.0),
        ];
        cars[1].knock(10.0);
        cars[1].d.car.speed = 10.0;
        run(&mut cars, (&roads, &places(&roads)), &surface, 0.5, |_| ());
        assert!(cars[0].knocked.is_some());
        assert!(cars[0].d.car.speed > 2.0, "{}", cars[0].d.car.speed);
    }

    #[test]
    fn a_wreck_at_an_intersection_doesnt_stop_the_others_for_good() {
        let (roads, surface) = (crossroads([Speed::Slow; 4], false), flat());
        // It stands past the middle, in the way of the one from the south only, which
        // stops behind it on the intersection, just short of the line of the one from the
        // east, whose way its own crosses.
        let mut wreck = coming(&roads, 0, 2, 1.0, 0.0);
        wreck.d.car = Car::new([-2.0, 0.0, 5.5], 0.0);
        wreck.knock(5.0);
        wreck.ended = true; // with no lane to go back to
        let mut cars = [
            wreck,
            coming(&roads, 0, 2, 20.0, 11.0),
            coming(&roads, 3, 1, 60.0, 11.0),
            coming(&roads, 2, 0, 40.0, 11.0),
        ];
        let turns = cars.each_ref().map(|v| v.turns);
        let mut nearest = f32::MAX;
        run(&mut cars, (&roads, &[]), &surface, 60.0, |cars| {
            for (k, a) in cars.iter().enumerate() {
                for b in &cars[k + 1..] {
                    let gap = distance(a.d.car.position, b.d.car.position);
                    nearest = nearest.min(gap);
                }
            }
        });
        assert!(nearest > 2.0 * BODY.half[0], "they touch: {nearest}");
        let went = [2, 3].map(|k| cars[k].turns - turns[k]);
        let held = cars[1].d.car.position;
        assert!(went.iter().all(|&n| n >= 2), "{went:?}, behind it {held:?}");
        assert!(cars[1].knocked.is_none() && cars[1].d.car.speed < 0.1);
    }

    #[test]
    fn one_left_behind_leaves_the_road_and_comes_back_on_a_lane() {
        let (roads, surface) = (road(), flat());
        let mut v = vehicle(&roads, at(10.0), 0.0);
        v.knock(5.0);
        v.ended = true;
        let mut traffic = Traffic {
            all: Vec::new(),
            kept_at: None,
            places: places(&roads),
            roads,
            cars: vec![v],
            look: 0.0,
            looks: 0,
        };
        // Facing away from it.
        let (mut car, handling) = (Car::new([0.0, 0.0, 30.0], 0.0), gtr());
        let player = Meeting {
            car: &mut car,
            body: &BODY,
            handling: &handling,
        };
        traffic.tick(&surface, &mut [player], None, 0.0);
        assert!(traffic.cars[0].knocked.is_none());
    }
}
