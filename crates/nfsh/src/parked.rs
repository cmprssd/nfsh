//! `view --drive`: Heat's parked cars along the streets near the start, each the
//! traffic car its spot names or one picked for it, painted from its palette, solid
//! to the driven car (`docs/DECISIONS.md`, "Parked cars").

use std::collections::HashMap;

use frostbite::carshaders;
use frostbite::mesh::Meshes;
use frostbite::parked::{self, Spot};
use frostbite::store::Store;
use frostbite::vehicle::{self, Handling};
use nfsh_render::cull;
use nfsh_render::scene::{self, Scene};

use crate::drive::{
    Body, Car, Meeting, Surface, baked_wheels, collide_cars, drawn, grounded, place_part,
};

/// How far from the start, metres, the parked cars are placed.
pub const PLACED_WITHIN: f32 = 400.0;

/// How many parked cars are placed at most, the nearest first: each is a car's
/// meshes drawn, read once a spot.
pub const MOST: usize = 32;

/// How heavy a parked car is to the driven one: it holds where it is, as a wall
/// does (decided by Claude, pending review: Heat's are shoved; nfsh's stand for now).
const HELD_MASS: f32 = 1.0e7;

/// One parked car: where it stands and its body.
struct Standing {
    car: Car,
    body: Body,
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
        surface: &Surface,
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
            let state = Car::new(grounded(surface, s.transform.trans), heading);
            let model = crate::drive::dressed(&mut meshes, &car.mesh, shaders.as_mut(), &car);
            let mut model = match model {
                Ok(m) => m,
                Err(e) => {
                    eprintln!("  parked cars: {name}: {e}");
                    continue;
                }
            };
            let wheels = baked_wheels(&mut model, &mut car);
            let ride = car.ride_height();
            let world = drawn(&state, ride);
            let Some(instance) = scene::place(scene, &car.mesh.name, model, &world) else {
                continue;
            };
            for (part, model) in wheels {
                let at = place_part(&part, &car.wheels, 0.0, &[]).then(&world);
                scene::place(scene, &car.mesh.name, model, &at);
            }
            let Some(mut local) = cull::local_bounds(scene, instance) else {
                continue;
            };
            // From the mesh's space to the car's, +x its right (see `Car::transform`).
            local = [
                [-local[1][0], local[0][1], local[0][2]],
                [-local[0][0], local[1][1], local[1][2]],
            ];
            cars.push(Standing {
                car: state,
                body: Body::of(local, ride),
            });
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

    /// The driven car meeting the parked ones: pushed out of each it touches, as off a
    /// wall, the parked car holding where it stands. How many it touched.
    pub fn meet(&mut self, mut player: Meeting) -> usize {
        (self.cars.iter_mut())
            .filter_map(|s| meet_held(&mut player, &mut s.car, &s.body).then_some(()))
            .count()
    }
}

/// `player` meeting `car`, which holds where it is and how it moves: whether they
/// touched.
pub(crate) fn meet_held(player: &mut Meeting, car: &mut Car, body: &Body) -> bool {
    // Only one near enough to touch is tried.
    let reach = player.body.half[1] + body.half[1] + 2.0;
    if crate::pursuit::distance(player.car.position, car.position) > reach {
        return false;
    }
    let held = Handling {
        mass: HELD_MASS,
        ..*player.handling
    };
    let state = *car;
    let met = collide_cars(
        Meeting {
            car: player.car,
            body: player.body,
            handling: player.handling,
        },
        Meeting {
            car,
            body,
            handling: &held,
        },
    );
    *car = state;
    met.is_some()
}

#[cfg(test)]
mod tests {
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

    fn standing(at: [f32; 3]) -> Standing {
        Standing {
            car: Car::new(at, 0.0),
            body: Body {
                centre: [0.0, 0.0],
                half: [1.0, 2.3],
                bottom: 0.2,
                top: 1.5,
            },
        }
    }

    #[test]
    fn a_parked_car_holds_and_stops_the_driven_one() {
        let mut parked = Parked {
            cars: vec![standing([0.0, 0.0, 10.0])],
        };
        let handling = crate::drive::tests::gtr();
        let body = parked.cars[0].body;
        let mut car = Car::new([0.0, 0.0, 6.0], 0.0);
        car.speed = 15.0;
        let touched = parked.meet(Meeting {
            car: &mut car,
            body: &body,
            handling: &handling,
        });
        assert_eq!(touched, 1);
        assert!(car.speed < 15.0, "slowed: {}", car.speed);
        assert!(car.position[2] < 6.0, "pushed back: {:?}", car.position);
        assert_eq!(parked.cars[0].car.position, [0.0, 0.0, 10.0]);
        // One far off isn't tried.
        let mut far = Car::new([0.0, 0.0, 100.0], 0.0);
        let touched = parked.meet(Meeting {
            car: &mut far,
            body: &body,
            handling: &handling,
        });
        assert_eq!(touched, 0);
    }
}
