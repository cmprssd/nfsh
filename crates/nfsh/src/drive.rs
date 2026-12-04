//! Driving one car in `nfsh view --drive`: a rigid body on four tyres, driven by its
//! tuned powertrain (engine, gears, brakes, drag), gripping and sliding as its tyres'
//! tuning says (no suspension or collision yet), kept on the scene's surfaces,
//! and a camera that follows it. Its parts are placed with it, its wheels turning as
//! it rolls and its front ones as it steers.

use frostbite::carshaders;
use frostbite::level::Transform;
use frostbite::mesh::Meshes;
use frostbite::powertrain::{LB_FT, MPH};
use frostbite::store::Store;
use frostbite::vehicle::{self, Handling, Part, Wheel};
use nfsh_render::Camera;
use nfsh_render::cull::{self, Bounds};
use nfsh_render::scene::{self, Instance, Scene, Shading};

/// Gravity, m/s².
pub const G: f32 = 9.81;
/// Air density at sea level, kg/m³.
pub const AIR: f32 = 1.225;
/// The tyres' rolling resistance, of the car's weight (decided by Claude, pending
/// review: a road tyre's; the tuning's `RollingResistanceScalarVSpeed` scales a base
/// not yet found).
pub const ROLLING: f32 = 0.015;
/// Below this speed, in m/s, the car counts as stopped: the brake held then selects
/// reverse, and the throttle first gear.
pub const STOPPED: f32 = 0.5;
/// The speed at which the steering's reach is halved, in m/s: less lock at speed.
pub const STEER_HALVED_AT: f32 = 15.0;
/// How fast the wheels turn to where the keys hold them, in degrees per second.
pub const STEER_RATE: f32 = 120.0;
/// How far up a surface may be from the car and still be driven onto, in metres: a
/// kerb, not a bridge overhead.
pub const STEP: f32 = 0.6;

/// What the driver holds: the pedals from 0 (released) to 1 (floored) and the
/// steering from -1 (full left) to 1 (full right). Keys give the ends, a gamepad
/// anything between.
#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub struct Input {
    pub throttle: f32,
    pub brake: f32,
    pub steer: f32,
}

impl Input {
    /// The keys held: full throttle, brake or lock.
    pub fn keys(throttle: bool, brake: bool, left: bool, right: bool) -> Self {
        let f = |b: bool| f32::from(u8::from(b));
        Input {
            throttle: f(throttle),
            brake: f(brake),
            steer: f(right) - f(left),
        }
    }

    /// The keys and a gamepad together: each pedal as far as either presses it, the
    /// steering both added and kept within the lock. Values out of range, or not
    /// numbers, are brought into it.
    pub fn with(self, other: Input) -> Self {
        let pedal = |a: f32, b: f32| clamp(a.max(b), 0.0, 1.0);
        Input {
            throttle: pedal(self.throttle, other.throttle),
            brake: pedal(self.brake, other.brake),
            steer: clamp(self.steer + other.steer, -1.0, 1.0),
        }
    }
}

/// `x` within `lo..=hi`, a NaN as 0 (a misbehaving device must not stop the car).
fn clamp(x: f32, lo: f32, hi: f32) -> f32 {
    if x.is_nan() { 0.0 } else { x.clamp(lo, hi) }
}

/// How far a stick or trigger must move before it counts, of its full travel: a worn
/// stick at rest rarely reads 0 (decided by Claude, pending review).
pub const DEAD_ZONE: f32 = 0.12;

/// A gamepad's state as [`Input`]: the left stick across steers, the right trigger is
/// the throttle and the left one the brake, each with [`DEAD_ZONE`] cut off its rest
/// and the rest of its travel scaled back to the full range. `stick_x` is -1..1
/// (right positive), the triggers 0..1.
pub fn pad(stick_x: f32, right_trigger: f32, left_trigger: f32) -> Input {
    let live = |x: f32| {
        let x = clamp(x, -1.0, 1.0);
        (x.abs() - DEAD_ZONE).max(0.0) / (1.0 - DEAD_ZONE) * x.signum()
    };
    Input {
        throttle: live(right_trigger).max(0.0),
        brake: live(left_trigger).max(0.0),
        steer: live(stick_x),
    }
}

/// How far around the car's start its surfaces are gathered, in metres along x and z.
pub const REACH: f32 = 1000.0;

/// The car driven in the scene: its state and handling, the surfaces it drives on,
/// its parts and wheels, and its instances in the scene.
pub struct Driving {
    pub car: Car,
    pub handling: Handling,
    pub surface: Surface,
    pub parts: Vec<Part>,
    pub wheels: Vec<Wheel>,
    /// Each wheel's turn about its axle, in radians.
    pub spin: Vec<f32>,
    /// How far above the surface the car's origin stands, in metres.
    pub ride: f32,
    /// The body's and each placed part's instance, with its box in its own space.
    pub pieces: Vec<Piece>,
    /// Where the car is: its transform on the surface, raised by its ride height.
    pub world: Transform,
    /// Degrees the chase camera is swung round the car, as [`Car::chase`] takes.
    pub orbit: f32,
    /// Seconds of frame time not yet stepped: less than a [`TICK`].
    pub lag: f32,
}

/// One instance of the car in the scene: the body (no part) or one of its parts.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Piece {
    pub instance: usize,
    pub local: Bounds,
    pub part: Option<usize>,
}

impl Driving {
    /// Reads [`vehicle::DEFAULT_CAR`] from `store` and places it in `scene` at `start`
    /// (x and z; on the highest surface under its y, else the highest there),
    /// facing `heading`; prints what it drives.
    pub fn new(
        store: &Store,
        scene: &mut Scene,
        start: [f32; 3],
        heading: f32,
    ) -> Result<Self, String> {
        let car = vehicle::read(store, vehicle::DEFAULT_CAR).map_err(|e| e.to_string())?;
        let mut meshes = Meshes::new(store).map_err(|e| e.to_string())?;
        let gathering = std::time::Instant::now();
        let surface = Surface::new(scene, [start[0], start[2]], REACH);
        let gathered = gathering.elapsed().as_secs_f64();
        let [x, y, z] = start;
        let ground = (surface.height(x, z, y))
            .or_else(|| surface.height(x, z, f32::INFINITY))
            .unwrap_or(y);
        let mut state = Car::new([x, ground, z], heading);
        let h = car.handling;
        let ride = car.ride_height();
        let world = raised(state.transform(&surface, &h), ride);
        let spin = vec![0.0; car.wheels.len()];
        let mut pieces = Vec::new();
        // Without the cars' shaders the car is drawn as its materials name it alone.
        let mut shaders = carshaders::Shaders::read(store)
            .inspect_err(|e| eprintln!("  car shaders: {e}"))
            .ok();
        let mut put = |name: &str,
                       mesh: &frostbite::level::Mesh,
                       transform: &Transform,
                       part: Option<usize>|
         -> Result<(), String> {
            let model = dressed(&mut meshes, mesh, shaders.as_mut(), car.paint)
                .map_err(|e| format!("{name}: {e}"))?;
            let instance = scene::place(scene, name, model, transform)
                .ok_or_else(|| format!("{name}: no triangles"))?;
            let local = cull::local_bounds(scene, instance).ok_or("no box")?;
            pieces.push(Piece {
                instance,
                local,
                part,
            });
            Ok(())
        };
        put(&car.mesh.name, &car.mesh, &world, None)?;
        for (k, p) in car.parts.iter().enumerate() {
            let t = place_part(p, &car.wheels, 0.0, &spin).then(&world);
            // A part that can't be drawn is left off, not the car.
            if let Err(e) = put(&p.mesh.name, &p.mesh, &t, Some(k)) {
                eprintln!("  car part left off: {e}");
            }
        }
        for why in &car.left_out {
            eprintln!("  car part left out: {why}");
        }
        eprintln!(
            "  car: {} ({:.0} kg, {:.0} lb-ft, {} gears, final drive {}, wheelbase {:.2} m, steering {:.0}°, {} parts, {} wheels, ride {:.2} m) at {:.1?}; {} surface triangles around it, gathered in {:.2} s",
            car.name,
            h.mass,
            h.powertrain.torque.peak(),
            h.powertrain.forward,
            h.powertrain.final_drive,
            h.wheelbase,
            h.max_steer,
            pieces.len() - 1,
            car.wheels.len(),
            ride,
            state.position,
            surface.len(),
            gathered
        );
        Ok(Self {
            car: state,
            handling: h,
            surface,
            parts: car.parts,
            wheels: car.wheels,
            spin,
            ride,
            pieces,
            world,
            orbit: 0.0,
            lag: 0.0,
        })
    }

    /// Drives the car `dt` seconds with `input` held, in [`TICK`]s (what is left
    /// over waits for the next frame): it moves, and its wheels turn by as far as it
    /// rolled.
    pub fn step(&mut self, input: Input, dt: f32) {
        self.lag += if dt.is_finite() {
            dt.clamp(0.0, 0.25)
        } else {
            0.0
        };
        while self.lag >= TICK {
            self.lag -= TICK;
            self.car.step(&self.handling, input, TICK);
            let rolled = self.car.speed * TICK;
            for (a, w) in self.spin.iter_mut().zip(&self.wheels) {
                if w.radius > 0.0 {
                    *a = (*a + rolled / w.radius).rem_euclid(std::f32::consts::TAU);
                }
            }
        }
        self.world = raised(self.car.transform(&self.surface, &self.handling), self.ride);
    }

    /// Each of the car's instances where it is now, with its box in its own space.
    pub fn instances(&self) -> Vec<(usize, Instance, Bounds)> {
        let t = |p: &Piece| match p.part.and_then(|k| self.parts.get(k)) {
            Some(part) => {
                place_part(part, &self.wheels, self.car.steer, &self.spin).then(&self.world)
            }
            None => self.world,
        };
        (self.pieces.iter())
            .map(|p| (p.instance, scene::instance(&t(p)), p.local))
            .collect()
    }
}

/// The model of `mesh`, its materials filled in from `shaders` (the paint's colour
/// `paint`) where given.
fn dressed(
    meshes: &mut Meshes,
    mesh: &frostbite::level::Mesh,
    shaders: Option<&mut carshaders::Shaders>,
    paint: Option<[f32; 3]>,
) -> frostbite::Result<scene::Model> {
    let mut plan = scene::plan(meshes, mesh)?;
    let store = meshes.store();
    if let Some(shaders) = shaders {
        for m in &mut plan.materials {
            let shader = m
                .shader
                .and_then(|g| store.partition_name(&g))
                .unwrap_or("");
            let shader = shader.to_owned();
            shaders.fill(m, &shader, paint, |name| carshaders::partition(store, name));
        }
    }
    scene::decode(plan, &mut store.entries()?, store, None)
}

/// `t` moved `ride` metres along its up.
fn raised(mut t: Transform, ride: f32) -> Transform {
    t.trans = [0, 1, 2].map(|k| t.trans[k] + t.up[k] * ride);
    t
}

/// Where `part` is in the car's space: a wheel's part turned `spin` (radians, by
/// wheel) about the axle if it spins, then `steer` degrees about up if its wheel is a
/// front one (positive towards the car's heading's turn, as [`Car::steer`]), at its
/// wheel's centre; any other part where it is fitted.
pub fn place_part(part: &Part, wheels: &[Wheel], steer: f32, spin: &[f32]) -> Transform {
    let Some((w, wheel)) = part.wheel.and_then(|w| Some((w, wheels.get(w)?))) else {
        return part.transform;
    };
    let mut t = part.transform;
    if part.spins {
        // Rolling forward (+z), the top of the wheel goes forward: y towards z.
        let (s, c) = spin.get(w).copied().unwrap_or(0.0).sin_cos();
        t = t.then(&Transform {
            right: [1.0, 0.0, 0.0],
            up: [0.0, c, s],
            forward: [0.0, -s, c],
            trans: [0.0; 3],
        });
    }
    if wheel.front {
        // As the car's heading: from +z towards +x.
        let (s, c) = steer.to_radians().sin_cos();
        t = t.then(&Transform {
            right: [c, 0.0, -s],
            up: [0.0, 1.0, 0.0],
            forward: [s, 0.0, c],
            trans: [0.0; 3],
        });
    }
    t.trans = [0, 1, 2].map(|k| t.trans[k] + wheel.centre[k]);
    t
}

/// Where the car is and how it moves.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Car {
    /// Its centre of mass on the level (the drawn car's origin is taken to be there).
    pub position: [f32; 3],
    /// Degrees from +z towards +x, as the camera's yaw.
    pub heading: f32,
    /// Its velocity along the heading, in m/s; negative in reverse.
    pub speed: f32,
    /// Its velocity to its right, in m/s: sliding.
    pub slide: f32,
    /// How fast it turns, degrees per second, positive as the heading grows.
    pub yaw_rate: f32,
    /// Its acceleration along the heading and to its right at the last step, m/s².
    pub accel: [f32; 2],
    /// The front wheels' turn, in degrees; positive is right.
    pub steer: f32,
    /// The gear engaged: 1 is first, -1 reverse.
    pub gear: i8,
    /// Seconds left of a gear change, when nothing drives.
    pub shifting: f32,
    /// The engine's speed, rpm.
    pub rpm: f32,
    /// Each tyre's spin ratio at the last step, front left, front right, rear left,
    /// rear right: 0 rolling, 1 spinning or locked.
    pub spin: [f32; 4],
}

/// `x`'s sign, 0 for 0 (where `signum` gives 1).
fn sign(x: f32) -> f32 {
    if x == 0.0 { 0.0 } else { x.signum() }
}

/// The physics' fixed time step, in seconds: [`Driving::step`] moves the car in ticks
/// of this, whatever the frame time, so a run is the same at any frame rate.
pub const TICK: f32 = 1.0 / 120.0;
/// Below this speed, in m/s, a tyre's slip angle is taken against this speed instead,
/// so a car barely moving doesn't see huge angles from small sideways creep.
pub const SLIP_SPEED: f32 = 2.0;

impl Car {
    pub fn new(position: [f32; 3], heading: f32) -> Self {
        Self {
            position,
            heading,
            speed: 0.0,
            slide: 0.0,
            yaw_rate: 0.0,
            accel: [0.0; 2],
            steer: 0.0,
            gear: 1,
            shifting: 0.0,
            rpm: 0.0,
            spin: [0.0; 4],
        }
    }

    /// The car's forward and right directions on the level.
    pub fn axes(&self) -> ([f32; 3], [f32; 3]) {
        let (s, c) = self.heading.to_radians().sin_cos();
        ([s, 0.0, c], [c, 0.0, -s])
    }

    /// Moves the car `dt` seconds (best [`TICK`]) with `input` held, as a rigid body
    /// on four tyres. The engine's torque at its speed goes through the gear and final
    /// drive, an automatic gearbox shifting at the tuning's engine speeds, split
    /// between the axles by the torque split; the brakes' torque, held to what each
    /// tyre can take (anti-lock), and off the throttle the engine's friction slow
    /// it, with drag and rolling resistance. Each tyre pushes along itself as its
    /// grip at its spin ratio allows, spinning up when asked for more, and across
    /// itself as its grip at its slip angle allows, each taking from the other as its
    /// tuning says, on its share of the weight by the tuning's front weight bias at
    /// this speed (no load transfer: see DECISIONS "2026-12-04: The driven car's tyres
    /// and body"). Stopped, the brake held selects reverse, where it drives and the
    /// throttle brakes.
    pub fn step(&mut self, h: &Handling, input: Input, dt: f32) {
        let p = &h.powertrain;
        let input = Input::default().with(input);
        let u = self.speed;
        if u.abs() < STOPPED {
            if input.brake > input.throttle && self.gear > 0 {
                (self.gear, self.shifting) = (-1, 0.0);
            } else if input.throttle > input.brake && self.gear < 0 {
                (self.gear, self.shifting) = (1, 0.0);
            }
        }
        let reverse = self.gear < 0;
        // The pedals as one, towards the gear's way or against it; both floored
        // cancel, as the keys held together coast.
        let push = if reverse {
            input.brake - input.throttle
        } else {
            input.throttle - input.brake
        };
        let (drive, stop) = (push.max(0.0), (-push).max(0.0));

        let gear = p.gear(self.gear);
        let ratio = gear.ratio * p.final_drive;
        let r = p.wheel_radius;
        let rpm = (u.abs() / r * ratio * 60.0 / std::f32::consts::TAU).max(p.idle);
        self.rpm = rpm;
        if self.shifting > 0.0 {
            self.shifting = (self.shifting - dt).max(0.0);
        } else if !reverse {
            let n = usize::try_from(self.gear).unwrap_or(1);
            if drive > 0.0 && rpm >= gear.up_rpm && n < p.forward {
                (self.gear, self.shifting) = (self.gear + 1, p.change_time);
            } else if self.gear > 1 && rpm < gear.down_rpm {
                (self.gear, self.shifting) = (self.gear - 1, p.change_time);
            }
        }

        // The engine at the driven wheels, N·m: driving towards the gear's way, or
        // off the throttle its friction, against the way the car rolls.
        let way = if reverse { -1.0 } else { 1.0 };
        let (mut engine, mut friction) = (0.0, 0.0);
        if self.shifting == 0.0 {
            if drive > 0.0 && rpm < p.max_rpm {
                engine = way * drive * p.torque.at(rpm) * LB_FT * ratio * gear.efficiency;
            } else if drive == 0.0 && u != 0.0 {
                let gear_number = f32::from(self.gear.max(0));
                let f = p.friction.at(rpm).min(0.0) * p.engine_braking.at(gear_number);
                friction = -f * LB_FT * ratio;
            }
        }

        let wanted = input.steer * h.max_steer / (1.0 + u.abs() / STEER_HALVED_AT);
        let turn = STEER_RATE * dt;
        self.steer += (wanted - self.steer).clamp(-turn, turn);

        let m = h.mass;
        let weight = m * G;
        let mph = u.abs() / MPH;
        let front = (p.front_weight.at(mph) / 100.0).clamp(0.0, 1.0);
        let base = h.wheelbase.max(0.5);
        let track = h.half_track.max(0.3);
        // The axles from the centre of mass: the more weight on the front, the
        // nearer it is to the front axle.
        let axles = [(1.0 - front) * base, -front * base];
        let omega = self.yaw_rate.to_radians();
        let (mut force, mut torque) = ([0.0f32; 2], 0.0f32);
        for k in 0..4 {
            let (axle, right) = (k / 2, k % 2 == 1);
            let x = if right { track } else { -track };
            let z = axles[axle];
            let share = if axle == 0 { front } else { 1.0 - front };
            let load = weight * share / 2.0;
            // The wheel's velocity in the car's frame, then its own.
            let (vf, vr) = (u - omega * x, self.slide + omega * z);
            let delta = if axle == 0 {
                self.steer.to_radians()
            } else {
                0.0
            };
            let (sd, cd) = delta.sin_cos();
            let (along, across) = (vf * cd + vr * sd, -vf * sd + vr * cd);
            let angle = across.atan2(along.abs().max(SLIP_SPEED)).to_degrees();
            // What the wheel is asked to do, N along itself: its share of the
            // engine; its brake, rolling resistance and share of the engine's
            // friction against its rolling, none more than stops it this step.
            let drive_share = if axle == 0 {
                p.front_drive
            } else {
                1.0 - p.front_drive
            } / 2.0;
            let brake = if axle == 0 {
                p.front_brake.at(mph)
            } else {
                p.rear_brake.at(mph)
            } * LB_FT;
            let tyre = &p.tyres[axle];
            // The anti-lock lets the brake take what the engine's friction and
            // the rolling leave of the tyre's most.
            let other = friction * drive_share / r + ROLLING * load;
            let brake = (stop * brake / r).min((tyre.most(angle, true) * load - other).max(0.0));
            let resist = brake + other;
            let quarter = m / 4.0;
            let resist = resist.min(quarter * along.abs() / dt);
            let wanted = engine * drive_share / r - sign(along) * resist;
            let braking = along != 0.0 && sign(wanted) == -sign(along);
            let (long, spin) = if load > 0.0 {
                let slip = tyre.along(wanted / load, angle, braking);
                (sign(wanted) * slip.grip * load, slip.spin)
            } else {
                (0.0, 0.0)
            };
            self.spin[k] = spin;
            let grip = tyre.across(angle, spin, braking) * load;
            let lateral = -sign(angle) * grip.min(quarter * across.abs() / dt);
            // Back to the car's frame, and its turn about the centre of mass.
            let (ff, fr) = (long * cd - lateral * sd, long * sd + lateral * cd);
            force[0] += ff;
            force[1] += fr;
            torque += z * fr - x * ff;
        }
        // Drag against the velocity.
        let v2 = (u * u + self.slide * self.slide).sqrt();
        let drag = AIR / 2.0 * p.drag_area * v2;
        force[0] -= drag * u;
        force[1] -= drag * self.slide;
        self.accel = force.map(|f| f / m);

        let [w, _, l] = p.inertia_box;
        let inertia = m * (w * w + l * l) / 12.0;
        let omega = omega + torque / inertia.max(1.0) * dt;
        // Integrated on the level, then seen from the new heading.
        let (forward, right) = self.axes();
        let next_u = u + self.accel[0] * dt;
        let next_w = self.slide + self.accel[1] * dt;
        let v = [0, 2].map(|k| forward[k] * next_u + right[k] * next_w);
        self.yaw_rate = omega.to_degrees();
        self.heading = (self.heading + self.yaw_rate * dt).rem_euclid(360.0);
        let (forward, right) = self.axes();
        let mut speed = v[0] * forward[0] + v[1] * forward[2];
        self.slide = v[0] * right[0] + v[1] * right[2];
        // Resistance stops the car at rest rather than pushing it through.
        if engine == 0.0 && u != 0.0 && sign(speed) != sign(u) {
            speed = 0.0;
        }
        self.speed = speed.clamp(-h.top_speed, h.top_speed);
        self.position[0] += v[0] * dt;
        self.position[2] += v[1] * dt;
    }

    /// Sets the car on `surface`: its height at the middle, and its pitch and roll from
    /// the heights under its axles and sides. Where there is no surface it keeps its
    /// height and stays level.
    pub fn transform(&mut self, surface: &Surface, h: &Handling) -> Transform {
        let (forward, right) = self.axes();
        let [x, y, z] = self.position;
        let at = |along: f32, across: f32| {
            let p = [
                x + forward[0] * along + right[0] * across,
                z + forward[2] * along + right[2] * across,
            ];
            surface.height(p[0], p[1], y + STEP)
        };
        if let Some(ground) = at(0.0, 0.0) {
            self.position[1] = ground;
        }
        let y = self.position[1];
        let half = h.wheelbase / 2.0;
        let rise = |a: Option<f32>, b: Option<f32>| a.unwrap_or(y) - b.unwrap_or(y);
        let pitch = rise(at(half, 0.0), at(-half, 0.0));
        let roll = rise(at(0.0, h.half_track), at(0.0, -h.half_track));
        let f = normalize([forward[0] * h.wheelbase, pitch, forward[2] * h.wheelbase]);
        let r = normalize([
            right[0] * 2.0 * h.half_track,
            roll,
            right[2] * 2.0 * h.half_track,
        ]);
        let up = normalize(cross(f, r));
        let right = cross(up, f);
        Transform {
            right,
            up,
            forward: f,
            trans: self.position,
        }
    }

    /// The camera behind and above the car, looking at it: along its heading, or
    /// swung `orbit` degrees round it, looking that much to the right of its heading
    /// (90: from its left side).
    pub fn chase(&self, camera: &mut Camera, orbit: f32) {
        let yaw = self.heading + orbit;
        let (s, c) = yaw.to_radians().sin_cos();
        let [x, y, z] = self.position;
        camera.origin = [x - s * CHASE_BACK, y + CHASE_UP, z - c * CHASE_BACK];
        camera.yaw = yaw.rem_euclid(360.0);
        camera.pitch = CHASE_PITCH;
    }
}

/// The chase camera's place: metres behind the car and above it, and its pitch.
const CHASE_BACK: f32 = 7.0;
const CHASE_UP: f32 = 2.4;
const CHASE_PITCH: f32 = -10.0;

fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn normalize(v: [f32; 3]) -> [f32; 3] {
    let len = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    if len > 0.0 {
        v.map(|x| x / len)
    } else {
        [0.0, 1.0, 0.0]
    }
}

/// The side of the surface's cells, in metres.
const CELL: f32 = 8.0;

/// The scene's surfaces a car drives on around a point, for their heights: the
/// triangles of its roads and ground at each placement's first LOD, those not near
/// vertical, in a square around the point.
pub struct Surface {
    /// The square's corner (x, z) and its side in cells.
    min: [f32; 2],
    side: usize,
    triangles: Vec<[[f32; 3]; 3]>,
    /// The triangles over each cell, row by row.
    cells: Vec<Vec<u32>>,
}

impl Surface {
    /// The surfaces of `scene` within `reach` metres (along x and z) of `centre`.
    pub fn new(scene: &Scene, centre: [f32; 2], reach: f32) -> Self {
        let side = ((2.0 * reach / CELL).ceil() as usize).max(1);
        let min = [centre[0] - reach, centre[1] - reach];
        let max = [min[0] + side as f32 * CELL, min[1] + side as f32 * CELL];
        let mut s = Self {
            min,
            side,
            triangles: Vec::new(),
            cells: vec![Vec::new(); side * side],
        };
        let boxes = cull::instance_bounds(scene);
        let near = |i: usize| {
            boxes.get(i).copied().flatten().is_some_and(|b| {
                b[0][0] <= max[0] && b[1][0] >= min[0] && b[0][2] <= max[1] && b[1][2] >= min[1]
            })
        };
        for d in &scene.draws {
            // Roads and the ground: what a car drives on. Kerbs, pavements and the
            // rest are for collision to settle, with physics.
            if !matches!(
                d.shading,
                Shading::Asphalt(_) | Shading::Grey { .. } | Shading::Ground
            ) {
                continue;
            }
            let first = d.first_instance as usize;
            for i in first..first + d.instance_count as usize {
                let first_lod = scene.lods.get(i).map_or(0, |l| l.first);
                if d.lod != first_lod || !near(i) {
                    continue;
                }
                let Some(m) = scene.instances.get(i) else {
                    continue;
                };
                // As the shader places a vertex: x·right + y·up + z·forward + origin.
                let place = |v: [f32; 3]| {
                    [0, 1, 2]
                        .map(|k| m[k] * v[0] + m[4 + k] * v[1] + m[8 + k] * v[2] + m[4 * k + 3])
                };
                let start = d.first_index as usize;
                let end = (start + d.index_count as usize).min(scene.indices.len());
                for t in scene.indices[start..end].as_chunks::<3>().0 {
                    let vertex = |k: usize| {
                        let at = i64::from(t[k]) + i64::from(d.vertex_offset);
                        usize::try_from(at)
                            .ok()
                            .and_then(|at| scene.positions.get(at))
                            .copied()
                    };
                    let (Some(a), Some(b), Some(c)) = (vertex(0), vertex(1), vertex(2)) else {
                        continue;
                    };
                    s.add([place(a), place(b), place(c)]);
                }
            }
        }
        s
    }

    /// Adds triangle `t` (in world space) to the cells under it, unless it is near
    /// vertical (a wall) or degenerate.
    fn add(&mut self, t: [[f32; 3]; 3]) {
        let e1 = [0, 1, 2].map(|k| t[1][k] - t[0][k]);
        let e2 = [0, 1, 2].map(|k| t[2][k] - t[0][k]);
        let n = cross(e1, e2);
        let len = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
        if len.is_nan() || len <= 0.0 || n[1].abs() < 0.3 * len {
            return;
        }
        let cell = |v: f32, min: f32| ((v - min) / CELL).floor();
        let range = |k: usize, m: usize| {
            let lo = t.iter().map(|v| v[k]).fold(f32::INFINITY, f32::min);
            let hi = t.iter().map(|v| v[k]).fold(f32::NEG_INFINITY, f32::max);
            let (lo, hi) = (cell(lo, self.min[m]), cell(hi, self.min[m]));
            let last = self.side as f32 - 1.0;
            (lo <= last && hi >= 0.0).then(|| (lo.max(0.0) as usize, hi.min(last) as usize))
        };
        let (Some((x0, x1)), Some((z0, z1))) = (range(0, 0), range(2, 1)) else {
            return;
        };
        let index = self.triangles.len() as u32;
        self.triangles.push(t);
        for row in z0..=z1 {
            for column in x0..=x1 {
                self.cells[row * self.side + column].push(index);
            }
        }
    }

    /// The highest surface at (`x`, `z`) no higher than `ceiling`, if any.
    pub fn height(&self, x: f32, z: f32, ceiling: f32) -> Option<f32> {
        let column = ((x - self.min[0]) / CELL).floor();
        let row = ((z - self.min[1]) / CELL).floor();
        let side = self.side as f32;
        if !(0.0..side).contains(&column) || !(0.0..side).contains(&row) {
            return None;
        }
        let cell = &self.cells[row as usize * self.side + column as usize];
        cell.iter()
            .filter_map(|&i| on(&self.triangles[i as usize], x, z))
            .filter(|&y| y <= ceiling)
            .reduce(f32::max)
    }

    /// How many triangles it holds.
    pub fn len(&self) -> usize {
        self.triangles.len()
    }
}

/// The height of triangle `t` at (`x`, `z`), if that point is over it.
fn on(t: &[[f32; 3]; 3], x: f32, z: f32) -> Option<f32> {
    let [a, b, c] = t;
    let det = (b[2] - c[2]) * (a[0] - c[0]) + (c[0] - b[0]) * (a[2] - c[2]);
    if det.abs() < 1e-9 {
        return None;
    }
    let u = ((b[2] - c[2]) * (x - c[0]) + (c[0] - b[0]) * (z - c[2])) / det;
    let v = ((c[2] - a[2]) * (x - c[0]) + (a[0] - c[0]) * (z - c[2])) / det;
    let w = 1.0 - u - v;
    const SLACK: f32 = -1e-5;
    (u >= SLACK && v >= SLACK && w >= SLACK).then(|| u * a[1] + v * b[1] + w * c[1])
}

#[cfg(test)]
mod tests {
    use super::*;
    use frostbite::level::Mesh;
    use nfsh_render::scene::{Draw, Lods};

    fn gtr() -> Handling {
        Handling {
            mass: 1740.0,
            wheelbase: 2.782,
            top_speed: 230.0 * MPH,
            max_steer: 35.0,
            half_track: 0.79,
            powertrain: frostbite::powertrain::Powertrain::gtr(),
        }
    }

    fn held(throttle: bool, brake: bool, left: bool, right: bool) -> Input {
        Input::keys(throttle, brake, left, right)
    }

    fn run(car: &mut Car, input: Input, seconds: f32) {
        let h = gtr();
        for _ in 0..(seconds / TICK).round() as usize {
            car.step(&h, input, TICK);
        }
    }

    /// Seconds from rest to `speed` (m/s) at full throttle.
    fn time_to(speed: f32) -> f32 {
        let (h, mut car) = (gtr(), Car::new([0.0; 3], 0.0));
        let mut t = 0.0;
        while car.speed < speed && t < 120.0 {
            car.step(&h, held(true, false, false, false), TICK);
            t += TICK;
        }
        t
    }

    #[test]
    fn the_engine_pulls_through_the_gears_as_tuned() {
        // 0-100 km/h: 621 N·m through 4.06 and 3.7 is about 1.3 g in first, under
        // the four driven tyres' 1.7; then second. The real car's is 2.9 s.
        let hundred = time_to(100.0 / 3.6);
        assert!(hundred > 2.5 && hundred < 3.5, "{hundred}");
        // A quarter of that again to 200 km/h is far too quick: drag and the taller
        // gears slow it (the real car takes about 10 s).
        let two_hundred = time_to(200.0 / 3.6);
        assert!(two_hundred > 8.0 && two_hundred < 14.0, "{two_hundred}");
        let mut car = Car::new([0.0; 3], 0.0);
        run(&mut car, held(true, false, false, false), 1.0);
        assert_eq!(car.gear, 1);
        assert!(car.position[2] > 3.0 && car.position[0].abs() < 1e-4);
        run(&mut car, held(true, false, false, false), 4.0);
        assert!(car.gear >= 3, "{}", car.gear);
    }

    #[test]
    fn drag_sets_the_top_speed_in_sixth() {
        let p = frostbite::powertrain::Powertrain::gtr();
        let mut car = Car::new([0.0; 3], 0.0);
        run(&mut car, held(true, false, false, false), 120.0);
        // Drag holds it in sixth at about 330 km/h (the real car's is 315), short of
        // the limiter's 349 km/h (7350 rpm through 0.76 and 3.7 on 0.354 m wheels)
        // and of the 230 mph ceiling.
        let limiter = p.max_rpm / 60.0 * std::f32::consts::TAU * p.wheel_radius / (0.76 * 3.7);
        assert_eq!(car.gear, 6);
        let top = car.speed * 3.6;
        assert!(top > 320.0 && top < 340.0 && car.speed < limiter, "{top}");
        run(&mut car, held(true, false, false, false), 10.0);
        assert!((car.speed * 3.6 - top).abs() < 0.1);
    }

    #[test]
    fn braking_stops_then_reverses_and_coasting_stops() {
        let mut car = Car::new([0.0; 3], 90.0);
        (car.speed, car.gear) = (30.0, 4);
        // The brakes' 7200 lb-ft on 0.354 m wheels is about 1.6 g, with the engine's
        // friction and drag a little more; the anti-lock holds each tyre to its 1.8
        // times its load, so none locks.
        run(&mut car, held(false, true, false, false), 1.0);
        let decel = 30.0 - car.speed;
        assert!(decel > 1.6 * G && decel < 1.8 * G + 0.6, "{decel}");
        assert!(car.spin.iter().all(|&s| s <= 0.05 + 1e-4), "{:?}", car.spin);
        run(&mut car, held(false, true, false, false), 2.0);
        // Through rest the brake held backs the car up, in reverse, as far as
        // reverse's 3.31 and the limiter let it.
        assert_eq!(car.gear, -1);
        assert!(car.speed < 0.0);
        run(&mut car, held(false, true, false, false), 20.0);
        let p = frostbite::powertrain::Powertrain::gtr();
        let limiter = p.max_rpm / 60.0 * std::f32::consts::TAU * p.wheel_radius / (3.31 * 3.7);
        // (The limiter cuts the torque from the next step: a hair past it.)
        assert!(
            -car.speed > limiter * 0.97 && -car.speed < limiter * 1.01,
            "{}",
            car.speed
        );
        // Heading 90° is +x: it went that way, then back. Released, it stops.
        run(&mut car, Input::default(), 20.0);
        assert_eq!(car.speed, 0.0);
        // The throttle at rest takes first again.
        run(&mut car, held(true, false, false, false), 0.5);
        assert!(car.gear == 1 && car.speed > 0.0);
        car.speed = 3.0;
        run(&mut car, Input::default(), 3.0);
        assert_eq!(car.speed, 0.0);
    }

    #[test]
    fn off_the_throttle_the_engine_brakes_harder_in_a_low_gear() {
        let slowed = |gear: i8| {
            let mut car = Car::new([0.0; 3], 0.0);
            (car.speed, car.gear) = (15.0, gear);
            run(&mut car, Input::default(), 0.05);
            15.0 - car.speed
        };
        assert!(slowed(1) > slowed(2) && slowed(2) > 0.0);
    }

    #[test]
    fn steering_turns_the_way_held_tighter_when_slow() {
        let turned = |speed: f32, right: bool| {
            let mut car = Car::new([0.0; 3], 0.0);
            car.speed = speed;
            run(&mut car, held(false, false, !right, right), 1.0);
            (car.heading + 180.0).rem_euclid(360.0) - 180.0
        };
        // Right is towards +x: the heading grows.
        assert!(turned(10.0, true) > 0.0 && turned(10.0, false) < 0.0);
        // At rest it doesn't turn; the yaw rate peaks at moderate speed and the lock
        // closes at high speed, so the turning circle widens with speed.
        assert_eq!(turned(0.0, true), 0.0);
        let radius = |v: f32| v / turned(v, true).to_radians();
        assert!(radius(40.0) > radius(10.0));
        // Released, the wheels come back straight.
        let mut car = Car::new([0.0; 3], 0.0);
        run(&mut car, held(false, false, false, true), 1.0);
        run(&mut car, Input::default(), 1.0);
        assert_eq!(car.steer, 0.0);
    }

    /// The most sideways acceleration (in g) and slide angle
    /// (degrees) over `seconds` from `speed` m/s holding `input`, and the car after.
    fn corner(speed: f32, input: Input, seconds: f32) -> (f32, f32, Car) {
        let h = gtr();
        let mut car = Car::new([0.0; 3], 0.0);
        (car.speed, car.gear) = (speed, 3);
        let (mut most_g, mut most_slide) = (0.0f32, 0.0f32);
        for _ in 0..(seconds / TICK).round() as usize {
            car.step(&h, input, TICK);
            most_g = most_g.max(car.accel[1].abs() / G);
            most_slide = most_slide.max(car.slide.atan2(car.speed.abs()).to_degrees().abs());
        }
        (most_g, most_slide, car)
    }

    #[test]
    fn the_tyres_hold_a_corner_up_to_their_grip() {
        let right = Input {
            steer: 1.0,
            ..Input::default()
        };
        // At 25 m/s the lock is 13°: the soft front tyres turn it at well over 1 g,
        // never past the tyres' most (2.25 g at the rear), and the stiff rear keeps
        // it pointing where it goes: it turns right without spinning.
        let (g, slide, car) = corner(25.0, right, 2.0);
        assert!(g > 1.0 && g < 2.3, "{g}");
        assert!(slide < 10.0, "{slide}");
        assert!(car.heading > 30.0 && car.heading < 180.0, "{}", car.heading);
        assert!(car.position[0] > 0.0);
        // At 60 m/s the lock closes to 7.6°: still within the tyres, still stable.
        let (g, slide, car) = corner(60.0, right, 2.0);
        assert!(g > 1.0 && g < 2.3 && slide < 10.0, "{g} {slide}");
        assert!(car.yaw_rate > 0.0);
        // Left is the mirror.
        let left = Input {
            steer: -1.0,
            ..Input::default()
        };
        let (_, _, mirrored) = corner(25.0, left, 2.0);
        let back = 360.0 - mirrored.heading;
        let (_, _, car) = corner(25.0, right, 2.0);
        assert!((back - car.heading).abs() < 1e-2, "{back} {}", car.heading);
        assert!((mirrored.position[0] + car.position[0]).abs() < 1e-2);
    }

    #[test]
    fn released_the_car_runs_straight_and_a_slide_dies_away() {
        // Thrown sideways at 20 m/s, the tyres take the slide out and it settles.
        let mut car = Car::new([0.0; 3], 0.0);
        (car.speed, car.slide, car.gear) = (20.0, 4.0, 3);
        run(&mut car, Input::default(), 2.0);
        assert!(car.slide.abs() < 0.05, "{}", car.slide);
        assert!(car.yaw_rate.abs() < 1.0, "{}", car.yaw_rate);
        // Pushed sideways at rest, it stops rather than creeping on.
        let mut car = Car::new([0.0; 3], 0.0);
        car.slide = 1.0;
        run(&mut car, Input::default(), 1.0);
        assert!(car.slide.abs() < 1e-3, "{}", car.slide);
    }

    #[test]
    fn the_run_is_the_same_at_any_frame_rate() {
        let driving = || Driving {
            car: Car::new([0.0; 3], 0.0),
            handling: gtr(),
            surface: Surface::new(&Scene::default(), [0.0; 2], 10.0),
            parts: Vec::new(),
            wheels: Vec::new(),
            spin: Vec::new(),
            ride: 0.15,
            pieces: Vec::new(),
            world: Transform::IDENTITY,
            orbit: 0.0,
            lag: 0.0,
        };
        let input = Input {
            throttle: 1.0,
            steer: 0.4,
            ..Input::default()
        };
        let (mut slow, mut fast) = (driving(), driving());
        for _ in 0..90 {
            slow.step(input, 1.0 / 30.0);
        }
        for _ in 0..360 {
            fast.step(input, 1.0 / 120.0);
        }
        assert_eq!(slow.car, fast.car);
        assert!(slow.car.speed > 10.0);
    }

    #[test]
    fn the_pad_maps_its_stick_and_triggers_past_the_dead_zone() {
        // At rest, and within the dead zone, nothing is held.
        assert_eq!(pad(0.0, 0.0, 0.0), Input::default());
        assert_eq!(
            pad(DEAD_ZONE * 0.9, DEAD_ZONE, -DEAD_ZONE),
            Input::default()
        );
        // Full travel is the full range, left stick across steers, right trigger
        // drives, left trigger brakes.
        let full = pad(1.0, 1.0, 1.0);
        assert_eq!((full.steer, full.throttle, full.brake), (1.0, 1.0, 1.0));
        assert_eq!(pad(-1.0, 0.0, 0.0).steer, -1.0);
        // Past the dead zone it rises from 0, in proportion, without a step.
        let half = pad(0.0, (1.0 + DEAD_ZONE) / 2.0, 0.0).throttle;
        assert!((half - 0.5).abs() < 1e-6, "{half}");
        assert!(pad(0.0, DEAD_ZONE + 0.01, 0.0).throttle < 0.02);
        assert!((pad(-0.56, 0.0, 0.0).steer + 0.5).abs() < 1e-6);
        // Out of range or not a number, it stays in range.
        let wild = pad(f32::NAN, 7.0, -3.0);
        assert_eq!((wild.steer, wild.throttle, wild.brake), (0.0, 1.0, 0.0));
    }

    #[test]
    fn keys_and_pad_together() {
        let keys = Input::keys(true, false, true, false);
        assert_eq!((keys.throttle, keys.brake, keys.steer), (1.0, 0.0, -1.0));
        let both = keys.with(pad(1.0, 0.0, 0.5));
        // Each pedal as far as either; the steering summed, within the lock.
        assert_eq!(both.throttle, 1.0);
        assert!(both.brake > 0.0 && both.brake < 1.0);
        assert_eq!(both.steer, 0.0);
        assert_eq!(
            Input::keys(false, false, false, true)
                .with(pad(1.0, 0.0, 0.0))
                .steer,
            1.0
        );
    }

    #[test]
    fn a_light_pedal_is_gentler_and_half_lock_turns_less() {
        let speed = |throttle: f32| {
            let mut car = Car::new([0.0; 3], 0.0);
            run(
                &mut car,
                Input {
                    throttle,
                    ..Input::default()
                },
                1.0,
            );
            car.speed
        };
        // In first the torque scales with the pedal, a little less as the engine
        // turns slower, down its torque curve.
        let ratio = speed(0.5) / speed(1.0);
        assert!(ratio > 0.42 && ratio < 0.52, "{ratio}");
        // Both pedals floored coast, as the keys held together do.
        let mut car = Car::new([0.0; 3], 0.0);
        car.speed = 10.0;
        run(
            &mut car,
            Input {
                throttle: 1.0,
                brake: 1.0,
                steer: 0.0,
            },
            1.0,
        );
        let mut coasting = Car::new([0.0; 3], 0.0);
        coasting.speed = 10.0;
        run(&mut coasting, Input::default(), 1.0);
        assert_eq!(car.speed, coasting.speed);
        // In first the engine's friction slows it hard, as the tuning has it.
        assert!(car.speed > 2.0 && car.speed < 10.0, "{}", car.speed);
        let heading = |steer: f32| {
            let mut car = Car::new([0.0; 3], 0.0);
            car.speed = 10.0;
            run(
                &mut car,
                Input {
                    steer,
                    ..Input::default()
                },
                1.0,
            );
            car.heading
        };
        assert!(heading(0.5) > 0.0 && heading(0.5) < heading(1.0));
    }

    /// A scene of one placed quad, 20 m square, rising 1 m along +z, at height 5.
    fn ramp(at: [f32; 3]) -> Scene {
        let mut s = Scene {
            positions: vec![
                [-10.0, 0.0, -10.0],
                [10.0, 0.0, -10.0],
                [10.0, 1.0, 10.0],
                [-10.0, 1.0, 10.0],
            ],
            indices: vec![0, 1, 2, 0, 2, 3],
            instances: vec![[
                1.0, 0.0, 0.0, at[0], 0.0, 1.0, 0.0, at[1], 0.0, 0.0, 1.0, at[2],
            ]],
            lods: vec![Lods::ONE],
            ..Default::default()
        };
        s.draws.push(Draw {
            first_index: 0,
            index_count: 6,
            vertex_offset: 0,
            first_instance: 0,
            instance_count: 1,
            lod: 0,
            texture: None,
            layers: [None; 6],
            normal_map: None,
            shading: Shading::Ground,
        });
        s
    }

    #[test]
    fn the_car_stands_on_the_surface_under_it() {
        let scene = ramp([100.0, 5.0, 200.0]);
        let surface = Surface::new(&scene, [100.0, 200.0], 50.0);
        assert_eq!(surface.len(), 2);
        let h = surface.height(100.0, 200.0, 100.0).unwrap();
        assert!((h - 5.5).abs() < 1e-4);
        // Not above the ceiling, not off the quad, not off the square.
        assert_eq!(surface.height(100.0, 200.0, 5.0), None);
        assert_eq!(surface.height(115.0, 200.0, 100.0), None);
        assert_eq!(surface.height(1000.0, 200.0, 100.0), None);
        // Facing +z up the ramp, the car is set on it, nose up.
        let mut car = Car::new([100.0, 6.0, 200.0], 0.0);
        let t = car.transform(&surface, &gtr());
        assert!((t.trans[1] - 5.5).abs() < 1e-4);
        assert!(t.forward[1] > 0.04 && t.up[1] > 0.99);
        assert!(t.right[1].abs() < 1e-4);
        // Off the surface it keeps its height, level.
        let mut away = Car::new([500.0, 3.0, 500.0], 0.0);
        let t = away.transform(&surface, &gtr());
        assert_eq!((t.trans[1], t.up), (3.0, [0.0, 1.0, 0.0]));
    }

    #[test]
    fn a_rotated_placement_is_driven_on_where_it_is_drawn() {
        // The ramp turned a quarter round, its rise along +z now along +x.
        let mut scene = ramp([100.0, 5.0, 200.0]);
        scene.instances[0] = [
            0.0, 0.0, -1.0, 100.0, 0.0, 1.0, 0.0, 5.0, 1.0, 0.0, 0.0, 200.0,
        ];
        let surface = Surface::new(&scene, [100.0, 200.0], 50.0);
        let h = surface.height(105.0, 200.0, 100.0).unwrap();
        assert!((h - 5.75).abs() < 1e-4, "{h}");
    }

    fn mesh() -> Mesh {
        Mesh {
            name: "wheel".into(),
            kind: "RigidMeshAsset".into(),
            partition: [0; 16],
        }
    }

    /// The GT-R's front left and rear right wheels, as its blueprint has them.
    const WHEELS: [Wheel; 2] = [
        Wheel {
            centre: [0.781, 0.192, 1.391],
            front: true,
            radius: 0.34,
        },
        Wheel {
            centre: [-0.799, 0.192, -1.391],
            front: false,
            radius: 0.34,
        },
    ];

    fn part(wheel: usize, spins: bool) -> Part {
        Part {
            mesh: mesh(),
            transform: Transform::IDENTITY,
            wheel: Some(wheel),
            spins,
        }
    }

    fn close(a: [f32; 3], b: [f32; 3]) -> bool {
        (0..3).all(|k| (a[k] - b[k]).abs() < 1e-4)
    }

    #[test]
    fn the_wheels_go_at_their_centres_and_the_front_ones_steer() {
        let still = [0.0; 2];
        // Straight, a wheel's part is at its centre, as fitted.
        let t = place_part(&part(0, true), &WHEELS, 0.0, &still);
        assert!(close(t.trans, WHEELS[0].centre));
        assert!(close(t.right, [1.0, 0.0, 0.0]) && close(t.forward, [0.0, 0.0, 1.0]));
        // Steered right, the front wheel turns as the heading would: its forward
        // towards +x. Its centre stays.
        let t = place_part(&part(0, true), &WHEELS, 30.0, &still);
        assert!(close(t.trans, WHEELS[0].centre));
        assert!(close(t.forward, [0.5, 0.0, 0.866_025_4]));
        // The rear wheel doesn't steer.
        let t = place_part(&part(1, true), &WHEELS, 30.0, &still);
        assert!(close(t.forward, [0.0, 0.0, 1.0]) && close(t.trans, WHEELS[1].centre));
        // A part on no wheel stays where it was fitted.
        let body = Part {
            wheel: None,
            transform: Transform {
                trans: [0.0, 0.5, 2.0],
                ..Transform::IDENTITY
            },
            ..part(0, true)
        };
        assert_eq!(place_part(&body, &WHEELS, 30.0, &still), body.transform);
    }

    #[test]
    fn the_wheels_roll_with_the_car_and_calipers_dont() {
        let quarter = [std::f32::consts::FRAC_PI_2; 2];
        // A quarter turn rolling forward: the wheel's top (its up) comes forward.
        let t = place_part(&part(1, true), &WHEELS, 0.0, &quarter);
        assert!(close(t.up, [0.0, 0.0, 1.0]) && close(t.forward, [0.0, -1.0, 0.0]));
        let caliper = place_part(&part(1, false), &WHEELS, 0.0, &quarter);
        assert!(close(caliper.up, [0.0, 1.0, 0.0]));
        // Driving turns each wheel by the distance over its radius.
        let mut d = Driving {
            car: Car::new([0.0; 3], 0.0),
            handling: gtr(),
            surface: Surface::new(&Scene::default(), [0.0; 2], 10.0),
            parts: vec![part(0, true)],
            wheels: WHEELS.to_vec(),
            spin: vec![0.0; 2],
            ride: 0.15,
            pieces: Vec::new(),
            world: Transform::IDENTITY,
            orbit: 0.0,
            lag: 0.0,
        };
        d.car.speed = 10.0;
        d.step(Input::default(), 0.01);
        let rolled = d.car.position[2];
        assert!((d.spin[0] - rolled / 0.34).abs() < 1e-5, "{:?}", d.spin);
        // The car stands its ride height above where it is.
        assert!((d.world.trans[1] - 0.15).abs() < 1e-6);
    }
}
