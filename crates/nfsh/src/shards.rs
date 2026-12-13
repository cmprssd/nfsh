//! `view --drive`: what something a car breaks breaks into ([`Debris`]: a lamp's post
//! and head, a fence's boards), thrown and come to rest. Each part of the pieces mesh is
//! a box that takes the car's push where the car met it, as a rigid body, falls, and
//! bounces and slides on the ground by its corners until it lies still; the pieces go
//! after their data's lifetime. Heat's own physics isn't read: only what its data gives
//! the pieces (their boxes, velocities, push and lifetime). See DECISIONS "What is hit
//! breaks into its pieces".

use frostbite::level::{Debris, Transform};

use crate::drive::{Surface, TICK};

const GRAVITY: f32 = 9.81;
/// How much of its speed into the ground a corner keeps, bouncing back.
const BOUNCE: f32 = 0.2;
/// The ground's friction on a corner sliding along it.
const FRICTION: f32 = 0.6;
/// How fast a piece's spin dies away in the air, and on the ground, per second.
const SPIN_DAMPING: f32 = 0.3;
const ROCK_DAMPING: f32 = 4.0;
/// Slower than this (m/s, and rad/s for the spin) for [`STILL_FOR`] seconds on the
/// ground, a piece lies still and is no longer moved.
const STILL: f32 = 0.2;
const STILL_FOR: f32 = 0.5;
/// The fastest a piece is thrown or spins: a hit far faster than any car, or a part
/// read wrong, stays in sight.
const FASTEST: f32 = 60.0;
const FASTEST_SPIN: f32 = 30.0;
/// The most a piece falls below where its object stood when no ground is found under it.
const DEEPEST: f32 = 50.0;
/// How high over its object's base a car meets it, metres: a bumper's height.
pub const BUMPER: f32 = 0.5;

type V3 = [f32; 3];

fn add(a: V3, b: V3) -> V3 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

fn sub(a: V3, b: V3) -> V3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn scale(a: V3, s: f32) -> V3 {
    a.map(|x| x * s)
}

fn dot(a: V3, b: V3) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross(a: V3, b: V3) -> V3 {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn length(a: V3) -> f32 {
    dot(a, a).sqrt()
}

/// `a` no longer than `most`.
fn capped(a: V3, most: f32) -> V3 {
    let l = length(a);
    if l > most { scale(a, most / l) } else { a }
}

/// A rotation as the images of x, y and z, each a column.
type Turn = [V3; 3];

const NO_TURN: Turn = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];

fn turn(r: &Turn, v: V3) -> V3 {
    [0, 1, 2].map(|k| r[0][k] * v[0] + r[1][k] * v[1] + r[2][k] * v[2])
}

/// `r` turned on by the spin `w` (rad/s) for `dt`, kept a rotation.
fn spun(r: &Turn, w: V3, dt: f32) -> Turn {
    let [x, y, _] = r.map(|c| add(c, scale(cross(w, c), dt)));
    let x = scale(x, 1.0 / length(x).max(f32::MIN_POSITIVE));
    let z = cross(x, y);
    let z = scale(z, 1.0 / length(z).max(f32::MIN_POSITIVE));
    [x, cross(z, x), z]
}

/// One piece.
#[derive(Debug, Clone, PartialEq)]
struct Shard {
    /// Its centre, where it stood and where it is, its velocity and spin, in the world.
    from: V3,
    at: V3,
    v: V3,
    spin: V3,
    turn: Turn,
    /// Its box's corners from its centre, as they stood, in the world.
    corners: [V3; 8],
    /// The square of its radius of gyration, m²: its turning inertia over its mass.
    gyration: f32,
    /// How long it has been slow on the ground, seconds, and whether it lies still.
    slow: f32,
    still: bool,
}

impl Shard {
    /// What turns it from where its object stood to where it is: `placed` (its object's
    /// placement) and then its own move.
    fn transform(&self, placed: &Transform) -> Transform {
        let r = |v: V3| turn(&self.turn, v);
        Transform {
            right: r(placed.right),
            up: r(placed.up),
            forward: r(placed.forward),
            trans: add(self.at, r(sub(placed.trans, self.from))),
        }
    }

    /// One [`TICK`] on `surface`.
    fn tick(&mut self, surface: &Surface, floor: f32) {
        if self.still {
            return;
        }
        self.v[1] -= GRAVITY * TICK;
        self.at = add(self.at, scale(self.v, TICK));
        self.turn = spun(&self.turn, self.spin, TICK);
        self.spin = scale(self.spin, 1.0 - SPIN_DAMPING * TICK);
        if self.at[1] < floor {
            // Nothing under it: it goes no further down, and lies.
            self.at[1] = floor;
            self.still = true;
            return;
        }
        // The corner deepest in the ground, if any is.
        let mut deepest: Option<(f32, V3, f32)> = None;
        for c in self.corners {
            let r = turn(&self.turn, c);
            let p = add(self.at, r);
            let Some(ground) = surface.height(p[0], p[2], p[1] + 1.0) else {
                continue;
            };
            let depth = ground - p[1];
            if depth > 0.0 && deepest.is_none_or(|(d, ..)| depth > d) {
                deepest = Some((depth, r, ground));
            }
        }
        let Some((depth, r, _)) = deepest else {
            self.slow = 0.0;
            return;
        };
        self.at[1] += depth;
        // Lying on the ground, it rocks less and less.
        self.spin = scale(self.spin, (1.0 - ROCK_DAMPING * TICK).max(0.0));
        // Its corner's velocity, stopped going down and slowed along the ground.
        let point = add(self.v, cross(self.spin, r));
        if point[1] < 0.0 {
            let up = [0.0, 1.0, 0.0];
            // How much a push at the corner moves it there, per unit of mass.
            let gyration = self.gyration;
            let give = |n: V3| 1.0 + dot(cross(r, n), cross(r, n)) / gyration;
            let normal = -(1.0 + BOUNCE) * point[1] / give(up);
            self.push(r, scale(up, normal));
            let along = [point[0], 0.0, point[2]];
            let speed = length(along);
            if speed > 1e-4 {
                let t = scale(along, -1.0 / speed);
                let most = speed / give(t);
                self.push(r, scale(t, (FRICTION * normal).min(most)));
            }
        }
        let slow = length(self.v) < STILL && length(self.spin) < STILL;
        self.slow = if slow { self.slow + TICK } else { 0.0 };
        self.still = self.slow >= STILL_FOR;
    }

    /// A push `j` (per unit of its mass, m/s) at `r` from its centre.
    fn push(&mut self, r: V3, j: V3) {
        self.v = capped(add(self.v, j), FASTEST);
        let w = scale(cross(r, j), 1.0 / self.gyration);
        self.spin = capped(add(self.spin, w), FASTEST_SPIN);
    }
}

/// What a broken object's pieces do, from when it was hit until they go.
#[derive(Debug, Clone, PartialEq)]
pub struct Shatter {
    /// The pieces blueprint, and where its object was placed.
    pub pieces: [u8; 16],
    placed: Transform,
    shards: Vec<Shard>,
    /// Seconds since it broke, and how long its pieces last.
    age: f32,
    lifetime: f32,
    /// How low a piece may fall.
    floor: f32,
}

impl Shatter {
    /// `debris` of what `placed` placed, its base at `base`, hit by a car moving at `v`
    /// (x, z): each part takes the car's push where the car meets it, at [`BUMPER`]
    /// height, as a box of its size, and the velocity its data gives it.
    pub fn new(debris: &Debris, placed: &Transform, base: f32, v: [f32; 2]) -> Self {
        let hit_y = base + BUMPER;
        let push = [v[0] * debris.push[0], 0.0, v[1] * debris.push[2]];
        let shards = (debris.parts.iter())
            .map(|part| {
                let [lo, hi] = part.bounds;
                let centre = [0, 1, 2].map(|k| (lo[k] + hi[k]) / 2.0);
                let from = placed.apply(centre);
                let corners: [V3; 8] = std::array::from_fn(|i| {
                    let c = [0, 1, 2].map(|k| if i >> k & 1 == 0 { lo[k] } else { hi[k] });
                    placed.rotate(sub(c, centre))
                });
                let reach = corners.iter().map(|&c| dot(c, c)).fold(0.0, f32::max);
                let gyration = (reach / 3.0).max(0.01);
                let mut shard = Shard {
                    from,
                    at: from,
                    v: placed.rotate(part.velocity),
                    spin: placed.rotate(part.spin),
                    turn: NO_TURN,
                    corners,
                    gyration,
                    slow: 0.0,
                    still: false,
                };
                // Only a part that reaches down to where the car met it is pushed.
                let low = corners
                    .iter()
                    .map(|c| from[1] + c[1])
                    .fold(f32::INFINITY, f32::min);
                if low <= hit_y {
                    let r = [0.0, hit_y - from[1], 0.0];
                    // The push at r, J per unit of mass, that brings that point to the
                    // car's speed: J (1 + |r|² / k²) for J across r.
                    let j = scale(push, 1.0 / (1.0 + dot(r, r) / gyration));
                    shard.push(r, j);
                }
                shard
            })
            .collect();
        Self {
            pieces: debris.pieces,
            placed: *placed,
            shards,
            age: 0.0,
            lifetime: debris.lifetime,
            floor: base - DEEPEST,
        }
    }

    /// One [`TICK`] on `surface`.
    pub fn tick(&mut self, surface: &Surface) {
        self.age += TICK;
        if !self.gone() {
            for s in &mut self.shards {
                s.tick(surface, self.floor);
            }
        }
    }

    /// Whether its pieces have lasted their lifetime.
    pub fn gone(&self) -> bool {
        self.age >= self.lifetime
    }

    /// Whether every piece lies still.
    pub fn still(&self) -> bool {
        self.shards.iter().all(|s| s.still)
    }

    /// Each part's transform, from its mesh's space to the world, in part order.
    pub fn transforms(&self) -> impl Iterator<Item = Transform> + '_ {
        self.shards.iter().map(|s| s.transform(&self.placed))
    }

    /// How many parts it has.
    #[cfg(test)]
    pub fn parts(&self) -> usize {
        self.shards.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::drive::tests::{ground, quads};
    use frostbite::level::DebrisPart;

    /// A lamp as Heat's data has it: its head 7 m up, thrown out and down, and its post.
    fn lamp() -> Debris {
        Debris {
            pieces: [1; 16],
            mesh: 0,
            parts: vec![
                DebrisPart {
                    bounds: [[0.05, 6.84, -0.2], [3.23, 7.54, 0.2]],
                    velocity: [0.71, -0.69, -0.13],
                    spin: [0.0; 3],
                },
                DebrisPart {
                    bounds: [[-0.06, 0.07, -0.34], [0.25, 7.22, 0.06]],
                    velocity: [0.71, -0.69, -0.13],
                    spin: [0.0; 3],
                },
            ],
            push: [1.0; 3],
            lifetime: 6.0,
        }
    }

    fn at(x: f32, z: f32) -> Transform {
        Transform {
            trans: [x, 0.0, z],
            ..Transform::IDENTITY
        }
    }

    /// The lowest and highest y of `shatter`'s part `k`, by its box's corners.
    fn span(shatter: &Shatter, k: usize) -> (f32, f32) {
        let s = &shatter.shards[k];
        let ys = s.corners.map(|c| add(s.at, turn(&s.turn, c))[1]);
        let lo = ys.iter().copied().fold(f32::INFINITY, f32::min);
        let hi = ys.iter().copied().fold(f32::NEG_INFINITY, f32::max);
        (lo, hi)
    }

    #[test]
    fn a_lamp_hit_breaks_into_pieces_that_come_to_lie_on_the_ground() {
        let surface = Surface::new(&quads(&[ground()]), [0.0; 2], 90.0);
        let mut s = Shatter::new(&lamp(), &at(0.0, 10.0), 0.0, [0.0, 20.0]);
        // The post is pushed at its foot, the way the car goes, and turns over.
        let post = &s.shards[1];
        assert!(post.v[2] > 1.0, "{:?}", post.v);
        assert!(post.spin[0] < -0.1, "{:?}", post.spin);
        // The head, out of the car's reach, only falls as its data throws it.
        assert!(
            (s.shards[0].v[2] + 0.13).abs() < 1e-4,
            "{:?}",
            s.shards[0].v
        );
        for _ in 0..(5.0 / TICK) as usize {
            s.tick(&surface);
        }
        assert!(s.still(), "{:?}", s.shards);
        assert!(!s.gone());
        for k in 0..2 {
            let (lo, hi) = span(&s, k);
            // On the ground, not in it, and lying, not standing.
            assert!(lo > -0.05 && lo < 0.05, "part {k}: {lo}");
            assert!(hi < 1.0, "part {k}: {hi}");
        }
        // The post went on, the way the car did, and not so far as to be lost.
        let post = s.shards[1].at;
        assert!(post[2] > 10.0 && post[2] < 40.0, "{post:?}");
        for _ in 0..(1.5 / TICK) as usize {
            s.tick(&surface);
        }
        assert!(s.gone());
    }

    #[test]
    fn a_piece_is_drawn_where_it_is_turned_as_it_is() {
        let s = Shatter::new(&lamp(), &at(3.0, 10.0), 0.0, [0.0, 0.0]);
        // Before it moves, every part is drawn where its object stood.
        for t in s.transforms() {
            let p = t.apply([0.1, 4.0, 0.0]);
            assert!(length(sub(p, [3.1, 4.0, 10.0])) < 1e-4, "{p:?}");
        }
        assert_eq!(s.parts(), 2);
    }

    #[test]
    fn with_no_ground_the_pieces_stop_falling_below_it() {
        let mut s = Shatter::new(&lamp(), &at(0.0, 0.0), 2.0, [5.0, 0.0]);
        for _ in 0..(5.0 / TICK) as usize {
            s.tick(&Surface::default());
        }
        assert!(s.still());
        assert!(s.shards.iter().all(|p| p.at[1] >= 2.0 - DEEPEST - 1e-3));
        assert!(
            s.transforms()
                .all(|t| t.trans.iter().all(|v| v.is_finite()))
        );
    }
}
