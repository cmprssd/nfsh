//! `view --drive`: Heat's parked cars along the streets near the start, each the
//! traffic car its spot names or one picked for it, painted from its palette, shoved by
//! what hits it; in a drive that streams the world, stood again on the spots the player
//! reaches (`docs/DECISIONS.md`, "Parked cars", "Parked cars are shoved", "Parked cars come
//! and go").

use std::collections::HashMap;
use std::sync::Arc;

use frostbite::carshaders;
use frostbite::level::Transform;
use frostbite::mesh::Meshes;
use frostbite::parked::{self, Spot};
use frostbite::store::Store;
use frostbite::vehicle;
use nfsh_render::cull::Bounds;
use nfsh_render::scene::{Instance, Scene};

use crate::drive::{
    Body, Car, Driving, Input, Meeting, PARKED_DEPTH, STOPPED, Surface, TICK, drawn,
};
use crate::traffic::{self, TURNS, UNNOTICED, View};

/// How far from the start, metres, the parked cars are placed.
pub const PLACED_WITHIN: f32 = 400.0;

/// How many parked cars are placed at most, the nearest first: each is a car's
/// meshes drawn, read once a spot.
pub const MOST: usize = 32;

/// How many parked cars a drive that streams the world has, at least: those the start
/// leaves over wait out of sight for a spot.
pub const POOL: usize = 24;

/// How far from the player, metres, a parked car is taken away: past [`PLACED_WITHIN`], so
/// turning about doesn't move it twice.
const LEFT: f32 = 450.0;

/// Seconds between two looks for a spot to stand a car on, one a look.
const LOOK: f32 = 0.1;

/// How near a spot, metres, a car driven or shoved there keeps it empty (one in the next bay,
/// 3 m off, doesn't).
const TAKEN: f32 = 6.0;

/// Seconds a shoved car has been at rest, its springs settling, before it is left alone.
const SETTLES: f32 = 1.0;

/// How fast, m/s, a touch must set a car at rest going for it to count as a shove.
const NUDGE: f32 = 0.1;

/// One parked car.
struct Standing {
    d: Driving,
    /// Which traffic car it is.
    name: &'static str,
    /// The spot it was parked on, by its index; none for one out of sight, which nothing meets.
    spot: Option<usize>,
    /// Whether it was shoved off where it was parked.
    shoved: bool,
    /// Whether it is somewhere else than first drawn.
    moved: bool,
    /// Seconds it has been at rest; moved no more from [`SETTLES`] on.
    still: f32,
}

impl Standing {
    /// `d`, a `name`, as it was parked on `spot`, its springs at rest on the ground under it.
    fn new(d: Driving, name: &'static str, spot: Option<usize>, surface: &Surface) -> Self {
        let mut s = Self {
            d,
            name,
            spot,
            shoved: false,
            moved: false,
            still: SETTLES,
        };
        s.rest(surface);
        s
    }

    /// Lets its springs come to rest on the ground under it.
    fn rest(&mut self, surface: &Surface) {
        let d = &mut self.d;
        for _ in 0..(SETTLES / TICK) as usize {
            d.car.suspend(surface, &d.handling, d.ride, TICK);
        }
        d.world = drawn(&d.car, d.ride);
    }

    /// Parks it on the spot `k`, at `at`.
    fn park(&mut self, k: usize, at: &Transform, surface: &Surface) {
        self.d.put(at.trans, heading(at));
        (self.spot, self.shoved, self.moved) = (Some(k), false, true);
        self.still = SETTLES;
        self.rest(surface);
    }

    /// Takes it out of sight, for another spot.
    fn leave(&mut self) {
        (self.spot, self.shoved, self.moved) = (None, false, true);
        self.still = SETTLES;
    }

    /// Its instances where it is now, or out of sight.
    fn instances(&self) -> Vec<(usize, Instance, Bounds)> {
        let mut own = self.d.instances();
        if self.spot.is_none() {
            for (_, instance, _) in &mut own {
                // The translation's y.
                instance[7] -= PARKED_DEPTH;
            }
        }
        own
    }

    /// Whether it still moves.
    fn moves(&self) -> bool {
        self.still < SETTLES
    }

    /// One [`TICK`] of a shoved car: its brakes held, its tyres, the walls and its
    /// springs; once slow enough it is at rest.
    fn slide(&mut self, surface: &Surface) {
        let d = &mut self.d;
        let moves = d.car.speed.abs() >= STOPPED;
        let input = Input {
            // Held at a stop, the brake would put it in reverse.
            brake: f32::from(u8::from(moves)),
            ..Input::default()
        };
        d.car.step(&d.handling, input, TICK);
        d.car.collide(surface, &d.body, &d.handling);
        let car = &mut d.car;
        if car.speed.abs() < STOPPED && car.slide.abs() < STOPPED && car.yaw_rate.abs() < TURNS {
            (car.speed, car.slide, car.yaw_rate) = (0.0, 0.0, 0.0);
            car.accel = [0.0; 2];
            self.still += TICK;
        } else {
            self.still = 0.0;
        }
        car.suspend(surface, &d.handling, d.ride, TICK);
        d.roll_wheels();
    }

    /// `other` meeting it, shoving it if they touch: how fast they closed, m/s.
    fn meet(&mut self, other: Meeting) -> Option<f32> {
        let before = self.d.car;
        let hit = traffic::meet(other, self.d.meeting())?;
        self.shove(&before);
        Some(hit.closing)
    }

    /// Lets it slide after a touch that moved it on from `before`; one at rest that is only
    /// leant on stays at rest.
    fn shove(&mut self, before: &Car) {
        let car = self.d.car;
        let moved = crate::pursuit::distance(car.position, before.position);
        if car.speed.hypot(car.slide) > NUDGE || moved > NUDGE * TICK {
            (self.shoved, self.moved, self.still) = (true, true, 0.0);
        } else if !self.moves() {
            self.d.car = *before;
        }
    }
}

/// The parked cars placed for a drive.
pub struct Parked {
    cars: Vec<Standing>,
    /// Every spot of the level, the nearest to the start first; none in a drive that doesn't
    /// stream the world, whose cars stay where they were placed.
    spots: Vec<Spot>,
    /// Seconds to the next look for a spot.
    look: f32,
}

/// The way a car on a spot at `at` faces, degrees.
fn heading(at: &Transform) -> f32 {
    at.forward[0].atan2(at.forward[2]).to_degrees()
}

/// Of `spots`, nearest to `start` first, those within [`PLACED_WITHIN`] of it (in plan), at
/// most [`MOST`].
fn near(spots: &[Spot], start: [f32; 3]) -> &[Spot] {
    let gap = |s: &Spot| crate::pursuit::distance(s.transform.trans, start);
    let within = spots.partition_point(|s| gap(s) <= PLACED_WITHIN);
    &spots[..within.min(MOST)]
}

impl Parked {
    /// Reads Heat's parked car spots and places a car on each one [`near`] `start` that
    /// has ground under it in `surface`; none read, `Err`. A car or spot that can't be
    /// drawn is left out (said on stderr). A drive that `streams` the world gets [`POOL`]
    /// cars at least, for the spots it reaches ([`Parked::follow`]).
    pub fn place(
        store: &Store,
        scene: &mut Scene,
        surface: &Arc<Surface>,
        start: [f32; 3],
        streams: bool,
    ) -> Result<Self, String> {
        let started = std::time::Instant::now();
        let mut all = parked::spots(store).map_err(|e| e.to_string())?;
        let gap = |s: &Spot| crate::pursuit::distance(s.transform.trans, start);
        all.sort_by(|a, b| gap(a).total_cmp(&gap(b)));
        let spots = near(&all, start);
        let mut meshes = Meshes::new(store).map_err(|e| e.to_string())?;
        let mut shaders = carshaders::Shaders::read(store)
            .inspect_err(|e| eprintln!("  parked cars: no car shaders ({e})"))
            .ok();
        let mut models: HashMap<&str, Option<(vehicle::Car, Vec<parked::Paint>)>> = HashMap::new();
        // A `name` painted by `id` on the spot `k` at `at`, or waiting out of sight there.
        let mut add = |scene: &mut Scene, name, id: &[u8; 16], k, at: &Transform| {
            let model = models.entry(name).or_insert_with(|| {
                let car = vehicle::read(store, name)
                    .inspect_err(|e| eprintln!("  parked cars: {name} not drawn ({e})"))
                    .ok()?;
                let palette = parked::palette(store, name).unwrap_or_else(|e| {
                    eprintln!("  parked cars: {name} keeps its own paint ({e})");
                    Vec::new()
                });
                Some((car, palette))
            });
            let (car, palette) = model.as_ref()?;
            let mut car = car.clone();
            car.paint = parked::paint_of(id, palette).or(car.paint);
            let d = Driving::placed_with(
                &mut meshes,
                shaders.as_mut(),
                scene,
                &car,
                surface.clone(),
                at.trans,
                heading(at),
            )
            .inspect_err(|e| eprintln!("  parked cars: {name} not drawn ({e})"))
            .ok()?;
            let standing = Standing::new(d, name, k, surface);
            // Drawn as it stands from the first frame: it is moved only once shoved or
            // parked elsewhere.
            for (i, instance, _) in standing.instances() {
                if let Some(at) = scene.instances.get_mut(i) {
                    *at = instance;
                }
            }
            Some(standing)
        };
        let mut cars = Vec::new();
        for (k, s) in spots.iter().enumerate() {
            let [x, y, z] = s.transform.trans;
            // A spot over no ground loaded (past the zones) is left empty.
            if surface.height(x, z, y + 2.0).is_some() {
                cars.extend(add(scene, parked::car_of(s), &s.id, Some(k), &s.transform));
            }
        }
        let parked = cars.len();
        if streams {
            let waiting = Transform {
                trans: start,
                ..Transform::IDENTITY
            };
            let names = vehicle::TRAFFIC_CARS.into_iter().cycle();
            for (k, name) in (parked..POOL).zip(names) {
                let id = (k as u128 + 1).to_le_bytes();
                cars.extend(add(scene, name, &id, None, &waiting));
            }
        }
        let kinds = models.values().filter(|m| m.is_some()).count();
        eprintln!(
            "  parked cars: {parked} of {} spots within {PLACED_WITHIN:.0} m, {} waiting, {kinds} models, placed in {:.2} s",
            spots.len(),
            cars.len() - parked,
            started.elapsed().as_secs_f64()
        );
        Ok(Self {
            cars,
            spots: if streams { all } else { Vec::new() },
            look: 0.0,
        })
    }

    /// One [`TICK`] of the spots round the player, the first of the cars driven `free`ly, its
    /// camera swung `orbit` round it. Every [`LOOK`], the cars it left behind are taken away
    /// and the nearest empty spot in reach that has ground under it in `surface` gets one,
    /// out of its view or too far to notice.
    pub fn follow(&mut self, surface: &Surface, free: &[Meeting], orbit: f32) {
        self.look -= TICK;
        if self.spots.is_empty() || self.look > 0.0 {
            return;
        }
        self.look = LOOK;
        let Some(player) = free.first().map(|m| &*m.car) else {
            return;
        };
        let gap = |at: [f32; 3]| crate::pursuit::distance(at, player.position);
        for s in self.cars.iter_mut().filter(|s| s.spot.is_some()) {
            if gap(s.d.car.position) > LEFT {
                s.leave();
            }
        }
        let standing = || self.cars.iter().filter(|s| s.spot.is_some());
        let clear = |at: [f32; 3]| {
            (free.iter().map(|m| &*m.car))
                .chain(self.shoved().map(|(car, _)| car))
                .all(|c| crate::pursuit::distance(c.position, at) >= TAKEN)
        };
        let mut open: Vec<(f32, usize)> = (self.spots.iter().enumerate())
            .map(|(k, s)| (gap(s.transform.trans), k))
            .filter(|&(gap, k)| gap <= PLACED_WITHIN && standing().all(|s| s.spot != Some(k)))
            .collect();
        open.sort_by(|a, b| a.0.total_cmp(&b.0));
        let view = View::of(player, orbit);
        let found = open.into_iter().find_map(|(gap, k)| {
            let spot = &self.spots[k];
            let at = spot.transform.trans;
            let car = self.waiting(spot)?;
            let fits = clear(at)
                && surface.height(at[0], at[2], at[1] + 2.0).is_some()
                && (gap >= UNNOTICED[0] || !view.sees(surface, at));
            fits.then_some((car, k))
        });
        if let Some((car, k)) = found {
            self.cars[car].park(k, &self.spots[k].transform, surface);
        }
    }

    /// The car out of sight that `spot` gets: the one picked for it, or any if it names none.
    fn waiting(&self, spot: &Spot) -> Option<usize> {
        let name = parked::car_of(spot);
        let mut waiting = (self.cars.iter().enumerate()).filter(|(_, s)| s.spot.is_none());
        let own = waiting.clone().find(|(_, s)| s.name == name);
        let any = || waiting.next().filter(|_| spot.car.is_none());
        own.or_else(any).map(|(k, _)| k)
    }

    /// One [`TICK`]: the shoved ones slide on and shove those they run into, then each
    /// car driven `free`ly (the player, the cops, the rivals) shoves the ones it touches.
    pub fn tick<'a>(&mut self, surface: &Surface, free: impl IntoIterator<Item = Meeting<'a>>) {
        for s in self.cars.iter_mut().filter(|s| s.moves()) {
            s.slide(surface);
        }
        if self.cars.iter().any(Standing::moves) {
            for k in 1..self.cars.len() {
                let (before, rest) = self.cars.split_at_mut(k);
                let a = &mut rest[0];
                for b in before {
                    let before = a.d.car;
                    let both = a.spot.is_some() && b.spot.is_some();
                    if both && (a.moves() || b.moves()) && b.meet(a.d.meeting()).is_some() {
                        a.shove(&before);
                    }
                }
            }
        }
        for mut m in free {
            self.meet(&mut m);
        }
    }

    /// The ground under them is now `surface`'s.
    pub fn stand_on(&mut self, surface: &Arc<Surface>) {
        for s in &mut self.cars {
            s.d.surface = surface.clone();
        }
    }

    /// `other` shoving each parked car it touches, by both masses.
    pub fn meet(&mut self, other: &mut Meeting) {
        for s in self.cars.iter_mut().filter(|s| s.spot.is_some()) {
            s.meet(other.again());
        }
    }

    /// As [`Parked::meet`], of those no longer where they were parked: how fast it closed
    /// on the last it touched, m/s.
    pub fn meet_shoved(&mut self, other: &mut Meeting) -> Option<f32> {
        let shoved = self.cars.iter_mut().filter(|s| s.shoved);
        shoved.filter_map(|s| s.meet(other.again())).last()
    }

    /// Those no longer where they were parked.
    pub fn shoved(&self) -> impl Iterator<Item = (&Car, &Body)> {
        let shoved = self.cars.iter().filter(|s| s.shoved);
        shoved.map(|s| (&s.d.car, &s.d.body))
    }

    /// The shoved ones' places drawn caught up with where they slid.
    pub fn settle(&mut self) {
        for s in self.cars.iter_mut().filter(|s| s.shoved) {
            s.d.world = drawn(&s.d.car, s.d.ride);
        }
    }

    /// The instances, where they are now, of each car no longer as first drawn.
    pub fn instances(&self) -> Vec<(usize, Instance, Bounds)> {
        let moved = self.cars.iter().filter(|s| s.moved);
        moved.flat_map(Standing::instances).collect()
    }

    /// Those in sight.
    #[cfg(test)]
    pub(crate) fn standing(&self) -> impl Iterator<Item = &Car> {
        let standing = self.cars.iter().filter(|s| s.spot.is_some());
        standing.map(|s| &s.d.car)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    fn spot(x: f32, z: f32) -> Spot {
        Spot {
            id: [x as u8; 16],
            transform: Transform {
                trans: [x, 0.0, z],
                ..Transform::IDENTITY
            },
            car: None,
        }
    }

    #[test]
    fn the_nearest_spots_within_reach_are_placed() {
        let spots = [
            spot(10.0, 0.0),
            spot(0.0, -50.0),
            spot(300.0, 0.0),
            spot(0.0, 500.0),
        ];
        let near = near(&spots, [0.0, 0.0, 0.0]);
        let at: Vec<[f32; 3]> = near.iter().map(|s| s.transform.trans).collect();
        assert_eq!(
            at,
            vec![[10.0, 0.0, 0.0], [0.0, 0.0, -50.0], [300.0, 0.0, 0.0]]
        );
        let many: Vec<Spot> = (0..100).map(|k| spot(k as f32, 0.0)).collect();
        assert_eq!(super::near(&many, [0.0; 3]).len(), MOST);
    }

    use crate::drive::tests::{chased_by, ground, quads, still};
    use nfsh_render::scene::Shading;

    const BODY: Body = Body {
        centre: [0.0, 0.0],
        half: [1.0, 2.0],
        bottom: 0.2,
        top: 1.5,
    };

    fn flat() -> Arc<Surface> {
        Surface::new(&quads(&[ground()]), [0.0; 2], 90.0).into()
    }

    /// A car at `z` metres on, facing +z at `speed` m/s.
    pub(crate) fn car(surface: &Arc<Surface>, z: f32, speed: f32) -> Driving {
        let mut d = still();
        (d.surface, d.body) = (surface.clone(), BODY);
        d.car = Car::new([0.0, 0.0, z], 0.0);
        d.car.speed = speed;
        d
    }

    /// Cars of `mass` kg parked at each of `at` metres on.
    pub(crate) fn parked(surface: &Arc<Surface>, mass: f32, at: &[f32]) -> Parked {
        let standing = |(k, z): (usize, &f32)| {
            let mut d = car(surface, *z, 0.0);
            d.handling.mass = mass;
            Standing::new(d, vehicle::TRAFFIC_CARS[0], Some(k), surface)
        };
        Parked {
            cars: at.iter().enumerate().map(standing).collect(),
            spots: Vec::new(),
            look: 0.0,
        }
    }

    pub(crate) fn z(p: &Parked, k: usize) -> f32 {
        p.cars[k].d.car.position[2]
    }

    #[test]
    fn a_hit_shares_the_momentum_by_mass() {
        let surface = flat();
        for mass in [870.0, 1740.0, 3480.0] {
            let mut p = parked(&surface, mass, &[10.0]);
            // Nose to tail, 1 cm into it, at 15 m/s.
            let mut player = car(&surface, 6.01, 15.0);
            player.handling.mass = 1740.0;
            p.tick(&surface, [player.meeting()]);
            // Each blow gives an eighth of the closing speed back.
            let both = 1740.0 + mass;
            let together = 15.0 * 1740.0 / both;
            let theirs = together + 15.0 / 8.0 * 1740.0 / both;
            let own = together - 15.0 / 8.0 * mass / both;
            let speeds = [player.car.speed, p.cars[0].d.car.speed];
            assert!((speeds[0] - own).abs() < 0.1, "{speeds:?}, {own}");
            assert!((speeds[1] - theirs).abs() < 0.1, "{speeds:?}, {theirs}");
        }
    }

    #[test]
    fn a_shoved_car_brakes_to_rest_and_stays_there() {
        let surface = flat();
        let mut p = parked(&surface, 1490.0, &[10.0]);
        assert!(p.instances().is_empty() && p.shoved().next().is_none());
        let mut player = car(&surface, 6.01, 15.0);
        p.tick(&surface, [player.meeting()]);
        assert_eq!(p.shoved().count(), 1);
        for _ in 0..(5.0 / TICK) as usize {
            p.tick(&surface, []);
        }
        let rest = p.cars[0].d.car;
        assert!(!p.cars[0].moves(), "{rest:?}");
        // From about 9 m/s: some metres, not tens.
        assert!((12.0..25.0).contains(&rest.position[2]), "{rest:?}");
        p.tick(&surface, []);
        assert_eq!(p.cars[0].d.car, rest);
        // Drawn there, not where it was parked.
        p.settle();
        assert_eq!(p.cars[0].d.world.trans[2], rest.position[2]);
        assert_eq!(p.shoved().count(), 1);
    }

    #[test]
    fn an_untouched_car_isnt_moved() {
        let surface = flat();
        let mut p = parked(&surface, 1490.0, &[10.0, 20.0]);
        let before = p.cars[1].d.car;
        let mut player = car(&surface, -20.0, 0.0);
        p.tick(&surface, [player.meeting()]);
        assert_eq!(p.shoved().count(), 0);
        let mut player = car(&surface, 6.01, 5.0);
        p.tick(&surface, [player.meeting()]);
        assert_eq!(p.shoved().count(), 1);
        assert_eq!(p.cars[1].d.car, before);
    }

    #[test]
    fn one_leant_on_stays_at_rest() {
        let surface = flat();
        let mut p = parked(&surface, 1490.0, &[10.0]);
        let before = p.cars[0].d.car;
        // Touching it, at 5 cm/s.
        let mut player = car(&surface, 6.0001, 0.05);
        p.tick(&surface, [player.meeting()]);
        assert!(player.car.speed < 0.05, "they touched");
        assert!(!p.cars[0].moves() && p.shoved().count() == 0);
        assert_eq!(p.cars[0].d.car, before);
    }

    #[test]
    fn it_shoves_the_parked_car_it_slides_into() {
        let surface = flat();
        let mut p = parked(&surface, 1490.0, &[10.0, 15.0]);
        let mut player = car(&surface, 6.01, 20.0);
        p.tick(&surface, [player.meeting()]);
        for _ in 0..(5.0 / TICK) as usize {
            p.tick(&surface, []);
        }
        assert!(z(&p, 1) > 15.5, "{}", z(&p, 1));
        assert!(z(&p, 1) - z(&p, 0) >= 3.99, "apart");
        assert!(p.cars.iter().all(|s| !s.moves()));
    }

    #[test]
    fn a_wall_stops_it() {
        let wall = [
            [-9.0, 0.0, 14.0],
            [9.0, 0.0, 14.0],
            [9.0, 3.0, 14.0],
            [-9.0, 3.0, 14.0],
        ];
        let scene = quads(&[ground(), (wall, Shading::Ground)]);
        let surface: Arc<Surface> = Surface::new(&scene, [0.0; 2], 90.0).into();
        let mut p = parked(&surface, 1490.0, &[10.0]);
        let mut player = car(&surface, 6.01, 20.0);
        p.tick(&surface, [player.meeting()]);
        for _ in 0..(5.0 / TICK) as usize {
            p.tick(&surface, []);
            assert!(z(&p, 0) < 12.1, "{}", z(&p, 0));
        }
        assert!(!p.cars[0].moves());
    }

    /// Spots at each of `at` metres on, `waiting` cars out of sight for them.
    fn street_of(surface: &Arc<Surface>, at: &[f32], waiting: usize) -> Parked {
        let mut p = parked(surface, 1490.0, &vec![0.0; waiting]);
        p.cars.iter_mut().for_each(Standing::leave);
        let spot = |(k, z): (usize, &f32)| Spot {
            id: [k as u8; 16],
            ..spot(0.0, *z)
        };
        p.spots = at.iter().enumerate().map(spot).collect();
        p
    }

    /// `p` after a second with the player at `z` facing +z.
    fn second(p: &mut Parked, surface: &Arc<Surface>, z: f32) {
        let mut player = car(surface, z, 0.0);
        for _ in 0..(1.0 / TICK) as usize {
            p.follow(surface, &[player.meeting()], 0.0);
        }
    }

    fn on(p: &Parked) -> Vec<f32> {
        let mut on: Vec<f32> = p.standing().map(|c| c.position[2]).collect();
        on.sort_by(f32::total_cmp);
        on
    }

    /// Ground 2 km long.
    fn long() -> Arc<Surface> {
        let quad = [
            [-9.0, 0.0, -1000.0],
            [9.0, 0.0, -1000.0],
            [9.0, 0.0, 1000.0],
            [-9.0, 0.0, 1000.0],
        ];
        Surface::new(&quads(&[(quad, Shading::Ground)]), [0.0; 2], 1000.0).into()
    }

    #[test]
    fn the_spots_the_player_reaches_get_the_cars_it_left() {
        let surface = long();
        // Behind it, in plain view close by, far enough ahead, and out of reach.
        let mut p = street_of(&surface, &[-50.0, 100.0, 350.0, 600.0], 2);
        second(&mut p, &surface, 0.0);
        assert_eq!(on(&p), vec![-50.0, 350.0]);
        // Both are used: the one further on waits until the first is left behind.
        second(&mut p, &surface, 250.0);
        assert_eq!(on(&p), vec![-50.0, 350.0]);
        second(&mut p, &surface, 401.0);
        assert_eq!(on(&p), vec![100.0, 350.0], "the nearest, now behind it");
        assert!(p.cars.iter().all(|s| s.moved && !s.shoved && !s.moves()));
    }

    #[test]
    fn a_car_is_stood_only_where_there_is_ground_and_room() {
        let surface = long();
        let mut p = street_of(&surface, &[-1050.0, -703.0, -720.0], 3);
        second(&mut p, &surface, -700.0);
        assert_eq!(on(&p), vec![-720.0]);
    }

    #[test]
    fn bays_side_by_side_are_all_filled_but_for_a_shoved_cars() {
        let surface = long();
        let mut p = street_of(&surface, &[-50.0, -53.0, -56.0], 3);
        second(&mut p, &surface, 0.0);
        assert_eq!(on(&p), vec![-56.0, -53.0, -50.0]);
        let mut p = street_of(&surface, &[-50.0, -53.0], 2);
        p.cars[0].park(0, &spot(0.0, -50.0).transform, &surface);
        p.cars[0].shoved = true;
        second(&mut p, &surface, 0.0);
        assert_eq!(on(&p), vec![-50.0]);
    }

    #[test]
    fn a_shoved_car_stays_while_near_and_is_whole_again_on_its_next_spot() {
        let surface = long();
        let mut p = street_of(&surface, &[-50.0, 600.0], 1);
        second(&mut p, &surface, 0.0);
        let mut hitter = car(&surface, -53.99, 15.0);
        for _ in 0..(5.0 / TICK) as usize {
            p.tick(&surface, [hitter.meeting()]);
            hitter.car = Car::new([0.0, 0.0, 900.0], 0.0);
        }
        let rest = on(&p)[0];
        assert!(rest > -48.0, "{rest}");
        second(&mut p, &surface, 300.0);
        assert_eq!(on(&p), vec![rest]);
        // It left the first spot empty, and nothing meets it out of sight.
        second(&mut p, &surface, 500.0);
        assert!(on(&p).is_empty(), "600 m is in plain view");
        assert_eq!(p.shoved().count(), 0);
        let mut there = car(&surface, rest, 5.0);
        p.tick(&surface, [there.meeting()]);
        assert_eq!(there.car.speed, 5.0);
        let drawn = p.instances();
        assert!(drawn.iter().all(|(_, i, _)| i[7] < -PARKED_DEPTH / 2.0));
        second(&mut p, &surface, 650.0);
        assert_eq!(on(&p), vec![600.0]);
    }

    #[test]
    fn a_spot_naming_a_car_gets_that_one_or_none() {
        let surface = long();
        let mut p = street_of(&surface, &[-50.0], 2);
        p.cars[1].name = vehicle::TRAFFIC_CARS[4];
        p.spots[0].car = Some(vehicle::TRAFFIC_CARS[4]);
        second(&mut p, &surface, 0.0);
        assert_eq!(p.cars[1].spot, Some(0));
        let mut p = street_of(&surface, &[-50.0], 2);
        p.spots[0].car = Some(vehicle::TRAFFIC_CARS[4]);
        second(&mut p, &surface, 0.0);
        assert!(on(&p).is_empty());
    }

    /// The player far off with a car parked at 10 m, `with` given what hits it.
    fn street(with: impl Fn(&mut Driving, Driving)) -> Driving {
        let surface = flat();
        let mut d = car(&surface, 80.0, 0.0);
        d.parked = Some(parked(&surface, 1490.0, &[10.0]));
        with(&mut d, car(&surface, 0.0, 15.0));
        for _ in 0..(1.0 / TICK) as usize {
            d.step(Input::default(), TICK);
        }
        d
    }

    #[test]
    fn the_player_a_chasing_cop_and_a_rival_each_shove_it() {
        let player = street(|d, hitter| d.car = hitter.car);
        let cop = street(|d, hitter| d.cops = Some(Box::new(chased_by(hitter))));
        let rival = street(|d, hitter| {
            let race = crate::race::tests::sprint();
            d.rivals.push(crate::race::Rival {
                d: hitter,
                follow: crate::race::Follower::new(&race),
                run: crate::race::Run::new(race),
                unstick: Default::default(),
                recover: Default::default(),
            });
        });
        for (who, d) in [("player", player), ("cop", cop), ("rival", rival)] {
            let p = d.parked.as_ref().unwrap();
            assert!(z(p, 0) > 11.0, "{who}: {}", z(p, 0));
        }
    }
}
