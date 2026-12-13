//! `view --drive`: what breaks in Heat when a car hits it (street lamps, trees, benches,
//! fences: [`Meets::Breaks`]) tips over, away from the car, and a lamp's light goes out.
//! Each zone's patch ([`crate::drive::Patch`]) holds the foot of each such [`Prop`]; what
//! the player, the chasing cops and the rivals hit is in [`Fallen`] until its zone goes,
//! and each hit is told ([`Fallen::take_struck`]) to be heard ([`crate::crash`]). What
//! Heat's data breaks into pieces ([`Debris`]) is drawn as them instead, thrown
//! ([`crate::shards`]) and gone after their lifetime; the rest tips over whole. See
//! DECISIONS "What a car hits falls", "The crash heard" and "What is hit breaks into its
//! pieces".

use std::collections::{BTreeMap, HashMap};
use std::f32::consts::FRAC_PI_2;
use std::sync::Arc;

use frostbite::emitter::Effect;
use frostbite::level::{Crash, Debris, Meets, Transform};
use nfsh_render::scene::{self, Draw, Instance, Scene};
use nfsh_render::zone::ZoneRenderer;

use crate::drive::{Body, CLIMB, Car, SOLID_LOD, Surface, TICK, overlap, plan, solid};
use crate::shards::Shatter;

/// How much of a prop from its base up a car can hit, metres: a lamp's post, not its arm
/// over the road; a trunk, not the crown.
const FOOT: f32 = 1.5;
/// Slower than this a car leaves a prop standing, m/s.
const LEAST: f32 = 0.5;
/// A foot this many times as long as it is deep falls on its face (a fence), however it
/// is hit; a squarer one the way the car goes.
const PANEL: f32 = 2.0;
/// The fastest a prop starts to tip, rad/s: a low one hit fast.
const FASTEST: f32 = 6.0;
/// The steepest ground a prop comes to lie along, its rise over its run.
const STEEPEST: f32 = 0.7;
const GRAVITY: f32 = 9.81;

/// Something that breaks, where it stands.
#[derive(Debug, Clone, PartialEq)]
pub struct Prop {
    /// Where its placement's origin is: what it is told apart by. The meshes of one
    /// object share it.
    origin: [f32; 3],
    /// The corners, in turn, of what stands within [`FOOT`] of its base, seen in plan.
    foot: [[f32; 2]; 4],
    /// The heights the foot spans, and how high it stands in all.
    base: f32,
    top: f32,
    tip: f32,
    /// What is heard as it breaks.
    crash: Crash,
    /// Where it is placed, and what it breaks into, if that was read.
    placed: Transform,
    debris: Option<Arc<Debris>>,
    /// The effect it starts as it breaks, if that was read.
    effect: Option<Arc<Effect>>,
}

impl Prop {
    /// Where its effect starts, in the world: its crash's offset in its own space.
    fn effect_place(&self) -> Transform {
        Transform {
            trans: self.placed.apply(self.crash.effect_offset()),
            ..self.placed
        }
    }

    /// What is heard as it breaks.
    pub fn crash(&self) -> Crash {
        self.crash
    }

    /// Where it is placed.
    #[cfg(test)]
    pub fn origin(&self) -> [f32; 3] {
        self.origin
    }

    /// The square round its foot (x, z).
    pub fn square(&self) -> ([f32; 2], [f32; 2]) {
        let end = |k: usize, of: fn(f32, f32) -> f32| {
            let [a, b, c, d] = self.foot.map(|p| p[k]);
            of(of(a, b), of(c, d))
        };
        (
            [end(0, f32::min), end(1, f32::min)],
            [end(0, f32::max), end(1, f32::max)],
        )
    }

    /// Whether `car`'s `body` overlaps its foot.
    fn met(&self, car: &Car, body: &Body) -> bool {
        let y = car.position[1];
        if self.top <= y + CLIMB.max(body.bottom) || self.base >= y + body.top {
            return false;
        }
        let (c, f, r) = plan(car, body);
        (0..4).any(|k| {
            let side = [self.foot[k], self.foot[(k + 1) % 4]];
            overlap(c, f, r, body.half, side).is_some()
        })
    }
}

/// A mesh's extent in its own space: its lowest and highest points, and the corners
/// (x, z) of what is within [`FOOT`] of its base.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Shape {
    base: f32,
    tip: f32,
    foot: [[f32; 2]; 2],
}

/// The [`Shape`] of `draws`' triangles in `scene`; none where nothing is near the base.
fn shape(scene: &Scene, draws: &[&Draw]) -> Option<Shape> {
    let vertex = |d: &Draw, i: u32| {
        let at = usize::try_from(i64::from(i) + i64::from(d.vertex_offset)).ok()?;
        scene.positions.get(at).copied()
    };
    let triangles = || {
        draws.iter().flat_map(|d| {
            let start = (d.first_index as usize).min(scene.indices.len());
            let end = (start + d.index_count as usize).min(scene.indices.len());
            (scene.indices[start..end].as_chunks::<3>().0.iter())
                .filter_map(|t| Some([vertex(d, t[0])?, vertex(d, t[1])?, vertex(d, t[2])?]))
        })
    };
    let (mut low, mut tip) = (f32::INFINITY, f32::NEG_INFINITY);
    for v in triangles().flatten() {
        (low, tip) = (low.min(v[1]), tip.max(v[1]));
    }
    // What is below the origin is its footing, in the ground.
    let base = if tip > CLIMB { low.max(0.0) } else { low };
    let band = [base, base + FOOT];
    let mut foot = [[f32::INFINITY; 2], [f32::NEG_INFINITY; 2]];
    for t in triangles() {
        for k in 0..3 {
            let (a, b) = (t[k], t[(k + 1) % 3]);
            // The edge between the two heights, by its ends there.
            let (lo, hi) = (a[1].min(b[1]), a[1].max(b[1]));
            if hi < band[0] || lo > band[1] {
                continue;
            }
            for y in [a[1], b[1]].map(|y| y.clamp(band[0], band[1])) {
                let s = if hi > lo {
                    (y - a[1]) / (b[1] - a[1])
                } else {
                    0.0
                };
                let at = [0, 2].map(|k| a[k] + (b[k] - a[k]) * s);
                for k in 0..2 {
                    foot[0][k] = foot[0][k].min(at[k]);
                    foot[1][k] = foot[1][k].max(at[k]);
                }
            }
        }
    }
    let mut all = foot.iter().flatten().chain([&base, &tip]);
    all.all(|v| v.is_finite())
        .then_some(Shape { base, tip, foot })
}

/// What breaks in `scene` among the instances `near` takes.
pub fn of(scene: &Scene, near: impl Fn(usize) -> bool) -> Vec<Prop> {
    // A mesh's sections share its placements.
    let debris: HashMap<[u8; 16], Arc<Debris>> = (scene.debris.iter())
        .map(|d| (d.pieces, Arc::new(d.clone())))
        .collect();
    let effects: HashMap<[u8; 16], Arc<Effect>> = (scene.effects.iter())
        .map(|e| (e.guid, Arc::new(e.clone())))
        .collect();
    let mut runs: BTreeMap<u32, Vec<&Draw>> = BTreeMap::new();
    for d in &scene.draws {
        runs.entry(d.first_instance).or_default().push(d);
    }
    let mut found = Vec::new();
    for (first, draws) in runs {
        let count = draws.iter().map(|d| d.instance_count).max().unwrap_or(0);
        let crash = |i: usize| match scene.meets.get(i) {
            Some(Meets::Breaks(c)) => Some(*c),
            _ => None,
        };
        let breaking: Vec<usize> = (first as usize..first as usize + count as usize)
            .filter(|&i| crash(i).is_some() && near(i))
            .collect();
        let Some(&one) = breaking.first() else {
            continue;
        };
        let lod = (scene.lods.get(one)).map_or(0, |l| {
            (l.first + SOLID_LOD)
                .min(l.count.saturating_sub(1))
                .max(l.first)
        });
        let at_lod = || draws.iter().copied().filter(|d| d.lod == lod);
        // Its trunk without its leaves; a wire fence is all cut out.
        let mut drawn: Vec<&Draw> = at_lod().filter(|d| solid(&d.shading)).collect();
        if drawn.is_empty() {
            drawn = at_lod().collect();
        }
        let Some(shape) = shape(scene, &drawn) else {
            continue;
        };
        found.extend(
            breaking
                .iter()
                .filter_map(|&i| stand(&shape, scene.instances.get(i)?, crash(i)?))
                .map(|mut p| {
                    p.debris = p.crash.pieces.and_then(|g| debris.get(&g).cloned());
                    p.effect = p.crash.effect.and_then(|g| effects.get(&g).cloned());
                    p
                }),
        );
    }
    found
}

/// What has `shape` as `instance` places it; none where that isn't upright, or its
/// origin is far off it, shared with who knows what.
fn stand(shape: &Shape, instance: &Instance, crash: Crash) -> Option<Prop> {
    let t = scene::transform(instance);
    let up = t.up[1];
    if t.up[0].hypot(t.up[2]) > 0.5 * up {
        return None;
    }
    let [lo, hi] = shape.foot;
    let foot = [
        [lo[0], lo[1]],
        [hi[0], lo[1]],
        [hi[0], hi[1]],
        [lo[0], hi[1]],
    ]
    .map(|[x, z]| {
        let p = t.apply([x, shape.base, z]);
        [p[0], p[2]]
    });
    let height = |y: f32| t.trans[1] + y * up;
    let prop = Prop {
        origin: t.trans,
        foot,
        base: height(shape.base),
        top: height(shape.tip.min(shape.base + FOOT)),
        tip: height(shape.tip),
        crash,
        placed: t,
        debris: None,
        effect: None,
    };
    let finite = (foot.iter().flatten().chain([&prop.base, &prop.tip])).all(|v| v.is_finite());
    let (lo, hi) = prop.square();
    let by = |k: usize, at: f32| at >= lo[k] - FOOT && at <= hi[k] + FOOT;
    (finite && by(0, t.trans[0]) && by(1, t.trans[2])).then_some(prop)
}

/// A prop going over, or lying.
#[derive(Debug, Clone, PartialEq)]
struct Fall {
    prop: Prop,
    /// The way it goes (x, z), a unit, and the point of the edge it turns about.
    way: [f32; 2],
    pivot: [f32; 3],
    /// How far it has turned, radians, how far it can until it lies on the ground, and
    /// how fast it turns.
    angle: f32,
    flat: f32,
    rate: f32,
}

impl Fall {
    /// `prop`, standing on `surface`, hit by a car moving at `v` (x, z).
    fn new(prop: &Prop, v: [f32; 2], surface: &Surface) -> Self {
        let speed = v[0].hypot(v[1]);
        let mut way = v.map(|x| x / speed.max(f32::MIN_POSITIVE));
        let [a, b, _, d] = prop.foot;
        let side = |to: [f32; 2]| {
            let s = [to[0] - a[0], to[1] - a[1]];
            (s, s[0].hypot(s[1]))
        };
        let (mut long, mut short) = (side(b), side(d));
        if long.1 < short.1 {
            std::mem::swap(&mut long, &mut short);
        }
        if long.1 > PANEL * short.1 && long.1 > 0.0 {
            // Across its length, to the side the car goes to.
            let across = [-long.0[1] / long.1, long.0[0] / long.1];
            let to = across[0] * v[0] + across[1] * v[1];
            way = across.map(|x| x * if to < 0.0 { -1.0 } else { 1.0 });
        }
        let centre = [0, 1].map(|k| prop.foot.iter().map(|p| p[k]).sum::<f32>() / 4.0);
        let edge = (prop.foot.iter())
            .map(|p| (p[0] - centre[0]) * way[0] + (p[1] - centre[1]) * way[1])
            .fold(0.0, f32::max);
        let pivot = [
            centre[0] + way[0] * edge,
            prop.base,
            centre[1] + way[1] * edge,
        ];
        // Up a slope it lies sooner, down one later: by the ground its top comes down on.
        let height = prop.height();
        let [x, z] = [pivot[0] + way[0] * height, pivot[2] + way[1] * height];
        let ground = surface.height(x, z, prop.base + height * STEEPEST);
        let rise = ground.map_or(0.0, |y| (y - prop.base) / height);
        Self {
            way,
            pivot,
            angle: 0.0,
            flat: FRAC_PI_2 - rise.clamp(-STEEPEST, STEEPEST).atan(),
            rate: (speed / prop.height()).min(FASTEST),
            prop: prop.clone(),
        }
    }

    /// Turns it on by a [`TICK`], as a rod about its foot, until it lies.
    fn tick(&mut self) {
        self.rate += 1.5 * GRAVITY / self.prop.height() * self.angle.sin() * TICK;
        self.angle = (self.angle + self.rate * TICK).min(self.flat);
    }

    fn lies(&self) -> bool {
        self.angle >= self.flat
    }

    /// What turns it from where it stood to where it is, in the world.
    fn transform(&self) -> Transform {
        let (sin, cos) = self.angle.sin_cos();
        let [x, z] = self.way;
        // Up leans towards the way it goes, and that way down; what is across stays.
        let turn = |v: [f32; 3]| {
            let along = v[0] * x + v[2] * z;
            let (to, up) = (along * cos + v[1] * sin, v[1] * cos - along * sin);
            [v[0] + (to - along) * x, up, v[2] + (to - along) * z]
        };
        let pivot = turn(self.pivot);
        Transform {
            right: turn([1.0, 0.0, 0.0]),
            up: turn([0.0, 1.0, 0.0]),
            forward: turn([0.0, 0.0, 1.0]),
            trans: [0, 1, 2].map(|k| self.pivot[k] - pivot[k]),
        }
    }
}

impl Prop {
    /// Its height, no less than a low box's.
    fn height(&self) -> f32 {
        (self.tip - self.base).max(0.5)
    }
}

/// A prop just hit: what it plays, where it stands, how fast the car hit it (m/s), and
/// whether the player's car did; the effect it starts, if read, where it starts (in the
/// world, turned as the prop stands), and the car's velocity on the level.
#[derive(Debug, Clone, PartialEq)]
pub struct Struck {
    pub crash: Crash,
    pub at: [f32; 3],
    pub speed: f32,
    pub player: bool,
    pub effect: Option<(Arc<Effect>, Transform)>,
    pub v: [f32; 2],
}

/// The most hits kept until they are taken: a car through a row of fence panels at
/// once is heard as this many.
const MOST_STRUCK: usize = 8;

/// What became of a prop that was hit.
#[derive(Debug, Clone, PartialEq)]
enum Down {
    /// It tips over whole.
    Falls(Fall),
    /// It is in pieces: drawn as the `slot`th of those its zone holds once
    /// [`Fallen::draw`] has given it one, or tipping over whole `instead` where its zone
    /// holds none. `shown` once it was put away and its pieces drawn; `done` once its
    /// pieces have gone, or were taken by another.
    Shatters {
        shatter: Shatter,
        slot: Option<usize>,
        instead: Fall,
        shown: bool,
        done: bool,
    },
}

impl Down {
    fn prop(&self) -> &Prop {
        match self {
            Down::Falls(f) | Down::Shatters { instead: f, .. } => &f.prop,
        }
    }

    /// One [`TICK`] on `surface`; whether it moved.
    fn tick(&mut self, surface: &Surface) -> bool {
        match self {
            Down::Falls(f) if !f.lies() => {
                f.tick();
                true
            }
            Down::Falls(_) => false,
            Down::Shatters { done: true, .. } => false,
            Down::Shatters { shatter, .. } => {
                let moving = !shatter.still() || shatter.gone();
                shatter.tick(surface);
                moving
            }
        }
    }
}

/// What has been hit, by its origin's bits.
#[derive(Debug, Default)]
pub struct Fallen {
    down: HashMap<[u32; 3], Down>,
    /// Those that moved since they were last drawn; all of them with `all`.
    moved: Vec<[u32; 3]>,
    all: bool,
    /// The hits not yet taken to be heard.
    struck: Vec<Struck>,
    /// The next of the pieces held for each pieces blueprint to draw, round them.
    next: HashMap<[u8; 16], usize>,
}

fn key(prop: &Prop) -> [u32; 3] {
    prop.origin.map(f32::to_bits)
}

impl Fallen {
    /// One [`TICK`]: what `cars` (the player's first) run into on `surface` starts to
    /// fall, or breaks into its pieces, and what is falling falls on.
    pub fn tick<'a>(&mut self, surface: &Surface, cars: impl Iterator<Item = (&'a Car, &'a Body)>) {
        for (n, (car, body)) in cars.enumerate() {
            let (v, _) = car.motion();
            if v[0].hypot(v[1]).is_nan() || v[0].hypot(v[1]) < LEAST {
                continue;
            }
            let (c, ..) = plan(car, body);
            let reach = body.half[0].hypot(body.half[1]);
            for prop in surface.props_in(c.map(|c| c - reach), c.map(|c| c + reach)) {
                if !self.down.contains_key(&key(prop)) && prop.met(car, body) {
                    let fall = Fall::new(prop, v, surface);
                    let down = match &prop.debris {
                        Some(d) => Down::Shatters {
                            shatter: Shatter::new(d, &prop.placed, prop.base, v),
                            slot: None,
                            instead: fall,
                            shown: false,
                            done: false,
                        },
                        None => Down::Falls(fall),
                    };
                    self.down.insert(key(prop), down);
                    if self.struck.len() < MOST_STRUCK {
                        self.struck.push(Struck {
                            crash: prop.crash,
                            at: prop.origin,
                            speed: v[0].hypot(v[1]),
                            player: n == 0,
                            effect: prop.effect.clone().map(|e| (e, prop.effect_place())),
                            v,
                        });
                    }
                }
            }
        }
        for (key, down) in self.down.iter_mut() {
            if down.tick(surface) && !self.moved.contains(key) {
                self.moved.push(*key);
            }
        }
    }

    /// Forgets what isn't on `surface` any more: its zone went, and stands whole when it
    /// comes back.
    pub fn keep(&mut self, surface: &Surface) {
        self.down.retain(|key, down| {
            let (lo, hi) = down.prop().square();
            surface.props_in(lo, hi).any(|p| self::key(p) == *key)
        });
    }

    /// Once a frame, before its moves are taken: draws in `zone` what moved, or all that
    /// fell when a zone `came`, which brought them, or their lights, as they stood.
    pub fn draw(&mut self, zone: &mut ZoneRenderer, came: bool) {
        let moved = std::mem::take(&mut self.moved);
        let all = came || std::mem::take(&mut self.all);
        let keys: Vec<[u32; 3]> = if all {
            self.down.keys().copied().collect()
        } else {
            moved
        };
        for key in keys {
            self.slot(zone, key);
            let Some(down) = self.down.get_mut(&key) else {
                continue;
            };
            let origin = down.prop().origin;
            match down {
                Down::Falls(fall) => zone.fell(origin, &fall.transform()),
                Down::Shatters {
                    shatter,
                    slot: Some(slot),
                    shown,
                    done,
                    ..
                } => {
                    if all || !*shown {
                        zone.fell(origin, &scene::HIDDEN);
                        *shown = true;
                    }
                    if *done {
                        continue;
                    }
                    let gone = shatter.gone();
                    for (part, t) in (0u16..).zip(shatter.transforms()) {
                        let t = if gone { scene::HIDDEN } else { t };
                        zone.place_shard(origin, shatter.pieces, part, *slot, &t);
                    }
                    *done = gone;
                }
                Down::Shatters { slot: None, .. } => {}
            }
        }
    }

    /// Gives what `key` holds, if it is in pieces with none yet, the next of those its
    /// zone in `zone` holds, which the one drawn there before gives up; one whose zone
    /// holds none tips over whole instead.
    fn slot(&mut self, zone: &ZoneRenderer, key: [u32; 3]) {
        let Some(Down::Shatters {
            shatter,
            slot: slot @ None,
            instead,
            ..
        }) = self.down.get_mut(&key)
        else {
            return;
        };
        let pieces = shatter.pieces;
        let held = zone.shards_held(instead.prop.origin, pieces);
        if held == 0 {
            let fall = instead.clone();
            self.down.insert(key, Down::Falls(fall));
            return;
        }
        let next = self.next.entry(pieces).or_default();
        let taken = *next % held;
        *slot = Some(taken);
        *next = next.wrapping_add(1);
        for (k, down) in self.down.iter_mut() {
            if let Down::Shatters {
                shatter,
                slot: Some(s),
                done,
                ..
            } = down
                && *k != key
                && shatter.pieces == pieces
                && *s == taken
            {
                *done = true;
            }
        }
    }

    /// The hits since this was last called, to be heard.
    pub fn take_struck(&mut self) -> Vec<Struck> {
        std::mem::take(&mut self.struck)
    }

    /// Draws all of them again: the last frame's moves were lost.
    pub fn again(&mut self) {
        self.all = true;
    }

    /// How many lie or are falling.
    #[cfg(test)]
    pub fn count(&self) -> usize {
        self.down.len()
    }

    /// Whether `prop` does.
    #[cfg(test)]
    pub fn holds(&self, prop: &Prop) -> bool {
        self.down.contains_key(&key(prop))
    }

    /// Whether `prop` is drawn in pieces.
    #[cfg(test)]
    pub fn in_pieces(&self, prop: &Prop) -> bool {
        matches!(
            self.down.get(&key(prop)),
            Some(Down::Shatters { slot: Some(_), .. })
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::drive::tests::{chased_by, ground, quads, still};
    use crate::race::tests::sprint;
    use crate::race::{Rival, Run};
    use nfsh_render::scene::{Lods, Shading};

    /// A box from `lo` to `hi`, its sides only.
    fn sides(lo: [f32; 3], hi: [f32; 3]) -> Vec<([[f32; 3]; 4], Shading)> {
        let ([a, b, c], [d, e, f]) = (lo, hi);
        let side = |p: [f32; 2], q: [f32; 2]| {
            let quad = [
                [p[0], b, p[1]],
                [q[0], b, q[1]],
                [q[0], e, q[1]],
                [p[0], e, p[1]],
            ];
            (quad, Shading::Colour)
        };
        vec![
            side([a, c], [d, c]),
            side([d, c], [d, f]),
            side([d, f], [a, f]),
            side([a, f], [a, c]),
        ]
    }

    /// The ground, and on it what `list` draws, placed at `at` and meeting a car so.
    fn street(list: &[([[f32; 3]; 4], Shading)], at: [f32; 3], meets: Meets) -> Surface {
        street_with(list, at, meets, Vec::new(), Vec::new())
    }

    /// [`street`], with what its scene's breaking ones break into and the effects they
    /// start.
    fn street_with(
        list: &[([[f32; 3]; 4], Shading)],
        at: [f32; 3],
        meets: Meets,
        debris: Vec<Debris>,
        effects: Vec<Effect>,
    ) -> Surface {
        let mut scene = quads(&[ground()]);
        scene.debris = debris;
        scene.effects = effects;
        let prop = quads(list);
        let (vertices, indices) = (scene.positions.len() as i32, scene.indices.len() as u32);
        scene.positions.extend(prop.positions);
        scene.indices.extend(prop.indices);
        scene.draws.extend(prop.draws.into_iter().map(|d| Draw {
            first_index: d.first_index + indices,
            vertex_offset: d.vertex_offset + vertices,
            first_instance: 1,
            ..d
        }));
        let placed = Transform {
            trans: at,
            ..Transform::IDENTITY
        };
        scene.instances.push(scene::instance(&placed));
        scene.lods.push(Lods::ONE);
        scene.meets = vec![Meets::Stops, meets];
        Surface::new(&scene, [0.0; 2], 90.0)
    }

    /// A lamp: its post 8 m high and an arm over the road to its left, 5 m long.
    fn lamp() -> Vec<([[f32; 3]; 4], Shading)> {
        let mut lamp = sides([-0.1, -0.5, -0.1], [0.1, 8.0, 0.1]);
        lamp.extend(sides([-5.0, 7.8, -0.1], [0.0, 8.0, 0.1]));
        lamp
    }

    /// What falls on `surface` when a car goes from the origin along +z for a second.
    fn driven(surface: &Surface, speed: f32) -> Fallen {
        let mut d = still();
        let mut fallen = Fallen::default();
        d.car.speed = speed;
        for _ in 0..(1.0 / TICK) as usize {
            d.car.position[2] += speed * TICK;
            fallen.tick(surface, std::iter::once((&d.car, &d.body)));
        }
        fallen
    }

    #[test]
    fn a_lamp_hit_falls_away_from_the_car_and_lies() {
        let surface = street(&lamp(), [0.5, 0.0, 10.0], Meets::Breaks(Crash::default()));
        assert_eq!(surface.wall_count(), 0);
        let mut fallen = driven(&surface, 20.0);
        assert_eq!(fallen.count(), 1);
        for _ in 0..(3.0 / TICK) as usize {
            fallen.tick(&surface, std::iter::empty());
        }
        let Some(Down::Falls(fall)) = fallen.down.values().next() else {
            panic!("not falling whole");
        };
        assert!(fall.lies());
        // Its top, 8 m up, is 8 m further on, a post's half from the ground.
        let top = fall.transform().apply([0.5, 8.0, 10.0]);
        let want = [0.5, 0.1, 18.1];
        for (a, b) in top.into_iter().zip(want) {
            assert!((a - b).abs() < 0.01, "{top:?}");
        }
    }

    #[test]
    fn a_lamp_lies_along_the_slope_it_falls_on() {
        // Ground that rises 1 m in 4 along +z, the lamp on it at 2.5 m.
        let slope = (
            [
                [-50.0, -12.5, -50.0],
                [50.0, -12.5, -50.0],
                [50.0, 12.5, 50.0],
                [-50.0, 12.5, 50.0],
            ],
            Shading::Ground,
        );
        let surface = Surface::new(&quads(&[slope]), [0.0; 2], 90.0);
        let lamp = street(&lamp(), [0.0, 2.5, 10.0], Meets::Breaks(Crash::default()));
        let prop = lamp.props_in([0.0, 10.0], [0.0, 10.0]).next().unwrap();
        for (v, rise) in [([0.0, 9.0], 2.0), ([0.0, -9.0], -2.0)] {
            let mut fall = Fall::new(prop, v, &surface);
            while !fall.lies() {
                fall.tick();
            }
            let top = fall.transform().apply([0.0, 10.5, 10.0]);
            assert!((top[1] - 2.5 - rise).abs() < 0.2, "{v:?}: {top:?}");
        }
    }

    #[test]
    fn a_rival_and_a_cop_knock_one_down_too() {
        let surface = std::sync::Arc::new(street(
            &lamp(),
            [0.5, 0.0, 30.0],
            Meets::Breaks(Crash::default()),
        ));
        let at_it = |z: f32| {
            let mut d = still();
            d.surface = surface.clone();
            d.car.position[2] = z;
            d.car.speed = if z > 0.0 { 20.0 } else { 0.0 };
            d
        };
        let fell = |mut d: crate::drive::Driving| {
            d.step(crate::drive::Input::default(), 2.0 * TICK);
            // Told as not the player's.
            let struck = d.fallen.take_struck();
            assert!(struck.iter().all(|s| !s.player), "{struck:?}");
            d.fallen.count()
        };
        assert_eq!(fell(at_it(0.0)), 0);
        let mut chased = at_it(0.0);
        chased.cops = Some(Box::new(chased_by(at_it(29.0))));
        assert_eq!(fell(chased), 1);
        let mut raced = at_it(0.0);
        raced.rivals = vec![Rival::new(at_it(29.0), Run::new(sprint()))];
        assert_eq!(fell(raced), 1);
    }

    #[test]
    fn a_hit_is_told_once_with_its_crash() {
        // It starts its effect 1.5 m up, a little to its side.
        let crash = Crash {
            sound: Some([7; 16]),
            pieces: None,
            effect: Some([9; 16]),
            effect_at: [-14, 150, 0],
        };
        let effect = Effect {
            guid: [9; 16],
            emitters: Vec::new(),
            left_out: Vec::new(),
            unread: Default::default(),
        };
        let at = [0.5, 0.0, 10.0];
        let surface = street_with(&lamp(), at, Meets::Breaks(crash), Vec::new(), vec![effect]);
        assert_eq!(
            surface.patches()[0].crash_sounds().collect::<Vec<_>>(),
            [[7; 16]]
        );
        let mut fallen = driven(&surface, 20.0);
        let struck = fallen.take_struck();
        assert_eq!(struck.len(), 1);
        let s = &struck[0];
        assert_eq!((s.crash, s.at, s.player), (crash, at, true));
        assert!((s.speed - 20.0).abs() < 0.5, "{}", s.speed);
        let (e, place) = s.effect.as_ref().expect("its effect");
        assert_eq!(e.guid, [9; 16]);
        assert!((0..3).all(|k| (place.trans[k] - [0.36, 1.5, 10.0][k]).abs() < 1e-5));
        assert!((s.v[1] - 20.0).abs() < 0.5, "{:?}", s.v);
        fallen.tick(&surface, std::iter::empty());
        assert!(fallen.take_struck().is_empty());
    }

    #[test]
    fn what_has_pieces_breaks_into_them() {
        let pieces = [4; 16];
        let crash = Crash {
            pieces: Some(pieces),
            ..Crash::default()
        };
        let debris = Debris {
            pieces,
            mesh: 0,
            parts: vec![frostbite::level::DebrisPart {
                bounds: [[-0.1, -0.5, -0.1], [0.1, 8.0, 0.1]],
                velocity: [0.0; 3],
                spin: [0.0; 3],
            }],
            push: [1.0; 3],
            lifetime: 6.0,
        };
        let surface = street_with(
            &lamp(),
            [0.5, 0.0, 10.0],
            Meets::Breaks(crash),
            vec![debris],
            Vec::new(),
        );
        let mut fallen = driven(&surface, 20.0);
        let Some(Down::Shatters { shatter, slot, .. }) = fallen.down.values().next() else {
            panic!("not in pieces");
        };
        // Its pieces are given their place when drawn, and are on their way.
        assert_eq!((shatter.pieces, *slot), (pieces, None));
        assert!(shatter.transforms().all(|t| t.trans[2] > 10.0));
        assert_eq!(fallen.take_struck().len(), 1);
        // What has none it can read falls whole.
        let other = Crash {
            pieces: Some([5; 16]),
            ..crash
        };
        let surface = street(&lamp(), [0.5, 0.0, 10.0], Meets::Breaks(other));
        let fallen = driven(&surface, 20.0);
        assert!(matches!(fallen.down.values().next(), Some(Down::Falls(_))));
    }

    #[test]
    fn only_what_a_car_runs_into_falls() {
        let hit = |list: &[_], at, meets, speed| driven(&street(list, at, meets), speed).count();
        let ahead = [0.0, 0.0, 10.0];
        assert_eq!(
            hit(&lamp(), ahead, Meets::Breaks(Crash::default()), 20.0),
            1
        );
        // Under its arm, the post 3 m to the right.
        assert_eq!(
            hit(
                &lamp(),
                [3.0, 0.0, 10.0],
                Meets::Breaks(Crash::default()),
                20.0
            ),
            0
        );
        // On a bridge overhead; a hedge; and by a car standing in it.
        assert_eq!(
            hit(
                &lamp(),
                [0.0, 6.0, 10.0],
                Meets::Breaks(Crash::default()),
                20.0
            ),
            0
        );
        assert_eq!(hit(&lamp(), ahead, Meets::Through, 20.0), 0);
        assert_eq!(
            hit(&lamp(), [0.0; 3], Meets::Breaks(Crash::default()), 0.0),
            0
        );
    }

    #[test]
    fn a_fence_falls_on_its_face_however_it_is_hit() {
        let fence = sides([-2.0, 0.0, -0.05], [2.0, 2.0, 0.05]);
        let surface = street(&fence, [0.0, 0.0, 10.0], Meets::Breaks(Crash::default()));
        let prop = surface.props_in([0.0, 10.0], [0.0, 10.0]).next().unwrap();
        for (v, want) in [([9.0, 1.0], 1.0), ([9.0, -1.0], -1.0), ([0.0, 9.0], 1.0)] {
            let fall = Fall::new(prop, v, &surface);
            assert!(fall.way[0].abs() < 1e-5, "{v:?}: {:?}", fall.way);
            assert!((fall.way[1] - want).abs() < 1e-5, "{v:?}: {:?}", fall.way);
        }
    }

    #[test]
    fn what_fell_stands_again_once_its_zone_has_gone() {
        let surface = street(&lamp(), [0.0, 0.0, 10.0], Meets::Breaks(Crash::default()));
        let mut fallen = driven(&surface, 20.0);
        fallen.keep(&surface);
        assert_eq!(fallen.count(), 1);
        fallen.keep(&Surface::default());
        assert_eq!(fallen.count(), 0);
    }
}
