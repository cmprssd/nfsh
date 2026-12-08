//! The police helicopter in a pursuit (`view --drive --cop`): placed at the chase's start
//! out of sight, it joins when the escalation reaches the level that sends it (the
//! last, the second half of heat 5, by Heat's tables) and flies above and behind the
//! player, drawn with its own mesh (`vehicles/player/ai_helicopter`). Heat's data gives
//! no flight values for it (its `HelicopterComponentData` and `HelicopterTrait` hold
//! none), so it flies by the simple rules below (decided by Claude, pending review).

use frostbite::carshaders;
use frostbite::level::Transform;
use frostbite::lights::Light;
use frostbite::mesh::Meshes;
use frostbite::store::Store;
use frostbite::vehicle;
use nfsh_render::cull::{self, Bounds};
use nfsh_render::scene::{self, Instance, Scene};

use crate::drive::{Car, PARKED_DEPTH, TICK};
use crate::rotor::RotorCue;

/// How far above the player's car it flies, metres.
pub const ABOVE: f32 = 25.0;
/// How far behind the player's car it flies, metres, along the car's heading.
pub const BEHIND: f32 = 30.0;
/// How much further behind than its place it joins, metres: it flies in.
pub const ARRIVES_FROM: f32 = 150.0;
/// How quickly it closes on its place, per second: a gap of so many metres closes at
/// that many metres a second, on top of the player's own speed.
pub const CLOSING: f32 = 0.8;
/// Its top speed, m/s (about 250 mph: faster than the fastest car, so it keeps up).
pub const TOP_SPEED: f32 = 110.0;
/// How fast it turns, degrees a second.
pub const TURN_RATE: f32 = 90.0;
/// How fast it climbs away once the pursuit is over, m/s, and for how long before it
/// is parked again, seconds.
pub const DEPARTING_CLIMB: f32 = 15.0;
pub const DEPARTING_TIME: f32 = 12.0;

/// Where the helicopter is in a pursuit.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum State {
    /// Not sent: parked out of sight.
    Parked,
    /// Flying with the player.
    Following,
    /// Leaving after the pursuit, for so many seconds more.
    Departing(f32),
}

/// The helicopter: its state, where it is, and its instances in the scene.
pub struct Helicopter {
    pub state: State,
    pub position: [f32; 3],
    /// Degrees, as [`Car::heading`].
    pub heading: f32,
    /// Its velocity, m/s.
    pub velocity: [f32; 3],
    /// Where the player was last tick, to follow its velocity.
    last: Option<[f32; 3]>,
    /// Each piece's instance and its box in its own space.
    pieces: Vec<(usize, Bounds)>,
    /// Its searchlight ([`frostbite::lights::searchlight`]): its index among the
    /// scene's moving lights, and the light in the helicopter's own space.
    light: Option<(usize, Light)>,
}

impl Helicopter {
    /// A helicopter not yet placed in any scene (tests).
    pub fn bare() -> Self {
        Self {
            state: State::Parked,
            position: [0.0, -PARKED_DEPTH, 0.0],
            heading: 0.0,
            velocity: [0.0; 3],
            last: None,
            pieces: Vec::new(),
            light: None,
        }
    }

    /// Reads the helicopter and places it in `scene`, parked below `at`.
    pub fn place(store: &Store, scene: &mut Scene, at: [f32; 3]) -> Result<Self, String> {
        let (folder, model) = vehicle::HELICOPTER;
        let car = vehicle::read_in(store, folder, model).map_err(|e| e.to_string())?;
        let mut meshes = Meshes::new(store).map_err(|e| e.to_string())?;
        let mut shaders = carshaders::Shaders::read(store)
            .inspect_err(|e| eprintln!("  helicopter shaders: {e}"))
            .ok();
        let model = crate::drive::dressed(&mut meshes, &car.mesh, shaders.as_mut(), &car)
            .map_err(|e| format!("{}: {e}", car.mesh.name))?;
        let mut h = Self::bare();
        h.position = [at[0], at[1] - PARKED_DEPTH, at[2]];
        let instance = scene::place(scene, &car.mesh.name, model, &h.transform())
            .ok_or_else(|| format!("{}: no triangles", car.mesh.name))?;
        let local = cull::local_bounds(scene, instance).ok_or("no box")?;
        h.pieces.push((instance, local));
        match vehicle::searchlight(store, folder, vehicle::HELICOPTER.1) {
            Ok(Some(light)) => {
                h.light = Some((scene.moving_lights.len(), light));
                scene.moving_lights.push(h.searchlight_at(light, None));
            }
            Ok(None) => eprintln!("  helicopter: no searchlight"),
            Err(e) => eprintln!("  helicopter searchlight: {e}"),
        }
        for (i, instance, _) in h.instances() {
            if let Some(at) = scene.instances.get_mut(i) {
                *at = instance;
            }
        }
        Ok(h)
    }

    /// Where it flies to: [`ABOVE`] the player and [`BEHIND`] it.
    pub fn place_by(player: &Car) -> [f32; 3] {
        let (f, _) = player.axes();
        let p = player.position;
        [p[0] - f[0] * BEHIND, p[1] + ABOVE, p[2] - f[2] * BEHIND]
    }

    /// Sends it: [`ARRIVES_FROM`] further back than its place, facing the player's way.
    pub fn join(&mut self, player: &Car) {
        let (f, _) = player.axes();
        let to = Self::place_by(player);
        self.position = [
            to[0] - f[0] * ARRIVES_FROM,
            to[1],
            to[2] - f[2] * ARRIVES_FROM,
        ];
        self.heading = player.heading;
        self.velocity = [0.0; 3];
        self.last = None;
        self.state = State::Following;
    }

    /// One [`TICK`]: sent when `wanted` and not flying, unless the pursuit is `over`;
    /// following, it closes on its place at the player's own velocity plus
    /// [`CLOSING`] times the gap, at most [`TOP_SPEED`], turning toward where it goes
    /// (the player's heading once close) at [`TURN_RATE`]; once the pursuit is over it
    /// climbs away for [`DEPARTING_TIME`] and is parked. Returns a line to print when
    /// it joins or leaves.
    pub fn tick(&mut self, player: &Car, wanted: bool, over: bool) -> Option<String> {
        let mut line = None;
        match self.state {
            State::Parked => {
                if wanted && !over {
                    self.join(player);
                    line = Some("pursuit: the helicopter joins".to_string());
                }
            }
            State::Following if over => {
                self.state = State::Departing(DEPARTING_TIME);
                line = Some("pursuit: the helicopter leaves".to_string());
            }
            State::Following => {
                let p = player.position;
                let moved = self
                    .last
                    .map_or([0.0; 3], |l| [0, 1, 2].map(|k| (p[k] - l[k]) / TICK));
                let to = Self::place_by(player);
                let gap = [0, 1, 2].map(|k| to[k] - self.position[k]);
                let mut v = [0, 1, 2].map(|k| moved[k] + gap[k] * CLOSING);
                let speed = length(v);
                if speed > TOP_SPEED {
                    v = v.map(|c| c * TOP_SPEED / speed);
                }
                self.velocity = v;
                let along = gap[0].hypot(gap[2]);
                let facing = if along > BEHIND {
                    gap[0].atan2(gap[2]).to_degrees()
                } else {
                    player.heading
                };
                self.heading = turned(self.heading, facing, TURN_RATE * TICK);
            }
            State::Departing(left) => {
                let (f, _) = self.axes();
                self.velocity = [
                    f[0] * TOP_SPEED * 0.5,
                    DEPARTING_CLIMB,
                    f[2] * TOP_SPEED * 0.5,
                ];
                let left = left - TICK;
                if left <= 0.0 {
                    self.state = State::Parked;
                    self.velocity = [0.0; 3];
                    self.position[1] -= PARKED_DEPTH;
                } else {
                    self.state = State::Departing(left);
                }
            }
        }
        self.position = [0, 1, 2].map(|k| self.position[k] + self.velocity[k] * TICK);
        self.last = Some(player.position);
        line
    }

    /// Its forward and right, flat, as [`Car::axes`].
    pub fn axes(&self) -> ([f32; 3], [f32; 3]) {
        let (s, c) = self.heading.to_radians().sin_cos();
        ([s, 0.0, c], [c, 0.0, -s])
    }

    /// Where its mesh is drawn: level, at its heading, mirrored in x as a car's (a
    /// vehicle mesh's +x is its left).
    pub fn transform(&self) -> Transform {
        let (forward, right) = self.axes();
        Transform {
            right: right.map(|v| -v),
            up: [0.0, 1.0, 0.0],
            forward,
            trans: self.position,
        }
    }

    /// What its sound does, heard from `player`: on while it flies, with its distance,
    /// how fast it closes, its speed, and how far it faces away (0 towards the player).
    pub fn sound_cue(&self, player: &Car) -> RotorCue {
        let to = [0, 1, 2].map(|i| player.position[i] - self.position[i]);
        let distance = length(to);
        let (f, r) = player.axes();
        let v = [0, 1, 2].map(|k| f[k] * player.speed + r[k] * player.slide);
        let rel = [0, 1, 2].map(|k| self.velocity[k] - v[k]);
        let (forward, _) = self.axes();
        let along = |a: [f32; 3]| (a[0] * to[0] + a[1] * to[1] + a[2] * to[2]) / distance;
        let (closing, away) = if distance > 1e-3 {
            let cos = along(forward).clamp(-1.0, 1.0);
            (along(rel), cos.acos().to_degrees() / 180.0)
        } else {
            (0.0, 0.0)
        };
        RotorCue {
            flying: self.state != State::Parked,
            distance,
            closing,
            speed: length(self.velocity),
            away,
        }
    }

    /// Its searchlight where it is now, aimed at `player`'s car, with its index among
    /// the scene's moving lights; `None` without one.
    pub fn searchlight(&self, player: &Car) -> Option<(usize, Light)> {
        let (slot, light) = self.light?;
        Some((slot, self.searchlight_at(light, Some(player.position))))
    }

    /// `light` (in its own space) where it is now, its beam on `target`; dark when
    /// parked or with nothing to aim at. Heat's `SearchLightComponentData` holds no
    /// aim; the beam simply follows the player's car (decided by Claude, pending
    /// review).
    fn searchlight_at(&self, light: Light, target: Option<[f32; 3]>) -> Light {
        let mut l = light.then(&self.transform());
        let to = target.map(|t| [0, 1, 2].map(|k| t[k] - l.position[k]));
        match to.map(|v| (v, length(v))) {
            Some((v, d)) if self.state != State::Parked && d > 1e-3 && d.is_finite() => {
                l.direction = v.map(|c| c / d);
            }
            _ => l.candela = 0.0,
        }
        l
    }

    /// Its instances where it is: [`PARKED_DEPTH`] below when parked.
    pub fn instances(&self) -> Vec<(usize, Instance, Bounds)> {
        let t = self.transform();
        (self.pieces.iter())
            .map(|&(i, local)| (i, scene::instance(&t), local))
            .collect()
    }
}

fn length(v: [f32; 3]) -> f32 {
    (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt()
}

/// `from` degrees turned toward `to` by at most `step` degrees, the short way round.
fn turned(from: f32, to: f32, step: f32) -> f32 {
    let d = (to - from + 540.0).rem_euclid(360.0) - 180.0;
    from + d.clamp(-step, step)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn car(position: [f32; 3], heading: f32) -> Car {
        Car::new(position, heading)
    }

    #[test]
    fn it_joins_when_wanted_and_flies_in_to_above_and_behind() {
        let mut h = Helicopter::bare();
        let mut player = car([0.0, 0.0, 0.0], 0.0);
        assert_eq!(h.tick(&player, false, false), None);
        assert_eq!(h.state, State::Parked);
        assert!(h.position[1] < -1000.0, "parked out of sight");
        // Not sent once the pursuit is over.
        assert_eq!(h.tick(&player, true, true), None);
        assert_eq!(h.state, State::Parked);
        assert!(h.tick(&player, true, false).is_some());
        assert_eq!(h.state, State::Following);
        // It joins far behind, out of the way, at its height.
        let to = Helicopter::place_by(&player);
        let gap = |h: &Helicopter, to: [f32; 3]| length([0, 1, 2].map(|k| to[k] - h.position[k]));
        assert!(gap(&h, to) > ARRIVES_FROM * 0.9, "{:?}", h.position);
        assert!((h.position[1] - ABOVE).abs() < 0.5);
        // The player drives on at 40 m/s: the helicopter catches up and keeps its place.
        for _ in 0..(20.0 / TICK) as usize {
            player.position[2] += 40.0 * TICK;
            h.tick(&player, true, false);
        }
        let to = Helicopter::place_by(&player);
        assert!(gap(&h, to) < 2.0, "{:?} to {to:?}", h.position);
        assert!(h.position[2] < player.position[2], "behind");
        assert!(h.position[1] > player.position[1] + ABOVE - 1.0, "above");
        assert!(
            turned(h.heading, 0.0, 0.0).abs() < 1.0,
            "facing the player's way"
        );
        // The player turns round: it follows round to behind it again.
        player.heading = 180.0;
        for _ in 0..(10.0 / TICK) as usize {
            player.position[2] -= 30.0 * TICK;
            h.tick(&player, true, false);
        }
        let to = Helicopter::place_by(&player);
        assert!(gap(&h, to) < 2.0, "{:?} to {to:?}", h.position);
        assert!(h.position[2] > player.position[2], "behind again");
        assert!((turned(h.heading, 180.0, 0.0) - h.heading).abs() < 1.0);
        let speed = length(h.velocity);
        assert!(speed <= TOP_SPEED + 0.01, "{speed}");
    }

    #[test]
    fn it_leaves_when_the_pursuit_is_over_and_is_parked() {
        let mut h = Helicopter::bare();
        let player = car([0.0, 0.0, 0.0], 0.0);
        h.tick(&player, true, false);
        let line = h.tick(&player, true, true);
        assert_eq!(line.as_deref(), Some("pursuit: the helicopter leaves"));
        let y = h.position[1];
        h.tick(&player, true, true);
        assert!(h.position[1] > y, "climbing away");
        for _ in 0..(DEPARTING_TIME / TICK) as usize + 2 {
            h.tick(&player, true, true);
        }
        assert_eq!(h.state, State::Parked);
        assert!(h.position[1] < -1000.0);
    }

    #[test]
    fn its_searchlight_is_dark_parked_and_on_the_car_while_it_flies() {
        let beam = Light {
            position: [0.0, -1.0, 2.0],
            direction: [0.0, 0.0, -1.0],
            colour: [1.0; 3],
            candela: 175_000.0,
            radius: 100.0,
            cos_inner: 1.0,
            cos_outer: 20f32.to_radians().cos(),
        };
        let mut h = Helicopter::bare();
        let mut player = car([0.0, 0.0, 0.0], 0.0);
        assert_eq!(h.searchlight(&player), None, "none read");
        h.light = Some((3, beam));
        let (slot, l) = h.searchlight(&player).unwrap();
        assert_eq!((slot, l.candela), (3, 0.0), "dark parked");
        h.tick(&player, true, false);
        for _ in 0..(20.0 / TICK) as usize {
            player.position[2] += 40.0 * TICK;
            h.tick(&player, true, false);
        }
        let (_, l) = h.searchlight(&player).unwrap();
        assert_eq!(l.candela, beam.candela);
        // Where it is on the helicopter: 1 m under it, 2 m ahead (its +z).
        let at = [h.position[0], h.position[1] - 1.0, h.position[2] + 2.0];
        let off = [0, 1, 2].map(|k| l.position[k] - at[k]);
        assert!(length(off) < 1e-3, "{:?} vs {at:?}", l.position);
        // Its beam is on the car: the line to it, unit length, down and forward.
        let to = [0, 1, 2].map(|k| player.position[k] - l.position[k]);
        let d = length(to);
        let cos = (0..3).map(|k| l.direction[k] * to[k] / d).sum::<f32>();
        assert!((cos - 1.0).abs() < 1e-5, "{:?}", l.direction);
        assert!((length(l.direction) - 1.0).abs() < 1e-5);
        assert!(
            l.direction[1] < -0.5 && l.direction[2] > 0.5,
            "{:?}",
            l.direction
        );
        // Within its reach, as it follows (about 39 m off).
        assert!(d < l.radius * 0.5, "{d}");
        // The car right under it: no direction to aim, dark rather than nonsense.
        player.position = l.position;
        let (_, l) = h.searchlight(&player).unwrap();
        assert_eq!(l.candela, 0.0);
    }

    #[test]
    fn it_turns_the_short_way_round() {
        assert_eq!(turned(170.0, -170.0, 5.0), 175.0);
        assert_eq!(turned(-170.0, 170.0, 5.0), -175.0);
        assert_eq!(turned(0.0, 3.0, 5.0), 3.0);
    }

    #[test]
    fn its_mesh_is_drawn_mirrored_and_level_at_its_heading() {
        let mut h = Helicopter::bare();
        h.heading = 90.0;
        h.position = [1.0, 2.0, 3.0];
        let t = h.transform();
        assert!((t.forward[0] - 1.0).abs() < 1e-5);
        assert_eq!(t.up, [0.0, 1.0, 0.0]);
        assert!((t.right[2] - 1.0).abs() < 1e-5, "mirrored: {:?}", t.right);
        assert_eq!(t.trans, [1.0, 2.0, 3.0]);
    }
}
