//! `view --drive`: Heat's parked cars along the streets near the start, each the
//! traffic car its spot names or one picked for it, painted from its palette, shoved by
//! what hits it (`docs/DECISIONS.md`, "Parked cars", "Parked cars are shoved").

use std::collections::HashMap;
use std::sync::Arc;

use frostbite::carshaders;
use frostbite::mesh::Meshes;
use frostbite::parked::{self, Spot};
use frostbite::store::Store;
use frostbite::vehicle;
use nfsh_render::cull::Bounds;
use nfsh_render::scene::{Instance, Scene};

use crate::drive::{Body, Car, Driving, Input, Meeting, STOPPED, Surface, TICK, drawn};
use crate::traffic::{self, TURNS};

/// How far from the start, metres, the parked cars are placed.
pub const PLACED_WITHIN: f32 = 400.0;

/// How many parked cars are placed at most, the nearest first: each is a car's
/// meshes drawn, read once a spot.
pub const MOST: usize = 32;

/// Seconds a shoved car has been at rest, its springs settling, before it is left alone.
const SETTLES: f32 = 1.0;

/// How fast, m/s, a touch must set a car at rest going for it to count as a shove.
const NUDGE: f32 = 0.1;

/// One parked car.
struct Standing {
    d: Driving,
    /// Whether it was ever shoved: only then is it somewhere else than first drawn.
    shoved: bool,
    /// Seconds it has been at rest; moved no more from [`SETTLES`] on.
    still: f32,
}

impl Standing {
    /// `d` as it was parked, its springs at rest on the ground under it.
    fn new(mut d: Driving, surface: &Surface) -> Self {
        for _ in 0..(SETTLES / TICK) as usize {
            d.car.suspend(surface, &d.handling, d.ride, TICK);
        }
        d.world = drawn(&d.car, d.ride);
        Self {
            d,
            shoved: false,
            still: SETTLES,
        }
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
            (self.shoved, self.still) = (true, 0.0);
        } else if !self.moves() {
            self.d.car = *before;
        }
    }
}

/// The parked cars placed for a drive.
pub struct Parked {
    cars: Vec<Standing>,
}

/// The spots within [`PLACED_WITHIN`] of `start` (in plan), nearest first, at most
/// [`MOST`].
pub fn near(spots: Vec<Spot>, start: [f32; 3]) -> Vec<Spot> {
    let gap = |s: &Spot| crate::pursuit::distance(s.transform.trans, start);
    let mut near: Vec<Spot> = (spots.into_iter())
        .filter(|s| gap(s) <= PLACED_WITHIN)
        .collect();
    near.sort_by(|a, b| gap(a).total_cmp(&gap(b)));
    near.truncate(MOST);
    near
}

impl Parked {
    /// Reads Heat's parked car spots and places a car on each one [`near`] `start` that
    /// has ground under it in `surface`; none read, `Err`. A car or spot that can't be
    /// drawn is left out (said on stderr).
    pub fn place(
        store: &Store,
        scene: &mut Scene,
        surface: &Arc<Surface>,
        start: [f32; 3],
    ) -> Result<Self, String> {
        let started = std::time::Instant::now();
        let spots = near(parked::spots(store).map_err(|e| e.to_string())?, start);
        let mut meshes = Meshes::new(store).map_err(|e| e.to_string())?;
        let mut shaders = carshaders::Shaders::read(store)
            .inspect_err(|e| eprintln!("  parked cars: no car shaders ({e})"))
            .ok();
        let mut models: HashMap<&str, Option<(vehicle::Car, Vec<parked::Paint>)>> = HashMap::new();
        let mut cars = Vec::new();
        for s in &spots {
            let [x, y, z] = s.transform.trans;
            // A spot over no ground loaded (past the zones) is left empty.
            if surface.height(x, z, y + 2.0).is_none() {
                continue;
            }
            let name = parked::car_of(s);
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
            let Some((car, palette)) = model else {
                continue;
            };
            let mut car = car.clone();
            car.paint = parked::paint_of(&s.id, palette).or(car.paint);
            let f = s.transform.forward;
            let heading = f[0].atan2(f[2]).to_degrees();
            let d = Driving::placed_with(
                &mut meshes,
                shaders.as_mut(),
                scene,
                &car,
                surface.clone(),
                s.transform.trans,
                heading,
            );
            let standing = match d {
                Ok(d) => Standing::new(d, surface),
                Err(e) => {
                    eprintln!("  parked cars: {name} not drawn ({e})");
                    continue;
                }
            };
            // Drawn as it stands from the first frame: it is moved only once shoved.
            for (i, instance, _) in standing.d.instances() {
                if let Some(at) = scene.instances.get_mut(i) {
                    *at = instance;
                }
            }
            cars.push(standing);
        }
        let kinds = models.values().filter(|m| m.is_some()).count();
        eprintln!(
            "  parked cars: {} of {} spots within {PLACED_WITHIN:.0} m, {kinds} models, placed in {:.2} s",
            cars.len(),
            spots.len(),
            started.elapsed().as_secs_f64()
        );
        Ok(Self { cars })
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
                    if (a.moves() || b.moves()) && b.meet(a.d.meeting()).is_some() {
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
        for s in &mut self.cars {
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

    /// Each shoved car's instances where it is now; the others stand as first drawn.
    pub fn instances(&self) -> Vec<(usize, Instance, Bounds)> {
        let shoved = self.cars.iter().filter(|s| s.shoved);
        shoved.flat_map(|s| s.d.instances()).collect()
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use frostbite::level::Transform;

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
        let spots = vec![
            spot(300.0, 0.0),
            spot(10.0, 0.0),
            spot(0.0, 500.0),
            spot(0.0, -50.0),
        ];
        let near = near(spots, [0.0, 0.0, 0.0]);
        let at: Vec<[f32; 3]> = near.iter().map(|s| s.transform.trans).collect();
        assert_eq!(
            at,
            vec![[10.0, 0.0, 0.0], [0.0, 0.0, -50.0], [300.0, 0.0, 0.0]]
        );
        let many: Vec<Spot> = (0..100).map(|k| spot(k as f32, 0.0)).collect();
        assert_eq!(super::near(many, [0.0; 3]).len(), MOST);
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
        let standing = |z: &f32| {
            let mut d = car(surface, *z, 0.0);
            d.handling.mass = mass;
            Standing::new(d, surface)
        };
        Parked {
            cars: at.iter().map(standing).collect(),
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
