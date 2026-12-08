//! `view --drive --cop`: Heat's roadblocks raised ahead of the chased player. The level
//! places its roadblocks on fixed spots ([`frostbite::roadblock::spots`]), each of one
//! kind; when the player comes within [`ROLL_FAR`] metres of a spot ahead during a
//! pursuit, the spot is raised at its kind's chance for the escalation level, by night
//! or by day ([`frostbite::roadblock::Chances`]), once per approach, if that level
//! raises its heat group (heat 5's spots from level 5, and so on). A raised roadblock's
//! barriers, bollards and vehicles are solid; its cones, sawhorses, signs and lamps are
//! knocked out of the way; its spike strips stay and burst each tyre that rolls over
//! them ([`crate::drive::Car::burst_tyre`]). Driving into it counts a hit, past it
//! untouched an avoidance. Each raised spot's patrol car calls it in on the radio once
//! when it is set up, once when hit and once when avoided ([`Call`]). See DECISIONS
//! "2026-12-07: Roadblocks", "Spike strips", "The cops' radio on roadblocks" and
//! "Roadblocks by heat group".

use std::collections::HashMap;

use frostbite::level::{Level, Transform};
use frostbite::mesh::Meshes;
use frostbite::roadblock::{Chances, Group, Kind, Spot};
use frostbite::store::Store;
use frostbite::vehicle::Handling;
use nfsh_render::cull::{self, Bounds};
use nfsh_render::scene::{self, Instance, Scene};

use crate::drive::{Body, Car, Meeting, PARKED_DEPTH, collide_cars};

/// Within this many metres of the player ahead, a spot is rolled for.
pub const ROLL_FAR: f32 = 300.0;
/// Nearer than this, a spot isn't rolled for: it would rise in plain sight.
pub const ROLL_NEAR: f32 = 80.0;
/// The cosine of the angle off the player's heading within which a spot is ahead.
pub const AHEAD: f32 = std::f32::consts::FRAC_1_SQRT_2;
/// Further than this from the player, a rolled spot is lowered and forgotten, to be
/// rolled for again on the next approach.
pub const FORGET: f32 = 500.0;
/// Within this of a spot, the player is at it; past [`PASSED`] after, by it.
pub const AT: f32 = 25.0;
pub const PASSED: f32 = 40.0;
/// How far from the start, metres, the spots are placed (the drive's reach).
pub const PLACED_WITHIN: f32 = crate::drive::REACH;
/// A solid prop's mass, kilograms: it doesn't give.
const SOLID_MASS: f32 = 1.0e7;
/// The patrol cars whose voices the radio has (`patrol_car_ID`'s values, 1 to 4).
pub const PATROL_CARS: u32 = 4;
/// How long after touching a smashable roadblock, seconds, it is called in as having
/// slowed the car or not, and below what part of its speed when it touched the car
/// has slowed (decided by Claude, pending review).
pub const HIT_VERDICT: f32 = 1.0;
pub const SLOWED: f32 = 0.5;
/// The most calls kept untaken.
const MOST_CALLS: usize = 16;

/// A roadblock called in on the cops' radio: the sentence event, the patrol car
/// saying it, and whether by night.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Call {
    pub event: &'static str,
    pub patrol_car: u32,
    pub night: bool,
}

/// What happened at a roadblock, to call in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Moment {
    Setup,
    Hit,
    /// A smashable one hit, the car slowed by it.
    HitSlowed,
    Avoided,
}

/// The radio's sentence event for `kind` at `moment` (the sentence database's names).
pub fn event(kind: Kind, moment: Moment) -> &'static str {
    match (kind, moment) {
        (Kind::Static, Moment::Setup) => "ROADBLOCK_STATIC_SETUP",
        (Kind::Static, Moment::Hit | Moment::HitSlowed) => "ROADBLOCK_STATIC_HIT",
        (Kind::Static, Moment::Avoided) => "ROADBLOCK_STATIC_AVOIDED",
        (Kind::Smashable, Moment::Setup) => "ROADBLOCK_PROPS_SETUP",
        (Kind::Smashable, Moment::Hit) => "ROADBLOCK_PROPS_HIT_STILL_GOING",
        (Kind::Smashable, Moment::HitSlowed) => "ROADBLOCK_PROPS_HIT_SLOWED",
        (Kind::Smashable, Moment::Avoided) => "ROADBLOCK_PROPS_AVOIDED",
        (Kind::Spikestrip, Moment::Setup) => "ROADBLOCK_SPIKE_STRIPS_SETUP",
        (Kind::Spikestrip, Moment::Hit | Moment::HitSlowed) => "ROADBLOCK_SPIKE_STRIPS_HIT",
        (Kind::Spikestrip, Moment::Avoided) => "ROADBLOCK_SPIKE_STRIPS_AVOIDED",
    }
}

/// Every event a roadblock may call in.
pub fn events() -> Vec<&'static str> {
    let moments = [
        Moment::Setup,
        Moment::Hit,
        Moment::HitSlowed,
        Moment::Avoided,
    ];
    let mut out: Vec<_> = (Kind::ALL.iter())
        .flat_map(|&k| moments.map(|m| event(k, m)))
        .collect();
    out.dedup();
    out
}

/// Whether a prop whose mesh is `name` stops a car (barriers, bollards, vehicles),
/// else is knocked away (cones, sawhorses, signs, lamps, spikes): decided by Claude,
/// pending review, from the meshes' names (`prop_brk_*`, breakable, are knocked).
pub fn solid(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    !n.contains("_brk_")
        && ["barrier", "bollard", "truck", "express", "car_"]
            .iter()
            .any(|s| n.contains(s))
}

/// Whether a prop whose mesh is `name` is a spike strip.
pub fn spikes(name: &str) -> bool {
    name.to_ascii_lowercase().contains("metalspikes")
}

/// How far past a spike strip's box, metres, a tyre's contact still meets it: about
/// half a tyre's width (decided by Claude, pending review).
pub const SPIKE_MARGIN: f32 = 0.1;

/// Whether a spot at `to` from the player (x, z), the player facing `forward`, is in
/// the roll window: [`ROLL_NEAR`] to [`ROLL_FAR`] metres away and ahead.
pub fn in_window(to: [f32; 2], forward: [f32; 2]) -> bool {
    let d = to[0].hypot(to[1]);
    (ROLL_NEAR..=ROLL_FAR).contains(&d) && (to[0] * forward[0] + to[1] * forward[1]) >= AHEAD * d
}

/// A spot's state through one approach.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    /// Not rolled for since the player last came near.
    Waiting,
    /// Rolled for and raised.
    Raised,
    /// Rolled for and left down.
    Down,
}

/// One drawn piece of a roadblock.
#[derive(Debug, Clone, PartialEq)]
pub struct Prop {
    pub instance: usize,
    /// Its box in its own space.
    pub local: Bounds,
    pub transform: Transform,
    pub solid: bool,
    /// A spike strip: driven over, not knocked, it bursts the tyres on it.
    pub spikes: bool,
    /// Knocked out of the way (drawn out of sight) this approach.
    pub knocked: bool,
}

/// A spot placed in the scene, and its approach.
#[derive(Debug, Clone, PartialEq)]
pub struct Placed {
    pub kind: Kind,
    /// Its heat group: rolled for only at the levels raising it.
    pub group: Option<Group>,
    pub at: [f32; 3],
    pub state: State,
    pub props: Vec<Prop>,
    /// Whether the player has touched it, been at it, and had it counted, this approach.
    pub hit: bool,
    pub reached: bool,
    pub counted: bool,
    /// The patrol car calling it in this approach (1 to [`PATROL_CARS`]).
    pub patrol_car: u32,
    /// A smashable one touched: the car's speed then and the seconds until it is
    /// called in.
    pub verdict: Option<(f32, f32)>,
}

impl Placed {
    fn lower(&mut self) {
        self.state = State::Waiting;
        (self.hit, self.reached, self.counted) = (false, false, false);
        self.verdict = None;
        for p in &mut self.props {
            p.knocked = false;
        }
    }
}

/// The roadblocks around a pursuit.
pub struct Roadblocks {
    pub spots: Vec<Placed>,
    pub chances: Chances,
    /// Every roll raises its spot (`view --roadblock`, to look at them).
    pub always: bool,
    /// The roll's state (xorshift).
    seed: u64,
    pub hits: u32,
    pub avoided: u32,
    /// Tyres burst on spike strips.
    pub burst: u32,
    /// Called in on the radio and not yet taken ([`Roadblocks::take_calls`]).
    pub calls: Vec<Call>,
}

impl Roadblocks {
    /// Reads Heat's spots and chances and places each spot within [`PLACED_WITHIN`] of
    /// `start` in `scene`, its props lowered out of sight; none read, `Err`.
    pub fn place(
        store: &Store,
        scene: &mut Scene,
        start: [f32; 3],
        always: bool,
    ) -> Result<Self, String> {
        let chances = Chances::read(store).map_err(|e| e.to_string())?;
        let near: Vec<Spot> = (frostbite::roadblock::spots(store).map_err(|e| e.to_string())?)
            .into_iter()
            .filter(|s| crate::pursuit::distance(s.transform.trans, start) <= PLACED_WITHIN)
            .collect();
        let mut level = Level::new(store, crate::level::SUPERBUNDLE).map_err(|e| e.to_string())?;
        let mut meshes = Meshes::new(store).map_err(|e| e.to_string())?;
        let mut prefabs: HashMap<Kind, Option<frostbite::level::Zone>> = HashMap::new();
        let mut models: HashMap<[u8; 16], Option<scene::Model>> = HashMap::new();
        let mut spots = Vec::new();
        for s in near {
            let prefab = prefabs.entry(s.kind).or_insert_with(|| {
                level
                    .prefab(s.kind.blueprint())
                    .inspect_err(|e| eprintln!("  roadblocks: {} not drawn ({e})", s.kind.name()))
                    .ok()
            });
            let Some(prefab) = prefab else { continue };
            let mut props = Vec::new();
            for p in &prefab.placements {
                let Some(mesh) = prefab.meshes.get(p.mesh) else {
                    continue;
                };
                let model = models.entry(mesh.partition).or_insert_with(|| {
                    let plan = scene::plan(&mut meshes, mesh);
                    let store = meshes.store();
                    plan.and_then(|plan| scene::decode(plan, &mut store.entries()?, store, None))
                        .inspect_err(|e| eprintln!("  roadblock prop {}: {e}", mesh.name))
                        .ok()
                });
                let Some(model) = model.clone() else { continue };
                let transform = p.transform.then(&s.transform);
                let Some(instance) = scene::place(scene, &mesh.name, model, &transform) else {
                    continue;
                };
                let Some(local) = cull::local_bounds(scene, instance) else {
                    continue;
                };
                props.push(Prop {
                    instance,
                    local,
                    transform,
                    solid: solid(&mesh.name),
                    spikes: spikes(&mesh.name),
                    knocked: false,
                });
            }
            spots.push(Placed {
                kind: s.kind,
                group: s.group,
                at: s.transform.trans,
                state: State::Waiting,
                props,
                hit: false,
                reached: false,
                counted: false,
                patrol_car: 1,
                verdict: None,
            });
        }
        let r = Self {
            spots,
            chances,
            always,
            seed: 0x9E37_79B9_7F4A_7C15,
            hits: 0,
            avoided: 0,
            burst: 0,
            calls: Vec::new(),
        };
        for (i, instance, _) in r.instances() {
            if let Some(at) = scene.instances.get_mut(i) {
                *at = instance;
            }
        }
        let props = r.spots.iter().flat_map(|s| &s.props);
        let (n, solid) = (props.clone().count(), props.filter(|p| p.solid).count());
        eprintln!(
            "  roadblocks: {} spots within {PLACED_WITHIN:.0} m, {n} props ({solid} solid)",
            r.spots.len()
        );
        Ok(r)
    }

    /// The next roll, uniform in 0..1.
    fn roll(&mut self) -> f32 {
        let mut x = self.seed;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.seed = x;
        (x >> 40) as f32 / (1u64 << 24) as f32
    }

    /// The roadblocks called in since the last call, oldest first.
    pub fn take_calls(&mut self) -> Vec<Call> {
        std::mem::take(&mut self.calls)
    }

    /// One tick: spots entering the roll window are rolled for at escalation `level`
    /// (by night or day) while `chasing`; a raised one meets the player; spots left far
    /// behind are lowered. Returns the lines to print.
    pub fn tick(
        &mut self,
        player: Meeting,
        level: usize,
        night: bool,
        chasing: bool,
    ) -> Vec<String> {
        let Meeting {
            car,
            body,
            handling,
        } = player;
        let (f, _) = car.axes();
        let forward = [f[0], f[2]];
        let mut lines = Vec::new();
        for k in 0..self.spots.len() {
            let at = self.spots[k].at;
            let to = [at[0] - car.position[0], at[2] - car.position[2]];
            let d = to[0].hypot(to[1]);
            if !d.is_finite() {
                continue;
            }
            match self.spots[k].state {
                State::Waiting => {
                    if chasing && in_window(to, forward) {
                        let (kind, group) = (self.spots[k].kind, self.spots[k].group);
                        let chance = if self.chances.raises(level, night, group) {
                            self.chances.of(level, night, kind)
                        } else {
                            0.0
                        };
                        let u = self.roll();
                        if self.always || u < chance {
                            let patrol_car = 1 + (self.roll() * PATROL_CARS as f32) as u32;
                            let s = &mut self.spots[k];
                            s.state = State::Raised;
                            s.patrol_car = patrol_car.min(PATROL_CARS);
                            let said = (kind, Moment::Setup, s.patrol_car);
                            self.call(said, night);
                            lines.push(format!(
                                "pursuit: a {} roadblock {d:.0} m ahead",
                                kind.name()
                            ));
                        } else {
                            self.spots[k].state = State::Down;
                        }
                    }
                }
                State::Raised => {
                    let s = &mut self.spots[k];
                    let before = car.speed.hypot(car.slide);
                    let (touched, burst) = if d < AT + 20.0 {
                        meet(s, car, body, handling)
                    } else {
                        (false, 0)
                    };
                    let mut said = None;
                    if touched && !s.hit {
                        s.hit = true;
                        self.hits += 1;
                        lines.push(format!("pursuit: {} roadblock hit", s.kind.name()));
                        // A smashable one is called in once it shows whether the car
                        // slowed; the others at once.
                        match s.kind {
                            Kind::Smashable => s.verdict = Some((before, HIT_VERDICT)),
                            kind => said = Some((kind, Moment::Hit, s.patrol_car)),
                        }
                    }
                    if let Some((then, left)) = s.verdict {
                        let left = left - crate::drive::TICK;
                        s.verdict = (left > 0.0).then_some((then, left));
                        if left <= 0.0 {
                            let now = car.speed.hypot(car.slide);
                            let slowed = now < SLOWED * then;
                            let moment = if slowed {
                                Moment::HitSlowed
                            } else {
                                Moment::Hit
                            };
                            said = Some((s.kind, moment, s.patrol_car));
                        }
                    }
                    if burst > 0 {
                        self.burst += burst;
                        let s = if burst == 1 { "" } else { "s" };
                        lines.push(format!("pursuit: spike strip burst {burst} tyre{s}"));
                    }
                    s.reached |= d < AT;
                    if s.reached && d > PASSED && !s.hit && !s.counted {
                        s.counted = true;
                        self.avoided += 1;
                        lines.push(format!("pursuit: {} roadblock avoided", s.kind.name()));
                        said = Some((s.kind, Moment::Avoided, s.patrol_car));
                    }
                    if d > FORGET {
                        s.lower();
                    }
                    if let Some(said) = said {
                        self.call(said, night);
                    }
                }
                State::Down => {
                    if d > FORGET {
                        self.spots[k].lower();
                    }
                }
            }
        }
        lines
    }

    /// Calls in `kind` at `moment` by `patrol_car`.
    fn call(&mut self, (kind, moment, patrol_car): (Kind, Moment, u32), night: bool) {
        // Nobody taking them (a headless run), the oldest give way.
        if self.calls.len() >= MOST_CALLS {
            self.calls.remove(0);
        }
        self.calls.push(Call {
            event: event(kind, moment),
            patrol_car,
            night,
        });
    }

    /// Each prop's instance: a raised spot's where it stands (a knocked one out of
    /// sight), the rest [`PARKED_DEPTH`] below.
    pub fn instances(&self) -> Vec<(usize, Instance, Bounds)> {
        let mut out = Vec::new();
        for s in &self.spots {
            for p in &s.props {
                let mut instance = scene::instance(&p.transform);
                if s.state != State::Raised || p.knocked {
                    instance[7] -= PARKED_DEPTH;
                }
                out.push((p.instance, instance, p.local));
            }
        }
        out
    }
}

/// The player's car meeting a raised spot's props: pushed out of the solid ones, its
/// tyres burst on the spike strips, the others knocked away. Whether it touched any,
/// and how many tyres it burst.
fn meet(s: &mut Placed, car: &mut Car, body: &Body, handling: &Handling) -> (bool, u32) {
    let mut touched = false;
    let mut burst = 0;
    for p in &mut s.props {
        if p.knocked {
            continue;
        }
        if p.spikes {
            for (k, at) in car.wheel_points(handling).into_iter().enumerate() {
                if on(p, at) {
                    touched = true;
                    burst += u32::from(car.burst_tyre(k));
                }
            }
            continue;
        }
        let (mut prop, prop_body) = as_car(p);
        let heavy = Handling {
            mass: SOLID_MASS,
            ..*handling
        };
        let contact = if p.solid {
            collide_cars(
                Meeting {
                    car,
                    body,
                    handling,
                },
                Meeting {
                    car: &mut prop,
                    body: &prop_body,
                    handling: &heavy,
                },
            )
        } else {
            // Touched or not, the car goes on as it was.
            let mut ghost = *car;
            collide_cars(
                Meeting {
                    car: &mut ghost,
                    body,
                    handling,
                },
                Meeting {
                    car: &mut prop,
                    body: &prop_body,
                    handling: &heavy,
                },
            )
        };
        if contact.is_some() {
            touched = true;
            p.knocked |= !p.solid;
        }
    }
    (touched, burst)
}

/// Whether the point `at` (x, z on the level) is over prop `p`'s box, seen from above,
/// within [`SPIKE_MARGIN`].
fn on(p: &Prop, at: [f32; 2]) -> bool {
    let t = &p.transform;
    let d = [at[0] - t.trans[0], at[1] - t.trans[2]];
    // Into the prop's own x and z (its axes, unit and level).
    let local = [
        d[0] * t.right[0] + d[1] * t.right[2],
        d[0] * t.forward[0] + d[1] * t.forward[2],
    ];
    let [lo, hi] = p.local;
    [(0, 0), (1, 2)]
        .iter()
        .all(|&(i, j)| (lo[j] - SPIKE_MARGIN..=hi[j] + SPIKE_MARGIN).contains(&local[i]))
}

/// A prop as the car collisions see it: a car standing where it does, facing its
/// way, its box its body.
fn as_car(p: &Prop) -> (Car, Body) {
    let t = &p.transform;
    let heading = t.forward[0].atan2(t.forward[2]).to_degrees();
    let [lo, hi] = p.local;
    let body = Body {
        centre: [(lo[0] + hi[0]) / 2.0, (lo[2] + hi[2]) / 2.0],
        half: [(hi[0] - lo[0]) / 2.0, (hi[2] - lo[2]) / 2.0].map(|v| v.max(0.05)),
        bottom: lo[1],
        top: hi[1].max(lo[1] + 0.1),
    };
    (Car::new(t.trans, heading), body)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn barriers_stop_a_car_and_cones_are_knocked() {
        assert!(solid(
            "worldassets_hashtag/gameplay/cops/barriers/barr_barriers_512_cops_mesh"
        ));
        assert!(solid("prop_bollards_mesh"));
        assert!(solid("car_generic_armouredtruck_2009_mesh"));
        assert!(!solid("prop_brk_cones_small_cops_mesh"));
        assert!(!solid("prop_brk_sawhorse_01_mesh"));
        assert!(!solid("prop_metalspikes_01_mesh"));
        assert!(spikes(
            "worldassets_hashtag/conversion/props/cops/prop_metalspikes_01_mesh"
        ));
        assert!(!spikes("prop_brk_cones_small_cops_mesh"));
    }

    #[test]
    fn a_spot_is_rolled_for_ahead_and_not_too_near() {
        let north = [0.0, 1.0];
        assert!(in_window([0.0, 200.0], north));
        assert!(in_window([100.0, 150.0], north));
        assert!(!in_window([0.0, 50.0], north), "rises in sight");
        assert!(!in_window([0.0, 400.0], north), "too far");
        assert!(!in_window([0.0, -200.0], north), "behind");
        assert!(!in_window([200.0, 50.0], north), "off to the side");
    }

    fn one(kind: Kind, at: [f32; 3], props: Vec<Prop>) -> Roadblocks {
        Roadblocks {
            spots: vec![Placed {
                kind,
                group: None,
                at,
                state: State::Waiting,
                props,
                hit: false,
                reached: false,
                counted: false,
                patrol_car: 1,
                verdict: None,
            }],
            chances: Chances {
                day: vec![[0.0; 3]; 3],
                night: vec![[1.0; 3], [1.0, 1.0, 0.0], [0.0; 3]],
                day_groups: Vec::new(),
                night_groups: Vec::new(),
            },
            always: false,
            seed: 1,
            hits: 0,
            avoided: 0,
            burst: 0,
            calls: Vec::new(),
        }
    }

    fn body() -> Body {
        Body::of([[-0.95, -0.05, -2.35], [0.95, 1.25, 2.35]], 0.15)
    }

    fn tick(r: &mut Roadblocks, car: &mut Car, level: usize, night: bool) -> Vec<String> {
        let h = crate::drive::tests::gtr();
        r.tick(
            Meeting {
                car,
                body: &body(),
                handling: &h,
            },
            level,
            night,
            true,
        )
    }

    #[test]
    fn a_spot_is_raised_by_its_kinds_chance_at_the_level() {
        // Static and smashable certain at level 1 by night, spike strips never, nothing
        // by day.
        for (kind, level, night, raised) in [
            (Kind::Static, 1, true, true),
            (Kind::Smashable, 1, true, true),
            (Kind::Spikestrip, 1, true, false),
            (Kind::Static, 2, true, false),
            (Kind::Static, 1, false, false),
        ] {
            let mut r = one(kind, [0.0, 0.0, 200.0], Vec::new());
            let mut car = Car::new([0.0; 3], 0.0);
            let lines = tick(&mut r, &mut car, level, night);
            let want = if raised { State::Raised } else { State::Down };
            assert_eq!(r.spots[0].state, want, "{kind:?} {level} {night}");
            assert_eq!(lines.len(), usize::from(raised));
        }
    }

    #[test]
    fn a_spot_is_rolled_for_only_at_the_levels_raising_its_group() {
        // Heat 5's spot, certain at any level by its chance: down at level 4, whose
        // entry lists heat 1 to 4; raised at level 5, which lists heat 5 too.
        let tags = |n: u8| (1..=n).map(|h| [h; 16]).collect::<Vec<Group>>();
        for (level, raised) in [(1, false), (4, false), (5, true), (6, true)] {
            let mut r = one(Kind::Smashable, [0.0, 0.0, 200.0], Vec::new());
            r.spots[0].group = Some([5; 16]);
            r.chances.night = vec![[1.0; 3]; 7];
            r.chances.night_groups = (0..7).map(tags).collect();
            let mut car = Car::new([0.0; 3], 0.0);
            tick(&mut r, &mut car, level, true);
            let want = if raised { State::Raised } else { State::Down };
            assert_eq!(r.spots[0].state, want, "level {level}");
        }
    }

    #[test]
    fn a_spot_rolled_once_per_approach() {
        let mut r = one(Kind::Spikestrip, [0.0, 0.0, 200.0], Vec::new());
        let mut car = Car::new([0.0; 3], 0.0);
        tick(&mut r, &mut car, 1, true);
        assert_eq!(r.spots[0].state, State::Down);
        r.chances.night[1] = [1.0; 3];
        tick(&mut r, &mut car, 1, true);
        assert_eq!(r.spots[0].state, State::Down, "not rolled again");
        car.position = [0.0, 0.0, 200.0 + FORGET + 1.0];
        tick(&mut r, &mut car, 1, true);
        assert_eq!(r.spots[0].state, State::Waiting, "forgotten far away");
        car.position = [0.0; 3];
        tick(&mut r, &mut car, 1, true);
        assert_eq!(r.spots[0].state, State::Raised, "rolled again");
    }

    /// A 4 m wide, 1 m deep barrier across the road at z = 100.
    fn barrier() -> Prop {
        Prop {
            instance: 0,
            local: [[-2.0, 0.0, -0.5], [2.0, 1.0, 0.5]],
            transform: Transform {
                trans: [0.0, 0.0, 100.0],
                ..Transform::IDENTITY
            },
            solid: true,
            spikes: false,
            knocked: false,
        }
    }

    #[test]
    fn driving_into_a_raised_roadblock_is_a_hit_and_it_holds() {
        let mut r = one(Kind::Static, [0.0, 0.0, 100.0], vec![barrier()]);
        r.always = true;
        let mut car = Car::new([0.0, 0.0, 10.0], 0.0);
        tick(&mut r, &mut car, 1, true);
        assert_eq!(r.spots[0].state, State::Raised);
        // Up against it, driving in.
        car.position = [0.0, 0.0, 98.0];
        car.speed = 20.0;
        let lines = tick(&mut r, &mut car, 1, true);
        assert_eq!(r.hits, 1, "{lines:?}");
        assert!(
            car.position[2] < 98.0,
            "pushed back out: {:?}",
            car.position
        );
        assert!(car.speed < 20.0, "stopped by it: {}", car.speed);
        assert!(!r.spots[0].props[0].knocked);
        // Through and away: a hit isn't also an avoidance.
        car.position = [0.0, 0.0, 150.0];
        tick(&mut r, &mut car, 1, true);
        assert_eq!(r.avoided, 0);
    }

    #[test]
    fn a_cone_is_knocked_and_passing_untouched_is_an_avoidance() {
        let mut cone = barrier();
        cone.solid = false;
        let mut r = one(Kind::Smashable, [0.0, 0.0, 100.0], vec![cone]);
        r.always = true;
        let mut car = Car::new([0.0, 0.0, 10.0], 0.0);
        tick(&mut r, &mut car, 1, true);
        car.position = [0.0, 0.0, 99.0];
        car.speed = 20.0;
        tick(&mut r, &mut car, 1, true);
        assert!(r.spots[0].props[0].knocked);
        assert_eq!(car.position, [0.0, 0.0, 99.0], "not slowed");
        assert_eq!(car.speed, 20.0);
        assert_eq!(r.hits, 1);
        // Another raised spot, passed beside it.
        let mut r = one(Kind::Static, [0.0, 0.0, 100.0], vec![barrier()]);
        r.always = true;
        let mut car = Car::new([0.0, 0.0, 10.0], 0.0);
        tick(&mut r, &mut car, 1, true);
        car.position = [10.0, 0.0, 100.0];
        tick(&mut r, &mut car, 1, true);
        car.position = [10.0, 0.0, 150.0];
        let lines = tick(&mut r, &mut car, 1, true);
        assert_eq!((r.hits, r.avoided), (0, 1), "{lines:?}");
        // Drawn only while raised, a knocked prop out of sight.
        assert!(r.instances()[0].1[7] > -1.0);
    }

    /// A spike strip across the left half of the road at z = 100: 3 m wide (x from
    /// -3 to 0), 0.6 m deep.
    fn strip() -> Prop {
        Prop {
            local: [[-3.0, 0.0, -0.3], [0.0, 0.28, 0.3]],
            solid: false,
            spikes: true,
            ..barrier()
        }
    }

    #[test]
    fn a_spike_strip_bursts_the_tyres_over_it_and_stays() {
        let mut r = one(Kind::Spikestrip, [0.0, 0.0, 100.0], vec![strip()]);
        r.always = true;
        let mut car = Car::new([0.0, 0.0, 10.0], 0.0);
        tick(&mut r, &mut car, 1, true);
        assert_eq!(r.spots[0].state, State::Raised);
        let h = crate::drive::tests::gtr();
        // The car straddling the strip's edge, its front axle on the strip: only the
        // front left tyre (at x = -half track) is over it.
        let front = car.wheel_points(&h)[0][1] - car.position[2];
        car.position = [0.0, 0.0, 100.0 - front];
        car.speed = 20.0;
        let lines = tick(&mut r, &mut car, 1, true);
        assert_eq!(car.burst.map(|b| b > 0.0), [true, false, false, false]);
        assert_eq!((r.burst, r.hits), (1, 1), "{lines:?}");
        assert!(
            lines
                .iter()
                .any(|l| l == "pursuit: spike strip burst 1 tyre")
        );
        assert_eq!(car.speed, 20.0, "driven over, not stopped");
        assert!(!r.spots[0].props[0].knocked, "the strip stays");
        // On over it, the rear left's turn: a burst tyre isn't burst again.
        let rear = car.wheel_points(&h)[2][1] - car.position[2];
        car.position = [0.0, 0.0, 100.0 - rear];
        tick(&mut r, &mut car, 1, true);
        assert_eq!(car.burst.map(|b| b > 0.0), [true, false, true, false]);
        assert_eq!((r.burst, r.hits), (2, 1));
        // Beside it, the right side's tyres are never touched.
        let mut beside = Car::new([4.0, 0.0, 100.0], 0.0);
        tick(&mut r, &mut beside, 1, true);
        assert_eq!(beside.burst, [0.0; 4]);
    }

    /// The events called in since the last look.
    fn called(r: &mut Roadblocks) -> Vec<&'static str> {
        r.take_calls().iter().map(|c| c.event).collect()
    }

    #[test]
    fn a_roadblock_is_called_in_once_when_set_up_once_when_hit_and_not_avoided() {
        let mut r = one(Kind::Static, [0.0, 0.0, 100.0], vec![barrier()]);
        r.always = true;
        let mut car = Car::new([0.0, 0.0, 10.0], 0.0);
        tick(&mut r, &mut car, 1, true);
        let setup = r.take_calls();
        assert_eq!(setup.len(), 1);
        assert_eq!(setup[0].event, "ROADBLOCK_STATIC_SETUP");
        assert!(setup[0].night && (1..=PATROL_CARS).contains(&setup[0].patrol_car));
        tick(&mut r, &mut car, 1, true);
        assert!(called(&mut r).is_empty(), "set up once");
        // Into it, and held against it for a while: one hit, by the same car.
        car.position = [0.0, 0.0, 98.0];
        for _ in 0..10 {
            car.speed = 20.0;
            tick(&mut r, &mut car, 1, true);
        }
        let hit = r.take_calls();
        assert_eq!(
            hit.iter().map(|c| c.event).collect::<Vec<_>>(),
            ["ROADBLOCK_STATIC_HIT"]
        );
        assert_eq!(hit[0].patrol_car, setup[0].patrol_car);
        car.position = [0.0, 0.0, 150.0];
        tick(&mut r, &mut car, 1, true);
        assert!(called(&mut r).is_empty(), "a hit isn't also avoided");
    }

    #[test]
    fn a_roadblock_passed_untouched_is_called_in_avoided_once() {
        for (kind, said) in [
            (Kind::Static, "ROADBLOCK_STATIC_AVOIDED"),
            (Kind::Smashable, "ROADBLOCK_PROPS_AVOIDED"),
            (Kind::Spikestrip, "ROADBLOCK_SPIKE_STRIPS_AVOIDED"),
        ] {
            let mut r = one(kind, [0.0, 0.0, 100.0], vec![barrier()]);
            r.always = true;
            let mut car = Car::new([0.0, 0.0, 10.0], 0.0);
            tick(&mut r, &mut car, 1, false);
            assert!(!r.take_calls()[0].night);
            for z in [100.0, 150.0, 160.0] {
                car.position = [10.0, 0.0, z];
                tick(&mut r, &mut car, 1, false);
            }
            assert_eq!(called(&mut r), [said]);
        }
    }

    #[test]
    fn a_smashable_roadblock_is_called_in_by_whether_it_slowed_the_car() {
        let mut cone = barrier();
        cone.solid = false;
        for (after, said) in [
            (20.0, "ROADBLOCK_PROPS_HIT_STILL_GOING"),
            (5.0, "ROADBLOCK_PROPS_HIT_SLOWED"),
        ] {
            let mut r = one(Kind::Smashable, [0.0, 0.0, 100.0], vec![cone.clone()]);
            r.always = true;
            let mut car = Car::new([0.0, 0.0, 10.0], 0.0);
            tick(&mut r, &mut car, 1, true);
            assert_eq!(called(&mut r), ["ROADBLOCK_PROPS_SETUP"]);
            car.position = [0.0, 0.0, 99.0];
            car.speed = 20.0;
            tick(&mut r, &mut car, 1, true);
            assert!(called(&mut r).is_empty(), "not until it shows");
            car.speed = after;
            let ticks = (HIT_VERDICT / crate::drive::TICK).ceil() as usize + 5;
            for _ in 0..ticks {
                tick(&mut r, &mut car, 1, true);
            }
            assert_eq!(called(&mut r), [said]);
        }
    }

    #[test]
    fn a_spike_strip_hit_is_called_in_once_for_all_its_bursts() {
        let mut r = one(Kind::Spikestrip, [0.0, 0.0, 100.0], vec![strip()]);
        r.always = true;
        let mut car = Car::new([0.0, 0.0, 10.0], 0.0);
        tick(&mut r, &mut car, 1, true);
        assert_eq!(called(&mut r), ["ROADBLOCK_SPIKE_STRIPS_SETUP"]);
        let h = crate::drive::tests::gtr();
        for axle in [0, 2] {
            let at = car.wheel_points(&h)[axle][1] - car.position[2];
            car.position = [0.0, 0.0, 100.0 - at];
            car.speed = 20.0;
            tick(&mut r, &mut car, 1, true);
        }
        assert_eq!(r.burst, 2);
        assert_eq!(called(&mut r), ["ROADBLOCK_SPIKE_STRIPS_HIT"]);
    }

    #[test]
    fn every_kind_and_moment_has_an_event() {
        assert_eq!(events().len(), 10);
        assert_eq!(
            event(Kind::Smashable, Moment::HitSlowed),
            "ROADBLOCK_PROPS_HIT_SLOWED"
        );
    }
}
