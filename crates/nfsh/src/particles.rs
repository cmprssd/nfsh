//! The driven car's particles and the rain: tyre smoke from its slip, sparks from its
//! blows, spray off its tyres on a wet road, as a fixed [`Pool`] that never allocates
//! after it is made; and the rain around the camera, a fixed set of streaks placed by
//! their index and the time, with no state at all ([`rain`]). What breaks throws its
//! effect's particles into the same pool, as its emitters' graphs say ([`Pool::effect`]).
//! Both are written as [`Particle`] instances for the renderer's one instanced draw
//! (`nfsh_render::particles`).

use nfsh_render::particles::Particle;

use frostbite::emitter::{Curve, Effect};
use frostbite::level::Transform;
use frostbite::weather::Weather;

use crate::drive::{Blows, Car, Driving, Surface};
use crate::effects::Skid;
use crate::props::Struck;

/// The most particles alive at once: a new one past this replaces the oldest
/// (decided by Claude, pending review: what the HD 630 draws at full screen within a
/// millisecond, smoke being large and soft).
pub const POOL: usize = 768;
/// The most raindrops drawn: the heaviest rain.
pub const RAIN: usize = 1536;
/// A spark's colour when it is thrown: hot, added to what is behind (no opacity).
const SPARK: [f32; 4] = [1.0, 0.75, 0.4, 0.0];
/// Metres per second squared down.
const GRAVITY: f32 = 9.81;

/// What a particle is: how it moves and how it looks as it ages.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Kind {
    /// Rises a little, slows, grows and fades: a tyre's smoke.
    Smoke,
    /// Falls, glowing, drawn along its path: a blow's spark.
    Spark,
    /// Thrown up off a wet road, falls, fades: a tyre's spray.
    Spray,
    /// Thrown by an effect's emitter, moving and fading as its graph says.
    Thrown(Thrown),
}

/// How a particle an emitter threw moves and looks ([`frostbite::emitter::Emitter`]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Thrown {
    gravity: f32,
    drag: f32,
    /// What it keeps of its speed as it bounces on the ground at `floor` (m up), if it
    /// does; else it falls through.
    bounce: Option<f32>,
    floor: f32,
    /// Its opacity, and its size against its size at birth, over its life.
    opacity: Curve,
    grow: Curve,
    /// It glows: added to what is behind.
    glows: bool,
}

/// What a solid particle's colour is multiplied by for its texture, which the store
/// doesn't hold (decided by Claude, pending review: an 18% grey card; Heat's crash debris
/// colours, up to 2.5, multiply dark debris atlases). Soft ones, whose opacity changes over
/// their life (dust and smoke), keep their own colour.
const SOLID_TEXTURE: f32 = 0.18;

/// Below this, m/s, a bounce stops it on the ground (`RestSpeedThreshold` of Heat's crash
/// debris).
const REST: f32 = 0.7;

#[derive(Debug, Clone, Copy, PartialEq)]
struct Live {
    kind: Kind,
    at: [f32; 3],
    v: [f32; 3],
    /// Seconds since it was made, and how long it lives.
    age: f32,
    life: f32,
    /// Its size, half across in metres, at birth and at its death.
    size: [f32; 2],
    /// Its colour, linear, and opacity at birth.
    colour: [f32; 4],
}

/// The particles alive, at most [`POOL`], with the random numbers that place new ones.
pub struct Pool {
    live: Vec<Live>,
    /// Where the next particle past a full pool goes: the oldest, round the pool.
    replace: usize,
    seed: u32,
    /// Particles owed to the emitters: a fraction left from one step to the next, so a
    /// rate below one a frame still makes them.
    owed: [f32; 3],
}

impl Default for Pool {
    fn default() -> Self {
        Self::new()
    }
}

/// How the scene around the car colours what it throws: the light on smoke and spray
/// (1 at midday, low at night), and how wet the road is (0 dry to 1 soaked).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Around {
    pub light: f32,
    pub wet: f32,
}

impl Pool {
    pub fn new() -> Self {
        Self {
            live: Vec::with_capacity(POOL),
            replace: 0,
            seed: 0x9e37_79b9,
            owed: [0.0; 3],
        }
    }

    /// A number from 0 to 1 (xorshift).
    fn random(&mut self) -> f32 {
        let mut x = self.seed;
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        self.seed = x;
        (x >> 8) as f32 / (1u32 << 24) as f32
    }

    /// A number from -1 to 1.
    fn spread(&mut self) -> f32 {
        self.random() * 2.0 - 1.0
    }

    fn add(&mut self, p: Live) {
        if !p.at.iter().chain(&p.v).all(|x| x.is_finite()) {
            return;
        }
        if self.live.len() < POOL {
            self.live.push(p);
        } else {
            self.replace %= POOL;
            self.live[self.replace] = p;
            self.replace += 1;
        }
    }

    /// Moves every particle `dt` seconds and drops those whose life is over.
    pub fn tick(&mut self, dt: f32) {
        if dt.is_nan() || dt <= 0.0 {
            return;
        }
        let dt = dt.min(0.1);
        let mut k = 0;
        while k < self.live.len() {
            let p = &mut self.live[k];
            // One whose emitter starts later waits, unseen.
            let waiting = p.age < 0.0;
            p.age += dt;
            if p.age >= p.life {
                self.live.swap_remove(k);
                continue;
            }
            k += 1;
            if waiting {
                continue;
            }
            let (drag, fall) = match p.kind {
                // Smoke drifts up and is held back by the air at once.
                Kind::Smoke => (2.5, -0.6),
                Kind::Spark => (0.6, GRAVITY),
                Kind::Spray => (1.8, GRAVITY * 0.5),
                Kind::Thrown(t) => (t.drag, t.gravity),
            };
            let keep = (-drag * dt).exp();
            p.v = [p.v[0] * keep, p.v[1] * keep - fall * dt, p.v[2] * keep];
            for (a, v) in p.at.iter_mut().zip(p.v) {
                *a += v * dt;
            }
            if let Kind::Thrown(Thrown {
                bounce: Some(b),
                floor,
                ..
            }) = p.kind
                && p.at[1] < floor
            {
                p.at[1] = floor;
                p.v[1] = if -p.v[1] * b < REST { 0.0 } else { -p.v[1] * b };
                // It slides to a stop on the ground (decided by Claude, pending review:
                // Heat's friction for them isn't read).
                if p.v[1] == 0.0 {
                    p.v[0] *= 0.8;
                    p.v[2] *= 0.8;
                }
            }
        }
    }

    /// Smoke off each tyre of `car` (its contacts `tyres`) that slips or spins
    /// (`skid`, by tyre), `dt` seconds' worth: as many as it slips, lit by `around`.
    pub fn smoke(
        &mut self,
        car: &Car,
        tyres: [[f32; 3]; 4],
        skid: [f32; 4],
        dt: f32,
        around: Around,
    ) {
        let (forward, right) = car.axes();
        let v = [0, 2].map(|k| forward[k] * car.speed + right[k] * car.slide);
        for (k, &s) in skid.iter().enumerate() {
            if s.is_nan() || s <= 0.05 {
                continue;
            }
            // Up to 60 a second a tyre at full slip (decided by Claude, pending review).
            let n = self.owe(0, 60.0 * s * dt);
            for _ in 0..n {
                let grey = 0.55 * around.light.clamp(0.05, 1.0);
                let at = tyres[k];
                let p = Live {
                    kind: Kind::Smoke,
                    at: [
                        at[0] + 0.2 * self.spread(),
                        at[1] + 0.2,
                        at[2] + 0.2 * self.spread(),
                    ],
                    // Left behind: a share of the car's speed, and a little each way.
                    v: [
                        v[0] * 0.15 + self.spread(),
                        0.6 + 0.4 * self.random(),
                        v[1] * 0.15 + self.spread(),
                    ],
                    age: 0.0,
                    life: 1.6 + 1.2 * self.random(),
                    size: [0.35, 2.2 + 0.8 * self.random()],
                    colour: [grey, grey, grey, 0.35 * s.min(1.0)],
                };
                self.add(p);
            }
        }
    }

    /// Sparks from a blow at `at` (on the ground under the touching point) closing at
    /// `speed` m/s, thrown out along `out` (level, unit) and back along the car's way
    /// `v` (m/s on the level).
    pub fn sparks(&mut self, at: [f32; 3], speed: f32, v: [f32; 2]) {
        // From 3 m/s a blow throws sparks, 40 at 20 m/s and over (decided by Claude,
        // pending review).
        if speed.is_nan() || speed <= 3.0 {
            return;
        }
        let n = (2.0 * speed).min(40.0) as usize;
        for _ in 0..n {
            let throw = 2.0 + 0.25 * speed * self.random();
            let p = Live {
                kind: Kind::Spark,
                at: [at[0], at[1] + 0.3 + 0.3 * self.random(), at[2]],
                v: [
                    v[0] * 0.6 + throw * self.spread(),
                    1.0 + 3.0 * self.random(),
                    v[1] * 0.6 + throw * self.spread(),
                ],
                age: 0.0,
                life: 0.25 + 0.45 * self.random(),
                size: [0.025, 0.015],
                colour: SPARK,
            };
            self.add(p);
        }
    }

    /// Sparks along a wall the car slides on at `speed` m/s, `dt` seconds' worth, from
    /// `at` (on the ground under the touching point).
    pub fn scrape(&mut self, at: [f32; 3], speed: f32, v: [f32; 2], dt: f32) {
        if speed.is_nan() || speed <= 2.0 {
            return;
        }
        // 6 a second for each m/s it slides (decided by Claude, pending review).
        let n = self.owe(1, 6.0 * speed * dt);
        for _ in 0..n {
            let p = Live {
                kind: Kind::Spark,
                at: [at[0], at[1] + 0.3 + 0.2 * self.random(), at[2]],
                v: [
                    v[0] * 0.5 + 1.5 * self.spread(),
                    0.5 + 2.0 * self.random(),
                    v[1] * 0.5 + 1.5 * self.spread(),
                ],
                age: 0.0,
                life: 0.2 + 0.3 * self.random(),
                size: [0.02, 0.012],
                colour: SPARK,
            };
            self.add(p);
        }
    }

    /// Spray off the rear tyres `tyres` of `car` on a road `around.wet`, as fast as it
    /// goes, `dt` seconds' worth.
    pub fn spray(&mut self, car: &Car, tyres: [[f32; 3]; 4], dt: f32, around: Around) {
        let speed = car.speed.hypot(car.slide);
        if around.wet.is_nan() || around.wet <= 0.05 || speed.is_nan() || speed <= 4.0 {
            return;
        }
        let (forward, right) = car.axes();
        let v = [0, 2].map(|k| forward[k] * car.speed + right[k] * car.slide);
        // Up to 50 a second a tyre at 30 m/s on a soaked road (decided by Claude,
        // pending review).
        let rate = 50.0 * around.wet * (speed / 30.0).min(1.0);
        for at in &tyres[2..] {
            let n = self.owe(2, rate * dt);
            for _ in 0..n {
                let grey = 0.7 * around.light.clamp(0.05, 1.0);
                let p = Live {
                    kind: Kind::Spray,
                    at: [
                        at[0] + 0.15 * self.spread(),
                        at[1] + 0.1,
                        at[2] + 0.15 * self.spread(),
                    ],
                    v: [
                        v[0] * 0.5 + 0.8 * self.spread(),
                        1.0 + 1.5 * self.random(),
                        v[1] * 0.5 + 0.8 * self.spread(),
                    ],
                    age: 0.0,
                    life: 0.5 + 0.5 * self.random(),
                    size: [0.2, 0.9],
                    colour: [grey, grey, grey * 1.05, 0.22 * around.wet],
                };
                self.add(p);
            }
        }
    }

    /// The particles of `effect` started at `place` (its emitters' offsets and ways
    /// turned as it stands) by a car going `v` (m/s on the level), bouncing on the
    /// ground at `floor` m up, lit by `light`: each emitter's count, alike but for their
    /// random numbers.
    pub fn effect(
        &mut self,
        effect: &Effect,
        place: &Transform,
        floor: f32,
        v: [f32; 2],
        light: f32,
    ) {
        let light = light.clamp(0.05, 1.0);
        for e in &effect.emitters {
            if self.random() >= e.probability {
                continue;
            }
            let thrown = Thrown {
                gravity: e.gravity,
                drag: e.drag,
                bounce: e.bounce,
                floor,
                opacity: e.opacity,
                grow: e.grow,
                glows: e.emissive,
            };
            let texture = match e.opacity {
                Curve::Const(_) if !e.emissive => SOLID_TEXTURE,
                _ => 1.0,
            };
            for _ in 0..e.count {
                let mut between = |r: [f32; 2]| r[0] + (r[1] - r[0]) * self.random();
                let way = e.direction.map(&mut between);
                let speed = between(e.speed);
                let size = between(e.size);
                let len = way.iter().map(|w| w * w).sum::<f32>().sqrt();
                let way = if len > 1e-4 {
                    way.map(|w| w / len)
                } else {
                    [0.0, 1.0, 0.0]
                };
                let life = e.life * (1.0 - e.life_random * self.random());
                let start = [0, 1, 2].map(|k| e.offset[k] + e.spread[k] * self.spread());
                let out = place.rotate(way.map(|w| w * speed));
                let shade = self.random();
                let colour = [0, 1, 2].map(|k| {
                    let [a, b] = [e.colour[0][k], e.colour[1][k]];
                    let lit = if e.emissive { 1.0 } else { light };
                    ((a + (b - a) * shade) * texture * lit).clamp(0.0, 1.0)
                });
                self.add(Live {
                    kind: Kind::Thrown(thrown),
                    at: place.apply(start),
                    v: [out[0] + e.inherit * v[0], out[1], out[2] + e.inherit * v[1]],
                    age: -e.delay,
                    life,
                    // Heat's sizes are across; ours half across.
                    size: [size / 2.0; 2],
                    colour: [colour[0], colour[1], colour[2], 1.0],
                });
            }
        }
    }

    /// The whole particles owed to emitter `e` after `more`, the fraction kept.
    fn owe(&mut self, e: usize, more: f32) -> usize {
        let owed = self.owed[e] + if more.is_finite() { more.max(0.0) } else { 0.0 };
        let n = owed.floor().min(POOL as f32);
        self.owed[e] = owed - n;
        n as usize
    }

    /// Every particle alive as the renderer draws it, written into `out` (cleared
    /// first; it keeps its room between frames).
    pub fn draw(&self, out: &mut Vec<Particle>) {
        out.clear();
        for p in &self.live {
            if p.age < 0.0 {
                continue;
            }
            let t = (p.age / p.life).clamp(0.0, 1.0);
            let mut size = p.size[0] + (p.size[1] - p.size[0]) * t;
            let [r, g, b, a] = p.colour;
            let (colour, stretch) = match p.kind {
                // Fades in fast, out slowly.
                Kind::Smoke | Kind::Spray => {
                    let a = a * (t * 8.0).min(1.0) * (1.0 - t) * (1.0 - t);
                    ([r * a, g * a, b * a, a], [0.0; 3])
                }
                // Cools as it falls, drawn along the way it went in a 30th of a second.
                Kind::Spark => {
                    let glow = (1.0 - t) * (1.0 - t);
                    let s = 1.0 / 30.0;
                    (
                        [r * glow, g * glow * glow, b * glow * glow * glow, 0.0],
                        [p.v[0] * s, p.v[1] * s, p.v[2] * s],
                    )
                }
                Kind::Thrown(k) => {
                    size *= k.grow.at(t, 0.5).max(0.0);
                    let a = k.opacity.at(t, 0.5).clamp(0.0, 1.0);
                    let alpha = if k.glows { 0.0 } else { a };
                    ([r * a, g * a, b * a, alpha], [0.0; 3])
                }
            };
            out.push(Particle {
                at: p.at,
                size,
                stretch,
                _pad: 0.0,
                colour,
            });
        }
    }
}

/// The rain around `camera` at `seconds`, `amount` of the heaviest (0 none, 1
/// [`RAIN`] drops), falling at `fall` m/s with the wind `wind` (m/s on the level), lit
/// by `light`: written after what `out` holds. Each drop is placed by its index alone
/// in a box round the camera, falling through it and wrapping round, so the rain
/// keeps no state and moves with the camera. A drop under the top of what `roof` says
/// is solid at its x, z (a roof, a deck, a tunnel's ceiling, the ground) isn't drawn:
/// the rain stops on it.
pub fn rain(
    out: &mut Vec<Particle>,
    camera: [f32; 3],
    seconds: f64,
    amount: f32,
    wind: [f32; 2],
    light: f32,
    roof: impl Fn(f32, f32) -> Option<f32>,
) {
    // The box: 24 m across, 14 m tall, its top 8 m over the camera (decided by
    // Claude, pending review).
    const ACROSS: f32 = 24.0;
    const TALL: f32 = 14.0;
    const FALL: f32 = 9.0;
    const NEAREST: f32 = 1.5;
    let amount = if amount.is_finite() {
        amount.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let n = (RAIN as f32 * amount) as usize;
    let grey = 0.6 * light.clamp(0.08, 1.0);
    // A 30th of a second's fall: a streak as the eye sees it.
    let s = 1.0 / 30.0;
    let stretch = [wind[0] * s, -FALL * s, wind[1] * s];
    let a = 0.2;
    let colour = [grey * a, grey * a, grey * a * 1.05, a];
    // Seconds wrap so the f32 positions stay exact over a long drive.
    let t = (seconds % 3600.0) as f32;
    for i in 0..n {
        let h = |k: u32| hash(i as u32 * 3 + k) as f32 / u32::MAX as f32;
        // Where in the box the drop starts, and how far it has fallen through it.
        let fallen = (h(1) * TALL + FALL * t).rem_euclid(TALL);
        let drift = |w: f32, k: u32| (h(k) * ACROSS + w * t).rem_euclid(ACROSS);
        let place = |c: f32, d: f32| {
            // The box's cells are on the world's grid, so drops don't slide with the
            // camera: a drop is in the cell nearest the camera.
            let rel = d - c.rem_euclid(ACROSS);
            let rel = if rel > ACROSS / 2.0 {
                rel - ACROSS
            } else if rel < -ACROSS / 2.0 {
                rel + ACROSS
            } else {
                rel
            };
            c + rel
        };
        let at = [
            place(camera[0], drift(wind[0], 0)),
            camera[1] + 8.0 - fallen,
            place(camera[2], drift(wind[1], 2)),
        ];
        // A drop at the lens would be a wide smear across the frame.
        let near: f32 = (0..3).map(|k| (at[k] - camera[k]).powi(2)).sum();
        if near < NEAREST * NEAREST || roof(at[0], at[2]).is_some_and(|r| at[1] < r) {
            continue;
        }
        out.push(Particle {
            at,
            size: 0.008,
            stretch,
            _pad: 0.0,
            colour,
        });
    }
}

/// Bits mixed from `x` (a 32-bit integer hash).
fn hash(mut x: u32) -> u32 {
    x = (x ^ (x >> 16)).wrapping_mul(0x7feb_352d);
    x = (x ^ (x >> 15)).wrapping_mul(0x846c_a68b);
    x ^ (x >> 16)
}

/// What the particle pass draws each frame: the weather, the driven car's particles
/// and the list handed to the renderer, kept between frames so none is allocated.
pub struct World {
    pub weather: Weather,
    pool: Pool,
    drawn: Vec<Particle>,
    /// Seconds since it began: where the rain is.
    seconds: f64,
    /// The driven car's rear tyres smoke as at full slip, to look at it (`--smoke`).
    pub smoke: bool,
}

impl World {
    pub fn new(weather: Weather) -> Self {
        Self {
            weather,
            pool: Pool::new(),
            drawn: Vec::with_capacity(POOL + RAIN),
            seconds: 0.0,
            smoke: false,
        }
    }

    /// The effects of the props `struck` (those whose effect was read), lit by `light`.
    pub fn throw(&mut self, struck: &[Struck], light: f32) {
        for s in struck {
            if let Some((effect, place)) = &s.effect {
                self.pool.effect(effect, place, s.at[1], s.v, light);
            }
        }
    }

    /// How wet the roads are, 0 to 1.
    pub fn wet(&self) -> f32 {
        self.weather.wetness
    }

    /// Runs the weather and the particles `dt` seconds on: the car driven in `d`, if
    /// any, throwing smoke, spray and the sparks of its `blows` (its own, before
    /// [`Driving::take_blow`] took them), lit by `light`.
    pub fn tick(&mut self, dt: f32, d: Option<&Driving>, blows: Blows, light: f32) {
        if !dt.is_finite() || dt <= 0.0 {
            return;
        }
        let dt = dt.min(0.1);
        self.seconds += f64::from(dt);
        self.weather.tick(dt);
        self.pool.tick(dt);
        let Some(d) = d.filter(|d| d.garage.is_none()) else {
            return;
        };
        let around = Around {
            light,
            wet: self.weather.wetness,
        };
        let car = &d.car;
        let tyres = car.tyres(&d.handling);
        let mut skid = Skid::by_tyre(car, &d.handling);
        if self.smoke {
            skid[2] = 1.0;
            skid[3] = 1.0;
        }
        // On a wet road the tyres throw water, not smoke (decided by Claude, pending
        // review: Heat's drift effects have a wet controller, not read).
        let dry = 1.0 - around.wet;
        self.pool
            .smoke(car, tyres, skid.map(|s| s * dry), dt, around);
        self.pool.spray(car, tyres, dt, around);
        let (forward, right) = car.axes();
        let v = [0, 2].map(|k| forward[k] * car.speed + right[k] * car.slide);
        if let Some([x, z]) = blows.at {
            let at = [x, car.position[1], z];
            self.pool.sparks(at, blows.wall.max(blows.car), v);
            self.pool.scrape(at, blows.scrape, v, dt);
        }
    }

    /// The particles to draw seen from `eye`, lit by `light`: the pool's, then the
    /// rain's, kept off what `surface` holds over it (roofs, bridges, tunnels), if
    /// given (a flight has none, and its rain falls through).
    pub fn draw(&mut self, eye: [f32; 3], light: f32, surface: Option<&Surface>) -> &[Particle] {
        self.pool.draw(&mut self.drawn);
        let amount = self.weather.amount;
        if amount > 0.0 {
            rain(
                &mut self.drawn,
                eye,
                self.seconds,
                amount,
                [1.2, 0.6],
                light,
                |x, z| surface.and_then(|s| s.roof(x, z)),
            );
        }
        &self.drawn
    }
}

/// How bright the scene's light makes a grey particle on the screen, 0 to 1, from the
/// light from above and the sun's (exposed, before the tonemap).
pub fn brightness(sky: [f32; 3], sun: [f32; 3]) -> f32 {
    let lum = |c: [f32; 3]| 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2];
    let e = lum(sky) + 0.3 * lum(sun);
    let b = e / (1.0 + e) * 1.6;
    if b.is_finite() {
        b.clamp(0.05, 1.0)
    } else {
        0.5
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn moving(speed: f32) -> Car {
        let mut car = Car::new([0.0; 3], 0.0);
        car.speed = speed;
        car
    }

    const AROUND: Around = Around {
        light: 1.0,
        wet: 0.0,
    };

    #[test]
    fn the_pool_never_grows_past_its_size_and_replaces_the_oldest() {
        let mut pool = Pool::new();
        let cap = pool.live.capacity();
        let car = moving(20.0);
        for _ in 0..600 {
            pool.smoke(&car, [[0.0; 3]; 4], [1.0; 4], 1.0 / 60.0, AROUND);
            pool.sparks([0.0; 3], 30.0, [20.0, 0.0]);
            assert!(pool.live.len() <= POOL);
        }
        assert_eq!(pool.live.len(), POOL);
        // No allocation once made.
        assert_eq!(pool.live.capacity(), cap);
        let mut out = Vec::with_capacity(POOL);
        pool.draw(&mut out);
        assert_eq!(out.len(), POOL);
        assert!(out.iter().all(|p| p.at.iter().all(|x| x.is_finite())));
    }

    #[test]
    fn particles_age_and_go() {
        let mut pool = Pool::new();
        pool.sparks([0.0; 3], 20.0, [0.0, 0.0]);
        let n = pool.live.len();
        assert_eq!(n, 40);
        let high = |pool: &Pool| pool.live.iter().map(|p| p.at[1]).fold(f32::MIN, f32::max);
        let first = high(&pool);
        pool.tick(0.2);
        // Thrown up, then falling.
        assert!(high(&pool) > first);
        for _ in 0..20 {
            pool.tick(0.1);
        }
        assert!(pool.live.is_empty(), "sparks live under a second");
        // A bad step changes nothing.
        pool.sparks([0.0; 3], 20.0, [0.0, 0.0]);
        let before = pool.live.clone();
        pool.tick(f32::NAN);
        pool.tick(-1.0);
        assert_eq!(pool.live, before);
    }

    #[test]
    fn smoke_follows_the_slip_and_its_rate_holds_at_any_frame_rate() {
        let car = moving(10.0);
        let count = |dt: f32, slip: f32| {
            let mut pool = Pool::new();
            let mut t = 0.0;
            while t < 1.0 {
                pool.smoke(&car, [[0.0; 3]; 4], [0.0, 0.0, slip, slip], dt, AROUND);
                t += dt;
            }
            pool.live.len()
        };
        assert_eq!(count(1.0 / 60.0, 0.0), 0);
        let full = count(1.0 / 60.0, 1.0);
        assert!((110..=122).contains(&full), "{full}");
        // Fewer, longer frames make as many.
        assert!(count(1.0 / 20.0, 1.0).abs_diff(full) <= 3);
        assert!(count(1.0 / 60.0, 0.5) < full * 2 / 3);
    }

    #[test]
    fn blows_too_soft_throw_no_sparks_and_hard_ones_a_handful() {
        let mut pool = Pool::new();
        pool.sparks([0.0; 3], 2.0, [0.0; 2]);
        pool.sparks([0.0; 3], f32::NAN, [0.0; 2]);
        assert_eq!(pool.live.len(), 0);
        pool.sparks([0.0; 3], 10.0, [0.0; 2]);
        assert_eq!(pool.live.len(), 20);
        // A spark is drawn along its way, added (no opacity).
        let mut out = Vec::new();
        pool.draw(&mut out);
        assert!(
            out.iter()
                .all(|p| p.colour[3] == 0.0 && p.stretch != [0.0; 3])
        );
    }

    #[test]
    fn spray_comes_off_a_wet_road_only_when_moving() {
        let wet = Around {
            light: 1.0,
            wet: 1.0,
        };
        let mut pool = Pool::new();
        pool.spray(&moving(30.0), [[0.0; 3]; 4], 0.5, AROUND);
        pool.spray(&moving(2.0), [[0.0; 3]; 4], 0.5, wet);
        assert_eq!(pool.live.len(), 0);
        pool.spray(&moving(30.0), [[0.0; 3]; 4], 0.5, wet);
        assert_eq!(pool.live.len(), 50);
    }

    /// Wood chips as a tree's crash effect throws them (`em_CAR_Col_WoodDebris_M`),
    /// thrown along -z, and a puff of dust that starts later.
    fn crash_effect() -> Effect {
        let chips = frostbite::emitter::Emitter {
            name: "chips".into(),
            count: 10,
            delay: 0.0,
            probability: 1.0,
            offset: [0.0; 3],
            life: 2.0,
            life_random: 0.22,
            size: [0.03, 0.15],
            speed: [10.9; 2],
            direction: [[-1.0, 1.0], [-0.2, 0.2], [-1.0, -0.333]],
            inherit: 1.1,
            spread: [0.3, 0.3, 0.6],
            gravity: 18.0,
            drag: 0.5,
            colour: [[1.0; 3], [0.465, 0.331, 0.249]],
            opacity: Curve::Const(1.0),
            grow: Curve::Const(1.0),
            bounce: Some(0.4),
            mesh: false,
            emissive: false,
        };
        let dust = frostbite::emitter::Emitter {
            name: "dust".into(),
            count: 2,
            delay: 0.5,
            gravity: -1.2,
            drag: 2.0,
            speed: [1.0; 2],
            direction: [[0.0; 2], [1.0; 2], [0.0; 2]],
            inherit: 0.8,
            bounce: None,
            opacity: Curve::Const(0.4),
            ..chips.clone()
        };
        Effect {
            guid: [1; 16],
            emitters: vec![chips, dust],
            left_out: Vec::new(),
            unread: Default::default(),
        }
    }

    #[test]
    fn an_effect_throws_its_emitters_counts_which_bounce_and_go() {
        let mut pool = Pool::new();
        // 1.5 m up a tree standing on ground 2 m up, turned half round: its -z is +z.
        let place = Transform {
            right: [-1.0, 0.0, 0.0],
            forward: [0.0, 0.0, -1.0],
            trans: [10.0, 3.5, 20.0],
            ..Transform::IDENTITY
        };
        pool.effect(&crash_effect(), &place, 2.0, [0.0; 2], 1.0);
        assert_eq!(pool.live.len(), 12);
        let mut out = Vec::new();
        pool.draw(&mut out);
        // The dust waits for its emitter's start, unseen.
        assert_eq!(out.len(), 10);
        // The chips go the way the tree's -z faces, opaque, sized as thrown.
        pool.tick(0.05);
        pool.draw(&mut out);
        assert!(out.iter().all(|p| p.colour[3] == 1.0));
        let chips = pool.live.iter().filter(|p| p.age > 0.0);
        assert!(chips.clone().all(|p| p.v[2] > 3.0), "{:?}", pool.live);
        assert_eq!(chips.count(), 10);
        assert!(out.iter().all(|p| (0.015..=0.075).contains(&p.size)));
        // They fall, bounce and lie on the ground, never under it.
        for _ in 0..60 {
            pool.tick(1.0 / 60.0);
            assert!(pool.live.iter().all(|p| p.at[1] >= 2.0 || p.age < 0.0));
        }
        // The dust has started, rising; the chips have gone by 2 s.
        pool.draw(&mut out);
        assert_eq!(out.len(), 12);
        for _ in 0..120 {
            pool.tick(1.0 / 60.0);
        }
        assert!(
            pool.live
                .iter()
                .all(|p| matches!(p.kind, Kind::Thrown(t) if t.gravity < 0.0))
        );
        assert!(pool.live.iter().all(|p| p.at[1] > 3.0));
        // A car's speed carries what it throws along with it.
        let mut moving = Pool::new();
        moving.effect(&crash_effect(), &Transform::IDENTITY, 0.0, [0.0, 30.0], 1.0);
        assert!(moving.live.iter().all(|p| p.v[2] > 30.0 * 0.8 - 11.0));
    }

    #[test]
    fn rain_is_as_heavy_as_its_amount_round_the_camera_and_keeps_no_state() {
        let mut out = Vec::new();
        rain(
            &mut out,
            [100.0, 50.0, -40.0],
            12.5,
            0.0,
            [0.0; 2],
            1.0,
            |_, _| None,
        );
        assert!(out.is_empty());
        rain(
            &mut out,
            [100.0, 50.0, -40.0],
            12.5,
            1.0,
            [0.0; 2],
            1.0,
            |_, _| None,
        );
        let heavy = out.len();
        // All but those too near the lens.
        assert!(heavy > RAIN * 98 / 100 && heavy <= RAIN, "{heavy}");
        for p in &out {
            assert!((p.at[0] - 100.0).abs() <= 12.0 && (p.at[2] + 40.0).abs() <= 12.0);
            assert!((36.0..=58.0).contains(&p.at[1]), "{:?}", p.at);
            assert!(p.stretch[1] < 0.0);
        }
        let mut again = Vec::new();
        rain(
            &mut again,
            [100.0, 50.0, -40.0],
            12.5,
            1.0,
            [0.0; 2],
            1.0,
            |_, _| None,
        );
        assert_eq!(out, again);
        let mut drizzle = Vec::new();
        rain(&mut drizzle, [0.0; 3], 0.0, 0.3, [0.0; 2], 1.0, |_, _| None);
        assert!(drizzle.len() < heavy / 3 + 10);
        // A camera moving along the world's grid sees the same drops where they were.
        let mut moved = Vec::new();
        rain(
            &mut moved,
            [101.0, 50.0, -40.0],
            12.5,
            1.0,
            [0.0; 2],
            1.0,
            |_, _| None,
        );
        let same = moved
            .iter()
            .filter(|p| out.iter().any(|q| q.at == p.at))
            .count();
        assert!(same > heavy * 9 / 10, "{same} of {heavy}");
    }

    #[test]
    fn rain_stops_on_the_roof_over_it() {
        // A roof 3 m over the camera on the x < 100 side, the ground 1.5 m under it.
        let roof = |x: f32, _z: f32| Some(if x < 100.0 { 53.0 } else { 48.5 });
        let mut out = Vec::new();
        rain(
            &mut out,
            [100.0, 50.0, -40.0],
            12.5,
            1.0,
            [0.0; 2],
            1.0,
            roof,
        );
        assert!(!out.is_empty());
        for p in &out {
            assert!(p.at[1] >= roof(p.at[0], p.at[2]).unwrap(), "{:?}", p.at);
        }
        // Under the roof, none; beside it, all those over the ground.
        let under = out.iter().filter(|p| p.at[0] < 100.0).count();
        assert!(
            out.iter()
                .filter(|p| p.at[0] < 100.0)
                .all(|p| p.at[1] >= 53.0)
        );
        let open = out.len() - under;
        assert!(open > RAIN / 2 * 60 / 100, "{open}");
        // Indoors, under a roof over the whole box, none at all.
        let mut indoors = Vec::new();
        rain(
            &mut indoors,
            [100.0, 50.0, -40.0],
            12.5,
            1.0,
            [0.0; 2],
            1.0,
            |_, _| Some(58.5),
        );
        assert!(indoors.is_empty());
    }

    #[test]
    fn brightness_is_a_share_and_dark_at_night() {
        assert!(brightness([0.3; 3], [1.4; 3]) > 0.5);
        assert!(brightness([0.005; 3], [0.0; 3]) < 0.1);
        assert_eq!(brightness([f32::NAN; 3], [0.0; 3]), 0.5);
    }
}
